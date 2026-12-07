use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use include_dir::{include_dir, Dir};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

use crate::autostart;
use crate::aw_import;
use crate::db;
use crate::log::log_line;
use crate::metrics::{
    build_timeline_segments, canonical_category, canonical_rule_kind, categorize_with_rules,
    clean_display_title, clean_rule_value, compute_top_apps_range, compute_uncategorized,
    delete_cat_rule, fold, group_of, intersect_intervals, load_cat_rules,
    load_events_range_with_precedence, load_user_rules, merge_intervals, parse_search_terms,
    py_strip, query_day_cat_range, query_days_range, recompute_all_days, recompute_days_subset,
    resolve_top_app_display, round2, upsert_cat_rule, SearchIndex, SearchResult, TimelinePiece,
    TimelineSegItem, TopAppsAcc, TopTitleEntry, TopTitlesAcc, UserRules, CATEGORIES,
    MAX_DISPLAY_TITLE_CHARS,
};
use crate::timeutil::{
    day_bounds, format_day_date, format_hhmm, now_unix_f64, parse_day_date, period_avg_active_sec,
    period_bounds, py_round_i64, shift_day_str, today_key, PeriodKind, tz_offset,
};
use crate::tracker::{write_paused_until_to_db, TrackerState};

static EMBEDDED_UI: Dir<'_> = include_dir!("$CARGO_MANIFEST_DIR/ui");

const GROUPS: [&str; 5] = ["work", "games", "video", "social", "other"];
const MAX_BODY_BYTES: usize = 65_536;
const MAX_CLIENTLOG_BYTES: usize = 4_096;
const MAX_CONCURRENT_REQUESTS: usize = 16;
const SEARCH_CACHE_MIN_REFRESH_SECS: u64 = 60;
const SEARCH_CACHE_MAX_AGE_SECS: u64 = 600;
const BACKUP_RETRY_BACKOFF_SECS: u64 = 3_600;
const AW_REST_BASE: &str = "http://localhost:5600/api/0";

#[derive(Clone)]
pub struct ServerConfig {
    pub data_dir: PathBuf,
    pub port: u16,
    pub web_dir: Option<PathBuf>,
    pub frozen_now: Option<f64>,
    pub tracker_state: Arc<TrackerState>,
    pub stop: Arc<AtomicBool>,
    pub run_recompute_worker: bool,
    pub recompute_lock: Arc<Mutex<()>>,
}

impl ServerConfig {
    fn now_ts(&self) -> f64 {
        self.frozen_now.unwrap_or_else(now_unix_f64)
    }
}

#[derive(Serialize)]
struct StatusResponse {
    version: &'static str,
    today: String,
    tracking: bool,
    paused_until: Option<f64>,
    first_day: Option<String>,
    days_total: i64,
    last_event_ts: Option<f64>,
    autostart: bool,
    lang: String,
}

#[derive(Serialize)]
struct CurrentActivity {
    app: String,
    title: String,
    category: &'static str,
    group: &'static str,
    since_min: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    audible: Option<bool>,
}

#[derive(Serialize)]
struct GroupTotal {
    group: &'static str,
    min: i64,
}

#[derive(Serialize)]
struct CategoryTotal {
    category: &'static str,
    group: &'static str,
    min: i64,
}

#[derive(Serialize)]
struct TimelineSeg {
    start: String,
    end: String,
    group: &'static str,
    app: String,
    active_min: f64,
    items: Vec<TimelineSegItem>,
}

#[derive(Serialize)]
struct TopApp {
    name: String,
    group: &'static str,
    min: i64,
    kind: &'static str,
    category: &'static str,
}

#[derive(Serialize)]
struct DayPayload {
    day: String,
    now: String,
    current: Option<CurrentActivity>,
    groups: Vec<GroupTotal>,
    categories: Vec<CategoryTotal>,
    timeline: Vec<TimelineSeg>,
    top_apps: Vec<TopApp>,
    top_titles: Vec<TopTitleEntry>,
}

#[derive(Serialize)]
struct DaysListItem {
    day: String,
    active_sec: f64,
    work_sec: f64,
    games_sec: f64,
    video_sec: f64,
    social_sec: f64,
    other_sec: f64,
}

#[derive(Serialize)]
struct PeriodGroup {
    group: &'static str,
    sec: f64,
    prev_sec: f64,
}

#[derive(Serialize)]
struct PeriodCategory {
    category: String,
    group: &'static str,
    sec: f64,
}

#[derive(Serialize)]
struct PeriodTopApp {
    name: String,
    group: &'static str,
    sec: f64,
}

#[derive(Serialize)]
struct BusiestDay {
    day: String,
    active_sec: f64,
}

#[derive(Serialize)]
struct PeriodPayload {
    kind: &'static str,
    from: String,
    to: String,
    label: String,
    active_sec: f64,
    days_with_data: usize,
    avg_active_sec: f64,
    groups: Vec<PeriodGroup>,
    prev_active_sec: f64,
    days: Vec<DaysListItem>,
    categories: Vec<PeriodCategory>,
    top_apps: Vec<PeriodTopApp>,
    busiest_day: Option<BusiestDay>,
}

#[derive(Deserialize)]
struct PauseBody {
    minutes: f64,
}

#[derive(Deserialize)]
struct AutostartBody {
    on: bool,
}

#[derive(Deserialize)]
struct LangBody {
    lang: String,
}

#[derive(Deserialize)]
struct UpsertRuleBody {
    kind: String,
    value: String,
    category: String,
}

#[derive(Deserialize)]
struct DeleteRuleBody {
    id: i64,
}

fn no_store_header() -> Header {
    Header::from_bytes("Cache-Control", "no-store").unwrap()
}

fn content_type_header(ct: &str) -> Header {
    Header::from_bytes("Content-Type", ct).unwrap()
}

fn respond_json<T: Serialize>(req: Request, status: u16, body: &T) {
    let bytes = serde_json::to_vec(body).unwrap_or_else(|_| b"{}".to_vec());
    let resp = Response::from_data(bytes)
        .with_status_code(StatusCode(status))
        .with_header(content_type_header("application/json; charset=utf-8"))
        .with_header(no_store_header());
    let _ = req.respond(resp);
}

fn respond_error(req: Request, status: u16, msg: &str) {
    #[derive(Serialize)]
    struct ErrBody<'a> {
        error: &'a str,
    }
    respond_json(req, status, &ErrBody { error: msg });
}

fn read_json_body<T: for<'de> Deserialize<'de>>(req: &mut Request) -> Result<T, String> {
    let mut raw = Vec::new();
    req.as_reader()
        .take((MAX_BODY_BYTES + 1) as u64)
        .read_to_end(&mut raw)
        .map_err(|e| format!("failed to read body: {e}"))?;
    if raw.len() > MAX_BODY_BYTES {
        return Err("request body too large".to_string());
    }
    let text_cow = String::from_utf8_lossy(&raw);
    let cleaned = text_cow.strip_prefix('\u{feff}').unwrap_or(&text_cow).trim();
    if cleaned.is_empty() {
        return Err("empty JSON body".to_string());
    }
    serde_json::from_str(cleaned).map_err(|e| format!("invalid JSON: {e}"))
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn parse_url(url: &str) -> (&str, HashMap<String, String>) {
    let (path, query) = match url.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (url, None),
    };
    let mut params = HashMap::new();
    if let Some(q) = query {
        for pair in q.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (k, v) = match pair.split_once('=') {
                Some((k, v)) => (percent_decode(k), percent_decode(v)),
                None => (percent_decode(pair), String::new()),
            };
            params.insert(k.trim().to_string(), v.trim().to_string());
        }
    }
    (path, params)
}

