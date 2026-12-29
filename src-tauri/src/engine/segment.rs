use serde::Serialize;

use crate::database::models::{DownloadSegment, SegmentState};
use crate::utils::{Result, VortexError};

/// Segments smaller than this are not worth a separate connection.
pub const MIN_SEGMENT_BYTES: u64 = 1024 * 1024;

/// Inclusive byte range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ByteRange {
    pub start: u64,
    pub end: u64,
}

impl ByteRange {
    pub fn size(&self) -> u64 {
        self.end - self.start + 1
    }

    pub fn header_value(&self) -> String {
        format!("bytes={}-{}", self.start, self.end)
    }
}

/// Splits `total` bytes into contiguous ranges.
pub fn plan_segments(total: u64, max_segments: u32, accept_ranges: bool) -> Vec<ByteRange> {
    if total == 0 {
        return Vec::new();
    }
    let count = if accept_ranges {
        (total / MIN_SEGMENT_BYTES).clamp(1, u64::from(max_segments.max(1)))
    } else {
        1
    };
    let size = total / count;
    let extra = total % count;
    let mut start = 0;
    (0..count)
        .map(|i| {
            let len = size + u64::from(i < extra);
            let range = ByteRange {
                start,
                end: start + len - 1,
            };
            start += len;
            range
        })
        .collect()
}

/// One contiguous piece of the file. Bytes in `[start, pos)` are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    pub id: u32,
    pub start: u64,
    /// Exclusive end.
    pub end: u64,
    pub pos: u64,
    /// Bytes before this offset have been handed to the operating system.
    pub flushed: u64,
    pub owned: bool,
}

impl Segment {
    pub fn remaining(&self) -> u64 {
        self.end - self.pos
    }

    pub fn is_done(&self) -> bool {
        self.pos == self.end
    }
}

/// Segment progress shown in the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SegmentView {
    pub start: u64,
    pub end: u64,
    pub downloaded: u64,
    pub active: bool,
}

/// The full, non-overlapping partition of a file into segments.
#[derive(Debug, Clone)]
pub struct Layout {
    total: u64,
    segments: Vec<Segment>,
    next_id: u32,
}

impl Layout {
    pub fn new(total: u64, connections: u32) -> Self {
        let mut layout = Self {
            total,
            segments: Vec::new(),
            next_id: 0,
        };
        for r in plan_segments(total, connections, true) {
            layout.push(r.start, r.end + 1, r.start);
        }
        layout
    }

    /// Rebuilds a layout from persisted segments, rejecting gaps or overlaps.
    pub fn restore(total: u64, stored: &[DownloadSegment]) -> Result<Self> {
        let mut layout = Self {
            total,
            segments: Vec::new(),
            next_id: 0,
        };
        let mut rows: Vec<&DownloadSegment> = stored.iter().collect();
        rows.sort_by_key(|s| s.start_byte);
        for s in rows {
            let start = u64::try_from(s.start_byte).map_err(|_| corrupt())?;
            let end = u64::try_from(s.end_byte).map_err(|_| corrupt())? + 1;
            let done = u64::try_from(s.downloaded_bytes).map_err(|_| corrupt())?;
            if start >= end || done > end - start {
                return Err(corrupt());
            }
            layout.push(start, end, start + done);
        }
        layout.validate()?;
        Ok(layout)
    }

