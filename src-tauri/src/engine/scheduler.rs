use serde::Serialize;

use crate::database::models::{Recurrence, ScheduledDownload};
use crate::utils::time::DAY_MS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ScheduleState {
    Disabled,
    Upcoming,
    Due,
    Running,
    Expired,
}

fn period(recurrence: Recurrence) -> Option<i64> {
    match recurrence {
        Recurrence::Once => None,
        Recurrence::Daily => Some(DAY_MS),
        Recurrence::Weekly => Some(7 * DAY_MS),
    }
}

/// Evaluates a schedule window at `now`.
pub fn evaluate(schedule: &ScheduledDownload, now: i64) -> ScheduleState {
    if !schedule.enabled {
        return ScheduleState::Disabled;
    }
    if now < schedule.start_at {
        return ScheduleState::Upcoming;
    }
    let window = schedule.stop_at.map(|stop| stop - schedule.start_at);
    let occurrence = match period(schedule.recurrence) {
        Some(p) => schedule.start_at + (now - schedule.start_at) / p * p,
        None => schedule.start_at,
    };
    let already_ran = schedule.last_run_at.is_some_and(|ran| ran >= occurrence);
    let closed = window.is_some_and(|w| now >= occurrence + w);
    match (already_ran || closed, schedule.recurrence) {
        (false, _) => ScheduleState::Due,
        (true, Recurrence::Once) => ScheduleState::Expired,
        (true, _) => ScheduleState::Upcoming,
    }
}

/// Whether the window that the scheduler last opened has now closed.
pub fn window_ended(schedule: &ScheduledDownload, now: i64) -> bool {
    let (Some(stop), Some(ran)) = (schedule.stop_at, schedule.last_run_at) else {
        return false;
    };
    if !schedule.enabled || ran < schedule.start_at {
        return false;
    }
    let occurrence = match period(schedule.recurrence) {
        Some(p) => schedule.start_at + (ran - schedule.start_at) / p * p,
        None => schedule.start_at,
    };
    now >= occurrence + (stop - schedule.start_at)
}

/// Whether `now` falls inside one of the schedule's windows.
pub fn in_window(schedule: &ScheduledDownload, now: i64) -> bool {
    if !schedule.enabled || now < schedule.start_at {
        return false;
    }
    let occurrence = match period(schedule.recurrence) {
        Some(p) => schedule.start_at + (now - schedule.start_at) / p * p,
        None => schedule.start_at,
    };
    schedule
        .stop_at
        .is_none_or(|stop| now < occurrence + (stop - schedule.start_at))
}

/// Next start time at or after `now`.
pub fn next_run(schedule: &ScheduledDownload, now: i64) -> Option<i64> {
    if !schedule.enabled {
        return None;
    }
    if now <= schedule.start_at {
        return Some(schedule.start_at);
    }
    let p = period(schedule.recurrence)?;
    Some(schedule.start_at + ((now - schedule.start_at) / p + 1) * p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(recurrence: Recurrence) -> ScheduledDownload {
        ScheduledDownload {
            id: "s".into(),
            download_id: "d".into(),
            filename: "f".into(),
            start_at: 1000,
            stop_at: Some(2000),
            recurrence,
            enabled: true,
            last_run_at: None,
            created_at: 0,
        }
    }

    #[test]
    fn evaluates_windows() {
        let once = s(Recurrence::Once);
        assert_eq!(evaluate(&once, 0), ScheduleState::Upcoming);
        assert_eq!(evaluate(&once, 1500), ScheduleState::Due);
        assert_eq!(evaluate(&once, 2500), ScheduleState::Expired);
        assert_eq!(next_run(&once, 2500), None);

        let daily = s(Recurrence::Daily);
        assert_eq!(evaluate(&daily, 2500), ScheduleState::Upcoming);
        assert_eq!(evaluate(&daily, DAY_MS + 1500), ScheduleState::Due);
        assert_eq!(next_run(&daily, 2500), Some(DAY_MS + 1000));

        let ran = ScheduledDownload {
            last_run_at: Some(1200),
            ..s(Recurrence::Daily)
        };
        assert!(!window_ended(&ran, 1500));
        assert!(window_ended(&ran, 2000));
        assert!(in_window(&ran, DAY_MS + 1500));
        assert!(!in_window(&ran, DAY_MS + 2500));
    }
}