fn get_meta(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM meta WHERE key=?1", params![key], |r| {
        r.get::<_, Option<String>>(0)
    })
    .ok()
    .flatten()
}

fn handle_status(cfg: &ServerConfig) -> Result<StatusResponse, (u16, String)> {
    let conn = db::connect(&cfg.data_dir).map_err(|e| (500, e.to_string()))?;
    let now = cfg.now_ts();
    let first_day: Option<String> = conn
        .query_row("SELECT MIN(day) FROM days", [], |r| r.get(0))
        .ok()
        .flatten();
    let days_total: i64 = conn
        .query_row("SELECT COUNT(*) FROM days", [], |r| r.get(0))
        .unwrap_or(0);
    let last_event_ts: Option<f64> = conn
        .query_row(
            // Newest event per bucket via the (bucket, ts) index; a full MAX() scan took 1-15 s on 600k rows.
            "SELECT MAX(e) FROM (SELECT (SELECT ts + dur FROM events WHERE bucket = b ORDER BY ts DESC LIMIT 1) AS e              FROM (SELECT 'gu-window' AS b UNION ALL SELECT 'gu-afk' UNION ALL SELECT 'win' UNION ALL SELECT 'afk'))",
            [],
            |r| r.get(0),
        )
        .ok()
        .flatten();
    let lang = get_meta(&conn, "lang")
        .map(|s| s.trim().to_lowercase())
        .filter(|s| s == "en" || s == "tr")
        .unwrap_or_else(|| "en".to_string());

    Ok(StatusResponse {
        version: env!("CARGO_PKG_VERSION"),
        today: today_key(Some(now), tz_offset()),
        tracking: cfg.tracker_state.is_actively_tracking(now),
        paused_until: cfg.tracker_state.get_paused_until(now),
        first_day,
        days_total,
        last_event_ts,
        autostart: autostart::is_enabled(),
        lang,
    })
}

