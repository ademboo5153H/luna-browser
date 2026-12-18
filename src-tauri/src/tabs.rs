use serde::Serialize;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{
    webview::{PageLoadEvent, WebviewBuilder},
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, PhysicalSize, Webview, WebviewUrl,
    Window,
};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2_19, ICoreWebView2_3, ICoreWebView2_8, COREWEBVIEW2_KEY_EVENT_KIND,
    COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN, COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN,
    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    COREWEBVIEW2_PHYSICAL_KEY_STATUS,
};
use webview2_com::{AcceleratorKeyPressedEventHandler, TrySuspendCompletedHandler};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_ADD, VK_CONTROL, VK_F11, VK_F5, VK_MENU, VK_NUMPAD0, VK_OEM_MINUS,
    VK_OEM_PLUS, VK_SHIFT, VK_SUBTRACT, VK_TAB,
};
use windows_core::{Interface, BOOL};

use crate::config::{favicon_url_for, profile_dir, AppConfig, ConfigState, WEBVIEW_BROWSER_ARGS};
use crate::downloader::DownloadManager;
use crate::history::HistoryState;
use crate::webview_hooks::{
    attach_stage3_hooks, cleanup_permissions_for_tab, PermissionManager, PermissionPromptPayload,
};

pub const TAB_ROW_HEIGHT: f64 = 38.0;
pub const TOOLBAR_HEIGHT: f64 = 42.0;
pub const TOP_BAR_HEIGHT: f64 = TAB_ROW_HEIGHT + TOOLBAR_HEIGHT;
pub const BOOKMARKS_BAR_HEIGHT: f64 = 30.0;
pub const BOOKMARK_EDITOR_HEIGHT: f64 = 38.0;
pub const FIND_BAR_HEIGHT: f64 = 34.0;
pub const PERMISSION_BAR_HEIGHT: f64 = 34.0;
pub const DOWNLOAD_DRAWER_WIDTH: f64 = 320.0;
pub const SETTINGS_URL: &str = "luna://settings";
pub const HISTORY_URL: &str = "luna://history";
pub const NEWTAB_URL: &str = "luna://newtab";

fn canonical_internal_url(url: &str) -> &str {
    match url {
        "minibrowser://settings" => SETTINGS_URL,
        "minibrowser://history" => HISTORY_URL,
        "minibrowser://newtab" => NEWTAB_URL,
        _ => url,
    }
}

pub fn internal_html_for_url(url: &str) -> Option<&'static str> {
    match canonical_internal_url(url) {
        SETTINGS_URL => Some("settings.html"),
        HISTORY_URL => Some("history.html"),
        NEWTAB_URL => Some("newtab.html"),
        _ => None,
    }
}

fn normalize_display_url(raw_url: &str, active_internal_url: Option<&str>) -> String {
    if raw_url == SETTINGS_URL || raw_url.ends_with("/settings.html") {
        SETTINGS_URL.to_string()
    } else if raw_url == HISTORY_URL || raw_url.ends_with("/history.html") {
        HISTORY_URL.to_string()
    } else if raw_url == NEWTAB_URL || raw_url.ends_with("/newtab.html") {
        NEWTAB_URL.to_string()
    } else if let Some(internal) = active_internal_url {
        internal.to_string()
    } else {
        raw_url.to_string()
    }
}

pub type TabId = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SleepState {
    Active,
    SoftSlept,
    HardUnloaded,
}

