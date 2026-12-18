use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::UpdaterExt;

use crate::tabs::persist_session_urls;

#[derive(Serialize)]
pub struct UpdateStatus {
    current_version: String,
    available: bool,
    version: Option<String>,
    notes: Option<String>,
}

#[derive(Clone, Serialize)]
struct UpdateProgress {
    downloaded: u64,
    total: Option<u64>,
}

#[tauri::command]
pub async fn check_for_updates(app: AppHandle) -> Result<UpdateStatus, String> {
    let current_version = app.package_info().version.to_string();
    let update = app
        .updater()
        .map_err(|err| err.to_string())?
        .check()
        .await
        .map_err(|err| err.to_string())?;

    Ok(UpdateStatus {
        current_version,
        available: update.is_some(),
        version: update.as_ref().map(|release| release.version.clone()),
        notes: update.and_then(|release| release.body),
    })
}

#[tauri::command]
pub async fn install_update(app: AppHandle, expected_version: String) -> Result<(), String> {
    let update = app
        .updater()
        .map_err(|err| err.to_string())?
        .check()
        .await
        .map_err(|err| err.to_string())?
        .ok_or_else(|| "No newer update is available.".to_string())?;

    if update.version != expected_version {
        return Err("The available version changed. Check for updates again.".to_string());
    }

    persist_session_urls(&app);

    let mut downloaded = 0_u64;
    let progress_app = app.clone();
    let finish_app = app.clone();
    update
        .download_and_install(
            move |chunk_length, total| {
                downloaded = downloaded.saturating_add(chunk_length as u64);
                let _ = progress_app.emit("update-progress", UpdateProgress { downloaded, total });
            },
            move || {
                let _ = finish_app.emit("update-downloaded", ());
            },
        )
        .await
        .map_err(|err| err.to_string())
}