fn handle_day(cfg: &ServerConfig, req_day: Option<&str>) -> Result<DayPayload, (u16, String)> {
    let now = cfg.now_ts();
    let td = today_key(Some(now), tz_offset());
    let target_day = match req_day {
        None => td.clone(),
        Some(raw) => {
            let trimmed = raw.trim_start_matches('\u{feff}').trim();
            if parse_day_date(trimmed).is_none() {
                return Err((400, format!("invalid date (expected YYYY-MM-DD): {trimmed}")));
            }
            trimmed.to_string()
        }
    };
    let is_today = target_day == td;
    let (d_start, d_end) = day_bounds(&target_day, tz_offset())
        .ok_or_else(|| (400, format!("invalid date: {target_day}")))?;

    let conn = db::connect(&cfg.data_dir).map_err(|e| (500, e.to_string()))?;
    let user_rules = load_user_rules(&conn).map_err(|e| (500, e.to_string()))?;

    let (win_rows, afk_rows) =
        load_events_range_with_precedence(&conn, d_start - 7_200.0, d_end, 6.0 * 86_400.0)
            .map_err(|e| (500, e.to_string()))?;

    let not_afk: Vec<(f64, f64)> = afk_rows
        .iter()
        .filter(|e| e.status == "not-afk" && e.dur > 0.0)
        .map(|e| (e.ts, e.ts + e.dur))
        .collect();
    let merged_afk = merge_intervals(not_afk, 0.0);

    let mut group_sec: HashMap<&'static str, f64> = HashMap::new();
    let mut cat_sec: BTreeMap<&'static str, f64> = BTreeMap::new();
    let mut top_acc = TopAppsAcc::default();
    let mut top_titles_acc = TopTitlesAcc::default();
    let mut cat_cache: HashMap<(&str, &str), (&'static str, Option<String>, String, String)> =
        HashMap::new();
    let mut tl_pieces: Vec<TimelinePiece> = Vec::new();
    let mut afk_idx = 0usize;
    let mut pieces: Vec<(f64, f64)> = Vec::new();

    for ev in &win_rows {
        if ev.dur <= 0.0 {
            continue;
        }
        let end = ev.ts + ev.dur;
        if end <= d_start || ev.ts >= d_end {
            continue;
        }
        let (cat, site_opt, clean_app, clean_title) = cat_cache
            .entry((ev.app.as_str(), ev.title.as_str()))
            .or_insert_with(|| {
                let (c, s, _af) = categorize_with_rules(&ev.app, &ev.title, &user_rules);
                let ca = clean_rule_value(&ev.app);
                let ct = clean_display_title(&ev.app, &ev.title, MAX_DISPLAY_TITLE_CHARS);
                (c, s, ca, ct)
            });
        let cat = *cat;
        let grp = group_of(cat);
        intersect_intervals(ev.ts, end, &merged_afk, &mut afk_idx, &mut pieces);
        for &(a_s, a_e) in &pieces {
            let cs = a_s.max(d_start);
            let ce = a_e.min(d_end);
            if ce <= cs {
                continue;
            }
            let plen = ce - cs;
            *group_sec.entry(grp).or_insert(0.0) += plen;
            *cat_sec.entry(cat).or_insert(0.0) += plen;
            if cat != "system_idle" {
                let (dname, dkind) = resolve_top_app_display(&ev.app, site_opt.as_deref());
                top_acc.add(dname, dkind, grp, cat, plen);
                top_titles_acc.add(clean_app, clean_title, cat, plen);
                tl_pieces.push(TimelinePiece {
                    start: cs,
                    end: ce,
                    group: grp,
                    display_app: dname.to_string(),
                    item_app: clean_app.clone(),
                    item_title: clean_title.clone(),
                });
            }
        }
    }

    let timeline: Vec<TimelineSeg> = build_timeline_segments(tl_pieces, 5)
        .into_iter()
        .map(|seg| TimelineSeg {
            start: format_hhmm(seg.start, tz_offset()),
            end: format_hhmm(seg.end, tz_offset()),
            group: seg.group,
            app: seg.app,
            active_min: seg.active_min,
            items: seg.items,
        })
        .collect();

    let groups: Vec<GroupTotal> = GROUPS
        .iter()
        .map(|&g| GroupTotal {
            group: g,
            min: py_round_i64(group_sec.get(g).copied().unwrap_or(0.0) / 60.0),
        })
        .collect();

    let day_active_sec: f64 = group_sec.values().copied().sum();
    let groups_min_sum: i64 = groups.iter().map(|g| g.min).sum();
    let mut top_titles_cap = py_round_i64(day_active_sec / 6.0).max(0);
    if groups_min_sum > 0 {
        top_titles_cap = top_titles_cap.min(groups_min_sum * 10);
    }
    let top_titles = top_titles_acc.into_top(15, top_titles_cap);

    let mut cat_vec: Vec<(&'static str, f64)> = cat_sec.into_iter().collect();
    cat_vec.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    let categories: Vec<CategoryTotal> = cat_vec
        .into_iter()
        .filter_map(|(cat, sec)| {
            let m = py_round_i64(sec / 60.0);
            if m >= 1 {
                Some(CategoryTotal {
                    category: cat,
                    group: group_of(cat),
                    min: m,
                })
            } else {
                None
            }
        })
        .collect();

    let top_apps: Vec<TopApp> = top_acc
        .into_top(8)
        .into_iter()
        .filter_map(|e| {
            let m = py_round_i64(e.sec / 60.0);
            if m >= 1 {
                Some(TopApp {
                    name: e.name,
                    group: e.group,
                    min: m,
                    kind: e.kind,
                    category: e.category,
                })
            } else {
                None
            }
        })
        .collect();

    // Current activity: today only, from latest gu-window event if it ended < 10 s ago.
    let current = if is_today {
        load_current_gu_window(
            &conn,
            now,
            cfg.tracker_state.get_recent_audible(now),
            &user_rules,
        )
    } else {
        None
    };

    Ok(DayPayload {
        day: target_day,
        now: format_hhmm(now, tz_offset()),
        current,
        groups,
        categories,
        timeline,
        top_apps,
        top_titles,
    })
}

fn load_current_gu_window(
    conn: &Connection,
    now: f64,
    audible: Option<bool>,
    user_rules: &UserRules,
) -> Option<CurrentActivity> {
    let mut stmt = conn
        .prepare(
            "SELECT ts, dur, app, title FROM events \
             WHERE bucket='gu-window' AND ts <= ?1 \
             ORDER BY ts DESC, id DESC LIMIT 20",
        )
        .ok()?;
    let rows: Vec<(f64, f64, String, String)> = stmt
        .query_map(params![now + 5.0], |r| {
            Ok((
                r.get::<_, f64>(0)?,
                r.get::<_, f64>(1)?,
                r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                r.get::<_, Option<String>>(3)?.unwrap_or_default(),
            ))
        })
        .ok()?
        .filter_map(Result::ok)
        .collect();

    let (wts, wdur, wapp, wtitle) = rows.first()?;
    let end_ts = wts + wdur;
    if (now - end_ts) >= 10.0 {
        return None;
    }

    let (cat, _site, waf) = categorize_with_rules(wapp, wtitle, user_rules);
    let grp = group_of(cat);
    let mut since_ts = *wts;
    for (pw_ts, pw_dur, pw_app, _) in rows.iter().skip(1) {
        if py_strip(&fold(pw_app)) == waf && (since_ts - (pw_ts + pw_dur)) < 60.0 {
            since_ts = *pw_ts;
        } else {
            break;
        }
    }
    let since_min = py_round_i64((now - since_ts) / 60.0).max(0);
    Some(CurrentActivity {
        app: wapp.clone(),
        title: wtitle.clone(),
        category: cat,
        group: grp,
        since_min,
        audible,
    })
}

fn handle_days(
    cfg: &ServerConfig,
    params: &HashMap<String, String>,
) -> Result<Vec<DaysListItem>, (u16, String)> {
    let now = cfg.now_ts();
    let td = today_key(Some(now), tz_offset());

    let to_str = match params.get("to") {
        Some(v) if !v.trim().trim_start_matches('\u{feff}').trim().is_empty() => {
            let d = parse_day_date(v).ok_or_else(|| {
                (
                    400,
                    format!(
                        "invalid 'to' date: {}",
                        v.trim().trim_start_matches('\u{feff}').trim()
                    ),
                )
            })?;
            format_day_date(d)
        }
        _ => td.clone(),
    };
    let from_str = match params.get("from") {
        Some(v) if !v.trim().trim_start_matches('\u{feff}').trim().is_empty() => {
            let d = parse_day_date(v).ok_or_else(|| {
                (
                    400,
                    format!(
                        "invalid 'from' date: {}",
                        v.trim().trim_start_matches('\u{feff}').trim()
                    ),
                )
            })?;
            format_day_date(d)
        }
        _ => shift_day_str(&to_str, -29).unwrap_or_else(|| to_str.clone()),
    };

    let conn = db::connect(&cfg.data_dir).map_err(|e| (500, e.to_string()))?;
    let rows = query_days_range(&conn, Some(&from_str), Some(&to_str))
        .map_err(|e| (500, e.to_string()))?;

    let items = rows
        .into_iter()
        .map(|r| DaysListItem {
            day: r.day,
            active_sec: r.active_sec,
            work_sec: r.work_sec,
            games_sec: r.games_sec,
            video_sec: r.video_sec,
            social_sec: r.social_sec,
            other_sec: r.other_sec,
        })
        .collect();
    Ok(items)
}

fn handle_period(
    cfg: &ServerConfig,
    params: &HashMap<String, String>,
) -> Result<PeriodPayload, (u16, String)> {
    let raw_kind = params.get("kind").map(|s| s.as_str()).unwrap_or("");
    let kind = PeriodKind::parse(raw_kind).ok_or_else(|| {
        (
            400,
            "invalid 'kind' parameter (expected 'week' or 'month')".to_string(),
        )
    })?;

    let now = cfg.now_ts();
    let td_str = today_key(Some(now), tz_offset());
    let td_date = parse_day_date(&td_str)
        .ok_or_else(|| (500, "failed to resolve current day".to_string()))?;

    let anchor_date = match params
        .get("d")
        .map(|s| s.trim_start_matches('\u{feff}').trim())
    {
        Some(v) if !v.is_empty() => parse_day_date(v)
            .ok_or_else(|| (400, format!("invalid date (expected YYYY-MM-DD): {v}")))?,
        _ => td_date,
    };

    let bounds = period_bounds(kind, anchor_date);
    let from_str = format_day_date(bounds.from);
    let to_str = format_day_date(bounds.to);
    let prev_from_str = format_day_date(bounds.prev_from);

    let conn = db::connect(&cfg.data_dir).map_err(|e| (500, e.to_string()))?;

    let eff_to_date = if bounds.from <= td_date {
        Some(if bounds.to < td_date {
            bounds.to
        } else {
            td_date
        })
    } else {
        None
    };
    let eff_to_str = eff_to_date.map(format_day_date);

    let cur_rows = match eff_to_str.as_deref() {
        Some(et) => query_days_range(&conn, Some(&from_str), Some(et))
            .map_err(|e| (500, e.to_string()))?,
        None => Vec::new(),
    };
    let row_by_day: HashMap<&str, &crate::metrics::DayRow> =
        cur_rows.iter().map(|r| (r.day.as_str(), r)).collect();

    let mut days = Vec::new();
    let mut active_sum = 0.0_f64;
    let mut group_sum = [0.0_f64; 5];
    let mut days_with_data = 0usize;
    let mut busiest_day: Option<BusiestDay> = None;

    let mut cur = bounds.from;
    while cur <= bounds.to {
        let d_str = format_day_date(cur);
        if cur <= td_date {
            if let Some(row) = row_by_day.get(d_str.as_str()) {
                active_sum += row.active_sec;
                group_sum[0] += row.work_sec;
                group_sum[1] += row.games_sec;
                group_sum[2] += row.video_sec;
                group_sum[3] += row.social_sec;
                group_sum[4] += row.other_sec;
                if row.active_sec > 0.0 {
                    days_with_data += 1;
                    let is_busier = match &busiest_day {
                        Some(b) => row.active_sec > b.active_sec,
                        None => true,
                    };
                    if is_busier {
                        busiest_day = Some(BusiestDay {
                            day: d_str.clone(),
                            active_sec: round2(row.active_sec),
                        });
                    }
                }
                days.push(DaysListItem {
                    day: d_str,
                    active_sec: row.active_sec,
                    work_sec: row.work_sec,
                    games_sec: row.games_sec,
                    video_sec: row.video_sec,
                    social_sec: row.social_sec,
                    other_sec: row.other_sec,
                });
            } else {
                days.push(DaysListItem {
                    day: d_str,
                    active_sec: 0.0,
                    work_sec: 0.0,
                    games_sec: 0.0,
                    video_sec: 0.0,
                    social_sec: 0.0,
                    other_sec: 0.0,
                });
            }
        } else {
            days.push(DaysListItem {
                day: d_str,
                active_sec: 0.0,
                work_sec: 0.0,
                games_sec: 0.0,
                video_sec: 0.0,
                social_sec: 0.0,
                other_sec: 0.0,
            });
        }
        cur += chrono::Duration::days(1);
    }

    let prev_rows = if bounds.prev_from <= td_date {
        let prev_eff_to = format_day_date(if bounds.prev_to < td_date {
            bounds.prev_to
        } else {
            td_date
        });
        query_days_range(&conn, Some(&prev_from_str), Some(&prev_eff_to))
            .map_err(|e| (500, e.to_string()))?
    } else {
        Vec::new()
    };

    let mut prev_active_sum = 0.0_f64;
    let mut prev_group_sum = [0.0_f64; 5];
    for r in &prev_rows {
        prev_active_sum += r.active_sec;
        prev_group_sum[0] += r.work_sec;
        prev_group_sum[1] += r.games_sec;
        prev_group_sum[2] += r.video_sec;
        prev_group_sum[3] += r.social_sec;
        prev_group_sum[4] += r.other_sec;
    }

    let active_sec = round2(active_sum);
    let prev_active_sec = round2(prev_active_sum);
    let avg_active_sec = round2(period_avg_active_sec(
        active_sec,
        bounds.from,
        bounds.to,
        td_date,
    ));

    let groups: Vec<PeriodGroup> = GROUPS
        .iter()
        .enumerate()
        .map(|(i, &g)| PeriodGroup {
            group: g,
            sec: round2(group_sum[i]),
            prev_sec: round2(prev_group_sum[i]),
        })
        .collect();

    let mut categories: Vec<PeriodCategory> = match eff_to_str.as_deref() {
        Some(et) => query_day_cat_range(&conn, &from_str, et)
            .map_err(|e| (500, e.to_string()))?
            .into_iter()
            .filter_map(|(cat, sec)| {
                let s = round2(sec);
                if s > 0.0 {
                    let grp = group_of(&cat);
                    Some(PeriodCategory {
                        category: cat,
                        group: grp,
                        sec: s,
                    })
                } else {
                    None
                }
            })
            .collect(),
        None => Vec::new(),
    };
    categories.sort_by(|a, b| {
        b.sec
            .total_cmp(&a.sec)
            .then_with(|| a.category.cmp(&b.category))
    });

    let top_apps: Vec<PeriodTopApp> = match eff_to_str.as_deref() {
        Some(et) => {
            let (range_start, _) = day_bounds(&from_str, tz_offset())
                .ok_or_else(|| (500, format!("invalid start day: {from_str}")))?;
            let (_, range_end) = day_bounds(et, tz_offset())
                .ok_or_else(|| (500, format!("invalid end day: {et}")))?;
            let user_rules = load_user_rules(&conn).map_err(|e| (500, e.to_string()))?;
            compute_top_apps_range(&conn, range_start, range_end, &user_rules, 10)
                .map_err(|e| (500, e.to_string()))?
                .into_iter()
                .filter_map(|e| {
                    let s = round2(e.sec);
                    if s > 0.0 {
                        Some(PeriodTopApp {
                            name: e.name,
                            group: e.group,
                            sec: s,
                        })
                    } else {
                        None
                    }
                })
                .collect()
        }
        None => Vec::new(),
    };

    Ok(PeriodPayload {
        kind: bounds.kind,
        from: from_str,
        to: to_str,
        label: bounds.label,
        active_sec,
        days_with_data,
        avg_active_sec,
        groups,
        prev_active_sec,
        days,
        categories,
        top_apps,
        busiest_day,
    })
}

fn fmt_csv_f64(v: f64) -> String {
    if v.fract() == 0.0 {
        format!("{v:.1}")
    } else {
        format!("{v}")
    }
}

fn handle_export_csv(cfg: &ServerConfig) -> Result<Vec<u8>, (u16, String)> {
    let conn = db::connect(&cfg.data_dir).map_err(|e| (500, e.to_string()))?;
    let rows = query_days_range(&conn, None, None).map_err(|e| (500, e.to_string()))?;

    let mut out = String::with_capacity(rows.len() * 120 + 256);
    out.push('\u{feff}');
    out.push_str(
        "day,active_sec,raw_sec,work_sec,games_sec,video_sec,social_sec,other_sec,\
         youtube_raw_sec,lol_matches,last_active_min,first_active_min,longest_work_min,\
         daywork_sec,longest_nonstop_min,switches\r\n",
    );
    for r in rows {
        let last_m = r.last_active_min.map(fmt_csv_f64).unwrap_or_default();
        let first_m = r.first_active_min.map(fmt_csv_f64).unwrap_or_default();
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}\r\n",
            r.day,
            fmt_csv_f64(r.active_sec),
            fmt_csv_f64(r.raw_sec),
            fmt_csv_f64(r.work_sec),
            fmt_csv_f64(r.games_sec),
            fmt_csv_f64(r.video_sec),
            fmt_csv_f64(r.social_sec),
            fmt_csv_f64(r.other_sec),
            fmt_csv_f64(r.youtube_raw_sec),
            r.lol_matches,
            last_m,
            first_m,
            fmt_csv_f64(r.longest_work_min),
            fmt_csv_f64(r.daywork_sec),
            fmt_csv_f64(r.longest_nonstop_min),
            r.switches
        ));
    }
    Ok(out.into_bytes())
}

