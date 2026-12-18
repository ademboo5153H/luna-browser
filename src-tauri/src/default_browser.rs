use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use tauri::{AppHandle, Manager};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::windows::named_pipe::ServerOptions;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::UI::Shell::{SHChangeNotify, ShellExecuteW, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows_core::{w, PCWSTR};

use crate::tabs::create_tab;

const PROG_ID: &str = "LunaHTML";
const PDF_PROG_ID: &str = "LunaPDF";
const PIPE_NAME: &str = r"\\.\pipe\LunaBrowser_SingleInstance_v1";

struct OwnedHKey(HKEY);

impl Drop for OwnedHKey {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn write_reg_sz(subkey: &str, value_name: Option<&str>, data: &str) -> Result<(), String> {
    let subkey_w = to_wide(subkey);
    let mut hkey = HKEY::default();
    let status = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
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
        return Err(format!("RegCreateKeyExW('{subkey}') failed: {:?}", status));
    }
    let _guard = OwnedHKey(hkey);

    let name_w = value_name.map(to_wide);
    let name_ptr = name_w
        .as_ref()
        .map(|v| PCWSTR(v.as_ptr()))
        .unwrap_or(PCWSTR::null());

    let data_w = to_wide(data);
    let byte_slice = unsafe {
        std::slice::from_raw_parts(data_w.as_ptr() as *const u8, data_w.len() * 2)
    };

    let set_status = unsafe { RegSetValueExW(hkey, name_ptr, None, REG_SZ, Some(byte_slice)) };
    if set_status != ERROR_SUCCESS {
        return Err(format!("RegSetValueExW('{subkey}') failed: {:?}", set_status));
    }
    Ok(())
}

fn read_reg_sz(subkey: &str, value_name: Option<&str>) -> Option<String> {
    let subkey_w = to_wide(subkey);
    let mut hkey = HKEY::default();
    let status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            None,
            KEY_READ,
            &mut hkey,
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let _guard = OwnedHKey(hkey);

    let name_w = value_name.map(to_wide);
    let name_ptr = name_w
        .as_ref()
        .map(|v| PCWSTR(v.as_ptr()))
        .unwrap_or(PCWSTR::null());

    let mut reg_type = REG_VALUE_TYPE::default();
    let mut byte_len: u32 = 0;
    let query_len = unsafe {
        RegQueryValueExW(hkey, name_ptr, None, Some(&mut reg_type), None, Some(&mut byte_len))
    };
    if query_len != ERROR_SUCCESS || byte_len < 2 {
        return None;
    }

    let mut buf = vec![0u8; byte_len as usize];
    let query_val = unsafe {
        RegQueryValueExW(
            hkey,
            name_ptr,
            None,
            Some(&mut reg_type),
            Some(buf.as_mut_ptr()),
            Some(&mut byte_len),
        )
    };
    if query_val != ERROR_SUCCESS || reg_type != REG_SZ {
        return None;
    }

    let u16_len = (byte_len as usize) / 2;
    let wide: Vec<u16> = buf
        .as_chunks::<2>()
        .0
        .iter()
        .take(u16_len)
        .map(|&pair| u16::from_le_bytes(pair))
        .take_while(|&ch| ch != 0)
        .collect();
    Some(String::from_utf16_lossy(&wide))
}

fn register_prog_id(
    prog_id: &str,
    friendly_name: &str,
    icon_str: &str,
    open_url_cmd: &str,
) -> Result<(), String> {
    let class_key = format!(r"Software\Classes\{prog_id}");
    write_reg_sz(&class_key, None, friendly_name)?;
    write_reg_sz(&class_key, Some("FriendlyTypeName"), friendly_name)?;
    write_reg_sz(
        &format!(r"{class_key}\Application"),
        Some("ApplicationName"),
        "Luna",
    )?;
    write_reg_sz(
        &format!(r"{class_key}\Application"),
        Some("ApplicationIcon"),
        icon_str,
    )?;
    write_reg_sz(&format!(r"{class_key}\DefaultIcon"), None, icon_str)?;
    write_reg_sz(&format!(r"{class_key}\shell\open\command"), None, open_url_cmd)?;
    Ok(())
}

/// Register Luna under HKCU so Windows Settings -> Default apps lists Luna as a web browser and PDF viewer.
pub fn ensure_registered() -> Result<(), String> {
    let exe_path = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_str = exe_path.to_string_lossy();
    let icon_str = format!("{exe_str},0");
    let launch_cmd = format!("\"{exe_str}\"");
    let open_url_cmd = format!("\"{exe_str}\" \"%1\"");

    write_reg_sz(
        r"Software\RegisteredApplications",
        Some("Luna"),
        r"Software\Clients\StartMenuInternet\Luna\Capabilities",
    )?;

    write_reg_sz(r"Software\Clients\StartMenuInternet\Luna", None, "Luna")?;
    write_reg_sz(
        r"Software\Clients\StartMenuInternet\Luna\DefaultIcon",
        None,
        &icon_str,
    )?;
    write_reg_sz(
        r"Software\Clients\StartMenuInternet\Luna\shell\open\command",
        None,
        &launch_cmd,
    )?;

    let cap_key = r"Software\Clients\StartMenuInternet\Luna\Capabilities";
    write_reg_sz(cap_key, Some("ApplicationName"), "Luna")?;
    write_reg_sz(
        cap_key,
        Some("ApplicationDescription"),
        "Fast, low-RAM, zero-bloat Windows desktop web browser.",
    )?;
    write_reg_sz(cap_key, Some("ApplicationIcon"), &icon_str)?;
    write_reg_sz(
        r"Software\Clients\StartMenuInternet\Luna\Capabilities\Startmenu",
        Some("StartMenuInternet"),
        "Luna",
    )?;

    let url_assoc_key = r"Software\Clients\StartMenuInternet\Luna\Capabilities\URLAssociations";
    write_reg_sz(url_assoc_key, Some("http"), PROG_ID)?;
    write_reg_sz(url_assoc_key, Some("https"), PROG_ID)?;

    let file_assoc_key = r"Software\Clients\StartMenuInternet\Luna\Capabilities\FileAssociations";
    write_reg_sz(file_assoc_key, Some(".htm"), PROG_ID)?;
    write_reg_sz(file_assoc_key, Some(".html"), PROG_ID)?;
    write_reg_sz(file_assoc_key, Some(".xhtml"), PROG_ID)?;
    write_reg_sz(file_assoc_key, Some(".pdf"), PDF_PROG_ID)?;

    register_prog_id(PROG_ID, "Luna HTML Document", &icon_str, &open_url_cmd)?;
    register_prog_id(PDF_PROG_ID, "Luna PDF Document", &icon_str, &open_url_cmd)?;

    write_reg_sz(r"Software\Classes\.htm\OpenWithProgids", Some(PROG_ID), "")?;
    write_reg_sz(r"Software\Classes\.html\OpenWithProgids", Some(PROG_ID), "")?;
    write_reg_sz(r"Software\Classes\.pdf\OpenWithProgids", Some(PDF_PROG_ID), "")?;

    if let Some(exe_name) = exe_path.file_name().and_then(|n| n.to_str()) {
        let app_key = format!(r"Software\Classes\Applications\{exe_name}");
        write_reg_sz(&app_key, Some("FriendlyAppName"), "Luna")?;
        write_reg_sz(&format!(r"{app_key}\DefaultIcon"), None, &icon_str)?;
        write_reg_sz(&format!(r"{app_key}\shell\open\command"), None, &open_url_cmd)?;
        for ext in [".htm", ".html", ".xhtml", ".pdf"] {
            write_reg_sz(&format!(r"{app_key}\SupportedTypes"), Some(ext), "")?;
        }
    }

    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
    Ok(())
}

/// Check whether Windows currently routes both HTTP and HTTPS links to Luna.
pub fn is_default_browser() -> bool {
    let https_prog = read_reg_sz(
        r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice",
        Some("ProgId"),
    );
    let http_prog = read_reg_sz(
        r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\http\UserChoice",
        Some("ProgId"),
    );
    https_prog.as_deref() == Some(PROG_ID) && http_prog.as_deref() == Some(PROG_ID)
}

/// Register Luna and open Windows Default Apps right at Luna's entry.
pub fn open_default_apps_for_luna() -> Result<(), String> {
    ensure_registered()?;

    let deep_link = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("ms-settings:defaultapps?registeredAppUser=Luna"),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    if (deep_link.0 as isize) > 32 {
        return Ok(());
    }

    let fallback = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("ms-settings:defaultapps"),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    if (fallback.0 as isize) > 32 {
        Ok(())
    } else {
        Err("Failed to open Windows Default apps settings".to_string())
    }
}

/// Extract launchable URLs / HTML file paths from CLI arguments.
pub fn extract_launch_urls<I, S>(args: I) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut urls = Vec::new();
    for raw in args.into_iter().skip(1) {
        let trimmed = raw.as_ref().trim().trim_matches('"');
        if trimmed.is_empty() || trimmed.starts_with('-') || trimmed.starts_with('/') {
            continue;
        }
        if let Ok(parsed) = tauri::Url::parse(trimmed) {
            if matches!(
                parsed.scheme(),
                "http" | "https" | "file" | "luna" | "minibrowser"
            ) {
                urls.push(trimmed.to_string());
                continue;
            }
        }
        let path = Path::new(trimmed);
        if path.is_file() {
            if let Ok(file_url) = tauri::Url::from_file_path(path) {
                urls.push(file_url.to_string());
            }
        }
    }
    urls
}

