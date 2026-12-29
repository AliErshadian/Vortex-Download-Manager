use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde::Serialize;

pub const HISTORY_LEN: usize = 60;
const WINDOW: Duration = Duration::from_secs(3);

/// Sliding-window throughput meter.
#[derive(Debug, Default)]
pub struct SpeedMeter {
    samples: VecDeque<(Instant, u64)>,
    bytes: u64,
}

impl SpeedMeter {
    pub fn record(&mut self, at: Instant, bytes: u64) {
        self.samples.push_back((at, bytes));
        self.bytes += bytes;
        self.evict(at);
    }

    pub fn bytes_per_second(&mut self, now: Instant) -> u64 {
        self.evict(now);
        let Some((first, _)) = self.samples.front() else {
            return 0;
        };
        let span = now
            .saturating_duration_since(*first)
            .max(Duration::from_secs(1));
        (self.bytes as f64 / span.as_secs_f64()) as u64
    }

    fn evict(&mut self, now: Instant) {
        while let Some((at, bytes)) = self.samples.front().copied() {
            if now.saturating_duration_since(at) <= WINDOW {
                break;
            }
            self.samples.pop_front();
            self.bytes -= bytes;
        }
    }
}

/// Seconds remaining, or `None` when it cannot be estimated.
pub fn eta_seconds(downloaded: u64, total: Option<u64>, speed: u64) -> Option<u64> {
    let remaining = total?.saturating_sub(downloaded);
    (speed > 0).then(|| remaining.div_ceil(speed))
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeedSample {
    pub timestamp: i64,
    pub download: u64,
    pub upload: u64,
}

/// Tracks per-download throughput and a rolling history of the total.
pub struct SpeedTracker {
    meters: Mutex<HashMap<String, SpeedMeter>>,
    history: Mutex<VecDeque<SpeedSample>>,
    limit: AtomicU64,
}

impl SpeedTracker {
    pub fn new(limit: u64) -> Self {
        Self {
            meters: Mutex::new(HashMap::new()),
            history: Mutex::new(VecDeque::with_capacity(HISTORY_LEN)),
            limit: AtomicU64::new(limit),
        }
    }

    pub fn set_limit(&self, limit: u64) {
        self.limit.store(limit, Ordering::Relaxed);
    }

    pub fn limit(&self) -> u64 {
        self.limit.load(Ordering::Relaxed)
    }

    pub fn record(&self, id: &str, bytes: u64) {
        let mut meters = self.meters.lock().unwrap_or_else(|e| e.into_inner());
        meters
            .entry(id.to_string())
            .or_default()
            .record(Instant::now(), bytes);
    }

    pub fn remove(&self, id: &str) {
        self.meters
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
    }

    pub fn speed_of(&self, id: &str) -> u64 {
        let mut meters = self.meters.lock().unwrap_or_else(|e| e.into_inner());
        meters
            .get_mut(id)
            .map_or(0, |m| m.bytes_per_second(Instant::now()))
    }

    pub fn total(&self) -> u64 {
        let now = Instant::now();
        let mut meters = self.meters.lock().unwrap_or_else(|e| e.into_inner());
        meters.values_mut().map(|m| m.bytes_per_second(now)).sum()
    }

    /// Records the current total in the history and returns the sample.
    pub fn sample(&self, timestamp: i64) -> SpeedSample {
        let sample = SpeedSample {
            timestamp,
            download: self.total(),
            upload: 0,
        };
        let mut history = self.history.lock().unwrap_or_else(|e| e.into_inner());
        if history.len() == HISTORY_LEN {
            history.pop_front();
        }
        history.push_back(sample);
        sample
    }

    pub fn history(&self) -> Vec<SpeedSample> {
        self.history
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .copied()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_and_decays() {
        let t0 = Instant::now();
        let mut m = SpeedMeter::default();
        m.record(t0, 1000);
        m.record(t0 + Duration::from_secs(1), 1000);
        assert_eq!(m.bytes_per_second(t0 + Duration::from_secs(2)), 1000);
        assert_eq!(m.bytes_per_second(t0 + Duration::from_secs(10)), 0);
    }

    #[test]
    fn eta_and_history() {
        assert_eq!(eta_seconds(50, Some(100), 10), Some(5));
        assert_eq!(eta_seconds(50, None, 10), None);
        assert_eq!(eta_seconds(50, Some(100), 0), None);
        let t = SpeedTracker::new(0);
        for i in 0..(HISTORY_LEN + 5) {
            t.sample(i as i64);
        }
        assert_eq!(t.history().len(), HISTORY_LEN);
    }
}