fn content_type_for_path(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if lower.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if lower.ends_with(".js") {
        "application/javascript; charset=utf-8"
    } else if lower.ends_with(".svg") {
        "image/svg+xml"
    } else if lower.ends_with(".ico") {
        "image/x-icon"
    } else if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".json") {
        "application/json; charset=utf-8"
    } else {
        "application/octet-stream"
    }
}

fn safe_rel_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim_start_matches('/');
    let rel = if trimmed.is_empty() {
        "index.html"
    } else {
        trimmed
    };
    let p = Path::new(rel);
    let mut clean = PathBuf::new();
    for comp in p.components() {
        match comp {
            Component::Normal(seg) => clean.push(seg),
            Component::CurDir => {}
            _ => return None,
        }
    }
    if clean.as_os_str().is_empty() {
        clean.push("index.html");
    }
    Some(clean)
}

fn serve_static(req: Request, cfg: &ServerConfig, path: &str) {
    let Some(rel) = safe_rel_path(path) else {
        respond_error(req, 400, "invalid path");
        return;
    };
    let rel_str = rel.to_string_lossy().replace('\\', "/");

    let bytes = if let Some(ref web_dir) = cfg.web_dir {
        let full = web_dir.join(&rel);
        match fs::read(&full) {
            Ok(b) => b,
            Err(_) => {
                respond_error(req, 404, "not found");
                return;
            }
        }
    } else if let Some(file) = EMBEDDED_UI.get_file(&rel_str) {
        file.contents().to_vec()
    } else {
        respond_error(req, 404, "not found");
        return;
    };

    let ct = content_type_for_path(&rel_str);
    let resp = Response::from_data(bytes)
        .with_status_code(StatusCode(200))
        .with_header(content_type_header(ct))
        .with_header(no_store_header());
    let _ = req.respond(resp);
}

