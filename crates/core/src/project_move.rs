use crate::{ConstraintKind, Plan, PlanError, Schedule, TaskId, TaskSplit, planning::valid_date};
use chrono::{NaiveDate, NaiveDateTime, TimeDelta};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MoveProject {
    pub date: NaiveDate,
    pub move_deadlines: bool,
}

/// Existing dates that intentionally stay fixed during an in-place move.
pub fn fixed_dates(plan: &Plan, schedule: &Schedule) -> BTreeMap<TaskId, &'static str> {
    let recurring: BTreeSet<_> = plan
        .recurring_tasks
        .values()
        .flat_map(|series| series.occurrences.values().copied())
        .collect();
    plan.tasks
        .iter()
        .zip(&schedule.rows)
        .filter_map(|(task, timing)| {
            let id = task.id;
            let tracked = timing.actual_start.is_some()
                || timing.actual_finish.is_some()
                || schedule
                    .resources
                    .task_progress
                    .get(&id)
                    .is_some_and(|row| {
                        !row.actual_work.is_zero()
                            || !row.actual_overtime_work.is_zero()
                            || row.actual_cost != 0
                    });
            let reason = if tracked {
                "Posted progress"
            } else if plan.constraint(id).is_some_and(|constraint| {
                matches!(
                    constraint.kind,
                    ConstraintKind::MustStart | ConstraintKind::MustFinish
                )
            }) {
                "Fixed date constraint"
            } else if recurring.contains(&id) {
                "Recurring task dates"
            } else {
                return None;
            };
            Some((id, reason))
        })
        .collect()
}

pub(crate) fn apply(
    plan: &mut Plan,
    schedule: &Schedule,
    options: MoveProject,
) -> Result<(), PlanError> {
    if !valid_date(options.date) {
        return Err(PlanError::Invalid(
            "The new project anchor is outside the supported calendar range.".into(),
        ));
    }
    let from = plan.finish_anchor.map_or(plan.start, |at| at.date());
    let delta = options.date - from;
    if delta.is_zero() {
        return Ok(());
    }
    let protected = fixed_dates(plan, schedule);
    if let Some(finish) = plan.finish_anchor.as_mut() {
        *finish = shift(*finish, delta)?;
    } else {
        plan.start = options.date;
    }
    plan.resources.leveled = false;
    for (&id, rules) in &mut plan.task_rules {
        rules.leveling_delay_minutes = 0;
        if options.move_deadlines {
            rules.deadline = rules.deadline.map(|at| shift(at, delta)).transpose()?;
        }
        if protected.contains_key(&id) {
            continue;
        }
        if let Some(constraint) = rules.constraint.as_mut() {
            constraint.at = shift(constraint.at, delta)?;
        }
        if let Some(manual) = rules.manual.as_mut() {
            for finish in [false, true] {
                if let Some(at) = manual.date(finish) {
                    manual.set_date(finish, Some(shift(at, delta)?));
                }
            }
        }
    }
    for (&id, row) in &mut plan.resources.tasks {
        let planning = &mut row.planning;
        planning.leveling_splits.clear();
        let movable = !protected.contains_key(&id);
        if movable {
            planning.manual_start = planning
                .manual_start
                .map(|at| shift(at, delta))
                .transpose()?;
            planning.manual_finish = planning
                .manual_finish
                .map(|at| shift(at, delta))
                .transpose()?;
            shift_splits(&mut planning.splits, delta)?;
        }
        for assignment in planning.assignments.values_mut() {
            assignment.leveling_delay_minutes = 0;
            assignment.leveling_splits.clear();
            if movable {
                shift_splits(&mut assignment.splits, delta)?;
            }
        }
    }
    Ok(())
}

fn shift(at: NaiveDateTime, delta: TimeDelta) -> Result<NaiveDateTime, PlanError> {
    at.checked_add_signed(delta)
        .filter(|next| valid_date(next.date()))
        .ok_or_else(|| {
            PlanError::Invalid(
                "Moving the project would put a task date outside the supported range.".into(),
            )
        })
}

fn shift_splits(splits: &mut [TaskSplit], delta: TimeDelta) -> Result<(), PlanError> {
    for split in splits {
        split.pause = shift(split.pause, delta)?;
        split.resume = shift(split.resume, delta)?;
    }
    Ok(())
}
