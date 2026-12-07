use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rusqlite::{params, Connection, Transaction};
use serde::Serialize;
use windows_sys::Win32::Foundation::{CloseHandle, HWND};
use windows_sys::Win32::System::SystemInformation::GetTickCount64;
use windows_sys::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
};

use crate::audio::{is_foreground_audible, AudioMonitor, AudioSession};
use crate::db;
use crate::log::log_line;
use crate::metrics::{categorize, group_of, note_bucket_dur};
use crate::timeutil::now_unix_f64;

pub const STEP_SEC: f64 = 2.0;
pub const AFK_SEC: f64 = 180.0;
pub const AUDIO_MAX_IDLE_SEC: f64 = 3.0 * 3600.0;
/// Keep counting as audible this long after the last sound, so quiet film scenes don't flip to AFK.
/// Same as AFK_SEC: sound counts like input. AFK still starts at the last audible tick, so no time is over-counted.
pub const AUDIO_GRACE_SEC: f64 = AFK_SEC;
pub const MAX_GAP_SEC: f64 = 5.0;
pub const MAX_SPAN_GAP_SEC: f64 = 10.0;
pub const MAX_TITLE_CHARS: usize = 1024;

#[derive(Clone, Debug, Serialize)]
pub struct ProbeSample {
    pub ts: f64,
    pub app: String,
    pub title: String,
    pub idle_sec: f64,
    pub is_afk: bool,
    pub audible: bool,
    pub audio_sessions: Vec<AudioSession>,
    pub category: &'static str,
    pub group: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AfkDecision {
    pub is_afk: bool,
    pub afk_start_ts: Option<f64>,
}

/// Pure AFK state transition function accounting for foreground audio and grace period.
///
/// - Active while `idle_sec < AFK_SEC`.
/// - Also active while `(foreground_audible || recently_audible) && idle_sec < AUDIO_MAX_IDLE_SEC` (3 h cap).
/// - Otherwise AFK: normally starts at `last_input_ts` (`now - idle_sec`). If foreground audio
///   kept the user active past `last_input_ts` and then stopped, AFK starts at `last_audible_ts`;
///   if the 3 h cap hit while still audible (`foreground_audible == true`), AFK starts at the cap
///   time (`last_input_ts + AUDIO_MAX_IDLE_SEC`).
pub fn evaluate_afk(
    idle_sec: f64,
    foreground_audible: bool,
    recently_audible: bool,
    now: f64,
    last_input_ts: f64,
    last_audible_ts: Option<f64>,
    currently_afk: bool,
) -> AfkDecision {
    let idle = idle_sec.max(0.0);
    if idle < AFK_SEC {
        return AfkDecision {
            is_afk: false,
            afk_start_ts: None,
        };
    }

    if (foreground_audible || recently_audible) && idle < AUDIO_MAX_IDLE_SEC {
        return AfkDecision {
            is_afk: false,
            afk_start_ts: None,
        };
    }

    let normal_start = last_input_ts.max(0.0).min(now);
    let cap_ts = (last_input_ts + AUDIO_MAX_IDLE_SEC).max(0.0).min(now);

    let start = if !currently_afk && foreground_audible && idle >= AUDIO_MAX_IDLE_SEC {
        match last_audible_ts {
            Some(aud) if aud >= last_input_ts => cap_ts.max(normal_start),
            _ => normal_start,
        }
    } else {
        match last_audible_ts {
            Some(aud) if aud > normal_start => aud.min(cap_ts).min(now),
            _ => normal_start,
        }
    };

    AfkDecision {
        is_afk: true,
        afk_start_ts: Some(start.max(0.0)),
    }
}

pub(crate) fn tick_diff_to_idle_sec(now_tick: u32, last_input_tick: u32) -> f64 {
    let diff = now_tick.wrapping_sub(last_input_tick);
    if (diff as i32) < 0 {
        return 0.0;
    }
    (diff as f64) / 1000.0
}

pub fn idle_seconds() -> f64 {
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    let ok = unsafe { GetLastInputInfo(&mut info) };
    if ok == 0 {
        return 0.0;
    }
    let tick = unsafe { (GetTickCount64() & 0xFFFF_FFFF) as u32 };
    tick_diff_to_idle_sec(tick, info.dwTime)
}

pub(crate) fn exe_name_for_pid(pid: u32) -> String {
    if pid == 0 {
        return String::new();
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return String::new();
    }
    let mut buf = [0u16; 1024];
    let mut size: u32 = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size) };
    unsafe {
        CloseHandle(handle);
    }
    if ok == 0 || size == 0 {
        return String::new();
    }
    let full = String::from_utf16_lossy(&buf[..(size as usize).min(buf.len())]);
    Path::new(&full)
        .file_name()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn exe_name(hwnd: HWND) -> String {
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    exe_name_for_pid(pid)
}