    fn push(&mut self, start: u64, end: u64, pos: u64) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        let at = self.segments.partition_point(|s| s.start < start);
        self.segments.insert(
            at,
            Segment {
                id,
                start,
                end,
                pos,
                flushed: pos,
                owned: false,
            },
        );
        id
    }

    pub fn total(&self) -> u64 {
        self.total
    }

    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }

    pub fn get(&self, id: u32) -> Option<Segment> {
        self.segments.iter().find(|s| s.id == id).copied()
    }

    fn get_mut(&mut self, id: u32) -> Option<&mut Segment> {
        self.segments.iter_mut().find(|s| s.id == id)
    }

    pub fn downloaded(&self) -> u64 {
        self.segments.iter().map(|s| s.pos - s.start).sum()
    }

    /// Length of the contiguous written prefix at the start of the file.
    pub fn flushed_prefix(&self) -> u64 {
        for s in &self.segments {
            if s.flushed < s.end {
                return s.flushed;
            }
        }
        self.total
    }

    pub fn is_complete(&self) -> bool {
        self.segments.iter().all(Segment::is_done)
    }

    /// Ensures the segments tile `[0, total)` exactly once.
    pub fn validate(&self) -> Result<()> {
        let mut cursor = 0;
        for s in &self.segments {
            if s.start != cursor || s.end <= s.start || s.pos < s.start || s.pos > s.end {
                return Err(corrupt());
            }
            cursor = s.end;
        }
        if cursor != self.total || self.segments.is_empty() {
            return Err(corrupt());
        }
        Ok(())
    }

    /// Gives a worker an idle segment, or splits the largest busy one in half.
    pub fn claim(&mut self) -> Option<Segment> {
        if let Some(seg) = self.segments.iter_mut().find(|s| !s.owned && !s.is_done()) {
            seg.owned = true;
            return Some(*seg);
        }
        let victim = self
            .segments
            .iter_mut()
            .filter(|s| s.owned)
            .max_by_key(|s| s.remaining())?;
        if victim.remaining() < 2 * MIN_SEGMENT_BYTES {
            return None;
        }
        let mid = victim.pos + victim.remaining() / 2;
        let end = victim.end;
        victim.end = mid;
        let id = self.push(mid, end, mid);
        let seg = self.get_mut(id)?;
        seg.owned = true;
        Some(*seg)
    }

    /// Reserves up to `len` bytes of a segment and returns how many fit.
    pub fn advance(&mut self, id: u32, len: u64) -> u64 {
        let Some(seg) = self.get_mut(id) else {
            return 0;
        };
        let n = len.min(seg.remaining());
        seg.pos += n;
        n
    }

    pub fn mark_flushed(&mut self, id: u32, offset: u64) {
        if let Some(seg) = self.get_mut(id) {
            seg.flushed = offset.clamp(seg.flushed, seg.pos);
        }
    }

    /// Returns a segment to the pool, dropping any bytes that were not flushed.
    pub fn release(&mut self, id: u32) {
        if let Some(seg) = self.get_mut(id) {
            seg.pos = seg.flushed;
            seg.owned = false;
        }
        self.coalesce();
    }

    /// Merges neighbouring finished segments.
    fn coalesce(&mut self) {
        let mut merged: Vec<Segment> = Vec::with_capacity(self.segments.len());
        for seg in self.segments.drain(..) {
            if let Some(prev) = merged.last_mut()
                && !prev.owned
                && !seg.owned
                && prev.is_done()
                && seg.is_done()
            {
                prev.end = seg.end;
                prev.pos = seg.end;
                prev.flushed = seg.end;
                continue;
            }
            merged.push(seg);
        }
        self.segments = merged;
    }

    /// Snapshot of durable progress for persistence.
    pub fn states(&self) -> Vec<SegmentState> {
        self.segments
            .iter()
            .map(|s| SegmentState {
                start: s.start as i64,
                end: (s.end - 1) as i64,
                downloaded: (s.flushed - s.start) as i64,
                active: s.owned,
            })
            .collect()
    }

    pub fn views(&self) -> Vec<SegmentView> {
        self.segments
            .iter()
            .map(|s| SegmentView {
                start: s.start,
                end: s.end - 1,
                downloaded: s.pos - s.start,
                active: s.owned && !s.is_done(),
            })
            .collect()
    }
}

fn corrupt() -> VortexError {
    VortexError::InvalidState("segment layout is inconsistent".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::database::models::SegmentStatus;

    #[test]
    fn covers_whole_file() {
        let total = 10 * MIN_SEGMENT_BYTES + 7;
        let segs = plan_segments(total, 4, true);
        assert_eq!(segs.len(), 4);
        assert_eq!(segs[0].start, 0);
        assert_eq!(segs[3].end, total - 1);
        for pair in segs.windows(2) {
            assert_eq!(pair[0].end + 1, pair[1].start);
        }
        assert_eq!(segs.iter().map(ByteRange::size).sum::<u64>(), total);
    }

    #[test]
    fn single_segment_without_ranges() {
        assert_eq!(plan_segments(100 * MIN_SEGMENT_BYTES, 8, false).len(), 1);
        assert_eq!(plan_segments(10, 8, true).len(), 1);
        assert!(plan_segments(0, 8, true).is_empty());
    }

    #[test]
    fn splits_busy_segments_and_coalesces() {
        let m = MIN_SEGMENT_BYTES;
        let mut l = Layout::new(8 * m, 2);
        let a = l.claim().unwrap();
        let b = l.claim().unwrap();
        assert_eq!(l.advance(a.id, 100 * m), 4 * m);
        l.mark_flushed(a.id, a.end);
        l.release(a.id);
        l.advance(b.id, m);
        let c = l.claim().unwrap();
        assert_eq!(c.start, 4 * m + m + (3 * m) / 2);
        assert_eq!(l.get(b.id).unwrap().end, c.start);
        l.validate().unwrap();
        for id in [b.id, c.id] {
            l.advance(id, 100 * m);
            let end = l.get(id).unwrap().end;
            l.mark_flushed(id, end);
            l.release(id);
        }
        assert!(l.is_complete());
        assert_eq!(l.segments().len(), 1);
        assert!(l.claim().is_none());
    }

    #[test]
    fn release_drops_unflushed_bytes() {
        let mut l = Layout::new(4 * MIN_SEGMENT_BYTES, 1);
        let s = l.claim().unwrap();
        l.advance(s.id, 100);
        l.mark_flushed(s.id, 40);
        assert_eq!(l.states()[0].downloaded, 40);
        l.release(s.id);
        assert_eq!(l.downloaded(), 40);
    }

    #[test]
    fn restore_rejects_gaps_and_overlaps() {
        let row = |start, end, done| DownloadSegment {
            id: 0,
            download_id: "d".into(),
            segment_index: 0,
            start_byte: start,
            end_byte: end,
            downloaded_bytes: done,
            status: SegmentStatus::Pending,
            updated_at: 0,
        };
        assert_eq!(
            Layout::restore(100, &[row(0, 49, 10), row(50, 99, 0)])
                .unwrap()
                .downloaded(),
            10
        );
        assert!(Layout::restore(100, &[row(0, 49, 0), row(51, 99, 0)]).is_err());
        assert!(Layout::restore(100, &[row(0, 50, 0), row(50, 99, 0)]).is_err());
        assert!(Layout::restore(100, &[row(0, 98, 0)]).is_err());
        assert!(Layout::restore(100, &[row(0, 99, 101)]).is_err());
    }
}
