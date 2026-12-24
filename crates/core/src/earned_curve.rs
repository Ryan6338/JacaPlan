use crate::{
    AssignmentTiming, BaselineAmount, BaselineAssignment, BaselineCostCurve, BaselineFixedCost,
    BaselineTask, BaselineUsage, BaselineWindow, DurationBasis, Plan, ResourceId, TaskId,
    TaskSplit, Timing, planning::MINUTES_PER_CALENDAR_DAY, resource_schedule::COST_SCALE,
    rules::valid_minute, timetable::Timetable,
};
use chrono::{NaiveDateTime, NaiveTime, TimeDelta};
use std::{collections::BTreeMap, ops::Range};

pub(crate) fn capture(
    plan: &Plan,
    timing: &Timing,
    rows: &[&AssignmentTiming],
) -> Option<BaselineCostCurve> {
    if rows.iter().any(|row| row.undated_actual_cost != 0) {
        return None;
    }
    let assignments = rows
        .iter()
        .filter(|row| !row.cost_spans.is_empty())
        .map(|row| (row.resource, row.cost_spans.clone()))
        .collect::<BTreeMap<_, _>>();
    if assignments.is_empty() {
        return None;
    }
    Some(BaselineCostCurve {
        duration_windows: scheduled_windows(plan, timing, rows).unwrap_or_default(),
        assignments,
    })
}

pub(crate) fn scheduled_windows(
    plan: &Plan,
    timing: &Timing,
    rows: &[&AssignmentTiming],
) -> Option<Vec<BaselineWindow>> {
    let actual_minutes = timing.actual_duration.minutes();
    let mut windows = Vec::new();
    if actual_minutes > 0 {
        let start = timing.actual_start?.datetime();
        let finish = timing
            .actual_finish
            .or(timing.remaining_start)
            .unwrap_or(timing.finish)
            .datetime();
        let settings = plan.resources.tasks.get(&timing.task);
        let posted_by_day = settings
            .filter(|settings| {
                timing.actual_finish.is_none()
                    && settings.planning.remaining_duration.is_none()
                    && settings.planning.percent_complete.is_none()
            })
            .map(|settings| {
                crate::resource_schedule::posted_duration_by_day(settings, chrono::NaiveDate::MAX)
            });
        if let Some(posted_by_day) = posted_by_day {
            for (date, minutes) in posted_by_day {
                let beginning = start.max(date.and_time(NaiveTime::MIN));
                let end = finish.min(date.succ_opt()?.and_time(NaiveTime::MIN));
                let day = calendar_windows(
                    plan,
                    timing.task,
                    timing.duration_basis,
                    beginning,
                    end,
                    &[],
                )?;
                windows.extend(initial_minutes(day, minutes)?);
            }
        } else {
            let candidates =
                calendar_windows(plan, timing.task, timing.duration_basis, start, finish, &[])?;
            windows.extend(initial_minutes(candidates, actual_minutes)?);
        }
    }
    let remaining = timing.remaining_duration.minutes();
    if remaining > 0 {
        let start = timing.remaining_start?.datetime();
        let finish = timing.finish.datetime();
        let forecast = union_windows(
            rows.iter()
                .flat_map(|row| {
                    row.remaining_work_segments
                        .iter()
                        .filter_map(|&(begin, end, _)| {
                            let start = begin.datetime().max(start);
                            let finish = end.datetime().min(finish);
                            (start < finish).then_some(BaselineWindow { start, finish })
                        })
                })
                .collect(),
        );
        let gaps = splits(timing);
        let fixed = plan
            .resources
            .tasks
            .get(&timing.task)
            .is_some_and(|task| task.task_type == crate::TaskType::FixedDuration)
            || timing.manual_finish
            || !timing.duration_basis.is_working();
        let calendar = || {
            [&gaps[..], &[]].into_iter().find_map(|gaps| {
                calendar_windows(
                    plan,
                    timing.task,
                    timing.duration_basis,
                    start,
                    finish,
                    gaps,
                )
                .filter(|spans| minutes(spans) == remaining)
            })
        };
        let delayed_forecast = || {
            let first = forecast.first()?;
            let mut leading = calendar_windows(
                plan,
                timing.task,
                timing.duration_basis,
                start,
                first.start,
                &gaps,
            )?;
            leading.extend(forecast.iter().copied());
            (minutes(&leading) == remaining).then_some(leading)
        };
        if fixed && let Some(calendar) = calendar() {
            windows.extend(calendar);
        } else if minutes(&forecast) == remaining {
            windows.extend(forecast);
        } else {
            windows.extend(delayed_forecast().or_else(calendar)?);
        }
    }
    let windows = union_windows(windows);
    (minutes(&windows) == timing.duration.minutes()).then_some(windows)
}

pub(crate) fn splits(timing: &Timing) -> Vec<TaskSplit> {
    timing
        .split_gaps
        .iter()
        .map(|&(pause, resume)| TaskSplit {
            pause: pause.datetime(),
            resume: resume.datetime(),
        })
        .collect()
}

