//! Events pushed from Rust to the frontend.

use serde::Serialize;

use crate::engine::manager::{DownloadProgress, Telemetry};

pub const TELEMETRY: &str = "vortex://telemetry";
pub const STATE_CHANGED: &str = "vortex://state-changed";
pub const PROGRESS: &str = "vortex://progress";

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
}

pub struct TauriEventSink(pub tauri::AppHandle);

impl EventSink for TauriEventSink {
    fn telemetry(&self, telemetry: &Telemetry) {
        use tauri::Emitter;
        if let Err(err) = self.0.emit(TELEMETRY, telemetry) {
            tracing::warn!(%err, "failed to emit telemetry");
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
