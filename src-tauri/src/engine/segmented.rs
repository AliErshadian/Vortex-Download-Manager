//! Multi-connection transfer that assembles a file in place.

use std::fs::File;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reqwest::header::{self, HeaderMap, HeaderValue};
use reqwest::{Method, Response, StatusCode};
use tokio::sync::watch;
use tokio::task::JoinSet;
use url::Url;

use super::connection::ConnectionGuard;
use super::downloader::{
    CHECKPOINT_INTERVAL, LiveProgress, StopSignal, TransferContext, TransferOutcome, blocking,
    finalize, finalize_with, outcome_of, stopped,
};
use super::segment::{Layout, MIN_SEGMENT_BYTES, Segment};
use crate::database::models::{Download, TransferMetadata};
use crate::events::ChangeScope;
use crate::filesystem::checksum::StreamingHash;
use crate::filesystem::temp::{create_temp_file, remove_temp_file};
use crate::network::headers::validate_range_response;
use crate::network::http::{RemoteMetadata, metadata_from, network_error};
use crate::utils::{Result, VortexError};

const BUFFER: usize = 1024 * 1024;
const FLUSH_INTERVAL: Duration = Duration::from_millis(250);
const SEGMENT_RETRIES: u32 = 8;
const RANGE_STALL: Duration = Duration::from_secs(8);

/// Whether a resource is a candidate for segmentation.
pub fn can_segment(remote: &RemoteMetadata, connections: u32) -> bool {
    connections > 1
        && super::resume::supports_resume(remote)
        && remote
            .total_bytes
            .is_some_and(|t| t >= 2 * MIN_SEGMENT_BYTES && t <= i64::MAX as u64)
}

fn validator(remote: &RemoteMetadata) -> Option<String> {
    remote
        .etag
        .clone()
        .filter(|e| !e.starts_with("W/"))
        .or_else(|| remote.last_modified.clone())
}

fn range_headers(base: &HeaderMap, start: u64, end: u64, validator: &str) -> Result<HeaderMap> {
    let mut headers = base.clone();
    headers.insert(
        header::ACCEPT_ENCODING,
        HeaderValue::from_static("identity"),
    );
    headers.insert(
        header::RANGE,
        HeaderValue::from_str(&format!("bytes={start}-{end}"))
            .map_err(|e| VortexError::System(e.to_string()))?,
    );
    headers.insert(
        header::IF_RANGE,
        HeaderValue::from_str(validator)
            .map_err(|_| VortexError::InvalidRange("unusable validator".into()))?,
    );
    Ok(headers)
}

pub enum SegmentedStart {
    Done(TransferOutcome),
    /// The server would not serve ranges; use a single connection instead.
    Fallback,
}

struct Shared {
    ctx: TransferContext,
    id: String,
    url: Url,
    remote: RemoteMetadata,
    validator: String,
    total: u64,
    file: Arc<File>,
    layout: Arc<Mutex<Layout>>,
    live: Arc<LiveProgress>,
    workers: Mutex<u32>,
    hash: Mutex<Option<StreamingHash>>,
    /// New range requests wait until this instant after a 429 or 503.
    limit_until: Mutex<Instant>,
}

impl Shared {
    fn layout(&self) -> std::sync::MutexGuard<'_, Layout> {
        self.layout.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn workers(&self) -> std::sync::MutexGuard<'_, u32> {
        self.workers.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Retires one worker if another remains.
    fn try_retire(&self) -> bool {
        let mut n = self.workers();
        if *n > 1 {
            *n -= 1;
            true
        } else {
            false
        }
    }

    fn check(&self, response: &Response, start: u64, end: u64) -> Result<()> {
        validate_range_response(
            response.headers(),
            start,
            end,
            self.total,
            self.remote.etag.as_deref(),
            self.remote.last_modified.as_deref(),
        )
    }

    fn note_limit(&self, wait: Duration) {
        let until = Instant::now() + wait;
        let mut slot = self.limit_until.lock().unwrap_or_else(|e| e.into_inner());
        if until > *slot {
            *slot = until;
        }
    }

    async fn wait_for_limit(&self, halt: &mut watch::Receiver<bool>) -> Result<()> {
        loop {
            let until = *self.limit_until.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            if now >= until {
                return Ok(());
            }
            tokio::select! {
                _ = tokio::time::sleep(until - now) => {}
                _ = halted(halt) => {
                    return Err(VortexError::Network("the download was stopped".into()));
                }
            }
        }
    }
}

