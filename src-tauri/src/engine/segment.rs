use serde::Serialize;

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
