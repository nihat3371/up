use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use rusqlite::{params, Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::metrics::{
    invalidate_bucket_lookback_cache, py_strip, recompute_all_days, recompute_days_subset,
};
use crate::timeutil::{
    day_key_from_dk, day_key_from_ts, for_each_day_piece, parse_ts, tz_offset,
};

const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";

#[derive(Debug)]
pub struct ImportStats {
    pub win_count: usize,
    pub afk_count: usize,
    pub days_count: usize,
    pub day_cat_count: usize,
    pub import_elapsed_secs: f64,
    pub recompute_elapsed_secs: f64,
    pub total_elapsed_secs: f64,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum JsonField {
    Str(String),
    Other(Value),
}

impl JsonField {
    fn into_string(self) -> String {
        match self {
            JsonField::Str(s) => s,
            JsonField::Other(Value::Null) => String::new(),
            JsonField::Other(Value::Bool(b)) => {
                if b {
                    "True".to_string()
                } else {
                    "False".to_string()
                }
            }
            JsonField::Other(v) => v.to_string(),
        }
    }
}

#[derive(Deserialize, Default)]
struct WinData {
    app: Option<JsonField>,
    title: Option<JsonField>,
}

#[derive(Deserialize, Default)]
struct AfkData {
    status: Option<JsonField>,
}

#[derive(Deserialize)]
struct AwExportRoot {
    buckets: HashMap<String, AwExportBucket>,
}

#[derive(Deserialize)]
struct AwExportBucket {
    #[serde(rename = "type")]
    bucket_type: String,
    #[serde(default)]
    events: Vec<AwExportEvent>,
}

#[derive(Deserialize)]
struct AwExportEvent {
    id: Option<i64>,
    timestamp: Option<String>,
    duration: Option<f64>,
    data: Option<Value>,
}

fn is_sqlite_file(path: &Path) -> Result<bool, Box<dyn Error>> {
    let mut f = File::open(path)?;
    let mut header = [0u8; 16];
    let n = f.read(&mut header)?;
    Ok(n == 16 && &header == SQLITE_MAGIC)
}

fn sqlite_ro_uri(path: &Path) -> String {
    let abs = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let raw = abs.to_string_lossy();
    // Strip Windows extended-length path prefix `\\?\` if present from canonicalize().
    let cleaned = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let mut encoded = String::with_capacity(cleaned.len() + 16);
    encoded.push_str("file:");
    for ch in cleaned.chars() {
        match ch {
            '\\' => encoded.push('/'),
            '%' => encoded.push_str("%25"),
            '?' => encoded.push_str("%3F"),
            '#' => encoded.push_str("%23"),
            _ => encoded.push(ch),
        }
    }
    encoded.push_str("?mode=ro");
    encoded
}

fn extract_value_str(data: &Value, key: &str) -> String {
    match data.get(key) {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => {
            if *b {
                "True".to_string()
            } else {
                "False".to_string()
            }
        }
        Some(v) => v.to_string(),
    }
}

fn import_from_sqlite(
    dest: &mut Connection,
    aw_path: &Path,
) -> Result<(usize, usize), Box<dyn Error>> {
    let uri = sqlite_ro_uri(aw_path);
    let src = Connection::open_with_flags(
        &uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;

    let mut buckets: Vec<(i64, String, String)> = Vec::new();
    {
        let mut stmt = src.prepare(
            "SELECT key, id, type FROM bucketmodel WHERE type IN ('currentwindow', 'afkstatus')",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            buckets.push(row?);
        }
    }
    for (_key, bid, btype) in &buckets {
        eprintln!("[aw_import] bucket type={btype} id={bid}");
    }

    let mut win_count = 0usize;
    let mut afk_count = 0usize;

    let tx = dest.transaction()?;
    {
        let mut ins = tx.prepare(
            "INSERT OR REPLACE INTO events(bucket, id, ts, dur, app, title, status) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;
        let mut q = src.prepare(
            "SELECT e.id, e.timestamp, e.duration, e.datastr, b.type \
             FROM eventmodel e \
             JOIN bucketmodel b ON e.bucket_id = b.key \
             WHERE b.type IN ('currentwindow', 'afkstatus')",
        )?;
        let mut rows = q.query([])?;
        while let Some(r) = rows.next()? {
            let id: i64 = r.get(0)?;
            let ts_str: Option<String> = r.get(1)?;
            let ts_str = match ts_str {
                Some(s) if !s.is_empty() => s,
                _ => continue,
            };
            let ts = match parse_ts(&ts_str) {
                Ok(v) => v,
                Err(_) => continue,
            };
            let mut dur: f64 = r.get::<_, Option<f64>>(2)?.unwrap_or(0.0);
            if dur < 0.0 {
                dur = 0.0;
            }
            let datastr: String = r.get::<_, Option<String>>(3)?.unwrap_or_default();
            let btype: String = r.get(4)?;

            if btype == "currentwindow" {
                let parsed: WinData = serde_json::from_str(&datastr).unwrap_or_default();
                let app_raw = parsed.app.map(JsonField::into_string).unwrap_or_default();
                let app = py_strip(&app_raw);
                let title = parsed.title.map(JsonField::into_string).unwrap_or_default();
                ins.execute(params![
                    "win",
                    id,
                    ts,
                    dur,
                    app,
                    title,
                    Option::<&str>::None
                ])?;
                win_count += 1;
            } else if btype == "afkstatus" {
                let parsed: AfkData = serde_json::from_str(&datastr).unwrap_or_default();
                let st_raw = parsed
                    .status
                    .map(JsonField::into_string)
                    .unwrap_or_default();
                let status = py_strip(&st_raw);
                ins.execute(params![
                    "afk",
                    id,
                    ts,
                    dur,
                    Option::<&str>::None,
                    Option::<&str>::None,
                    status
                ])?;
                afk_count += 1;
            }
        }
    }
    tx.commit()?;

    Ok((win_count, afk_count))
}

fn import_from_json(
    dest: &mut Connection,
    aw_path: &Path,
) -> Result<(usize, usize), Box<dyn Error>> {
    let raw_bytes = std::fs::read(aw_path)?;
    let text_cow = String::from_utf8_lossy(&raw_bytes);
    let text = text_cow.strip_prefix('\u{feff}').unwrap_or(&text_cow);
    let root: AwExportRoot = serde_json::from_str(text)?;

    let mut win_count = 0usize;
    let mut afk_count = 0usize;

    let tx = dest.transaction()?;
    {
        let mut ins = tx.prepare(
            "INSERT OR REPLACE INTO events(bucket, id, ts, dur, app, title, status) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        )?;

        for (bname, bucket) in &root.buckets {
            let target = match bucket.bucket_type.as_str() {
                "currentwindow" => "win",
                "afkstatus" => "afk",
                _ => continue,
            };
            eprintln!(
                "[aw_import] bucket type={} name={} events={}",
                bucket.bucket_type,
                bname,
                bucket.events.len()
            );

            for ev in &bucket.events {
                let id = match ev.id {
                    Some(v) => v,
                    None => continue,
                };
                let ts_str = match ev.timestamp.as_deref() {
                    Some(s) if !s.is_empty() => s,
                    _ => continue,
                };
                let ts = match parse_ts(ts_str) {
                    Ok(v) => v,
                    Err(_) => continue,
                };
                let mut dur = ev.duration.unwrap_or(0.0);
                if dur < 0.0 {
                    dur = 0.0;
                }
                let data = ev.data.as_ref().unwrap_or(&Value::Null);

                if target == "win" {
                    let app_raw = extract_value_str(data, "app");
                    let app = py_strip(&app_raw);
                    let title = extract_value_str(data, "title");
                    ins.execute(params![
                        "win",
                        id,
                        ts,
                        dur,
                        app,
                        title,
                        Option::<&str>::None
                    ])?;
                    win_count += 1;
                } else {
                    let st_raw = extract_value_str(data, "status");
                    let status = py_strip(&st_raw);
                    ins.execute(params![
                        "afk",
                        id,
                        ts,
                        dur,
                        Option::<&str>::None,
                        Option::<&str>::None,
                        status
                    ])?;
                    afk_count += 1;
                }
            }
        }
    }
    tx.commit()?;

    Ok((win_count, afk_count))
}

/// Import ActivityWatch events from an SQLite DB or JSON export file into `dest`,
/// then recompute all days.
pub fn import_aw(dest: &mut Connection, aw_path: &Path) -> Result<ImportStats, Box<dyn Error>> {
    let t_total = Instant::now();
    let (win_count, afk_count) = if is_sqlite_file(aw_path)? {
        import_from_sqlite(dest, aw_path)?
    } else {
        import_from_json(dest, aw_path)?
    };
    let import_elapsed_secs = t_total.elapsed().as_secs_f64();
    invalidate_bucket_lookback_cache();

    let t_recomp = Instant::now();
    let out = recompute_all_days(dest, tz_offset())?;
    let recompute_elapsed_secs = t_recomp.elapsed().as_secs_f64();
    let total_elapsed_secs = t_total.elapsed().as_secs_f64();

    Ok(ImportStats {
        win_count,
        afk_count,
        days_count: out.days.len(),
        day_cat_count: out.day_cat.len(),
        import_elapsed_secs,
        recompute_elapsed_secs,
        total_elapsed_secs,
    })
}

#[derive(Debug, Serialize)]
pub struct RestImportStats {
    pub win_events: usize,
    pub afk_events: usize,
    pub days_recomputed: usize,
    pub buckets: Vec<String>,
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        let unreserved = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~');
        if unreserved {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn unix_to_rfc3339_utc(ts: f64) -> String {
    let secs = ts.floor() as i64;
    let nanos = ((ts - secs as f64) * 1_000_000_000.0).clamp(0.0, 999_999_999.0) as u32;
    DateTime::<Utc>::from_timestamp(secs, nanos)
        .unwrap_or_else(Utc::now)
        .to_rfc3339()
}

pub(crate) fn insert_touched_days(
    touched_days: &mut HashSet<String>,
    ts: f64,
    dur: f64,
    tz_offset_sec: i64,
) {
    if dur <= 0.0 {
        touched_days.insert(day_key_from_ts(ts, tz_offset_sec));
    } else {
        for_each_day_piece(ts, ts + dur, tz_offset_sec, |dk, _, _| {
            touched_days.insert(day_key_from_dk(dk));
        });
    }
}

/// One-shot pull from ActivityWatch REST API (`http://localhost:5600/api/0`).
/// Discovers buckets by type (`currentwindow`, `afkstatus`), pulls from
/// `(last imported AW event ts - 2 h)` per bucket type if present, upserts events, and recomputes touched days.
pub fn import_aw_rest(
    dest: &mut Connection,
    base_url: &str,
    recompute_lock: &Mutex<()>,
) -> Result<RestImportStats, String> {
    let base = base_url.trim_end_matches('/');
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(3))
        .timeout_read(Duration::from_secs(30))
        .build();

    let buckets_url = format!("{base}/buckets/");
    let resp = agent
        .get(&buckets_url)
        .call()
        .map_err(|e| format!("ActivityWatch unreachable at {buckets_url}: {e}"))?;
    let buckets_val: Value = resp
        .into_json()
        .map_err(|e| format!("Failed to parse AW buckets JSON: {e}"))?;
    let Some(buckets_map) = buckets_val.as_object() else {
        return Err("Unexpected AW /buckets/ response (expected object)".to_string());
    };

    let mut targets: Vec<(String, &'static str)> = Vec::new();
    for (bid, bobj) in buckets_map {
        let btype = bobj
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match btype {
            "currentwindow" => targets.push((bid.clone(), "win")),
            "afkstatus" => targets.push((bid.clone(), "afk")),
            _ => {}
        }
    }
    if targets.is_empty() {
        return Err("No ActivityWatch window/afk buckets found".to_string());
    }

    let last_ts_for = |bucket: &str| -> Option<f64> {
        dest.query_row(
            "SELECT MAX(ts) FROM events WHERE bucket=?1",
            params![bucket],
            |r| r.get::<_, Option<f64>>(0),
        )
        .ok()
        .flatten()
    };
    let start_win_iso = last_ts_for("win").map(|t| unix_to_rfc3339_utc((t - 7_200.0).max(0.0)));
    let start_afk_iso = last_ts_for("afk").map(|t| unix_to_rfc3339_utc((t - 7_200.0).max(0.0)));

    let mut win_events = 0usize;
    let mut afk_events = 0usize;
    let mut touched_days: HashSet<String> = HashSet::new();
    let mut bucket_names: Vec<String> = Vec::new();

    for (bid, target_bucket) in targets {
        let enc_id = percent_encode(&bid);
        let start_iso = if target_bucket == "win" {
            start_win_iso.as_deref()
        } else {
            start_afk_iso.as_deref()
        };
        let url = match start_iso {
            Some(s) => format!(
                "{base}/buckets/{enc_id}/events?start={}&limit=-1",
                percent_encode(s)
            ),
            None => format!("{base}/buckets/{enc_id}/events?limit=-1"),
        };
        let r = agent
            .get(&url)
            .call()
            .map_err(|e| format!("Failed fetching AW bucket '{bid}': {e}"))?;
        let events: Vec<AwExportEvent> = r
            .into_json()
            .map_err(|e| format!("Failed parsing events for '{bid}': {e}"))?;
        bucket_names.push(bid);

        let tx = dest
            .transaction()
            .map_err(|e| format!("SQLite transaction error: {e}"))?;
        {
            let mut ins = tx
                .prepare(
                    "INSERT OR REPLACE INTO events(bucket, id, ts, dur, app, title, status) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                )
                .map_err(|e| format!("SQLite prepare error: {e}"))?;

            for ev in &events {
                let Some(id) = ev.id else { continue };
                let Some(ts_str) = ev.timestamp.as_deref().filter(|s| !s.is_empty()) else {
                    continue;
                };
                let Ok(ts) = parse_ts(ts_str) else { continue };
                let dur = ev.duration.unwrap_or(0.0).max(0.0);
                let data = ev.data.as_ref().unwrap_or(&Value::Null);

                insert_touched_days(&mut touched_days, ts, dur, tz_offset());

                if target_bucket == "win" {
                    let app_raw = extract_value_str(data, "app");
                    let app = py_strip(&app_raw);
                    let title = extract_value_str(data, "title");
                    ins.execute(params![
                        "win",
                        id,
                        ts,
                        dur,
                        app,
                        title,
                        Option::<&str>::None
                    ])
                    .map_err(|e| format!("SQLite insert error: {e}"))?;
                    win_events += 1;
                } else {
                    let st_raw = extract_value_str(data, "status");
                    let status = py_strip(&st_raw);
                    ins.execute(params![
                        "afk",
                        id,
                        ts,
                        dur,
                        Option::<&str>::None,
                        Option::<&str>::None,
                        status
                    ])
                    .map_err(|e| format!("SQLite insert error: {e}"))?;
                    afk_events += 1;
                }
            }
        }
        tx.commit().map_err(|e| format!("SQLite commit error: {e}"))?;
    }

    invalidate_bucket_lookback_cache();
    let days_recomputed = if touched_days.is_empty() {
        0
    } else {
        let _guard = recompute_lock
            .lock()
            .map_err(|_| "recompute lock poisoned".to_string())?;
        recompute_days_subset(dest, &touched_days, tz_offset())
            .map_err(|e| format!("Recompute error: {e}"))?
    };

    Ok(RestImportStats {
        win_events,
        afk_events,
        days_recomputed,
        buckets: bucket_names,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timeutil::parse_local_iso;

    #[test]
    fn test_insert_touched_days_covers_multiday_span() {
        // Friday 2026-11-27 20:00+03:00 to Monday 2026-11-30 20:00+03:00 (72h)
        let start = parse_local_iso("2026-11-27T20:00:00", tz_offset()).unwrap();
        let mut days = HashSet::new();
        insert_touched_days(&mut days, start, 72.0 * 3600.0, tz_offset());
        let mut sorted: Vec<String> = days.into_iter().collect();
        sorted.sort();
        assert_eq!(
            sorted,
            vec!["2026-11-27", "2026-11-28", "2026-11-29", "2026-11-30"]
        );

        // Zero-duration event still marks its day
        let mut zero_days = HashSet::new();
        insert_touched_days(&mut zero_days, start, 0.0, tz_offset());
        assert!(zero_days.contains("2026-11-27"));
        assert_eq!(zero_days.len(), 1);
    }
}
