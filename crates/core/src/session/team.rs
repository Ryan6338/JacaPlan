use super::{Command, apply, find};
use crate::{
    AssignmentAmount, AssignmentProgress, LevelScope, Plan, PlanError, ResourceId, ResourceKind,
    Schedule, TaskId, WorkDuration, planning::ensure,
};
use chrono::{NaiveDateTime, TimeDelta};

pub(super) fn replacement_issue(
    plan: &Plan,
    schedule: &Schedule,
    task: TaskId,
    from: ResourceId,
    to: ResourceId,
) -> Option<&'static str> {
    let Some(index) = plan.index(task) else {
        return Some("Task no longer exists.");
    };
    if from == to
        || !plan
            .resources
            .pool
            .get(&to)
            .is_some_and(|resource| resource.kind == ResourceKind::Work)
    {
        return Some("Choose a different work resource.");
    }
    let timing = &schedule.rows[index];
    if !timing.active
        || !timing.scheduled
        || plan.is_summary(index)
        || timing.percent_complete == 100
        || timing.actual_finish.is_some()
    {
        return Some("Only active and scheduled unfinished work can be reassigned.");
    }
    let assignments = plan.resources.tasks.get(&task);
    if assignments.is_some_and(|row| row.assignments.contains_key(&to)) {
        return Some("The replacement resource is already assigned.");
    }
    if !schedule
        .resources
        .assignments
        .get(&from)
        .is_some_and(|rows| {
            rows.iter()
                .any(|row| row.task == task && !row.completed && !row.remaining_work.is_zero())
        })
    {
        return Some("The original resource has no remaining work on this task.");
    }
    None
}

