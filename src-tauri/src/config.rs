use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

static ENTRY_SEQ: AtomicU64 = AtomicU64::new(1);

/// Shared Chromium flags passed identically to every WebView sharing `profile_dir()`.
pub const WEBVIEW_BROWSER_ARGS: &str =
    "--renderer-process-limit=4 --disable-background-networking --disk-cache-size=52428800";
pub const ULTRA_SOFT_SLEEP_SECS: u64 = 10;
pub const ULTRA_HARD_UNLOAD_SECS: u64 = 120;

/// Base MiniBrowser data directory: `%LOCALAPPDATA%\MiniBrowser`.
pub fn app_data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("AppData").join("Local"))
        })
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("MiniBrowser")
}

/// Shared persistent WebView2 profile directory: `%LOCALAPPDATA%\MiniBrowser\Profile`.
pub fn profile_dir() -> PathBuf {
    app_data_dir().join("Profile")
}

/// Filter list storage directory: `%LOCALAPPDATA%\MiniBrowser\filters`.
pub fn filters_dir() -> PathBuf {
    app_data_dir().join("filters")
}

/// Path to `%LOCALAPPDATA%\MiniBrowser\config.json`.
pub fn config_path() -> PathBuf {
    app_data_dir().join("config.json")
}

/// Default Windows Downloads directory (`%USERPROFILE%\Downloads`).
pub fn default_download_dir() -> PathBuf {
    if let Some(profile) = std::env::var_os("USERPROFILE") {
        return PathBuf::from(profile).join("Downloads");
    }
    app_data_dir().join("Downloads")
}

/// Ensure core application directories exist before WebView2 initialization.
pub fn ensure_dirs() -> std::io::Result<()> {
    fs::create_dir_all(app_data_dir())?;
    fs::create_dir_all(profile_dir())?;
    fs::create_dir_all(filters_dir())?;
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionDecision {
    Allow,
    Deny,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedLink {
    pub id: String,
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub favicon: Option<String>,
}

pub fn generate_entry_id(prefix: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = ENTRY_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}-{nanos}-{seq}")
}

pub fn normalize_saved_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(parsed) = tauri::Url::parse(trimmed) {
        if matches!(parsed.scheme(), "http" | "https") {
            return Some(parsed.to_string());
        }
        return None;
    }
    let with_https = format!("https://{trimmed}");
    tauri::Url::parse(&with_https).ok().map(|u| u.to_string())
}

pub fn favicon_url_for(url: &str) -> Option<String> {
    let parsed = tauri::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let origin = parsed.origin().ascii_serialization();
    if origin == "null" || origin.is_empty() {
        return None;
    }
    Some(format!("{origin}/favicon.ico"))
}

fn default_true() -> bool {
    true
}

fn default_theme() -> String {
    "horizon".to_string()
}

fn default_quick_links() -> Vec<SavedLink> {
    vec![
        SavedLink {
            id: "ql-youtube".into(),
            title: "YouTube".into(),
            url: "https://www.youtube.com/".into(),
            favicon: favicon_url_for("https://www.youtube.com/"),
        },
        SavedLink {
            id: "ql-gmail".into(),
            title: "Gmail".into(),
            url: "https://mail.google.com/".into(),
            favicon: favicon_url_for("https://mail.google.com/"),
        },
        SavedLink {
            id: "ql-google".into(),
            title: "Google".into(),
            url: "https://www.google.com/".into(),
            favicon: favicon_url_for("https://www.google.com/"),
        },
        SavedLink {
            id: "ql-github".into(),
            title: "GitHub".into(),
            url: "https://github.com/".into(),
            favicon: favicon_url_for("https://github.com/"),
        },
    ]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub default_search_engine: String,
    pub homepage: String,
    pub soft_sleep_secs: u64,
    pub hard_unload_secs: u64,
    #[serde(default)]
    pub ultra_saver_enabled: bool,
    pub download_dir: String,
    pub download_threads: u8,
    pub adblock_enabled: bool,
    pub startup_behavior: String,
    pub last_session_urls: Vec<String>,
    pub filters_last_updated: Option<String>,
    pub site_permissions: HashMap<String, HashMap<String, PermissionDecision>>,
    pub bookmarks: Vec<SavedLink>,
    #[serde(default = "default_quick_links")]
    pub quick_links: Vec<SavedLink>,
    #[serde(default = "default_true")]
    pub show_bookmarks_bar: bool,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default)]
    pub ui_style_rev: u8,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            default_search_engine: "google".to_string(),
            homepage: "luna://newtab".to_string(),
            soft_sleep_secs: 60,
            hard_unload_secs: 600,
            ultra_saver_enabled: false,
            download_dir: default_download_dir().to_string_lossy().into_owned(),
            download_threads: 4,
            adblock_enabled: true,
            startup_behavior: "new_tab".to_string(),
            last_session_urls: Vec::new(),
            filters_last_updated: None,
            site_permissions: HashMap::new(),
            bookmarks: Vec::new(),
            quick_links: default_quick_links(),
            show_bookmarks_bar: true,
            theme: default_theme(),
            ui_style_rev: 2,
        }
    }
}

