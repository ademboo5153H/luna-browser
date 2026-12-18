use serde::Serialize;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::{AppHandle, Manager, Webview};
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2, ICoreWebView2Deferral, ICoreWebView2DownloadOperation,
    ICoreWebView2DownloadStartingEventArgs, ICoreWebView2PermissionRequestedEventArgs,
    ICoreWebView2Settings2, ICoreWebView2_2, ICoreWebView2_22, ICoreWebView2_4,
    COREWEBVIEW2_DOWNLOAD_STATE, COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED,
    COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED, COREWEBVIEW2_PERMISSION_KIND,
    COREWEBVIEW2_PERMISSION_KIND_CAMERA, COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ,
    COREWEBVIEW2_PERMISSION_KIND_FILE_READ_WRITE, COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION,
    COREWEBVIEW2_PERMISSION_KIND_LOCAL_FONTS, COREWEBVIEW2_PERMISSION_KIND_MICROPHONE,
    COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS,
    COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS, COREWEBVIEW2_PERMISSION_STATE_ALLOW,
    COREWEBVIEW2_PERMISSION_STATE_DEFAULT, COREWEBVIEW2_PERMISSION_STATE_DENY,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT,
    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST,
    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
};
use webview2_com::{
    take_pwstr, AddScriptToExecuteOnDocumentCreatedCompletedHandler,
    BytesReceivedChangedEventHandler, ContainsFullScreenElementChangedEventHandler,
    DownloadStartingEventHandler, ExecuteScriptCompletedHandler, GetCookiesCompletedHandler,
    NavigationCompletedEventHandler, NavigationStartingEventHandler,
    NewWindowRequestedEventHandler, PermissionRequestedEventHandler, SourceChangedEventHandler,
    StateChangedEventHandler, WebResourceRequestedEventHandler,
};
use windows::Win32::System::Com::IStream;
use windows_core::{w, Interface, BOOL, PCWSTR, PWSTR};

use crate::adblock::AdblockService;
use crate::config::{ConfigState, PermissionDecision};
use crate::downloader::{
    self, build_http_client, emit_downloads_changed, probe_head, resolve_target_path, DownloadId,
    DownloadJob, DownloadManager, DownloadStatus,
};
use crate::tabs::{
    emit_shell_state, set_tab_fullscreen, sync_active_bounds_from_window,
    update_tab_url_from_webview, TabId,
};

#[derive(Debug, Clone, Serialize)]
pub struct PermissionPromptPayload {
    pub request_id: u64,
    pub tab_id: TabId,
    pub origin: String,
    pub permission_key: String,
    pub permission_label: String,
}

struct PendingComPermission {
    args: ICoreWebView2PermissionRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
}

struct PendingComDownload {
    args: ICoreWebView2DownloadStartingEventArgs,
    op: ICoreWebView2DownloadOperation,
    deferral: ICoreWebView2Deferral,
    uri: String,
    file_name: String,
    target_path: PathBuf,
    total_bytes: u64,
}

static NEXT_PENDING_DOWNLOAD_ID: AtomicU64 = AtomicU64::new(1);

thread_local! {
    static PENDING_COM_PERMISSIONS: RefCell<HashMap<u64, PendingComPermission>> =
        RefCell::new(HashMap::new());
    static PENDING_COM_DOWNLOADS: RefCell<HashMap<u64, PendingComDownload>> =
        RefCell::new(HashMap::new());
    static NATIVE_DOWNLOAD_OPS: RefCell<HashMap<DownloadId, ICoreWebView2DownloadOperation>> =
        RefCell::new(HashMap::new());
}

pub struct PermissionManager {
    pending: Mutex<VecDeque<PermissionPromptPayload>>,
    next_id: AtomicU64,
}

impl PermissionManager {
    pub fn new() -> Self {
        Self {
            pending: Mutex::new(VecDeque::new()),
            next_id: AtomicU64::new(1),
        }
    }

    pub fn allocate_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    pub fn push(&self, prompt: PermissionPromptPayload) {
        if let Ok(mut q) = self.pending.lock() {
            q.push_back(prompt);
        }
    }

    pub fn current_prompt(&self) -> Option<PermissionPromptPayload> {
        self.pending.lock().ok()?.front().cloned()
    }

    pub fn remove(&self, request_id: u64) -> Option<PermissionPromptPayload> {
        let mut q = self.pending.lock().ok()?;
        let pos = q.iter().position(|p| p.request_id == request_id)?;
        q.remove(pos)
    }

    pub fn drain_for_tab(&self, tab_id: TabId) -> Vec<u64> {
        let Ok(mut q) = self.pending.lock() else {
            return Vec::new();
        };
        let mut removed_ids = Vec::new();
        let mut kept = VecDeque::with_capacity(q.len());
        while let Some(item) = q.pop_front() {
            if item.tab_id == tab_id {
                removed_ids.push(item.request_id);
            } else {
                kept.push_back(item);
            }
        }
        *q = kept;
        removed_ids
    }
}

impl Default for PermissionManager {
    fn default() -> Self {
        Self::new()
    }
}

