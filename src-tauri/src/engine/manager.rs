use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, RwLock};
use zeroize::Zeroizing;

use super::connection::{ConnectionPool, GLOBAL_CONNECTION_LIMIT};
use super::downloader::{Downloader, TransferPlan};
use super::resume::recover_after_restart;
use super::retry::RetryPolicy;
use super::scheduler::{self, ScheduleState};
use super::speed::{SpeedSample, SpeedTracker, eta_seconds};
use crate::config::settings::PROXY_PASSWORD_KEY;
use crate::config::{AppPaths, AppSettings};
use crate::database::models::{
    Category, Download, DownloadCounts, DownloadFilter, DownloadStatus, ScheduledDownload,
};
use crate::database::{self, Repository};
use crate::events::{ChangeScope, EventSink};
use crate::filesystem::paths::{existing_file_in_dir, validate_download_dir};
use crate::filesystem::temp::remove_temp_file;
use crate::network::http::HttpClient;
use crate::security::credentials::CredentialVault;
use crate::utils::time::{DAY_MS, now_ms, start_of_day};
use crate::utils::{Result, VortexError};

const LIST_LIMIT: i64 = 500;
const STATS_DAYS: i64 = 7;

/// Operations the engine supports in this build.
#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineCapabilities {
    /// Whether the engine can transfer bytes (start, pause and resume).
    pub transfers: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadView {
    pub id: String,
    pub url: String,
    pub filename: String,
    pub save_dir: String,
    pub status: DownloadStatus,
    pub total_bytes: Option<i64>,
    pub downloaded_bytes: i64,
    pub progress: Option<f64>,
    pub speed: u64,
    pub eta_seconds: Option<u64>,
    pub active_connections: u32,
    pub category_id: Option<String>,
    pub error_message: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub completed_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Telemetry {
    pub sample: SpeedSample,
    pub active_connections: u32,
    pub speed_limit: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyTraffic {
    pub day: i64,
    pub downloaded: i64,
    pub uploaded: i64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DashboardSnapshot {
    pub counts: DownloadCounts,
    pub current_speed: u64,
    pub speed_history: Vec<SpeedSample>,
    pub traffic: Vec<DailyTraffic>,
    pub recent: Vec<DownloadView>,
    pub active: Vec<DownloadView>,
    pub capabilities: EngineCapabilities,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleView {
    #[serde(flatten)]
    pub schedule: ScheduledDownload,
    pub state: ScheduleState,
    pub next_run: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    pub settings: AppSettings,
    pub has_proxy_password: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewCategory {
    pub name: String,
    pub extensions: Vec<String>,
    pub color: String,
}

struct Runtime {
    settings: AppSettings,
    /// `None` when the saved proxy could not be applied; requests are then
    /// refused rather than sent directly.
    http: Option<HttpClient>,
}

/// Central owner of engine state. Tauri commands are thin wrappers over it.
pub struct DownloadManager {
    repo: Repository,
    paths: AppPaths,
    runtime: RwLock<Runtime>,
    vault: Mutex<Option<Arc<CredentialVault>>>,
    connections: ConnectionPool,
    speed: SpeedTracker,
    events: Arc<dyn EventSink>,
}

impl DownloadManager {
    pub async fn start(paths: AppPaths, events: Arc<dyn EventSink>) -> Result<Self> {
        let repo = Repository::new(database::connect(&paths.database).await?);
        recover_after_restart(&repo).await?;
        let settings = AppSettings::load(&repo, &paths.default_download_dir).await?;
        let manager = Self {
            repo,
            paths,
            runtime: RwLock::new(Runtime {
                http: Some(HttpClient::new(None, None)?),
                settings: settings.clone(),
            }),
            vault: Mutex::new(None),
            connections: ConnectionPool::new(GLOBAL_CONNECTION_LIMIT),
            speed: SpeedTracker::new(settings.speed_limit),
            events,
        };
        if settings.proxy.is_some() {
            let http = manager
                .build_client(&settings)
                .await
                .inspect_err(|err| {
                    tracing::error!(code = err.code(), "could not apply saved proxy settings")
                })
                .ok();
            manager.runtime.write().await.http = http;
        }
        Ok(manager)
    }

    pub fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities { transfers: false }
    }

    pub fn repository(&self) -> &Repository {
        &self.repo
    }

    pub async fn shutdown(&self) {
        self.connections.close();
        self.repo.close().await;
    }

    fn view(&self, d: Download) -> DownloadView {
        let speed = if d.status.is_active() {
            self.speed.speed_of(&d.id)
        } else {
            0
        };
        let downloaded = d.downloaded_bytes.max(0) as u64;
        let total = d.total_bytes.map(|t| t.max(0) as u64);
        DownloadView {
            progress: total
                .filter(|t| *t > 0)
                .map(|t| (downloaded as f64 / t as f64).min(1.0)),
            eta_seconds: eta_seconds(downloaded, total, speed),
            active_connections: self.connections.active_for(&d.id),
            speed,
            id: d.id,
            url: d.url,
            filename: d.filename,
            save_dir: d.save_dir,
            status: d.status,
            total_bytes: d.total_bytes,
            downloaded_bytes: d.downloaded_bytes,
            category_id: d.category_id,
            error_message: d.error_message,
            created_at: d.created_at,
            updated_at: d.updated_at,
            completed_at: d.completed_at,
        }
    }

    pub async fn list_downloads(&self, filter: DownloadFilter) -> Result<Vec<DownloadView>> {
        Ok(self
            .repo
            .list_downloads(filter, LIST_LIMIT)
            .await?
            .into_iter()
            .map(|d| self.view(d))
            .collect())
    }

    pub async fn dashboard(&self) -> Result<DashboardSnapshot> {
        let today = start_of_day(now_ms());
        let since = today - (STATS_DAYS - 1) * DAY_MS;
        let (counts, recent, active, daily) = tokio::try_join!(
            self.repo.counts(),
            self.repo.list_downloads(DownloadFilter::All, 6),
            self.repo.list_downloads(DownloadFilter::Active, 12),
            self.repo.daily_bytes(since),
        )?;
        let traffic = (0..STATS_DAYS)
            .map(|i| {
                let day = since + i * DAY_MS;
                DailyTraffic {
                    day,
                    downloaded: daily.iter().find(|(d, _)| *d == day).map_or(0, |(_, b)| *b),
                    uploaded: 0,
                }
            })
            .collect();
        Ok(DashboardSnapshot {
            counts,
            current_speed: self.speed.total(),
            speed_history: self.speed.history(),
            traffic,
            recent: recent.into_iter().map(|d| self.view(d)).collect(),
            active: active.into_iter().map(|d| self.view(d)).collect(),
            capabilities: self.capabilities(),
        })
    }

    /// Samples throughput and publishes it to listeners.
    pub fn tick(&self) -> Telemetry {
        let telemetry = Telemetry {
            sample: self.speed.sample(now_ms()),
            active_connections: self.connections.total_active(),
            speed_limit: self.speed.limit(),
        };
        self.events.telemetry(&telemetry);
        telemetry
    }

    /// Validates a URL and reports how it would be downloaded.
    pub async fn inspect_url(&self, url: &str) -> Result<TransferPlan> {
        let (settings, http) = {
            let rt = self.runtime.read().await;
            let http = rt.http.clone().ok_or_else(|| {
                VortexError::InvalidState("proxy settings could not be applied".into())
            })?;
            (rt.settings.clone(), http)
        };
        let dir = validate_download_dir(Path::new(&settings.download_dir))?;
        let categories = self.repo.categories().await?;
        let downloader = Downloader {
            http: &http,
            connections: &self.connections,
            // Interactive inspection keeps retries short.
            retry: RetryPolicy::new(settings.max_retries.min(2)),
            max_segments: settings.connections_per_download,
        };
        downloader
            .plan(url, &BTreeMap::new(), &dir, &categories)
            .await
    }

    pub async fn cancel_download(&self, id: &str) -> Result<DownloadView> {
        let current = self.repo.get_download(id).await?;
        if current.status.is_terminal() {
            return Err(VortexError::InvalidState(
                "this download has already finished".into(),
            ));
        }
        let updated = self
            .repo
            .set_status(id, DownloadStatus::Cancelled, "cancelled", None)
            .await?;
        self.speed.remove(id);
        let dir = PathBuf::from(&updated.save_dir);
        let owned_id = id.to_string();
        let cleanup = tokio::task::spawn_blocking(move || remove_temp_file(&dir, &owned_id))
            .await
            .map_err(|e| VortexError::System(e.to_string()))?;
        if let Err(err) = cleanup {
            tracing::warn!(code = err.code(), "could not remove temporary file");
        }
        self.events.state_changed(ChangeScope::Downloads);
        Ok(self.view(updated))
    }

    /// Path of a completed download's file, for an explicit open request.
    pub async fn completed_file(&self, id: &str) -> Result<PathBuf> {
        let d = self.repo.get_download(id).await?;
        if d.status != DownloadStatus::Completed {
            return Err(VortexError::InvalidState(
                "the download is not complete".into(),
            ));
        }
        existing_file_in_dir(Path::new(&d.save_dir), &d.filename)
    }

    /// Folder containing a download, and the file inside it when present.
    pub async fn download_location(&self, id: &str) -> Result<(PathBuf, Option<PathBuf>)> {
        let d = self.repo.get_download(id).await?;
        let dir = Path::new(&d.save_dir).canonicalize()?;
        if !dir.is_dir() {
            return Err(VortexError::NotFound("folder".into()));
        }
        let file = existing_file_in_dir(&dir, &d.filename).ok();
        Ok((dir, file))
    }

    pub async fn categories(&self) -> Result<Vec<Category>> {
        self.repo.categories().await
    }

    pub async fn create_category(&self, input: NewCategory) -> Result<Vec<Category>> {
        let name = input.name.trim();
        if name.is_empty() || name.chars().count() > 40 {
            return Err(VortexError::InvalidInput(
                "category name must be 1 to 40 characters".into(),
            ));
        }
        let mut extensions = Vec::new();
        for raw in &input.extensions {
            let ext = raw.trim().trim_start_matches('.').to_ascii_lowercase();
            if ext.is_empty() {
                continue;
            }
            if ext.len() > 16 || !ext.chars().all(|c| c.is_ascii_alphanumeric()) {
                return Err(VortexError::InvalidInput(format!(
                    "invalid extension `{ext}`"
                )));
            }
            if !extensions.contains(&ext) {
                extensions.push(ext);
            }
        }
        let color = input.color.trim();
        let valid_color = color.len() == 7
            && color.starts_with('#')
            && color[1..].chars().all(|c| c.is_ascii_hexdigit());
        if !valid_color {
            return Err(VortexError::InvalidInput("invalid category color".into()));
        }
        self.repo.create_category(name, &extensions, color).await?;
        self.events.state_changed(ChangeScope::Categories);
        self.repo.categories().await
    }

    pub async fn delete_category(&self, id: &str) -> Result<Vec<Category>> {
        self.repo.delete_category(id).await?;
        self.events.state_changed(ChangeScope::Categories);
        self.repo.categories().await
    }

    pub async fn schedules(&self) -> Result<Vec<ScheduleView>> {
        let now = now_ms();
        Ok(self
            .repo
            .schedules()
            .await?
            .into_iter()
            .map(|schedule| ScheduleView {
                state: scheduler::evaluate(&schedule, now),
                next_run: scheduler::next_run(&schedule, now),
                schedule,
            })
            .collect())
    }

    pub async fn settings(&self) -> Result<SettingsView> {
        Ok(SettingsView {
            settings: self.runtime.read().await.settings.clone(),
            has_proxy_password: self.repo.secret(PROXY_PASSWORD_KEY).await?.is_some(),
        })
    }

    pub async fn update_settings(&self, mut settings: AppSettings) -> Result<SettingsView> {
        settings.validate()?;
        let http = self.build_client(&settings).await?;
        settings.save(&self.repo).await?;
        self.speed.set_limit(settings.speed_limit);
        *self.runtime.write().await = Runtime {
            settings,
            http: Some(http),
        };
        self.events.state_changed(ChangeScope::Settings);
        self.settings().await
    }

    /// Stores or clears the encrypted proxy password.
    pub async fn set_proxy_password(&self, password: Option<String>) -> Result<SettingsView> {
        let password = password.map(Zeroizing::new).filter(|p| !p.is_empty());
        match password {
            Some(p) => {
                let sealed = self.vault().await?.seal(PROXY_PASSWORD_KEY, &p)?;
                self.repo
                    .save_secret(PROXY_PASSWORD_KEY, Some(&sealed))
                    .await?;
            }
            None => self.repo.save_secret(PROXY_PASSWORD_KEY, None).await?,
        }
        let settings = self.runtime.read().await.settings.clone();
        let http = self.build_client(&settings).await?;
        self.runtime.write().await.http = Some(http);
        self.events.state_changed(ChangeScope::Settings);
        self.settings().await
    }

    async fn build_client(&self, settings: &AppSettings) -> Result<HttpClient> {
        let Some(proxy) = &settings.proxy else {
            return HttpClient::new(None, None);
        };
        let password = match self.repo.secret(PROXY_PASSWORD_KEY).await? {
            Some(sealed) => Some(self.vault().await?.unseal(PROXY_PASSWORD_KEY, &sealed)?),
            None => None,
        };
        HttpClient::new(Some(proxy), password.as_ref())
    }

    async fn vault(&self) -> Result<Arc<CredentialVault>> {
        let mut guard = self.vault.lock().await;
        if let Some(vault) = guard.as_ref() {
            return Ok(vault.clone());
        }
        let has_secrets = self.repo.has_secrets().await?;
        let key_file = self.paths.key_file.clone();
        let vault = Arc::new(
            tokio::task::spawn_blocking(move || CredentialVault::open(&key_file, has_secrets))
                .await
                .map_err(|e| VortexError::System(e.to_string()))??,
        );
        tracing::info!(storage = ?vault.storage(), "credential vault opened");
        *guard = Some(vault.clone());
        Ok(vault)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::models::NewDownload;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct Recorder {
        changes: AtomicUsize,
    }

    impl EventSink for Recorder {
        fn telemetry(&self, _: &Telemetry) {}
        fn state_changed(&self, _: ChangeScope) {
            self.changes.fetch_add(1, Ordering::SeqCst);
        }
    }

    async fn manager(dir: &Path) -> (DownloadManager, Arc<Recorder>) {
        let paths = AppPaths::new(dir.join("data"), dir.join("downloads")).unwrap();
        let recorder = Arc::new(Recorder::default());
        (
            DownloadManager::start(paths, recorder.clone())
                .await
                .unwrap(),
            recorder,
        )
    }

    #[tokio::test]
    async fn empty_dashboard() {
        let dir = tempfile::tempdir().unwrap();
        let (m, _) = manager(dir.path()).await;
        let snap = m.dashboard().await.unwrap();
        assert_eq!(snap.counts.total, 0);
        assert_eq!(snap.current_speed, 0);
        assert!(snap.recent.is_empty() && snap.active.is_empty());
        assert_eq!(snap.traffic.len(), 7);
        assert!(snap.traffic.iter().all(|t| t.downloaded == 0));
        assert_eq!(m.tick().sample.download, 0);
    }

    #[tokio::test]
    async fn cancel_removes_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let (m, rec) = manager(dir.path()).await;
        let save_dir = dir.path().join("downloads");
        let (temp, _) = crate::filesystem::temp::create_temp_file(&save_dir, "d1").unwrap();
        m.repository()
            .create_download(
                &NewDownload {
                    id: "d1".into(),
                    url: "https://example.com/a".into(),
                    filename: "a".into(),
                    save_dir: save_dir.to_string_lossy().into_owned(),
                    total_bytes: Some(10),
                    content_type: None,
                    etag: None,
                    last_modified: None,
                    accept_ranges: false,
                    sha256_expected: None,
                    category_id: None,
                    max_connections: 1,
                },
                &[(0, 9)],
            )
            .await
            .unwrap();
        assert!(m.completed_file("d1").await.is_err());
        let view = m.cancel_download("d1").await.unwrap();
        assert_eq!(view.status, DownloadStatus::Cancelled);
        assert!(!temp.exists());
        assert_eq!(rec.changes.load(Ordering::SeqCst), 1);
        assert!(m.cancel_download("d1").await.is_err());
    }

    #[tokio::test]
    async fn settings_and_categories() {
        let dir = tempfile::tempdir().unwrap();
        let (m, _) = manager(dir.path()).await;
        let mut s = m.settings().await.unwrap().settings;
        s.speed_limit = 2048;
        m.update_settings(s).await.unwrap();
        assert_eq!(m.tick().speed_limit, 2048);
        let cats = m
            .create_category(NewCategory {
                name: "Books".into(),
                extensions: vec![".MOBI".into()],
                color: "#112233".into(),
            })
            .await
            .unwrap();
        assert!(cats.iter().any(|c| c.extensions == ["mobi"]));
        assert!(m.inspect_url("file:///etc/passwd").await.is_err());
    }
}