pub(crate) fn calendar_windows(
    plan: &Plan,
    task: TaskId,
    basis: DurationBasis,
    start: NaiveDateTime,
    finish: NaiveDateTime,
    splits: &[TaskSplit],
) -> Option<Vec<BaselineWindow>> {
    if start >= finish {
        return Some(Vec::new());
    }
    let calendar = Timetable::from_epoch(plan, start.date());
    let start_minute = calendar.minute(start);
    let finish_minute = calendar.minute(finish);
    let breaks: Vec<_> = splits
        .iter()
        .filter_map(|gap| {
            let from = gap.pause.max(start);
            let to = gap.resume.min(finish);
            (from < to).then(|| calendar.minute(from)..calendar.minute(to))
        })
        .collect();
    let ranges = if basis.is_working() {
        calendar
            .work_windows(
                start_minute,
                finish_minute,
                plan.resources.tasks.get(&task),
                &breaks,
            )
            .ok()?
    } else {
        let mut ranges = Vec::<Range<u64>>::new();
        let mut from = start_minute;
        for gap in breaks {
            if from < gap.start {
                ranges.push(from..gap.start);
            }
            from = from.max(gap.end);
        }
        if from < finish_minute {
            ranges.push(from..finish_minute);
        }
        ranges
    };
    ranges
        .into_iter()
        .map(|range| {
            Some(BaselineWindow {
                start: calendar.point(range.start).ok()?.datetime(),
                finish: calendar.point(range.end).ok()?.datetime(),
            })
        })
        .collect()
}

fn minutes(windows: &[BaselineWindow]) -> u64 {
    windows
        .iter()
        .map(|window| (window.finish - window.start).num_minutes() as u64)
        .sum()
}

fn initial_minutes(
    windows: Vec<BaselineWindow>,
    mut remaining: u64,
) -> Option<Vec<BaselineWindow>> {
    let mut result = Vec::new();
    for mut window in windows {
        if remaining == 0 {
            break;
        }
        let covered = ((window.finish - window.start).num_minutes() as u64).min(remaining);
        window.finish = window
            .start
            .checked_add_signed(TimeDelta::minutes(covered as i64))?;
        result.push(window);
        remaining -= covered;
    }
    (remaining == 0).then_some(result)
}

fn union_windows(mut windows: Vec<BaselineWindow>) -> Vec<BaselineWindow> {
    windows.sort_unstable_by_key(|window| window.start);
    let mut union: Vec<BaselineWindow> = Vec::new();
    for window in windows {
        if let Some(last) = union.last_mut().filter(|last| last.finish >= window.start) {
            last.finish = last.finish.max(window.finish);
        } else {
            union.push(window);
        }
    }
    union
}

fn rounding_ratio(amount: u128, numerator: u128, denominator: u128) -> u128 {
    // Splitting off the quotient keeps intermediate amounts bounded even for imported budgets.
    amount / denominator * numerator
        + (amount % denominator * numerator + denominator / 2) / denominator
}

pub(crate) fn valid_curve(row: &BaselineTask, next_resource: u32, fixed: u128) -> bool {
    let Some(curve) = &row.cost_curve else {
        return true;
    };
    let valid_window = |window: &BaselineWindow| {
        valid_minute(window.start) && valid_minute(window.finish) && window.start <= window.finish
    };
    let windows = &curve.duration_windows;
    let within_task = |window: &BaselineWindow| {
        row.start.is_none_or(|start| start <= window.start)
            && row.finish.is_none_or(|finish| window.finish <= finish)
    };
    (windows.is_empty()
        || windows.iter().all(|window| {
            valid_window(window) && window.start < window.finish && within_task(window)
        }) && windows
            .windows(2)
            .all(|pair| pair[0].finish <= pair[1].start)
            && minutes(windows) == row.duration.minutes())
        && curve.assignments.iter().all(|(id, spans)| {
            (1..next_resource).contains(&id.0)
                && spans
                    .iter()
                    .all(|span| valid_window(&span.window) && span.scaled_cost > 0)
        })
        && exact_cost(curve, NaiveDateTime::MAX).and_then(|cost| cost.checked_add(fixed))
            == Some(row.usage.cost)
}

pub(crate) fn earned_fixed_cost(fixed: &BaselineFixedCost, percent: u8) -> (u128, bool) {
    let cents = u128::from(fixed.cents);
    if percent == 0 || percent == 100 {
        return (if percent == 0 { 0 } else { cents }, false);
    }
    match fixed.accrual {
        Some(crate::Accrual::Start) => (cents, false),
        Some(crate::Accrual::Finish) => (0, false),
        accrual => (
            rounding_ratio(cents, u128::from(percent), 100),
            accrual.is_none(),
        ),
    }
}

