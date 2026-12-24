use super::{
    Element, children, duration_minutes, duration_seconds, element, planning, rates, resources,
    timephased, timestamp, value,
};
use anyhow::{Context, Result, ensure};
use jacaplan_core::{
    ActualWork, AssignmentProgress, AssignmentTiming, Plan, ResourceId, ResourceKind, Schedule,
    TaskId, Timing, WorkDuration, WorkingTime,
};
use std::collections::BTreeSet;

pub(super) fn tracked(node: Element<'_, '_>) -> bool {
    ["ActualStart", "ActualFinish"]
        .into_iter()
        .any(|field| value(node, field).is_some_and(|date| !date.eq_ignore_ascii_case("NA")))
        || tracked_work(node)
}

pub(super) fn tracked_work(node: Element<'_, '_>) -> bool {
    ["ActualWork", "ActualOvertimeWork", "RemainingOvertimeWork"]
        .into_iter()
        .any(|field| value(node, field).is_some_and(|text| duration_seconds(text) != Some(0)))
        || children(node, "TimephasedData")
            .any(|period| matches!(value(period, "Type"), Some("2" | "3")))
}

/// Some exports use Resume for the first remaining work of a new assignment.
pub(super) fn planned_resume(node: Element<'_, '_>) -> Result<Option<chrono::NaiveDateTime>> {
    if planning::date(node, "Stop")?.is_some() {
        return Ok(None);
    }
    let start = planning::date(node, "Start")?;
    Ok(planning::date(node, "Resume")?.filter(|&at| start == Some(at)))
}

fn work(node: Element<'_, '_>, field: &'static str) -> Result<Option<WorkDuration>> {
    value(node, field)
        .map(|text| {
            duration_minutes(text)
                .map(WorkDuration::from_minutes)
                .with_context(|| format!("{field} must be a whole work minute"))
        })
        .transpose()
}

fn read(
    node: Element<'_, '_>,
    calendar: &WorkingTime<'_>,
    task: TaskId,
    resource: ResourceId,
) -> Result<AssignmentProgress> {
    let source_work = work(node, "ActualWork")?;
    let source_overtime = work(node, "ActualOvertimeWork")?;
    let posted = timephased::PostedWork::read(
        node,
        calendar,
        task,
        resource,
        source_work.map(WorkDuration::minutes),
        source_overtime.map(WorkDuration::minutes),
    )?;
    let mut actual = posted.days;
    let mut actual_start = planning::date(node, "ActualStart")?;
    let actual_finish = planning::date(node, "ActualFinish")?;
    let mut actual_stop = planning::date(node, "Stop")?;
    let resume = if actual_finish.is_none() {
        planning::date(node, "Resume")?
    } else {
        None
    };
    let count = |part: fn(&ActualWork) -> WorkDuration| {
        actual
            .values()
            .try_fold(0u64, |total, day| total.checked_add(part(day).minutes()))
            .context("Timephased actual work exceeds the supported range")
    };
    let recorded_regular = count(|day| day.regular)?;
    let recorded_overtime = count(|day| day.overtime)?;
    let overtime = source_overtime.map_or(recorded_overtime, WorkDuration::minutes);
    let total = match source_work {
        Some(work) => work.minutes(),
        None => recorded_regular
            .checked_add(overtime)
            .context("Actual work exceeds the supported range")?,
    };
    let regular = total
        .checked_sub(overtime)
        .context("Actual overtime exceeds actual work")?;
    for (reported, recorded, is_overtime) in [
        (regular, recorded_regular, false),
        (overtime, recorded_overtime, true),
    ] {
        if reported == recorded {
            continue;
        }
        let single_day = actual_start
            .zip(actual_finish.or(actual_stop))
            .filter(|(first, last)| first.date() == last.date());
        ensure!(
            recorded == 0 && single_day.is_some(),
            "Source actual work does not match its timephased work totals"
        );
        let target = actual.entry(single_day.unwrap().0.date()).or_default();
        if is_overtime {
            target.overtime = WorkDuration::from_minutes(reported);
        } else {
            target.regular = WorkDuration::from_minutes(reported);
        }
    }
    if total != 0 && actual_start.is_none() {
        actual_start = posted.first;
    }
    if total != 0 && actual_stop.is_none() && actual_finish.is_none() {
        actual_stop = posted.last;
    }
    Ok(AssignmentProgress {
        actual,
        actual_start,
        actual_stop,
        actual_finish,
        resume,
        remaining: work(node, "RemainingWork")?,
        overtime: work(node, "RemainingOvertimeWork")?.unwrap_or_default(),
        ..Default::default()
    })
}

