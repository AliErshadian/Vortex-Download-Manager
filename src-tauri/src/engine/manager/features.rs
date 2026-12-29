//! Batch import, list import/export, history and bulk actions.

use std::collections::BTreeMap;
use std::path::PathBuf;

use reqwest::header::HeaderMap;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::{AddDownload, DownloadManager};
use crate::config::settings::clean_dir;
use crate::database::models::{Category, Download, DownloadFilter, DownloadStatus, HistoryEntry};
use crate::engine::downloader::{blocking, temp_root};
use crate::events::ChangeScope;
use crate::filesystem::checksum::sha256_file;
use crate::filesystem::temp::remove_temp_file;
use crate::network::auth::RequestSecrets;
use crate::network::headers::build_headers;
use crate::security::url_policy::validate_download_url;
use crate::utils::{Result, VortexError};

pub const MAX_BATCH: usize = 200;
const MAX_LIST_BYTES: u64 = 5 * 1024 * 1024;

/// Splits a request into headers safe to store in plain text and secrets.
pub(super) fn request_headers(
    input: &AddDownload,
) -> Result<(BTreeMap<String, String>, RequestSecrets)> {
    let mut public = BTreeMap::new();
    let mut secrets = RequestSecrets::default();
    if let Some(referer) = input
        .referer
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty())
    {
        let referer = validate_download_url(referer)?;
        public.insert("referer".into(), referer.to_string());
    }
    if let Some(auth) = &input.auth {
        secrets
            .headers
            .insert("authorization".into(), auth.header_value()?.to_string());
    }
    if let Some(cookies) = input
        .cookies
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
    {
        secrets.headers.insert("cookie".into(), cookies.to_string());
    }
    build_headers(&public)?;
    build_headers(&secrets.headers)?;
    Ok((public, secrets))
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchFailure {
    pub url: String,
    pub error: String,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchResult {
    pub added: usize,
    pub skipped: usize,
    pub failed: Vec<BatchFailure>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListEntry {
    pub url: String,
    #[serde(default)]
    pub filename: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub priority: Option<i64>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DownloadList {
    format: String,
    version: u32,
    downloads: Vec<ListEntry>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChecksumResult {
    pub sha256: String,
    pub matches: Option<bool>,
}

/// Extracts URLs from free text, one per line, ignoring blanks and comments.
pub fn parse_url_list(text: &str) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter(|l| seen.insert(l.to_string()))
        .map(str::to_string)
        .collect()
}

impl DownloadManager {
    pub(super) async fn transfer_headers(&self, download: &Download) -> Result<HeaderMap> {
        let mut headers: BTreeMap<String, String> =
            serde_json::from_str(&download.request_headers)?;
        if let Some(sealed) = self.repo.credentials(&download.id).await? {
            let json = self
                .vault()
                .await?
                .unseal(&format!("download:{}", download.id), &sealed)?;
            let secrets: RequestSecrets = serde_json::from_str(&json)?;
            headers.extend(secrets.headers);
        }
        build_headers(&headers)
    }

    /// Adds several URLs, continuing past individual failures.
    pub async fn add_batch(
        &self,
        urls: Vec<String>,
        save_dir: Option<String>,
    ) -> Result<BatchResult> {
        let entries = urls
            .into_iter()
            .map(|url| ListEntry {
                url,
                filename: None,
                sha256: None,
                priority: None,
            })
            .collect();
        self.add_entries(entries, save_dir).await
    }

    async fn add_entries(
        &self,
        entries: Vec<ListEntry>,
        save_dir: Option<String>,
    ) -> Result<BatchResult> {
        if entries.is_empty() {
            return Err(VortexError::InvalidInput("no links were provided".into()));
        }
        if entries.len() > MAX_BATCH {
            return Err(VortexError::InvalidInput(format!(
                "at most {MAX_BATCH} links can be added at once"
            )));
        }
        let mut result = BatchResult::default();
        for entry in entries {
            let url = entry.url.clone();
            let added = self
                .add_download(AddDownload {
                    url: entry.url,
                    filename: entry.filename,
                    save_dir: save_dir.clone(),
                    sha256: entry.sha256,
                    priority: entry.priority,
                    ..Default::default()
                })
                .await;
            match added {
                Ok(_) => result.added += 1,
                Err(VortexError::Duplicate(_)) => result.skipped += 1,
                Err(err) => result.failed.push(BatchFailure {
                    url,
                    error: err.to_string(),
                }),
            }
        }
        Ok(result)
    }

    /// Writes the download list as JSON. Credentials are never exported.
    pub async fn export_list(&self, path: PathBuf) -> Result<usize> {
        let downloads = self
            .repo
            .list_downloads(DownloadFilter::All, i64::MAX)
            .await?;
        let list = DownloadList {
            format: "vortex-download-list".into(),
            version: 1,
            downloads: downloads
                .into_iter()
                .map(|d| ListEntry {
                    url: d.url,
                    filename: Some(d.filename),
                    sha256: d.sha256_expected.or(d.sha256_actual),
                    priority: Some(d.priority),
                })
                .collect(),
        };
        let count = list.downloads.len();
        let json = serde_json::to_vec_pretty(&list)?;
        tokio::fs::write(&path, json).await?;
        Ok(count)
    }

    /// Imports a VORTEX JSON list or a plain text file with one URL per line.
    pub async fn import_list(&self, path: PathBuf) -> Result<BatchResult> {
        let meta = tokio::fs::metadata(&path).await?;
        if !meta.is_file() || meta.len() > MAX_LIST_BYTES {
            return Err(VortexError::InvalidInput(
                "the list file is too large or unreadable".into(),
            ));
        }
        let text = tokio::fs::read_to_string(&path).await?;
        let entries = if text.trim_start().starts_with('{') {
            let list: DownloadList = serde_json::from_str(&text).map_err(|_| {
                VortexError::InvalidInput("this is not a valid download list".into())
            })?;
            if list.format != "vortex-download-list" || list.version != 1 {
                return Err(VortexError::InvalidInput(
                    "unsupported download list format".into(),
                ));
            }
            list.downloads
        } else {
            parse_url_list(&text)
                .into_iter()
                .map(|url| ListEntry {
                    url,
                    filename: None,
                    sha256: None,
                    priority: None,
                })
                .collect()
        };
        self.add_entries(entries, None).await
    }

    pub async fn retry_failed(&self) -> Result<usize> {
        self.resume_all_with(DownloadStatus::Failed).await
    }

    pub async fn resume_all(&self) -> Result<usize> {
        self.resume_all_with(DownloadStatus::Paused).await
    }

    async fn resume_all_with(&self, status: DownloadStatus) -> Result<usize> {
        let scheduled: Vec<String> = self
            .repo
            .schedules()
            .await?
            .into_iter()
            .filter(|s| s.enabled && s.last_run_at.is_none())
            .map(|s| s.download_id)
            .collect();
        let mut count = 0;
        for id in self.repo.ids_with_status(status).await? {
            if scheduled.contains(&id) {
                continue;
            }
            if self.resume_download(&id).await.is_ok() {
                count += 1;
            }
        }
        Ok(count)
    }

    pub async fn pause_all(&self) -> Result<usize> {
        let _control = self.control.lock().await;
        let mut ids = self.repo.ids_with_status(DownloadStatus::Queued).await?;
        ids.extend(
            self.repo
                .ids_with_status(DownloadStatus::Connecting)
                .await?,
        );
        ids.extend(
            self.repo
                .ids_with_status(DownloadStatus::Downloading)
                .await?,
        );
        for id in &ids {
            self.scheduled
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(id);
            self.pause_locked(id).await?;
        }
        self.events.state_changed(ChangeScope::Downloads);
        Ok(ids.len())
    }

    /// Removes a stopped download from the list. Completed files stay on disk.
    pub async fn remove_download(&self, id: &str) -> Result<()> {
        let _control = self.control.lock().await;
        let d = self.repo.get_download(id).await?;
        if d.status.is_active() || d.status == DownloadStatus::Queued {
            return Err(VortexError::InvalidState(
                "pause or cancel this download first".into(),
            ));
        }
        self.repo.delete_download(id).await?;
        if d.status != DownloadStatus::Completed {
            let (dir, owned) = (temp_root(&d), id.to_string());
            let _ = blocking(move || remove_temp_file(&dir, &owned)).await;
        }
        self.scheduled
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        self.events.state_changed(ChangeScope::Downloads);
        Ok(())
    }

    pub async fn clear_finished(&self) -> Result<usize> {
        let mut ids = self.repo.ids_with_status(DownloadStatus::Completed).await?;
        ids.extend(self.repo.ids_with_status(DownloadStatus::Cancelled).await?);
        for id in &ids {
            self.remove_download(id).await?;
        }
        Ok(ids.len())
    }

    /// Recomputes the SHA-256 of a completed file.
    pub async fn verify_checksum(
        &self,
        id: &str,
        expected: Option<String>,
    ) -> Result<ChecksumResult> {
        let path = self.completed_file(id).await?;
        let expected = match expected.as_deref().map(str::trim).filter(|e| !e.is_empty()) {
            Some(e) => Some(crate::filesystem::checksum::normalize_sha256(e)?),
            None => self.repo.get_download(id).await?.sha256_actual,
        };
        let sha256 = sha256_file(&path).await?;
        Ok(ChecksumResult {
            matches: expected.map(|e| e == sha256),
            sha256,
        })
    }

    pub async fn history(&self) -> Result<Vec<HistoryEntry>> {
        self.repo.history(300).await
    }

    pub async fn clear_history(&self) -> Result<()> {
        self.repo.clear_history().await?;
        self.events.state_changed(ChangeScope::Downloads);
        Ok(())
    }

    pub async fn set_category_folder(
        &self,
        id: &str,
        folder: Option<String>,
    ) -> Result<Vec<Category>> {
        let folder = match folder.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
            Some(f) => {
                let f = f.to_string();
                Some(blocking(move || clean_dir(&f)).await?)
            }
            None => None,
        };
        self.repo.set_category_dir(id, folder.as_deref()).await?;
        self.events.state_changed(ChangeScope::Categories);
        self.repo.categories().await
    }

    pub(crate) async fn current_settings(&self) -> crate::config::AppSettings {
        self.runtime.read().await.settings.clone()
    }

    pub(crate) fn events(&self) -> &dyn crate::events::EventSink {
        self.events.as_ref()
    }

    pub(crate) async fn load_secret(&self, key: &str) -> Result<Option<Zeroizing<String>>> {
        match self.repo.secret(key).await? {
            Some(sealed) => Ok(Some(self.vault().await?.unseal(key, &sealed)?)),
            None => Ok(None),
        }
    }

    pub(crate) async fn store_secret(&self, key: &str, value: &str) -> Result<()> {
        let sealed = self.vault().await?.seal(key, value)?;
        self.repo.save_secret(key, Some(&sealed)).await
    }

    pub(crate) fn browser(&self) -> &crate::browser::BrowserBridge {
        &self.browser
    }

    pub(crate) fn downgrade(&self) -> std::sync::Weak<super::ManagerState> {
        std::sync::Arc::downgrade(&self.0)
    }

    pub(crate) fn from_state(state: std::sync::Arc<super::ManagerState>) -> Self {
        Self(state)
    }
}