fn handle_uncategorized(
    cfg: &ServerConfig,
    params: &HashMap<String, String>,
) -> Result<crate::metrics::UncategorizedResult, (u16, String)> {
    let days: i64 = match params.get("days") {
        Some(raw) if !raw.is_empty() => {
            let trimmed = raw.trim_start_matches('\u{feff}').trim();
            let n = trimmed
                .parse::<i64>()
                .map_err(|_| (400, format!("invalid 'days' parameter: {trimmed}")))?;
            if !(1..=3650).contains(&n) {
                return Err((400, "days must be between 1 and 3650".to_string()));
            }
            n
        }
        _ => 30,
    };

    let now = cfg.now_ts();
    let td = today_key(Some(now), tz_offset());
    let from_day = shift_day_str(&td, -(days - 1))
        .ok_or_else(|| (400, format!("invalid day range for days={days}")))?;
    let (start_ts, _) =
        day_bounds(&from_day, tz_offset()).ok_or_else(|| (500, "bad start day".into()))?;
    let (_, end_ts) =
        day_bounds(&td, tz_offset()).ok_or_else(|| (500, "bad end day".into()))?;

    let conn = db::connect(&cfg.data_dir).map_err(|e| (500, e.to_string()))?;
    compute_uncategorized(&conn, start_ts, end_ts).map_err(|e| (500, e.to_string()))
}

fn handle_rules_list(cfg: &ServerConfig) -> Result<Vec<crate::metrics::CatRule>, (u16, String)> {
    let conn = db::connect(&cfg.data_dir).map_err(|e| (500, e.to_string()))?;
    load_cat_rules(&conn).map_err(|e| (500, e.to_string()))
}

fn handle_rules_upsert(
    cfg: &ServerConfig,
    body: UpsertRuleBody,
) -> Result<(i64, usize), (u16, String)> {
    let kind = canonical_rule_kind(&body.kind)
        .ok_or_else(|| (400, "kind must be 'app', 'site', or 'title'".to_string()))?;
    let value = clean_rule_value(&body.value);
    if value.is_empty() {
        return Err((400, "value must not be empty".to_string()));
    }
    if value.chars().count() > 500 {
        return Err((400, "value is too long (max 500 chars)".to_string()));
    }
    let category = canonical_category(&body.category)
        .ok_or_else(|| (400, format!("unknown category: {}", body.category.trim())))?;

    let _guard = cfg
        .recompute_lock
        .lock()
        .map_err(|_| (500, "recompute lock poisoned".to_string()))?;
    let mut conn = db::connect(&cfg.data_dir).map_err(|e| (500, e.to_string()))?;
    let id = upsert_cat_rule(&mut conn, kind, &value, category, cfg.now_ts())
        .map_err(|e| (500, e.to_string()))?;
    let out = recompute_all_days(&mut conn, tz_offset())
        .map_err(|e| (500, e.to_string()))?;
    Ok((id, out.days.len()))
}

