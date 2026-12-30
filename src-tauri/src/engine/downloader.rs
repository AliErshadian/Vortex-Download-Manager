use std::collections::BTreeMap;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use reqwest::header::{self, HeaderMap, HeaderValue};
use reqwest::{Method, Response, StatusCode};
use serde::Serialize;
use tokio::io::{AsyncSeekExt, AsyncWriteExt, BufWriter};
use tokio::sync::{Mutex, watch};

use super::connection::ConnectionPool;
use super::resume::{ResumeDecision, decide_resume, supports_resume};
use super::retry::RetryPolicy;
use super::segment::{ByteRange, Layout, SegmentView, plan_segments};
use super::segmented::{SegmentedStart, can_segment, run_segmented};
use super::speed::SpeedTracker;
use crate::database::Repository;
use crate::database::models::{Category, Download, TransferMetadata};
use crate::events::{ChangeScope, EventSink};
use crate::filesystem::checksum::{StreamingHash, sha256_file};
use crate::filesystem::filename::extension;
use crate::filesystem::filetype::{sniff_file, with_mime_extension};
use crate::filesystem::paths::{unique_filename, validate_download_dir};
use crate::filesystem::temp::{create_temp_file, finalize_from, open_temp_file, remove_temp_file};
use crate::network::headers::{build_headers, validate_range_response};
use crate::network::http::{HttpClient, RemoteMetadata, metadata_from, network_error};
use crate::security::url_policy::validate_download_url;
use crate::utils::{Result, VortexError};

/// Everything needed to start a transfer.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferPlan {
    pub url: String,
    pub remote: RemoteMetadata,
    pub filename: String,
    pub save_dir: String,
    pub category_id: Option<String>,
    pub resumable: bool,
    pub segments: Vec<ByteRange>,
    /// Filename of an existing download of the same URL.
    pub duplicate_of: Option<String>,
}

/// Prepares transfers by validating the URL and inspecting the remote file.
pub struct Downloader<'a> {
    pub http: &'a HttpClient,
    pub connections: &'a ConnectionPool,
    pub retry: RetryPolicy,
    pub max_segments: u32,
    pub category_folders: bool,
}

impl Downloader<'_> {
    pub async fn plan(
        &self,
        raw_url: &str,
        headers: &BTreeMap<String, String>,
        save_dir: &Path,
        categories: &[Category],
    ) -> Result<TransferPlan> {
        let url = validate_download_url(raw_url)?;
        let headers = build_headers(headers)?;
        let mut remote = {
            let _slot = self.connections.acquire("probe").await?;
            self.retry.run(|| self.http.probe(&url, &headers)).await?
        };
        remote.filename = with_mime_extension(&remote.filename, remote.content_type.as_deref());
        let category = categorize(&remote.filename, categories);
        let dir = category
            .filter(|_| self.category_folders)
            .and_then(|c| c.save_dir.as_deref())
            .map(Path::new)
            .unwrap_or(save_dir);
        let filename = unique_filename(dir, &remote.filename)?;
        let segmentable = can_segment(&remote, self.max_segments);
        let segments = remote
            .total_bytes
            .map(|total| plan_segments(total, self.max_segments, segmentable))
            .unwrap_or_default();
        Ok(TransferPlan {
            url: url.to_string(),
            filename,
            save_dir: dir.to_string_lossy().into_owned(),
            category_id: category.map(|c| c.id.clone()),
            resumable: supports_resume(&remote),
            segments,
            remote,
            duplicate_of: None,
        })
    }
}

/// Picks a category by extension; user categories take precedence.
pub fn categorize<'c>(filename: &str, categories: &'c [Category]) -> Option<&'c Category> {
    let ext = extension(filename)?;
    let matches = |c: &&Category| c.extensions.contains(&ext);
    categories
        .iter()
        .filter(|c| !c.is_builtin)
        .find(matches)
        .or_else(|| categories.iter().find(matches))
}

const WRITE_BUFFER: usize = 1024 * 1024;
pub const CHECKPOINT_INTERVAL: Duration = Duration::from_secs(1);
const UNKNOWN: u64 = u64::MAX;

