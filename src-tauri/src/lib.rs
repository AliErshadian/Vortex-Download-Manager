//! VORTEX desktop backend.

pub mod browser;
pub mod commands;
pub mod config;
pub mod database;
pub mod engine;
pub mod events;
pub mod filesystem;
pub mod network;
pub mod security;
pub mod tray;
pub mod utils;

use std::sync::Arc;
use std::time::Duration;

use tauri::{Manager, RunEvent};

use crate::config::AppPaths;
use crate::engine::manager::DownloadManager;
use crate::events::TauriEventSink;

fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "vortex_lib=info,warn".into());
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let resolver = app.path();
    let data_dir = resolver.app_data_dir()?;
    let downloads = resolver
        .download_dir()
        .or_else(|_| resolver.home_dir().map(|h| h.join("Downloads")))?;
    let paths = AppPaths::new(data_dir, downloads)?;
    let sink = Arc::new(TauriEventSink(app.handle().clone()));
    let manager = Arc::new(tauri::async_runtime::block_on(DownloadManager::start(
        paths, sink,
    ))?);
    app.manage(manager.clone());

    let progress = manager.clone();
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(250));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            progress.publish_progress();
        }
    });

    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(1));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            interval.tick().await;
            manager.tick();
        }
    });
    tray::setup(app)?;
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "VORTEX started");
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    init_tracing();
    let app = tauri::Builder::default()
        .plugin(
            tauri_plugin_opener::Builder::new()
                .open_js_links_on_click(false)
                .build(),
        )
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(setup)
        .on_window_event(tray::on_window_event)
        .invoke_handler(commands::handler())
        .build(tauri::generate_context!());
    let app = match app {
        Ok(app) => app,
        Err(err) => {
            tracing::error!(%err, "failed to start VORTEX");
            std::process::exit(1);
        }
    };
    app.run(|handle, event| match event {
        RunEvent::ExitRequested { api, code, .. } => {
            let quitting = handle
                .try_state::<tray::TrayState>()
                .is_some_and(|state| state.is_quitting());
            // Closing the window hides to the tray. Only tray Exit ends the process.
            if code.is_none() && !quitting {
                api.prevent_exit();
            }
        }
        RunEvent::Exit => {
            if let Some(manager) = handle.try_state::<Arc<DownloadManager>>() {
                tauri::async_runtime::block_on(manager.shutdown());
            }
        }
        _ => {}
    });
}
