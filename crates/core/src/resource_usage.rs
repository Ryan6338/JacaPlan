use crate::{FULL_UNITS, Plan, PlanError, ResourceId, ResourceKind, ResourceSchedule};
use chrono::{Datelike, Days, Months, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Weekday};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::RangeInclusive,
};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourcePeriod {
    Day,
    Week,
    Month,
}

impl ResourcePeriod {
    pub fn start(self, date: NaiveDate) -> Option<NaiveDate> {
        self.start_on(date, Weekday::Mon)
    }

    fn start_on(self, date: NaiveDate, week_start: Weekday) -> Option<NaiveDate> {
        match self {
            Self::Day => Some(date),
            Self::Week => {
                date.checked_sub_days(Days::new(u64::from(date.weekday().days_since(week_start))))
            }
            Self::Month => date.with_day(1),
        }
    }

    pub fn advance(self, date: NaiveDate, periods: u32) -> Option<NaiveDate> {
        match self {
            Self::Day => date.checked_add_days(Days::new(u64::from(periods))),
            Self::Week => date.checked_add_days(Days::new(u64::from(periods) * 7)),
            Self::Month => date.checked_add_months(Months::new(periods)),
        }
    }

    pub fn retreat(self, date: NaiveDate, periods: u32) -> Option<NaiveDate> {
        match self {
            Self::Day => date.checked_sub_days(Days::new(u64::from(periods))),
            Self::Week => date.checked_sub_days(Days::new(u64::from(periods) * 7)),
            Self::Month => date.checked_sub_months(Months::new(periods)),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ResourceUsagePeriod {
    pub from: NaiveDate,
    pub through: NaiveDate,
    pub work_minutes: u64,
    pub actual_work_minutes: u64,
    pub overtime_minutes: u64,
    pub cost_cents: u128,
    pub actual_cost_cents: u128,
    pub cumulative_work_minutes: u64,
    pub cumulative_cost_cents: u128,
    pub peak_units: u64,
    pub available_units: u64,
    /// Minutes multiplied by units, where 10,000 units is one full-time resource.
    pub capacity: u64,
    pub remaining_capacity: u64,
    pub excess: u64,
}

impl ResourceUsagePeriod {
    pub fn percent_allocation(&self) -> Option<f64> {
        (self.capacity > 0).then(|| {
            self.work_minutes as f64 * f64::from(FULL_UNITS) * 100.0 / self.capacity as f64
        })
    }

    fn new(from: NaiveDate, through: NaiveDate) -> Self {
        Self {
            from,
            through,
            work_minutes: 0,
            actual_work_minutes: 0,
            overtime_minutes: 0,
            cost_cents: 0,
            actual_cost_cents: 0,
            cumulative_work_minutes: 0,
            cumulative_cost_cents: 0,
            peak_units: 0,
            available_units: 0,
            capacity: 0,
            remaining_capacity: 0,
            excess: 0,
        }
    }
}

type Changes = BTreeMap<NaiveDateTime, (i64, i64)>;

impl ResourceSchedule {
    /// Aggregate existing assignments and calendar capacity for any selection of resources.
    pub fn resource_usage(
        &self,
        plan: &Plan,
        resources: &BTreeSet<ResourceId>,
        range: RangeInclusive<NaiveDate>,
        period: ResourcePeriod,
    ) -> Result<Vec<ResourceUsagePeriod>, PlanError> {
        self.resource_usage_with_week_start(plan, resources, range, period, Weekday::Mon)
    }

    pub fn resource_usage_with_week_start(
        &self,
        plan: &Plan,
        resources: &BTreeSet<ResourceId>,
        range: RangeInclusive<NaiveDate>,
        period: ResourcePeriod,
        week_start: Weekday,
    ) -> Result<Vec<ResourceUsagePeriod>, PlanError> {
        let (&first, &last) = (range.start(), range.end());
        let end = last
            .succ_opt()
            .filter(|_| first <= last)
            .ok_or(PlanError::DateRange)?;
        let mut periods = Vec::new();
        let mut from = first;
        while from < end {
            let boundary = period
                .start_on(from, week_start)
                .and_then(|date| period.advance(date, 1))
                .ok_or(PlanError::DateRange)?
                .min(end);
            periods.push(ResourceUsagePeriod::new(
                from,
                boundary.pred_opt().ok_or(PlanError::DateRange)?,
            ));
            from = boundary;
        }
        self.aggregate_usage(plan, resources, periods)
    }

    /// Aggregate consecutive reporting periods. The first and last periods may be partial.
    pub fn resource_usage_for_periods(
        &self,
        plan: &Plan,
        resources: &BTreeSet<ResourceId>,
        periods: impl IntoIterator<Item = RangeInclusive<NaiveDate>>,
    ) -> Result<Vec<ResourceUsagePeriod>, PlanError> {
        let mut buckets: Vec<ResourceUsagePeriod> = Vec::new();
        for period in periods {
            let (from, through) = period.into_inner();
            if from > through
                || buckets
                    .last()
                    .is_some_and(|last| last.through.succ_opt() != Some(from))
            {
                return Err(PlanError::DateRange);
            }
            buckets.push(ResourceUsagePeriod::new(from, through));
        }
        self.aggregate_usage(plan, resources, buckets)
    }

    fn aggregate_usage(
        &self,
        plan: &Plan,
        resources: &BTreeSet<ResourceId>,
        mut periods: Vec<ResourceUsagePeriod>,
    ) -> Result<Vec<ResourceUsagePeriod>, PlanError> {
        let (Some(first), Some(last)) = (periods.first(), periods.last()) else {
            return Ok(periods);
        };
        let (first, last) = (first.from, last.through);
        let range = first..=last;
        let first_time = first.and_time(NaiveTime::MIN);
        let end_time = last
            .succ_opt()
            .ok_or(PlanError::DateRange)?
            .and_time(NaiveTime::MIN);

        let mut changes = Changes::new();
        let mut cumulative_work = 0;
        let mut cumulative_cost = 0;
        for &id in resources {
            let resource = plan
                .resources
                .pool
                .get(&id)
                .ok_or_else(|| PlanError::Invalid(format!("Missing resource #{id}")))?;
            let mut daily_work = BTreeMap::<NaiveDate, u64>::new();
            for assignment in self.assignments.get(&id).into_iter().flatten() {
                for (_, daily) in assignment.daily.range(..first) {
                    cumulative_work += daily.work.minutes();
                    cumulative_cost += daily.cost;
                }
                for (&date, daily) in assignment.daily.range(range.clone()) {
                    let index = periods.partition_point(|row| row.through < date);
                    let row = &mut periods[index];
                    row.work_minutes += daily.work.minutes();
                    row.actual_work_minutes += daily.actual.minutes();
                    row.overtime_minutes += daily.overtime.minutes();
                    row.cost_cents += daily.cost;
                    row.actual_cost_cents += daily.actual_cost;
                    *daily_work.entry(date).or_default() += daily.work.minutes();
                }
            }
            if resource.kind != ResourceKind::Work {
                continue;
            }

            if let Some(load) = self.workload.get(&id) {
                let index = load.partition_point(|(time, _)| time.datetime() <= first_time);
                let mut units = index.checked_sub(1).map_or(0, |index| load[index].1 as i64);
                changes.entry(first_time).or_default().0 += units;
                for &(time, next) in load[index..]
                    .iter()
                    .take_while(|(time, _)| time.datetime() < end_time)
                {
                    changes.entry(time.datetime()).or_default().0 += next as i64 - units;
                    units = next as i64;
                }
            }
            for row in &mut periods {
                for date in row.from.iter_days().take_while(|&date| date <= row.through) {
                    let units = resource.capacity_on(date);
                    let midnight = date.and_time(NaiveTime::MIN);
                    let shifts = plan
                        .resource_shifts(id, date)
                        .expect("validated resource ID");
                    let mut capacity = 0;
                    for shift in shifts {
                        let start = midnight + TimeDelta::minutes(i64::from(shift.start));
                        let finish = midnight + TimeDelta::minutes(i64::from(shift.finish));
                        capacity += u64::from(shift.finish - shift.start) * u64::from(units);
                        changes.entry(start).or_default().1 += i64::from(units);
                        changes.entry(finish).or_default().1 -= i64::from(units);
                    }
                    row.capacity += capacity;
                    let work = daily_work.get(&date).copied().unwrap_or(0) * u64::from(FULL_UNITS);
                    row.remaining_capacity += capacity.saturating_sub(work);
                }
            }
            for interval in self
                .overallocations
                .get(&id)
                .into_iter()
                .flatten()
                .skip_while(|interval| interval.finish.datetime() <= first_time)
                .take_while(|interval| interval.start.datetime() < end_time)
            {
                let mut start = interval.start.datetime().max(first_time);
                let end = interval.finish.datetime().min(end_time);
                while start < end {
                    let index = periods.partition_point(|row| row.through < start.date());
                    let last = (start.date().succ_opt().ok_or(PlanError::DateRange)?)
                        .and_time(NaiveTime::MIN)
                        .min(end);
                    let excess = interval
                        .peak_units
                        .saturating_sub(u64::from(resource.capacity_on(start.date())));
                    periods[index].excess += excess * (last - start).num_minutes() as u64;
                    start = last;
                }
            }
        }

        let mut changes = changes.into_iter().peekable();
        let mut load = 0;
        let mut available = 0;
        for row in &mut periods {
            let from = row.from.and_time(NaiveTime::MIN);
            let until = row
                .through
                .succ_opt()
                .ok_or(PlanError::DateRange)?
                .and_time(NaiveTime::MIN);
            while let Some(&(at, (work, capacity))) = changes.peek() {
                if at > from {
                    break;
                }
                load += work;
                available += capacity;
                changes.next();
            }
            row.peak_units = load as u64;
            row.available_units = available as u64;
            while let Some(&(at, (work, capacity))) = changes.peek() {
                if at >= until {
                    break;
                }
                load += work;
                available += capacity;
                row.peak_units = row.peak_units.max(load as u64);
                row.available_units = row.available_units.max(available as u64);
                changes.next();
            }
            cumulative_work += row.work_minutes;
            cumulative_cost += row.cost_cents;
            row.cumulative_work_minutes = cumulative_work;
            row.cumulative_cost_cents = cumulative_cost;
        }
        Ok(periods)
    }
}