pub fn foreground() -> (String, String) {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return ("lockapp.exe".to_string(), String::new());
    }
    let mut buf = [0u16; MAX_TITLE_CHARS + 1];
    let len = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    let raw_title = if len > 0 {
        String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())])
    } else {
        String::new()
    };
    let cleaned = raw_title.replace('\0', "");
    let title: String = cleaned.trim().chars().take(MAX_TITLE_CHARS).collect();
    (exe_name(hwnd), title)
}

pub fn probe_once() -> ProbeSample {
    let ts = now_unix_f64();
    let (app, title) = foreground();
    let idle = idle_seconds();
    let mut audio = AudioMonitor::new();
    let audio_sessions = audio.poll_sessions();
    let audible = is_foreground_audible(&app, &audio_sessions);
    let last_input_ts = (ts - idle).max(0.0);
    let is_afk = evaluate_afk(idle, audible, false, ts, last_input_ts, None, false).is_afk;
    let (cat, _site, _af) = categorize(&app, &title);
    let grp = group_of(cat);
    ProbeSample {
        ts,
        app,
        title,
        idle_sec: (idle * 100.0).round() / 100.0,
        is_afk,
        audible,
        audio_sessions,
        category: cat,
        group: grp,
    }
}

#[derive(Clone, Debug)]
struct ActiveWin {
    id: i64,
    ts: f64,
    dur: f64,
    app: String,
    title: String,
}

#[derive(Clone, Debug)]
struct ActiveAfk {
    id: i64,
    ts: f64,
    dur: f64,
    status: String,
}

#[derive(Clone, Debug)]
struct ActiveSpan {
    rowid: i64,
    end_ts: f64,
}

struct Writer {
    ids: HashMap<&'static str, i64>,
    win: Option<ActiveWin>,
    afk: Option<ActiveAfk>,
    span: Option<ActiveSpan>,
    last_audible_ts: Option<f64>,
    marked_started: bool,
}

impl Writer {
    fn new() -> Self {
        Self {
            ids: HashMap::new(),
            win: None,
            afk: None,
            span: None,
            last_audible_ts: None,
            marked_started: false,
        }
    }

    fn reset_active(&mut self) {
        self.win = None;
        self.afk = None;
        self.span = None;
        self.last_audible_ts = None;
    }

    fn is_currently_afk(&self) -> bool {
        self.afk
            .as_ref()
            .map(|a| a.status == "afk")
            .unwrap_or(false)
    }

