//! Events pushed from Rust to the frontend.

use serde::Serialize;

use crate::engine::manager::{DownloadProgress, Telemetry};

pub const TELEMETRY: &str = "vortex://telemetry";
pub const STATE_CHANGED: &str = "vortex://state-changed";
pub const PROGRESS: &str = "vortex://progress";
pub const BROWSER_REQUEST: &str = "vortex://browser-request";

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ChangeScope {
    Downloads,
    Categories,
    Settings,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct StateChanged {
    pub scope: ChangeScope,
}

/// Sink for backend events, decoupling the engine from Tauri.
pub trait EventSink: Send + Sync {
    fn telemetry(&self, telemetry: &Telemetry);
    fn state_changed(&self, scope: ChangeScope);
    fn progress(&self, updates: &[DownloadProgress]);
    /// Shows a desktop notification.
    fn notify(&self, _title: &str, _body: &str) {}
    /// Tells the UI that a browser extension request is waiting.
    fn browser_request(&self) {}
}

pub struct TauriEventSink(pub tauri::AppHandle);

impl EventSink for TauriEventSink {
    fn telemetry(&self, telemetry: &Telemetry) {
        use tauri::Emitter;
        if let Err(err) = self.0.emit(TELEMETRY, telemetry) {
            tracing::warn!(%err, "failed to emit telemetry");
        }
    }

    fn notify(&self, title: &str, body: &str) {
        use tauri_plugin_notification::NotificationExt;
        if let Err(err) = self
            .0
            .notification()
            .builder()
            .title(title)
            .body(body)
            .show()
        {
            tracing::warn!(%err, "could not show notification");
        }
    }

    fn browser_request(&self) {
        use tauri::{Emitter, Manager};
        if let Some(window) = self.0.get_webview_window("main") {
            let _ = window.unminimize();
            let _ = window.set_focus();
        }
        if let Err(err) = self.0.emit(BROWSER_REQUEST, ()) {
            tracing::warn!(%err, "failed to emit browser request");
        }
    }

    fn progress(&self, updates: &[DownloadProgress]) {
        use tauri::Emitter;
        if let Err(err) = self.0.emit(PROGRESS, updates) {
            tracing::warn!(%err, "failed to emit progress");
        }
    }

    fn state_changed(&self, scope: ChangeScope) {
        use tauri::Emitter;
        if let Err(err) = self.0.emit(STATE_CHANGED, StateChanged { scope }) {
            tracing::warn!(%err, "failed to emit state change");
        }
    }
}