#[derive(Debug, Clone)]
pub struct TabState {
    pub id: TabId,
    pub url: String,
    pub title: String,
    pub favicon: Option<String>,
    pub last_active: Instant,
    pub sleep_state: SleepState,
    pub webview_label: Option<String>,
    pub is_loading: bool,
    pub zoom_factor: f64,
    pub last_history_entry_id: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TabSummary {
    pub id: TabId,
    pub url: String,
    pub title: String,
    pub favicon: Option<String>,
    pub sleep_state: SleepState,
    pub is_loading: bool,
    pub zoom_factor: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ShellStatePayload {
    pub active_tab_id: TabId,
    pub tabs: Vec<TabSummary>,
    pub find_open: bool,
    pub bookmark_editor_open: bool,
    pub show_bookmarks_bar: bool,
    pub theme: String,
    pub active_permission: Option<PermissionPromptPayload>,
}

pub struct TabStore {
    pub tabs: HashMap<TabId, TabState>,
    pub tab_order: Vec<TabId>,
    pub active_tab_id: TabId,
    pub next_tab_id: TabId,
    pub next_webview_seq: u64,
    pub find_open: bool,
    pub bookmark_editor_open: bool,
    pub is_fullscreen: bool,
}

pub struct TabManager {
    pub store: Mutex<TabStore>,
}

impl TabManager {
    pub fn new() -> Self {
        Self {
            store: Mutex::new(TabStore {
                tabs: HashMap::new(),
                tab_order: Vec::new(),
                active_tab_id: 0,
                next_tab_id: 1,
                next_webview_seq: 1,
                find_open: false,
                bookmark_editor_open: false,
                is_fullscreen: false,
            }),
        }
    }

    pub fn snapshot(
        &self,
        active_permission: Option<PermissionPromptPayload>,
        cfg: &AppConfig,
    ) -> ShellStatePayload {
        let Ok(store) = self.store.lock() else {
            return ShellStatePayload {
                active_tab_id: 0,
                tabs: Vec::new(),
                find_open: false,
                bookmark_editor_open: false,
                show_bookmarks_bar: cfg.show_bookmarks_bar,
                theme: cfg.theme.clone(),
                active_permission,
            };
        };

        let tabs = store
            .tab_order
            .iter()
            .filter_map(|id| store.tabs.get(id))
            .map(|t| TabSummary {
                id: t.id,
                url: t.url.clone(),
                title: t.title.clone(),
                favicon: t.favicon.clone(),
                sleep_state: t.sleep_state,
                is_loading: t.is_loading,
                zoom_factor: t.zoom_factor,
            })
            .collect();

        ShellStatePayload {
            active_tab_id: store.active_tab_id,
            tabs,
            find_open: store.find_open,
            bookmark_editor_open: store.bookmark_editor_open,
            show_bookmarks_bar: cfg.show_bookmarks_bar,
            theme: cfg.theme.clone(),
            active_permission,
        }
    }

    pub fn active_label(&self) -> Option<String> {
        let store = self.store.lock().ok()?;
        store
            .tabs
            .get(&store.active_tab_id)
            .and_then(|t| t.webview_label.clone())
    }

    pub fn active_tab_id(&self) -> Option<TabId> {
        let store = self.store.lock().ok()?;
        (store.active_tab_id != 0).then_some(store.active_tab_id)
    }

    pub fn is_find_open(&self) -> bool {
        self.store.lock().map(|s| s.find_open).unwrap_or(false)
    }

    pub fn is_bookmark_editor_open(&self) -> bool {
        self.store
            .lock()
            .map(|s| s.bookmark_editor_open)
            .unwrap_or(false)
    }

    pub fn is_fullscreen(&self) -> bool {
        self.store.lock().map(|s| s.is_fullscreen).unwrap_or(false)
    }
}

impl Default for TabManager {
    fn default() -> Self {
        Self::new()
    }
}

pub fn emit_shell_state(app: &AppHandle) {
    let state = app.state::<TabManager>();
    let active_permission = app.state::<PermissionManager>().current_prompt();
    let cfg = app.state::<ConfigState>().snapshot();
    let _ = app.emit(
        "shell-state-changed",
        state.snapshot(active_permission, &cfg),
    );
}

/// Compute logical position and size for child WebViews below the top bar (and optional bars/drawer).
pub fn child_webview_bounds(
    physical_size: PhysicalSize<u32>,
    scale_factor: f64,
    bookmarks_bar_open: bool,
    bookmark_editor_open: bool,
    find_open: bool,
    permission_open: bool,
    downloads_open: bool,
) -> (LogicalPosition<f64>, LogicalSize<f64>) {
    let sf = if scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let top_offset = TOP_BAR_HEIGHT
        + if bookmarks_bar_open {
            BOOKMARKS_BAR_HEIGHT
        } else {
            0.0
        }
        + if bookmark_editor_open {
            BOOKMARK_EDITOR_HEIGHT
        } else {
            0.0
        }
        + if find_open { FIND_BAR_HEIGHT } else { 0.0 }
        + if permission_open {
            PERMISSION_BAR_HEIGHT
        } else {
            0.0
        };
    let drawer_w = if downloads_open {
        DOWNLOAD_DRAWER_WIDTH
    } else {
        0.0
    };
    let logical_w = ((physical_size.width as f64) / sf - drawer_w).max(0.0);
    let logical_h = ((physical_size.height as f64) / sf - top_offset).max(0.0);
    (
        LogicalPosition::new(0.0, top_offset),
        LogicalSize::new(logical_w, logical_h),
    )
}

/// Compute edge-to-edge child WebView bounds when an element or window is fullscreen.
pub fn fullscreen_child_bounds(
    physical_size: PhysicalSize<u32>,
    scale_factor: f64,
) -> (LogicalPosition<f64>, LogicalSize<f64>) {
    let sf = if scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let logical_w = ((physical_size.width as f64) / sf).max(0.0);
    let logical_h = ((physical_size.height as f64) / sf).max(0.0);
    (
        LogicalPosition::new(0.0, 0.0),
        LogicalSize::new(logical_w, logical_h),
    )
}

/// Sync the active child WebView position and size after window resize, DPI change, or bar toggles.
pub fn sync_active_child_bounds(
    app: &AppHandle,
    physical_size: PhysicalSize<u32>,
    scale_factor: f64,
) {
    let state = app.state::<TabManager>();
    let is_fullscreen = state.is_fullscreen();
    let bookmarks_bar_open = app.state::<ConfigState>().snapshot().show_bookmarks_bar;
    let bookmark_editor_open = state.is_bookmark_editor_open();
    let find_open = state.is_find_open();
    let permission_open = app.state::<PermissionManager>().current_prompt().is_some();
    let downloads_open = app.state::<DownloadManager>().is_drawer_open();
    let Some(label) = state.active_label() else {
        return;
    };

    if let Some(webview) = app.get_webview(&label) {
        let (pos, size) = if is_fullscreen {
            fullscreen_child_bounds(physical_size, scale_factor)
        } else {
            child_webview_bounds(
                physical_size,
                scale_factor,
                bookmarks_bar_open,
                bookmark_editor_open,
                find_open,
                permission_open,
                downloads_open,
            )
        };
        if let Err(err) = webview.set_position(pos) {
            eprintln!("[tabs] Failed to set child webview position: {err}");
        }
        if let Err(err) = webview.set_size(size) {
            eprintln!("[tabs] Failed to set child webview size: {err}");
        }
    }
}

pub fn sync_active_bounds_from_window(app: &AppHandle) {
    if let Some(main_window) = app.get_window("main") {
        if let (Ok(size), Ok(scale_factor)) = (main_window.inner_size(), main_window.scale_factor())
        {
            sync_active_child_bounds(app, size, scale_factor);
        }
    }
}

fn spawn_tab_webview(
    app: &AppHandle,
    main_window: &Window,
    tab_id: TabId,
    label: &str,
    target_url: &str,
    zoom_factor: f64,
    visible: bool,
) -> tauri::Result<Webview> {
    let internal_page = internal_html_for_url(target_url);
    let is_internal = internal_page.is_some();
    let internal_url_owned = is_internal.then(|| target_url.to_string());
    let webview_url = if let Some(html_path) = internal_page {
        WebviewUrl::App(html_path.into())
    } else {
        let parsed_url: tauri::Url = target_url
            .parse()
            .or_else(|_| "https://www.google.com".parse())
            .map_err(|e| tauri::Error::Io(std::io::Error::other(format!("invalid url: {e}"))))?;
        WebviewUrl::External(parsed_url)
    };

    let size = main_window.inner_size()?;
    let scale_factor = main_window.scale_factor()?;
    let tab_mgr = app.state::<TabManager>();
    let bookmarks_bar_open = app.state::<ConfigState>().snapshot().show_bookmarks_bar;
    let bookmark_editor_open = tab_mgr.is_bookmark_editor_open();
    let find_open = tab_mgr.is_find_open();
    let permission_open = app.state::<PermissionManager>().current_prompt().is_some();
    let downloads_open = app.state::<DownloadManager>().is_drawer_open();
    let (pos, child_size) = child_webview_bounds(
        size,
        scale_factor,
        bookmarks_bar_open,
        bookmark_editor_open,
        find_open,
        permission_open,
        downloads_open,
    );

    let app_for_load = app.clone();
    let app_for_title = app.clone();

    let builder = WebviewBuilder::new(label, webview_url)
        .data_directory(profile_dir())
        .additional_browser_args(WEBVIEW_BROWSER_ARGS)
        .on_page_load(move |_webview, payload| {
            let state = app_for_load.state::<TabManager>();
            let raw_url = payload.url().to_string();
            let display_url = normalize_display_url(&raw_url, internal_url_owned.as_deref());
            let favicon = favicon_url_for(&display_url);
            let mut completed_visit = None;
            if let Ok(mut store) = state.store.lock() {
                if let Some(tab) = store.tabs.get_mut(&tab_id) {
                    tab.url = display_url.clone();
                    tab.favicon = favicon;
                    tab.is_loading = matches!(payload.event(), PageLoadEvent::Started);
                    if matches!(payload.event(), PageLoadEvent::Started) {
                        tab.last_history_entry_id = None;
                        if !is_internal {
                            tab.title = display_url.clone();
                        }
                    } else {
                        completed_visit = Some((display_url.clone(), tab.title.clone()));
                    }
                }
            }
            if matches!(payload.event(), PageLoadEvent::Finished) {
                if let Some((url, title)) = completed_visit {
                    match app_for_load
                        .state::<HistoryState>()
                        .record_visit(&url, &title)
                    {
                        Ok(Some(entry_id)) => {
                            if let Ok(mut store) = state.store.lock() {
                                if let Some(tab) = store.tabs.get_mut(&tab_id) {
                                    if tab.url == url {
                                        tab.last_history_entry_id = Some(entry_id);
                                    }
                                }
                            }
                            let _ = app_for_load.emit("history-changed", ());
                        }
                        Ok(None) => {}
                        Err(err) => eprintln!("[history] Could not record visit: {err}"),
                    }
                }
                persist_session_urls(&app_for_load);
            }
            emit_shell_state(&app_for_load);
        })
        .on_document_title_changed(move |_webview, title| {
            let state = app_for_title.state::<TabManager>();
            let mut history_entry_id = None;
            if let Ok(mut store) = state.store.lock() {
                if let Some(tab) = store.tabs.get_mut(&tab_id) {
                    history_entry_id = tab.last_history_entry_id;
                    tab.title = if title.is_empty() {
                        "New Tab".to_string()
                    } else {
                        title.clone()
                    };
                }
            }
            if let Some(id) = history_entry_id {
                if let Err(err) = app_for_title
                    .state::<HistoryState>()
                    .update_title(id, &title)
                {
                    eprintln!("[history] Could not update title: {err}");
                }
                let _ = app_for_title.emit("history-changed", ());
            }
            emit_shell_state(&app_for_title);
        });

    let webview = main_window.add_child(builder, pos, child_size)?;
    attach_accelerator_handler(&webview, app.clone());
    attach_stage3_hooks(&webview, app.clone(), tab_id, is_internal);

    if (zoom_factor - 1.0).abs() > f64::EPSILON {
        let _ = webview.set_zoom(zoom_factor);
    }
    if !visible {
        let _ = webview.hide();
        set_webview_memory_level(&webview, true);
    }

    Ok(webview)
}

/// Attach `AcceleratorKeyPressed` COM handler so shortcuts work inside any WebView (top chrome or page).
pub fn attach_accelerator_handler(webview: &Webview, app: AppHandle) {
    let _ = webview.with_webview(move |platform_webview| {
        let controller = platform_webview.controller();
        let handler = AcceleratorKeyPressedEventHandler::create(Box::new(move |_sender, args| {
            let Some(args) = args else {
                return Ok(());
            };

            let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
            if unsafe { args.KeyEventKind(&mut kind) }.is_err() {
                return Ok(());
            }
            if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN
            {
                return Ok(());
            }

            let mut vkey: u32 = 0;
            if unsafe { args.VirtualKey(&mut vkey) }.is_err() {
                return Ok(());
            }

            let mut status = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
            let was_key_down = if unsafe { args.PhysicalKeyStatus(&mut status) }.is_ok() {
                status.WasKeyDown.as_bool()
            } else {
                false
            };

            let ctrl = unsafe { GetKeyState(i32::from(VK_CONTROL.0)) } < 0;
            let shift = unsafe { GetKeyState(i32::from(VK_SHIFT.0)) } < 0;
            let alt = unsafe { GetKeyState(i32::from(VK_MENU.0)) } < 0;

            if alt {
                return Ok(());
            }

            let action = match_shortcut(vkey, ctrl, shift, was_key_down);
            if let Some(shortcut) = action {
                if let Err(err) = unsafe { args.SetHandled(true) } {
                    eprintln!("[shortcuts] SetHandled failed: {err}");
                }
                let app_dispatch = app.clone();
                tauri::async_runtime::spawn(async move {
                    dispatch_shortcut(&app_dispatch, shortcut);
                });
            }

            Ok(())
        }));

        let mut token: i64 = 0;
        if let Err(err) = unsafe { controller.add_AcceleratorKeyPressed(&handler, &mut token) } {
            eprintln!("[shortcuts] Failed to attach AcceleratorKeyPressed handler: {err}");
        }
    });
}

#[derive(Debug, Clone, Copy)]
enum BrowserShortcut {
    NewTab,
    CloseTab,
    CycleTab(isize),
    FocusOmnibox,
    Reload,
    ToggleFind,
    OpenHistory,
    BookmarkPage,
    ToggleBookmarksBar,
    ToggleFullscreen,
    ZoomDelta(f64),
    ZoomReset,
}

fn match_shortcut(
    vkey: u32,
    ctrl: bool,
    shift: bool,
    was_key_down: bool,
) -> Option<BrowserShortcut> {
    if vkey == u32::from(VK_F5.0) && !ctrl && !was_key_down {
        return Some(BrowserShortcut::Reload);
    }
    if vkey == u32::from(VK_F11.0) && !ctrl && !was_key_down {
        return Some(BrowserShortcut::ToggleFullscreen);
    }

    if !ctrl {
        return None;
    }

    match vkey {
        k if k == u32::from(b'T') && !shift && !was_key_down => Some(BrowserShortcut::NewTab),
        k if k == u32::from(b'W') && !shift && !was_key_down => Some(BrowserShortcut::CloseTab),
        k if k == u32::from(VK_TAB.0) && !was_key_down => {
            Some(BrowserShortcut::CycleTab(if shift { -1 } else { 1 }))
        }
        k if k == u32::from(b'L') && !shift && !was_key_down => Some(BrowserShortcut::FocusOmnibox),
        k if k == u32::from(b'R') && !shift && !was_key_down => Some(BrowserShortcut::Reload),
        k if k == u32::from(b'F') && !shift && !was_key_down => Some(BrowserShortcut::ToggleFind),
        k if k == u32::from(b'H') && !shift && !was_key_down => Some(BrowserShortcut::OpenHistory),
        k if k == u32::from(b'D') && !shift && !was_key_down => Some(BrowserShortcut::BookmarkPage),
        k if k == u32::from(b'B') && shift && !was_key_down => {
            Some(BrowserShortcut::ToggleBookmarksBar)
        }
        k if k == u32::from(VK_OEM_PLUS.0) || k == u32::from(VK_ADD.0) => {
            Some(BrowserShortcut::ZoomDelta(0.1))
        }
        k if (k == u32::from(VK_OEM_MINUS.0) || k == u32::from(VK_SUBTRACT.0)) && !shift => {
            Some(BrowserShortcut::ZoomDelta(-0.1))
        }
        k if (k == u32::from(b'0') || k == u32::from(VK_NUMPAD0.0)) && !shift && !was_key_down => {
            Some(BrowserShortcut::ZoomReset)
        }
        _ => None,
    }
}

fn dispatch_shortcut(app: &AppHandle, shortcut: BrowserShortcut) {
    match shortcut {
        BrowserShortcut::NewTab => {
            if let Err(err) = create_tab(app, Some(NEWTAB_URL), true) {
                eprintln!("[shortcuts] New tab failed: {err}");
            } else {
                focus_omnibox(app);
            }
        }
        BrowserShortcut::CloseTab => {
            if let Some(active_id) = app.state::<TabManager>().active_tab_id() {
                if let Err(err) = close_tab(app, active_id) {
                    eprintln!("[shortcuts] Close tab failed: {err}");
                }
            }
        }
        BrowserShortcut::CycleTab(delta) => {
            if let Err(err) = cycle_active_tab(app, delta) {
                eprintln!("[shortcuts] Cycle tab failed: {err}");
            }
        }
        BrowserShortcut::FocusOmnibox => {
            focus_omnibox(app);
        }
        BrowserShortcut::Reload => {
            if let Some(label) = app.state::<TabManager>().active_label() {
                if let Some(wv) = app.get_webview(&label) {
                    let _ = wv.reload();
                }
            }
        }
        BrowserShortcut::ToggleFind => {
            toggle_find_bar(app, None);
        }
        BrowserShortcut::OpenHistory => {
            if let Err(err) = open_history_tab(app) {
                eprintln!("[shortcuts] Open history failed: {err}");
            }
        }
        BrowserShortcut::BookmarkPage => {
            if let Some(main_wv) = app.get_webview("main") {
                let _ = main_wv.set_focus();
            }
            let _ = app.emit("shortcut-bookmark", ());
        }
        BrowserShortcut::ToggleBookmarksBar => {
            let _ = app.state::<ConfigState>().update(|c| {
                c.show_bookmarks_bar = !c.show_bookmarks_bar;
            });
            sync_active_bounds_from_window(app);
            emit_shell_state(app);
            let _ = app.emit("bookmarks-changed", ());
        }
        BrowserShortcut::ToggleFullscreen => {
            let state = app.state::<TabManager>();
            if let Some(active_id) = state.active_tab_id() {
                set_tab_fullscreen(app, active_id, !state.is_fullscreen());
            }
        }
        BrowserShortcut::ZoomDelta(delta) => {
            adjust_active_zoom(app, Some(delta));
        }
        BrowserShortcut::ZoomReset => {
            adjust_active_zoom(app, None);
        }
    }
}

pub fn focus_omnibox(app: &AppHandle) {
    if let Some(main_wv) = app.get_webview("main") {
        let _ = main_wv.set_focus();
    }
    let _ = app.emit("focus-omnibox", ());
}

pub fn toggle_find_bar(app: &AppHandle, explicit_open: Option<bool>) {
    let state = app.state::<TabManager>();
    let now_open = if let Ok(mut store) = state.store.lock() {
        store.find_open = explicit_open.unwrap_or(!store.find_open);
        store.find_open
    } else {
        return;
    };

    sync_active_bounds_from_window(app);
    emit_shell_state(app);

    if now_open {
        if let Some(main_wv) = app.get_webview("main") {
            let _ = main_wv.set_focus();
        }
        let _ = app.emit("focus-find", ());
    } else if let Some(label) = state.active_label() {
        if let Some(wv) = app.get_webview(&label) {
            let _ = wv.eval("window.getSelection && window.getSelection().removeAllRanges();");
            let _ = wv.set_focus();
        }
    }
}

pub fn adjust_active_zoom(app: &AppHandle, delta: Option<f64>) {
    let state = app.state::<TabManager>();
    let (label, next_zoom) = {
        let Ok(mut store) = state.store.lock() else {
            return;
        };
        let active_id = store.active_tab_id;
        let Some(tab) = store.tabs.get_mut(&active_id) else {
            return;
        };
        let target = match delta {
            Some(d) => (tab.zoom_factor + d).clamp(0.25, 3.0),
            None => 1.0,
        };
        // Round to 2 decimals to prevent float drift (0.9 + 0.1 = 1.0)
        let rounded = (target * 100.0).round() / 100.0;
        tab.zoom_factor = rounded;
        (tab.webview_label.clone(), rounded)
    };

    if let Some(label) = label {
        if let Some(wv) = app.get_webview(&label) {
            if let Err(err) = wv.set_zoom(next_zoom) {
                eprintln!("[tabs] Failed to set zoom: {err}");
            }
        }
    }
    emit_shell_state(app);
}

pub fn set_bookmark_editor_open(app: &AppHandle, open: bool) {
    let state = app.state::<TabManager>();
    if let Ok(mut store) = state.store.lock() {
        store.bookmark_editor_open = open;
    } else {
        return;
    }

    sync_active_bounds_from_window(app);
    emit_shell_state(app);
}

fn initial_tab_title(target_url: &str) -> String {
    if target_url == SETTINGS_URL {
        return "Settings".to_string();
    }
    if target_url == HISTORY_URL {
        return "History".to_string();
    }
    if target_url == NEWTAB_URL {
        return "New Tab".to_string();
    }
    if let Ok(parsed) = tauri::Url::parse(target_url) {
        if let Some(host) = parsed.host_str() {
            return host.trim_start_matches("www.").to_string();
        }
    }
    "New Tab".to_string()
}

/// Create a dormant restored tab with no WebView2 process until the user clicks it.
pub fn create_dormant_tab(app: &AppHandle, url: Option<&str>) -> Result<TabId, String> {
    let target_url = url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(NEWTAB_URL);
    let target_url = canonical_internal_url(target_url).to_string();
    let title = initial_tab_title(&target_url);

    let state = app.state::<TabManager>();
    let tab_id = {
        let mut store = state.store.lock().map_err(|e| e.to_string())?;
        let id = store.next_tab_id;
        store.next_tab_id += 1;
        store.tabs.insert(
            id,
            TabState {
                id,
                url: target_url.clone(),
                title,
                favicon: favicon_url_for(&target_url),
                last_active: Instant::now(),
                sleep_state: SleepState::HardUnloaded,
                webview_label: None,
                is_loading: false,
                zoom_factor: 1.0,
                last_history_entry_id: None,
            },
        );
        store.tab_order.push(id);
        id
    };

    emit_shell_state(app);
    Ok(tab_id)
}

/// Enter or exit fullscreen for the active tab, expanding its child WebView edge-to-edge.
pub fn set_tab_fullscreen(app: &AppHandle, tab_id: TabId, fullscreen: bool) {
    let state = app.state::<TabManager>();
    let changed = if let Ok(mut store) = state.store.lock() {
        if fullscreen && store.active_tab_id != tab_id {
            return;
        }
        if !fullscreen && !store.is_fullscreen {
            return;
        }
        if store.is_fullscreen == fullscreen {
            false
        } else {
            store.is_fullscreen = fullscreen;
            true
        }
    } else {
        return;
    };

    if !changed {
        return;
    }

    if let Some(main_window) = app.get_window("main") {
        if let Err(err) = main_window.set_fullscreen(fullscreen) {
            eprintln!("[fullscreen] set_fullscreen({fullscreen}) failed: {err}");
        }
    }
    sync_active_bounds_from_window(app);
    if let Some(label) = state.active_label() {
        if let Some(wv) = app.get_webview(&label) {
            let _ = wv.set_focus();
        }
    }
}

/// Create a new tab and optionally activate it.
pub fn create_tab(app: &AppHandle, url: Option<&str>, activate: bool) -> Result<TabId, String> {
    let main_window = app
        .get_window("main")
        .ok_or_else(|| "Main window not found".to_string())?;
    let target_url = url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(NEWTAB_URL);
    let target_url = canonical_internal_url(target_url).to_string();
    let is_internal = internal_html_for_url(&target_url).is_some();

    let state = app.state::<TabManager>();
    let (tab_id, label, prev_active_label) = {
        let mut store = state.store.lock().map_err(|e| e.to_string())?;
        let id = store.next_tab_id;
        store.next_tab_id += 1;
        let seq = store.next_webview_seq;
        store.next_webview_seq += 1;
        let label = format!("tab-{id}-v{seq}");

        let prev_label = if activate && store.active_tab_id != 0 {
            let old_id = store.active_tab_id;
            if let Some(old_tab) = store.tabs.get_mut(&old_id) {
                old_tab.last_active = Instant::now();
                old_tab.webview_label.clone()
            } else {
                None
            }
        } else {
            None
        };

        store.tabs.insert(
            id,
            TabState {
                id,
                url: target_url.clone(),
                title: initial_tab_title(&target_url),
                favicon: favicon_url_for(&target_url),
                last_active: Instant::now(),
                sleep_state: SleepState::Active,
                webview_label: Some(label.clone()),
                is_loading: !is_internal,
                zoom_factor: 1.0,
                last_history_entry_id: None,
            },
        );
        store.tab_order.push(id);
        if activate || store.active_tab_id == 0 {
            store.active_tab_id = id;
        }

        (id, label, prev_label)
    };

    if let Some(old_label) = prev_active_label {
        if let Some(old_wv) = app.get_webview(&old_label) {
            let _ = old_wv.hide();
            set_webview_memory_level(&old_wv, true);
        }
    }

    let webview = spawn_tab_webview(
        app,
        &main_window,
        tab_id,
        &label,
        &target_url,
        1.0,
        activate,
    )
    .map_err(|e| e.to_string())?;

    if activate && app.state::<TabManager>().is_fullscreen() {
        set_tab_fullscreen(app, tab_id, false);
    }
    if activate {
        let _ = webview.set_focus();
    }

    persist_session_urls(app);
    emit_shell_state(app);
    Ok(tab_id)
}

pub fn open_settings_tab(app: &AppHandle) -> Result<TabId, String> {
    let existing_id = {
        let state = app.state::<TabManager>();
        let Ok(store) = state.store.lock() else {
            return Err("Tab store poisoned".to_string());
        };
        store
            .tab_order
            .iter()
            .copied()
            .find(|id| store.tabs.get(id).is_some_and(|t| t.url == SETTINGS_URL))
    };

    if let Some(id) = existing_id {
        switch_tab(app, id)?;
        return Ok(id);
    }

    create_tab(app, Some(SETTINGS_URL), true)
}

pub fn open_history_tab(app: &AppHandle) -> Result<TabId, String> {
    let existing_id = {
        let state = app.state::<TabManager>();
        let store = state.store.lock().map_err(|err| err.to_string())?;
        store
            .tab_order
            .iter()
            .copied()
            .find(|id| store.tabs.get(id).is_some_and(|tab| tab.url == HISTORY_URL))
    };
    if let Some(id) = existing_id {
        switch_tab(app, id)?;
        return Ok(id);
    }
    create_tab(app, Some(HISTORY_URL), true)
}

pub fn update_tab_url_from_webview(app: &AppHandle, tab_id: TabId, raw_url: String) {
    let display_url = normalize_display_url(&raw_url, None);

    let state = app.state::<TabManager>();
    let changed = if let Ok(mut store) = state.store.lock() {
        if let Some(tab) = store.tabs.get_mut(&tab_id) {
            if tab.url != display_url {
                tab.url = display_url.clone();
                tab.favicon = favicon_url_for(&display_url);
                tab.last_history_entry_id = None;
                true
            } else {
                false
            }
        } else {
            false
        }
    } else {
        false
    };

    if changed {
        persist_session_urls(app);
        emit_shell_state(app);
    }
}

pub fn navigate_active_tab(app: &AppHandle, target_url: tauri::Url) -> Result<String, String> {
    let url_str = target_url.to_string();
    let target_is_internal = internal_html_for_url(&url_str).is_some();

    let state = app.state::<TabManager>();
    let (active_id, label, current_is_internal, zoom) = {
        let store = state.store.lock().map_err(|e| e.to_string())?;
        let id = store.active_tab_id;
        let tab = store
            .tabs
            .get(&id)
            .ok_or_else(|| "Active tab not found".to_string())?;
        let lbl = tab
            .webview_label
            .clone()
            .ok_or_else(|| "Active tab has no webview".to_string())?;
        let cur_internal = internal_html_for_url(&tab.url).is_some();
        (id, lbl, cur_internal, tab.zoom_factor)
    };

    if target_is_internal || current_is_internal {
        if let Ok(mut store) = state.store.lock() {
            if let Some(tab) = store.tabs.get_mut(&active_id) {
                tab.url = url_str.clone();
                if url_str == SETTINGS_URL {
                    tab.title = "Settings".to_string();
                } else if url_str == HISTORY_URL {
                    tab.title = "History".to_string();
                } else if url_str == NEWTAB_URL {
                    tab.title = "New Tab".to_string();
                }
                tab.favicon = favicon_url_for(&url_str);
                tab.last_history_entry_id = None;
            }
        }
        recreate_tab_webview(app, active_id, &url_str, zoom)?;
        persist_session_urls(app);
        emit_shell_state(app);
        return Ok(url_str);
    }

    let webview = app
        .get_webview(&label)
        .ok_or_else(|| format!("Active webview '{label}' not found"))?;
    webview.navigate(target_url).map_err(|e| e.to_string())?;
    let _ = webview.set_focus();

    if let Ok(mut store) = state.store.lock() {
        if let Some(tab) = store.tabs.get_mut(&active_id) {
            tab.url = url_str.clone();
            tab.is_loading = true;
            tab.last_history_entry_id = None;
        }
    }
    persist_session_urls(app);
    emit_shell_state(app);
    Ok(url_str)
}

pub fn persist_session_urls(app: &AppHandle) {
    let urls: Vec<String> = {
        let state = app.state::<TabManager>();
        let Ok(store) = state.store.lock() else {
            return;
        };
        store
            .tab_order
            .iter()
            .filter_map(|id| store.tabs.get(id))
            .map(|t| t.url.clone())
            .filter(|u| u.starts_with("http://") || u.starts_with("https://"))
            .collect()
    };

    if !urls.is_empty() {
        app.state::<ConfigState>().set_session_urls(urls);
    }
}

/// Switch active tab, waking SoftSlept tabs via Resume() or recreating HardUnloaded tabs.
pub fn switch_tab(app: &AppHandle, target_id: TabId) -> Result<(), String> {
    let state = app.state::<TabManager>();
    if state.is_fullscreen() {
        if let Some(active_id) = state.active_tab_id() {
            if active_id != target_id {
                set_tab_fullscreen(app, active_id, false);
            }
        }
    }

    let (old_label, target_info) = {
        let mut store = state.store.lock().map_err(|e| e.to_string())?;
        if !store.tabs.contains_key(&target_id) {
            return Err(format!("Tab {target_id} not found"));
        }
        if store.active_tab_id == target_id {
            return Ok(());
        }

        let old_id = store.active_tab_id;
        let old_label = if let Some(old_tab) = store.tabs.get_mut(&old_id) {
            old_tab.last_active = Instant::now();
            old_tab.webview_label.clone()
        } else {
            None
        };

        store.active_tab_id = target_id;
        let target = store
            .tabs
            .get_mut(&target_id)
            .ok_or_else(|| "Target tab disappeared".to_string())?;
        target.last_active = Instant::now();
        let was_sleep = target.sleep_state;
        let existing_label = target.webview_label.clone();
        let url = target.url.clone();
        let zoom = target.zoom_factor;

        (old_label, (was_sleep, existing_label, url, zoom))
    };

    if let Some(label) = old_label {
        if let Some(wv) = app.get_webview(&label) {
            let _ = wv.hide();
            set_webview_memory_level(&wv, true);
        }
    }

    let (was_sleep, existing_label, url, zoom) = target_info;

    match existing_label {
        Some(label) if was_sleep != SleepState::HardUnloaded => {
            if let Some(wv) = app.get_webview(&label) {
                if was_sleep == SleepState::SoftSlept {
                    let _ = wv.with_webview(|pw| {
                        if let Ok(core) = unsafe { pw.controller().CoreWebView2() } {
                            if let Ok(wv3) = core.cast::<ICoreWebView2_3>() {
                                if let Err(err) = unsafe { wv3.Resume() } {
                                    eprintln!("[memory] Resume failed: {err}");
                                }
                            }
                        }
                    });
                }
                set_webview_memory_level(&wv, false);
                let _ = wv.show();
                let _ = wv.set_focus();
                if let Ok(mut store) = state.store.lock() {
                    if let Some(tab) = store.tabs.get_mut(&target_id) {
                        tab.sleep_state = SleepState::Active;
                        tab.last_active = Instant::now();
                    }
                }
                sync_active_bounds_from_window(app);
            } else {
                recreate_tab_webview(app, target_id, &url, zoom)?;
            }
        }
        _ => {
            recreate_tab_webview(app, target_id, &url, zoom)?;
        }
    }

    emit_shell_state(app);
    Ok(())
}

fn recreate_tab_webview(
    app: &AppHandle,
    tab_id: TabId,
    url: &str,
    zoom: f64,
) -> Result<(), String> {
    let main_window = app
        .get_window("main")
        .ok_or_else(|| "Main window not found".to_string())?;
    let is_internal = internal_html_for_url(url).is_some();

    let state = app.state::<TabManager>();
    let (old_label, label) = {
        let mut store = state.store.lock().map_err(|e| e.to_string())?;
        let seq = store.next_webview_seq;
        store.next_webview_seq += 1;
        let next_label = format!("tab-{tab_id}-v{seq}");
        let prev = store
            .tabs
            .get(&tab_id)
            .and_then(|t| t.webview_label.clone());
        if let Some(tab) = store.tabs.get_mut(&tab_id) {
            tab.webview_label = Some(next_label.clone());
            tab.sleep_state = SleepState::Active;
            tab.is_loading = !is_internal;
            tab.last_history_entry_id = None;
            tab.last_active = Instant::now();
        }
        (prev, next_label)
    };

    if let Some(prev_label) = old_label {
        if let Some(old_wv) = app.get_webview(&prev_label) {
            let _ = old_wv.close();
        }
    }
    cleanup_permissions_for_tab(app, tab_id);

    let wv = spawn_tab_webview(app, &main_window, tab_id, &label, url, zoom, true)
        .map_err(|e| e.to_string())?;
    let _ = wv.set_focus();
    Ok(())
}

pub fn cycle_active_tab(app: &AppHandle, delta: isize) -> Result<(), String> {
    let target_id = {
        let state = app.state::<TabManager>();
        let store = state.store.lock().map_err(|e| e.to_string())?;
        if store.tab_order.len() <= 1 {
            return Ok(());
        }
        let current_idx = store
            .tab_order
            .iter()
            .position(|&id| id == store.active_tab_id)
            .unwrap_or(0);
        let len = store.tab_order.len() as isize;
        let next_idx = ((current_idx as isize + delta).rem_euclid(len)) as usize;
        store.tab_order[next_idx]
    };

    switch_tab(app, target_id)
}

pub fn apply_tab_reorder(tab_order: &mut Vec<TabId>, tab_id: TabId, to_index: usize) -> bool {
    let Some(from_index) = tab_order.iter().position(|&id| id == tab_id) else {
        return false;
    };
    let clamped_to = to_index.min(tab_order.len().saturating_sub(1));
    if from_index == clamped_to {
        return false;
    }
    let id = tab_order.remove(from_index);
    tab_order.insert(clamped_to, id);
    true
}

pub fn reorder_tab(app: &AppHandle, tab_id: TabId, to_index: usize) -> Result<(), String> {
    let changed = {
        let state = app.state::<TabManager>();
        let mut store = state.store.lock().map_err(|e| e.to_string())?;
        apply_tab_reorder(&mut store.tab_order, tab_id, to_index)
    };
    if changed {
        persist_session_urls(app);
        emit_shell_state(app);
    }
    Ok(())
}

pub fn close_tab(app: &AppHandle, target_id: TabId) -> Result<(), String> {
    let state = app.state::<TabManager>();
    if state.is_fullscreen() && state.active_tab_id() == Some(target_id) {
        set_tab_fullscreen(app, target_id, false);
    }
    let (closing_label, next_active, need_new_tab) = {
        let mut store = state.store.lock().map_err(|e| e.to_string())?;
        let Some(pos) = store.tab_order.iter().position(|&id| id == target_id) else {
            return Err(format!("Tab {target_id} not found"));
        };
        store.tab_order.remove(pos);
        let removed = store.tabs.remove(&target_id);
        let closing_label = removed.and_then(|t| t.webview_label);

        if store.tab_order.is_empty() {
            store.active_tab_id = 0;
            (closing_label, None, true)
        } else if store.active_tab_id == target_id {
            let next_idx = pos.min(store.tab_order.len() - 1);
            let next_id = store.tab_order[next_idx];
            // Temporarily clear active_tab_id so switch_tab activates next_id properly
            store.active_tab_id = 0;
            (closing_label, Some(next_id), false)
        } else {
            (closing_label, None, false)
        }
    };

    if let Some(label) = closing_label {
        if let Some(wv) = app.get_webview(&label) {
            let _ = wv.close();
        }
    }
    cleanup_permissions_for_tab(app, target_id);

    if need_new_tab {
        create_tab(app, Some(NEWTAB_URL), true)?;
        focus_omnibox(app);
    } else if let Some(next_id) = next_active {
        switch_tab(app, next_id)?;
        persist_session_urls(app);
    } else {
        persist_session_urls(app);
        emit_shell_state(app);
    }

    Ok(())
}

/// Spawn the 5s background memory saver loop (Tier 1 Soft Sleep + Tier 2 Hard Unload with audio guard).
pub fn spawn_memory_saver_loop(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(5));
        // Skip the initial immediate tick at t=0
        interval.tick().await;

        loop {
            interval.tick().await;

            let (soft_secs, hard_secs) = app.state::<ConfigState>().snapshot().effective_memory_timeouts();

            let candidates: Vec<(TabId, String, SleepState, Duration)> = {
                let state = app.state::<TabManager>();
                let Ok(store) = state.store.lock() else {
                    continue;
                };
                let now = Instant::now();
                store
                    .tabs
                    .values()
                    .filter(|t| t.id != store.active_tab_id && t.webview_label.is_some())
                    .filter_map(|t| {
                        let label = t.webview_label.clone()?;
                        let idle = now.saturating_duration_since(t.last_active);
                        Some((t.id, label, t.sleep_state, idle))
                    })
                    .collect()
            };

            for (tab_id, label, sleep_state, idle) in candidates {
                let should_hard_unload = hard_secs > 0
                    && idle >= Duration::from_secs(hard_secs)
                    && sleep_state != SleepState::HardUnloaded;
                let should_soft_sleep = soft_secs > 0
                    && idle >= Duration::from_secs(soft_secs)
                    && sleep_state == SleepState::Active;

                if !should_hard_unload && !should_soft_sleep {
                    continue;
                }

                // Audio Guard: never suspend or unload a tab playing audio.
                if is_webview_playing_audio(&app, &label).await {
                    continue;
                }

                if should_hard_unload {
                    hard_unload_tab(&app, tab_id, &label);
                } else if should_soft_sleep {
                    soft_sleep_tab(&app, tab_id, &label);
                }
            }
        }
    });
}

