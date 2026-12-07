#![windows_subsystem = "windows"]

mod audio;
mod autostart;
mod aw_import;
mod db;
mod log;
mod metrics;
mod server;
mod timeutil;
mod tracker;
mod tray;

use std::env;
use std::error::Error;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::System::Console::{
    AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE,
};
use windows_sys::Win32::System::Threading::CreateMutexW;

use timeutil::{parse_local_iso, tz_offset};

const DEFAULT_PORT: u16 = 5700;
const INSTANCE_MUTEX_NAME: &str = "Local\\GrowthUp";

fn attach_parent_console_if_needed() {
    unsafe {
        let h_out = GetStdHandle(STD_OUTPUT_HANDLE);
        if h_out.is_null() || h_out == INVALID_HANDLE_VALUE {
            AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }
}

fn default_data_dir() -> PathBuf {
    if let Ok(local_app_data) = env::var("LOCALAPPDATA") {
        let trimmed = local_app_data.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("GrowthUp");
        }
    }
    PathBuf::from("data")
}

fn usage() -> &'static str {
    "Usage:\n  \
     growthup [--background] [--data <dir>] [--port <N>] [--web <dir>] [--no-tracker] [--no-tray]\n  \
     growthup --serve [--data <dir>] [--port <N>] [--web <dir>] [--no-tracker] [--no-tray]\n  \
     growthup --probe\n  \
     growthup --data <dir> --import-aw <file>\n  \
     growthup --data <dir> --compute-days --out <file.json>\n  \
     growthup --categorize-file <in.tsv> --out <out.tsv>"
}

fn ensure_parent_dir(path: &Path) -> Result<(), Box<dyn Error>> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    Ok(())
}

fn sanitize_tsv_field(s: &str) -> String {
    if !s.contains(['\t', '\r', '\n']) {
        return s.to_string();
    }
    s.chars()
        .map(|c| match c {
            '\t' | '\r' | '\n' => ' ',
            _ => c,
        })
        .collect()
}

fn run_categorize_file(in_path: &Path, out_path: &Path) -> Result<(), Box<dyn Error>> {
    let raw_bytes = fs::read(in_path)?;
    let text_cow = String::from_utf8_lossy(&raw_bytes);
    let text = text_cow.strip_prefix('\u{feff}').unwrap_or(&text_cow);

    ensure_parent_dir(out_path)?;
    let out_file = File::create(out_path)?;
    let mut writer = BufWriter::new(out_file);

    let mut count = 0usize;
    for line in text.lines() {
        let (app, title) = match line.split_once('\t') {
            Some((a, t)) => (a, t),
            None => (line, ""),
        };
        let clean_title = sanitize_tsv_field(title);
        let (cat, site_opt, _af) = metrics::categorize(app, &clean_title);
        let grp = metrics::group_of(cat);
        let site = site_opt
            .map(|s| sanitize_tsv_field(&s))
            .unwrap_or_default();
        writeln!(writer, "{cat}\t{grp}\t{site}")?;
        count += 1;
    }
    writer.flush()?;
    println!("Categorized {count} pairs -> {}", out_path.display());
    Ok(())
}

struct InstanceMutex(HANDLE);

impl Drop for InstanceMutex {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

fn acquire_single_instance_mutex() -> Result<Option<InstanceMutex>, String> {
    let wide: Vec<u16> = INSTANCE_MUTEX_NAME
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let handle = unsafe { CreateMutexW(ptr::null(), 0, wide.as_ptr()) };
    if handle.is_null() {
        return Err("CreateMutexW failed".to_string());
    }
    let err = unsafe { GetLastError() };
    if err == ERROR_ALREADY_EXISTS {
        unsafe {
            CloseHandle(handle);
        }
        return Ok(None);
    }
    Ok(Some(InstanceMutex(handle)))
}

fn run() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = env::args().skip(1).collect();