/// Attach native WebView2 COM hooks inside `webview.with_webview(...)`:
/// - Stage 3: Clean desktop UA, smart `NewWindowRequested`, deferred `PermissionRequested`
/// - Stage 4: `DownloadStarting` hybrid handoff + `HttpOnly` cookie extraction
/// - Stage 5: Scoped subresource `WebResourceRequested` adblock, YouTube scriptlets, and `SourceChanged`
pub fn attach_stage3_hooks(webview: &Webview, app: AppHandle, tab_id: TabId, is_internal: bool) {
    let _ = webview.with_webview(move |platform_webview| {
        let controller = platform_webview.controller();
        let Ok(core) = (unsafe { controller.CoreWebView2() }) else {
            eprintln!("[hooks] Failed to acquire ICoreWebView2 for tab {tab_id}");
            return;
        };

        if is_internal {
            attach_new_window_handler(&core, app);
            return;
        }

        apply_clean_user_agent(&core);
        attach_new_window_handler(&core, app.clone());
        attach_permission_handler(&core, app.clone(), tab_id);
        attach_fullscreen_handler(&core, app.clone(), tab_id);
        attach_download_starting_handler(&core, app.clone());
        attach_source_changed_handler(&core, app.clone(), tab_id);
        attach_adblock_hooks(&core, app);
    });
}

fn apply_clean_user_agent(core: &ICoreWebView2) {
    let Ok(settings) = (unsafe { core.Settings() }) else {
        eprintln!("[hooks] Failed to acquire ICoreWebView2Settings");
        return;
    };
    let Ok(settings2) = settings.cast::<ICoreWebView2Settings2>() else {
        return;
    };

    let mut raw_ptr = PWSTR::null();
    let current_ua = if unsafe { settings2.UserAgent(&mut raw_ptr) }.is_ok() {
        take_pwstr(raw_ptr)
    } else {
        String::new()
    };

    let cleaned = clean_desktop_user_agent(&current_ua);
    let wide: Vec<u16> = cleaned.encode_utf16().chain(std::iter::once(0)).collect();
    if let Err(err) = unsafe { settings2.SetUserAgent(PCWSTR(wide.as_ptr())) } {
        eprintln!("[hooks] SetUserAgent failed: {err}");
    }
}

fn attach_fullscreen_handler(core: &ICoreWebView2, app: AppHandle, tab_id: TabId) {
    let handler = ContainsFullScreenElementChangedEventHandler::create(Box::new(
        move |sender, _args| {
            let Some(sender) = sender else {
                return Ok(());
            };
            let mut raw_full = BOOL::default();
            if let Err(err) = unsafe { sender.ContainsFullScreenElement(&mut raw_full) } {
                eprintln!("[hooks] ContainsFullScreenElement failed: {err}");
                return Ok(());
            }
            let is_fullscreen = raw_full.as_bool();
            let app_ui = app.clone();
            let _ = app.run_on_main_thread(move || {
                set_tab_fullscreen(&app_ui, tab_id, is_fullscreen);
            });
            Ok(())
        },
    ));

    let mut token: i64 = 0;
    if let Err(err) = unsafe { core.add_ContainsFullScreenElementChanged(&handler, &mut token) } {
        eprintln!("[hooks] Failed to attach ContainsFullScreenElementChanged handler: {err}");
    }
}

fn attach_new_window_handler(core: &ICoreWebView2, app: AppHandle) {
    let handler = NewWindowRequestedEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else {
            return Ok(());
        };

        let mut uri_ptr = PWSTR::null();
        let uri = if unsafe { args.Uri(&mut uri_ptr) }.is_ok() {
            take_pwstr(uri_ptr)
        } else {
            String::new()
        };

        let mut user_initiated = BOOL::default();
        let is_user_initiated = unsafe { args.IsUserInitiated(&mut user_initiated) }
            .map(|_| user_initiated.as_bool())
            .unwrap_or(false);

        let has_popup_features = unsafe { args.WindowFeatures() }
            .ok()
            .map(|wf| {
                let mut has_size = BOOL::default();
                let mut has_pos = BOOL::default();
                let s = unsafe { wf.HasSize(&mut has_size) }
                    .map(|_| has_size.as_bool())
                    .unwrap_or(false);
                let p = unsafe { wf.HasPosition(&mut has_pos) }
                    .map(|_| has_pos.as_bool())
                    .unwrap_or(false);
                s || p
            })
            .unwrap_or(false);

        if is_user_initiated && is_auth_or_payment_popup(&uri, has_popup_features) {
            // Keep Handled = false so WebView2 creates a real child popup in the same
            // ICoreWebView2Environment, preserving window.opener and postMessage.
            if let Err(err) = unsafe { args.SetHandled(false) } {
                eprintln!("[hooks] SetHandled(false) failed for auth popup: {err}");
            }
            return Ok(());
        }

        if let Err(err) = unsafe { args.SetHandled(true) } {
            eprintln!("[hooks] SetHandled(true) failed: {err}");
            return Ok(());
        }

        if is_user_initiated {
            if let Ok(parsed) = tauri::Url::parse(&uri) {
                if matches!(parsed.scheme(), "http" | "https") {
                    let app_spawn = app.clone();
                    let target = uri;
                    tauri::async_runtime::spawn(async move {
                        if let Err(err) = crate::tabs::create_tab(&app_spawn, Some(&target), true) {
                            eprintln!("[hooks] Failed to open target=_blank in new tab: {err}");
                        }
                    });
                }
            }
        }

        Ok(())
    }));

    let mut token: i64 = 0;
    if let Err(err) = unsafe { core.add_NewWindowRequested(&handler, &mut token) } {
        eprintln!("[hooks] Failed to attach NewWindowRequested handler: {err}");
    }
}

