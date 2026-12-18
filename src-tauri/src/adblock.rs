use adblock::lists::{FilterSet, ParseOptions};
use adblock::request::Request;
use adblock::Engine;
use serde::Serialize;
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager};

use crate::config::{filters_dir, ConfigState};

const FILTER_SOURCES: &[(&str, &str)] = &[
    ("easylist.txt", "https://easylist.to/easylist/easylist.txt"),
    (
        "easyprivacy.txt",
        "https://easylist.to/easylist/easyprivacy.txt",
    ),
    (
        "ublock-filters.txt",
        "https://raw.githubusercontent.com/uBlockOrigin/uAssets/master/filters/filters.txt",
    ),
];

/// Baseline network & cosmetic rules available immediately before remote lists are cached.
const BASELINE_RULES: &str = r#"
||doubleclick.net^
||googlesyndication.com^
||googleadservices.com^
||googletagservices.com^
||googletagmanager.com^
||google-analytics.com^
||adservice.google.com^
||pagead2.googlesyndication.com^
||tpc.googlesyndication.com^
||ads.youtube.com^
||youtube.com/api/stats/ads
||youtube.com/pagead/
||youtube.com/ptracking
||youtube.com/get_midroll_
||youtube.com/youtubei/v1/player/ad_break
||googlevideo.com/videoplayback*&oad=
||amazon-adsystem.com^
||adnxs.com^
||criteo.com^
||outbrain.com^
||taboola.com^
||scorecardresearch.com^
||quantserve.com^
||hotjar.com^
||mixpanel.com^
||segment.io^
||facebook.net/en_US/fbevents.js
youtube.com##ytd-ad-slot-renderer
youtube.com##ytd-banner-promo-renderer
youtube.com##ytd-promoted-sparkles-web-renderer
youtube.com##ytd-display-ad-renderer
youtube.com##ytd-in-feed-ad-layout-renderer
youtube.com###masthead-ad
youtube.com###player-ads
youtube.com##.video-ads
youtube.com##.ytp-ad-module
youtube.com##.ytp-ad-overlay-container
"#;

#[derive(Debug, Clone, Serialize)]
pub struct AdblockStatus {
    pub enabled: bool,
    pub lists_loaded: usize,
    pub blocked_count: u64,
    pub last_updated: Option<String>,
}

pub struct AdblockService {
    engine: RwLock<Arc<Engine>>,
    enabled: AtomicBool,
    blocked_count: AtomicU64,
    lists_loaded: RwLock<usize>,
}

