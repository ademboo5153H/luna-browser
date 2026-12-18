pub mod adblock;
pub mod commands;
pub mod config;
pub mod default_browser;
pub mod downloader;
pub mod history;
pub mod tabs;
pub mod updater;
pub mod webview_hooks;

use tauri::{Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use crate::adblock::{spawn_initial_filter_sync_if_needed, AdblockService};
use crate::config::{ensure_dirs, profile_dir, AppConfig, ConfigState, WEBVIEW_BROWSER_ARGS};
use crate::downloader::DownloadManager;
use crate::history::HistoryState;
use crate::tabs::{
    attach_accelerator_handler, create_dormant_tab, create_tab, persist_session_urls,
    spawn_memory_saver_loop, sync_active_child_bounds, TabManager, NEWTAB_URL,
};
use crate::webview_hooks::PermissionManager;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let launch_urls = default_browser::extract_launch_urls(std::env::args());
    if default_browser::try_forward_to_running_instance(&launch_urls) {
        return;
    }

    if let Err(err) = default_browser::ensure_registered() {
        eprintln!("[default] Failed to register Luna capabilities: {err}");
    }

    if let Err(err) = ensure_dirs() {
        eprintln!("[init] Failed to create Luna directories: {err}");
    }

    let app_config = AppConfig::load_or_default();
    let adblock_service = AdblockService::load_initial(app_config.adblock_enabled);
    let mut startup_urls = if app_config.startup_behavior == "restore_previous"
        && !app_config.last_session_urls.is_empty()
    {
        app_config.last_session_urls.clone()
    } else if !launch_urls.is_empty() {
        Vec::new()
    } else {
        vec![NEWTAB_URL.to_string()]
    };
    startup_urls.extend(launch_urls);

    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(ConfigState::new(app_config))
        .manage(TabManager::new())
        .manage(PermissionManager::new())
        .manage(DownloadManager::new())
        .manage(HistoryState::load())
        .manage(adblock_service)
        .invoke_handler(tauri::generate_handler![
            commands::get_shell_state,
            commands::navigate,
            commands::go_back,
            commands::go_forward,
            commands::reload_active_tab,
            commands::new_tab,
            commands::switch_to_tab,
            commands::close_tab_by_id,
            commands::reorder_tab_to,
            commands::set_find_open,
            commands::find_in_page,
            commands::zoom_tab,
            commands::resolve_permission,
            commands::get_downloads_state,
            commands::toggle_downloads_drawer,
            commands::set_downloads_drawer_open,
            commands::cancel_download,
            commands::clear_finished_downloads,
            commands::reveal_download_in_folder,
            commands::open_settings,
            commands::open_history,
            commands::get_history,
            commands::remove_history_entry,
            commands::clear_history,
            commands::get_settings_state,
            commands::save_settings,
            commands::update_adblock_filters,
            commands::reset_site_permissions,
            commands::get_bookmarks_state,
            commands::save_bookmark,
            commands::remove_bookmark,
            commands::toggle_bookmarks_bar,
            commands::set_bookmark_editor_open_state,
            commands::add_quick_link,
            commands::update_quick_link,
            commands::remove_quick_link,
            commands::set_browser_theme,
            commands::set_search_engine,
            commands::get_default_browser_status,
            commands::open_default_browser_settings,
            updater::check_for_updates,
            updater::install_update,
        ])
        .setup(move |app| {
            let main_webview_window =
                WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
                    .title("Luna")
                    .inner_size(1280.0, 800.0)
                    .min_inner_size(480.0, 320.0)
                    .resizable(true)
                    .decorations(false)
                    .data_directory(profile_dir())
                    .additional_browser_args(WEBVIEW_BROWSER_ARGS)
                    .build()?;

            let main_window = main_webview_window.as_ref().window();
            if let Some(main_wv) = app.get_webview("main") {
                attach_accelerator_handler(&main_wv, app.handle().clone());
            }

            let last_idx = startup_urls.len().saturating_sub(1);
            for (idx, url) in startup_urls.iter().enumerate() {
                if idx == last_idx {
                    create_tab(app.handle(), Some(url), true)
                } else {
                    create_dormant_tab(app.handle(), Some(url))
                }
                .map_err(|e| std::io::Error::other(format!("failed to create tab: {e}")))?;
            }

            default_browser::spawn_single_instance_server(app.handle().clone());
            spawn_memory_saver_loop(app.handle().clone());
            spawn_initial_filter_sync_if_needed(app.handle().clone());

            let app_handle = app.handle().clone();
            main_window.on_window_event(move |event| match event {
                WindowEvent::Resized(physical_size) => {
                    let scale_factor = app_handle
                        .get_window("main")
                        .and_then(|w| w.scale_factor().ok())
                        .unwrap_or(1.0);
                    sync_active_child_bounds(&app_handle, *physical_size, scale_factor);
                }
                WindowEvent::ScaleFactorChanged {
                    scale_factor,
                    new_inner_size,
                    ..
                } => {
                    sync_active_child_bounds(&app_handle, *new_inner_size, *scale_factor);
                }
                WindowEvent::CloseRequested { .. } => {
                    persist_session_urls(&app_handle);
                }
                _ => {}
            });

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running Luna");
}
