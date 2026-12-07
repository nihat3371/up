use std::env;
use std::ptr;

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_SZ,
};

const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE_NAME: &str = "GrowthUp";

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn is_enabled() -> bool {
    let subkey = to_wide(RUN_SUBKEY);
    let name = to_wide(VALUE_NAME);
    let mut hkey: HKEY = ptr::null_mut();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_READ,
            &mut hkey,
        )
    };
    if status != ERROR_SUCCESS {
        return false;
    }
    let mut ty: u32 = 0;
    let mut cb: u32 = 0;
    let res = unsafe {
        RegQueryValueExW(
            hkey,
            name.as_ptr(),
            ptr::null(),
            &mut ty,
            ptr::null_mut(),
            &mut cb,
        )
    };
    unsafe {
        RegCloseKey(hkey);
    }
    res == ERROR_SUCCESS && ty == REG_SZ && cb > 2
}

pub fn set_enabled(on: bool) -> Result<bool, String> {
    let subkey = to_wide(RUN_SUBKEY);
    let name = to_wide(VALUE_NAME);
    let mut hkey: HKEY = ptr::null_mut();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        )
    };
    if status != ERROR_SUCCESS {
        return Err(format!("RegOpenKeyExW failed with code {status}"));
    }

    let result = if on {
        let exe = env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?;
        let cmd = format!("\"{}\" --background", exe.display());
        let wide = to_wide(&cmd);
        let bytes_len = (wide.len() * 2) as u32;
        let rc = unsafe {
            RegSetValueExW(
                hkey,
                name.as_ptr(),
                0,
                REG_SZ,
                wide.as_ptr() as *const u8,
                bytes_len,
            )
        };
        if rc == ERROR_SUCCESS {
            Ok(true)
        } else {
            Err(format!("RegSetValueExW failed with code {rc}"))
        }
    } else {
        let rc = unsafe { RegDeleteValueW(hkey, name.as_ptr()) };
        // ERROR_FILE_NOT_FOUND (2) is fine when disabling an already-absent entry.
        if rc == ERROR_SUCCESS || rc == 2 {
            Ok(false)
        } else {
            Err(format!("RegDeleteValueW failed with code {rc}"))
        }
    };

    unsafe {
        RegCloseKey(hkey);
    }
    result
}