fn attach_permission_handler(core: &ICoreWebView2, app: AppHandle, tab_id: TabId) {
    let handler = PermissionRequestedEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else {
            return Ok(());
        };

        let mut uri_ptr = PWSTR::null();
        let uri = if unsafe { args.Uri(&mut uri_ptr) }.is_ok() {
            take_pwstr(uri_ptr)
        } else {
            String::new()
        };
        let origin = origin_from_uri(&uri);

        let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
        if unsafe { args.PermissionKind(&mut kind) }.is_err() {
            return Ok(());
        }

        let Some((perm_key, perm_label)) = classify_permission(kind) else {
            let _ = unsafe { args.SetState(COREWEBVIEW2_PERMISSION_STATE_DEFAULT) };
            return Ok(());
        };

        // Apply persisted grant/denial immediately if previously saved for this origin.
        if let Some(saved) = app.state::<ConfigState>().get_permission(&origin, perm_key) {
            let state = match saved {
                PermissionDecision::Allow => COREWEBVIEW2_PERMISSION_STATE_ALLOW,
                PermissionDecision::Deny => COREWEBVIEW2_PERMISSION_STATE_DENY,
            };
            if let Err(err) = unsafe { args.SetState(state) } {
                eprintln!("[hooks] Failed to apply saved permission state: {err}");
            }
            return Ok(());
        }

        let deferral = match unsafe { args.GetDeferral() } {
            Ok(d) => d,
            Err(err) => {
                eprintln!("[hooks] GetDeferral failed for permission request: {err}");
                let _ = unsafe { args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY) };
                return Ok(());
            }
        };

        let perm_mgr = app.state::<PermissionManager>();
        let request_id = perm_mgr.allocate_id();

        PENDING_COM_PERMISSIONS.with(|map| {
            map.borrow_mut().insert(
                request_id,
                PendingComPermission {
                    args: args.clone(),
                    deferral,
                },
            );
        });

        perm_mgr.push(PermissionPromptPayload {
            request_id,
            tab_id,
            origin,
            permission_key: perm_key.to_string(),
            permission_label: perm_label.to_string(),
        });

        let app_notify = app.clone();
        tauri::async_runtime::spawn(async move {
            sync_active_bounds_from_window(&app_notify);
            emit_shell_state(&app_notify);
        });

        Ok(())
    }));

    let mut token: i64 = 0;
    if let Err(err) = unsafe { core.add_PermissionRequested(&handler, &mut token) } {
        eprintln!("[hooks] Failed to attach PermissionRequested handler: {err}");
    }
}

fn attach_source_changed_handler(core: &ICoreWebView2, app: AppHandle, tab_id: TabId) {
    let handler = SourceChangedEventHandler::create(Box::new(move |wv_opt, _| {
        let Some(wv) = wv_opt else {
            return Ok(());
        };
        let mut uri_ptr = PWSTR::null();
        if unsafe { wv.Source(&mut uri_ptr) }.is_ok() {
            let url = take_pwstr(uri_ptr);
            if !url.is_empty() {
                update_tab_url_from_webview(&app, tab_id, url);
            }
        }
        Ok(())
    }));

    let mut token: i64 = 0;
    if let Err(err) = unsafe { core.add_SourceChanged(&handler, &mut token) } {
        eprintln!("[hooks] Failed to attach SourceChanged handler: {err}");
    }
}

