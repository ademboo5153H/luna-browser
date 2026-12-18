use std::path::PathBuf;
use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{w, PCWSTR};

const CF_UNICODETEXT_FMT: u32 = 13;
const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const STARTUP_VAL_NAME: &str = "LunaSearch";
const PREFS_SUBKEY: &str = r"Software\LunaSearch";
const PREFS_VAL_NAME: &str = "Prefs";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchPrefs {
    pub pinned: bool,
    pub always_on_top: bool,
    pub anchor_x: Option<i32>,
    pub anchor_y: Option<i32>,
}

impl Default for SearchPrefs {
    fn default() -> Self {
        Self {
            pinned: true,
            always_on_top: false,
            anchor_x: None,
            anchor_y: None,
        }
    }
}

pub fn load_prefs() -> SearchPrefs {
    let sub_w = to_wide(PREFS_SUBKEY);
    let name_w = to_wide(PREFS_VAL_NAME);
    let mut hkey = HKEY::default();
    let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(sub_w.as_ptr()), None, KEY_READ, &mut hkey) };
    if status != ERROR_SUCCESS {
        return SearchPrefs::default();
    }
    let mut byte_len: u32 = 0;
    let q1 = unsafe { RegQueryValueExW(hkey, PCWSTR(name_w.as_ptr()), None, None, None, Some(&mut byte_len)) };
    let raw = if q1 == ERROR_SUCCESS && byte_len >= 2 {
        let mut buf = vec![0u8; byte_len as usize];
        let q2 = unsafe {
            RegQueryValueExW(hkey, PCWSTR(name_w.as_ptr()), None, None, Some(buf.as_mut_ptr()), Some(&mut byte_len))
        };
        if q2 == ERROR_SUCCESS {
            let units: Vec<u16> = buf
                .as_chunks::<2>()
                .0
                .iter()
                .take((byte_len as usize) / 2)
                .map(|&p| u16::from_le_bytes(p))
                .take_while(|&c| c != 0)
                .collect();
            Some(String::from_utf16_lossy(&units))
        } else {
            None
        }
    } else {
        None
    };
    unsafe {
        let _ = RegCloseKey(hkey);
    }

    let Some(text) = raw else {
        return SearchPrefs::default();
    };
    let parts: Vec<&str> = text.split(',').collect();
    if parts.len() < 4 {
        return SearchPrefs::default();
    }
    SearchPrefs {
        pinned: parts[0] != "0",
        always_on_top: parts[1] == "1",
        anchor_x: parts[2].parse::<i32>().ok(),
        anchor_y: parts[3].parse::<i32>().ok(),
    }
}