/// Why a running transfer should stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopSignal {
    Run,
    Pause,
    Cancel,
}

/// In-memory progress of a running transfer, read by the UI layer.
#[derive(Debug)]
pub struct LiveProgress {
    downloaded: AtomicU64,
    total: AtomicU64,
    layout: std::sync::Mutex<Option<Arc<std::sync::Mutex<Layout>>>>,
}

impl LiveProgress {
    pub fn new(downloaded: u64, total: Option<u64>) -> Self {
        let live = Self {
            downloaded: AtomicU64::new(downloaded),
            total: AtomicU64::new(UNKNOWN),
            layout: std::sync::Mutex::new(None),
        };
        live.set_total(total);
        live
    }

    pub fn downloaded(&self) -> u64 {
        self.downloaded.load(Ordering::Relaxed)
    }

    pub fn total(&self) -> Option<u64> {
        Some(self.total.load(Ordering::Relaxed)).filter(|t| *t != UNKNOWN)
    }

    pub fn segments(&self) -> Vec<SegmentView> {
        let layout = self
            .layout
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        layout
            .map(|l| l.lock().unwrap_or_else(|e| e.into_inner()).views())
            .unwrap_or_default()
    }

    /// Resets live state before another attempt.
    pub(super) fn reset(&self, downloaded: u64, total: Option<u64>) {
        *self.layout.lock().unwrap_or_else(|e| e.into_inner()) = None;
        self.set_downloaded(downloaded);
        self.set_total(total);
    }

    pub(super) fn attach_layout(&self, layout: Arc<std::sync::Mutex<Layout>>) {
        *self.layout.lock().unwrap_or_else(|e| e.into_inner()) = Some(layout);
    }

    pub(super) fn set_downloaded(&self, value: u64) {
        self.downloaded.store(value, Ordering::Relaxed);
    }

    pub(super) fn set_total(&self, value: Option<u64>) {
        self.total
            .store(value.unwrap_or(UNKNOWN), Ordering::Relaxed);
    }
}

/// Shared services a transfer task needs.
#[derive(Clone)]
pub struct TransferContext {
    pub repo: Repository,
    pub http: HttpClient,
    pub connections: ConnectionPool,
    pub speed: Arc<SpeedTracker>,
    pub events: Arc<dyn EventSink>,
    /// Serializes choosing and writing final filenames.
    pub finalize_lock: Arc<Mutex<()>>,
    /// Extra request headers, including credentials.
    pub headers: HeaderMap,
}

