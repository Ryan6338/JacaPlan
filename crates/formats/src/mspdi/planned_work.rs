use super::{Element, resources::AssignmentNodes, timephased::Profiles, value};
use anyhow::{Context, Result, ensure};
use jacaplan_core::{
    Plan, PlannedWorkProfile, ResourceId, TaskId, WorkContour, WorkDuration, WorkingTime,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, fmt::Write};

const INSTRUCTION: &str = "jacaplan-planned-work";

#[derive(Serialize, Deserialize)]
struct Profile<T> {
    task: TaskId,
    resource: ResourceId,
    profile: T,
    remaining: Option<WorkDuration>,
}

pub(super) fn write(xml: &mut String, plan: &Plan) -> Result<()> {
    for (&task, settings) in &plan.resources.tasks {
        for (&resource, progress) in &settings.planning.assignments {
            if let Some(profile) = &progress.work_profile {
                let data = serde_json::to_string(&Profile {
                    task,
                    resource,
                    profile,
                    remaining: progress.remaining,
                })?;
                writeln!(xml, "<?{INSTRUCTION} {data}?>").unwrap();
            }
        }
    }
    Ok(())
}

pub(super) fn restore(
    root: Element<'_, '_>,
    plan: &mut Plan,
    nodes: &AssignmentNodes<'_, '_>,
    profiles: &Profiles,
    native_splits: &BTreeSet<TaskId>,
) -> Result<()> {
    let mut recovered = BTreeSet::new();
    for instruction in super::instructions(root, INSTRUCTION) {
        let Profile {
            task,
            resource,
            profile,
            remaining,
        } = serde_json::from_str::<Profile<PlannedWorkProfile>>(
            instruction.value.context("Missing planned work profile")?,
        )
        .context("Invalid planned work profile")?;
        let key = (resource, task);
        ensure!(
            recovered.insert(key),
            "Duplicate planned work profile for resource #{resource}, task #{task}"
        );
        ensure!(
            nodes
                .get(&key)
                .is_some_and(|&node| value(node, "WorkContour") == Some("8")),
            "Planned work profile references a missing edited assignment"
        );
        let detail = plan
            .resources
            .tasks
            .get_mut(&task)
            .unwrap()
            .planning
            .assignments
            .entry(resource)
            .or_default();
        detail.contour = WorkContour::Contoured;
        detail.work_profile = Some(profile);
        detail.remaining = remaining;
    }

    let candidates: Vec<_> = nodes
        .iter()
        .filter_map(|(&(resource, task), &node)| {
            (value(node, "WorkContour") == Some("8")
                && !recovered.contains(&(resource, task))
                && !native_splits.contains(&task))
            .then_some((resource, task, profiles.get(&(task, Some(resource)))?))
        })
        .collect();
    if candidates.is_empty() {
        return Ok(());
    }

    let calendar = WorkingTime::new(plan)?;
    let mut updates = Vec::new();
    for (resource, task, profile) in candidates {
        if let Some((periods, start)) = profile.edited_periods(&calendar, task, resource)? {
            let actual = plan.resources.tasks[&task]
                .planning
                .assignments
                .get(&resource)
                .map_or(0, |detail| {
                    detail
                        .actual
                        .values()
                        .map(|row| row.regular.minutes())
                        .sum()
                });
            updates.push((
                resource,
                task,
                PlannedWorkProfile {
                    periods,
                    posted: WorkDuration::from_minutes(actual),
                },
                start,
            ));
        }
    }
    drop(calendar);
    for (resource, task, profile, start) in updates {
        let detail = plan
            .resources
            .tasks
            .get_mut(&task)
            .unwrap()
            .planning
            .assignments
            .entry(resource)
            .or_default();
        detail.contour = WorkContour::Contoured;
        detail.work_profile = Some(profile);
        detail.resume.get_or_insert(start);
    }
    Ok(())
}
