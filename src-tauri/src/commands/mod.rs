//! Tauri command handlers. Each one delegates to [`DownloadManager`].

pub mod categories;
pub mod downloads;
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
    ]
}