impl AdblockService {
    pub fn load_initial(enabled: bool) -> Self {
        let (engine, lists_loaded) = build_engine_from_disk();
        Self {
            engine: RwLock::new(Arc::new(engine)),
            enabled: AtomicBool::new(enabled),
            blocked_count: AtomicU64::new(0),
            lists_loaded: RwLock::new(lists_loaded),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
    }

    pub fn blocked_count(&self) -> u64 {
        self.blocked_count.load(Ordering::Relaxed)
    }

    pub fn lists_loaded(&self) -> usize {
        self.lists_loaded.read().map(|g| *g).unwrap_or(0)
    }

    pub fn status(&self, last_updated: Option<String>) -> AdblockStatus {
        AdblockStatus {
            enabled: self.is_enabled(),
            lists_loaded: self.lists_loaded(),
            blocked_count: self.blocked_count(),
            last_updated,
        }
    }

    pub fn has_cached_lists(&self) -> bool {
        self.lists_loaded() > 0
    }

    pub fn swap_engine(&self, engine: Engine, lists_loaded: usize) {
        if let Ok(mut guard) = self.engine.write() {
            *guard = Arc::new(engine);
        }
        if let Ok(mut count) = self.lists_loaded.write() {
            *count = lists_loaded;
        }
    }

    pub fn should_block(&self, url: &str, source_url: &str, resource_type: &str) -> bool {
        if !self.is_enabled() {
            return false;
        }
        let Ok(req) = Request::new(url, source_url, resource_type, "get") else {
            return false;
        };
        let Ok(engine) = self.engine.read().map(|g| Arc::clone(&g)) else {
            return false;
        };
        let result = engine.check_network_request(&req);
        if result.should_block() {
            self.blocked_count.fetch_add(1, Ordering::Relaxed);
            true
        } else {
            false
        }
    }

    /// Build document-start script for YouTube cosmetic CSS + video ad neutralization
    /// (combining adblock-rust's cosmetic rules with lightweight player ad stripping).
    pub fn youtube_document_start_script(&self) -> String {
        let mut selectors: Vec<String> = vec![
            "ytd-ad-slot-renderer".into(),
            "ytd-banner-promo-renderer".into(),
            "ytd-promoted-sparkles-web-renderer".into(),
            "ytd-display-ad-renderer".into(),
            "ytd-in-feed-ad-layout-renderer".into(),
            "ytd-statement-banner-renderer".into(),
            "ytd-companion-slot-renderer".into(),
            "ytd-action-companion-ad-renderer".into(),
            "ytd-rich-item-renderer:has(ytd-ad-slot-renderer)".into(),
            "#masthead-ad".into(),
            "#player-ads".into(),
            ".video-ads".into(),
            ".ytp-ad-module".into(),
            ".ytp-ad-overlay-container".into(),
            ".ytp-ad-player-overlay".into(),
        ];

        let mut engine_script = String::new();
        if let Ok(engine) = self.engine.read().map(|g| Arc::clone(&g)) {
            let res = engine.url_cosmetic_resources("https://www.youtube.com/");
            for sel in res.hide_selectors {
                if !selectors.contains(&sel) && selectors.len() < 180 {
                    selectors.push(sel);
                }
            }
            if !res.injected_script.is_empty() {
                engine_script = res.injected_script;
            }
        }

        let css_rule = format!(
            "{} {{ display: none !important; visibility: hidden !important; }}",
            selectors.join(", ")
        );
        let css_json = serde_json::to_string(&css_rule).unwrap_or_else(|_| "\"\"".to_string());

        format!(
            r#"(() => {{
  const h = location.hostname;
  if (!/^(www\.|m\.|music\.)?youtube(-nocookie)?\.com$/i.test(h)) return;

  const injectCss = () => {{
    if (document.getElementById('mb-yt-cosmetic')) return;
    const target = document.head || document.documentElement;
    if (!target) return;
    const style = document.createElement('style');
    style.id = 'mb-yt-cosmetic';
    style.textContent = {css_json};
    target.appendChild(style);
  }};
  injectCss();
  document.addEventListener('DOMContentLoaded', injectCss, {{ once: true }});

  const stripAds = (obj) => {{
    if (!obj || typeof obj !== 'object') return obj;
    try {{
      if ('adPlacements' in obj) obj.adPlacements = [];
      if ('playerAds' in obj) obj.playerAds = [];
      if ('adSlots' in obj) obj.adSlots = [];
      if (obj.playerResponse && typeof obj.playerResponse === 'object') {{
        stripAds(obj.playerResponse);
      }}
    }} catch (_) {{}}
    return obj;
  }};

  try {{
    let ytInitVal;
    Object.defineProperty(window, 'ytInitialPlayerResponse', {{
      configurable: true,
      get() {{ return ytInitVal; }},
      set(v) {{ ytInitVal = stripAds(v); }}
    }});
  }} catch (_) {{}}

  try {{
    const origParse = JSON.parse;
    JSON.parse = function(text, reviver) {{
      const parsed = origParse.call(this, text, reviver);
      return stripAds(parsed);
    }};
  }} catch (_) {{}}

  try {{
    const origJson = Response.prototype.json;
    Response.prototype.json = async function() {{
      const data = await origJson.call(this);
      return stripAds(data);
    }};
  }} catch (_) {{}}

  const skipActiveAd = () => {{
    const player = document.querySelector('#movie_player, .html5-video-player');
    if (!player) return;
    const isAd = player.classList.contains('ad-showing') || player.classList.contains('ad-interrupting');
    if (isAd) {{
      const video = player.querySelector('video');
      if (video) {{
        video.muted = true;
        if (Number.isFinite(video.duration) && video.duration > 0 && video.currentTime < video.duration - 0.1) {{
          video.currentTime = video.duration;
        }}
      }}
      const skipBtn = document.querySelector('.ytp-ad-skip-button, .ytp-skip-ad-button, .ytp-ad-skip-button-modern');
      if (skipBtn && typeof skipBtn.click === 'function') skipBtn.click();
    }}
  }};

  const startObserver = () => {{
    if (!document.body) return;
    const obs = new MutationObserver(skipActiveAd);
    obs.observe(document.body, {{ childList: true, subtree: true, attributes: true, attributeFilter: ['class'] }});
    skipActiveAd();
  }};
  if (document.body) startObserver();
  else document.addEventListener('DOMContentLoaded', startObserver, {{ once: true }});

  {engine_script}
}})();"#
        )
    }

    pub fn cosmetic_css_for_url(&self, url: &str) -> Option<String> {
        if !self.is_enabled() {
            return None;
        }
        let engine = self.engine.read().ok().map(|g| Arc::clone(&g))?;
        let res = engine.url_cosmetic_resources(url);
        if res.hide_selectors.is_empty() {
            return None;
        }
        let selectors: Vec<&str> = res
            .hide_selectors
            .iter()
            .map(String::as_str)
            .take(200)
            .collect();
        Some(format!(
            "{} {{ display: none !important; }}",
            selectors.join(", ")
        ))
    }
}

