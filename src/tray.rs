use std::path::PathBuf;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW,
    GetWindowLongPtrW, LoadIconW, PostMessageW, PostQuitMessage, RegisterClassW,
    SetForegroundWindow, SetWindowLongPtrW, TrackPopupMenu, TranslateMessage, CREATESTRUCTW,
    CW_USEDEFAULT, GWLP_USERDATA, HICON, HWND_MESSAGE, IDI_APPLICATION, MF_SEPARATOR, MF_STRING,
    MSG, SW_SHOWNORMAL, TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTALIGN, WM_CONTEXTMENU,
    WM_CREATE, WM_DESTROY, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WM_USER, WNDCLASSW,
};

use crate::db;
use crate::log::log_line;
use crate::timeutil::now_unix_f64;
use crate::tracker::{write_paused_until_to_db, TrackerState};

const ICON_BYTES: &[u8] = include_bytes!("../assets/icon.ico");

const WM_TRAY: u32 = WM_USER + 1;
const TRAY_UID: u32 = 1;
const CMD_OPEN: usize = 1001;
const CMD_PAUSE: usize = 1002;
const CMD_QUIT: usize = 1003;

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn open_browser(port: u16) {
    let url = format!("http://127.0.0.1:{port}");
    let op = to_wide("open");
    let target = to_wide(&url);
    unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            op.as_ptr(),
            target.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn load_embedded_icon() -> HICON {
    // Parse standard ICO header to find the 16x16 (or first) image payload.
    if ICON_BYTES.len() >= 22 {
        let count = u16::from_le_bytes([ICON_BYTES[4], ICON_BYTES[5]]) as usize;
        let mut chosen: Option<(usize, usize)> = None;
        for i in 0..count {
            let off = 6 + i * 16;
            if off + 16 > ICON_BYTES.len() {
                break;
            }
            let w = ICON_BYTES[off];
            let size = u32::from_le_bytes([
                ICON_BYTES[off + 8],
                ICON_BYTES[off + 9],
                ICON_BYTES[off + 10],
                ICON_BYTES[off + 11],
            ]) as usize;
            let img_off = u32::from_le_bytes([
                ICON_BYTES[off + 12],
                ICON_BYTES[off + 13],
                ICON_BYTES[off + 14],
                ICON_BYTES[off + 15],
            ]) as usize;
            if img_off + size <= ICON_BYTES.len() {
                if chosen.is_none() || w == 16 {
                    chosen = Some((img_off, size));
                }
            }
        }
        if let Some((img_off, size)) = chosen {
            let h = unsafe {
                CreateIconFromResourceEx(
                    ICON_BYTES.as_ptr().add(img_off),
                    size as u32,
                    1,
                    0x0003_0000,
                    16,
                    16,
                    0,
                )
            };
            if !h.is_null() {
                return h;
            }
        }
    }
    unsafe { LoadIconW(ptr::null_mut(), IDI_APPLICATION) }
}

struct TrayContext {
    port: u16,
    data_dir: PathBuf,
    tracker_state: Arc<TrackerState>,
    stop: Arc<AtomicBool>,
}

fn toggle_pause(ctx: &TrayContext) {
    let now = now_unix_f64();
    let new_val = if ctx.tracker_state.get_paused_until(now).is_some() {
        None
    } else {
        Some(now + 3600.0)
    };
    match db::connect(&ctx.data_dir) {
        Ok(conn) => {
            if let Err(e) = write_paused_until_to_db(&conn, new_val) {
                log_line("tray", &format!("pause db error: {e}"));
                return;
            }
            ctx.tracker_state.set_paused_until(new_val);
        }
        Err(e) => log_line("tray", &format!("db open error: {e}")),
    }
}

unsafe fn show_context_menu(hwnd: HWND, ctx: &TrayContext) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let paused = ctx.tracker_state.get_paused_until(now_unix_f64()).is_some();
    let open_lbl = to_wide("Open");
    let pause_lbl = to_wide(if paused { "Resume" } else { "Pause 1 h" });
    let quit_lbl = to_wide("Quit");

    AppendMenuW(menu, MF_STRING, CMD_OPEN, open_lbl.as_ptr());
    AppendMenuW(menu, MF_STRING, CMD_PAUSE, pause_lbl.as_ptr());
    AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
    AppendMenuW(menu, MF_STRING, CMD_QUIT, quit_lbl.as_ptr());

    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    let cmd = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTALIGN | TPM_BOTTOMALIGN,
        pt.x,
        pt.y,
        0,
        hwnd,
        ptr::null(),
    ) as usize;
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);

    match cmd {
        CMD_OPEN => open_browser(ctx.port),
        CMD_PAUSE => toggle_pause(ctx),
        CMD_QUIT => {
            ctx.stop.store(true, Ordering::Relaxed);
            DestroyWindow(hwnd);
        }
        _ => {}
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_CREATE => {
            let cs = lparam as *const CREATESTRUCTW;
            if !cs.is_null() {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize);
            }
            0
        }
        WM_TRAY => {
            let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const TrayContext;
            if !ptr.is_null() {
                let ctx = &*ptr;
                let event = (lparam as u32) & 0xFFFF;
                if event == WM_LBUTTONUP {
                    open_browser(ctx.port);
                } else if event == WM_RBUTTONUP || event == WM_CONTEXTMENU {
                    show_context_menu(hwnd, ctx);
                }
            }
            0
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub fn run_tray_loop(
    port: u16,
    data_dir: PathBuf,
    tracker_state: Arc<TrackerState>,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    let hinst = unsafe { GetModuleHandleW(ptr::null()) };
    let class_name = to_wide("GrowthUpTrayWindow");

    let wc = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(wnd_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: hinst,
        hIcon: ptr::null_mut(),
        hCursor: ptr::null_mut(),
        hbrBackground: ptr::null_mut(),
        lpszMenuName: ptr::null(),
        lpszClassName: class_name.as_ptr(),
    };
    unsafe {
        RegisterClassW(&wc);
    }

    let ctx = Box::new(TrayContext {
        port,
        data_dir,
        tracker_state,
        stop: stop.clone(),
    });
    let ctx_ptr = Box::into_raw(ctx);

    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            class_name.as_ptr(),
            0,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            0,
            0,
            HWND_MESSAGE,
            ptr::null_mut(),
            hinst,
            ctx_ptr as *const std::ffi::c_void,
        )
    };
    if hwnd.is_null() {
        unsafe {
            let _ = Box::from_raw(ctx_ptr);
        }
        return Err("CreateWindowExW failed for tray window".to_string());
    }

    let hicon = load_embedded_icon();
    let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    nid.hWnd = hwnd;
    nid.uID = TRAY_UID;
    nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    nid.uCallbackMessage = WM_TRAY;
    nid.hIcon = hicon;
    for (i, ch) in "UP!".encode_utf16().enumerate().take(127) {
        nid.szTip[i] = ch;
    }

    let added = unsafe { Shell_NotifyIconW(NIM_ADD, &nid) };
    if added == 0 {
        log_line("tray", "Shell_NotifyIconW(NIM_ADD) failed");
    }

    let mut msg: MSG = unsafe { std::mem::zeroed() };
    loop {
        let rc = unsafe { GetMessageW(&mut msg, ptr::null_mut(), 0, 0) };
        if rc <= 0 {
            break;
        }
        unsafe {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    stop.store(true, Ordering::Relaxed);
    unsafe {
        Shell_NotifyIconW(NIM_DELETE, &nid);
        if !hicon.is_null() {
            DestroyIcon(hicon);
        }
        let _ = Box::from_raw(ctx_ptr);
    }
    Ok(())
}
