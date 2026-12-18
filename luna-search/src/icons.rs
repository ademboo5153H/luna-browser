use std::collections::HashMap;
use std::path::Path;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL};
use windows::Win32::UI::Shell::{
    SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON, SHGFI_USEFILEATTRIBUTES,
};
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, HICON};

const MAX_CACHED_ICONS: usize = 256;

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn cache_key_for_path(path: &str, is_dir: bool) -> String {
    if is_dir {
        return "__DIR__".to_string();
    }
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if matches!(ext.as_str(), "" | "exe" | "lnk" | "url" | "ico" | "appref-ms") {
        path.to_lowercase()
    } else {
        format!("ext:{ext}")
    }
}

pub struct IconCache {
    entries: HashMap<String, Option<HICON>>,
}

impl IconCache {
    pub fn new() -> Self {
        Self {
            entries: HashMap::with_capacity(64),
        }
    }

    pub fn clear(&mut self) {
        for h in self.entries.values().flatten() {
            unsafe {
                let _ = DestroyIcon(*h);
            }
        }
        self.entries.clear();
    }

    pub fn get_or_load(&mut self, path: &str, is_dir: bool) -> Option<HICON> {
        let key = cache_key_for_path(path, is_dir);
        if let Some(existing) = self.entries.get(&key) {
            return *existing;
        }
        if self.entries.len() >= MAX_CACHED_ICONS {
            self.clear();
        }

        let wide = to_wide(path);
        let mut shfi = SHFILEINFOW::default();
        let size = std::mem::size_of::<SHFILEINFOW>() as u32;

        let mut ok = unsafe {
            SHGetFileInfoW(
                PCWSTR(wide.as_ptr()),
                if is_dir {
                    FILE_ATTRIBUTE_DIRECTORY
                } else {
                    FILE_ATTRIBUTE_NORMAL
                },
                Some(&mut shfi),
                size,
                SHGFI_ICON | SHGFI_LARGEICON,
            )
        };

        if (ok == 0 || shfi.hIcon.0.is_null()) && !is_dir {
            ok = unsafe {
                SHGetFileInfoW(
                    PCWSTR(wide.as_ptr()),
                    FILE_ATTRIBUTE_NORMAL,
                    Some(&mut shfi),
                    size,
                    SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES,
                )
            };
        }

        let loaded = if ok != 0 && !shfi.hIcon.0.is_null() {
            Some(shfi.hIcon)
        } else {
            None
        };
        self.entries.insert(key, loaded);
        loaded
    }
}

impl Drop for IconCache {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_generic_extensions_but_keeps_exe_and_lnk_unique() {
        assert_eq!(cache_key_for_path(r"C:\A\notes.pdf", false), "ext:pdf");
        assert_eq!(cache_key_for_path(r"D:\B\report.PDF", false), "ext:pdf");
        assert_eq!(cache_key_for_path(r"C:\A", true), "__DIR__");
        assert_ne!(
            cache_key_for_path(r"C:\A\Luna.lnk", false),
            cache_key_for_path(r"C:\A\Chrome.lnk", false)
        );
    }
}
