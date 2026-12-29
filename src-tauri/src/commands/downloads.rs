use std::path::Path;

use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;

use super::Manager;
use crate::database::models::DownloadFilter;
use crate::engine::downloader::TransferPlan;
use crate::engine::manager::{
    AddDownload, DashboardSnapshot, DownloadView, ScheduleInput, ScheduleView,
};
use crate::utils::{Result, VortexError};

#[tauri::command]
pub async fn get_dashboard(manager: Manager<'_>) -> Result<DashboardSnapshot> {
    manager.dashboard().await
}

#[tauri::command]
pub async fn list_downloads(
    manager: Manager<'_>,
    filter: DownloadFilter,
) -> Result<Vec<DownloadView>> {
    manager.list_downloads(filter).await
}

#[tauri::command]
pub async fn inspect_url(manager: Manager<'_>, url: String) -> Result<TransferPlan> {
    manager.inspect_url(&url).await
}

#[tauri::command]
pub async fn add_download(manager: Manager<'_>, download: AddDownload) -> Result<DownloadView> {
    manager.add_download(download).await
}

#[tauri::command]
pub async fn pause_download(manager: Manager<'_>, id: String) -> Result<DownloadView> {
    manager.pause_download(&id).await
}

#[tauri::command]
pub async fn resume_download(manager: Manager<'_>, id: String) -> Result<DownloadView> {
    manager.resume_download(&id).await
}

#[tauri::command]
pub async fn cancel_download(manager: Manager<'_>, id: String) -> Result<DownloadView> {
    manager.cancel_download(&id).await
}

/// Opens a completed file. Only ever called from an explicit user action.
#[tauri::command]
pub async fn open_download_file(app: AppHandle, manager: Manager<'_>, id: String) -> Result<()> {
    let path = manager.completed_file(&id).await?;
    open_path(&app, &path)
}

#[tauri::command]
pub async fn open_download_folder(app: AppHandle, manager: Manager<'_>, id: String) -> Result<()> {
    let (dir, file) = manager.download_location(&id).await?;
    match file {
        Some(file) => app
            .opener()
            .reveal_item_in_dir(file)
            .map_err(|e| VortexError::System(e.to_string())),
        None => open_path(&app, &dir),
    }
}

#[tauri::command]
pub async fn list_schedules(manager: Manager<'_>) -> Result<Vec<ScheduleView>> {
    manager.schedules().await
}

#[tauri::command]
pub async fn set_download_priority(
    manager: Manager<'_>,
    id: String,
    priority: i64,
) -> Result<DownloadView> {
    manager.set_priority(&id, priority).await
}

#[tauri::command]
pub async fn move_queued_download(manager: Manager<'_>, id: String, up: bool) -> Result<()> {
    manager.move_in_queue(&id, up).await
}

#[tauri::command]
pub async fn schedule_download(
    manager: Manager<'_>,
    id: String,
    schedule: ScheduleInput,
) -> Result<Vec<ScheduleView>> {
    manager.schedule_download(&id, schedule).await
}

#[tauri::command]
pub async fn set_schedule_enabled(
    manager: Manager<'_>,
    id: String,
    enabled: bool,
) -> Result<Vec<ScheduleView>> {
    manager.set_schedule_enabled(&id, enabled).await
}

#[tauri::command]
pub async fn delete_schedule(manager: Manager<'_>, id: String) -> Result<Vec<ScheduleView>> {
    manager.delete_schedule(&id).await
}

fn open_path(app: &AppHandle, path: &Path) -> Result<()> {
    let path = path
        .to_str()
        .ok_or_else(|| VortexError::UnsafePath("path is not valid UTF-8".into()))?;
    app.opener()
        .open_path(path, None::<&str>)
        .map_err(|e| VortexError::System(e.to_string()))
}
