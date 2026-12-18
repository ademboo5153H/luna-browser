use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_WRITE,
    REG_OPTION_NON_VOLATILE, REG_SZ,
};
use windows::Win32::UI::Shell::{SHChangeNotify, ShellExecuteW, SHCNE_ASSOCCHANGED, SHCNF_IDLIST};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const APP_ID: &str = "LunaPDFViewer";
const PROG_ID: &str = "LunaNativePDF";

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
    let sub_w = to_wide(subkey);
    let mut hkey = HKEY::default();
    let st = unsafe {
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
    if st != ERROR_SUCCESS {
        return Err(format!("RegCreateKeyExW('{subkey}') failed: {:?}", st));
    }
    let _guard = OwnedHKey(hkey);

    let name_w = value_name.map(to_wide);
    let name_ptr = name_w
        .as_ref()
        .map(|v| PCWSTR(v.as_ptr()))
        .unwrap_or(PCWSTR::null());

    let data_w = to_wide(data);
    let slice =
        unsafe { std::slice::from_raw_parts(data_w.as_ptr() as *const u8, data_w.len() * 2) };
    let res = unsafe { RegSetValueExW(hkey, name_ptr, None, REG_SZ, Some(slice)) };
    if res != ERROR_SUCCESS {
        return Err(format!("RegSetValueExW('{subkey}') failed: {:?}", res));
    }
    Ok(())
}

/// Register Luna PDF under HKCU so Windows lists it in "Open with" and "Default apps" for .pdf.
pub fn ensure_pdf_viewer_registered() -> Result<(), String> {
    let exe_path = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_str = exe_path.to_string_lossy();
    let icon_str = format!("{exe_str},0");
    let open_cmd = format!("\"{exe_str}\" \"%1\"");

    write_reg_sz(
        r"Software\RegisteredApplications",
        Some(APP_ID),
        r"Software\LunaPDFViewer\Capabilities",
    )?;
    write_reg_sz(
        r"Software\LunaPDFViewer\Capabilities",
        Some("ApplicationName"),
        "Luna PDF",
    )?;
    write_reg_sz(
        r"Software\LunaPDFViewer\Capabilities",
        Some("ApplicationDescription"),
        "Instant low-RAM native Rust PDF reader.",
    )?;
    write_reg_sz(
        r"Software\LunaPDFViewer\Capabilities",
        Some("ApplicationIcon"),
        &icon_str,
    )?;
    write_reg_sz(
        r"Software\LunaPDFViewer\Capabilities\FileAssociations",
        Some(".pdf"),
        PROG_ID,
    )?;

    let class_key = format!(r"Software\Classes\{PROG_ID}");
    write_reg_sz(&class_key, None, "PDF Document")?;
    write_reg_sz(&class_key, Some("FriendlyTypeName"), "PDF Document")?;
    write_reg_sz(&format!(r"{class_key}\Application"), Some("ApplicationName"), "Luna PDF")?;
    write_reg_sz(
        &format!(r"{class_key}\Application"),
        Some("ApplicationIcon"),
        &icon_str,
    )?;
    write_reg_sz(&format!(r"{class_key}\DefaultIcon"), None, &icon_str)?;
    write_reg_sz(&format!(r"{class_key}\shell\open\command"), None, &open_cmd)?;

    write_reg_sz(r"Software\Classes\.pdf\OpenWithProgids", Some(PROG_ID), "")?;

    if let Some(exe_name) = exe_path.file_name().and_then(|n| n.to_str()) {
        let app_key = format!(r"Software\Classes\Applications\{exe_name}");
        write_reg_sz(&app_key, Some("FriendlyAppName"), "Luna PDF")?;
        write_reg_sz(&format!(r"{app_key}\DefaultIcon"), None, &icon_str)?;
        write_reg_sz(&format!(r"{app_key}\shell\open\command"), None, &open_cmd)?;
        write_reg_sz(&format!(r"{app_key}\SupportedTypes"), Some(".pdf"), "")?;
    }

    unsafe {
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
    }
    Ok(())
}

pub fn open_default_pdf_apps_settings() {
    let _ = ensure_pdf_viewer_registered();
    let res = unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("ms-settings:defaultapps?registeredAppUser=LunaPDFViewer"),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    if (res.0 as isize) <= 32 {
        unsafe {
            let _ = ShellExecuteW(
                None,
                w!("open"),
                w!("ms-settings:defaultapps"),
                None,
                None,
                SW_SHOWNORMAL,
            );
        }
    }
}
