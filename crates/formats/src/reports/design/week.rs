use chrono::{Datelike, Days, NaiveDate, Weekday};
use jacaplan_core::{Plan, Schedule};
use std::collections::HashMap;

pub(super) struct ReportingWeek {
    pub start: NaiveDate,
    pub finish: NaiveDate,
}

impl ReportingWeek {
    pub fn at(status: NaiveDate, first_day: Weekday) -> Self {
        let offset = u64::from(status.weekday().days_since(first_day));
        Self {
            start: status
                .checked_sub_days(Days::new(offset))
                .unwrap_or(NaiveDate::MIN),
            finish: status
                .checked_add_days(Days::new(6 - offset))
                .unwrap_or(NaiveDate::MAX),
        }
    }

    pub fn contains_next_start(&self, start: NaiveDate) -> bool {
        (1..=7).contains(&(start - self.finish).num_days())
    }

    pub fn work(&self, plan: &Plan, schedule: &Schedule, status: NaiveDate) -> Vec<WeeklyWork> {
        let mut values = vec![WeeklyWork::default(); plan.tasks.len()];
        let indices: HashMap<_, _> = plan
            .tasks
            .iter()
            .enumerate()
            .map(|(index, task)| (task.id, index))
            .collect();
        for assignment in schedule.resources.assignments.values().flatten() {
            let Some(&index) = indices.get(&assignment.task) else {
                continue;
            };
            for (&date, day) in assignment.daily.range(self.start..=self.finish) {
                values[index].scheduled += u128::from(day.work.minutes());
                if date <= status {
                    values[index].actual += u128::from(day.actual.minutes());
                }
            }
        }
        let parents: Vec<_> = plan.outline_parents().collect();
        for (index, parent) in parents.into_iter().enumerate().rev() {
            if let Some(parent) = parent {
                let WeeklyWork { scheduled, actual } = values[index];
                values[parent].scheduled += scheduled;
                values[parent].actual += actual;
            }
        }
        values
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct WeeklyWork {
    pub scheduled: u128,
    pub actual: u128,
}
