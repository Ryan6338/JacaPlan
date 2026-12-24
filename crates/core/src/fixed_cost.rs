use crate::{
    Accrual, AssignmentTiming, BaselineWindow, DailyUsage, DurationBasis, Plan, ResourceSchedule,
    SchedulePoint, TaskId, Timing, earned_curve,
};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct FixedCost {
    pub cents: u64,
    pub accrual: Accrual,
}

impl FixedCost {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl Plan {
    pub fn fixed_cost(&self, task: TaskId) -> FixedCost {
        if task == TaskId(0) {
            self.resources.project_fixed_cost
        } else {
            self.task_rules
                .get(&task)
                .map_or_else(FixedCost::default, |rules| rules.fixed_cost)
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FixedCostTiming {
    pub total: u64,
    pub actual: u64,
    pub daily: BTreeMap<NaiveDate, DailyUsage>,
}

#[derive(Clone, Copy, Default)]
struct Progress {
    start: Option<NaiveDateTime>,
    finish: Option<NaiveDateTime>,
    completed: u64,
    weight: u64,
}

impl Progress {
    fn of_task(row: &Timing) -> Self {
        let weight = row.duration.minutes().max(1);
        Self {
            start: row.actual_start.map(SchedulePoint::datetime),
            finish: row.actual_finish.map(SchedulePoint::datetime),
            completed: weight * u64::from(row.percent_complete),
            weight,
        }
    }

    fn add(&mut self, other: Self) {
        self.start = self.start.into_iter().chain(other.start).min();
        self.finish = self.finish.max(other.finish);
        self.completed += other.completed;
        self.weight += other.weight;
    }

    fn is_complete(self) -> bool {
        self.weight != 0 && self.completed == self.weight * 100
    }
}

pub(crate) fn apply(
    plan: &Plan,
    rows: &[Timing],
    parents: &[Option<usize>],
    dates: Option<(SchedulePoint, SchedulePoint)>,
    schedule: &mut ResourceSchedule,
) {
    let project = TaskId(0);
    if plan.fixed_cost(project).cents == 0
        && !plan
            .task_rules
            .values()
            .any(|rule| rule.fixed_cost.cents != 0)
    {
        return;
    }

    let mut assignments = BTreeMap::<TaskId, Vec<&AssignmentTiming>>::new();
    for assignment in schedule.assignments.values().flatten() {
        if plan.fixed_cost(assignment.task).cents != 0 {
            assignments
                .entry(assignment.task)
                .or_default()
                .push(assignment);
        }
    }
    let root = rows.len();
    let mut progress = vec![Progress::default(); root + 1];
    let mut costs = BTreeMap::new();
    for (index, row) in rows.iter().enumerate().rev() {
        if !row.active {
            continue;
        }
        let summary = plan.is_summary(index);
        if !summary && row.scheduled {
            progress[index] = Progress::of_task(row);
        }
        let state = progress[index];
        progress[parents[index].unwrap_or(root)].add(state);
        let input = plan.fixed_cost(row.task);
        if input.cents == 0 || !row.scheduled {
            continue;
        }
        let dates = BaselineWindow {
            start: row.start.datetime(),
            finish: row.finish.datetime(),
        };
        let windows = if summary {
            None
        } else {
            let assignments = assignments
                .get(&row.task)
                .map(Vec::as_slice)
                .unwrap_or_default();
            earned_curve::scheduled_windows(plan, row, assignments)
        };
        let actual_duration = windows.as_ref().map(|_| row.actual_duration.minutes());
        let stated_percent = plan
            .resources
            .tasks
            .get(&row.task)
            .and_then(|settings| settings.planning.percent_complete);
        let windows = windows.unwrap_or_else(|| {
            earned_curve::calendar_windows(
                plan,
                row.task,
                row.duration_basis,
                dates.start,
                dates.finish,
                &earned_curve::splits(row),
            )
            .unwrap_or_default()
        });
        costs.insert(
            row.task,
            calculate(
                input,
                dates,
                windows,
                state,
                actual_duration,
                stated_percent,
                !plan.resources.manual_actual_costs,
            ),
        );
    }

    let input = plan.fixed_cost(project);
    if input.cents != 0 {
        let dates = dates.map_or_else(
            || {
                let at = plan.start.and_time(NaiveTime::MIN);
                BaselineWindow {
                    start: at,
                    finish: at,
                }
            },
            |(start, finish)| BaselineWindow {
                start: start.datetime(),
                finish: finish.datetime(),
            },
        );
        let windows = earned_curve::calendar_windows(
            plan,
            project,
            DurationBasis::Working,
            dates.start,
            dates.finish,
            &[],
        )
        .unwrap_or_default();
        costs.insert(
            project,
            calculate(
                input,
                dates,
                windows,
                progress[root],
                None,
                None,
                !plan.resources.manual_actual_costs,
            ),
        );
    }

    for (&task, cost) in &costs {
        let price = u128::from(cost.total);
        let actual = u128::from(cost.actual);
        schedule.total_cost += price;
        schedule.actual_cost += actual;
        if task != project {
            schedule.task_totals.entry(task).or_default().1 += price;
            schedule.task_progress.entry(task).or_default().actual_cost += actual;
        }
    }
    schedule.fixed_costs = costs;
}

fn calculate(
    input: FixedCost,
    dates: BaselineWindow,
    windows: Vec<BaselineWindow>,
    progress: Progress,
    actual_duration: Option<u64>,
    stated_percent: Option<u8>,
    automatic_costs: bool,
) -> FixedCostTiming {
    let mut result = FixedCostTiming {
        total: input.cents,
        ..Default::default()
    };
    let amount = u128::from(input.cents);
    let duration = |window: &BaselineWindow| (window.finish - window.start).num_minutes() as u64;
    let minutes = windows.iter().map(duration).sum::<u64>();
    if input.accrual != Accrual::Prorated || minutes == 0 {
        let actual = automatic_costs
            && match input.accrual {
                Accrual::Start => progress.start.is_some() || progress.completed != 0,
                Accrual::Finish | Accrual::Prorated => progress.is_complete(),
            };
        let at = match input.accrual {
            Accrual::Start => progress.start.filter(|_| actual).unwrap_or(dates.start),
            Accrual::Finish | Accrual::Prorated => {
                progress.finish.filter(|_| actual).unwrap_or(dates.finish)
            }
        };
        let day = result.daily.entry(at.date()).or_default();
        day.cost = amount;
        if actual {
            day.actual_cost = amount;
            result.actual = input.cents;
        }
        return result;
    }

    let actual_minutes = if !automatic_costs {
        0
    } else if progress.is_complete() {
        minutes
    } else {
        actual_duration
            .unwrap_or_else(|| {
                (u128::from(minutes) * u128::from(progress.completed))
                    .checked_div(u128::from(progress.weight) * 100)
                    .unwrap_or_default() as u64
            })
            .min(minutes)
    };
    let spread = |amount: u128, covered: u64, duration: u64| {
        (amount * u128::from(covered) + u128::from(duration / 2))
            .checked_div(u128::from(duration))
            .unwrap_or_default()
    };
    let actual = if !automatic_costs {
        0
    } else if let Some(percent) = stated_percent {
        spread(amount, u64::from(percent), 100)
    } else if actual_duration.is_some() {
        spread(amount, actual_minutes, minutes)
    } else {
        spread(amount, progress.completed, progress.weight * 100)
    };
    if actual_minutes == 0 && actual != 0 {
        let on = progress.start.unwrap_or(dates.start).date();
        result.daily.entry(on).or_default().actual_cost = actual;
    }
    let mut covered = 0;
    for window in windows {
        let mut start = window.start;
        while start < window.finish {
            let finish = start.date().succ_opt().map_or(window.finish, |day| {
                day.and_time(NaiveTime::MIN).min(window.finish)
            });
            let slice = BaselineWindow { start, finish };
            let next = covered + duration(&slice);
            let day = result.daily.entry(start.date()).or_default();
            day.cost += spread(amount, next, minutes) - spread(amount, covered, minutes);
            day.actual_cost += spread(actual, next.min(actual_minutes), actual_minutes)
                - spread(actual, covered.min(actual_minutes), actual_minutes);
            covered = next;
            start = finish;
        }
    }
    result.actual = actual as u64;
    result
}