async fn is_webview_playing_audio(app: &AppHandle, label: &str) -> bool {
    let Some(wv) = app.get_webview(label) else {
        return false;
    };

    let (tx, rx) = tokio::sync::oneshot::channel::<bool>();
    if wv
        .with_webview(move |pw| {
            let mut playing = false;
            if let Ok(core) = unsafe { pw.controller().CoreWebView2() } {
                if let Ok(wv8) = core.cast::<ICoreWebView2_8>() {
                    let mut raw_playing = BOOL::default();
                    if unsafe { wv8.IsDocumentPlayingAudio(&mut raw_playing) }.is_ok() {
                        playing = raw_playing.as_bool();
                    }
                }
            }
            let _ = tx.send(playing);
        })
        .is_err()
    {
        return false;
    }

    match tokio::time::timeout(Duration::from_secs(2), rx).await {
        Ok(Ok(playing)) => playing,
        // Conservatively treat timeout/drop as active audio so we don't drop live media.
        _ => true,
    }
}

fn set_webview_memory_level(wv: &Webview, low: bool) {
    let level = if low {
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
    } else {
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
    };
    let _ = wv.with_webview(move |pw| {
        if let Ok(core) = unsafe { pw.controller().CoreWebView2() } {
            if let Ok(wv19) = core.cast::<ICoreWebView2_19>() {
                if let Err(err) = unsafe { wv19.SetMemoryUsageTargetLevel(level) } {
                    eprintln!("[memory] SetMemoryUsageTargetLevel failed: {err}");
                }
            }
        }
    });
}

