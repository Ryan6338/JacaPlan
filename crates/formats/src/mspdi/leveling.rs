use super::{Element, duration_basis, element, timephased::Profiles, value};
use anyhow::{Context, Result, ensure};
use jacaplan_core::{
    AssignmentAmount, AssignmentTiming, Plan, ResourceId, Schedule, TaskId, TaskSplit, Timing,
    WorkDuration,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

const SPLIT_SOURCES: &str = "jacaplan-leveling-pauses";

#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct SplitSource {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    manual: Vec<TaskSplit>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    task: Vec<TaskSplit>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    assignments: BTreeMap<ResourceId, Vec<TaskSplit>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    manual_assignments: BTreeMap<ResourceId, Vec<TaskSplit>>,
}

pub(super) type SplitSources = BTreeMap<TaskId, SplitSource>;

pub(super) fn split_sources(plan: &Plan, schedule: &Schedule) -> SplitSources {
    let mut sources = SplitSources::new();
    for row in &schedule.rows {
        if !row.leveling_splits.is_empty() {
            sources.entry(row.task).or_default().task = row.leveling_splits.clone();
        }
    }
    for row in schedule.resources.assignments.values().flatten() {
        if !row.leveling_splits.is_empty() {
            sources
                .entry(row.task)
                .or_default()
                .assignments
                .insert(row.resource, row.leveling_splits.clone());
        }
    }
    for (&id, settings) in &plan.resources.tasks {
        let entered = &settings.planning;
        if entered.has_leveling_splits() {
            let source = sources.entry(id).or_default();
            if !entered.leveling_splits.is_empty() {
                source.task = entered.leveling_splits.clone();
            }
            for (&resource, detail) in &entered.assignments {
                if !detail.leveling_splits.is_empty() {
                    source
                        .assignments
                        .insert(resource, detail.leveling_splits.clone());
                }
            }
        }
        if let Some(source) = sources.get_mut(&id) {
            source.manual = entered.splits.clone();
            source.manual_assignments = entered
                .assignments
                .iter()
                .filter(|(_, detail)| !detail.splits.is_empty())
                .map(|(&resource, detail)| (resource, detail.splits.clone()))
                .collect();
        }
    }
    sources
}

pub(super) fn write_split_sources(xml: &mut String, sources: &SplitSources) -> Result<()> {
    if !sources.is_empty() {
        writeln!(
            xml,
            "<?{SPLIT_SOURCES} {}?>",
            serde_json::to_string(sources)?
        )
        .unwrap();
    }
    Ok(())
}

pub(super) fn restore_split_sources(
    root: Element<'_, '_>,
    plan: &mut Plan,
    profiles: &Profiles,
) -> Result<BTreeSet<TaskId>> {
    let Some(marker) =
        super::singleton_instruction(root, SPLIT_SOURCES, "Duplicate JacaPlan leveling pauses")?
    else {
        return Ok(BTreeSet::new());
    };
    let sources: SplitSources =
        serde_json::from_str(marker.value.context("Missing JacaPlan leveling pauses")?)
            .context("Invalid JacaPlan leveling pauses")?;
    let mut restored = BTreeSet::new();
    for (id, source) in sources {
        ensure!(
            !source.task.is_empty() || !source.assignments.is_empty(),
            "Task #{id} has no recorded leveling pauses"
        );
        let settings = plan
            .resources
            .tasks
            .get_mut(&id)
            .with_context(|| format!("Leveling pauses reference missing work on task #{id}"))?;
        let has_profile = |resource| profiles.contains_key(&(id, Some(resource)));
        ensure!(
            settings
                .work_resources()
                .any(|(resource, _)| has_profile(resource))
                && settings.work_resources().all(|(resource, _)| {
                    has_profile(resource)
                        || settings
                            .planning
                            .assignments
                            .get(&resource)
                            .is_some_and(|detail| {
                                detail.remaining.is_some_and(WorkDuration::is_zero)
                            })
                }),
            "Task #{id} has leveling pauses without matching timephased work"
        );
        settings.planning.splits = source.manual;
        settings.planning.leveling_splits = source.task;
        for (is_leveled, assignments) in [
            (true, source.assignments),
            (false, source.manual_assignments),
        ] {
            for (resource, splits) in assignments {
                ensure!(
                    !splits.is_empty()
                        && matches!(
                            settings.assignments.get(&resource),
                            Some(AssignmentAmount::WorkUnits(_))
                        )
                        && has_profile(resource),
                    "Assignment pauses reference missing work for resource #{resource} on task #{id}"
                );
                let detail = settings.planning.assignments.entry(resource).or_default();
                if is_leveled {
                    detail.leveling_splits = splits;
                } else {
                    detail.splits = splits;
                }
            }
        }
        restored.insert(id);
    }
    Ok(restored)
}

pub(super) fn read_delay(node: Element<'_, '_>, from_finish: bool) -> Result<i64> {
    let Some(delay) = value(node, "LevelingDelay") else {
        return Ok(0);
    };
    // Project stores tenths of elapsed minutes for tasks and tenths of working minutes for assignments.
    let tenths = delay.parse::<i64>().context("Invalid LevelingDelay")?;
    if tenths == 0 {
        return Ok(0);
    }
    ensure!(tenths % 10 == 0, "LevelingDelay exceeds minute precision");
    ensure!(
        value(node, "LevelingDelayFormat")
            .and_then(duration_basis)
            .is_some(),
        "LevelingDelay requires a supported duration format"
    );
    ensure!(
        (tenths < 0) == from_finish,
        "LevelingDelay must follow the project schedule direction"
    );
    Ok(tenths / 10)
}

pub(super) fn write_task(xml: &mut String, plan: &Plan, timing: &Timing) {
    let recorded = plan.leveling_delay_minutes(timing.task);
    let delay = if recorded != 0 {
        recorded
    } else {
        timing.leveling_offset_minutes
    };
    write_delay(xml, delay, 4);
}

pub(super) fn write_delay(xml: &mut String, delay: i64, display_format: u8) {
    if delay != 0 {
        element(xml, 6, "LevelingDelay", delay * 10);
        element(xml, 6, "LevelingDelayFormat", display_format);
    }
}

pub(super) fn verify_export(original: &Schedule, imported: &Schedule) -> Result<()> {
    ensure!(
        original
            .rows
            .iter()
            .zip(&imported.rows)
            .all(|(left, right)| {
                let compare_segments = !left.split_gaps.is_empty()
                    || (!left.work_segments.is_empty() && !right.work_segments.is_empty());
                left.split_gaps == right.split_gaps
                    && (!compare_segments || left.work_segments == right.work_segments)
                    && left.leveling_splits == right.leveling_splits
            })
            && assignments_by_id(original) == assignments_by_id(imported),
        "Schedule XML could not preserve all leveled work intervals. Save a native JacaPlan plan to keep them."
    );
    Ok(())
}

fn assignments_by_id(schedule: &Schedule) -> BTreeMap<(ResourceId, TaskId), &AssignmentTiming> {
    schedule
        .resources
        .assignments
        .values()
        .flatten()
        .map(|row| ((row.resource, row.task), row))
        .collect()
}
