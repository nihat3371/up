use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use chrono::Utc;

const MAX_LOG_BYTES: u64 = 1_048_576; // 1 MB

static LOG_STATE: OnceLock<Mutex<Option<PathBuf>>> = OnceLock::new();

fn state() -> &'static Mutex<Option<PathBuf>> {
    LOG_STATE.get_or_init(|| Mutex::new(None))
}

pub fn init(data_dir: &Path) {
    let _ = fs::create_dir_all(data_dir);
    let path = data_dir.join("growthup.log");
    if let Ok(mut guard) = state().lock() {
        *guard = Some(path);
    }
}

pub fn log_line(tag: &str, msg: &str) {
    let ts = Utc::now().format("%Y-%m-%dT%H:%M:%SZ");
    let line = format!("{ts} [{tag}] {msg}\n");
    let Ok(guard) = state().lock() else {
        return;
    };
    let Some(ref path) = *guard else {
        return;
    };
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() >= MAX_LOG_BYTES {
            let old = path.with_extension("log.old");
            let _ = fs::remove_file(&old);
            let _ = fs::rename(path, &old);
        }
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(line.as_bytes());
    }
}
