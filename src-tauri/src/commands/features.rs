use tauri::AppHandle;
use tauri_plugin_dialog::{DialogExt, FilePath};
use tokio::sync::oneshot;

use super::Manager;
use crate::browser::{BridgeStatus, PendingRequest};
use crate::database::models::{Category, HistoryEntry};
use crate::engine::downloader::TransferPlan;
use crate::engine::manager::{BatchResult, ChecksumResult, parse_url_list};
use crate::network::auth::HttpAuth;
use crate::utils::{Result, VortexError};

#[tauri::command]
pub async fn inspect_with_auth(
    manager: Manager<'_>,
    url: String,
    auth: Option<HttpAuth>,
) -> Result<TransferPlan> {
    manager.inspect_authenticated(&url, auth).await
}

#[tauri::command]
pub async fn add_batch(
    manager: Manager<'_>,
    text: String,
    save_dir: Option<String>,
) -> Result<BatchResult> {
    manager.add_batch(parse_url_list(&text), save_dir).await
}

#[tauri::command]
pub async fn retry_failed(manager: Manager<'_>) -> Result<usize> {
    manager.retry_failed().await
}

#[tauri::command]
pub async fn resume_all(manager: Manager<'_>) -> Result<usize> {
    manager.resume_all().await
}

#[tauri::command]
pub async fn pause_all(manager: Manager<'_>) -> Result<usize> {
    manager.pause_all().await
}

#[tauri::command]
pub async fn remove_download(manager: Manager<'_>, id: String) -> Result<()> {
    manager.remove_download(&id).await
}

#[tauri::command]
pub async fn clear_finished(manager: Manager<'_>) -> Result<usize> {
    manager.clear_finished().await
}

#[tauri::command]
pub async fn verify_checksum(
    manager: Manager<'_>,
    id: String,
    expected: Option<String>,
) -> Result<ChecksumResult> {
    manager.verify_checksum(&id, expected).await
}

#[tauri::command]
pub async fn list_history(manager: Manager<'_>) -> Result<Vec<HistoryEntry>> {
    manager.history().await
}

#[tauri::command]
pub async fn clear_history(manager: Manager<'_>) -> Result<()> {
    manager.clear_history().await
}

#[tauri::command]
pub async fn set_category_folder(
    manager: Manager<'_>,
    id: String,
    folder: Option<String>,
) -> Result<Vec<Category>> {
    manager.set_category_folder(&id, folder).await
}

async fn picked(rx: oneshot::Receiver<Option<FilePath>>) -> Result<Option<std::path::PathBuf>> {
    match rx.await.map_err(|e| VortexError::System(e.to_string()))? {
        Some(p) => p
            .into_path()
            .map(Some)
            .map_err(|e| VortexError::System(e.to_string())),
        None => Ok(None),
    }
}

#[tauri::command]
pub async fn pick_folder(app: AppHandle) -> Result<Option<String>> {
    let (tx, rx) = oneshot::channel();
    app.dialog().file().pick_folder(move |p| {
        let _ = tx.send(p);
    });
    Ok(picked(rx).await?.map(|p| p.to_string_lossy().into_owned()))
}

/// Exports the list to a file the user chooses. `None` if cancelled.
#[tauri::command]
pub async fn export_downloads(app: AppHandle, manager: Manager<'_>) -> Result<Option<usize>> {
    let (tx, rx) = oneshot::channel();
    app.dialog()
        .file()
        .set_file_name("vortex-downloads.json")
        .add_filter("VORTEX download list", &["json"])
        .save_file(move |p| {
            let _ = tx.send(p);
        });
    match picked(rx).await? {
        Some(path) => manager.export_list(path).await.map(Some),
        None => Ok(None),
    }
}

/// Imports a list from a file the user chooses. `None` if cancelled.
#[tauri::command]
pub async fn import_downloads(app: AppHandle, manager: Manager<'_>) -> Result<Option<BatchResult>> {
    let (tx, rx) = oneshot::channel();
    app.dialog()
        .file()
        .add_filter("Download list", &["json", "txt"])
        .pick_file(move |p| {
            let _ = tx.send(p);
        });
    match picked(rx).await? {
        Some(path) => manager.import_list(path).await.map(Some),
        None => Ok(None),
    }
}

#[tauri::command]
pub async fn browser_status(manager: Manager<'_>) -> Result<BridgeStatus> {
    Ok(manager.browser_status().await)
}

#[tauri::command]
pub async fn browser_token(manager: Manager<'_>) -> Result<String> {
    manager.browser_token().await
}

#[tauri::command]
pub async fn rotate_browser_token(manager: Manager<'_>) -> Result<String> {
    manager.rotate_browser_token().await
}

#[tauri::command]
pub fn pending_browser_requests(manager: Manager<'_>) -> Vec<PendingRequest> {
    manager.pending_browser_requests()
}

#[tauri::command]
pub async fn resolve_browser_request(manager: Manager<'_>, id: String, accept: bool) -> Result<()> {
    manager.resolve_browser_request(&id, accept).await
}
