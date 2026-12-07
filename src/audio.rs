use std::ffi::c_void;
use std::time::{Duration, Instant};

use serde::Serialize;
use windows::core::{Interface, PWSTR};
use windows::Win32::Foundation::{RPC_E_CHANGED_MODE, S_FALSE, S_OK};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    eMultimedia, eRender, AudioSessionStateExpired, IAudioSessionControl2, IAudioSessionManager2,
    IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};

use crate::log::log_line;
use crate::tracker::exe_name_for_pid;

pub const AUDIO_PEAK_THRESHOLD: f32 = 0.01;
const RETRY_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AudioSession {
    pub exe: String,
    pub peak: f32,
}

/// Returns true if any audio session matching `foreground_app` has a peak strictly above
/// `AUDIO_PEAK_THRESHOLD`. Empty foreground app names never match.
pub fn is_foreground_audible(foreground_app: &str, sessions: &[AudioSession]) -> bool {
    if foreground_app.is_empty() {
        return false;
    }
    sessions
        .iter()
        .any(|s| !s.exe.is_empty() && s.exe == foreground_app && s.peak > AUDIO_PEAK_THRESHOLD)
}

struct ComGuard {
    need_uninit: bool,
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.need_uninit {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

struct CachedEndpoint {
    device_id: String,
    manager: IAudioSessionManager2,
}

/// Monitors Windows Core Audio sessions on the default multimedia render endpoint.
///
/// Field declaration order matters: COM interfaces (`endpoint`, `enumerator`) are dropped
/// before `_com_guard` runs `CoUninitialize`.
pub struct AudioMonitor {
    com_ok: bool,
    enumerator: Option<IMMDeviceEnumerator>,
    endpoint: Option<CachedEndpoint>,
    next_retry_at: Option<Instant>,
    error_logged: bool,
    _com_guard: ComGuard,
}

impl AudioMonitor {
    pub fn new() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let (com_ok, need_uninit) = if hr == S_OK || hr == S_FALSE {
            (true, true)
        } else if hr == RPC_E_CHANGED_MODE {
            (true, false)
        } else {
            log_line("audio", &format!("CoInitializeEx failed: {hr:?}"));
            (false, false)
        };

        Self {
            com_ok,
            enumerator: None,
            endpoint: None,
            next_retry_at: None,
            error_logged: !com_ok,
            _com_guard: ComGuard { need_uninit },
        }
    }

    fn record_error(&mut self, context: &str, err: &windows::core::Error) {
        if !self.error_logged {
            log_line("audio", &format!("{context}: {err}"));
            self.error_logged = true;
        }
        self.next_retry_at = Some(Instant::now() + RETRY_INTERVAL);
    }

    fn ensure_enumerator(&mut self) -> Option<IMMDeviceEnumerator> {
        if let Some(ref e) = self.enumerator {
            return Some(e.clone());
        }
        let res: windows::core::Result<IMMDeviceEnumerator> =
            unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) };
        match res {
            Ok(e) => {
                self.enumerator = Some(e.clone());
                Some(e)
            }
            Err(err) => {
                self.record_error("CoCreateInstance(MMDeviceEnumerator) failed", &err);
                None
            }
        }
    }

    fn ensure_endpoint(&mut self, enumerator: &IMMDeviceEnumerator) -> Option<IAudioSessionManager2> {
        let dev = match unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia) } {
            Ok(d) => d,
            Err(err) => {
                self.endpoint = None;
                self.record_error("GetDefaultAudioEndpoint failed", &err);
                return None;
            }
        };

        let dev_id = match device_id_string(&dev) {
            Ok(id) => id,
            Err(err) => {
                self.endpoint = None;
                self.record_error("IMMDevice::GetId failed", &err);
                return None;
            }
        };

        if let Some(ref cached) = self.endpoint {
            if cached.device_id == dev_id {
                return Some(cached.manager.clone());
            }
        }

        match unsafe { dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) } {
            Ok(manager) => {
                self.endpoint = Some(CachedEndpoint {
                    device_id: dev_id,
                    manager: manager.clone(),
                });
                Some(manager)
            }
            Err(err) => {
                self.endpoint = None;
                self.record_error("IMMDevice::Activate(IAudioSessionManager2) failed", &err);
                None
            }
        }
    }

    /// Enumerates active/inactive (non-expired, non-system-sounds) audio sessions on the
    /// default render endpoint along with their current peak values.
    ///
    /// On any COM or device failure, returns an empty Vec, logs once, and backs off for 30 s.
    pub fn poll_sessions(&mut self) -> Vec<AudioSession> {
        if !self.com_ok {
            return Vec::new();
        }
        if let Some(retry_at) = self.next_retry_at {
            if Instant::now() < retry_at {
                return Vec::new();
            }
        }

        let Some(enumerator) = self.ensure_enumerator() else {
            return Vec::new();
        };
        let Some(manager) = self.ensure_endpoint(&enumerator) else {
            return Vec::new();
        };

        match enumerate_sessions(&manager) {
            Ok(sessions) => {
                self.error_logged = false;
                self.next_retry_at = None;
                sessions
            }
            Err(err) => {
                self.endpoint = None;
                self.record_error("audio session enumeration failed", &err);
                Vec::new()
            }
        }
    }

    /// Fast-path check for tracker ticks: returns true if any non-system audio session with
    /// peak > `AUDIO_PEAK_THRESHOLD` belongs to `foreground_app` (matched by lowercase exe name).
    /// Avoids `OpenProcess` / string allocations for silent sessions.
    pub fn is_app_audible(&mut self, foreground_app: &str) -> bool {
        if foreground_app.is_empty() || !self.com_ok {
            return false;
        }
        if let Some(retry_at) = self.next_retry_at {
            if Instant::now() < retry_at {
                return false;
            }
        }

        let Some(enumerator) = self.ensure_enumerator() else {
            return false;
        };
        let Some(manager) = self.ensure_endpoint(&enumerator) else {
            return false;
        };

        match check_app_audible(&manager, foreground_app) {
            Ok(audible) => {
                self.error_logged = false;
                self.next_retry_at = None;
                audible
            }
            Err(err) => {
                self.endpoint = None;
                self.record_error("audio session check failed", &err);
                false
            }
        }
    }
}

