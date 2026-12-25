use super::{Bucket, ReportData};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use jacaplan_core::{
    AssignmentTiming, Baseline, BaselineAmount, BaselineUsage, DailyUsage, EarnedValue,
    EarnedValueReport, Plan, ResourceId,
    report::{ReportCostScope, ReportTimeData},
};
use std::collections::{BTreeMap, btree_map};
use std::iter::Peekable;

#[derive(Clone, Copy)]
pub(super) enum Subject {
    Project,
    Task(usize),
    Resource(ResourceId),
}

impl Subject {
    pub fn name(self, plan: &Plan) -> &str {
        match self {
            Self::Project => &plan.name,
            Self::Task(index) => &plan.tasks[index].name,
            Self::Resource(id) => &plan.resources.pool[&id].name,
        }
    }

    pub fn earned(self, report: &EarnedValueReport) -> EarnedValue {
        match self {
            Self::Project => report.project,
            Self::Task(index) => report.tasks[index].values,
            Self::Resource(_) => unreachable!("Earned value requires a project or task scope"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Daily {
    pub work: u128,
    pub actual_work: u128,
    pub cost: u128,
    pub actual_cost: u128,
}

impl From<&DailyUsage> for Daily {
    fn from(usage: &DailyUsage) -> Self {
        Self {
            work: u128::from(usage.work.minutes()),
            actual_work: u128::from(usage.actual.minutes()),
            cost: usage.cost,
            actual_cost: usage.actual_cost,
        }
    }
}

impl std::ops::AddAssign for Daily {
    fn add_assign(&mut self, other: Self) {
        self.work += other.work;
        self.actual_work += other.actual_work;
        self.cost += other.cost;
        self.actual_cost += other.actual_cost;
    }
}

pub(super) struct History {
    pub subject: Subject,
    pub first: Option<NaiveDate>,
    pub last: Option<NaiveDate>,
    pub work: u128,
    pub undated: bool,
    pub baseline: Option<SavedHistory>,
    pub task_finishes: Vec<NaiveDate>,
    pub actual_task_finishes: Vec<NaiveDate>,
    pub baseline_task_finishes: Vec<NaiveDate>,
    daily: Peekable<btree_map::IntoIter<NaiveDate, Daily>>,
    cumulative: Daily,
    actual_cumulative: Daily,
}

pub(super) struct Window {
    pub period: Daily,
    pub cumulative: Daily,
    pub actual_cumulative: Daily,
    pub actual_cost: u128,
}

impl History {
    pub fn new(
        subject: Subject,
        report: &ReportData<'_>,
        baseline: Option<&Baseline>,
        data: ReportTimeData,
        scope: ReportCostScope,
    ) -> Self {
        let scope = match (subject, data) {
            (Subject::Project, ReportTimeData::CashFlow) => scope,
            (
                Subject::Project,
                ReportTimeData::EarnedValue
                | ReportTimeData::EarnedVariance
                | ReportTimeData::EarnedIndices,
            ) => ReportCostScope::Combined,
            _ => ReportCostScope::ExcludingProcurement,
        };
        let purchases_only = scope == ReportCostScope::Procurement;
        let plan = report.plan;
        let schedule = report.schedule;
        let resources = &schedule.resources;
        let task_indices = match subject {
            Subject::Task(index) => index..plan.subtree_end(index),
            Subject::Project => 0..plan.tasks.len(),
            Subject::Resource(_) => 0..0,
        };
        let (mut first, mut last) = match subject {
            Subject::Project if purchases_only => (None, None),
            Subject::Project => (
                schedule.start.map(|point| point.date),
                schedule.finish.map(|point| point.date),
            ),
            Subject::Task(index) => {
                let row = &schedule.rows[index];
                (
                    row.scheduled.then_some(row.start.date),
                    row.scheduled.then_some(row.finish.date),
                )
            }
            Subject::Resource(_) => (None, None),
        };
        let needs_daily = matches!(
            data,
            ReportTimeData::CashFlow | ReportTimeData::WorkBurndown
        );
        let mut daily = BTreeMap::<NaiveDate, Daily>::new();
        let mut work = 0;
        let mut undated = false;
        let mut assign = |assignment: &AssignmentTiming| {
            first = min_date(first, Some(assignment.start.date));
            last = last.max(Some(assignment.finish.date));
            work += u128::from(assignment.work.minutes());
            undated |= assignment.undated_actual_cost != 0;
            for (&date, usage) in &assignment.daily {
                *daily.entry(date).or_default() += Daily::from(usage);
            }
        };
        if needs_daily && !purchases_only {
            match subject {
                Subject::Project => resources
                    .assignments
                    .values()
                    .flatten()
                    .for_each(&mut assign),
                Subject::Resource(id) => resources
                    .assignments
                    .get(&id)
                    .into_iter()
                    .flatten()
                    .for_each(&mut assign),
                Subject::Task(_) => {
                    let assignments_by_task = report
                        .assignments_by_task
                        .get_or_init(|| resources.assignments_by_task());
                    for task in &plan.tasks[task_indices.clone()] {
                        for row in assignments_by_task.get(&task.id).into_iter().flatten() {
                            assign(row);
                        }
                    }
                }
            }
        }
        if data == ReportTimeData::CashFlow && !purchases_only {
            let mut add_fixed = |row: &jacaplan_core::FixedCostTiming| {
                for (&date, usage) in &row.daily {
                    *daily.entry(date).or_default() += Daily::from(usage);
                }
            };
            match subject {
                Subject::Project => resources.fixed_costs.values().for_each(&mut add_fixed),
                Subject::Task(_) => {
                    for task in &plan.tasks[task_indices.clone()] {
                        if let Some(row) = resources.fixed_costs.get(&task.id) {
                            add_fixed(row);
                        }
                    }
                }
                Subject::Resource(_) => {}
            }
        }

        if scope != ReportCostScope::ExcludingProcurement {
            for (&date, costs) in &schedule.procurement.daily {
                let entry = daily.entry(date).or_default();
                entry.cost += costs.forecast().cents;
                entry.actual_cost += costs.actual.cents;
            }
        }
        let saved = baseline.and_then(|saved| SavedHistory::new(subject, plan, saved, scope));
        if let Some(saved) = &saved {
            first = min_date(first, saved.first);
            last = last.max(saved.last);
        }
        if let Some((&date, _)) = daily.first_key_value() {
            first = min_date(first, Some(date));
        }
        if let Some((&date, _)) = daily.last_key_value() {
            last = last.max(Some(date));
        }
        let mut task_finishes = Vec::new();
        let mut actual_task_finishes = Vec::new();
        let mut baseline_task_finishes = Vec::new();
        if data == ReportTimeData::TaskBurndown {
            for index in task_indices {
                let timing = &schedule.rows[index];
                if plan.is_summary(index) || !timing.active {
                    continue;
                }
                if timing.scheduled {
                    task_finishes.push(timing.finish.date);
                    if timing.percent_complete == 100
                        && let Some(at) = timing.actual_finish
                    {
                        actual_task_finishes.push(at.date);
                    }
                }
                if let Some(at) = baseline
                    .and_then(|saved| saved.tasks.get(&timing.task))
                    .and_then(|task| task.finish)
                {
                    baseline_task_finishes.push(at.date());
                }
            }
            task_finishes.sort_unstable();
            actual_task_finishes.sort_unstable();
            baseline_task_finishes.sort_unstable();
        }
        Self {
            subject,
            first,
            last,
            work,
            undated,
            baseline: saved,
            task_finishes,
            actual_task_finishes,
            baseline_task_finishes,
            daily: daily.into_iter().peekable(),
            cumulative: Daily::default(),
            actual_cumulative: Daily::default(),
        }
    }

    pub fn read(&mut self, bucket: Bucket, status: NaiveDate) -> Window {
        let mut period = Daily::default();
        let mut actual_cost = 0;
        while self
            .daily
            .peek()
            .is_some_and(|(day, _)| *day <= bucket.through)
        {
            let (day, value) = self.daily.next().unwrap();
            self.cumulative += value;
            if day <= status {
                self.actual_cumulative += value;
            }
            if day >= bucket.from {
                period += value;
                if day <= status {
                    actual_cost += value.actual_cost;
                }
            }
        }
        Window {
            period,
            cumulative: self.cumulative,
            actual_cumulative: self.actual_cumulative,
            actual_cost,
        }
    }
}

pub(super) struct SavedHistory {
    first: Option<NaiveDate>,
    last: Option<NaiveDate>,
    pub work: Curve,
    pub cost: Curve,
}

impl SavedHistory {
    fn new(
        subject: Subject,
        plan: &Plan,
        baseline: &Baseline,
        scope: ReportCostScope,
    ) -> Option<Self> {
        let scoped;
        let (usage, first, last): (&BaselineUsage, Option<NaiveDateTime>, Option<NaiveDateTime>) =
            match subject {
                Subject::Project if scope != ReportCostScope::Combined => {
                    scoped = baseline.project_cost_usage(scope)?;
                    if scope == ReportCostScope::Procurement {
                        (&scoped, None, None)
                    } else {
                        (
                            &scoped,
                            baseline.tasks.values().filter_map(|task| task.start).min(),
                            baseline.finish,
                        )
                    }
                }
                Subject::Project => (
                    &baseline.usage,
                    baseline.tasks.values().filter_map(|task| task.start).min(),
                    baseline.finish,
                ),
                Subject::Task(index) => {
                    let task = baseline.tasks.get(&plan.tasks[index].id)?;
                    (&task.usage, task.start, task.finish)
                }
                Subject::Resource(id) => {
                    let usage = baseline.resources.get(&id)?;
                    let mut first = None;
                    let mut last = None;
                    let mut minutes = 0_u128;
                    let mut cents = 0_u128;
                    for assignment in baseline
                        .assignments
                        .values()
                        .filter_map(|tasks| tasks.get(&id))
                    {
                        if let Some((start, finish)) = assignment.start.zip(assignment.finish) {
                            first = first.into_iter().chain(Some(start)).min();
                            last = last.max(Some(finish));
                            minutes += u128::from(assignment.usage.work.minutes());
                            cents += assignment.usage.cost;
                        }
                    }
                    let bounds_complete =
                        minutes == u128::from(usage.work.minutes()) && cents == usage.cost;
                    (
                        usage,
                        first.filter(|_| bounds_complete),
                        last.filter(|_| bounds_complete),
                    )
                }
            };
        let display_first = min_date(
            first.map(|at| at.date()),
            usage.periods.iter().map(|row| row.start.date()).min(),
        );
        // A saved interval may end at midnight the day after its last cost or work.
        let display_last = last.map(|at| at.date()).max(
            usage
                .periods
                .iter()
                .filter_map(|row| {
                    row.finish
                        .checked_sub_signed(chrono::TimeDelta::nanoseconds(1))
                        .map(|at| at.date())
                })
                .max(),
        );
        let first = display_first.filter(|_| first.is_some());
        let last = display_last.filter(|_| last.is_some());
        Some(Self {
            first: display_first,
            last: display_last,
            work: Curve::new(
                u128::from(usage.work.minutes()),
                first,
                last,
                usage,
                |amount| match amount {
                    BaselineAmount::Work(work) => Some(u128::from(work.minutes())),
                    BaselineAmount::Cost(_) => None,
                },
            ),
            cost: Curve::new(usage.cost, first, last, usage, |amount| match amount {
                BaselineAmount::Work(_) => None,
                BaselineAmount::Cost(cents) => Some(cents),
            }),
        })
    }
}

pub(super) struct Curve {
    pub total: u128,
    first: Option<NaiveDate>,
    last: Option<NaiveDate>,
    complete: bool,
    intervals: Vec<Interval>,
}

struct Interval {
    finish: NaiveDateTime,
    sum: u128,
    start_or_later: NaiveDateTime,
}

impl Curve {
    fn new(
        total: u128,
        first: Option<NaiveDate>,
        last: Option<NaiveDate>,
        usage: &BaselineUsage,
        value: impl Fn(BaselineAmount) -> Option<u128>,
    ) -> Self {
        let mut intervals: Vec<_> = usage
            .periods
            .iter()
            .filter_map(|period| {
                Some(Interval {
                    finish: period.finish,
                    start_or_later: period.start,
                    sum: value(period.amount)?,
                })
            })
            .collect();
        intervals.sort_unstable_by_key(|period| period.finish);
        let mut sum = Some(0_u128);
        for period in &mut intervals {
            sum = sum.and_then(|n| n.checked_add(period.sum));
            period.sum = sum.unwrap_or(0);
        }
        let mut start = NaiveDateTime::MAX;
        for interval in intervals.iter_mut().rev() {
            start = start.min(interval.start_or_later);
            interval.start_or_later = start;
        }
        Self {
            total,
            first,
            last,
            complete: sum == Some(total),
            intervals,
        }
    }

    pub fn through(&self, date: NaiveDate) -> Option<u128> {
        if self.total == 0 || self.last.is_some_and(|last| date >= last) {
            return Some(self.total);
        }
        if self.first.is_some_and(|first| date < first) {
            return Some(0);
        }
        let end = date.succ_opt()?.and_time(NaiveTime::MIN);
        if !self.complete {
            return None;
        }
        let before = self
            .intervals
            .partition_point(|interval| interval.finish <= end);
        // An imported week or month that crosses the boundary cannot be split reliably.
        if self
            .intervals
            .get(before)
            .is_some_and(|interval| interval.start_or_later < end)
        {
            return None;
        }
        Some(
            before
                .checked_sub(1)
                .map_or(0, |index| self.intervals[index].sum),
        )
    }

    pub fn within(&self, bucket: Bucket) -> Option<u128> {
        self.through(bucket.through)?
            .checked_sub(self.through(bucket.from.pred_opt()?)?)
    }
}

pub(super) fn min_date(left: Option<NaiveDate>, right: Option<NaiveDate>) -> Option<NaiveDate> {
    left.into_iter().chain(right).min()
}

#[cfg(test)]
mod tests {
    use super::*;
    use jacaplan_core::BaselinePeriod;

    #[test]
    fn a_coarse_baseline_period_is_not_allocated_across_smaller_periods() {
        let date = |day| NaiveDate::from_ymd_opt(2026, 1, day).unwrap();
        let period = BaselinePeriod {
            start: date(5).and_time(NaiveTime::MIN),
            finish: date(12).and_time(NaiveTime::MIN),
            unit: None,
            amount: BaselineAmount::Cost(750),
        };
        let mut usage = BaselineUsage {
            cost: 750,
            periods: vec![period],
            ..BaselineUsage::default()
        };
        let cost = |amount| match amount {
            BaselineAmount::Cost(value) => Some(value),
            BaselineAmount::Work(_) => None,
        };
        let curve = Curve::new(usage.cost, None, None, &usage, cost);
        assert_eq!(curve.through(date(4)), Some(0));
        assert_eq!(curve.through(date(6)), None);
        assert_eq!(curve.through(date(11)), Some(750));
        assert_eq!(
            curve.within(Bucket {
                from: date(12),
                through: date(18)
            }),
            Some(0)
        );

        usage.cost = 1_000;
        let partial = Curve::new(usage.cost, None, None, &usage, cost);
        assert_eq!(partial.through(date(12)), None);
        let dated = Curve::new(usage.cost, Some(date(5)), Some(date(20)), &usage, cost);
        assert_eq!(dated.through(date(4)), Some(0));
        assert_eq!(dated.through(date(12)), None);
        assert_eq!(dated.through(date(20)), Some(1_000));
    }
}