pub fn save_prefs(prefs: SearchPrefs) {
    let sub_w = to_wide(PREFS_SUBKEY);
    let name_w = to_wide(PREFS_VAL_NAME);
    let mut hkey = HKEY::default();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_w.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
    };
    if status != ERROR_SUCCESS {
        return;
    }

    let encoded = format!(
        "{},{},{},{}",
        if prefs.pinned { 1 } else { 0 },
        if prefs.always_on_top { 1 } else { 0 },
        prefs.anchor_x.map(|v| v.to_string()).unwrap_or_default(),
        prefs.anchor_y.map(|v| v.to_string()).unwrap_or_default(),
    );
    let wide = to_wide(&encoded);
    let slice = unsafe { std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2) };
    let _ = unsafe { RegSetValueExW(hkey, PCWSTR(name_w.as_ptr()), None, REG_SZ, Some(slice)) };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn shell_open(target: &str, params: Option<&str>) {
    let target_w = to_wide(target);
    let params_w = params.map(to_wide);
    let params_ptr = params_w
        .as_ref()
        .map(|v| PCWSTR(v.as_ptr()))
        .unwrap_or(PCWSTR::null());

    unsafe {
        let _ = ShellExecuteW(
            None,
            w!("open"),
            PCWSTR(target_w.as_ptr()),
            params_ptr,
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

pub fn reveal_in_explorer(path: &str) {
    let arg = format!("/select,\"{path}\"");
    shell_open("explorer.exe", Some(&arg));
}

pub fn find_luna_exe() -> Option<PathBuf> {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let installed = PathBuf::from(local)
            .join("MiniBrowser")
            .join("minibrowser.exe");
        if installed.is_file() {
            return Some(installed);
        }
    }
    if let Ok(cur) = std::env::current_exe() {
        if let Some(dir) = cur.parent() {
            let sibling = dir.join("minibrowser.exe");
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }
    None
}

pub fn open_in_luna_or_browser(input: &str) {
    let trimmed = input.trim();
    let url = if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("luna://")
    {
        trimmed.to_string()
    } else if !trimmed.contains(' ')
        && (trimmed.starts_with("localhost") || trimmed.contains('.'))
    {
        format!("https://{trimmed}")
    } else {
        let encoded: String = trimmed
            .bytes()
            .flat_map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    vec![b as char]
                }
                b' ' => vec!['+'],
                other => format!("%{:02X}", other).chars().collect(),
            })
            .collect();
        format!("https://www.google.com/search?q={encoded}")
    };

    if let Some(luna) = find_luna_exe() {
        shell_open(&luna.to_string_lossy(), Some(&format!("\"{url}\"")));
    } else {
        shell_open(&url, None);
    }
}

pub fn install_everything_via_winget() {
    shell_open(
        "powershell.exe",
        Some(
            "-NoExit -Command \"winget install --id voidtools.Everything --accept-package-agreements --accept-source-agreements\"",
        ),
    );
}

pub fn copy_text_to_clipboard(text: &str) -> bool {
    let wide = to_wide(text);
    let byte_len = wide.len() * 2;
    unsafe {
        if OpenClipboard(None).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let Ok(hmem): Result<HGLOBAL, _> = GlobalAlloc(GMEM_MOVEABLE, byte_len) else {
            let _ = CloseClipboard();
            return false;
        };
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            let _ = CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, ptr as *mut u8, byte_len);
        let _ = GlobalUnlock(hmem);
        let ok = SetClipboardData(CF_UNICODETEXT_FMT, Some(HANDLE(hmem.0))).is_ok();
        let _ = CloseClipboard();
        ok
    }
}

pub fn is_startup_enabled() -> bool {
    let sub_w = to_wide(RUN_SUBKEY);
    let name_w = to_wide(STARTUP_VAL_NAME);
    let mut hkey = HKEY::default();
    let status = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(sub_w.as_ptr()), None, KEY_READ, &mut hkey) };
    if status != ERROR_SUCCESS {
        return false;
    }
    let res = unsafe { RegQueryValueExW(hkey, PCWSTR(name_w.as_ptr()), None, None, None, None) };
    unsafe {
        let _ = RegCloseKey(hkey);
    }
    res == ERROR_SUCCESS
}

pub fn set_startup_enabled(enable: bool) {
    let sub_w = to_wide(RUN_SUBKEY);
    let name_w = to_wide(STARTUP_VAL_NAME);
    let mut hkey = HKEY::default();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub_w.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_WRITE,
            None,
            &mut hkey,
            None,
        )
    };
    if status != ERROR_SUCCESS {
        return;
    }

    if enable {
        if let Ok(exe) = std::env::current_exe() {
            let cmd = format!("\"{}\" --tray", exe.to_string_lossy());
            let wide = to_wide(&cmd);
            let slice =
                unsafe { std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2) };
            let _ = unsafe {
                RegSetValueExW(hkey, PCWSTR(name_w.as_ptr()), None, REG_SZ, Some(slice))
            };
        }
    } else {
        let _ = unsafe { RegDeleteValueW(hkey, PCWSTR(name_w.as_ptr())) };
    }

    unsafe {
        let _ = RegCloseKey(hkey);
    }
}