fn soft_sleep_tab(app: &AppHandle, tab_id: TabId, label: &str) {
    let Some(wv) = app.get_webview(label) else {
        return;
    };
    let app_done = app.clone();

    let _ = wv.with_webview(move |pw| {
        let Ok(core) = (unsafe { pw.controller().CoreWebView2() }) else {
            return;
        };
        let Ok(wv3) = core.cast::<ICoreWebView2_3>() else {
            return;
        };

        let handler = TrySuspendCompletedHandler::create(Box::new(move |hr, is_successful| {
            if hr.is_ok() && is_successful {
                let state = app_done.state::<TabManager>();
                if let Ok(mut store) = state.store.lock() {
                    if store.active_tab_id != tab_id {
                        if let Some(tab) = store.tabs.get_mut(&tab_id) {
                            if tab.sleep_state == SleepState::Active {
                                tab.sleep_state = SleepState::SoftSlept;
                            }
                        }
                    }
                }
                emit_shell_state(&app_done);
            }
            Ok(())
        }));

        if let Err(err) = unsafe { wv3.TrySuspend(&handler) } {
            eprintln!("[memory] TrySuspend failed for tab {tab_id}: {err}");
        }
    });
}

fn hard_unload_tab(app: &AppHandle, tab_id: TabId, label: &str) {
    // Re-check tab is still inactive before closing its WebView
    let still_inactive = {
        let state = app.state::<TabManager>();
        state
            .store
            .lock()
            .map(|s| s.active_tab_id != tab_id)
            .unwrap_or(false)
    };
    if !still_inactive {
        return;
    }

    if let Some(wv) = app.get_webview(label) {
        if let Err(err) = wv.close() {
            eprintln!("[memory] Hard unload close() failed for tab {tab_id}: {err}");
            return;
        }
    }
    cleanup_permissions_for_tab(app, tab_id);

    let state = app.state::<TabManager>();
    if let Ok(mut store) = state.store.lock() {
        if let Some(tab) = store.tabs.get_mut(&tab_id) {
            tab.webview_label = None;
            tab.sleep_state = SleepState::HardUnloaded;
            tab.is_loading = false;
        }
    }
    emit_shell_state(app);
}