fn handle_rules_delete(cfg: &ServerConfig, body: DeleteRuleBody) -> Result<usize, (u16, String)> {
    if body.id <= 0 {
        return Err((400, "id must be a positive integer".to_string()));
    }
    let _guard = cfg
        .recompute_lock
        .lock()
        .map_err(|_| (500, "recompute lock poisoned".to_string()))?;
    let mut conn = db::connect(&cfg.data_dir).map_err(|e| (500, e.to_string()))?;
    let deleted = delete_cat_rule(&conn, body.id).map_err(|e| (500, e.to_string()))?;
    if !deleted {
        return Err((400, format!("rule id {} not found", body.id)));
    }
    let out = recompute_all_days(&mut conn, tz_offset())
        .map_err(|e| (500, e.to_string()))?;
    Ok(out.days.len())
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SearchSignature {
    data_dir: PathBuf,
    event_count: i64,
    own_spans_count: i64,
}

struct CachedSearchIndex {
    sig: SearchSignature,
    built_at: Instant,
    index: SearchIndex,
}

fn read_search_signature(conn: &Connection, data_dir: &Path) -> Result<SearchSignature, String> {
    conn.query_row(
        "SELECT \
            (SELECT COUNT(*) FROM events), \
            (SELECT COUNT(*) FROM own_spans)",
        [],
        |r| {
            Ok(SearchSignature {
                data_dir: data_dir.to_path_buf(),
                event_count: r.get::<_, i64>(0)?,
                own_spans_count: r.get::<_, i64>(1)?,
            })
        },
    )
    .map_err(|e| e.to_string())
}

fn handle_search(
    cfg: &ServerConfig,
    params: &HashMap<String, String>,
    search_cache: Option<&Mutex<Option<CachedSearchIndex>>>,
) -> Result<SearchResult, (u16, String)> {
    let t0 = Instant::now();

    let raw_q = params.get("q").map(|s| s.as_str()).unwrap_or("");
    let (q_clean, terms) = parse_search_terms(raw_q).map_err(|e| (400, e))?;

    let from_day = match params
        .get("from")
        .map(|s| s.trim().trim_start_matches('\u{feff}').trim())
    {
        Some(v) if !v.is_empty() => {
            let d = parse_day_date(v)
                .ok_or_else(|| (400, format!("invalid 'from' date (expected YYYY-MM-DD): {v}")))?;
            Some(format_day_date(d))
        }
        _ => None,
    };
    let to_day = match params
        .get("to")
        .map(|s| s.trim().trim_start_matches('\u{feff}').trim())
    {
        Some(v) if !v.is_empty() => {
            let d = parse_day_date(v)
                .ok_or_else(|| (400, format!("invalid 'to' date (expected YYYY-MM-DD): {v}")))?;
            Some(format_day_date(d))
        }
        _ => None,
    };
    if let (Some(f), Some(t)) = (&from_day, &to_day) {
        if f > t {
            return Err((400, "'from' date must be <= 'to' date".to_string()));
        }
    }

    let from_ts = match &from_day {
        Some(d) => Some(
            day_bounds(d, tz_offset())
                .ok_or_else(|| (400, format!("invalid 'from' date: {d}")))?
                .0,
        ),
        None => None,
    };
    let to_ts = match &to_day {
        Some(d) => Some(
            day_bounds(d, tz_offset())
                .ok_or_else(|| (400, format!("invalid 'to' date: {d}")))?
                .1,
        ),
        None => None,
    };

    let conn = db::connect(&cfg.data_dir).map_err(|e| (500, e.to_string()))?;
    let user_rules = load_user_rules(&conn).map_err(|e| (500, e.to_string()))?;
    let sig = read_search_signature(&conn, &cfg.data_dir).map_err(|e| (500, e))?;

    let mut res = if let Some(cache_mtx) = search_cache {
        let mut guard = cache_mtx
            .lock()
            .map_err(|_| (500, "search cache poisoned".to_string()))?;
        let need_rebuild = match guard.as_ref() {
            None => true,
            Some(c) => {
                let age = c.built_at.elapsed();
                c.sig.data_dir != sig.data_dir
                    || age >= Duration::from_secs(SEARCH_CACHE_MAX_AGE_SECS)
                    || (age >= Duration::from_secs(SEARCH_CACHE_MIN_REFRESH_SECS)
                        && c.sig != sig)
            }
        };
        if need_rebuild {
            // Drop old ~60 MB index before allocating the new one to avoid 2x peak RAM.
            *guard = None;
            let index = SearchIndex::from_db(&conn).map_err(|e| (500, e.to_string()))?;
            *guard = Some(CachedSearchIndex {
                sig,
                built_at: Instant::now(),
                index,
            });
        }
        let index = &guard.as_ref().unwrap().index;
        index.search(
            &q_clean,
            &terms,
            from_ts,
            to_ts,
            tz_offset(),
            &user_rules,
        )
    } else {
        let index = SearchIndex::from_db(&conn).map_err(|e| (500, e.to_string()))?;
        index.search(
            &q_clean,
            &terms,
            from_ts,
            to_ts,
            tz_offset(),
            &user_rules,
        )
    };
    res.took_ms = t0.elapsed().as_millis() as u64;
    Ok(res)
}

fn handle_request(
    mut req: Request,
    cfg: &ServerConfig,
    search_cache: Option<&Mutex<Option<CachedSearchIndex>>>,
) {
    let method = req.method().clone();
    let url = req.url().to_string();
    let (path, params) = parse_url(&url);
    match (method, path) {
        (Method::Post, "/api/clientlog") => {
            let mut raw = Vec::new();
            let _ = req
                .as_reader()
                .take(MAX_CLIENTLOG_BYTES as u64)
                .read_to_end(&mut raw);
            let body = String::from_utf8_lossy(&raw);
            let cleaned = body.trim().trim_start_matches('\u{feff}').trim();
            log_line("ui", &cleaned.chars().take(600).collect::<String>());
            respond_json(req, 200, &serde_json::json!({"ok": true}));
        }
        (Method::Get, "/api/status") => match handle_status(cfg) {
            Ok(res) => respond_json(req, 200, &res),
            Err((code, msg)) => respond_error(req, code, &msg),
        },
        (Method::Get, "/api/search") => match handle_search(cfg, &params, search_cache) {
            Ok(res) => respond_json(req, 200, &res),
            Err((code, msg)) => respond_error(req, code, &msg),
        },
        (Method::Get, "/api/categories") => {
            respond_json(req, 200, &CATEGORIES);
        }
        (Method::Get, "/api/uncategorized") => match handle_uncategorized(cfg, &params) {
            Ok(res) => respond_json(req, 200, &res),
            Err((code, msg)) => respond_error(req, code, &msg),
        },
        (Method::Get, "/api/rules") => match handle_rules_list(cfg) {
            Ok(res) => respond_json(req, 200, &res),
            Err((code, msg)) => respond_error(req, code, &msg),
        },
        (Method::Post, "/api/rules") => {
            let body: UpsertRuleBody = match read_json_body(&mut req) {
                Ok(b) => b,
                Err(msg) => {
                    respond_error(req, 400, &msg);
                    return;
                }
            };
            match handle_rules_upsert(cfg, body) {
                Ok((id, days_recomputed)) => {
                    #[derive(Serialize)]
                    struct Resp {
                        ok: bool,
                        id: i64,
                        days_recomputed: usize,
                    }
                    respond_json(
                        req,
                        200,
                        &Resp {
                            ok: true,
                            id,
                            days_recomputed,
                        },
                    );
                }
                Err((code, msg)) => respond_error(req, code, &msg),
            }
        }
        (Method::Post, "/api/rules/delete") => {
            let body: DeleteRuleBody = match read_json_body(&mut req) {
                Ok(b) => b,
                Err(msg) => {
                    respond_error(req, 400, &msg);
                    return;
                }
            };
            match handle_rules_delete(cfg, body) {
                Ok(days_recomputed) => {
                    #[derive(Serialize)]
                    struct Resp {
                        ok: bool,
                        days_recomputed: usize,
                    }
                    respond_json(
                        req,
                        200,
                        &Resp {
                            ok: true,
                            days_recomputed,
                        },
                    );
                }
                Err((code, msg)) => respond_error(req, code, &msg),
            }
        }
        (Method::Get, "/api/today") => match handle_day(cfg, None) {
            Ok(res) => respond_json(req, 200, &res),
            Err((code, msg)) => respond_error(req, code, &msg),
        },
        (Method::Get, "/api/day") => {
            let Some(d) = params.get("d").map(|s| s.as_str()).filter(|s| !s.is_empty()) else {
                respond_error(req, 400, "missing query parameter 'd' (YYYY-MM-DD)");
                return;
            };
            match handle_day(cfg, Some(d)) {
                Ok(res) => respond_json(req, 200, &res),
                Err((code, msg)) => respond_error(req, code, &msg),
            }
        }
        (Method::Get, "/api/days") => match handle_days(cfg, &params) {
            Ok(res) => respond_json(req, 200, &res),
            Err((code, msg)) => respond_error(req, code, &msg),
        },
        (Method::Get, "/api/period") => match handle_period(cfg, &params) {
            Ok(res) => respond_json(req, 200, &res),
            Err((code, msg)) => respond_error(req, code, &msg),
        },
        (Method::Get, "/api/export.csv") => match handle_export_csv(cfg) {
            Ok(bytes) => {
                let resp = Response::from_data(bytes)
                    .with_status_code(StatusCode(200))
                    .with_header(content_type_header("text/csv; charset=utf-8"))
                    .with_header(
                        Header::from_bytes(
                            "Content-Disposition",
                            "attachment; filename=\"growthup-days.csv\"",
                        )
                        .unwrap(),
                    )
                    .with_header(no_store_header());
                let _ = req.respond(resp);
            }
            Err((code, msg)) => respond_error(req, code, &msg),
        },
        (Method::Post, "/api/pause") => {
            let body: PauseBody = match read_json_body(&mut req) {
                Ok(b) => b,
                Err(msg) => {
                    respond_error(req, 400, &msg);
                    return;
                }
            };
            if !body.minutes.is_finite() || body.minutes < 0.0 || body.minutes > 1440.0 {
                respond_error(req, 400, "minutes must be between 0 and 1440");
                return;
            }
            let paused_until = if body.minutes == 0.0 {
                None
            } else {
                Some(cfg.now_ts() + body.minutes * 60.0)
            };
            match db::connect(&cfg.data_dir) {
                Ok(conn) => {
                    if let Err(e) = write_paused_until_to_db(&conn, paused_until) {
                        respond_error(req, 500, &e.to_string());
                        return;
                    }
                    cfg.tracker_state.set_paused_until(paused_until);
                    #[derive(Serialize)]
                    struct Resp {
                        ok: bool,
                        paused_until: Option<f64>,
                    }
                    respond_json(req, 200, &Resp { ok: true, paused_until });
                }
                Err(e) => respond_error(req, 500, &e.to_string()),
            }
        }
        (Method::Post, "/api/autostart") => {
            let body: AutostartBody = match read_json_body(&mut req) {
                Ok(b) => b,
                Err(msg) => {
                    respond_error(req, 400, &msg);
                    return;
                }
            };
            match autostart::set_enabled(body.on) {
                Ok(on) => {
                    #[derive(Serialize)]
                    struct Resp {
                        ok: bool,
                        autostart: bool,
                    }
                    respond_json(req, 200, &Resp { ok: true, autostart: on });
                }
                Err(e) => respond_error(req, 500, &e),
            }
        }
        (Method::Post, "/api/lang") => {
            let body: LangBody = match read_json_body(&mut req) {
                Ok(b) => b,
                Err(msg) => {
                    respond_error(req, 400, &msg);
                    return;
                }
            };
            let lang = body.lang.trim().to_lowercase();
            if lang != "en" && lang != "tr" {
                respond_error(req, 400, "lang must be 'en' or 'tr'");
                return;
            }
            match db::connect(&cfg.data_dir) {
                Ok(conn) => {
                    if let Err(e) = conn.execute(
                        "INSERT OR REPLACE INTO meta(key, value) VALUES ('lang', ?1)",
                        params![lang],
                    ) {
                        respond_error(req, 500, &e.to_string());
                        return;
                    }
                    #[derive(Serialize)]
                    struct Resp {
                        ok: bool,
                        lang: String,
                    }
                    respond_json(req, 200, &Resp { ok: true, lang });
                }
                Err(e) => respond_error(req, 500, &e.to_string()),
            }
        }
        (Method::Post, "/api/import-aw") => match db::connect(&cfg.data_dir) {
            Ok(mut conn) => {
                match aw_import::import_aw_rest(&mut conn, AW_REST_BASE, &cfg.recompute_lock) {
                Ok(stats) => {
                    #[derive(Serialize)]
                    struct Resp {
                        ok: bool,
                        win_events: usize,
                        afk_events: usize,
                        days_recomputed: usize,
                        buckets: Vec<String>,
                    }
                    respond_json(
                        req,
                        200,
                        &Resp {
                            ok: true,
                            win_events: stats.win_events,
                            afk_events: stats.afk_events,
                            days_recomputed: stats.days_recomputed,
                            buckets: stats.buckets,
                        },
                    );
                }
                Err(msg) => {
                    log_line("import-aw", &msg);
                    respond_error(req, 502, &msg);
                }
            }
            }
            Err(e) => respond_error(req, 500, &e.to_string()),
        },
        (Method::Get, p) if p.starts_with("/api/") => {
            respond_error(req, 404, "unknown API endpoint");
        }
        (_, p) if p.starts_with("/api/") => {
            respond_error(req, 404, "unknown API endpoint or method");
        }
        (Method::Get, p) => serve_static(req, cfg, p),
        _ => respond_error(req, 405, "method not allowed"),
    }
}

fn spawn_recompute_worker(cfg: ServerConfig) -> JoinHandle<()> {
    thread::Builder::new()
        .name("gu-recompute".to_string())
        .spawn(move || {
            log_line("recompute", "worker started");
            let mut last_backup_err: Option<Instant> = None;
            while !cfg.stop.load(Ordering::Relaxed) {
                let start = Instant::now();
                let now = cfg.now_ts();
                let td = today_key(Some(now), tz_offset());
                let mut targets = HashSet::new();
                targets.insert(td.clone());
                if let Some(yd) = shift_day_str(&td, -1) {
                    targets.insert(yd);
                }
                match db::connect(&cfg.data_dir) {
                    Ok(mut conn) => {
                        let recomp_ok = {
                            match cfg.recompute_lock.lock() {
                                Ok(_guard) => {
                                    match recompute_days_subset(
                                        &mut conn,
                                        &targets,
                                        tz_offset(),
                                    ) {
                                        Ok(_) => true,
                                        Err(e) => {
                                            log_line("recompute", &format!("error: {e}"));
                                            false
                                        }
                                    }
                                }
                                Err(_) => {
                                    log_line("recompute", "error: recompute lock poisoned");
                                    false
                                }
                            }
                        };
                        let backup_allowed = last_backup_err
                            .map(|t| t.elapsed() >= Duration::from_secs(BACKUP_RETRY_BACKOFF_SECS))
                            .unwrap_or(true);
                        if recomp_ok && backup_allowed {
                            match db::daily_backup(&conn, &cfg.data_dir, &td) {
                                Ok(true) => {
                                    last_backup_err = None;
                                    log_line("backup", &format!("wrote backups/growth-{td}.db"));
                                }
                                Ok(false) => {
                                    last_backup_err = None;
                                }
                                Err(e) => {
                                    last_backup_err = Some(Instant::now());
                                    log_line("backup", &format!("error: {e}"));
                                }
                            }
                        }
                    }
                    Err(e) => log_line("recompute", &format!("db open error: {e}")),
                }

                while !cfg.stop.load(Ordering::Relaxed)
                    && start.elapsed() < Duration::from_secs(60)
                {
                    thread::sleep(Duration::from_millis(250));
                }
            }
            log_line("recompute", "worker stopped");
        })
        .expect("failed to spawn recompute thread")
}

fn try_acquire_slot(counter: &AtomicUsize, max: usize) -> bool {
    let mut cur = counter.load(Ordering::Relaxed);
    loop {
        if cur >= max {
            return false;
        }
        match counter.compare_exchange_weak(cur, cur + 1, Ordering::AcqRel, Ordering::Relaxed) {
            Ok(_) => return true,
            Err(next) => cur = next,
        }
    }
}

struct ActiveReqGuard(Arc<AtomicUsize>);

impl Drop for ActiveReqGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Start HTTP server and optional 60 s recompute worker on background threads.
pub fn start(cfg: ServerConfig) -> Result<(JoinHandle<()>, Option<JoinHandle<()>>), String> {
    let addr = format!("127.0.0.1:{}", cfg.port);
    let server =
        Server::http(&addr).map_err(|e| format!("failed to bind HTTP server on {addr}: {e}"))?;
    log_line("server", &format!("listening on http://{addr}"));

    let worker = if cfg.run_recompute_worker && cfg.frozen_now.is_none() {
        Some(spawn_recompute_worker(cfg.clone()))
    } else {
        None
    };

    let http_handle = thread::Builder::new()
        .name("gu-http".to_string())
        .spawn(move || {
            let search_cache: Arc<Mutex<Option<CachedSearchIndex>>> = Default::default();
            let active_reqs = Arc::new(AtomicUsize::new(0));
            // The index holds every event (~60 MB); drop it when search has been idle for 2 min.
            let mut last_search = std::time::Instant::now();
            while !cfg.stop.load(Ordering::Relaxed) {
                if last_search.elapsed() > Duration::from_secs(120) {
                    if let Ok(mut g) = search_cache.try_lock() {
                        *g = None;
                    }
                }
                match server.recv_timeout(Duration::from_millis(250)) {
                    Ok(Some(req)) => {
                        // Backpressure: wait up to 20 s for a free slot instead of rejecting (a dropped rule save is worse than a short wait).
                        let wait_start = Instant::now();
                        let mut got = try_acquire_slot(&active_reqs, MAX_CONCURRENT_REQUESTS);
                        while !got && wait_start.elapsed() < Duration::from_secs(20) {
                            thread::sleep(Duration::from_millis(10));
                            got = try_acquire_slot(&active_reqs, MAX_CONCURRENT_REQUESTS);
                        }
                        if !got {
                            respond_error(req, 503, "server busy");
                            continue;
                        }
                        let guard = ActiveReqGuard(active_reqs.clone());
                        // One short thread per request (bounded), so a slow cold-disk query never blocks the rest of the page.
                        let c = cfg.clone();
                        let sc = if req.url().starts_with("/api/search") {
                            last_search = std::time::Instant::now();
                            Some(search_cache.clone())
                        } else {
                            None
                        };
                        if let Err(e) = thread::Builder::new().name("gu-req".to_string()).spawn(move || {
                            let _guard = guard;
                            handle_request(req, &c, sc.as_deref());
                        }) {
                            log_line("server", &format!("failed to spawn request thread: {e}"));
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        log_line("server", &format!("recv error: {e}"));
                        thread::sleep(Duration::from_millis(200));
                    }
                }
            }
            log_line("server", "stopped");
        })
        .map_err(|e| format!("failed to spawn HTTP thread: {e}"))?;

    Ok((http_handle, worker))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    fn test_cfg(dir: PathBuf, frozen_now: f64) -> ServerConfig {
        ServerConfig {
            data_dir: dir,
            port: 0,
            web_dir: None,
            frozen_now: Some(frozen_now),
            tracker_state: Arc::new(TrackerState::new(false, None)),
            stop: Arc::new(AtomicBool::new(false)),
            run_recompute_worker: false,
            recompute_lock: Arc::new(Mutex::new(())),
        }
    }

    #[test]
    fn test_recompute_lock_serializes_concurrent_rule_upserts() {
        let dir = std::env::temp_dir().join(format!(
            "gu-recomp-ord-{}-{}",
            std::process::id(),
            now_unix_f64() as u64
        ));
        let _ = fs::remove_dir_all(&dir);
        let conn = db::init(&dir).unwrap();

        let (d_start, _) = day_bounds("2026-12-01", tz_offset()).unwrap();
        conn.execute(
            "INSERT INTO events(bucket, id, ts, dur, app, title, status) VALUES \
             ('win', 1, ?1, 3600.0, 'alpha_tool.exe', 'Alpha', NULL), \
             ('win', 2, ?2, 3600.0, 'beta_game.exe', 'Beta', NULL), \
             ('afk', 1, ?1, 7200.0, NULL, NULL, 'not-afk')",
            params![d_start + 3600.0, d_start + 7200.0],
        )
        .unwrap();
        drop(conn);

        let cfg = test_cfg(dir.clone(), d_start + 10_000.0);
        let barrier = Arc::new(Barrier::new(2));

        let c1 = cfg.clone();
        let b1 = barrier.clone();
        let h1 = thread::spawn(move || {
            b1.wait();
            handle_rules_upsert(
                &c1,
                UpsertRuleBody {
                    kind: "app".to_string(),
                    value: "alpha_tool.exe".to_string(),
                    category: "work_ai_dev".to_string(),
                },
            )
        });

        let c2 = cfg.clone();
        let b2 = barrier.clone();
        let h2 = thread::spawn(move || {
            b2.wait();
            handle_rules_upsert(
                &c2,
                UpsertRuleBody {
                    kind: "app".to_string(),
                    value: "beta_game.exe".to_string(),
                    category: "games".to_string(),
                },
            )
        });

        assert!(h1.join().unwrap().is_ok());
        assert!(h2.join().unwrap().is_ok());

        let conn = db::connect(&dir).unwrap();
        let row = crate::metrics::query_day_row(&conn, "2026-12-01")
            .unwrap()
            .expect("2026-12-01 row must exist");
        assert!((row.work_sec - 3600.0).abs() < 1e-3, "work_sec={}", row.work_sec);
        assert!((row.games_sec - 3600.0).abs() < 1e-3, "games_sec={}", row.games_sec);
        assert!((row.other_sec - 0.0).abs() < 1e-3, "other_sec={}", row.other_sec);

        drop(conn);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_handle_days_strips_bom_and_spaces_from_dates() {
        let dir = std::env::temp_dir().join(format!(
            "gu-days-bom-{}-{}",
            std::process::id(),
            now_unix_f64() as u64
        ));
        let _ = fs::remove_dir_all(&dir);
        let conn = db::init(&dir).unwrap();
        for d in ["2026-12-01", "2026-12-02", "2026-12-03"] {
            conn.execute(
                "INSERT INTO days(day, active_sec) VALUES (?1, 1200.0)",
                params![d],
            )
            .unwrap();
        }
        drop(conn);

        let (d_start, _) = day_bounds("2026-12-03", tz_offset()).unwrap();
        let cfg = test_cfg(dir.clone(), d_start + 3600.0);

        let mut p = HashMap::new();
        p.insert("from".to_string(), "\u{feff}2026-12-01".to_string());
        p.insert("to".to_string(), " \u{feff} 2026-12-03 ".to_string());
        let rows = handle_days(&cfg, &p).unwrap();
        let got: Vec<&str> = rows.iter().map(|r| r.day.as_str()).collect();
        assert_eq!(got, vec!["2026-12-01", "2026-12-02", "2026-12-03"]);

        // Also check /api/status includes `today` matching frozen_now (#7)
        let st = handle_status(&cfg).unwrap();
        assert_eq!(st.today, "2026-12-03");

        let _ = fs::remove_dir_all(&dir);
    }
}