/// Forward launch URLs (or a focus ping) to an already running Luna instance if present.
pub fn try_forward_to_running_instance(urls: &[String]) -> bool {
    for attempt in 0..4 {
        match OpenOptions::new().read(true).write(true).open(PIPE_NAME) {
            Ok(mut pipe) => {
                if urls.is_empty() {
                    let _ = writeln!(pipe, "FOCUS");
                } else {
                    for url in urls {
                        let _ = writeln!(pipe, "OPEN\t{url}");
                    }
                }
                let _ = pipe.flush();
                return true;
            }
            Err(err) if err.raw_os_error() == Some(231) && attempt < 3 => {
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            Err(_) => return false,
        }
    }
    false
}

/// Listen for secondary launches and open forwarded links in the running Luna window.
pub fn spawn_single_instance_server(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut server = match ServerOptions::new()
            .first_pipe_instance(true)
            .create(PIPE_NAME)
        {
            Ok(s) => s,
            Err(err) => {
                eprintln!("[instance] Single-instance pipe server unavailable: {err}");
                return;
            }
        };

        loop {
            if server.connect().await.is_err() {
                break;
            }
            let connected = server;
            server = match ServerOptions::new().create(PIPE_NAME) {
                Ok(next) => next,
                Err(err) => {
                    eprintln!("[instance] Failed to queue next pipe instance: {err}");
                    break;
                }
            };

            let app_conn = app.clone();
            tauri::async_runtime::spawn(async move {
                let mut reader = BufReader::new(connected);
                let mut line = String::new();
                let mut urls = Vec::new();
                while let Ok(bytes) = reader.read_line(&mut line).await {
                    if bytes == 0 {
                        break;
                    }
                    let trimmed = line.trim();
                    if let Some(url) = trimmed.strip_prefix("OPEN\t") {
                        if !url.is_empty() {
                            urls.push(url.to_string());
                        }
                    }
                    line.clear();
                }

                let app_ui = app_conn.clone();
                let _ = app_conn.run_on_main_thread(move || {
                    if let Some(w) = app_ui.get_window("main") {
                        let _ = w.unminimize();
                        let _ = w.show();
                        let _ = w.set_focus();
                    }
                    for url in urls {
                        if let Err(err) = create_tab(&app_ui, Some(&url), true) {
                            eprintln!("[instance] Could not open forwarded URL '{url}': {err}");
                        }
                    }
                });
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_http_https_and_ignores_flags() {
        let args = [
            r"C:\Users\ademi\AppData\Local\MiniBrowser\minibrowser.exe",
            "--no-sandbox",
            "https://example.com/a?x=1",
            "/prefetch:1",
            "http://localhost:3000",
        ];
        assert_eq!(
            extract_launch_urls(args),
            vec![
                "https://example.com/a?x=1".to_string(),
                "http://localhost:3000".to_string()
            ]
        );
    }
}