fn attach_adblock_hooks(core: &ICoreWebView2, app: AppHandle) {
    // The legacy filter misses requests made by cross-origin frames. Use the
    // source-kind-aware API when available, while leaving top-level documents alone.
    let subresource_contexts = [
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA,
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING,
    ];

    let frame_aware_core = core.cast::<ICoreWebView2_22>().ok();
    for scheme_pattern in [w!("http://*"), w!("https://*")] {
        for ctx in subresource_contexts {
            let result = if let Some(core22) = &frame_aware_core {
                unsafe {
                    core22.AddWebResourceRequestedFilterWithRequestSourceKinds(
                        scheme_pattern,
                        ctx,
                        COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                    )
                }
            } else {
                unsafe { core.AddWebResourceRequestedFilter(scheme_pattern, ctx) }
            };
            if let Err(err) = result {
                eprintln!("[adblock] AddWebResourceRequestedFilter failed: {err}");
            }
        }
    }

    // FrameNavigationStarting fires for child documents, never for the top-level
    // tab navigation. This lets filter rules that target subdocuments work
    // without accidentally blocking a user-entered page URL.
    let frame_app = app.clone();
    let frame_handler = NavigationStartingEventHandler::create(Box::new(move |wv_opt, args| {
        let (Some(wv), Some(args)) = (wv_opt, args) else {
            return Ok(());
        };
        let adblock = frame_app.state::<AdblockService>();
        if !adblock.is_enabled() {
            return Ok(());
        }

        let mut target_ptr = PWSTR::null();
        if unsafe { args.Uri(&mut target_ptr) }.is_err() {
            return Ok(());
        }
        let target_url = take_pwstr(target_ptr);
        let mut source_ptr = PWSTR::null();
        if unsafe { wv.Source(&mut source_ptr) }.is_err() {
            return Ok(());
        }
        let source_url = take_pwstr(source_ptr);
        if adblock.should_block(&target_url, &source_url, "subdocument") {
            let _ = unsafe { args.SetCancel(true) };
        }
        Ok(())
    }));
    let mut frame_token: i64 = 0;
    if let Err(err) = unsafe { core.add_FrameNavigationStarting(&frame_handler, &mut frame_token) }
    {
        eprintln!("[adblock] Failed to attach FrameNavigationStarting handler: {err}");
    }

    let env_opt = core
        .cast::<ICoreWebView2_2>()
        .ok()
        .and_then(|c2| unsafe { c2.Environment() }.ok());

    let app_req = app.clone();
    let req_handler = WebResourceRequestedEventHandler::create(Box::new(move |wv_opt, args| {
        let Some(args) = args else {
            return Ok(());
        };
        let adblock = app_req.state::<AdblockService>();
        if !adblock.is_enabled() {
            return Ok(());
        }

        let Ok(request) = (unsafe { args.Request() }) else {
            return Ok(());
        };
        let mut req_uri_ptr = PWSTR::null();
        let req_uri = if unsafe { request.Uri(&mut req_uri_ptr) }.is_ok() {
            take_pwstr(req_uri_ptr)
        } else {
            return Ok(());
        };

        let mut ctx = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
        if unsafe { args.ResourceContext(&mut ctx) }.is_err() {
            return Ok(());
        }
        let Some(resource_type) = map_adblock_resource_type(ctx) else {
            return Ok(());
        };

        let source_uri = wv_opt
            .as_ref()
            .and_then(|wv| {
                let mut src_ptr = PWSTR::null();
                unsafe { wv.Source(&mut src_ptr) }
                    .ok()
                    .map(|_| take_pwstr(src_ptr))
            })
            .unwrap_or_default();

        if adblock.should_block(&req_uri, &source_uri, resource_type) {
            if let Some(env) = &env_opt {
                if let Ok(resp) = unsafe {
                    env.CreateWebResourceResponse(None::<&IStream>, 204, w!("No Content"), w!(""))
                } {
                    let _ = unsafe { args.SetResponse(&resp) };
                }
            }
        }

        Ok(())
    }));

    let mut req_token: i64 = 0;
    if let Err(err) = unsafe { core.add_WebResourceRequested(&req_handler, &mut req_token) } {
        eprintln!("[adblock] Failed to attach WebResourceRequested handler: {err}");
    }

    // Document-start cosmetic CSS + scriptlet injection for YouTube
    let adblock = app.state::<AdblockService>();
    if adblock.is_enabled() {
        let yt_script = adblock.youtube_document_start_script();
        let wide_js: Vec<u16> = yt_script.encode_utf16().chain(std::iter::once(0)).collect();
        let script_done = AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(
            |_hr, _id| Ok(()),
        ));
        if let Err(err) = unsafe {
            core.AddScriptToExecuteOnDocumentCreated(PCWSTR(wide_js.as_ptr()), &script_done)
        } {
            eprintln!("[adblock] AddScriptToExecuteOnDocumentCreated failed: {err}");
        }
    }

    // General cosmetic selector hiding on non-YouTube HTTP(S) pages at NavigationCompleted
    let app_nav = app.clone();
    let nav_handler = NavigationCompletedEventHandler::create(Box::new(move |wv_opt, _args| {
        let Some(wv) = wv_opt else {
            return Ok(());
        };
        let adblock = app_nav.state::<AdblockService>();
        if !adblock.is_enabled() {
            return Ok(());
        }
        let mut src_ptr = PWSTR::null();
        let Ok(()) = (unsafe { wv.Source(&mut src_ptr) }) else {
            return Ok(());
        };
        let url = take_pwstr(src_ptr);
        if (!url.starts_with("http://") && !url.starts_with("https://"))
            || url.contains("youtube.com")
        {
            return Ok(());
        }
        if let Some(css) = adblock.cosmetic_css_for_url(&url) {
            if let Ok(css_json) = serde_json::to_string(&css) {
                let script = format!(
                    "(() => {{ if (document.getElementById('mb-adblock-css')) return; const s = document.createElement('style'); s.id = 'mb-adblock-css'; s.textContent = {css_json}; (document.head || document.documentElement)?.appendChild(s); }})();"
                );
                let wide: Vec<u16> = script.encode_utf16().chain(std::iter::once(0)).collect();
                let cb = ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(())));
                let _ = unsafe { wv.ExecuteScript(PCWSTR(wide.as_ptr()), &cb) };
            }
        }
        Ok(())
    }));

    let mut nav_token: i64 = 0;
    if let Err(err) = unsafe { core.add_NavigationCompleted(&nav_handler, &mut nav_token) } {
        eprintln!("[adblock] Failed to attach NavigationCompleted cosmetic handler: {err}");
    }
}

fn map_adblock_resource_type(ctx: COREWEBVIEW2_WEB_RESOURCE_CONTEXT) -> Option<&'static str> {
    match ctx {
        c if c == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => Some("script"),
        c if c == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST => Some("xhr"),
        c if c == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH => Some("fetch"),
        c if c == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => Some("image"),
        c if c == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA => Some("media"),
        c if c == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING => Some("ping"),
        _ => None,
    }
}

