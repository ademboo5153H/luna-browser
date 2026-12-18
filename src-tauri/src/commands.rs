use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::adblock::{update_filter_lists, AdblockService, AdblockStatus};
use crate::config::{
    favicon_url_for, generate_entry_id, normalize_saved_url, AppConfig, ConfigState, SavedLink,
};
use crate::default_browser::{is_default_browser, open_default_apps_for_luna};
use crate::downloader::{emit_downloads_changed, DownloadId, DownloadManager, DownloadsPayload};
use crate::history::{HistoryEntry, HistoryState};
use crate::tabs::{
    adjust_active_zoom, close_tab, create_tab, emit_shell_state, focus_omnibox,
    navigate_active_tab, open_history_tab, open_settings_tab, reorder_tab, resolve_omnibox_input,
    set_bookmark_editor_open, switch_tab, sync_active_bounds_from_window, toggle_find_bar,
    ShellStatePayload, TabId, TabManager, HISTORY_URL, SETTINGS_URL,
};
use crate::webview_hooks::{cancel_download_by_id, resolve_permission_request, PermissionManager};

#[derive(Debug, Clone, Serialize)]
pub struct BookmarksStatePayload {
    pub bookmarks: Vec<SavedLink>,
    pub quick_links: Vec<SavedLink>,
    pub show_bookmarks_bar: bool,
    pub theme: String,
    pub default_search_engine: String,
}

fn build_bookmarks_payload(cfg: &AppConfig) -> BookmarksStatePayload {
    BookmarksStatePayload {
        bookmarks: cfg.bookmarks.clone(),
        quick_links: cfg.quick_links.clone(),
        show_bookmarks_bar: cfg.show_bookmarks_bar,
        theme: cfg.theme.clone(),
        default_search_engine: cfg.default_search_engine.clone(),
    }
}

fn emit_bookmarks_changed(app: &AppHandle, cfg: &AppConfig) {
    let _ = app.emit("bookmarks-changed", build_bookmarks_payload(cfg));
}

#[derive(Debug, Clone, Serialize)]
pub struct SettingsStatePayload {
    pub config: AppConfig,
    pub adblock: AdblockStatus,
    pub is_default_browser: bool,
}