    let mut data_dir: Option<PathBuf> = None;
    let mut web_dir: Option<PathBuf> = None;
    let mut port: u16 = DEFAULT_PORT;
    let mut import_aw_file: Option<PathBuf> = None;
    let mut compute_days = false;
    let mut categorize_file: Option<PathBuf> = None;
    let mut out_file: Option<PathBuf> = None;
    let mut serve_mode = false;
    let mut no_tracker = false;
    let mut no_tray = false;
    let mut background = false;
    let mut probe = false;
    let mut frozen_now_raw: Option<String> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--data" => {
                i += 1;
                let val = args.get(i).ok_or("--data requires a directory path")?;
                data_dir = Some(PathBuf::from(val));
            }
            "--web" => {
                i += 1;
                let val = args.get(i).ok_or("--web requires a directory path")?;
                web_dir = Some(PathBuf::from(val));
            }
            "--port" => {
                i += 1;
                let val = args.get(i).ok_or("--port requires a port number")?;
                port = val
                    .trim()
                    .parse::<u16>()
                    .map_err(|_| format!("invalid --port value: {val}"))?;
            }
            "--import-aw" => {
                i += 1;
                let val = args.get(i).ok_or("--import-aw requires a file path")?;
                import_aw_file = Some(PathBuf::from(val));
            }
            "--compute-days" => {
                compute_days = true;
            }
            "--categorize-file" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or("--categorize-file requires an input TSV path")?;
                categorize_file = Some(PathBuf::from(val));
            }
            "--out" => {
                i += 1;
                let val = args.get(i).ok_or("--out requires an output file path")?;
                out_file = Some(PathBuf::from(val));
            }
            "--serve" => {
                serve_mode = true;
            }
            "--no-tracker" => {
                no_tracker = true;
            }
            "--no-tray" => {
                no_tray = true;
            }
            "--background" => {
                background = true;
            }
            "--probe" => {
                probe = true;
            }
            "--now" => {
                i += 1;
                let val = args.get(i).ok_or("--now requires a local ISO timestamp")?;
                frozen_now_raw = Some(val.clone());
            }
            "-h" | "--help" => {
                println!("{}", usage());
                return Ok(());
            }
            other => {
                return Err(format!("Unknown argument: {other}\n{}", usage()).into());
            }
        }
        i += 1;
    }

    // One-shot CLI hooks (no window, no tray, no browser, no mutex).
    if probe {
        let sample = tracker::probe_once();
        println!("{}", serde_json::to_string(&sample)?);
        return Ok(());
    }

    if let Some(in_path) = categorize_file {
        let out_path = out_file.ok_or("--categorize-file requires --out <out.tsv>")?;
        return run_categorize_file(&in_path, &out_path);
    }

    if let Some(aw_path) = import_aw_file {
        let dir = data_dir.ok_or("--import-aw requires --data <dir>")?;
        let mut conn = db::init(&dir)?;
        let stats = aw_import::import_aw(&mut conn, &aw_path)?;
        println!(
            "Imported win={}, afk={} (total={}) in {:.3}s; recomputed {} days, {} day_cat rows in {:.3}s (total {:.3}s)",
            stats.win_count,
            stats.afk_count,
            stats.win_count + stats.afk_count,
            stats.import_elapsed_secs,
            stats.days_count,
            stats.day_cat_count,
            stats.recompute_elapsed_secs,
            stats.total_elapsed_secs,
        );
        return Ok(());
    }

    if compute_days {
        let dir = data_dir.ok_or("--compute-days requires --data <dir>")?;
        let out_path = out_file.ok_or("--compute-days requires --out <file.json>")?;
        let mut conn = db::init(&dir)?;
        let res = metrics::recompute_all_days(&mut conn, tz_offset())?;
        ensure_parent_dir(&out_path)?;
        let f = File::create(&out_path)?;
        let mut writer = BufWriter::new(f);
        serde_json::to_writer(&mut writer, &res)?;
        writer.flush()?;
        println!(
            "{} days, {} day_cat rows -> {}",
            res.days.len(),
            res.day_cat.len(),
            out_path.display()
        );
        return Ok(());
    }

    let frozen_now = match frozen_now_raw {
        Some(raw) => Some(parse_local_iso(&raw, tz_offset())?),
        None => None,
    };

    let headless = serve_mode || no_tray;
    let _mutex_guard = if !headless {
        match acquire_single_instance_mutex()? {
            Some(g) => Some(g),
            None => {
                if !background {
                    tray::open_browser(port);
                }
                return Ok(());
            }
        }
    } else {
        None
    };

    let resolved_data_dir = data_dir.unwrap_or_else(default_data_dir);
    log::init(&resolved_data_dir);

    let initial_paused = {
        let conn = db::init(&resolved_data_dir)?;
        tracker::read_paused_until_from_db(&conn)
    };

    let stop = Arc::new(AtomicBool::new(false));
    let tracker_state = Arc::new(tracker::TrackerState::new(!no_tracker, initial_paused));

    let tracker_handle = if !no_tracker {
        Some(tracker::start(
            resolved_data_dir.clone(),
            stop.clone(),
            tracker_state.clone(),
        ))
    } else {
        None
    };

    let srv_cfg = server::ServerConfig {
        data_dir: resolved_data_dir.clone(),
        port,
        web_dir,
        frozen_now,
        tracker_state: tracker_state.clone(),
        stop: stop.clone(),
        run_recompute_worker: !no_tracker || !serve_mode,
        recompute_lock: Arc::new(Mutex::new(())),
    };
    let (http_handle, recompute_handle) = server::start(srv_cfg)?;

    if headless {
        println!("Growth Up listening on http://127.0.0.1:{port}");
        while !stop.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(250));
        }
    } else {
        tray::run_tray_loop(port, resolved_data_dir, tracker_state, stop.clone())?;
    }

    stop.store(true, Ordering::Relaxed);
    let _ = http_handle.join();
    if let Some(h) = recompute_handle {
        let _ = h.join();
    }
    if let Some(h) = tracker_handle {
        let _ = h.join();
    }
    Ok(())
}

fn main() {
    attach_parent_console_if_needed();
    if let Err(e) = run() {
        eprintln!("Error: {e}");
        log::log_line("main", &format!("fatal: {e}"));
        process::exit(1);
    }
}