pub(super) fn apply(plan: &mut Plan, nodes: &resources::AssignmentNodes<'_, '_>) -> Result<()> {
    let mut work_nodes = nodes
        .iter()
        .filter(|&(&(resource, task), &node)| {
            plan.resources.pool[&resource].kind == ResourceKind::Work
                && (tracked(node)
                    || value(node, "RemainingWork").is_some()
                    || plan.resources.tasks[&task]
                        .planning
                        .assignments
                        .get(&resource)
                        .is_some_and(|detail| {
                            !detail.contour.is_flat() && value(node, "Work").is_some()
                        })
                    || plan.resources.tasks[&task]
                        .planning
                        .has_assignment_leveling()
                        && value(node, "Work").is_some())
        })
        .peekable();
    if work_nodes.peek().is_none() {
        return Ok(());
    }
    let calendar = WorkingTime::new(plan)?;
    let mut updates = Vec::new();
    for (&(resource, task), &node) in work_nodes {
        let input = &plan.resources.tasks[&task].planning.assignments;
        let contoured = input
            .get(&resource)
            .is_some_and(|detail| !detail.contour.is_flat());
        let progress = if tracked(node) {
            read(node, &calendar, task, resource).and_then(|mut progress| {
                if contoured
                    && progress.remaining.is_none()
                    && let Some(total) = work(node, "Work")?
                {
                    let actual: u64 = progress
                        .actual
                        .values()
                        .map(|entry| entry.regular.minutes() + entry.overtime.minutes())
                        .sum();
                    progress.remaining = Some(WorkDuration::from_minutes(
                        total.minutes().saturating_sub(actual),
                    ));
                }
                Ok(progress)
            })
        } else {
            let remaining = work(node, "RemainingWork").and_then(|remaining| {
                if remaining.is_some() {
                    Ok(remaining)
                } else {
                    work(node, "Work")
                }
            });
            remaining.and_then(|remaining| {
                Ok(AssignmentProgress {
                    remaining,
                    resume: planned_resume(node)?,
                    ..Default::default()
                })
            })
        }
        .with_context(|| format!("Assignment of resource #{resource} to task #{task}"))?;
        updates.push((resource, task, progress));
    }
    for (resource, task, mut progress) in updates {
        let details = plan
            .resources
            .tasks
            .get_mut(&task)
            .unwrap()
            .planning
            .assignments
            .entry(resource)
            .or_default();
        progress.actual_costs = details.actual_costs.take();
        progress.rate_table = details.rate_table;
        progress.contour = details.contour;
        progress.start_delay_minutes = details.start_delay_minutes;
        progress.leveling_delay_minutes = details.leveling_delay_minutes;
        *details = progress;
    }
    Ok(())
}

pub(super) fn retain_work_for_assignment_timing(
    plan: &mut Plan,
    nodes: &resources::AssignmentNodes<'_, '_>,
    profiles: &timephased::Profiles,
) -> Result<()> {
    let timed: BTreeSet<_> = plan
        .resources
        .tasks
        .iter()
        .filter_map(|(&task, settings)| {
            settings
                .planning
                .assignments
                .values()
                .any(AssignmentProgress::has_assignment_timing)
                .then_some(task)
        })
        .collect();
    for (&(resource, task), &node) in nodes {
        if !timed.contains(&task) || plan.resources.pool[&resource].kind != ResourceKind::Work {
            continue;
        }
        let settings = plan.resources.tasks.get_mut(&task).unwrap();
        let details = settings.planning.assignments.entry(resource).or_default();
        if details.remaining.is_none() && details.work_profile.is_none() {
            details.remaining = if let Some(profile) = profiles.get(&(task, Some(resource))) {
                Some(profile.remaining_work()?)
            } else if !tracked(node) {
                work(node, "Work")?
            } else {
                None
            };
        }
    }
    Ok(())
}

pub(super) fn percentage(actual: WorkDuration, total: WorkDuration) -> u64 {
    if total.is_zero() {
        0
    } else {
        (actual.minutes() * 100 + total.minutes() / 2) / total.minutes()
    }
}

pub(super) fn verify_task(
    node: Element<'_, '_>,
    timing: &Timing,
    schedule: &Schedule,
    issues: &mut BTreeSet<String>,
) -> Result<()> {
    let task = timing.task;
    let progress = schedule
        .resources
        .task_progress
        .get(&task)
        .copied()
        .unwrap_or_default();
    for (field, calculated) in [
        ("ActualWork", progress.actual_work),
        ("RemainingWork", progress.remaining_work),
        ("OvertimeWork", progress.overtime_work),
        ("ActualOvertimeWork", progress.actual_overtime_work),
        (
            "RemainingOvertimeWork",
            difference(progress.overtime_work, progress.actual_overtime_work),
        ),
    ] {
        if work(node, field)?.is_some_and(|source| source != calculated) {
            issues.insert(format!(
                "Task #{task}: source {field} differs from recalculated {calculated}"
            ));
        }
    }
    verify_percentage(
        node,
        progress.actual_work,
        WorkDuration::from_minutes(
            progress.actual_work.minutes() + progress.remaining_work.minutes(),
        ),
        &format!("Task #{task}"),
        issues,
    );
    if rates::cost(node, "ActualCost")?.is_some_and(|source| source != progress.actual_cost) {
        issues.insert(format!(
            "Task #{task}: source actual cost differs from recalculated cost"
        ));
    }
    if tracked(node) {
        for (field, date) in [
            ("Stop", progress.actual_stop),
            ("Resume", timing.remaining_start.or(timing.actual_finish)),
        ] {
            if let Some(date) = date
                && planning::date(node, field)?.is_some_and(|source| date.datetime() != source)
            {
                issues.insert(format!(
                    "Task #{task}: source {field} differs from recalculated progress"
                ));
            }
        }
    }
    Ok(())
}

