use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, Notify, RwLock, watch};
use tokio::task::JoinHandle;
use zeroize::Zeroizing;

use super::connection::{ConnectionPool, GLOBAL_CONNECTION_LIMIT};
use super::downloader::{
    Downloader, LiveProgress, StopSignal, TransferContext, TransferOutcome, TransferPlan, blocking,
    categorize, run_transfer, stopped, temp_root,
};
use super::resume::recover_after_restart;
use super::retry::RetryPolicy;
use super::scheduler::{self, ScheduleState};
use super::segment::SegmentView;
use super::speed::{SpeedSample, SpeedTracker, eta_seconds};
use crate::config::settings::{DuplicatePolicy, PROXY_PASSWORD_KEY};
use crate::config::{AppPaths, AppSettings};
use crate::database::models::{
    Category, Download, DownloadCounts, DownloadFilter, DownloadStatus, NewDownload, Recurrence,
    ScheduledDownload,
};
use crate::database::{self, Repository};
use crate::events::{ChangeScope, EventSink};
use crate::filesystem::checksum::normalize_sha256;
use crate::filesystem::paths::{
    existing_file_in_dir, unique_filename_excluding, validate_download_dir,
};
use crate::filesystem::temp::remove_temp_file;
use crate::network::auth::HttpAuth;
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
    pub max_connections: i64,
    pub segments: Vec<SegmentView>,
    pub priority: i64,
    pub retry_count: i64,
    pub sha256: Option<String>,
    pub sha256_verified: bool,
    pub detected_type: Option<String>,
    pub content_type: Option<String>,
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
    pub download_status: DownloadStatus,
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