fn build_settings_payload(config: AppConfig, adblock: &AdblockService) -> SettingsStatePayload {
    let status = adblock.status(config.filters_last_updated.clone());
    SettingsStatePayload {
        config,
        adblock: status,
        is_default_browser: is_default_browser(),
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateSettingsInput {
    pub default_search_engine: String,
    pub download_dir: String,
    pub download_threads: u8,
    pub soft_sleep_secs: u64,
    pub hard_unload_secs: u64,
    #[serde(default)]
    pub ultra_saver_enabled: bool,
    pub adblock_enabled: bool,
    pub startup_behavior: String,
}

#[tauri::command]
pub fn get_shell_state(
    state: State<'_, TabManager>,
    perm_mgr: State<'_, PermissionManager>,
    config: State<'_, ConfigState>,
) -> ShellStatePayload {
    state.snapshot(perm_mgr.current_prompt(), &config.snapshot())
}

#[tauri::command]
pub async fn navigate(
    app: AppHandle,
    config: State<'_, ConfigState>,
    input: String,
) -> Result<String, String> {
    let cfg = config.snapshot();
    let target_url =
        resolve_omnibox_input(&input, &cfg).ok_or_else(|| "Empty or invalid URL".to_string())?;

    if target_url.as_str() == SETTINGS_URL {
        tokio::task::spawn_blocking(move || open_settings_tab(&app))
            .await
            .map_err(|e| e.to_string())??;
        return Ok(SETTINGS_URL.to_string());
    }
    if target_url.as_str() == HISTORY_URL {
        tokio::task::spawn_blocking(move || open_history_tab(&app))
            .await
            .map_err(|e| e.to_string())??;
        return Ok(HISTORY_URL.to_string());
    }

    tokio::task::spawn_blocking(move || navigate_active_tab(&app, target_url))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn go_back(app: AppHandle, state: State<'_, TabManager>) -> Result<(), String> {
    let label = state
        .active_label()
        .ok_or_else(|| "Active tab has no webview".to_string())?;
    let webview = app
        .get_webview(&label)
        .ok_or_else(|| format!("Active webview '{label}' not found"))?;
    webview
        .with_webview(|pw| {
            if let Ok(core) = unsafe { pw.controller().CoreWebView2() } {
                let _ = unsafe { core.GoBack() };
            }
        })
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn go_forward(app: AppHandle, state: State<'_, TabManager>) -> Result<(), String> {
    let label = state
        .active_label()
        .ok_or_else(|| "Active tab has no webview".to_string())?;
    let webview = app
        .get_webview(&label)
        .ok_or_else(|| format!("Active webview '{label}' not found"))?;
    webview
        .with_webview(|pw| {
            if let Ok(core) = unsafe { pw.controller().CoreWebView2() } {
                let _ = unsafe { core.GoForward() };
            }
        })
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn reload_active_tab(app: AppHandle, state: State<'_, TabManager>) -> Result<(), String> {
    let label = state
        .active_label()
        .ok_or_else(|| "Active tab has no webview".to_string())?;
    let webview = app
        .get_webview(&label)
        .ok_or_else(|| format!("Active webview '{label}' not found"))?;
    webview.reload().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn new_tab(app: AppHandle, url: Option<String>) -> Result<TabId, String> {
    let focus_bar = url.as_deref().is_none_or(|u| u.trim().is_empty());
    let id = tokio::task::spawn_blocking(move || {
        let res = create_tab(&app, url.as_deref(), true);
        if res.is_ok() && focus_bar {
            focus_omnibox(&app);
        }
        res
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(id)
}

#[tauri::command]
pub async fn switch_to_tab(app: AppHandle, tab_id: TabId) -> Result<(), String> {
    tokio::task::spawn_blocking(move || switch_tab(&app, tab_id))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn close_tab_by_id(app: AppHandle, tab_id: TabId) -> Result<(), String> {
    tokio::task::spawn_blocking(move || close_tab(&app, tab_id))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn reorder_tab_to(app: AppHandle, tab_id: TabId, to_index: usize) -> Result<(), String> {
    reorder_tab(&app, tab_id, to_index)
}

#[tauri::command]
pub fn set_find_open(app: AppHandle, open: bool) {
    toggle_find_bar(&app, Some(open));
}

#[tauri::command]
pub fn find_in_page(
    app: AppHandle,
    state: State<'_, TabManager>,
    query: String,
    backwards: bool,
) -> Result<(), String> {
    let label = state
        .active_label()
        .ok_or_else(|| "Active tab has no webview".to_string())?;
    let webview = app
        .get_webview(&label)
        .ok_or_else(|| format!("Active webview '{label}' not found"))?;

    if query.is_empty() {
        return webview
            .eval("window.getSelection && window.getSelection().removeAllRanges();")
            .map_err(|e| e.to_string());
    }

    let encoded_query = serde_json::to_string(&query).map_err(|e| e.to_string())?;
    let backwards_js = if backwards { "true" } else { "false" };
    let script =
        format!("window.find({encoded_query}, false, {backwards_js}, true, false, false, false);");
    webview.eval(&script).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn zoom_tab(app: AppHandle, delta: Option<f64>) {
    adjust_active_zoom(&app, delta);
}

#[tauri::command]
pub async fn resolve_permission(
    app: AppHandle,
    request_id: u64,
    decision: Option<bool>,
) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        resolve_permission_request(&app, request_id, decision);
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_downloads_state(mgr: State<'_, DownloadManager>) -> DownloadsPayload {
    mgr.snapshot()
}

#[tauri::command]
pub fn toggle_downloads_drawer(app: AppHandle, mgr: State<'_, DownloadManager>) {
    mgr.toggle_drawer();
    sync_active_bounds_from_window(&app);
    emit_downloads_changed(&app);
}

#[tauri::command]
pub fn set_downloads_drawer_open(app: AppHandle, mgr: State<'_, DownloadManager>, open: bool) {
    mgr.set_drawer_open(open);
    sync_active_bounds_from_window(&app);
    emit_downloads_changed(&app);
}

#[tauri::command]
pub fn cancel_download(app: AppHandle, download_id: DownloadId) {
    cancel_download_by_id(&app, download_id);
}

#[tauri::command]
pub fn clear_finished_downloads(app: AppHandle, mgr: State<'_, DownloadManager>) {
    mgr.clear_finished();
    emit_downloads_changed(&app);
}

#[tauri::command]
pub fn reveal_download_in_folder(file_path: String) -> Result<(), String> {
    std::process::Command::new("explorer.exe")
        .arg(format!("/select,{file_path}"))
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("failed to open Explorer: {e}"))
}

#[tauri::command]
pub async fn open_settings(app: AppHandle) -> Result<TabId, String> {
    tokio::task::spawn_blocking(move || open_settings_tab(&app))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn open_history(app: AppHandle) -> Result<TabId, String> {
    tokio::task::spawn_blocking(move || open_history_tab(&app))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn get_history(history: State<'_, HistoryState>) -> Result<Vec<HistoryEntry>, String> {
    history.entries()
}

#[tauri::command]
pub fn remove_history_entry(
    app: AppHandle,
    history: State<'_, HistoryState>,
    id: u64,
) -> Result<Vec<HistoryEntry>, String> {
    history.remove(id)?;
    let _ = app.emit("history-changed", ());
    history.entries()
}

#[tauri::command]
pub fn clear_history(
    app: AppHandle,
    history: State<'_, HistoryState>,
) -> Result<Vec<HistoryEntry>, String> {
    history.clear()?;
    let _ = app.emit("history-changed", ());
    history.entries()
}

#[tauri::command]
pub fn get_settings_state(
    config: State<'_, ConfigState>,
    adblock: State<'_, AdblockService>,
) -> SettingsStatePayload {
    build_settings_payload(config.snapshot(), &adblock)
}

#[tauri::command]
pub fn save_settings(
    config: State<'_, ConfigState>,
    adblock: State<'_, AdblockService>,
    input: UpdateSettingsInput,
) -> Result<SettingsStatePayload, String> {
    adblock.set_enabled(input.adblock_enabled);
    let updated = config.update(|c| {
        c.default_search_engine = match input.default_search_engine.as_str() {
            "duckduckgo" | "brave" | "google" => input.default_search_engine,
            _ => "google".to_string(),
        };
        if !input.download_dir.trim().is_empty() {
            c.download_dir = input.download_dir.trim().to_string();
        }
        c.download_threads = match input.download_threads {
            0 | 4 | 8 => input.download_threads,
            _ => 4,
        };
        c.soft_sleep_secs = input.soft_sleep_secs;
        c.hard_unload_secs = input.hard_unload_secs;
        c.ultra_saver_enabled = input.ultra_saver_enabled;
        c.adblock_enabled = input.adblock_enabled;
        c.startup_behavior = if input.startup_behavior == "restore_previous" {
            "restore_previous".to_string()
        } else {
            "new_tab".to_string()
        };
    })?;

    Ok(build_settings_payload(updated, &adblock))
}

#[tauri::command]
pub async fn update_adblock_filters(app: AppHandle) -> Result<AdblockStatus, String> {
    update_filter_lists(&app).await
}

#[tauri::command]
pub fn reset_site_permissions(
    config: State<'_, ConfigState>,
    adblock: State<'_, AdblockService>,
) -> SettingsStatePayload {
    config.clear_permissions();
    build_settings_payload(config.snapshot(), &adblock)
}

#[tauri::command]
pub fn get_default_browser_status() -> bool {
    is_default_browser()
}

#[tauri::command]
pub fn open_default_browser_settings() -> Result<bool, String> {
    open_default_apps_for_luna()?;
    Ok(is_default_browser())
}

#[tauri::command]
pub fn get_bookmarks_state(config: State<'_, ConfigState>) -> BookmarksStatePayload {
    build_bookmarks_payload(&config.snapshot())
}

#[tauri::command]
pub fn save_bookmark(
    app: AppHandle,
    config: State<'_, ConfigState>,
    title: String,
    url: String,
    also_add_quick_link: bool,
) -> Result<BookmarksStatePayload, String> {
    let normalized_url = normalize_saved_url(&url)
        .ok_or_else(|| "Only http/https websites can be bookmarked".to_string())?;
    let clean_title = if title.trim().is_empty() {
        normalized_url.clone()
    } else {
        title.trim().to_string()
    };
    let fav = favicon_url_for(&normalized_url);

    let updated = config.update(|c| {
        if let Some(existing) = c.bookmarks.iter_mut().find(|b| b.url == normalized_url) {
            existing.title = clean_title.clone();
            if fav.is_some() {
                existing.favicon = fav.clone();
            }
        } else {
            c.bookmarks.push(SavedLink {
                id: generate_entry_id("bm"),
                title: clean_title.clone(),
                url: normalized_url.clone(),
                favicon: fav.clone(),
            });
        }

        if also_add_quick_link {
            if let Some(existing_ql) = c.quick_links.iter_mut().find(|q| q.url == normalized_url) {
                existing_ql.title = clean_title;
                if fav.is_some() {
                    existing_ql.favicon = fav;
                }
            } else {
                c.quick_links.push(SavedLink {
                    id: generate_entry_id("ql"),
                    title: clean_title,
                    url: normalized_url,
                    favicon: fav,
                });
            }
        }
    })?;

    emit_bookmarks_changed(&app, &updated);
    emit_shell_state(&app);
    Ok(build_bookmarks_payload(&updated))
}

#[tauri::command]
pub fn remove_bookmark(
    app: AppHandle,
    config: State<'_, ConfigState>,
    url: String,
) -> Result<BookmarksStatePayload, String> {
    let target = normalize_saved_url(&url).unwrap_or_else(|| url.trim().to_string());
    let updated = config.update(|c| {
        c.bookmarks.retain(|b| b.url != target && b.url != url);
    })?;
    emit_bookmarks_changed(&app, &updated);
    emit_shell_state(&app);
    Ok(build_bookmarks_payload(&updated))
}

#[tauri::command]
pub fn toggle_bookmarks_bar(
    app: AppHandle,
    config: State<'_, ConfigState>,
) -> Result<BookmarksStatePayload, String> {
    let updated = config.update(|c| {
        c.show_bookmarks_bar = !c.show_bookmarks_bar;
    })?;
    sync_active_bounds_from_window(&app);
    emit_bookmarks_changed(&app, &updated);
    emit_shell_state(&app);
    Ok(build_bookmarks_payload(&updated))
}

#[tauri::command]
pub fn set_bookmark_editor_open_state(app: AppHandle, open: bool) {
    set_bookmark_editor_open(&app, open);
}

#[tauri::command]
pub fn add_quick_link(
    app: AppHandle,
    config: State<'_, ConfigState>,
    title: String,
    url: String,
) -> Result<BookmarksStatePayload, String> {
    let normalized_url = normalize_saved_url(&url)
        .ok_or_else(|| "Please enter a valid http/https website URL".to_string())?;
    let clean_title = if title.trim().is_empty() {
        normalized_url.clone()
    } else {
        title.trim().to_string()
    };
    let fav = favicon_url_for(&normalized_url);

    let updated = config.update(|c| {
        if let Some(existing) = c.quick_links.iter_mut().find(|q| q.url == normalized_url) {
            existing.title = clean_title;
            if fav.is_some() {
                existing.favicon = fav;
            }
        } else {
            c.quick_links.push(SavedLink {
                id: generate_entry_id("ql"),
                title: clean_title,
                url: normalized_url,
                favicon: fav,
            });
        }
    })?;

    emit_bookmarks_changed(&app, &updated);
    Ok(build_bookmarks_payload(&updated))
}

#[tauri::command]
pub fn update_quick_link(
    app: AppHandle,
    config: State<'_, ConfigState>,
    id: String,
    title: String,
    url: String,
) -> Result<BookmarksStatePayload, String> {
    let normalized_url = normalize_saved_url(&url)
        .ok_or_else(|| "Please enter a valid http/https website URL".to_string())?;
    let clean_title = if title.trim().is_empty() {
        normalized_url.clone()
    } else {
        title.trim().to_string()
    };
    let fav = favicon_url_for(&normalized_url);

    let updated = config.update(|c| {
        if let Some(item) = c.quick_links.iter_mut().find(|q| q.id == id) {
            item.title = clean_title;
            item.url = normalized_url;
            item.favicon = fav;
        }
    })?;

    emit_bookmarks_changed(&app, &updated);
    Ok(build_bookmarks_payload(&updated))
}

#[tauri::command]
pub fn remove_quick_link(
    app: AppHandle,
    config: State<'_, ConfigState>,
    id: String,
) -> Result<BookmarksStatePayload, String> {
    let updated = config.update(|c| {
        c.quick_links.retain(|q| q.id != id);
    })?;
    emit_bookmarks_changed(&app, &updated);
    Ok(build_bookmarks_payload(&updated))
}

#[tauri::command]
pub fn set_browser_theme(
    app: AppHandle,
    config: State<'_, ConfigState>,
    theme: String,
) -> Result<BookmarksStatePayload, String> {
    let chosen = match theme.as_str() {
        "espresso" => "espresso".to_string(),
        "midnight" => "midnight".to_string(),
        "obsidian" => "obsidian".to_string(),
        _ => "horizon".to_string(),
    };
    let updated = config.update(|c| {
        c.theme = chosen;
        c.ui_style_rev = 2;
    })?;
    emit_bookmarks_changed(&app, &updated);
    emit_shell_state(&app);
    Ok(build_bookmarks_payload(&updated))
}

#[tauri::command]
pub fn set_search_engine(
    app: AppHandle,
    config: State<'_, ConfigState>,
    engine: String,
) -> Result<BookmarksStatePayload, String> {
    let chosen = match engine.as_str() {
        "duckduckgo" | "brave" | "google" => engine,
        _ => "google".to_string(),
    };
    let updated = config.update(|c| {
        c.default_search_engine = chosen;
    })?;
    emit_bookmarks_changed(&app, &updated);
    Ok(build_bookmarks_payload(&updated))
}