fn check_app_audible(
    manager: &IAudioSessionManager2,
    foreground_app: &str,
) -> windows::core::Result<bool> {
    let session_enum = unsafe { manager.GetSessionEnumerator()? };
    let count = unsafe { session_enum.GetCount()? };

    for i in 0..count {
        let Ok(ctrl) = (unsafe { session_enum.GetSession(i) }) else {
            continue;
        };
        if let Ok(state) = unsafe { ctrl.GetState() } {
            if state == AudioSessionStateExpired {
                continue;
            }
        }
        let Ok(meter) = ctrl.cast::<IAudioMeterInformation>() else {
            continue;
        };
        let Ok(raw_peak) = (unsafe { meter.GetPeakValue() }) else {
            continue;
        };
        if !(raw_peak.is_finite() && raw_peak > AUDIO_PEAK_THRESHOLD) {
            continue;
        }
        let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
            continue;
        };
        if unsafe { ctrl2.IsSystemSoundsSession() } == S_OK {
            continue;
        }
        let Ok(pid) = (unsafe { ctrl2.GetProcessId() }) else {
            continue;
        };
        if pid == 0 {
            continue;
        }
        let exe = exe_name_for_pid(pid);
        if !exe.is_empty() && exe == foreground_app {
            return Ok(true);
        }
    }

    Ok(false)
}

fn device_id_string(dev: &IMMDevice) -> windows::core::Result<String> {
    let pwstr: PWSTR = unsafe { dev.GetId()? };
    let text = unsafe { pwstr.to_string() }.unwrap_or_default();
    unsafe {
        CoTaskMemFree(Some(pwstr.0 as *const c_void));
    }
    Ok(text)
}

fn enumerate_sessions(manager: &IAudioSessionManager2) -> windows::core::Result<Vec<AudioSession>> {
    let session_enum = unsafe { manager.GetSessionEnumerator()? };
    let count = unsafe { session_enum.GetCount()? };
    let mut out = Vec::with_capacity(count.max(0) as usize);

    for i in 0..count {
        let Ok(ctrl) = (unsafe { session_enum.GetSession(i) }) else {
            continue;
        };
        if let Ok(state) = unsafe { ctrl.GetState() } {
            if state == AudioSessionStateExpired {
                continue;
            }
        }
        let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
            continue;
        };
        if unsafe { ctrl2.IsSystemSoundsSession() } == S_OK {
            continue;
        }
        let Ok(pid) = (unsafe { ctrl2.GetProcessId() }) else {
            continue;
        };
        if pid == 0 {
            continue;
        }
        let Ok(meter) = ctrl.cast::<IAudioMeterInformation>() else {
            continue;
        };
        let Ok(raw_peak) = (unsafe { meter.GetPeakValue() }) else {
            continue;
        };
        let peak = if raw_peak.is_finite() && raw_peak > 0.0 {
            raw_peak
        } else {
            0.0
        };
        let exe = exe_name_for_pid(pid);
        out.push(AudioSession { exe, peak });
    }

    Ok(out)
}