fn read_active_user_agent(core: &ICoreWebView2) -> String {
    let Ok(settings) = (unsafe { core.Settings() }) else {
        return clean_desktop_user_agent("");
    };
    let Ok(settings2) = settings.cast::<ICoreWebView2Settings2>() else {
        return clean_desktop_user_agent("");
    };
    let mut raw_ptr = PWSTR::null();
    if unsafe { settings2.UserAgent(&mut raw_ptr) }.is_ok() {
        let ua = take_pwstr(raw_ptr);
        if !ua.is_empty() {
            return ua;
        }
    }
    clean_desktop_user_agent("")
}

fn attach_download_starting_handler(core: &ICoreWebView2, app: AppHandle) {
    let Ok(wv4) = core.cast::<ICoreWebView2_4>() else {
        eprintln!("[hooks] ICoreWebView2_4 unavailable for DownloadStarting");
        return;
    };

    let core_for_cb = core.clone();
    let handler = DownloadStartingEventHandler::create(Box::new(move |_sender, args| {
        let Some(args) = args else {
            return Ok(());
        };
        let Ok(op) = (unsafe { args.DownloadOperation() }) else {
            return Ok(());
        };

        let mut uri_ptr = PWSTR::null();
        let uri = if unsafe { op.Uri(&mut uri_ptr) }.is_ok() {
            take_pwstr(uri_ptr)
        } else {
            String::new()
        };

        let mut suggested_ptr = PWSTR::null();
        let suggested_path = if unsafe { args.ResultFilePath(&mut suggested_ptr) }.is_ok() {
            take_pwstr(suggested_ptr)
        } else {
            String::new()
        };

        let mut total_raw = 0_i64;
        let _ = unsafe { op.TotalBytesToReceive(&mut total_raw) };
        let total_bytes = u64::try_from(total_raw).unwrap_or(0);

        let (file_name, target_path) = match resolve_target_path(&app, &suggested_path, &uri) {
            Ok(pair) => pair,
            Err(err) => {
                eprintln!("[hooks] Failed to resolve download target path: {err}");
                return Ok(());
            }
        };

        let threads = app.state::<ConfigState>().snapshot().download_threads;
        let is_http = uri.starts_with("http://") || uri.starts_with("https://");

        // Mandatory native pass-through for blob:, data:, non-HTTP, or Multi-Thread Boost Off.
        if !is_http || threads <= 1 {
            wire_native_download_passthrough(
                &app,
                &args,
                &op,
                &uri,
                &file_name,
                &target_path,
                total_bytes,
            );
            return Ok(());
        }

        // Defer WebView2 download while extracting HttpOnly cookies + probing HEAD.
        let Ok(deferral) = (unsafe { args.GetDeferral() }) else {
            wire_native_download_passthrough(
                &app,
                &args,
                &op,
                &uri,
                &file_name,
                &target_path,
                total_bytes,
            );
            return Ok(());
        };

        let pending_id = NEXT_PENDING_DOWNLOAD_ID.fetch_add(1, Ordering::Relaxed);
        PENDING_COM_DOWNLOADS.with(|map| {
            map.borrow_mut().insert(
                pending_id,
                PendingComDownload {
                    args: args.clone(),
                    op: op.clone(),
                    deferral,
                    uri: uri.clone(),
                    file_name,
                    target_path,
                    total_bytes,
                },
            );
        });

        let user_agent = read_active_user_agent(&core_for_cb);
        let app_cookie = app.clone();
        let uri_cookie = uri.clone();

        let cookie_mgr_opt = core_for_cb
            .cast::<ICoreWebView2_2>()
            .ok()
            .and_then(|c2| unsafe { c2.CookieManager() }.ok());

        let Some(cookie_mgr) = cookie_mgr_opt else {
            spawn_http_probe_and_handoff(
                app_cookie,
                pending_id,
                uri_cookie,
                String::new(),
                user_agent,
                threads,
            );
            return Ok(());
        };

        let wide_uri: Vec<u16> = uri.encode_utf16().chain(std::iter::once(0)).collect();
        let app_done = app.clone();
        let ua_for_cookie = user_agent.clone();
        let cookie_handler = GetCookiesCompletedHandler::create(Box::new(move |hr, list| {
            let mut pairs = Vec::new();
            if hr.is_ok() {
                if let Some(list) = list {
                    let mut count = 0_u32;
                    if unsafe { list.Count(&mut count) }.is_ok() {
                        for i in 0..count {
                            if let Ok(cookie) = unsafe { list.GetValueAtIndex(i) } {
                                let mut n_ptr = PWSTR::null();
                                let mut v_ptr = PWSTR::null();
                                let name = if unsafe { cookie.Name(&mut n_ptr) }.is_ok() {
                                    take_pwstr(n_ptr)
                                } else {
                                    String::new()
                                };
                                let val = if unsafe { cookie.Value(&mut v_ptr) }.is_ok() {
                                    take_pwstr(v_ptr)
                                } else {
                                    String::new()
                                };
                                if !name.is_empty() {
                                    pairs.push(format!("{name}={val}"));
                                }
                            }
                        }
                    }
                }
            }
            let cookie_header = pairs.join("; ");
            spawn_http_probe_and_handoff(
                app_done.clone(),
                pending_id,
                uri_cookie.clone(),
                cookie_header,
                ua_for_cookie.clone(),
                threads,
            );
            Ok(())
        }));

        if let Err(err) =
            unsafe { cookie_mgr.GetCookies(PCWSTR(wide_uri.as_ptr()), &cookie_handler) }
        {
            eprintln!("[hooks] GetCookies failed, continuing without cookies: {err}");
            spawn_http_probe_and_handoff(
                app.clone(),
                pending_id,
                uri,
                String::new(),
                user_agent,
                threads,
            );
        }

        Ok(())
    }));

    let mut token: i64 = 0;
    if let Err(err) = unsafe { wv4.add_DownloadStarting(&handler, &mut token) } {
        eprintln!("[hooks] Failed to attach DownloadStarting handler: {err}");
    }
}

