use serde::Serialize;

use super::Manager;
use crate::config::AppSettings;
use crate::engine::manager::SettingsView;
use crate::utils::Result;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub version: &'static str,
    pub platform: &'static str,
}

#[tauri::command]
pub async fn get_settings(manager: Manager<'_>) -> Result<SettingsView> {
    manager.settings().await
}

#[tauri::command]
pub async fn update_settings(manager: Manager<'_>, settings: AppSettings) -> Result<SettingsView> {
    manager.update_settings(settings).await
}

#[tauri::command]
pub async fn set_proxy_password(
    manager: Manager<'_>,
    password: Option<String>,
) -> Result<SettingsView> {
    manager.set_proxy_password(password).await
}

#[tauri::command]
pub fn get_app_info() -> AppInfo {
    AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        platform: std::env::consts::OS,
    }
}
