use crate::{MINUTES_PER_DAY, WorkDuration, work::MAX_WORK_DAYS};
use serde::{Deserialize, Serialize};

/// An entered amount of regular work over a span of assignment working time.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PlannedWorkPeriod {
    pub minutes: u64,
    pub work: WorkDuration,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PlannedWorkProfile {
    /// Working-time order on the assignment calendar, including periods entered as zero.
    pub periods: Vec<PlannedWorkPeriod>,
    /// Actual regular work already posted when the profile was entered.
    pub posted: WorkDuration,
}

impl PlannedWorkProfile {
    pub(crate) fn valid(&self) -> bool {
        let limit = MAX_WORK_DAYS * MINUTES_PER_DAY;
        let total = |field: fn(&PlannedWorkPeriod) -> u64| {
            self.periods
                .iter()
                .try_fold(0u64, |sum, row| sum.checked_add(field(row)))
                .is_some_and(|total| total <= limit)
        };
        !self.periods.is_empty()
            && self.periods.iter().all(|row| row.minutes != 0)
            && self.posted.minutes() <= limit
            && total(|row| row.minutes)
            && total(|row| row.work.minutes())
    }

    pub fn remaining(&self, posted: u64, replacement: Option<u64>) -> Vec<PlannedWorkPeriod> {
        let mut consumed = posted.saturating_sub(self.posted.minutes());
        let mut remaining = Vec::with_capacity(self.periods.len());
        for period in self.periods.iter().copied() {
            let work = period.work.minutes();
            if consumed == 0 {
                remaining.push(period);
            } else if work <= consumed {
                consumed -= work;
            } else {
                let used =
                    (u128::from(period.minutes) * u128::from(consumed) / u128::from(work)) as u64;
                remaining.push(PlannedWorkPeriod {
                    minutes: period.minutes - used,
                    work: WorkDuration::from_minutes(work - consumed),
                });
                consumed = 0;
            }
        }
        if let Some(replacement) = replacement {
            let weight: u64 = remaining.iter().map(|row| row.work.minutes()).sum();
            let calendar: u64 = remaining.iter().map(|row| row.minutes).sum();
            let mut offset = 0;
            let mut allocated = 0;
            for period in &mut remaining {
                offset += if weight == 0 {
                    period.minutes
                } else {
                    period.work.minutes()
                };
                let next = apportioned(
                    replacement,
                    offset,
                    if weight == 0 { calendar } else { weight },
                );
                period.work = WorkDuration::from_minutes(next - allocated);
                allocated = next;
            }
        }
        remaining
    }
}

pub(crate) fn apportioned(total: u64, elapsed: u64, length: u64) -> u64 {
    ((u128::from(total) * u128::from(elapsed) + u128::from(length / 2)) / u128::from(length)) as u64
}