    fn next_id(&mut self, tx: &Transaction<'_>, bucket: &'static str) -> rusqlite::Result<i64> {
        if !self.ids.contains_key(bucket) {
            let max_id: i64 = tx
                .query_row(
                    "SELECT COALESCE(MAX(id), 0) FROM events WHERE bucket=?1",
                    params![bucket],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            self.ids.insert(bucket, max_id + 1);
        }
        let entry = self.ids.get_mut(bucket).unwrap();
        let rid = *entry;
        *entry = rid + 1;
        Ok(rid)
    }

    fn insert_event(
        &mut self,
        tx: &Transaction<'_>,
        bucket: &'static str,
        ts: f64,
        dur: f64,
        app: Option<&str>,
        title: Option<&str>,
        status: Option<&str>,
    ) -> rusqlite::Result<i64> {
        let rid = self.next_id(tx, bucket)?;
        tx.execute(
            "INSERT INTO events(bucket, id, ts, dur, app, title, status) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![bucket, rid, ts, dur, app, title, status],
        )?;
        Ok(rid)
    }

    fn mark_started(&mut self, tx: &Transaction<'_>, ts: f64) -> rusqlite::Result<()> {
        if !self.marked_started {
            tx.execute(
                "INSERT OR IGNORE INTO meta(key, value) VALUES ('tracker_started_at', ?1)",
                params![ts.to_string()],
            )?;
            self.marked_started = true;
        }
        Ok(())
    }

    fn record_window(
        &mut self,
        tx: &Transaction<'_>,
        now: f64,
        app: &str,
        title: &str,
    ) -> rusqlite::Result<()> {
        if let Some(ref mut w) = self.win {
            if w.app == app && w.title == title && (now - (w.ts + w.dur)) <= MAX_GAP_SEC {
                let dur = (now - w.ts).max(0.0);
                tx.execute(
                    "UPDATE events SET dur=?1 WHERE bucket='gu-window' AND id=?2",
                    params![dur, w.id],
                )?;
                note_bucket_dur("gu-window", dur);
                w.dur = dur;
                return Ok(());
            }
        }
        let rid = self.insert_event(tx, "gu-window", now, 0.0, Some(app), Some(title), None)?;
        self.win = Some(ActiveWin {
            id: rid,
            ts: now,
            dur: 0.0,
            app: app.to_string(),
            title: title.to_string(),
        });
        Ok(())
    }

    fn record_afk(
        &mut self,
        tx: &Transaction<'_>,
        now: f64,
        is_afk: bool,
        afk_start_ts: Option<f64>,
    ) -> rusqlite::Result<()> {
        let resolved_afk_start = afk_start_ts.unwrap_or(now).max(0.0).min(now);
        match self.afk.as_mut() {
            None => {
                if is_afk {
                    let start = resolved_afk_start;
                    let dur = (now - start).max(0.0);
                    let rid =
                        self.insert_event(tx, "gu-afk", start, dur, None, None, Some("afk"))?;
                    note_bucket_dur("gu-afk", dur);
                    self.afk = Some(ActiveAfk {
                        id: rid,
                        ts: start,
                        dur,
                        status: "afk".to_string(),
                    });
                } else {
                    let rid =
                        self.insert_event(tx, "gu-afk", now, 0.0, None, None, Some("not-afk"))?;
                    self.afk = Some(ActiveAfk {
                        id: rid,
                        ts: now,
                        dur: 0.0,
                        status: "not-afk".to_string(),
                    });
                }
            }
            Some(a) => {
                let current_afk = a.status == "afk";
                if current_afk && !is_afk {
                    let old_dur = (now - a.ts).max(0.0);
                    let old_id = a.id;
                    tx.execute(
                        "UPDATE events SET dur=?1 WHERE bucket='gu-afk' AND id=?2",
                        params![old_dur, old_id],
                    )?;
                    note_bucket_dur("gu-afk", old_dur);
                    let rid =
                        self.insert_event(tx, "gu-afk", now, 0.0, None, None, Some("not-afk"))?;
                    self.afk = Some(ActiveAfk {
                        id: rid,
                        ts: now,
                        dur: 0.0,
                        status: "not-afk".to_string(),
                    });
                } else if !current_afk && is_afk {
                    let cut = a.ts.max(resolved_afk_start).min(now);
                    let old_dur = (cut - a.ts).max(0.0);
                    let old_id = a.id;
                    tx.execute(
                        "UPDATE events SET dur=?1 WHERE bucket='gu-afk' AND id=?2",
                        params![old_dur, old_id],
                    )?;
                    note_bucket_dur("gu-afk", old_dur);
                    let new_dur = (now - cut).max(0.0);
                    let rid =
                        self.insert_event(tx, "gu-afk", cut, new_dur, None, None, Some("afk"))?;
                    note_bucket_dur("gu-afk", new_dur);
                    self.afk = Some(ActiveAfk {
                        id: rid,
                        ts: cut,
                        dur: new_dur,
                        status: "afk".to_string(),
                    });
                } else if (now - (a.ts + a.dur)) > MAX_GAP_SEC {
                    let st = if is_afk { "afk" } else { "not-afk" };
                    let start = if is_afk {
                        resolved_afk_start.max(a.ts + a.dur).min(now)
                    } else {
                        now
                    };
                    let dur = (now - start).max(0.0);
                    let rid = self.insert_event(tx, "gu-afk", start, dur, None, None, Some(st))?;
                    note_bucket_dur("gu-afk", dur);
                    self.afk = Some(ActiveAfk {
                        id: rid,
                        ts: start,
                        dur,
                        status: st.to_string(),
                    });
                } else {
                    let dur = (now - a.ts).max(0.0);
                    let id = a.id;
                    tx.execute(
                        "UPDATE events SET dur=?1 WHERE bucket='gu-afk' AND id=?2",
                        params![dur, id],
                    )?;
                    note_bucket_dur("gu-afk", dur);
                    a.dur = dur;
                }
            }
        }
        Ok(())
    }

    fn record_span(&mut self, tx: &Transaction<'_>, now: f64) -> rusqlite::Result<()> {
        if let Some(ref mut sp) = self.span {
            if now - sp.end_ts <= MAX_SPAN_GAP_SEC {
                let new_end = now.max(sp.end_ts);
                tx.execute(
                    "UPDATE own_spans SET end_ts=?1 WHERE rowid=?2",
                    params![new_end, sp.rowid],
                )?;
                sp.end_ts = new_end;
                return Ok(());
            }
        }
        tx.execute(
            "INSERT INTO own_spans(start_ts, end_ts) VALUES (?1, ?2)",
            params![now, now],
        )?;
        let rowid = tx.last_insert_rowid();
        self.span = Some(ActiveSpan { rowid, end_ts: now });
        Ok(())
    }
}

pub struct TrackerState {
    pub enabled: AtomicBool,
    pub last_beat_ts: Mutex<Option<f64>>,
    pub paused_until: Mutex<Option<f64>>,
    pub last_audible: Mutex<Option<(f64, bool)>>,
}

impl TrackerState {
    pub fn new(enabled: bool, initial_paused_until: Option<f64>) -> Self {
        Self {
            enabled: AtomicBool::new(enabled),
            last_beat_ts: Mutex::new(None),
            paused_until: Mutex::new(initial_paused_until),
            last_audible: Mutex::new(None),
        }
    }

