use super::{COST_SCALE, round};
use crate::{
    Accrual, AssignmentTiming, BaselineCostSpan, BaselineWindow, CompletedActualCost, Plan,
    ResourceSchedule, SchedulePoint, Timing,
};
use chrono::{NaiveDate, NaiveTime};
use std::collections::BTreeMap;

pub(super) fn apply(plan: &Plan, tasks: &[Timing], resources: &mut ResourceSchedule) {
    if resources.assignments.is_empty() {
        return;
    }
    let tasks: BTreeMap<_, _> = tasks.iter().map(|row| (row.task, row)).collect();
    for row in resources.assignments.values_mut().flatten() {
        let timing = tasks[&row.task];
        row.completed = timing.active
            && timing.scheduled
            && row.remaining_work.is_zero()
            && (timing.percent_complete == 100
                || row.actual_finish.is_some()
                || !row.actual_work.is_zero());
        if !row.completed || plan.resources.manual_actual_costs {
            continue;
        }
        let Some(cost) = plan.resources.tasks[&row.task]
            .planning
            .assignments
            .get(&row.resource)
            .and_then(|details| details.completed_actual_cost.as_ref())
        else {
            continue;
        };
        let previous = (row.cost, row.actual_cost);
        replace(
            row,
            timing,
            plan.resources.pool[&row.resource].planning.accrual,
            cost,
        );
        resources.total_cost = resources.total_cost - previous.0 + row.cost;
        resources.actual_cost = resources.actual_cost - previous.1 + row.actual_cost;
        let total = &mut resources.task_totals.get_mut(&row.task).unwrap().1;
        *total = *total - previous.0 + row.cost;
        let actual = &mut resources
            .task_progress
            .get_mut(&row.task)
            .unwrap()
            .actual_cost;
        *actual = *actual - previous.1 + row.actual_cost;
    }
}

fn replace(
    row: &mut AssignmentTiming,
    timing: &Timing,
    accrual: Accrual,
    cost: &CompletedActualCost,
) {
    let start = row
        .actual_start
        .or(timing.actual_start)
        .unwrap_or(row.start);
    let finish = row
        .actual_finish
        .or(row.actual_stop)
        .or(timing.actual_finish)
        .unwrap_or(row.finish);
    let (dates, undated, overtime, charge_at) = match cost {
        CompletedActualCost::Total {
            cents,
            overtime_cents,
        } => {
            let amount = u128::from(*cents);
            let (dates, charge_at) = match accrual {
                Accrual::Start => (BTreeMap::from([(start.date, amount)]), Some(start)),
                Accrual::Finish => (BTreeMap::from([(finish.date, amount)]), Some(finish)),
                Accrual::Prorated => {
                    let weights = if row.daily.values().any(|day| day.actual_cost != 0) {
                        spread(row, amount, |day| day.actual_cost)
                    } else {
                        spread(row, amount, |day| day.actual.minutes().into())
                    };
                    if weights.is_empty() {
                        (BTreeMap::from([(finish.date, amount)]), Some(finish))
                    } else {
                        (weights, None)
                    }
                }
            };
            let overtime = overtime_cents.map_or(row.actual_overtime_cost.min(amount), u128::from);
            (dates, 0, overtime, charge_at)
        }
        CompletedActualCost::Timephased(costs) => (
            costs
                .by_date
                .iter()
                .map(|(&date, &cents)| (date, u128::from(cents)))
                .collect(),
            costs.undated,
            u128::from(costs.overtime),
            None,
        ),
    };
    for day in row.daily.values_mut() {
        day.actual_cost = 0;
        day.cost = 0;
    }
    row.cost_spans.clear();
    let mut total = u128::from(undated);
    for (date, amount) in dates.into_iter().filter(|&(_, amount)| amount != 0) {
        let day = row.daily.entry(date).or_default();
        day.actual_cost = amount;
        day.cost = amount;
        total += amount;
        let at = charge_at.map_or(date.and_time(NaiveTime::MIN), SchedulePoint::datetime);
        row.cost_spans.push(BaselineCostSpan {
            window: BaselineWindow {
                start: at,
                finish: at,
            },
            scaled_cost: amount * COST_SCALE,
        });
    }
    row.daily.retain(|_, day| *day != Default::default());
    row.cost = total;
    row.actual_cost = total;
    row.undated_actual_cost = undated;
    row.actual_overtime_cost = overtime;
    row.overtime_cost = overtime;
    row.remaining_overtime_cost = 0;
}

fn spread(
    row: &AssignmentTiming,
    amount: u128,
    weight: impl Fn(&crate::DailyUsage) -> u128,
) -> BTreeMap<NaiveDate, u128> {
    let total: u128 = row.daily.values().map(&weight).sum();
    if total == 0 {
        return BTreeMap::new();
    }
    let mut used = 0;
    let mut spent = 0;
    row.daily
        .iter()
        .filter_map(|(&date, day)| {
            used += weight(day);
            let accrued = round(amount * used, total);
            let daily = accrued - spent;
            spent = accrued;
            (daily != 0).then_some((date, daily))
        })
        .collect()
}