/// Live progress of one running transfer.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    pub id: String,
    pub downloaded_bytes: i64,
    pub total_bytes: Option<i64>,
    pub progress: Option<f64>,
    pub speed: u64,
    pub eta_seconds: Option<u64>,
    pub active_connections: u32,
    pub segments: Vec<SegmentView>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddDownload {
    pub url: String,
    pub filename: Option<String>,
    pub save_dir: Option<String>,
    pub sha256: Option<String>,
    /// Overrides the configured connections per download.
    pub connections: Option<u32>,
    /// -1 low, 0 normal, 1 high.
    pub priority: Option<i64>,
    /// Holds the download until this schedule starts it.
    pub schedule: Option<ScheduleInput>,
    pub auth: Option<HttpAuth>,
    /// Referer sent with the request.
    pub referer: Option<String>,
    /// Cookies sent with the request; stored encrypted.
    pub cookies: Option<String>,
    /// Download even if the URL is already in the list.
    #[serde(default)]
    pub allow_duplicate: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleInput {
    pub start_at: i64,
    pub stop_at: Option<i64>,
    pub recurrence: Recurrence,
}

impl ScheduleInput {
    fn validate(&self) -> Result<()> {
        if self.start_at <= 0 {
            return Err(VortexError::InvalidInput("choose a start time".into()));
        }
        if let Some(stop) = self.stop_at {
            if stop <= self.start_at {
                return Err(VortexError::InvalidInput(
                    "the stop time must be after the start time".into(),
                ));
            }
            let span = stop - self.start_at;
            let limit = match self.recurrence {
                Recurrence::Once => i64::MAX,
                Recurrence::Daily => DAY_MS,
                Recurrence::Weekly => 7 * DAY_MS,
            };
            if span >= limit {
                return Err(VortexError::InvalidInput(
                    "the window is longer than the repeat interval".into(),
                ));
            }
        }
        if self.recurrence == Recurrence::Once && self.stop_at.is_some_and(|s| s <= now_ms()) {
            return Err(VortexError::InvalidInput(
                "this schedule has already ended".into(),
            ));
        }
        Ok(())
    }
}

fn check_priority(priority: i64) -> Result<i64> {
    if (-1..=1).contains(&priority) {
        Ok(priority)
    } else {
        Err(VortexError::InvalidInput(
            "priority must be low, normal or high".into(),
        ))
    }
}

struct ActiveTransfer {
    stop: watch::Sender<StopSignal>,
    live: Arc<LiveProgress>,
    task: Option<JoinHandle<()>>,
}

type Transfers = Arc<std::sync::Mutex<HashMap<String, ActiveTransfer>>>;

struct Runtime {
    settings: AppSettings,
    /// `None` when the saved proxy could not be applied; requests are then
    /// refused rather than sent directly.
    http: Option<HttpClient>,
}

/// Central owner of engine state. Tauri commands are thin wrappers over it.
#[derive(Clone)]
pub struct DownloadManager(Arc<ManagerState>);

impl std::ops::Deref for DownloadManager {
    type Target = ManagerState;
    fn deref(&self) -> &ManagerState {
        &self.0
    }
}

pub struct ManagerState {
    repo: Repository,
    paths: AppPaths,
    runtime: RwLock<Runtime>,
    vault: Mutex<Option<Arc<CredentialVault>>>,
    connections: ConnectionPool,
    speed: Arc<SpeedTracker>,
    events: Arc<dyn EventSink>,
    transfers: Transfers,
    /// Serializes add, pause, resume and cancel so state changes cannot race.
    control: Mutex<()>,
    finalize_lock: Arc<Mutex<()>>,
    wake: Arc<Notify>,
    closing: AtomicBool,
    /// Downloads started by the scheduler, paused when their window ends.
    scheduled: std::sync::Mutex<HashSet<String>>,
    background: std::sync::Mutex<Option<JoinHandle<()>>>,
    traffic_lock: Mutex<()>,
    browser: crate::browser::BrowserBridge,
    timeouts: std::sync::Mutex<crate::network::http::Timeouts>,
}

impl DownloadManager {
    pub async fn start(paths: AppPaths, events: Arc<dyn EventSink>) -> Result<Self> {
        let repo = Repository::new(database::connect(&paths.database).await?);
        recover_after_restart(&repo).await?;
        let settings = AppSettings::load(&repo, &paths.default_download_dir).await?;
        let manager = Self(Arc::new(ManagerState {
            repo,
            paths,
            runtime: RwLock::new(Runtime {
                http: Some(HttpClient::new(None, None)?),
                settings: settings.clone(),
            }),
            vault: Mutex::new(None),
            connections: ConnectionPool::new(GLOBAL_CONNECTION_LIMIT),
            speed: Arc::new(SpeedTracker::new(settings.speed_limit)),
            events,
            transfers: Arc::default(),
            control: Mutex::new(()),
            finalize_lock: Arc::default(),
            wake: Arc::default(),
            closing: AtomicBool::new(false),
            scheduled: std::sync::Mutex::default(),
            background: std::sync::Mutex::default(),
            traffic_lock: Mutex::new(()),
            browser: crate::browser::BrowserBridge::default(),
            timeouts: std::sync::Mutex::default(),
        }));
        if settings.proxy.is_some() || !settings.user_agent.is_empty() {
            let http = manager
                .build_client(&settings)
                .await
                .inspect_err(|err| {
                    tracing::error!(code = err.code(), "could not apply saved proxy settings")
                })
                .ok();
            manager.runtime.write().await.http = http;
        }
        if settings.auto_resume {
            manager.auto_resume().await?;
        } else {
            for id in manager.repo.auto_resumable().await? {
                manager.repo.set_auto_resume(&id, false).await?;
            }
        }
        if let Err(err) = manager.apply_browser_settings(&settings).await {
            tracing::warn!(code = err.code(), "could not start browser integration");
        }
        manager.run_scheduler().await;
        manager.dispatch().await;
        let weak = Arc::downgrade(&manager.0);
        let wake = manager.wake.clone();
        let task = tokio::spawn(async move {
            loop {
                let _ =
                    tokio::time::timeout(std::time::Duration::from_secs(1), wake.notified()).await;
                let Some(state) = weak.upgrade() else { break };
                let manager = DownloadManager(state);
                if manager.closing.load(Ordering::SeqCst) {
                    break;
                }
                manager.flush_traffic().await;
                manager.run_scheduler().await;
                manager.dispatch().await;
            }
        });
        *manager.background.lock().unwrap_or_else(|e| e.into_inner()) = Some(task);
        Ok(manager)
    }

    /// Persists bytes received since the last flush.
    pub async fn flush_traffic(&self) {
        let _guard = self.traffic_lock.lock().await;
        let bytes = self.speed.take_unflushed();
        if bytes > 0
            && let Err(err) = self
                .repo
                .add_traffic(start_of_day(now_ms()), bytes as i64)
                .await
        {
            self.speed.restore_unflushed(bytes);
            tracing::warn!(code = err.code(), "could not save traffic statistics");
        }
    }

    async fn dispatch(&self) {
        let _control = self.control.lock().await;
        if let Err(err) = self.dispatch_locked().await {
            tracing::warn!(code = err.code(), "could not start queued downloads");
        }
    }

    /// Starts queued downloads while there is capacity. Caller holds `control`.
    async fn dispatch_locked(&self) -> Result<()> {
        if self.closing.load(Ordering::SeqCst) {
            return Ok(());
        }
        let (limit, retries, http) = {
            let rt = self.runtime.read().await;
            let Some(http) = rt.http.clone() else {
                return Ok(());
            };
            (
                rt.settings.max_concurrent_downloads as usize,
                rt.settings.max_retries,
                http,
            )
        };
        let running = self
            .transfers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len();
        if running >= limit {
            return Ok(());
        }
        for id in self
            .repo
            .next_queued()
            .await?
            .into_iter()
            .take(limit - running)
        {
            let download = self.repo.get_download(&id).await?;
            self.launch(download, http.clone(), RetryPolicy::new(retries))
                .await?;
        }
        Ok(())
    }

    /// Requeues downloads that were running when VORTEX last stopped.
    async fn auto_resume(&self) -> Result<()> {
        let now = now_ms();
        let schedules = self.repo.schedules().await?;
        for id in self.repo.auto_resumable().await?.into_iter().rev() {
            if let Some(s) = schedules.iter().find(|s| s.download_id == id && s.enabled) {
                if !scheduler::in_window(s, now) {
                    self.repo.set_auto_resume(&id, false).await?;
                    continue;
                }
                self.scheduled
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(id.clone());
            }
            self.repo.enqueue_at(&id, "resumed", true).await?;
            tracing::info!(%id, "requeued interrupted download");
        }
        Ok(())
    }

    pub fn capabilities(&self) -> EngineCapabilities {
        EngineCapabilities { transfers: true }
    }

    pub fn repository(&self) -> &Repository {
        &self.repo
    }

    /// Pauses running transfers, persisting their progress, then closes the database.
    pub async fn shutdown(&self) {
        self.closing.store(true, Ordering::SeqCst);
        self.browser.stop().await;
        self.wake.notify_one();
        let background = self
            .background
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(task) = background {
            let _ = task.await;
        }
        let _control = self.control.lock().await;
        let ids: Vec<String> = self
            .transfers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .cloned()
            .collect();
        for id in ids {
            self.stop_transfer(&id, StopSignal::Pause).await;
        }
        self.flush_traffic().await;
        self.connections.close();
        self.repo.close().await;
    }

    fn view(&self, mut d: Download) -> DownloadView {
        let mut segments = Vec::new();
        if d.status.is_active()
            && let Some(t) = self
                .transfers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&d.id)
        {
            d.downloaded_bytes = t.live.downloaded() as i64;
            d.total_bytes = t.live.total().map(|v| v as i64);
            segments = t.live.segments();
        }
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
            max_connections: d.max_connections,
            priority: d.priority,
            retry_count: d.retry_count,
            sha256_verified: d.sha256_expected.is_some() && d.sha256_expected == d.sha256_actual,
            sha256: d.sha256_actual,
            detected_type: d.detected_type,
            content_type: d.content_type,
            segments,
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

    /// Builds views, attaching stored segment layouts to stopped downloads.
    async fn views(&self, downloads: Vec<Download>) -> Result<Vec<DownloadView>> {
        let mut views: Vec<DownloadView> = downloads.into_iter().map(|d| self.view(d)).collect();
        let needs = |v: &DownloadView| {
            v.segments.is_empty()
                && matches!(
                    v.status,
                    DownloadStatus::Paused | DownloadStatus::Failed | DownloadStatus::Queued
                )
        };
        if views.iter().any(needs) {
            let mut stored: HashMap<String, Vec<SegmentView>> = HashMap::new();
            for s in self.repo.unfinished_segments().await? {
                stored.entry(s.download_id).or_default().push(SegmentView {
                    start: s.start_byte.max(0) as u64,
                    end: s.end_byte.max(0) as u64,
                    downloaded: s.downloaded_bytes.max(0) as u64,
                    active: false,
                });
            }
            for v in views.iter_mut().filter(|v| needs(v)) {
                if let Some(segs) = stored.remove(&v.id).filter(|s| s.len() > 1) {
                    v.segments = segs;
                }
            }
        }
        Ok(views)
    }

    pub async fn list_downloads(&self, filter: DownloadFilter) -> Result<Vec<DownloadView>> {
        self.views(self.repo.list_downloads(filter, LIST_LIMIT).await?)
            .await
    }

    pub async fn dashboard(&self) -> Result<DashboardSnapshot> {
        self.flush_traffic().await;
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
            active: self.views(active).await?,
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
        self.inspect_with(url, &BTreeMap::new()).await
    }

    /// Inspects a URL using optional credentials.
    pub async fn inspect_authenticated(
        &self,
        url: &str,
        auth: Option<HttpAuth>,
    ) -> Result<TransferPlan> {
        let mut headers = BTreeMap::new();
        if let Some(auth) = auth {
            headers.insert(
                "authorization".to_string(),
                auth.header_value()?.to_string(),
            );
        }
        self.inspect_with(url, &headers).await
    }

    async fn inspect_with(
        &self,
        url: &str,
        headers: &BTreeMap<String, String>,
    ) -> Result<TransferPlan> {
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
            category_folders: settings.category_folders,
        };
        let mut plan = downloader.plan(url, headers, &dir, &categories).await?;
        if settings.duplicate_policy != DuplicatePolicy::Allow {
            plan.duplicate_of = self
                .repo
                .find_duplicate(&plan.url)
                .await?
                .map(|d| d.filename);
        }
        Ok(plan)
    }

    async fn client(&self) -> Result<HttpClient> {
        self.runtime
            .read()
            .await
            .http
            .clone()
            .ok_or_else(|| VortexError::InvalidState("proxy settings could not be applied".into()))
    }

    /// Validates and inspects a URL, stores the download and starts it.
    pub async fn add_download(&self, input: AddDownload) -> Result<DownloadView> {
        let priority = check_priority(input.priority.unwrap_or(0))?;
        if let Some(schedule) = &input.schedule {
            schedule.validate()?;
        }
        let connections = match input.connections {
            Some(n) if (1..=32).contains(&n) => n,
            Some(_) => {
                return Err(VortexError::InvalidInput(
                    "connections must be between 1 and 32".into(),
                ));
            }
            None => self.runtime.read().await.settings.connections_per_download,
        };
        let sha256 = match input.sha256.as_deref().map(str::trim) {
            Some(v) if !v.is_empty() => Some(normalize_sha256(v)?),
            _ => None,
        };
        let custom_dir = match input.save_dir.as_deref().map(str::trim) {
            Some(v) if !v.is_empty() => {
                let v = PathBuf::from(v);
                Some(blocking(move || validate_download_dir(&v)).await?)
            }
            _ => None,
        };
        let settings = self.runtime.read().await.settings.clone();
        let (public_headers, secrets) = features::request_headers(&input)?;
        let mut all_headers = public_headers.clone();
        all_headers.extend(secrets.headers.clone());
        let normalized =
            crate::security::url_policy::validate_download_url(&input.url)?.to_string();
        let check_duplicate = match settings.duplicate_policy {
            DuplicatePolicy::Allow => false,
            DuplicatePolicy::Skip => true,
            DuplicatePolicy::Ask => !input.allow_duplicate,
        };
        if check_duplicate && let Some(d) = self.repo.find_duplicate(&normalized).await? {
            return Err(VortexError::Duplicate(format!(
                "this link is already in the list as {}",
                d.filename
            )));
        }
        let plan = self.inspect_with(&input.url, &all_headers).await?;
        let id = uuid::Uuid::new_v4().to_string();
        let sealed = if secrets.is_empty() {
            None
        } else {
            let json = Zeroizing::new(serde_json::to_string(&secrets)?);
            Some(self.vault().await?.seal(&format!("download:{id}"), &json)?)
        };
        let dir = match custom_dir {
            Some(dir) => dir,
            None => {
                let dir = PathBuf::from(&plan.save_dir);
                blocking(move || validate_download_dir(&dir)).await?
            }
        };
        let requested = input
            .filename
            .as_deref()
            .map(str::trim)
            .filter(|f| !f.is_empty())
            .unwrap_or(&plan.remote.filename)
            .to_string();
        let categories = self.repo.categories().await?;
        self.client().await?;

        let _control = self.control.lock().await;
        if check_duplicate && let Some(d) = self.repo.find_duplicate(&plan.url).await? {
            return Err(VortexError::Duplicate(format!(
                "this link is already in the list as {}",
                d.filename
            )));
        }
        let save_dir = dir.to_string_lossy().into_owned();
        let reserved = self.repo.reserved_filenames(&save_dir).await?;
        let filename =
            blocking(move || unique_filename_excluding(&dir, &requested, &reserved)).await?;
        let total = plan.remote.total_bytes.and_then(|t| i64::try_from(t).ok());
        let new = NewDownload {
            id,
            url: plan.url,
            category_id: categorize(&filename, &categories).map(|c| c.id.clone()),
            filename,
            save_dir,
            total_bytes: total,
            content_type: plan.remote.content_type,
            etag: plan.remote.etag,
            last_modified: plan.remote.last_modified,
            accept_ranges: plan.remote.accept_ranges,
            sha256_expected: sha256,
            max_connections: i64::from(connections),
        };
        let segments: Vec<(i64, i64)> = total
            .filter(|t| *t > 0)
            .map(|t| (0, t - 1))
            .into_iter()
            .collect();
        let created = self.repo.create_download(&new, &segments).await?;
        let temp_dir = (!settings.temp_dir.is_empty()).then_some(settings.temp_dir.as_str());
        self.repo
            .set_request_details(
                &created.id,
                &serde_json::to_string(&public_headers)?,
                temp_dir,
                sealed.as_deref(),
            )
            .await?;
        if priority != 0 {
            self.repo.set_priority(&created.id, priority).await?;
        }
        if let Some(schedule) = &input.schedule {
            self.repo
                .upsert_schedule(
                    &created.id,
                    schedule.start_at,
                    schedule.stop_at,
                    schedule.recurrence,
                )
                .await?;
            self.repo
                .set_status(&created.id, DownloadStatus::Paused, "scheduled", None)
                .await?;
            self.events.state_changed(ChangeScope::Downloads);
            self.wake.notify_one();
        } else {
            self.dispatch_locked().await?;
            self.events.state_changed(ChangeScope::Downloads);
        }
        Ok(self.view(self.repo.get_download(&created.id).await?))
    }

    async fn launch(&self, download: Download, http: HttpClient, retry: RetryPolicy) -> Result<()> {
        let id = download.id.clone();
        let headers = match self.transfer_headers(&download).await {
            Ok(h) => h,
            Err(err) => {
                self.repo
                    .set_status(
                        &id,
                        DownloadStatus::Failed,
                        "failed",
                        Some(&err.to_string()),
                    )
                    .await?;
                self.events.state_changed(ChangeScope::Downloads);
                return Ok(());
            }
        };
        let notify = self.runtime.read().await.settings.notifications;
        let download = self
            .repo
            .set_status(&id, DownloadStatus::Connecting, "connecting", None)
            .await?;
        let ctx = TransferContext {
            repo: self.repo.clone(),
            http,
            connections: self.connections.clone(),
            speed: self.speed.clone(),
            events: self.events.clone(),
            finalize_lock: self.finalize_lock.clone(),
            headers,
        };
        let live = Arc::new(LiveProgress::new(
            download.downloaded_bytes.max(0) as u64,
            download.total_bytes.map(|t| t.max(0) as u64),
        ));
        let (stop, stop_rx) = watch::channel(StopSignal::Run);
        let transfers = self.transfers.clone();
        let wake = self.wake.clone();
        let task_live = live.clone();
        {
            // Hold the lock while spawning so the task cannot finish before it is registered.
            let mut map = self.transfers.lock().unwrap_or_else(|e| e.into_inner());
            let task = tokio::spawn(async move {
                let id = download.id.clone();
                let filename = download.filename.clone();
                let result =
                    run_with_retries(&ctx, download, &task_live, stop_rx.clone(), retry).await;
                if notify {
                    match &result {
                        Ok(TransferOutcome::Completed) => {
                            ctx.events.notify("Download complete", &filename)
                        }
                        Err(err) if *stop_rx.borrow() == StopSignal::Run => ctx
                            .events
                            .notify("Download failed", &format!("{filename}: {err}")),
                        _ => {}
                    }
                }
                let settle = match result {
                    Ok(TransferOutcome::Completed | TransferOutcome::Cancelled) => Ok(()),
                    Ok(TransferOutcome::Paused) => ctx
                        .repo
                        .set_status(&id, DownloadStatus::Paused, "paused", None)
                        .await
                        .map(drop),
                    Err(_) if *stop_rx.borrow() == StopSignal::Cancel => Ok(()),
                    Err(err) => {
                        tracing::warn!(%id, code = err.code(), "download failed");
                        ctx.repo
                            .set_status(
                                &id,
                                DownloadStatus::Failed,
                                "failed",
                                Some(&err.to_string()),
                            )
                            .await
                            .map(drop)
                    }
                };
                if let Err(err) = settle {
                    tracing::error!(%id, code = err.code(), "could not save download state");
                }
                ctx.speed.remove(&id);
                transfers
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&id);
                ctx.events.state_changed(ChangeScope::Downloads);
                wake.notify_one();
            });
            map.insert(
                id,
                ActiveTransfer {
                    stop,
                    live,
                    task: Some(task),
                },
            );
        }
        self.events.state_changed(ChangeScope::Downloads);
        Ok(())
    }

    /// Signals a running transfer and waits until it has stopped.
    async fn stop_transfer(&self, id: &str, signal: StopSignal) {
        let task = {
            let mut map = self.transfers.lock().unwrap_or_else(|e| e.into_inner());
            map.get_mut(id).and_then(|t| {
                t.stop.send_replace(signal);
                t.task.take()
            })
        };
        if let Some(task) = task
            && let Err(err) = task.await
        {
            tracing::error!(%id, %err, "transfer task ended unexpectedly");
            self.transfers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(id);
        }
    }

    /// Pauses a running download or takes a queued one out of the queue.
    pub async fn pause_download(&self, id: &str) -> Result<DownloadView> {
        let _control = self.control.lock().await;
        let current = self.repo.get_download(id).await?;
        if !current.status.is_active() && current.status != DownloadStatus::Queued {
            return Err(VortexError::InvalidState(
                "this download is not running".into(),
            ));
        }
        self.scheduled
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        let updated = self.pause_locked(id).await?;
        self.dispatch_locked().await?;
        Ok(self.view(updated))
    }

    async fn pause_locked(&self, id: &str) -> Result<Download> {
        self.repo.set_auto_resume(id, false).await?;
        self.stop_transfer(id, StopSignal::Pause).await;
        let mut updated = self.repo.get_download(id).await?;
        if updated.status.is_active() || updated.status == DownloadStatus::Queued {
            updated = self
                .repo
                .set_status(id, DownloadStatus::Paused, "paused", None)
                .await?;
            self.events.state_changed(ChangeScope::Downloads);
        }
        Ok(updated)
    }

    /// Queues a paused or failed download again.
    pub async fn resume_download(&self, id: &str) -> Result<DownloadView> {
        self.client().await?;
        let _control = self.control.lock().await;
        let current = self.repo.get_download(id).await?;
        if !matches!(
            current.status,
            DownloadStatus::Paused | DownloadStatus::Failed
        ) {
            return Err(VortexError::InvalidState(
                "this download cannot be resumed".into(),
            ));
        }
        // A just-finished task may still be unregistering itself.
        self.stop_transfer(id, StopSignal::Pause).await;
        self.scheduled
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        self.repo.enqueue(id, "resumed").await?;
        self.dispatch_locked().await?;
        self.events.state_changed(ChangeScope::Downloads);
        Ok(self.view(self.repo.get_download(id).await?))
    }

    pub async fn set_priority(&self, id: &str, priority: i64) -> Result<DownloadView> {
        let priority = check_priority(priority)?;
        let _control = self.control.lock().await;
        self.repo.set_priority(id, priority).await?;
        self.events.state_changed(ChangeScope::Downloads);
        Ok(self.view(self.repo.get_download(id).await?))
    }

    pub async fn move_in_queue(&self, id: &str, up: bool) -> Result<()> {
        let _control = self.control.lock().await;
        self.repo.move_in_queue(id, up).await?;
        self.events.state_changed(ChangeScope::Downloads);
        Ok(())
    }

    pub async fn cancel_download(&self, id: &str) -> Result<DownloadView> {
        let _control = self.control.lock().await;
        let cancellable =
            |s: DownloadStatus| !matches!(s, DownloadStatus::Completed | DownloadStatus::Cancelled);
        let current = self.repo.get_download(id).await?;
        if !cancellable(current.status) {
            return Err(VortexError::InvalidState(
                "this download has already finished".into(),
            ));
        }
        self.stop_transfer(id, StopSignal::Cancel).await;
        let current = self.repo.get_download(id).await?;
        if !cancellable(current.status) {
            return Err(VortexError::InvalidState(
                "this download has already finished".into(),
            ));
        }
        let updated = self
            .repo
            .set_status(id, DownloadStatus::Cancelled, "cancelled", None)
            .await?;
        self.speed.remove(id);
        let dir = temp_root(&updated);
        let owned_id = id.to_string();
        if let Err(err) = blocking(move || remove_temp_file(&dir, &owned_id)).await {
            tracing::warn!(code = err.code(), "could not remove temporary file");
        }
        self.scheduled
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        self.dispatch_locked().await?;
        self.events.state_changed(ChangeScope::Downloads);
        Ok(self.view(updated))
    }

    /// Publishes live progress for every running transfer.
    pub fn publish_progress(&self) -> Vec<DownloadProgress> {
        let updates: Vec<DownloadProgress> = self
            .transfers
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .map(|(id, t)| {
                let downloaded = t.live.downloaded();
                let total = t.live.total();
                let speed = self.speed.speed_of(id);
                DownloadProgress {
                    id: id.clone(),
                    downloaded_bytes: downloaded as i64,
                    total_bytes: total.map(|v| v as i64),
                    progress: total
                        .filter(|v| *v > 0)
                        .map(|v| (downloaded as f64 / v as f64).min(1.0)),
                    speed,
                    eta_seconds: eta_seconds(downloaded, total, speed),
                    active_connections: self.connections.active_for(id),
                    segments: t.live.segments(),
                }
            })
            .collect();
        if !updates.is_empty() {
            self.events.progress(&updates);
        }
        updates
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
        let mut out = Vec::new();
        for schedule in self.repo.schedules().await? {
            let download = self.repo.get_download(&schedule.download_id).await?;
            let mut state = scheduler::evaluate(&schedule, now);
            if matches!(
                download.status,
                DownloadStatus::Completed | DownloadStatus::Cancelled
            ) {
                state = ScheduleState::Expired;
            } else if state != ScheduleState::Disabled
                && self
                    .scheduled
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .contains(&download.id)
                && (download.status.is_active() || download.status == DownloadStatus::Queued)
            {
                state = ScheduleState::Running;
            }
            out.push(ScheduleView {
                state,
                next_run: if state == ScheduleState::Expired {
                    None
                } else {
                    scheduler::next_run(&schedule, now)
                },
                download_status: download.status,
                schedule,
            });
        }
        Ok(out)
    }

    /// Schedules an unfinished download. It waits paused until the start time.
    pub async fn schedule_download(
        &self,
        id: &str,
        input: ScheduleInput,
    ) -> Result<Vec<ScheduleView>> {
        input.validate()?;
        {
            let _control = self.control.lock().await;
            let current = self.repo.get_download(id).await?;
            if matches!(
                current.status,
                DownloadStatus::Completed | DownloadStatus::Cancelled
            ) {
                return Err(VortexError::InvalidState(
                    "this download has already finished".into(),
                ));
            }
            self.repo
                .upsert_schedule(id, input.start_at, input.stop_at, input.recurrence)
                .await?;
            self.scheduled
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(id);
            if current.status.is_active() || current.status == DownloadStatus::Queued {
                self.pause_locked(id).await?;
            } else if current.status == DownloadStatus::Failed {
                self.repo
                    .set_status(id, DownloadStatus::Paused, "scheduled", None)
                    .await?;
            }
            self.dispatch_locked().await?;
        }
        self.run_scheduler().await;
        self.dispatch().await;
        self.events.state_changed(ChangeScope::Downloads);
        self.schedules().await
    }

    pub async fn set_schedule_enabled(&self, id: &str, enabled: bool) -> Result<Vec<ScheduleView>> {
        {
            let _control = self.control.lock().await;
            let schedule = self.find_schedule(id).await?;
            self.repo.set_schedule_enabled(id, enabled).await?;
            if !enabled {
                self.scheduled
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(&schedule.download_id);
            }
        }
        self.run_scheduler().await;
        self.dispatch().await;
        self.events.state_changed(ChangeScope::Downloads);
        self.schedules().await
    }

    pub async fn delete_schedule(&self, id: &str) -> Result<Vec<ScheduleView>> {
        {
            let _control = self.control.lock().await;
            let schedule = self.find_schedule(id).await?;
            self.repo.delete_schedule(id).await?;
            self.scheduled
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&schedule.download_id);
        }
        self.events.state_changed(ChangeScope::Downloads);
        self.schedules().await
    }

    async fn find_schedule(&self, id: &str) -> Result<ScheduledDownload> {
        self.repo
            .schedules()
            .await?
            .into_iter()
            .find(|s| s.id == id)
            .ok_or_else(|| VortexError::NotFound("schedule".into()))
    }

    /// Starts downloads whose window opened and pauses those whose window closed.
    pub async fn run_scheduler(&self) {
        let _control = self.control.lock().await;
        if self.closing.load(Ordering::SeqCst) {
            return;
        }
        if let Err(err) = self.run_scheduler_locked(now_ms()).await {
            tracing::warn!(code = err.code(), "scheduler pass failed");
        }
    }

    async fn run_scheduler_locked(&self, now: i64) -> Result<()> {
        let mut changed = false;
        for schedule in self.repo.schedules().await? {
            if !schedule.enabled {
                continue;
            }
            let id = &schedule.download_id;
            let download = self.repo.get_download(id).await?;
            if matches!(
                download.status,
                DownloadStatus::Completed | DownloadStatus::Cancelled
            ) {
                self.scheduled
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(id);
                continue;
            }
            if scheduler::evaluate(&schedule, now) == ScheduleState::Due {
                self.repo.mark_schedule_run(&schedule.id, now).await?;
                if matches!(
                    download.status,
                    DownloadStatus::Paused | DownloadStatus::Failed
                ) {
                    self.stop_transfer(id, StopSignal::Pause).await;
                    self.repo.enqueue(id, "schedule started").await?;
                }
                self.scheduled
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .insert(id.clone());
                tracing::info!(%id, "scheduled download started");
                changed = true;
            } else if scheduler::window_ended(&schedule, now)
                && self
                    .scheduled
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .remove(id)
            {
                if download.status.is_active() || download.status == DownloadStatus::Queued {
                    self.pause_locked(id).await?;
                    tracing::info!(%id, "scheduled download window ended");
                }
                changed = true;
            }
        }
        if changed {
            self.events.state_changed(ChangeScope::Downloads);
        }
        Ok(())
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
        self.apply_browser_settings(&settings).await?;
        settings.save(&self.repo).await?;
        self.speed.set_limit(settings.speed_limit);
        *self.runtime.write().await = Runtime {
            settings,
            http: Some(http),
        };
        self.dispatch().await;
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

    /// Overrides network timeouts; used by tests to shorten waits.
    #[doc(hidden)]
    pub async fn set_timeouts(&self, timeouts: crate::network::http::Timeouts) -> Result<()> {
        *self.timeouts.lock().unwrap_or_else(|e| e.into_inner()) = timeouts;
        let settings = self.runtime.read().await.settings.clone();
        let http = self.build_client(&settings).await?;
        self.runtime.write().await.http = Some(http);
        Ok(())
    }

    async fn build_client(&self, settings: &AppSettings) -> Result<HttpClient> {
        let timeouts = *self.timeouts.lock().unwrap_or_else(|e| e.into_inner());
        let Some(proxy) = &settings.proxy else {
            return HttpClient::with_options(None, None, &settings.user_agent, timeouts);
        };
        let password = match self.repo.secret(PROXY_PASSWORD_KEY).await? {
            Some(sealed) => Some(self.vault().await?.unseal(PROXY_PASSWORD_KEY, &sealed)?),
            None => None,
        };
        HttpClient::with_options(
            Some(proxy),
            password.as_ref(),
            &settings.user_agent,
            timeouts,
        )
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

mod features;
pub use features::*;

/// Runs a transfer, retrying transient failures with exponential backoff.
async fn run_with_retries(
    ctx: &TransferContext,
    mut download: Download,
    live: &Arc<LiveProgress>,
    mut stop: watch::Receiver<StopSignal>,
    retry: RetryPolicy,
) -> Result<TransferOutcome> {
    let id = download.id.clone();
    let mut attempt = 0;
    loop {
        let before = download.downloaded_bytes;
        let err = match run_transfer(ctx, download, live, stop.clone()).await {
            Ok(outcome) => return Ok(outcome),
            Err(err) => err,
        };
        if *stop.borrow() != StopSignal::Run || !RetryPolicy::is_retryable(&err) {
            return Err(err);
        }
        download = ctx.repo.get_download(&id).await?;
        // Substantial progress since the last failure earns a fresh retry budget.
        if download.downloaded_bytes - before >= 1024 * 1024 {
            attempt = 0;
        }
        if attempt >= retry.max_retries {
            return Err(err);
        }
        let delay = retry.jittered_delay(attempt);
        attempt += 1;
        let reason = format!("Retrying ({attempt}/{}) after: {err}", retry.max_retries);
        tracing::info!(%id, attempt, ?delay, "retrying download");
        ctx.repo
            .record_retry(&id, i64::from(attempt), &reason)
            .await?;
        ctx.speed.remove(&id);
        live.reset(
            download.downloaded_bytes.max(0) as u64,
            download.total_bytes.map(|t| t.max(0) as u64),
        );
        ctx.events.state_changed(ChangeScope::Downloads);
        tokio::select! {
            _ = tokio::time::sleep(delay) => {}
            signal = stopped(&mut stop) => return Ok(super::downloader::outcome_of(signal)),
        }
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
        fn progress(&self, _: &[DownloadProgress]) {}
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