fn retry_after(response: &Response) -> Duration {
    response
        .headers()
        .get(header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .map(|secs| Duration::from_secs(secs.clamp(1, 10)))
        .unwrap_or(Duration::from_secs(1))
}

/// Runs a segmented transfer. `resume` carries a restored layout and its file.
#[allow(clippy::too_many_arguments)]
pub async fn run_segmented(
    ctx: &TransferContext,
    download: &Download,
    dir: &Path,
    url: &Url,
    remote: RemoteMetadata,
    resume: Option<(Layout, std::path::PathBuf, File)>,
    live: &Arc<LiveProgress>,
    stop: &mut watch::Receiver<StopSignal>,
) -> Result<SegmentedStart> {
    let id = download.id.clone();
    let connections = download.max_connections.clamp(1, 32) as u32;
    let (Some(total), Some(validator)) = (remote.total_bytes, validator(&remote)) else {
        return Ok(SegmentedStart::Fallback);
    };
    let resuming = resume.is_some();
    let (mut layout, existing) = match resume {
        Some((layout, path, file)) => (layout, Some((path, file))),
        None => (Layout::new(total, connections), None),
    };
    layout.validate()?;
    if layout.is_complete() {
        drop(existing);
        live.set_total(Some(total));
        live.set_downloaded(total);
        finalize(ctx, download, dir, total).await?;
        return Ok(SegmentedStart::Done(TransferOutcome::Completed));
    }

    // Confirm range support with the first segment before committing to it.
    let first = layout
        .claim()
        .ok_or_else(|| VortexError::InvalidState("nothing to download".into()))?;
    let slot = tokio::select! {
        slot = ctx.connections.acquire(&id) => slot?,
        signal = stopped(stop) => return Ok(SegmentedStart::Done(outcome_of(signal))),
    };
    let headers = range_headers(&ctx.headers, first.pos, first.end - 1, &validator)?;
    let response = tokio::select! {
        r = ctx.http.send(Method::GET, url, &headers) => r?,
        signal = stopped(stop) => return Ok(SegmentedStart::Done(outcome_of(signal))),
    };
    match response.status() {
        StatusCode::PARTIAL_CONTENT => {}
        StatusCode::OK | StatusCode::RANGE_NOT_SATISFIABLE => {
            if resuming {
                ctx.repo.reset_progress(&id).await?;
            }
            return Ok(SegmentedStart::Fallback);
        }
        other => return Err(VortexError::HttpStatus(other.as_u16())),
    }
    if let Err(err) = validate_range_response(
        response.headers(),
        first.pos,
        first.end - 1,
        total,
        remote.etag.as_deref(),
        remote.last_modified.as_deref(),
    ) {
        if !resuming {
            tracing::info!(%id, %err, "range check failed; using one connection");
            return Ok(SegmentedStart::Fallback);
        }
        ctx.repo.reset_progress(&id).await?;
        return Err(err);
    }
    let confirmed = metadata_from(&response);

    let (temp, file) = match existing {
        Some(pair) => pair,
        None => {
            blocking({
                let (dir, id) = (super::downloader::temp_root(download), id.clone());
                move || {
                    remove_temp_file(&dir, &id)?;
                    create_temp_file(&dir, &id)
                }
            })
            .await?
        }
    };
    let file = Arc::new(
        blocking(move || {
            // Preallocate so every segment can write at its final offset.
            file.set_len(total)?;
            Ok(file)
        })
        .await?,
    );

    ctx.repo
        .begin_segmented(
            &id,
            &TransferMetadata {
                final_url: confirmed.final_url,
                temp_path: temp.to_string_lossy().into_owned(),
                total_bytes: Some(total as i64),
                content_type: confirmed.content_type.or(remote.content_type.clone()),
                etag: remote.etag.clone(),
                last_modified: remote.last_modified.clone(),
                accept_ranges: true,
            },
            &layout.states(),
        )
        .await?;

    let layout = Arc::new(Mutex::new(layout));
    live.set_total(Some(total));
    live.attach_layout(layout.clone());
    live.set_downloaded(
        layout
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .downloaded(),
    );
    ctx.events.state_changed(ChangeScope::Downloads);

    let shared = Arc::new(Shared {
        ctx: ctx.clone(),
        id: id.clone(),
        url: url.clone(),
        remote,
        validator,
        total,
        file,
        layout,
        live: live.clone(),
        workers: Mutex::new(0),
        hash: Mutex::new(Some(StreamingHash::start(temp.clone()))),
        limit_until: Mutex::new(Instant::now()),
    });

    let (halt_tx, halt_rx) = watch::channel(false);
    let mut workers = JoinSet::new();
    spawn_worker(
        &mut workers,
        &shared,
        &halt_rx,
        Some((first, response, slot)),
    );
    for _ in 1..connections {
        spawn_worker(&mut workers, &shared, &halt_rx, None);
    }

    let mut ticker = tokio::time::interval(CHECKPOINT_INTERVAL);
    ticker.tick().await;
    let mut failure: Option<VortexError> = None;
    let mut signal: Option<StopSignal> = None;
    loop {
        if workers.is_empty() {
            if signal.is_none() && failure.is_none() && !shared.layout().is_complete() {
                spawn_worker(&mut workers, &shared, &halt_rx, None);
            } else {
                break;
            }
        }
        tokio::select! {
            joined = workers.join_next() => {
                let result = match joined {
                    Some(Ok(r)) => r,
                    Some(Err(e)) => Err(VortexError::System(e.to_string())),
                    None => break,
                };
                if let Err(err) = result {
                    failure.get_or_insert(err);
                    halt_tx.send_replace(true);
                }
            }
            s = stopped(stop), if signal.is_none() => {
                signal = Some(s);
                halt_tx.send_replace(true);
            }
            _ = ticker.tick(), if signal.is_none() && failure.is_none() => {
                if let Err(err) = checkpoint(&shared).await {
                    failure = Some(err);
                    halt_tx.send_replace(true);
                }
            }
        }
    }

    let hash = shared
        .hash
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
        .expect("hash");
    if signal.is_some() || failure.is_some() {
        hash.stop().await;
        return finish_stopped(&shared, &id, signal, failure).await;
    }
    hash.advance(total);
    checkpoint(&shared).await?;
    let digest = hash.finish(total).await?;
    // Verify assembly before the file is moved into place.
    {
        let layout = shared.layout();
        layout.validate()?;
        if !layout.is_complete() || layout.downloaded() != total {
            return Err(VortexError::InvalidState(
                "download assembly is incomplete".into(),
            ));
        }
    }
    let file = shared.file.clone();
    let len = blocking(move || Ok(file.metadata()?.len())).await?;
    if len != total {
        return Err(VortexError::InvalidState(
            "assembled file has the wrong size".into(),
        ));
    }
    drop(shared);
    finalize_with(ctx, download, dir, total, Some(digest)).await?;
    Ok(SegmentedStart::Done(TransferOutcome::Completed))
}

async fn finish_stopped(
    shared: &Shared,
    id: &str,
    signal: Option<StopSignal>,
    failure: Option<VortexError>,
) -> Result<SegmentedStart> {
    let ctx = &shared.ctx;
    let id = id.to_string();
    if signal == Some(StopSignal::Cancel) {
        return Ok(SegmentedStart::Done(TransferOutcome::Cancelled));
    }
    if let Some(err) = failure {
        if matches!(err, VortexError::InvalidRange(_)) {
            ctx.repo.reset_progress(&id).await?;
        } else if !matches!(err, VortexError::Io(_)) {
            let _ = checkpoint(shared).await;
        }
        return Err(err);
    }
    checkpoint(shared).await?;
    Ok(SegmentedStart::Done(outcome_of(
        signal.unwrap_or(StopSignal::Pause),
    )))
}

async fn checkpoint(shared: &Shared) -> Result<()> {
    // Snapshot flushed offsets first, then sync, so everything recorded is durable.
    let states = shared.layout().states();
    let file = shared.file.clone();
    blocking(move || Ok(file.sync_data()?)).await?;
    shared.ctx.repo.checkpoint_layout(&shared.id, &states).await
}

type Primed = (Segment, Response, ConnectionGuard);

fn spawn_worker(
    set: &mut JoinSet<Result<()>>,
    shared: &Arc<Shared>,
    halt: &watch::Receiver<bool>,
    primed: Option<Primed>,
) {
    *shared.workers() += 1;
    let shared = shared.clone();
    let mut halt = halt.clone();
    set.spawn(async move {
        match worker(&shared, &mut halt, primed).await {
            Ok(true) => Ok(()),
            Ok(false) => {
                *shared.workers() -= 1;
                Ok(())
            }
            Err(err) => {
                *shared.workers() -= 1;
                Err(err)
            }
        }
    });
}

async fn halted(halt: &mut watch::Receiver<bool>) {
    let _ = halt.wait_for(|h| *h).await;
}

/// Returns `true` when the worker retired early.
async fn worker(
    shared: &Shared,
    halt: &mut watch::Receiver<bool>,
    mut primed: Option<Primed>,
) -> Result<bool> {
    loop {
        if *halt.borrow() && primed.is_none() {
            return Ok(false);
        }
        let (seg, opened) = match primed.take() {
            Some((seg, response, slot)) => (seg, Some((response, slot))),
            None => match shared.layout().claim() {
                Some(seg) => (seg, None),
                None => return Ok(false),
            },
        };
        let result = fetch_segment(shared, halt, seg, opened).await;
        shared.layout().release(seg.id);
        shared.live.set_downloaded(shared.layout().downloaded());
        match result? {
            SegmentEnd::Finished => continue,
            SegmentEnd::Halted => return Ok(false),
            SegmentEnd::Retire => return Ok(true),
        }
    }
}

enum SegmentEnd {
    Finished,
    Halted,
    /// The server is limiting connections; let the other workers continue.
    Retire,
}

async fn fetch_segment(
    shared: &Shared,
    halt: &mut watch::Receiver<bool>,
    seg: Segment,
    mut opened: Option<(Response, ConnectionGuard)>,
) -> Result<SegmentEnd> {
    let mut attempt = 0u32;
    loop {
        if *halt.borrow() && opened.is_none() {
            return Ok(SegmentEnd::Halted);
        }
        // Another worker may have split this segment while we were retrying.
        let (start, end) = {
            let layout = shared.layout();
            match layout.get(seg.id) {
                Some(live) if !live.is_done() => (live.pos, live.end - 1),
                _ => return Ok(SegmentEnd::Finished),
            }
        };
        match fetch_once(shared, halt, seg.id, start, end, opened.take()).await {
            Ok(end) => return Ok(end),
            Err(err)
                if attempt < SEGMENT_RETRIES
                    && super::retry::RetryPolicy::is_retryable(&err)
                    && !*halt.borrow() =>
            {
                attempt += 1;
                tracing::debug!(
                    id = %shared.id,
                    attempt,
                    error = %err,
                    "retrying a segment"
                );
                if shared.wait_for_limit(halt).await.is_err() {
                    return Ok(SegmentEnd::Halted);
                }
            }
            Err(err) => return Err(err),
        }
    }
}

async fn fetch_once(
    shared: &Shared,
    halt: &mut watch::Receiver<bool>,
    seg_id: u32,
    start: u64,
    end: u64,
    opened: Option<(Response, ConnectionGuard)>,
) -> Result<SegmentEnd> {
    let (mut response, _slot) = match opened {
        Some(pair) => pair,
        None => {
            if shared.wait_for_limit(halt).await.is_err() {
                return Ok(SegmentEnd::Halted);
            }
            let slot = tokio::select! {
                slot = shared.ctx.connections.acquire(&shared.id) => slot?,
                _ = halted(halt) => return Ok(SegmentEnd::Halted),
            };
            let headers = range_headers(&shared.ctx.headers, start, end, &shared.validator)?;
            let response = tokio::select! {
                r = tokio::time::timeout(
                    RANGE_STALL,
                    shared.ctx.http.send(Method::GET, &shared.url, &headers),
                ) => match r {
                    Ok(result) => result?,
                    Err(_) => {
                        return Err(VortexError::Network(
                            "the connection stalled before the segment started".into(),
                        ));
                    }
                },
                _ = halted(halt) => return Ok(SegmentEnd::Halted),
            };
            match response.status() {
                StatusCode::PARTIAL_CONTENT => shared.check(&response, start, end)?,
                status @ (StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE) => {
                    let wait = retry_after(&response);
                    shared.note_limit(wait);
                    if shared.try_retire() {
                        tracing::debug!(id = %shared.id, "server limited connections; retiring a worker");
                        return Ok(SegmentEnd::Retire);
                    }
                    return Err(VortexError::HttpStatus(status.as_u16()));
                }
                StatusCode::OK => {
                    return Err(VortexError::InvalidRange(
                        "the server stopped serving ranges or the file changed".into(),
                    ));
                }
                other => return Err(VortexError::HttpStatus(other.as_u16())),
            }
            (response, slot)
        }
    };

    let mut writer = SegmentWriter::new(shared, seg_id, start);
    let mut received = 0u64;
    let expected = end - start + 1;
    let outcome = 'outer: loop {
        let chunk = tokio::select! {
            biased;
            _ = halted(halt) => break Ok(SegmentEnd::Halted),
            chunk = tokio::time::timeout(RANGE_STALL, response.chunk()) => chunk,
        };
        let chunk = match chunk {
            Ok(Ok(Some(chunk))) => chunk,
            Ok(Ok(None)) => {
                break if received == expected {
                    Ok(SegmentEnd::Finished)
                } else {
                    Err(VortexError::Network(
                        "the connection closed before the segment finished".into(),
                    ))
                };
            }
            Ok(Err(err)) => break Err(network_error(err)),
            Err(_) => {
                break Err(VortexError::Network(
                    "the connection stalled before the segment finished".into(),
                ));
            }
        };
        received += chunk.len() as u64;
        if received > expected {
            break Err(VortexError::InvalidRange(
                "the server sent more data than requested".into(),
            ));
        }
        let mut rest = &chunk[..];
        while !rest.is_empty() {
            let slice = rest.len().min(shared.ctx.speed.slice_len());
            tokio::select! {
                _ = shared.ctx.speed.throttle(slice as u64) => {}
                _ = halted(halt) => break 'outer Ok(SegmentEnd::Halted),
            }
            let (accepted, done) = {
                let mut layout = shared.layout();
                let n = layout.advance(seg_id, slice as u64);
                shared.live.set_downloaded(layout.downloaded());
                (n, layout.get(seg_id).is_none_or(|s| s.is_done()))
            };
            writer.push(&rest[..accepted as usize]).await?;
            shared.ctx.speed.record(&shared.id, accepted);
            if done {
                break 'outer Ok(SegmentEnd::Finished);
            }
            rest = &rest[slice..];
        }
    };
    writer.flush().await?;
    outcome
}

