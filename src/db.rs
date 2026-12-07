use std::error::Error;
use std::fs;
use std::path::Path;
use std::time::Duration;

use rusqlite::{params, Connection};

use crate::timeutil::{today_key, tz_offset};

const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT
);
CREATE TABLE IF NOT EXISTS events (
    bucket TEXT NOT NULL,
    id INTEGER NOT NULL,
    ts REAL NOT NULL,
    dur REAL NOT NULL,
    app TEXT,
    title TEXT,
    status TEXT,
    PRIMARY KEY (bucket, id)
);
CREATE INDEX IF NOT EXISTS idx_events_bucket_ts ON events(bucket, ts);
CREATE TABLE IF NOT EXISTS days (
    day TEXT PRIMARY KEY,
    active_sec REAL NOT NULL DEFAULT 0,
    raw_sec REAL NOT NULL DEFAULT 0,
    work_sec REAL NOT NULL DEFAULT 0,
    games_sec REAL NOT NULL DEFAULT 0,
    video_sec REAL NOT NULL DEFAULT 0,
    social_sec REAL NOT NULL DEFAULT 0,
    other_sec REAL NOT NULL DEFAULT 0,
    youtube_raw_sec REAL NOT NULL DEFAULT 0,
    lol_matches INTEGER NOT NULL DEFAULT 0,
    last_active_min REAL,
    first_active_min REAL,
    longest_work_min REAL NOT NULL DEFAULT 0,
    daywork_sec REAL NOT NULL DEFAULT 0,
    longest_nonstop_min REAL NOT NULL DEFAULT 0,
    switches INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS day_cat (
    day TEXT NOT NULL,
    category TEXT NOT NULL,
    active_sec REAL NOT NULL DEFAULT 0,
    raw_sec REAL NOT NULL DEFAULT 0,
    PRIMARY KEY (day, category)
);
CREATE TABLE IF NOT EXISTS manual_habits (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL,
    emoji TEXT NOT NULL,
    xp INTEGER NOT NULL,
    group_name TEXT NOT NULL DEFAULT 'hormone',
    active INTEGER NOT NULL DEFAULT 1,
    created_day TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS checks (
    habit_id INTEGER NOT NULL,
    day TEXT NOT NULL,
    PRIMARY KEY (habit_id, day)
);
CREATE TABLE IF NOT EXISTS timers (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    label TEXT NOT NULL,
    start_ts REAL NOT NULL,
    end_ts REAL
);
CREATE TABLE IF NOT EXISTS own_spans (
    start_ts REAL NOT NULL,
    end_ts REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS cat_rules (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    kind TEXT NOT NULL,
    value TEXT NOT NULL,
    category TEXT NOT NULL,
    created_ts REAL NOT NULL,
    UNIQUE(kind, value)
);
"#;

/// Build contiguous spans from `(ts, ts + dur)` intervals, merging when `next.ts - cur.end <= 600.0`.
/// Matches `spans_of` in `tasks/parity/py_ref.py`.
pub fn build_own_spans(mut intervals: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    intervals.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (s, e) in intervals {
        if let Some(last) = out.last_mut() {
            if s - last.1 <= 600.0 {
                if e > last.1 {
                    last.1 = e;
                }
                continue;
            }
        }
        out.push((s, e));
    }
    out
}

/// Lightweight DB connection (open + busy_timeout + synchronous=NORMAL) for handlers, tracker, and worker.
/// Assumes `db::init` has already been run at startup.
pub fn connect(data_dir: &Path) -> Result<Connection, Box<dyn Error>> {
    let db_path = data_dir.join("growth.db");
    let conn = Connection::open(&db_path)?;
    conn.busy_timeout(Duration::from_secs(30))?;
    conn.execute_batch("PRAGMA synchronous=NORMAL;")?;
    Ok(conn)
}

/// Open (or create) `<data_dir>/growth.db`, initialize schema, seed manual habits,
/// and migrate `own_spans` from existing `gu-window`/`gu-afk` events if empty.
/// Intended to be called once at startup or by one-shot CLI subcommands.
pub fn init(data_dir: &Path) -> Result<Connection, Box<dyn Error>> {
    fs::create_dir_all(data_dir)?;
    let db_path = data_dir.join("growth.db");
    let mut conn = Connection::open(&db_path)?;
    conn.busy_timeout(Duration::from_secs(30))?;
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")?;
    conn.execute_batch(SCHEMA_SQL)?;

    // Seed manual_habits once (matching aw_sync.py:init_db).
    {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let seeded = match tx.query_row(
            "SELECT value FROM meta WHERE key='manual_seeded'",
            [],
            |r| r.get::<_, String>(0),
        ) {
            Ok(_) => true,
            Err(rusqlite::Error::QueryReturnedNoRows) => false,
            Err(e) => return Err(e.into()),
        };
        if !seeded {
            let td = today_key(None, tz_offset());
            let defaults = [
                ("Spor / yürüyüş", "🏃", 30i64, "hormone", 1i64),
                ("Kitap 20 dk", "📖", 20i64, "mental", 1i64),
                ("Arkadaş/aile ile konuş", "💬", 20i64, "hormone", 1i64),
            ];
            {
                let mut stmt = tx.prepare(
                    "INSERT INTO manual_habits(name, emoji, xp, group_name, active, created_day) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                )?;
                for (name, emoji, xp, group_name, active) in defaults {
                    stmt.execute(params![name, emoji, xp, group_name, active, td])?;
                }
            }
            tx.execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES ('manual_seeded', '1')",
                [],
            )?;
        }
        tx.commit()?;
    }

    // Migration on init: populate own_spans from gu-window / gu-afk if own_spans is empty.
    {
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let span_count: i64 =
            tx.query_row("SELECT COUNT(*) FROM own_spans", [], |r| r.get(0))?;
        if span_count == 0 {
            let intervals: Vec<(f64, f64)> = {
                let mut stmt = tx.prepare(
                    "SELECT ts, dur FROM events WHERE bucket IN ('gu-window','gu-afk')",
                )?;
                let rows = stmt.query_map([], |r| {
                    let ts: f64 = r.get(0)?;
                    let dur: f64 = r.get(1)?;
                    Ok((ts, ts + dur))
                })?;
                let mut iv = Vec::new();
                for row in rows {
                    iv.push(row?);
                }
                iv
            };
            if !intervals.is_empty() {
                let spans = build_own_spans(intervals);
                let mut ins =
                    tx.prepare("INSERT INTO own_spans(start_ts, end_ts) VALUES (?1, ?2)")?;
                for (s, e) in spans {
                    ins.execute(params![s, e])?;
                }
            }
        }
        tx.commit()?;
    }

    Ok(conn)
}

/// Once per day: copy the DB to `<data>/backups/growth-<day>.db` (VACUUM INTO, consistent while the tracker runs)
/// and keep the newest 3. Returns true when a new backup was written.
pub fn daily_backup(conn: &Connection, data_dir: &Path, day: &str) -> Result<bool, Box<dyn Error>> {
    let dir = data_dir.join("backups");
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!("growth-{day}.db"));
    if path.exists() {
        return Ok(false);
    }
    let tmp = dir.join(format!("growth-tmp-{}.db", std::process::id()));
    let _ = fs::remove_file(&tmp);
    if let Err(e) = conn.execute("VACUUM INTO ?1", params![tmp.to_string_lossy()]) {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    if let Err(e) = fs::rename(&tmp, &path) {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    let mut olds: Vec<_> = fs::read_dir(&dir)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            let n = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            n.starts_with("growth-20") && n.ends_with(".db")
        })
        .collect();
    olds.sort();
    let keep_from = olds.len().saturating_sub(3);
    for p in &olds[..keep_from] {
        let _ = fs::remove_file(p);
    }
    Ok(true)
}

#[cfg(test)]
mod backup_tests {
    use super::*;

    #[test]
    fn daily_backup_writes_once_and_keeps_three() {
        let dir = std::env::temp_dir().join(format!("gu-bk-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let conn = init(&dir).unwrap();
        for d in ["2026-12-01", "2026-12-02", "2026-12-03", "2026-12-04"] {
            assert!(daily_backup(&conn, &dir, d).unwrap());
        }
        assert!(!daily_backup(&conn, &dir, "2026-12-04").unwrap());
        let mut names: Vec<String> = fs::read_dir(dir.join("backups"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["growth-2026-12-02.db", "growth-2026-12-03.db", "growth-2026-12-04.db"]);
        let b = Connection::open(dir.join("backups/growth-2026-12-04.db")).unwrap();
        let ok: String = b.query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
        assert_eq!(ok, "ok");
        drop(b);
        drop(conn);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_daily_backup_cleans_up_pid_tmp_on_error() {
        let dir = std::env::temp_dir().join(format!("gu-bk-err-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let conn = init(&dir).unwrap();
        let bdir = dir.join("backups");
        fs::create_dir_all(&bdir).unwrap();
        let tmp = bdir.join(format!("growth-tmp-{}.db", std::process::id()));
        fs::write(&tmp, b"stale").unwrap();

        // Starting a transaction forces VACUUM INTO to fail cleanly.
        conn.execute_batch("BEGIN").unwrap();
        let res = daily_backup(&conn, &dir, "2026-12-05");
        conn.execute_batch("ROLLBACK").unwrap();

        assert!(res.is_err());
        assert!(!tmp.exists(), "temp backup file must be removed on error");
        assert!(!bdir.join("growth-2026-12-05.db").exists());

        drop(conn);
        let _ = fs::remove_dir_all(&dir);
    }
}