fn spawn_http_probe_and_handoff(
    app: AppHandle,
    pending_id: u64,
    uri: String,
    cookie_header: String,
    user_agent: String,
    threads: u8,
) {
    tauri::async_runtime::spawn(async move {
        let Ok(client) = build_http_client() else {
            let app_ui = app.clone();
            let _ = app.run_on_main_thread(move || {
                if let Some(p) = PENDING_COM_DOWNLOADS.with(|m| m.borrow_mut().remove(&pending_id))
                {
                    wire_native_download_passthrough(
                        &app_ui,
                        &p.args,
                        &p.op,
                        &p.uri,
                        &p.file_name,
                        &p.target_path,
                        p.total_bytes,
                    );
                    let _ = unsafe { p.deferral.Complete() };
                }
            });
            return;
        };

        let head = probe_head(&client, &uri, &cookie_header, &user_agent).await;

        // If HEAD returned 405 Method Not Allowed, treat as POST-only endpoint -> native WebView2.
        if head.is_method_not_allowed {
            let app_ui = app.clone();
            let _ = app.run_on_main_thread(move || {
                if let Some(p) = PENDING_COM_DOWNLOADS.with(|m| m.borrow_mut().remove(&pending_id))
                {
                    wire_native_download_passthrough(
                        &app_ui,
                        &p.args,
                        &p.op,
                        &p.uri,
                        &p.file_name,
                        &p.target_path,
                        p.total_bytes,
                    );
                    let _ = unsafe { p.deferral.Complete() };
                }
            });
            return;
        }

        let (tx, rx) = tokio::sync::oneshot::channel::<Option<(String, PathBuf)>>();
        let _ = app.run_on_main_thread(move || {
            let info = PENDING_COM_DOWNLOADS
                .with(|m| m.borrow_mut().remove(&pending_id))
                .map(|p| {
                    let _ = unsafe { p.args.SetCancel(true) };
                    let _ = unsafe { p.args.SetHandled(true) };
                    let _ = unsafe { p.deferral.Complete() };
                    (p.file_name, p.target_path)
                });
            let _ = tx.send(info);
        });

        if let Ok(Some((file_name, target_path))) = rx.await {
            downloader::start_http_download(
                app,
                client,
                DownloadJob {
                    url: uri,
                    cookie_header,
                    user_agent,
                    target_path,
                    file_name,
                    threads,
                },
                head,
            )
            .await;
        }
    });
}