/// Resolve omnibox input into a valid URL or search engine query URL.
pub fn resolve_omnibox_input(input: &str, cfg: &AppConfig) -> Option<tauri::Url> {
    let trimmed = input.trim().trim_matches('"');
    if trimmed.is_empty() {
        return None;
    }

    let normalized = canonical_internal_url(trimmed);
    if let Ok(url) = tauri::Url::parse(normalized) {
        if matches!(url.scheme(), "http" | "https" | "about" | "file")
            || internal_html_for_url(url.as_str()).is_some()
        {
            return Some(url);
        }
    }

    let local_path = std::path::Path::new(trimmed);
    if local_path.is_file() {
        if let Ok(file_url) = tauri::Url::from_file_path(local_path) {
            return Some(file_url);
        }
    }

    let looks_like_host = !trimmed.contains(' ')
        && (trimmed.starts_with("localhost")
            || trimmed.starts_with("127.0.0.1")
            || trimmed.contains('.'));

    if looks_like_host {
        let candidate = format!("https://{trimmed}");
        if let Ok(url) = tauri::Url::parse(&candidate) {
            return Some(url);
        }
    }

    tauri::Url::parse(&cfg.search_url(trimmed)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_internal_addresses_open_luna_pages() {
        let config = AppConfig::default();
        for (legacy, current, page) in [
            ("minibrowser://newtab", NEWTAB_URL, "newtab.html"),
            ("minibrowser://settings", SETTINGS_URL, "settings.html"),
            ("minibrowser://history", HISTORY_URL, "history.html"),
        ] {
            assert_eq!(internal_html_for_url(legacy), Some(page));
            assert_eq!(
                resolve_omnibox_input(legacy, &config).unwrap().as_str(),
                current
            );
        }
    }

    #[test]
    fn bounds_account_for_dpi_and_find_bar() {
        let size = PhysicalSize::new(1920, 1080);
        let (pos, sz) = child_webview_bounds(size, 1.5, false, false, false, false, false);
        assert_eq!(pos.x, 0.0);
        assert_eq!(pos.y, 80.0);
        assert_eq!(sz.width, 1280.0);
        assert_eq!(sz.height, 720.0 - 80.0);

        let (pos_find, sz_find) = child_webview_bounds(size, 1.5, true, false, true, false, false);
        assert_eq!(pos_find.y, 80.0 + 30.0 + 34.0);
        assert_eq!(sz_find.height, 720.0 - (80.0 + 30.0 + 34.0));

        let (pos_all, sz_all) = child_webview_bounds(size, 1.5, true, true, true, true, true);
        assert_eq!(pos_all.y, 80.0 + 30.0 + 38.0 + 34.0 + 34.0);
        assert_eq!(sz_all.width, 1280.0 - 320.0);
        assert_eq!(sz_all.height, 720.0 - (80.0 + 30.0 + 38.0 + 34.0 + 34.0));

        let (_, tiny_sz) = child_webview_bounds(
            PhysicalSize::new(200, 20),
            1.0,
            true,
            true,
            true,
            true,
            true,
        );
        assert_eq!(tiny_sz.width, 0.0);
        assert_eq!(tiny_sz.height, 0.0);
        let (_, full_sz) = fullscreen_child_bounds(size, 1.5);
        assert_eq!(full_sz.width, 1280.0);
        assert_eq!(full_sz.height, 720.0);
    }

    #[test]
    fn omnibox_resolves_urls_and_searches() {
        let cfg = AppConfig::default();
        assert_eq!(
            resolve_omnibox_input("https://example.com/a", &cfg)
                .unwrap()
                .as_str(),
            "https://example.com/a"
        );
        assert_eq!(
            resolve_omnibox_input("example.com", &cfg).unwrap().as_str(),
            "https://example.com/"
        );
        assert_eq!(
            resolve_omnibox_input("localhost:3000", &cfg)
                .unwrap()
                .as_str(),
            "https://localhost:3000/"
        );
        assert_eq!(
            resolve_omnibox_input("file:///C:/Users/ademi/doc.pdf", &cfg)
                .unwrap()
                .as_str(),
            "file:///C:/Users/ademi/doc.pdf"
        );
        assert_eq!(
            resolve_omnibox_input("rust tauri webview2", &cfg)
                .unwrap()
                .as_str(),
            "https://www.google.com/search?q=rust+tauri+webview2"
        );
    }

    #[test]
    fn shortcuts_match_expected_keys() {
        assert!(matches!(
            match_shortcut(u32::from(b'T'), true, false, false),
            Some(BrowserShortcut::NewTab)
        ));
        assert!(matches!(
            match_shortcut(u32::from(b'W'), true, false, false),
            Some(BrowserShortcut::CloseTab)
        ));
        assert!(matches!(
            match_shortcut(u32::from(VK_TAB.0), true, false, false),
            Some(BrowserShortcut::CycleTab(1))
        ));
        assert!(matches!(
            match_shortcut(u32::from(VK_TAB.0), true, true, false),
            Some(BrowserShortcut::CycleTab(-1))
        ));
        assert!(matches!(
            match_shortcut(u32::from(b'L'), true, false, false),
            Some(BrowserShortcut::FocusOmnibox)
        ));
        assert!(matches!(
            match_shortcut(u32::from(b'R'), true, false, false),
            Some(BrowserShortcut::Reload)
        ));
        assert!(matches!(
            match_shortcut(u32::from(VK_F5.0), false, false, false),
            Some(BrowserShortcut::Reload)
        ));
        assert!(matches!(
            match_shortcut(u32::from(VK_F11.0), false, false, false),
            Some(BrowserShortcut::ToggleFullscreen)
        ));
        assert!(matches!(
            match_shortcut(u32::from(b'F'), true, false, false),
            Some(BrowserShortcut::ToggleFind)
        ));
        assert!(matches!(
            match_shortcut(u32::from(b'H'), true, false, false),
            Some(BrowserShortcut::OpenHistory)
        ));
        assert!(matches!(
            match_shortcut(u32::from(b'D'), true, false, false),
            Some(BrowserShortcut::BookmarkPage)
        ));
        assert!(matches!(
            match_shortcut(u32::from(b'B'), true, true, false),
            Some(BrowserShortcut::ToggleBookmarksBar)
        ));
        assert!(matches!(
            match_shortcut(u32::from(VK_OEM_PLUS.0), true, false, false),
            Some(BrowserShortcut::ZoomDelta(d)) if d > 0.0
        ));
        assert!(matches!(
            match_shortcut(u32::from(VK_OEM_MINUS.0), true, false, false),
            Some(BrowserShortcut::ZoomDelta(d)) if d < 0.0
        ));
        assert!(matches!(
            match_shortcut(u32::from(b'0'), true, false, false),
            Some(BrowserShortcut::ZoomReset)
        ));

        // Repeat press should not spam Ctrl+T, and Ctrl+C must pass through
        assert!(match_shortcut(u32::from(b'T'), true, false, true).is_none());
        assert!(match_shortcut(u32::from(b'C'), true, false, false).is_none());
    }

    #[test]
    fn initial_tab_titles_cover_internal_and_external_urls() {
        assert_eq!(initial_tab_title(NEWTAB_URL), "New Tab");
        assert_eq!(initial_tab_title(SETTINGS_URL), "Settings");
        assert_eq!(initial_tab_title(HISTORY_URL), "History");
        assert_eq!(initial_tab_title("https://www.youtube.com/watch?v=1"), "youtube.com");
    }

    #[test]
    fn reorders_tabs_safely() {
        let mut order = vec![10, 20, 30, 40];
        assert!(apply_tab_reorder(&mut order, 10, 2));
        assert_eq!(order, vec![20, 30, 10, 40]);
        assert!(apply_tab_reorder(&mut order, 40, 0));
        assert_eq!(order, vec![40, 20, 30, 10]);
        assert!(!apply_tab_reorder(&mut order, 40, 0));
        assert!(!apply_tab_reorder(&mut order, 999, 1));
    }
}