fn difference(total: WorkDuration, actual: WorkDuration) -> WorkDuration {
    WorkDuration::from_minutes(total.minutes() - actual.minutes())
}

fn verify_percentage(
    node: Element<'_, '_>,
    actual: WorkDuration,
    total: WorkDuration,
    label: &str,
    issues: &mut BTreeSet<String>,
) {
    if let Some(source) = value(node, "PercentWorkComplete") {
        let expected = percentage(actual, total);
        if source.parse::<u64>() != Ok(expected) {
            issues.insert(format!(
                "{label}: source PercentWorkComplete differs from recalculated {expected}%"
            ));
        }
    }
}

pub(super) fn verify(
    node: Element<'_, '_>,
    row: &AssignmentTiming,
    label: &str,
    issues: &mut BTreeSet<String>,
) -> Result<()> {
    let remaining_overtime = difference(row.overtime_work, row.actual_overtime_work);
    for (field, calculated) in [
        ("ActualWork", row.actual_work),
        ("RemainingWork", row.remaining_work),
        ("OvertimeWork", row.overtime_work),
        ("ActualOvertimeWork", row.actual_overtime_work),
        ("RemainingOvertimeWork", remaining_overtime),
    ] {
        if work(node, field)?.is_some_and(|source| source != calculated) {
            issues.insert(format!(
                "{label}: source {field} differs from recalculated {calculated}"
            ));
        }
    }
    for (field, point) in [
        ("ActualStart", row.actual_start),
        ("Stop", row.actual_stop),
        ("ActualFinish", row.actual_finish),
    ] {
        if tracked(node)
            && planning::date(node, field)?
                .is_some_and(|source| point.is_none_or(|point| point.datetime() != source))
        {
            issues.insert(format!(
                "{label}: source {field} differs from recalculated progress"
            ));
        }
    }
    if tracked(node)
        && row.actual_finish.is_none()
        && let Some(resume) = planning::date(node, "Resume")?
        && row
            .remaining_work_segments
            .first()
            .is_some_and(|(from, _, _)| from.datetime() != resume)
    {
        issues.insert(format!(
            "{label}: source Resume differs from recalculated work"
        ));
    }
    if rates::cost(node, "ActualCost")?.is_some_and(|source| source != row.actual_cost) {
        issues.insert(format!(
            "{label}: source actual cost differs from recalculated cost"
        ));
    }
    for (field, cost) in [
        ("OvertimeCost", row.overtime_cost),
        ("ActualOvertimeCost", row.actual_overtime_cost),
        ("RemainingOvertimeCost", row.remaining_overtime_cost),
        ("RemainingCost", row.cost.saturating_sub(row.actual_cost)),
    ] {
        if rates::cost(node, field)?.is_some_and(|source| source != cost) {
            issues.insert(format!(
                "{label}: source {field} differs from recalculated cost"
            ));
        }
    }
    verify_percentage(node, row.actual_work, row.work, label, issues);
    Ok(())
}

pub(super) fn has_actual_fields(
    row: &AssignmentTiming,
    details: Option<&AssignmentProgress>,
) -> bool {
    row.actual_start.is_some()
        || row.actual_finish.is_some()
        || !row.actual_work.is_zero()
        || row.actual_overtime_cost != 0
        || details.is_some_and(|details| details.resume.is_some() || !details.overtime.is_zero())
}

pub(super) fn write_actual(
    xml: &mut String,
    row: &AssignmentTiming,
    details: Option<&AssignmentProgress>,
) {
    if !has_actual_fields(row, details) {
        return;
    }
    element(
        xml,
        6,
        "PercentWorkComplete",
        percentage(row.actual_work, row.work),
    );
    element(xml, 6, "ActualCost", row.actual_cost);
    if let Some(finish) = row.actual_finish {
        element(xml, 6, "ActualFinish", timestamp(finish));
    }
    if row.actual_overtime_cost != 0 || !row.actual_overtime_work.is_zero() {
        element(xml, 6, "ActualOvertimeCost", row.actual_overtime_cost);
    }
    if !row.actual_overtime_work.is_zero() {
        element(
            xml,
            6,
            "ActualOvertimeWork",
            resources::xml_duration(row.actual_overtime_work),
        );
    }
    if let Some(start) = row.actual_start {
        element(xml, 6, "ActualStart", timestamp(start));
    }
    element(
        xml,
        6,
        "ActualWork",
        resources::xml_duration(row.actual_work),
    );
}