fn wire_native_download_passthrough(
    app: &AppHandle,
    args: &ICoreWebView2DownloadStartingEventArgs,
    op: &ICoreWebView2DownloadOperation,
    uri: &str,
    file_name: &str,
    target_path: &Path,
    total_bytes: u64,
) {
    let path_str = target_path.to_string_lossy().into_owned();
    let wide_path: Vec<u16> = path_str.encode_utf16().chain(std::iter::once(0)).collect();
    let _ = unsafe { args.SetResultFilePath(PCWSTR(wide_path.as_ptr())) };
    let _ = unsafe { args.SetCancel(false) };
    let _ = unsafe { args.SetHandled(true) };

    let cancel_flag = Arc::new(AtomicBool::new(false));
    let mgr = app.state::<DownloadManager>();
    let id = mgr.register_download(
        file_name.to_string(),
        path_str,
        uri.to_string(),
        "Native".to_string(),
        total_bytes,
        cancel_flag,
    );
    mgr.set_drawer_open(true);
    emit_downloads_changed(app);

    let app_bounds = app.clone();
    tauri::async_runtime::spawn(async move {
        sync_active_bounds_from_window(&app_bounds);
    });

    NATIVE_DOWNLOAD_OPS.with(|map| {
        map.borrow_mut().insert(id, op.clone());
    });

    let last_sample = Arc::new(Mutex::new((0_u64, Instant::now())));
    let app_bytes = app.clone();
    let sample_c = last_sample.clone();
    let bytes_handler = BytesReceivedChangedEventHandler::create(Box::new(move |op_opt, _| {
        let Some(op_ref) = op_opt else {
            return Ok(());
        };
        let mut received_raw = 0_i64;
        let mut total_raw = 0_i64;
        let _ = unsafe { op_ref.BytesReceived(&mut received_raw) };
        let _ = unsafe { op_ref.TotalBytesToReceive(&mut total_raw) };
        let done = u64::try_from(received_raw).unwrap_or(0);
        let total = u64::try_from(total_raw).unwrap_or(0);

        let speed = if let Ok(mut guard) = sample_c.lock() {
            let now = Instant::now();
            let dt = now.saturating_duration_since(guard.1).as_secs_f64();
            if dt >= 0.2 {
                let s = ((done.saturating_sub(guard.0)) as f64 / dt) as u64;
                *guard = (done, now);
                s
            } else {
                0
            }
        } else {
            0
        };

        app_bytes.state::<DownloadManager>().update_progress(
            id,
            done,
            (total > 0).then_some(total),
            speed,
        );
        emit_downloads_changed(&app_bytes);
        Ok(())
    }));

    let mut bytes_token: i64 = 0;
    let _ = unsafe { op.add_BytesReceivedChanged(&bytes_handler, &mut bytes_token) };

    let app_state = app.clone();
    let state_handler = StateChangedEventHandler::create(Box::new(move |op_opt, _| {
        let Some(op_ref) = op_opt else {
            return Ok(());
        };
        let mut state = COREWEBVIEW2_DOWNLOAD_STATE::default();
        if unsafe { op_ref.State(&mut state) }.is_err() {
            return Ok(());
        }
        let mut received_raw = 0_i64;
        let mut total_raw = 0_i64;
        let _ = unsafe { op_ref.BytesReceived(&mut received_raw) };
        let _ = unsafe { op_ref.TotalBytesToReceive(&mut total_raw) };
        let done = u64::try_from(received_raw).unwrap_or(0);
        let total = u64::try_from(total_raw).unwrap_or(0);

        if state == COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED {
            NATIVE_DOWNLOAD_OPS.with(|m| {
                m.borrow_mut().remove(&id);
            });
            app_state.state::<DownloadManager>().mark_finished(
                id,
                DownloadStatus::Completed,
                done,
                (total > 0).then_some(total),
                None,
            );
            emit_downloads_changed(&app_state);
        } else if state == COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED {
            NATIVE_DOWNLOAD_OPS.with(|m| {
                m.borrow_mut().remove(&id);
            });
            app_state.state::<DownloadManager>().mark_finished(
                id,
                DownloadStatus::Cancelled,
                done,
                (total > 0).then_some(total),
                None,
            );
            emit_downloads_changed(&app_state);
        }
        Ok(())
    }));

    let mut state_token: i64 = 0;
    let _ = unsafe { op.add_StateChanged(&state_handler, &mut state_token) };
}

pub fn cancel_download_by_id(app: &AppHandle, download_id: DownloadId) {
    app.state::<DownloadManager>().cancel_download(download_id);
    let _ = app.run_on_main_thread(move || {
        NATIVE_DOWNLOAD_OPS.with(|map| {
            if let Some(op) = map.borrow_mut().remove(&download_id) {
                let _ = unsafe { op.Cancel() };
            }
        });
    });
    emit_downloads_changed(app);
}

/// Resolve a pending permission prompt from the top-chrome inline bar.
/// `decision`: `Some(true)` = Allow & persist, `Some(false)` = Deny & persist, `None` = Dismiss once.
pub fn resolve_permission_request(app: &AppHandle, request_id: u64, decision: Option<bool>) {
    let removed = app.state::<PermissionManager>().remove(request_id);

    if let (Some(prompt), Some(allow)) = (&removed, decision) {
        let persisted = if allow {
            PermissionDecision::Allow
        } else {
            PermissionDecision::Deny
        };
        app.state::<ConfigState>().set_permission(
            prompt.origin.clone(),
            prompt.permission_key.clone(),
            persisted,
        );
    }

    let _ = app.run_on_main_thread(move || {
        let entry = PENDING_COM_PERMISSIONS.with(|map| map.borrow_mut().remove(&request_id));
        if let Some(pending) = entry {
            let state = match decision {
                Some(true) => COREWEBVIEW2_PERMISSION_STATE_ALLOW,
                Some(false) => COREWEBVIEW2_PERMISSION_STATE_DENY,
                None => COREWEBVIEW2_PERMISSION_STATE_DEFAULT,
            };
            if let Err(err) = unsafe { pending.args.SetState(state) } {
                eprintln!("[hooks] SetState failed during resolve: {err}");
            }
            if let Err(err) = unsafe { pending.deferral.Complete() } {
                eprintln!("[hooks] deferral.Complete failed during resolve: {err}");
            }
        }
    });

    sync_active_bounds_from_window(app);
    emit_shell_state(app);
}

/// Complete any pending permission deferrals belonging to a tab that is being closed/unloaded.
pub fn cleanup_permissions_for_tab(app: &AppHandle, tab_id: TabId) {
    let ids = app.state::<PermissionManager>().drain_for_tab(tab_id);
    if ids.is_empty() {
        return;
    }

    let _ = app.run_on_main_thread(move || {
        PENDING_COM_PERMISSIONS.with(|map| {
            let mut map = map.borrow_mut();
            for id in ids {
                if let Some(pending) = map.remove(&id) {
                    let _ = unsafe { pending.args.SetState(COREWEBVIEW2_PERMISSION_STATE_DEFAULT) };
                    let _ = unsafe { pending.deferral.Complete() };
                }
            }
        });
    });

    sync_active_bounds_from_window(app);
    emit_shell_state(app);
}

