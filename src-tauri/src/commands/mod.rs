//! Tauri command handlers. Each one delegates to [`DownloadManager`].

pub mod categories;
pub mod downloads;
pub mod features;
pub mod settings;

use std::sync::Arc;

use crate::engine::manager::DownloadManager;

pub type Manager<'a> = tauri::State<'a, Arc<DownloadManager>>;

pub fn handler() -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        downloads::get_dashboard,
        downloads::list_downloads,
        downloads::inspect_url,
        downloads::add_download,
        downloads::pause_download,
        downloads::resume_download,
        downloads::cancel_download,
        downloads::open_download_file,
        downloads::open_download_folder,
        downloads::list_schedules,
        downloads::set_download_priority,
        downloads::move_queued_download,
        downloads::schedule_download,
        downloads::set_schedule_enabled,
        downloads::delete_schedule,
        categories::list_categories,
        categories::create_category,
        categories::delete_category,
        settings::get_settings,
        settings::update_settings,
        settings::set_proxy_password,
        settings::get_app_info,
        features::inspect_with_auth,
        features::add_batch,
        features::retry_failed,
        features::resume_all,
        features::pause_all,
        features::remove_download,
        features::clear_finished,
        features::verify_checksum,
        features::list_history,
        features::clear_history,
        features::set_category_folder,
        features::pick_folder,
        features::export_downloads,
        features::import_downloads,
        features::browser_status,
        features::browser_token,
        features::rotate_browser_token,
        features::pending_browser_requests,
        features::resolve_browser_request,
    ]
}