pub(crate) fn earned_cost(
    plan: &Plan,
    task: TaskId,
    row: &BaselineTask,
    assignments: Option<&BTreeMap<ResourceId, BaselineAssignment>>,
    fixed: Option<&BaselineFixedCost>,
    percent: u8,
) -> Option<(u128, bool)> {
    let cost = row.usage.cost;
    if percent == 0 || percent == 100 || cost == 0 {
        return Some((if percent == 0 { 0 } else { cost }, false));
    }
    let (fixed_cost, fixed_estimate) =
        fixed.map_or((0, false), |fixed| earned_fixed_cost(fixed, percent));
    if fixed.is_some_and(|fixed| u128::from(fixed.cents) == cost) {
        return Some((fixed_cost, fixed_estimate));
    }
    if let Some(curve) = &row.cost_curve
        && let Some(cutoff) = cutoff(&curve.duration_windows, row.duration.minutes(), percent)
    {
        return exact_cost(curve, cutoff).map(|value| (value + fixed_cost, fixed_estimate));
    }

    // Project XML may supply dates and timephased costs without the original
    // working intervals. Use the available calendar only when it accounts for the saved duration.
    let estimate = || Some((rounding_ratio(cost, u128::from(percent), 100), true));
    let Some(windows) = row
        .dates()
        .and_then(|(start, finish)| {
            calendar_windows(plan, task, row.duration_basis, start, finish, &row.splits)
        })
        .filter(|windows| minutes(windows) == row.duration.minutes())
    else {
        return estimate();
    };
    let Some(cutoff) = cutoff(&windows, row.duration.minutes(), percent) else {
        return estimate();
    };
    if let Some(curve) = &row.cost_curve {
        return exact_cost(curve, cutoff).map(|value| (value + fixed_cost, true));
    }
    if row.usage.period_sums().1 == Some(cost) {
        return imported_cost(&row.usage, cutoff, &windows).map(|value| (value, true));
    }
    if let Some(assignments) = assignments {
        let complete = assignments
            .values()
            .all(|row| row.usage.period_sums().1 == Some(row.usage.cost));
        let budget = assignments.values().try_fold(0u128, |sum, assignment| {
            sum.checked_add(assignment.usage.cost)
        });
        if complete && budget == Some(cost) {
            return assignments
                .values()
                .try_fold(0u128, |sum, assignment| {
                    sum.checked_add(imported_cost(&assignment.usage, cutoff, &windows)?)
                })
                .map(|value| (value, true));
        }
    }
    estimate()
}

fn cutoff(windows: &[BaselineWindow], duration: u64, percent: u8) -> Option<NaiveDateTime> {
    let mut remaining = i64::try_from(duration)
        .ok()?
        .checked_mul(600 * i64::from(percent))?;
    for window in windows {
        let elapsed = (window.finish - window.start).num_milliseconds();
        if remaining <= elapsed {
            return window
                .start
                .checked_add_signed(TimeDelta::milliseconds(remaining));
        }
        remaining -= elapsed;
    }
    None
}

fn exact_cost(curve: &BaselineCostCurve, cutoff: NaiveDateTime) -> Option<u128> {
    curve.assignments.values().try_fold(0u128, |total, spans| {
        let subtotal = spans.iter().try_fold(0u128, |sum, span| {
            let start = span.window.start;
            let end = span.window.finish;
            let amount = if end <= cutoff {
                span.scaled_cost
            } else if cutoff <= start {
                0
            } else {
                rounding_ratio(
                    span.scaled_cost,
                    (cutoff - start).num_milliseconds() as u128,
                    (end - start).num_milliseconds() as u128,
                )
            };
            sum.checked_add(amount)
        })?;
        total.checked_add(
            subtotal / COST_SCALE + u128::from(subtotal % COST_SCALE >= COST_SCALE / 2),
        )
    })
}

fn imported_cost(
    usage: &BaselineUsage,
    cutoff: NaiveDateTime,
    windows: &[BaselineWindow],
) -> Option<u128> {
    usage.periods.iter().try_fold(0u128, |sum, period| {
        let BaselineAmount::Cost(cost) = period.amount else {
            return Some(sum);
        };
        if period.finish <= cutoff {
            return sum.checked_add(cost);
        }
        if cutoff <= period.start {
            return Some(sum);
        }
        let length = (period.finish - period.start).num_minutes();
        if length > MINUTES_PER_CALENDAR_DAY as i64 {
            // A single multi-day imported amount gives no reliable allocation within the period.
            return None;
        }
        let overlap = |until| {
            windows
                .iter()
                .skip_while(|window| window.finish <= period.start)
                .take_while(|window| window.start < until)
                .map(|window| {
                    (window.finish.min(until) - window.start.max(period.start))
                        .num_milliseconds()
                        .max(0) as u128
                })
                .sum::<u128>()
        };
        let available = overlap(period.finish);
        if available > 0 {
            sum.checked_add(rounding_ratio(cost, overlap(cutoff), available))
        } else {
            None
        }
    })
}