pub(super) fn move_work(
    plan: &mut Plan,
    schedule: &Schedule,
    task: TaskId,
    source: Option<ResourceId>,
    destination: Option<ResourceId>,
    start: Option<NaiveDateTime>,
    prevent_overallocations: bool,
) -> Result<(), PlanError> {
    let index = find(plan, task)?;
    let timing = &schedule.rows[index];
    ensure(
        timing.active
            && !plan.is_summary(index)
            && timing.percent_complete < 100
            && timing.actual_finish.is_none(),
        "Team Planner can move active, unfinished tasks.",
    )?;
    if start.is_some_and(|at| !crate::rules::valid_minute(at)) {
        return Err(PlanError::DateRange);
    }
    let mut settings = plan.assignment_settings(task);
    let previous = source
        .map(|id| {
            settings
                .assignments
                .get(&id)
                .copied()
                .filter(|amount| amount.kind() == ResourceKind::Work)
                .ok_or_else(|| PlanError::Invalid("The work assignment no longer exists.".into()))
        })
        .transpose()?;
    if source.is_none() {
        ensure(
            settings.work_resources().next().is_none(),
            "The task already has a team assignment.",
        )?;
    }
    if let Some(destination) = destination {
        ensure(
            plan.resources
                .pool
                .get(&destination)
                .is_some_and(|resource| resource.kind == ResourceKind::Work),
            "Choose an existing work resource.",
        )?;
        ensure(
            Some(destination) == source || !settings.assignments.contains_key(&destination),
            "This resource is already assigned to the task.",
        )?;
    }
    if source == destination && start.is_none() {
        return Ok(());
    }
    let row = source.and_then(|id| {
        schedule
            .resources
            .assignments
            .get(&id)?
            .iter()
            .find(|row| row.task == task)
    });
    if row.is_some_and(|row| row.completed) {
        return Err(PlanError::Invalid(
            "Completed assignments keep their recorded dates and resource.".into(),
        ));
    }
    let original = source
        .and_then(|id| settings.planning.assignments.get(&id))
        .cloned()
        .unwrap_or_default();
    let posted = original.has_postings()
        || original.actual_start.is_some()
        || original.actual_stop.is_some()
        || row.is_some_and(|row| !row.actual_work.is_zero());
    ensure(
        !posted || destination.is_some(),
        "Reassign remaining work to another person to keep this assignment's actuals.",
    )?;
    let started = posted || timing.actual_start.is_some();
    let partial_move = start.is_some() && started;
    let remaining = row.map(|row| row.remaining_work);
    let old_resume = row.and_then(|row| {
        row.remaining_work_segments
            .first()
            .map(|(start, _, _)| start.datetime())
    });

    if source != destination {
        if let Some(source) = source {
            if posted {
                ensure(
                    remaining.is_some_and(|work| !work.is_zero()),
                    "The assignment has no remaining work to move.",
                )?;
                let detail = settings.planning.assignments.entry(source).or_default();
                detail.remaining = Some(WorkDuration::ZERO);
                detail.overtime = WorkDuration::ZERO;
                if detail.work_profile.take().is_some() {
                    detail.contour = crate::WorkContour::Flat;
                }
                detail.resume = None;
                detail
                    .splits
                    .retain(|split| old_resume.is_some_and(|start| split.resume <= start));
            } else {
                settings.assignments.remove(&source);
                settings.planning.assignments.remove(&source);
            }
        }
        if let Some(destination) = destination {
            let mut detail = if posted {
                let work_profile = original.work_profile.as_ref().and_then(|profile| {
                    let periods = profile.remaining(
                        original.actual_regular_minutes(),
                        remaining
                            .map(|work| work.minutes().saturating_sub(original.overtime.minutes())),
                    );
                    (!periods.is_empty()).then_some(crate::PlannedWorkProfile {
                        periods,
                        posted: WorkDuration::ZERO,
                    })
                });
                let contour = if work_profile.is_none()
                    && original.contour == crate::WorkContour::Contoured
                {
                    crate::WorkContour::Flat
                } else {
                    original.contour
                };
                AssignmentProgress {
                    remaining,
                    overtime: original.overtime,
                    rate_table: original.rate_table,
                    contour,
                    work_profile,
                    resume: old_resume,
                    splits: original
                        .splits
                        .into_iter()
                        .filter(|split| old_resume.is_some_and(|start| split.pause >= start))
                        .collect(),
                    ..Default::default()
                }
            } else {
                original
            };
            detail.leveling_delay_minutes = 0;
            detail.leveling_splits.clear();
            settings.assignments.insert(
                destination,
                previous.unwrap_or_else(|| {
                    AssignmentAmount::for_resource(&plan.resources.pool[&destination])
                }),
            );
            if detail != AssignmentProgress::default() {
                settings.planning.assignments.insert(destination, detail);
            }
        }
    }

    if let Some(at) = start.filter(|_| partial_move)
        && let Some(destination) = destination
    {
        let last_actual = row
            .and_then(|row| row.actual_stop)
            .or(timing.actual_start)
            .map(|point| point.datetime());
        ensure(
            last_actual.is_none_or(|last| at >= last),
            "Remaining work starts after the recorded actual work.",
        )?;
        let detail = settings
            .planning
            .assignments
            .entry(destination)
            .or_default();
        if let Some(old) = old_resume {
            shift_splits(&mut detail.splits, at - old)?;
        }
        detail.resume = Some(at);
        detail.start_delay_minutes = 0;
        detail.leveling_delay_minutes = 0;
        detail.leveling_splits.clear();
    }
    let work = settings
        .work
        .filter(|_| source.is_some() && destination.is_some());
    let next_task = plan.next_id;
    let next_resource = plan.resources.next_id;
    apply(
        plan,
        Command::SetTaskResources { id: task, settings },
        next_task,
        next_resource,
        schedule,
    )?;
    if let Some(work) = work {
        plan.resources.tasks.entry(task).or_default().work = Some(work);
    }
    if let Some(at) = start.filter(|_| !partial_move) {
        if timing.scheduled {
            let origin = row.map_or(timing.start, |row| row.start).datetime();
            let shift = at - origin;
            if !shift.is_zero() {
                if let Some(settings) = plan.resources.tasks.get_mut(&task) {
                    for detail in settings.planning.assignments.values_mut() {
                        shift_splits(&mut detail.splits, shift)?;
                        detail.resume = detail
                            .resume
                            .map(|date| translated(date, shift))
                            .transpose()?;
                    }
                }
                let task_start = translated(timing.start.datetime(), shift)?;
                apply(
                    plan,
                    Command::MoveTaskBar {
                        id: task,
                        start: task_start,
                    },
                    next_task,
                    next_resource,
                    schedule,
                )?;
            }
        } else {
            apply(
                plan,
                Command::SetTaskDate {
                    id: task,
                    finish: false,
                    at: Some(at),
                },
                next_task,
                next_resource,
                schedule,
            )?;
        }
    }
    if prevent_overallocations {
        let mut options = plan.resources.leveling.clone();
        options.scope = LevelScope::All;
        apply(
            plan,
            Command::ApplyLeveling(options),
            next_task,
            next_resource,
            schedule,
        )?;
    }
    Ok(())
}

fn translated(date: NaiveDateTime, shift: TimeDelta) -> Result<NaiveDateTime, PlanError> {
    date.checked_add_signed(shift)
        .filter(|&date| crate::rules::valid_minute(date))
        .ok_or(PlanError::DateRange)
}

fn shift_splits(splits: &mut [crate::TaskSplit], shift: TimeDelta) -> Result<(), PlanError> {
    for split in splits {
        split.pause = translated(split.pause, shift)?;
        split.resume = translated(split.resume, shift)?;
    }
    Ok(())
}