fn build_engine_from_disk() -> (Engine, usize) {
    let dir = filters_dir();
    let mut filter_set = FilterSet::new(false);
    filter_set.add_filter_list(BASELINE_RULES.to_string(), ParseOptions::default());

    let mut loaded_count = 0usize;
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("txt") {
                if let Ok(contents) = fs::read_to_string(&path) {
                    if !contents.trim().is_empty() {
                        filter_set.add_filter_list(contents, ParseOptions::default());
                        loaded_count += 1;
                    }
                }
            }
        }
    }

    let engine = Engine::new_with_filter_set(filter_set);
    (engine, loaded_count)
}

/// Download EasyList, EasyPrivacy, and uBlock Filters into `%LOCALAPPDATA%\MiniBrowser\filters\`
/// and hot-swap the live `adblock::Engine`.
pub async fn update_filter_lists(app: &AppHandle) -> Result<AdblockStatus, String> {
    let dir = filters_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("failed to create filters dir: {e}"))?;

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| format!("failed to create HTTP client: {e}"))?;

    let mut downloaded_any = false;
    let mut errors = Vec::new();

    for (filename, url) in FILTER_SOURCES {
        match fetch_and_write_list(&client, &dir, filename, url).await {
            Ok(()) => downloaded_any = true,
            Err(err) => {
                eprintln!("[adblock] Failed updating {filename}: {err}");
                errors.push(format!("{filename}: {err}"));
            }
        }
    }

    if !downloaded_any && !errors.is_empty() {
        return Err(errors.join("; "));
    }

    let (engine, lists_loaded) = tokio::task::spawn_blocking(build_engine_from_disk)
        .await
        .map_err(|e| format!("filter rebuild panicked: {e}"))?;

    let adblock = app.state::<AdblockService>();
    adblock.swap_engine(engine, lists_loaded);

    let stamp = unix_timestamp_label();
    let cfg_state = app.state::<ConfigState>();
    let updated_cfg = cfg_state.update(|c| {
        c.filters_last_updated = Some(stamp.clone());
    })?;

    Ok(adblock.status(updated_cfg.filters_last_updated))
}

async fn fetch_and_write_list(
    client: &reqwest::Client,
    dir: &Path,
    filename: &str,
    url: &str,
) -> Result<(), String> {
    let resp = client
        .get(url)
        .header(
            reqwest::header::USER_AGENT,
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) MiniBrowser/0.1",
        )
        .send()
        .await
        .map_err(|e| e.to_string())?;

    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }

    let body = resp.text().await.map_err(|e| e.to_string())?;
    if body.len() < 128 {
        return Err("empty or truncated filter list".to_string());
    }

    let target = dir.join(filename);
    let tmp = dir.join(format!("{filename}.tmp"));
    fs::write(&tmp, body).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &target).map_err(|e| e.to_string())?;
    Ok(())
}

fn unix_timestamp_label() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("Updated (epoch {secs})")
}

/// Trigger a quiet one-time background fetch if no cached filter lists exist on disk yet.
pub fn spawn_initial_filter_sync_if_needed(app: AppHandle) {
    let needs_sync = {
        let adblock = app.state::<AdblockService>();
        adblock.is_enabled() && !adblock.has_cached_lists()
    };
    if !needs_sync {
        return;
    }

    tauri::async_runtime::spawn(async move {
        if let Err(err) = update_filter_lists(&app).await {
            eprintln!("[adblock] Initial background filter download failed: {err}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn baseline_rules_block_ad_and_tracker_subresources() {
        let service = AdblockService::load_initial(true);
        assert!(service.should_block(
            "https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js",
            "https://example.com/",
            "script"
        ));
        assert!(service.should_block(
            "https://www.google-analytics.com/g/collect?v=2",
            "https://example.com/",
            "xhr"
        ));
        assert!(service.should_block(
            "https://doubleclick.net/tracker/frame.html",
            "https://example.com/",
            "subdocument"
        ));
        assert!(!service.should_block(
            "https://cdn.jsdelivr.net/npm/lit@3/index.js",
            "https://example.com/",
            "script"
        ));

        service.set_enabled(false);
        assert!(!service.should_block(
            "https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js",
            "https://example.com/",
            "script"
        ));
    }
}