pub fn clean_desktop_user_agent(raw: &str) -> String {
    let no_wv = raw.replace("; wv)", ")").replace("; wv;", ";");
    if let Some(idx) = no_wv.find("Chrome/") {
        let after = &no_wv[idx..];
        let chrome_token = after
            .split_whitespace()
            .next()
            .unwrap_or("Chrome/131.0.0.0");
        return format!(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) {chrome_token} Safari/537.36"
        );
    }
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36".to_string()
}

pub fn is_auth_or_payment_popup(uri: &str, has_popup_features: bool) -> bool {
    let Ok(parsed) = tauri::Url::parse(uri) else {
        return false;
    };
    if parsed.scheme() != "https" {
        return false;
    }
    let Some(host) = parsed.host_str().map(str::to_ascii_lowercase) else {
        return false;
    };

    const AUTH_PAYMENT_HOSTS: &[&str] = &[
        "accounts.google.com",
        "accounts.youtube.com",
        "login.microsoftonline.com",
        "login.live.com",
        "appleid.apple.com",
        "paypal.com",
        "checkout.stripe.com",
        "hooks.stripe.com",
        "auth0.com",
        "okta.com",
        "duosecurity.com",
        "login.yahoo.com",
        "login.salesforce.com",
    ];

    if AUTH_PAYMENT_HOSTS
        .iter()
        .any(|d| host == *d || host.ends_with(&format!(".{d}")))
    {
        return true;
    }

    let path_lower = parsed.path().to_ascii_lowercase();

    if (host == "github.com" && path_lower.starts_with("/login/oauth"))
        || ((host == "facebook.com" || host.ends_with(".facebook.com"))
            && path_lower.contains("/dialog/oauth"))
        || ((host == "discord.com" || host.ends_with(".discord.com"))
            && path_lower.starts_with("/oauth2"))
    {
        return true;
    }

    if has_popup_features
        && (path_lower.starts_with("/oauth")
            || path_lower.starts_with("/oauth2")
            || path_lower.starts_with("/sso/")
            || path_lower.starts_with("/saml")
            || path_lower.starts_with("/acs")
            || path_lower.contains("/3ds")
            || path_lower.contains("/3dsecure")
            || host.starts_with("acs.")
            || host.starts_with("3ds."))
    {
        return true;
    }

    false
}

pub fn origin_from_uri(uri: &str) -> String {
    let Ok(parsed) = tauri::Url::parse(uri) else {
        return uri.to_string();
    };
    let origin = parsed.origin().ascii_serialization();
    if origin == "null" || origin.is_empty() {
        uri.to_string()
    } else {
        origin
    }
}

fn classify_permission(kind: COREWEBVIEW2_PERMISSION_KIND) -> Option<(&'static str, &'static str)> {
    match kind {
        k if k == COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ => {
            Some(("clipboard_read", "Clipboard Read"))
        }
        k if k == COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS => {
            Some(("notifications", "Notifications"))
        }
        k if k == COREWEBVIEW2_PERMISSION_KIND_CAMERA => Some(("camera", "Camera")),
        k if k == COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => Some(("microphone", "Microphone")),
        k if k == COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION => Some(("geolocation", "Location")),
        k if k == COREWEBVIEW2_PERMISSION_KIND_FILE_READ_WRITE => {
            Some(("file_read_write", "File Access"))
        }
        k if k == COREWEBVIEW2_PERMISSION_KIND_LOCAL_FONTS => Some(("local_fonts", "Local Fonts")),
        k if k == COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS => {
            Some(("multiple_downloads", "Multiple Downloads"))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_edge_and_wv_tokens_from_user_agent() {
        let raw = "Mozilla/5.0 (Windows NT 10.0; Win64; x64; wv) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/133.0.0.0 Safari/537.36 Edg/133.0.0.0";
        assert_eq!(
            clean_desktop_user_agent(raw),
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/133.0.0.0 Safari/537.36"
        );
    }

    #[test]
    fn routes_oauth_and_payment_popups_vs_standard_links() {
        assert!(is_auth_or_payment_popup(
            "https://accounts.google.com/o/oauth2/v2/auth?client_id=123",
            false
        ));
        assert!(is_auth_or_payment_popup(
            "https://login.microsoftonline.com/common/oauth2/authorize",
            false
        ));
        assert!(is_auth_or_payment_popup(
            "https://www.paypal.com/checkoutnow?token=abc",
            true
        ));
        assert!(is_auth_or_payment_popup(
            "https://bank.example.com/acs/3ds-challenge",
            true
        ));
        assert!(!is_auth_or_payment_popup(
            "http://accounts.google.com/o/oauth2/v2/auth",
            true
        ));
        assert!(!is_auth_or_payment_popup(
            "https://evil.example/ad?next=oauth",
            true
        ));
        assert!(!is_auth_or_payment_popup(
            "https://en.wikipedia.org/wiki/Rust_(programming_language)",
            false
        ));
    }

    #[test]
    fn extracts_origin_from_uri() {
        assert_eq!(
            origin_from_uri("https://meet.google.com/abc-defg-hij?authuser=0"),
            "https://meet.google.com"
        );
        assert_eq!(
            origin_from_uri("http://localhost:3000/editor"),
            "http://localhost:3000"
        );
    }
}