/// Buffers a segment's bytes and writes them at their offset in the file.
struct SegmentWriter<'a> {
    shared: &'a Shared,
    id: u32,
    offset: u64,
    buf: Vec<u8>,
    last_flush: Instant,
}

impl<'a> SegmentWriter<'a> {
    fn new(shared: &'a Shared, id: u32, offset: u64) -> Self {
        Self {
            shared,
            id,
            offset,
            buf: Vec::with_capacity(BUFFER),
            last_flush: Instant::now(),
        }
    }

    async fn push(&mut self, data: &[u8]) -> Result<()> {
        self.buf.extend_from_slice(data);
        if self.buf.len() >= BUFFER || self.last_flush.elapsed() >= FLUSH_INTERVAL {
            self.flush().await?;
        }
        Ok(())
    }

    async fn flush(&mut self) -> Result<()> {
        self.last_flush = Instant::now();
        if self.buf.is_empty() {
            return Ok(());
        }
        let buf = std::mem::take(&mut self.buf);
        let file = self.shared.file.clone();
        let offset = self.offset;
        let mut buf = blocking(move || {
            write_all_at(&file, &buf, offset)?;
            Ok(buf)
        })
        .await?;
        self.offset += buf.len() as u64;
        buf.clear();
        self.buf = buf;
        let prefix = {
            let mut layout = self.shared.layout();
            layout.mark_flushed(self.id, self.offset);
            layout.flushed_prefix()
        };
        if let Some(hash) = self
            .shared
            .hash
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            hash.advance(prefix);
        }
        Ok(())
    }
}

#[cfg(unix)]
fn write_all_at(file: &File, data: &[u8], offset: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(file, data, offset)
}

#[cfg(windows)]
fn write_all_at(file: &File, mut data: &[u8], mut offset: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !data.is_empty() {
        match file.seek_write(data, offset) {
            Ok(0) => return Err(std::io::ErrorKind::WriteZero.into()),
            Ok(n) => {
                data = &data[n..];
                offset += n as u64;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