    pub fn set_last_audible(&self, val: Option<(f64, bool)>) {
        if let Ok(mut guard) = self.last_audible.lock() {
            *guard = val;
        }
    }

    pub fn get_recent_audible(&self, now_ts: f64) -> Option<bool> {
        let guard = self.last_audible.lock().ok()?;
        let (ts, audible) = (*guard)?;
        if (now_ts - ts).abs() < 10.0 {
            Some(audible)
        } else {
            None
        }
    }

    pub fn get_paused_until(&self, now_ts: f64) -> Option<f64> {
        let mut guard = self.paused_until.lock().ok()?;
        match *guard {
            Some(pu) if pu > now_ts => Some(pu),
            Some(_) => {
                *guard = None;
                None
            }
            None => None,
        }
    }

    pub fn set_paused_until(&self, val: Option<f64>) {
        if let Ok(mut guard) = self.paused_until.lock() {
            *guard = val;
        }
    }

    pub fn is_actively_tracking(&self, now_ts: f64) -> bool {
        if !self.enabled.load(Ordering::Relaxed) {
            return false;
        }
        if self.get_paused_until(now_ts).is_some() {
            return false;
        }
        if let Ok(guard) = self.last_beat_ts.lock() {
            if let Some(ts) = *guard {
                return (now_ts - ts) < STEP_SEC * 4.0;
            }
        }
        false
    }
}

pub fn read_paused_until_from_db(conn: &Connection) -> Option<f64> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM meta WHERE key='paused_until'",
            [],
            |r| r.get(0),
        )
        .ok();
    raw.and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0)
}

pub fn write_paused_until_to_db(conn: &Connection, val: Option<f64>) -> rusqlite::Result<()> {
    match val {
        Some(ts) => {
            conn.execute(
                "INSERT OR REPLACE INTO meta(key, value) VALUES ('paused_until', ?1)",
                params![format!("{ts:.3}")],
            )?;
        }
        None => {
            conn.execute("DELETE FROM meta WHERE key='paused_until'", [])?;
        }
    }
    Ok(())
}

fn sleep_interruptible(stop: &AtomicBool, dur: Duration) {
    let start = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        let elapsed = start.elapsed();
        if elapsed >= dur {
            break;
        }
        let rem = dur - elapsed;
        thread::sleep(rem.min(Duration::from_millis(200)));
    }
}