/// Folder holding a download's temporary file.
pub fn temp_root(download: &Download) -> PathBuf {
    PathBuf::from(download.temp_dir.as_deref().unwrap_or(&download.save_dir))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferOutcome {
    Completed,
    Paused,
    Cancelled,
}

/// Runs one single-connection transfer until it finishes or is stopped.
pub async fn run_transfer(
    ctx: &TransferContext,
    download: Download,
    live: &Arc<LiveProgress>,
    mut stop: watch::Receiver<StopSignal>,
) -> Result<TransferOutcome> {
    let id = download.id.clone();
    let dir = blocking({
        let dir = PathBuf::from(&download.save_dir);
        move || validate_download_dir(&dir)
    })
    .await?;
    let url = validate_download_url(&download.url)?;

    // Reuse a partial file only when the stored metadata allows resuming.
    let stored = download.downloaded_bytes.max(0) as u64;
    let stored_total = download.total_bytes.map(|t| t.max(0) as u64);
    let tmp = if download.temp_dir.is_some() {
        let t = temp_root(&download);
        blocking(move || validate_download_dir(&t)).await?
    } else {
        dir.clone()
    };
    let existing = blocking({
        let (tmp, id) = (tmp.clone(), id.clone());
        move || open_temp_file(&tmp, &id)
    })
    .await?;
    let remote = stored_metadata(&download);
    let connections = download.max_connections.clamp(1, 32) as u32;
    let stored_segments = ctx.repo.segments(&id).await?;
    let mut existing = existing;

    if let (Some(total), true) = (stored_total, can_segment(&remote, connections)) {
        let resume = match existing.take() {
            Some((path, file)) if stored > 0 => {
                let len = file.metadata()?.len();
                match Layout::restore(total, &stored_segments) {
                    Ok(layout)
                        if layout.downloaded() == stored
                            && layout.segments().iter().all(|s| s.pos <= len) =>
                    {
                        Some((layout, path, file))
                    }
                    _ => {
                        tracing::warn!(%id, "discarding inconsistent partial download");
                        None
                    }
                }
            }
            _ => None,
        };
        match run_segmented(
            ctx,
            &download,
            &dir,
            &url,
            remote.clone(),
            resume,
            live,
            &mut stop,
        )
        .await?
        {
            SegmentedStart::Done(outcome) => return Ok(outcome),
            SegmentedStart::Fallback => {
                tracing::info!(%id, "server declined range requests; using one connection");
            }
        }
    } else if stored_segments.len() > 1 && stored > 0 {
        // A segmented partial file cannot continue as a single stream.
        existing = None;
        ctx.repo.reset_progress(&id).await?;
    }

    let mut offset = 0;
    let mut validator = None;
    let mut partial = None;
    if let Some((path, file)) = existing {
        let len = file.metadata()?.len();
        let candidate = stored.min(len);
        if candidate > 0
            && let ResumeDecision::Resume { if_range } = decide_resume(&download, &remote)
        {
            offset = candidate;
            validator = Some(if_range);
            partial = Some((path, file));
        }
    }

    if offset > 0 && stored_total == Some(offset) {
        drop(partial);
        live.set_downloaded(offset);
        live.set_total(stored_total);
        finalize(ctx, &download, &dir, offset).await?;
        return Ok(TransferOutcome::Completed);
    }

    let slot = tokio::select! {
        slot = ctx.connections.acquire(&id) => slot?,
        signal = stopped(&mut stop) => return Ok(outcome_of(signal)),
    };

    let mut headers = ctx.headers.clone();
    headers.insert(
        header::ACCEPT_ENCODING,
        HeaderValue::from_static("identity"),
    );
    if let Some(validator) = &validator {
        headers.insert(
            header::RANGE,
            HeaderValue::from_str(&format!("bytes={offset}-"))
                .map_err(|e| VortexError::System(e.to_string()))?,
        );
        if let Ok(value) = HeaderValue::from_str(validator) {
            headers.insert(header::IF_RANGE, value);
        }
    }

    let mut response = tokio::select! {
        r = ctx.http.send(Method::GET, &url, &headers) => r?,
        signal = stopped(&mut stop) => return Ok(outcome_of(signal)),
    };

    if offset > 0 && response.status() == StatusCode::RANGE_NOT_SATISFIABLE {
        // The stored offset no longer fits the resource; start over.
        headers.remove(header::RANGE);
        headers.remove(header::IF_RANGE);
        offset = 0;
        partial = None;
        response = tokio::select! {
            r = ctx.http.send(Method::GET, &url, &headers) => r?,
            signal = stopped(&mut stop) => return Ok(outcome_of(signal)),
        };
    }

    let status = response.status();
    if let Some(encoding) = response.headers().get(header::CONTENT_ENCODING)
        && !encoding.as_bytes().eq_ignore_ascii_case(b"identity")
    {
        return Err(VortexError::Network(
            "the server sent an encoded response that cannot be stored as-is".into(),
        ));
    }
    let mut remote = metadata_from(&response);
    let total = match status {
        StatusCode::OK => {
            offset = 0;
            partial = None;
            remote.total_bytes
        }
        StatusCode::PARTIAL_CONTENT if offset > 0 => {
            let total = match validate_partial(&response, &download, offset) {
                Ok(total) => total,
                Err(err) => {
                    ctx.repo.checkpoint_stream(&id, 0).await?;
                    return Err(err);
                }
            };
            remote.etag = remote.etag.or_else(|| download.etag.clone());
            remote.last_modified = remote
                .last_modified
                .or_else(|| download.last_modified.clone());
            Some(total)
        }
        other => return Err(VortexError::HttpStatus(other.as_u16())),
    };
    if total.is_some_and(|t| t > i64::MAX as u64) {
        return Err(VortexError::Network("the file is too large".into()));
    }

    if status == StatusCode::OK && !response.headers().contains_key(header::ACCEPT_RANGES) {
        remote.accept_ranges = download.accept_ranges;
    }

    let (temp, file) = match partial {
        Some(existing) => existing,
        None => {
            blocking({
                let (dir, id) = (tmp.clone(), id.clone());
                move || {
                    remove_temp_file(&dir, &id)?;
                    create_temp_file(&dir, &id)
                }
            })
            .await?
        }
    };
    let mut file = tokio::fs::File::from_std(file);
    file.set_len(offset).await?;
    file.seek(SeekFrom::Start(offset)).await?;
    let mut writer = BufWriter::with_capacity(WRITE_BUFFER, file);

    ctx.repo
        .begin_transfer(
            &id,
            &TransferMetadata {
                final_url: remote.final_url.clone(),
                temp_path: temp.to_string_lossy().into_owned(),
                total_bytes: total.map(|t| t as i64),
                content_type: remote.content_type.clone(),
                etag: remote.etag.clone(),
                last_modified: remote.last_modified.clone(),
                accept_ranges: remote.accept_ranges,
            },
            offset as i64,
        )
        .await?;
    live.set_total(total);
    live.set_downloaded(offset);
    ctx.events.state_changed(ChangeScope::Downloads);

    let mut written = offset;
    let mut last_checkpoint = Instant::now();
    let hash = StreamingHash::start(temp.clone());
    hash.advance(offset);
    let mut hashed_to = offset;
    let result: Result<Option<StopSignal>> = async {
        loop {
            let chunk = tokio::select! {
                biased;
                signal = stopped(&mut stop) => return Ok(Some(signal)),
                chunk = response.chunk() => chunk.map_err(network_error)?,
            };
            let Some(chunk) = chunk else { return Ok(None) };
            let len = chunk.len() as u64;
            if total.is_some_and(|t| written + len > t) {
                return Err(VortexError::Network(
                    "the server sent more data than expected".into(),
                ));
            }
            let mut rest = &chunk[..];
            while !rest.is_empty() {
                let (slice, tail) = rest.split_at(rest.len().min(ctx.speed.slice_len()));
                rest = tail;
                let n = slice.len() as u64;
                tokio::select! {
                    _ = ctx.speed.throttle(n) => {}
                    signal = stopped(&mut stop) => return Ok(Some(signal)),
                }
                writer.write_all(slice).await?;
                written += n;
                live.set_downloaded(written);
                ctx.speed.record(&id, n);
                if written - hashed_to >= 1024 * 1024 {
                    writer.flush().await?;
                    hash.advance(written);
                    hashed_to = written;
                }
                if last_checkpoint.elapsed() >= CHECKPOINT_INTERVAL {
                    checkpoint(ctx, &id, &mut writer, written).await?;
                    last_checkpoint = Instant::now();
                }
            }
        }
    }
    .await;
    drop(response);
    drop(slot);

    let outcome = match result {
        Ok(None) if total.is_none_or(|t| written == t) => {
            writer.flush().await?;
            hash.advance(written);
            checkpoint(ctx, &id, &mut writer, written).await?;
            drop(writer);
            let digest = hash.finish(written).await?;
            finalize_with(ctx, &download, &dir, written, Some(digest)).await?;
            return Ok(TransferOutcome::Completed);
        }
        other => other,
    };
    hash.stop().await;
    match outcome {
        Ok(Some(StopSignal::Cancel)) => Ok(TransferOutcome::Cancelled),
        Ok(Some(_)) => {
            checkpoint(ctx, &id, &mut writer, written).await?;
            Ok(TransferOutcome::Paused)
        }
        Err(err) => {
            if !matches!(err, VortexError::Io(_)) {
                let _ = checkpoint(ctx, &id, &mut writer, written).await;
            }
            Err(err)
        }
        Ok(None) => {
            checkpoint(ctx, &id, &mut writer, written).await?;
            Err(VortexError::Network(
                "the connection closed before the download finished".into(),
            ))
        }
    }
}

fn stored_metadata(d: &Download) -> RemoteMetadata {
    RemoteMetadata {
        final_url: d.final_url.clone().unwrap_or_else(|| d.url.clone()),
        filename: d.filename.clone(),
        total_bytes: d.total_bytes.map(|t| t.max(0) as u64),
        content_type: d.content_type.clone(),
        etag: d.etag.clone(),
        last_modified: d.last_modified.clone(),
        accept_ranges: d.accept_ranges,
    }
}

/// Checks that a 206 response continues exactly where the partial file ends.
fn validate_partial(response: &Response, stored: &Download, offset: u64) -> Result<u64> {
    let total = stored
        .total_bytes
        .and_then(|t| u64::try_from(t).ok())
        .filter(|t| *t > offset)
        .ok_or_else(|| VortexError::InvalidRange("unknown total size".into()))?;
    validate_range_response(
        response.headers(),
        offset,
        total - 1,
        total,
        stored.etag.as_deref(),
        stored.last_modified.as_deref(),
    )?;
    Ok(total)
}

/// Flushes data to disk before recording the offset, so the database never
/// claims bytes that are not durable.
async fn checkpoint(
    ctx: &TransferContext,
    id: &str,
    writer: &mut BufWriter<tokio::fs::File>,
    written: u64,
) -> Result<()> {
    writer.flush().await?;
    writer.get_ref().sync_data().await?;
    ctx.repo.checkpoint_stream(id, written as i64).await
}

pub(super) async fn finalize(
    ctx: &TransferContext,
    download: &Download,
    dir: &Path,
    bytes: u64,
) -> Result<()> {
    finalize_with(ctx, download, dir, bytes, None).await
}

pub(super) async fn finalize_with(
    ctx: &TransferContext,
    download: &Download,
    dir: &Path,
    bytes: u64,
    digest: Option<String>,
) -> Result<()> {
    let tmp = temp_root(download);
    let temp = crate::filesystem::temp::temp_path(&tmp, &download.id)?;
    let digest = match digest {
        Some(d) => d,
        None => sha256_file(&temp).await?,
    };
    if let Some(expected) = &download.sha256_expected
        && *expected != digest
    {
        // A corrupt file cannot be resumed; the next attempt starts over.
        ctx.repo.reset_progress(&download.id).await?;
        return Err(VortexError::InvalidState(
            "SHA-256 checksum mismatch".into(),
        ));
    }
    let detected = blocking({
        let temp = temp.clone();
        move || Ok(sniff_file(&temp))
    })
    .await?;
    let mut wanted = download.filename.clone();
    if let Some(kind) = detected {
        let categories = ctx.repo.categories().await?;
        let category = categorize(&format!("file.{kind}"), &categories).map(|c| c.id.clone());
        ctx.repo
            .set_detected_type(&download.id, kind, category.as_deref())
            .await?;
        if extension(&wanted).is_none() {
            wanted = format!("{wanted}.{kind}");
        }
    }
    let _guard = ctx.finalize_lock.lock().await;
    let filename = blocking({
        let (dir, id, name) = (dir.to_path_buf(), download.id.clone(), wanted);
        move || {
            let name = unique_filename(&dir, &name)?;
            finalize_from(&tmp, &dir, &id, &name)?;
            Ok(name)
        }
    })
    .await?;
    ctx.repo
        .complete_download(&download.id, &filename, bytes as i64, &digest)
        .await?;
    Ok(())
}

pub(super) async fn stopped(stop: &mut watch::Receiver<StopSignal>) -> StopSignal {
    match stop.wait_for(|s| *s != StopSignal::Run).await {
        Ok(signal) => *signal,
        Err(_) => StopSignal::Pause,
    }
}

pub(super) fn outcome_of(signal: StopSignal) -> TransferOutcome {
    match signal {
        StopSignal::Cancel => TransferOutcome::Cancelled,
        _ => TransferOutcome::Paused,
    }
}

pub async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| VortexError::System(e.to_string()))?
}
