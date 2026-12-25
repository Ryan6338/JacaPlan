use crate::{
    BaselineAmount, BaselineAssignment, BaselineFixedCost, BaselinePeriod, BaselineTask,
    DurationBasis, Plan, Schedule, TaskId, Timing, baseline::parents, timetable::Timetable,
};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EarnedValueMethod {
    #[default]
    PercentComplete,
    PhysicalPercentComplete,
}

impl EarnedValueMethod {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PercentComplete => "% Complete",
            Self::PhysicalPercentComplete => "Physical % Complete",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct EarnedValueOptions {
    pub baseline_slot: u8,
    pub default_method: EarnedValueMethod,
}

impl EarnedValueOptions {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EarnedValue {
    pub budget: Option<u128>,
    pub planned: Option<u128>,
    pub earned: Option<u128>,
    pub earned_is_estimate: bool,
    pub actual: Option<u128>,
    pub schedule_variance: Option<i128>,
    pub cost_variance: Option<i128>,
    pub schedule_index: Option<f64>,
    pub cost_index: Option<f64>,
    pub estimate_at_completion: Option<u128>,
    pub estimate_to_complete: Option<u128>,
    pub variance_at_completion: Option<i128>,
    pub to_complete_index: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TaskEarnedValue {
    pub values: EarnedValue,
    pub progress_used: Option<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct EarnedValueReport {
    pub through: NaiveDate,
    pub slot: u8,
    pub baseline_currency: Option<String>,
    pub actual_currency: String,
    pub baselined_rows: usize,
    pub project: EarnedValue,
    pub tasks: Vec<TaskEarnedValue>,
}

impl Plan {
    pub fn task_earned_value(&self, id: TaskId) -> (EarnedValueMethod, Option<u8>) {
        self.task_rules
            .get(&id)
            .map_or_else(Default::default, |rules| {
                (rules.earned_value_method, rules.physical_percent_complete)
            })
    }
}

#[derive(Clone, Copy, Default)]
struct Totals {
    baselined_rows: usize,
    budget: Option<u128>,
    planned: Option<u128>,
    earned: Option<u128>,
    earned_is_estimate: bool,
    actual: u128,
    has_undated_actual: bool,
    forecast: u128,
}

impl Totals {
    fn add_fixed_baseline(
        &mut self,
        fixed: &BaselineFixedCost,
        percent: u8,
        end: NaiveDateTime,
        row_already_counted: bool,
    ) {
        let budget = u128::from(fixed.cents);
        let earned = crate::earned_curve::earned_fixed_cost(fixed, percent);
        let planned = (!fixed.periods.is_empty())
            .then(|| cost_through(&fixed.periods, end))
            .flatten();
        if row_already_counted {
            self.earned = (self.budget == Some(budget)).then_some(earned.0);
            self.earned_is_estimate = earned.1;
        } else {
            self.add(Self {
                baselined_rows: 1,
                budget: Some(budget),
                planned,
                earned: Some(earned.0),
                earned_is_estimate: earned.1,
                ..Default::default()
            });
        }
    }

    fn add(&mut self, child: Self) {
        self.actual += child.actual;
        self.has_undated_actual |= child.has_undated_actual;
        self.forecast += child.forecast;
        if child.baselined_rows == 0 {
            return;
        }
        if self.baselined_rows == 0 {
            self.budget = child.budget;
            self.planned = child.planned;
            self.earned = child.earned;
        } else {
            let sum = |left: Option<u128>, right: Option<u128>| {
                left.zip(right).and_then(|(a, b)| a.checked_add(b))
            };
            self.budget = sum(self.budget, child.budget);
            self.planned = sum(self.planned, child.planned);
            self.earned = sum(self.earned, child.earned);
        }
        self.earned_is_estimate |= child.earned_is_estimate;
        self.baselined_rows += child.baselined_rows;
    }

    fn values(self, comparable: bool) -> EarnedValue {
        let difference = |a: u128, b: u128| {
            let magnitude = i128::try_from(a.abs_diff(b)).ok()?;
            Some(if a < b { -magnitude } else { magnitude })
        };
        let ratio = |a: u128, b: u128| (b != 0).then(|| a as f64 / b as f64);
        let schedule_variance = self
            .earned
            .zip(self.planned)
            .and_then(|(a, b)| difference(a, b));
        let schedule_index = self.earned.zip(self.planned).and_then(|(a, b)| ratio(a, b));
        let actual = (!self.has_undated_actual).then_some(self.actual);
        let comparison = self.earned.filter(|_| comparable).zip(actual);
        let cost_variance = comparison.and_then(|(earned, actual)| difference(earned, actual));
        let cost_index = comparison.and_then(|(earned, actual)| ratio(earned, actual));
        let estimate_at_completion =
            self.budget
                .zip(comparison)
                .and_then(|(budget, (earned, actual))| {
                    if earned >= budget && earned > 0 {
                        return Some(actual);
                    }
                    if earned == 0 && actual == 0 {
                        return Some(self.forecast);
                    }
                    let cpi = cost_index.filter(|cpi| *cpi > 0.0)?;
                    let remaining = ((budget - earned) as f64 / cpi).round();
                    (remaining < u128::MAX as f64)
                        .then(|| actual.checked_add(remaining as u128))
                        .flatten()
                });
        let to_complete_index =
            self.budget
                .zip(comparison)
                .and_then(|(budget, (earned, actual))| {
                    ratio(budget.checked_sub(earned)?, budget.checked_sub(actual)?)
                });
        EarnedValue {
            budget: self.budget,
            planned: self.planned,
            earned: self.earned,
            earned_is_estimate: self.earned.is_some() && self.earned_is_estimate,
            actual,
            schedule_variance,
            cost_variance,
            schedule_index,
            cost_index,
            estimate_at_completion,
            estimate_to_complete: estimate_at_completion
                .zip(actual)
                .and_then(|(eac, actual)| eac.checked_sub(actual)),
            variance_at_completion: self
                .budget
                .zip(estimate_at_completion)
                .and_then(|(a, b)| difference(a, b)),
            to_complete_index,
        }
    }
}

impl EarnedValueReport {
    /// The reporting date includes the whole day. The plan and schedule must match.
    pub fn calculate(plan: &Plan, schedule: &Schedule, through: NaiveDate, slot: u8) -> Self {
        let end = through
            .succ_opt()
            .map_or(NaiveDateTime::MAX, |day| day.and_time(NaiveTime::MIN));
        let saved = plan.baseline_at(slot);
        let comparable = saved.is_some_and(|saved| saved.currency == plan.resources.currency);
        let mut actual = BTreeMap::<_, (u128, bool)>::new();
        for row in schedule.resources.assignments.values().flatten() {
            let entry = actual.entry(row.task).or_default();
            entry.1 |= row.undated_actual_cost != 0;
            entry.0 += row
                .daily
                .range(..=through)
                .map(|(_, day)| day.actual_cost)
                .sum::<u128>();
        }
        let calendar = Timetable::including(plan, through);
        let mut totals = vec![Totals::default(); plan.tasks.len() + 1];
        let mut progress = vec![(0u64, 0u64); totals.len()];
        let rollup_progress = saved.is_some_and(|saved| {
            saved.fixed_costs.contains_key(&TaskId(0))
                || plan.tasks.iter().enumerate().any(|(index, task)| {
                    plan.is_summary(index) && saved.fixed_costs.contains_key(&task.id)
                })
        });
        let fixed = &schedule.resources.fixed_costs;
        let mut tasks = Vec::with_capacity(plan.tasks.len());
        for (index, parent) in parents(plan).into_iter().enumerate().rev() {
            let task = &plan.tasks[index];
            let timing = &schedule.rows[index];
            let summary = plan.is_summary(index);
            let (method, physical) = plan.task_earned_value(task.id);
            let track_duration = rollup_progress
                || method == EarnedValueMethod::PercentComplete
                    && saved.is_some_and(|saved| saved.tasks.contains_key(&task.id));
            let duration_percent = if summary {
                let (done, weight) = progress[index];
                done.checked_div(weight).unwrap_or(0) as u8
            } else if track_duration && timing.active && timing.scheduled {
                let percent = duration_progress(plan, &calendar, timing, end, through);
                let weight = timing.duration.minutes().max(1);
                progress[index] = (u64::from(percent) * weight, weight);
                percent
            } else {
                0
            };
            let (done, weight) = progress[index];
            progress[parent].0 += done;
            progress[parent].1 += weight;
            let total = &mut totals[index];
            if let Some(&(amount, undated)) = actual.get(&task.id) {
                total.actual += amount;
                total.has_undated_actual |= undated;
            }
            if let Some(row) = fixed.get(&task.id) {
                total.actual += row
                    .daily
                    .range(..=through)
                    .map(|(_, day)| day.actual_cost)
                    .sum::<u128>();
                if summary {
                    total.forecast += u128::from(row.total);
                }
            }
            if !summary {
                total.forecast += schedule
                    .resources
                    .task_totals
                    .get(&task.id)
                    .map_or(0, |&(_, cost)| cost);
            }
            let saved_fixed = saved.and_then(|saved| saved.fixed_costs.get(&task.id));
            let mut progress_used = None;
            let had_child_baselines = total.baselined_rows != 0;
            if total.baselined_rows == 0
                && let Some(saved) = saved
                && let Some(row) = saved.tasks.get(&task.id)
            {
                let progress = if summary {
                    None
                } else {
                    Some(if !timing.active {
                        0
                    } else if method == EarnedValueMethod::PhysicalPercentComplete {
                        physical.unwrap_or_default()
                    } else {
                        duration_percent
                    })
                };
                total.baselined_rows = 1;
                total.budget = Some(row.usage.cost);
                let assignments = saved.assignments.get(&task.id);
                total.planned = planned_value(row, assignments, end);
                if row.usage.cost == 0 {
                    total.earned = Some(0);
                } else if let Some((earned, is_estimate)) = progress.and_then(|percent| {
                    crate::earned_curve::earned_cost(
                        plan,
                        task.id,
                        row,
                        assignments,
                        saved_fixed,
                        percent,
                    )
                }) {
                    total.earned = Some(earned);
                    total.earned_is_estimate = is_estimate;
                }
                progress_used = progress;
            }
            if summary && let Some(fixed) = saved_fixed {
                total.add_fixed_baseline(fixed, duration_percent, end, !had_child_baselines);
            }
            let total = *total;
            tasks.push(TaskEarnedValue {
                values: total.values(comparable),
                progress_used,
            });
            totals[parent].add(total);
        }
        tasks.reverse();
        let root = plan.tasks.len();
        let mut project = totals[root];
        let project_id = TaskId(0);
        if let Some(row) = fixed.get(&project_id) {
            project.forecast += u128::from(row.total);
            project.actual += row
                .daily
                .range(..=through)
                .map(|(_, day)| day.actual_cost)
                .sum::<u128>();
        }
        if let Some(fixed) = saved.and_then(|saved| saved.fixed_costs.get(&project_id)) {
            let (done, weight) = progress[root];
            project.add_fixed_baseline(
                fixed,
                done.checked_div(weight).unwrap_or(0) as u8,
                end,
                false,
            );
        }
        // A shared purchase earns its saved value once, upon receipt. Keep it
        // at project level so it never changes individual tasks' progress.
        let purchases = &schedule.procurement;
        project.forecast += purchases.total_price.cents;
        project.actual += purchases
            .daily
            .range(..=through)
            .map(|(_, day)| day.actual.cents)
            .sum::<u128>();
        if let Some(budget) = saved.and_then(|saved| saved.procurement.as_ref()) {
            let costs = budget.project_costs(&plan.procurement);
            let mut earned = Some(0u128);
            for item in plan.procurement.items() {
                if item
                    .details
                    .received_date
                    .is_some_and(|date| date <= through)
                    && budget.lines.contains_key(&item.id)
                {
                    if let Some(&amount) = costs.get(&item.id) {
                        earned = earned.and_then(|total| total.checked_add(amount));
                    } else if budget.purchases.is_empty() && budget.lines[&item.id].cents > 0 {
                        // A legacy BOM whose quantities no longer reconcile.
                        earned = None;
                    }
                }
            }
            project.add(Totals {
                baselined_rows: 1,
                budget: Some(budget.total.cents),
                planned: Some(
                    budget
                        .daily
                        .range(..=through)
                        .map(|(_, price)| price.cents)
                        .sum(),
                ),
                earned,
                ..Default::default()
            });
        }
        Self {
            through,
            slot,
            baseline_currency: saved.map(|saved| saved.currency.clone()),
            actual_currency: plan.resources.currency.clone(),
            baselined_rows: project.baselined_rows,
            project: project.values(comparable),
            tasks,
        }
    }
}

fn planned_value(
    row: &BaselineTask,
    assignments: Option<&BTreeMap<crate::ResourceId, BaselineAssignment>>,
    end: NaiveDateTime,
) -> Option<u128> {
    if row.usage.period_sums().1 == Some(row.usage.cost) {
        return cost_through(&row.usage.periods, end);
    }
    if row.usage.cost == 0 || row.finish.is_some_and(|finish| finish < end) {
        return Some(row.usage.cost);
    }
    if row.start.is_some_and(|start| start >= end) {
        return Some(0);
    }
    let mut budget = 0u128;
    let mut planned = 0u128;
    for assignment in assignments?.values() {
        budget = budget.checked_add(assignment.usage.cost)?;
        let amount = if assignment.usage.period_sums().1 == Some(assignment.usage.cost) {
            cost_through(&assignment.usage.periods, end)?
        } else if assignment.finish.is_some_and(|finish| finish < end) {
            assignment.usage.cost
        } else if assignment.start.is_some_and(|start| start >= end) {
            0
        } else {
            return None;
        };
        planned = planned.checked_add(amount)?;
    }
    (budget == row.usage.cost).then_some(planned)
}

fn cost_through(periods: &[BaselinePeriod], end: NaiveDateTime) -> Option<u128> {
    let mut incurred = 0u128;
    for period in periods {
        if let BaselineAmount::Cost(cost) = period.amount {
            if period.finish <= end {
                incurred = incurred.checked_add(cost)?;
            } else if period.start < end {
                // An imported period may straddle the report date with no finer breakdown.
                return None;
            }
        }
    }
    Some(incurred)
}

fn duration_progress(
    plan: &Plan,
    calendar: &Timetable<'_>,
    timing: &Timing,
    end: NaiveDateTime,
    through: NaiveDate,
) -> u8 {
    let percent = timing.percent_complete;
    let Some(actual_start) = timing.actual_start else {
        return if timing.start.date <= through {
            percent
        } else {
            0
        };
    };
    if percent == 0 || actual_start.date > through {
        return 0;
    }
    if timing
        .actual_finish
        .is_some_and(|finish| finish.date <= through)
        || timing
            .remaining_start
            .is_some_and(|start| start.date <= through)
    {
        return percent;
    }
    let Some(settings) = plan.resources.tasks.get(&timing.task) else {
        return percent;
    };
    let actual_minutes = if settings.planning.actual_finish.is_some()
        || settings.planning.remaining_duration.is_some()
        || settings.planning.percent_complete.is_some()
    {
        if timing.duration_basis == DurationBasis::Elapsed {
            (end - actual_start.datetime()).num_minutes().max(0) as u64
        } else {
            calendar
                .work_between(
                    calendar.minute(actual_start.datetime()),
                    calendar.minute(end),
                    Some(settings),
                )
                .unwrap_or_default()
        }
    } else {
        crate::resource_schedule::posted_duration_by_day(settings, through)
            .values()
            .sum()
    };
    (actual_minutes.saturating_mul(100) / timing.duration.minutes().max(1)).min(u64::from(percent))
        as u8
}