fn run_tick(
    conn: &mut Connection,
    writer: &mut Writer,
    audio: &mut AudioMonitor,
    now: f64,
) -> Result<bool, String> {
    let (app, title) = foreground();
    let idle = idle_seconds();
    let foreground_audible = audio.is_app_audible(&app);
    let last_input_ts = (now - idle).max(0.0);
    let currently_afk = writer.is_currently_afk();
    let recently_audible = writer
        .last_audible_ts
        .map_or(false, |t| now - t <= AUDIO_GRACE_SEC);
    let decision = evaluate_afk(
        idle,
        foreground_audible,
        recently_audible,
        now,
        last_input_ts,
        writer.last_audible_ts,
        currently_afk,
    );
    if foreground_audible && idle < AUDIO_MAX_IDLE_SEC {
        writer.last_audible_ts = Some(now);
    }

    let tx = conn
        .transaction()
        .map_err(|e| format!("begin transaction failed: {e}"))?;
    if writer.win.is_none() && writer.afk.is_none() {
        let start_ts = if decision.is_afk {
            decision.afk_start_ts.unwrap_or(last_input_ts)
        } else {
            now
        };
        writer
            .mark_started(&tx, start_ts)
            .map_err(|e| format!("mark_started failed: {e}"))?;
    }
    writer
        .record_window(&tx, now, &app, &title)
        .map_err(|e| format!("record_window failed: {e}"))?;
    writer
        .record_afk(&tx, now, decision.is_afk, decision.afk_start_ts)
        .map_err(|e| format!("record_afk failed: {e}"))?;
    writer
        .record_span(&tx, now)
        .map_err(|e| format!("record_span failed: {e}"))?;
    tx.commit().map_err(|e| format!("commit failed: {e}"))?;
    Ok(foreground_audible)
}

