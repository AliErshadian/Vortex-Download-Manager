use crate::database::Repository;
use crate::database::models::{Download, DownloadSegment};
use crate::network::http::RemoteMetadata;
use crate::utils::Result;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResumeDecision {
    Resume { if_range: String },
    Restart(&'static str),
}

/// Decides whether a partially downloaded file can safely continue.
pub fn decide_resume(stored: &Download, remote: &RemoteMetadata) -> ResumeDecision {
    if !remote.accept_ranges {
        return ResumeDecision::Restart("server does not support ranges");
    }
    let stored_total = stored.total_bytes.and_then(|t| u64::try_from(t).ok());
    if stored_total.is_none() || stored_total != remote.total_bytes {
        return ResumeDecision::Restart("file size changed");
    }
    if let Some(etag) = stored.etag.as_deref().filter(|e| !e.starts_with("W/")) {
        return if remote.etag.as_deref() == Some(etag) {
            ResumeDecision::Resume {
                if_range: etag.to_string(),
            }
        } else {
            ResumeDecision::Restart("ETag changed")
        };
    }
    if let Some(modified) = stored.last_modified.as_deref() {
        return if remote.last_modified.as_deref() == Some(modified) {
            ResumeDecision::Resume {
                if_range: modified.to_string(),
            }
        } else {
            ResumeDecision::Restart("Last-Modified changed")
        };
    }
    ResumeDecision::Restart("server provides no validator")
}

/// Whether remote metadata allows resuming later.
pub fn supports_resume(remote: &RemoteMetadata) -> bool {
    remote.accept_ranges
        && remote.total_bytes.is_some()
        && (remote.etag.as_deref().is_some_and(|e| !e.starts_with("W/"))
            || remote.last_modified.is_some())
}

/// Remaining byte ranges from persisted segment offsets.
pub fn remaining_ranges(segments: &[DownloadSegment]) -> Vec<(i64, u64, u64)> {
    segments
        .iter()
        .filter_map(|s| {
            let next = s.start_byte + s.downloaded_bytes;
            (next <= s.end_byte).then_some((s.segment_index, next as u64, s.end_byte as u64))
        })
        .collect()
}

/// Recovers downloads left running by a crash or forced shutdown.
pub async fn recover_after_restart(repo: &Repository) -> Result<usize> {
    let recovered = repo.recover_interrupted().await?;
    if !recovered.is_empty() {
        tracing::info!(count = recovered.len(), "paused interrupted downloads");
    }
    Ok(recovered.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::models::SegmentStatus;

    #[test]
    fn computes_remaining_ranges() {
        let seg = |i, start, end, done| DownloadSegment {
            id: i,
            download_id: "d".into(),
            segment_index: i,
            start_byte: start,
            end_byte: end,
            downloaded_bytes: done,
            status: SegmentStatus::Pending,
            updated_at: 0,
        };
        let out = remaining_ranges(&[seg(0, 0, 9, 10), seg(1, 10, 19, 4)]);
        assert_eq!(out, vec![(1, 14, 19)]);
    }
}