impl AppConfig {
    pub fn load_or_default() -> Self {
        let path = config_path();
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(mut cfg) = serde_json::from_str::<Self>(&raw) {
                let mut migrated = false;
                if cfg.ui_style_rev < 2 {
                    cfg.theme = default_theme();
                    cfg.ui_style_rev = 2;
                    migrated = true;
                }
                for link in cfg.bookmarks.iter_mut().chain(cfg.quick_links.iter_mut()) {
                    if link
                        .favicon
                        .as_deref()
                        .is_some_and(|f| f.contains("google.com/s2/favicons"))
                    {
                        link.favicon = favicon_url_for(&link.url);
                        migrated = true;
                    }
                }
                if migrated {
                    let _ = cfg.save();
                }
                return cfg;
            }
        }
        let cfg = Self::default();
        let _ = cfg.save();
        cfg
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = config_path();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        fs::write(path, json)
    }

    pub fn effective_memory_timeouts(&self) -> (u64, u64) {
        if self.ultra_saver_enabled {
            (ULTRA_SOFT_SLEEP_SECS, ULTRA_HARD_UNLOAD_SECS)
        } else {
            (self.soft_sleep_secs, self.hard_unload_secs)
        }
    }

    pub fn search_url(&self, query: &str) -> String {
        let encoded: String = query
            .bytes()
            .flat_map(|b| match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    vec![b as char]
                }
                b' ' => vec!['+'],
                other => format!("%{:02X}", other).chars().collect(),
            })
            .collect();

        match self.default_search_engine.as_str() {
            "duckduckgo" => format!("https://duckduckgo.com/?q={encoded}"),
            "brave" => format!("https://search.brave.com/search?q={encoded}"),
            _ => format!("https://www.google.com/search?q={encoded}"),
        }
    }
}

pub struct ConfigState(pub Mutex<AppConfig>);

impl ConfigState {
    pub fn new(cfg: AppConfig) -> Self {
        Self(Mutex::new(cfg))
    }

    pub fn snapshot(&self) -> AppConfig {
        self.0.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn update<F>(&self, f: F) -> Result<AppConfig, String>
    where
        F: FnOnce(&mut AppConfig),
    {
        let mut guard = self.0.lock().map_err(|e| e.to_string())?;
        f(&mut guard);
        guard.save().map_err(|e| e.to_string())?;
        Ok(guard.clone())
    }

    pub fn set_session_urls(&self, urls: Vec<String>) {
        if let Ok(mut guard) = self.0.lock() {
            if guard.last_session_urls != urls {
                guard.last_session_urls = urls;
                let _ = guard.save();
            }
        }
    }

    pub fn get_permission(&self, origin: &str, permission_key: &str) -> Option<PermissionDecision> {
        let guard = self.0.lock().ok()?;
        guard
            .site_permissions
            .get(origin)
            .and_then(|map| map.get(permission_key).copied())
    }

    pub fn set_permission(
        &self,
        origin: String,
        permission_key: String,
        decision: PermissionDecision,
    ) {
        if let Ok(mut guard) = self.0.lock() {
            guard
                .site_permissions
                .entry(origin)
                .or_default()
                .insert(permission_key, decision);
            if let Err(err) = guard.save() {
                eprintln!("[config] Failed to save site permission: {err}");
            }
        }
    }

    pub fn clear_permissions(&self) {
        if let Ok(mut guard) = self.0.lock() {
            guard.site_permissions.clear();
            if let Err(err) = guard.save() {
                eprintln!("[config] Failed to clear site permissions: {err}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ultra_saver_overrides_timers_without_losing_custom_values() {
        let mut cfg = AppConfig {
            soft_sleep_secs: 300,
            hard_unload_secs: 1200,
            ultra_saver_enabled: false,
            ..AppConfig::default()
        };
        assert_eq!(cfg.effective_memory_timeouts(), (300, 1200));

        cfg.ultra_saver_enabled = true;
        assert_eq!(
            cfg.effective_memory_timeouts(),
            (ULTRA_SOFT_SLEEP_SECS, ULTRA_HARD_UNLOAD_SECS)
        );
    }
}