pub fn start(
    data_dir: PathBuf,
    stop: Arc<AtomicBool>,
    state: Arc<TrackerState>,
) -> JoinHandle<()> {
    state.enabled.store(true, Ordering::Relaxed);
    thread::Builder::new()
        .name("gu-tracker".to_string())
        .spawn(move || {
            log_line("tracker", "started");
            let mut conn: Option<Connection> = None;
            let mut writer = Writer::new();
            let mut audio = AudioMonitor::new();

            while !stop.load(Ordering::Relaxed) {
                let t0 = Instant::now();
                let now = now_unix_f64();

                if state.get_paused_until(now).is_some() {
                    writer.reset_active();
                    state.set_last_audible(None);
                    sleep_interruptible(&stop, Duration::from_secs_f64(STEP_SEC));
                    continue;
                }

                if conn.is_none() {
                    match db::connect(&data_dir) {
                        Ok(c) => {
                            conn = Some(c);
                            writer = Writer::new();
                        }
                        Err(e) => {
                            log_line("tracker", &format!("db open error: {e}"));
                            sleep_interruptible(&stop, Duration::from_secs_f64(STEP_SEC));
                            continue;
                        }
                    }
                }

                let tick_res = if let Some(ref mut c) = conn {
                    run_tick(c, &mut writer, &mut audio, now)
                } else {
                    Ok(false)
                };

                match tick_res {
                    Ok(audible) => {
                        let beat = now_unix_f64();
                        if let Ok(mut guard) = state.last_beat_ts.lock() {
                            *guard = Some(beat);
                        }
                        state.set_last_audible(Some((beat, audible)));
                    }
                    Err(e) => {
                        log_line("tracker", &format!("tick error: {e}"));
                        conn = None;
                        writer = Writer::new();
                        state.set_last_audible(None);
                    }
                }

                let elapsed = t0.elapsed().as_secs_f64();
                let wait = (STEP_SEC - elapsed).max(0.5);
                sleep_interruptible(&stop, Duration::from_secs_f64(wait));
            }
            log_line("tracker", "stopped");
        })
        .expect("failed to spawn tracker thread")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::{is_foreground_audible, AudioSession, AUDIO_PEAK_THRESHOLD};

    #[test]
    fn test_afk_no_audio() {
        let last_input = 1000.0;
        // Below 180 s idle -> active
        let d1 = evaluate_afk(179.0, false, false, 1179.0, last_input, None, false);
        assert!(!d1.is_afk);
        assert_eq!(d1.afk_start_ts, None);

        // At 180 s idle -> AFK starting at now - idle (last_input_ts)
        let d2 = evaluate_afk(180.0, false, false, 1180.0, last_input, None, false);
        assert!(d2.is_afk);
        assert_eq!(d2.afk_start_ts, Some(1000.0));

        // Prior audio before last_input_ts is ignored -> still normal now - idle
        let d3 = evaluate_afk(180.0, false, false, 1180.0, last_input, Some(800.0), false);
        assert!(d3.is_afk);
        assert_eq!(d3.afk_start_ts, Some(1000.0));
    }

    #[test]
    fn test_afk_audio_during_idle() {
        let last_input = 1000.0;
        // 10 min idle with foreground audio -> stays active
        let d = evaluate_afk(600.0, true, true, 1600.0, last_input, Some(1598.0), false);
        assert!(!d.is_afk);
        assert_eq!(d.afk_start_ts, None);

        // 2 h 59 m 58 s idle with foreground audio -> still active
        let d2 = evaluate_afk(
            AUDIO_MAX_IDLE_SEC - 2.0,
            true,
            true,
            last_input + AUDIO_MAX_IDLE_SEC - 2.0,
            last_input,
            Some(last_input + AUDIO_MAX_IDLE_SEC - 4.0),
            false,
        );
        assert!(!d2.is_afk);
        assert_eq!(d2.afk_start_ts, None);
    }

    #[test]
    fn test_afk_audio_stops_after_10_min_idle() {
        let last_input = 1000.0;
        let last_audible = 1600.0; // audible through 10 min idle
        let now = 1602.0; // audio stopped on this tick
        let d = evaluate_afk(602.0, false, false, now, last_input, Some(last_audible), false);
        assert!(d.is_afk);
        // AFK starts at last audible tick, NOT retroactively at last_input (1000.0)
        assert_eq!(d.afk_start_ts, Some(1600.0));
    }

    #[test]
    fn test_afk_3h_cap() {
        let last_input = 1000.0;
        let cap_ts = last_input + AUDIO_MAX_IDLE_SEC;
        // Exact 3 h cap hit while still audible
        let d1 = evaluate_afk(
            AUDIO_MAX_IDLE_SEC,
            true,
            true,
            cap_ts,
            last_input,
            Some(cap_ts - 2.0),
            false,
        );
        assert!(d1.is_afk);
        assert_eq!(d1.afk_start_ts, Some(cap_ts));

        // Tick lands 1.5 s past the 3 h cap while still audible -> starts at exact cap time
        let d2 = evaluate_afk(
            AUDIO_MAX_IDLE_SEC + 1.5,
            true,
            true,
            cap_ts + 1.5,
            last_input,
            Some(cap_ts - 0.5),
            false,
        );
        assert!(d2.is_afk);
        assert_eq!(d2.afk_start_ts, Some(cap_ts));

        // Already AFK beyond 3 h cap -> stays AFK
        let d3 = evaluate_afk(
            AUDIO_MAX_IDLE_SEC + 60.0,
            true,
            true,
            cap_ts + 60.0,
            last_input,
            Some(cap_ts - 2.0),
            true,
        );
        assert!(d3.is_afk);
    }

    #[test]
    fn test_afk_input_resumes() {
        // Was AFK after audio stopped; user moves mouse (idle drops to 0.5 s)
        let d1 = evaluate_afk(0.5, false, false, 1700.0, 1699.5, Some(1600.0), true);
        assert!(!d1.is_afk);
        assert_eq!(d1.afk_start_ts, None);

        // Was AFK after 3 h cap; user presses key -> active again
        let d2 = evaluate_afk(0.1, true, true, 12000.0, 11999.9, Some(11798.0), true);
        assert!(!d2.is_afk);
        assert_eq!(d2.afk_start_ts, None);

        // After input resumed at 1699.5, later going idle with no audio uses new last_input_ts
        let d3 = evaluate_afk(180.0, false, false, 1879.5, 1699.5, Some(1600.0), false);
        assert!(d3.is_afk);
        assert_eq!(d3.afk_start_ts, Some(1699.5));
    }

    #[test]
    fn test_background_audio_only_does_not_prevent_afk() {
        let sessions = vec![
            AudioSession {
                exe: "spotify.exe".to_string(),
                peak: 0.42,
            },
            AudioSession {
                exe: "chrome.exe".to_string(),
                peak: 0.0, // paused video in foreground browser
            },
            AudioSession {
                exe: "chrome.exe".to_string(),
                peak: AUDIO_PEAK_THRESHOLD, // exactly at threshold -> not strictly >
            },
        ];

        // Foreground is chrome.exe (silent/paused); spotify.exe is in background
        let fg_audible = is_foreground_audible("chrome.exe", &sessions);
        assert!(!fg_audible);

        let d = evaluate_afk(300.0, fg_audible, false, 1300.0, 1000.0, None, false);
        assert!(d.is_afk);
        assert_eq!(d.afk_start_ts, Some(1000.0));

        // Foreground matches child/sibling browser process playing audio -> audible
        let sessions_playing = vec![
            AudioSession {
                exe: "chrome.exe".to_string(),
                peak: 0.0,
            },
            AudioSession {
                exe: "chrome.exe".to_string(),
                peak: 0.15,
            },
        ];
        assert!(is_foreground_audible("chrome.exe", &sessions_playing));
        // Empty foreground exe never matches even if a session has empty exe
        let sessions_empty = vec![AudioSession {
            exe: String::new(),
            peak: 0.5,
        }];
        assert!(!is_foreground_audible("", &sessions_empty));
    }

    #[test]
    fn test_afk_audio_grace_at_3h_cap_does_not_overcount_silence() {
        let last_input = 0.0;
        let last_audible = 10_700.0; // 2h 58m 20s
        let cap_ts = last_input + AUDIO_MAX_IDLE_SEC; // 10_800.0

        // Still within grace before 3h cap -> active
        let d_pre = evaluate_afk(
            10_750.0,
            false,
            true,
            10_750.0,
            last_input,
            Some(last_audible),
            false,
        );
        assert!(!d_pre.is_afk);

        // At 3h cap, silent (foreground_audible = false) even though recently_audible = true:
        // AFK must start at last_audible (10700.0), NOT cap_ts (10800.0).
        let d_cap = evaluate_afk(
            AUDIO_MAX_IDLE_SEC,
            false,
            true,
            cap_ts,
            last_input,
            Some(last_audible),
            false,
        );
        assert!(d_cap.is_afk);
        assert_eq!(d_cap.afk_start_ts, Some(last_audible));
    }

    #[test]
    fn test_tick_diff_to_idle_sec_handles_underflow_and_wrap() {
        assert!((tick_diff_to_idle_sec(5000, 1000) - 4.0).abs() < 1e-9);
        // Normal 32-bit wraparound across u32::MAX
        assert!((tick_diff_to_idle_sec(1000, u32::MAX - 999) - 2.0).abs() < 1e-9);
        // Underflow: last_input_tick 1 ms or 5 s ahead of GetTickCount64()
        assert_eq!(tick_diff_to_idle_sec(1000, 1001), 0.0);
        assert_eq!(tick_diff_to_idle_sec(1000, 6000), 0.0);
        assert_eq!(tick_diff_to_idle_sec(0, 0x8000_0000), 0.0);
    }

    #[test]
    fn test_record_afk_after_gap_does_not_overlap_previous_afk() {
        let dir = std::env::temp_dir().join(format!(
            "gu-afk-gap-{}-{}",
            std::process::id(),
            now_unix_f64() as u64
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let mut conn = db::init(&dir).unwrap();
        let mut w = Writer::new();

        // Start AFK at t = 1000..2000
        {
            let tx = conn.transaction().unwrap();
            w.record_afk(&tx, 2000.0, true, Some(1000.0)).unwrap();
            tx.commit().unwrap();
        }
        // Sleep/stall > MAX_GAP_SEC until t = 5600 while still AFK with same last_input_ts = 1000
        {
            let tx = conn.transaction().unwrap();
            w.record_afk(&tx, 5600.0, true, Some(1000.0)).unwrap();
            tx.commit().unwrap();
        }

        let mut stmt = conn
            .prepare("SELECT ts, dur, status FROM events WHERE bucket='gu-afk' ORDER BY id ASC")
            .unwrap();
        let rows: Vec<(f64, f64, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0], (1000.0, 1000.0, "afk".to_string()));
        assert_eq!(rows[1], (2000.0, 3600.0, "afk".to_string()));
        assert!(rows[1].0 >= rows[0].0 + rows[0].1);

        drop(stmt);
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
