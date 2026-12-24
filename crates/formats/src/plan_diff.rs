//! Read-only comparisons of saved schedules and resource definitions.

use jacaplan_core::{Plan, PlanError, ResourceId, Schedule, Session, TaskId};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Identity {
    /// The caller cannot establish common ancestry for IDs used in both files.
    Unverified,
    /// Both files are revisions of the same project.
    SharedIds,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Added,
    Removed,
    Changed,
    Unverified,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Added => "Added",
            Self::Removed => "Removed",
            Self::Changed => "Changed",
            Self::Unverified => "Unverified ID",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entity {
    Project,
    Task(TaskId),
    Resource(ResourceId),
}

impl Entity {
    pub fn label(self) -> String {
        match self {
            Self::Project => "Project".into(),
            Self::Task(id) => format!("Task #{id}"),
            Self::Resource(id) => format!("Resource #{id}"),
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct FieldChange {
    pub field: &'static str,
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Change {
    pub entity: Entity,
    pub kind: Kind,
    pub before: Option<String>,
    pub after: Option<String>,
    pub fields: Vec<FieldChange>,
}

type Fields = Vec<(&'static str, String)>;

pub fn compare(before: &Plan, after: &Plan, identity: Identity) -> Result<Vec<Change>, PlanError> {
    if before == after {
        return Ok(Vec::new());
    }
    let earlier = Schedule::calculate(before)?;
    let later = Schedule::calculate(after)?;
    Ok(compare_scheduled(before, &earlier, after, &later, identity))
}

/// Sessions keep the validated schedule paired with the revision it describes.
pub fn compare_sessions(before: &Session, after: &Session, identity: Identity) -> Vec<Change> {
    if before.plan() == after.plan() {
        return Vec::new();
    }
    compare_scheduled(
        before.plan(),
        before.schedule(),
        after.plan(),
        after.schedule(),
        identity,
    )
}

fn compare_scheduled(
    before: &Plan,
    earlier: &Schedule,
    after: &Plan,
    later: &Schedule,
    identity: Identity,
) -> Vec<Change> {
    let mut changes = Vec::new();
    let left = before.task_indices();
    let right = after.task_indices();
    let task_ids: BTreeSet<_> = left.keys().chain(right.keys()).copied().collect();
    let same_units = before.work_time_units == after.work_time_units
        && before.resources.currency == after.resources.currency;
    for id in task_ids {
        let a = left.get(&id).copied();
        let b = right.get(&id).copied();
        // Compare typed rules (including deadlines and constraints) and timing
        // before allocating formatted fields for each unchanged row.
        if identity == Identity::SharedIds
            && same_units
            && let (Some(i), Some(j)) = (a, b)
            && before.tasks[i] == after.tasks[j]
            && before.task_rules.get(&id) == after.task_rules.get(&id)
            && earlier.rows[i] == later.rows[j]
            && earlier.resources.task_totals.get(&id) == later.resources.task_totals.get(&id)
        {
            continue;
        }
        let old = a.map(|row| task_fields(before, earlier, row));
        let new = b.map(|row| task_fields(after, later, row));
        if let Some(change) = compare_row(Entity::Task(id), old, new, identity) {
            changes.push(change);
        }
    }
    let resources: BTreeSet<_> = before
        .resources
        .pool
        .keys()
        .chain(after.resources.pool.keys())
        .copied()
        .collect();
    for id in resources {
        let old = resource_fields(before, earlier, id);
        let new = resource_fields(after, later, id);
        if let Some(change) = compare_row(Entity::Resource(id), old, new, identity) {
            changes.push(change);
        }
    }
    if changes.is_empty() {
        changes.push(Change {
            entity: Entity::Project,
            kind: Kind::Changed,
            before: None,
            after: Some("Changes outside the compared fields".into()),
            fields: Vec::new(),
        });
    }
    changes
}

fn compare_row(
    entity: Entity,
    before: Option<Fields>,
    after: Option<Fields>,
    identity: Identity,
) -> Option<Change> {
    let kind = match (&before, &after) {
        (Some(_), Some(_)) if identity == Identity::Unverified => Kind::Unverified,
        (Some(a), Some(b)) if a == b => return None,
        (Some(_), Some(_)) => Kind::Changed,
        (Some(_), None) => Kind::Removed,
        (None, Some(_)) => Kind::Added,
        (None, None) => return None,
    };
    let keys = before.as_ref().or(after.as_ref())?;
    let mut fields = Vec::new();
    for (index, &(field, _)) in keys.iter().enumerate() {
        let a = before.as_ref().map(|fields| fields[index].1.clone());
        let b = after.as_ref().map(|fields| fields[index].1.clone());
        fields.push(FieldChange {
            field,
            before: a,
            after: b,
        });
    }
    Some(Change {
        entity,
        kind,
        before: before.and_then(|fields| fields.into_iter().next().map(|field| field.1)),
        after: after.and_then(|fields| fields.into_iter().next().map(|field| field.1)),
        fields,
    })
}

fn task_fields(plan: &Plan, schedule: &Schedule, index: usize) -> Fields {
    let task = &plan.tasks[index];
    let timing = &schedule.rows[index];
    let (work, cost) = schedule
        .resources
        .task_totals
        .get(&task.id)
        .copied()
        .unwrap_or_default();
    vec![
        ("Name", task.name.clone()),
        (
            "Deadline",
            plan.deadline(task.id)
                .map(|at| at.to_string())
                .unwrap_or_default(),
        ),
        (
            "Constraint",
            plan.constraint(task.id)
                .map(|c| format!("{} {}", c.kind, c.at))
                .unwrap_or_default(),
        ),
        ("Milestone", timing.milestone.to_string()),
        ("Estimated", timing.estimated.to_string()),
        ("Outline", timing.outline_number.clone()),
        ("WBS", plan.wbs_code(task.id).unwrap_or_default().to_owned()),
        (
            "Status",
            if !timing.active {
                "Inactive"
            } else if !timing.scheduled {
                "Unscheduled"
            } else {
                "Scheduled"
            }
            .into(),
        ),
        (
            "Predecessors",
            plan.dependencies(task)
                .map(|dependency| {
                    dependency
                        .display_with_units(plan.work_time_units)
                        .to_string()
                })
                .collect::<Vec<_>>()
                .join(", "),
        ),
        (
            "Start",
            if timing.scheduled {
                timing.start.datetime().to_string()
            } else {
                String::new()
            },
        ),
        (
            "Finish",
            if timing.scheduled {
                timing.finish.datetime().to_string()
            } else {
                String::new()
            },
        ),
        ("Duration (minutes)", timing.duration.minutes().to_string()),
        ("Work (minutes)", work.minutes().to_string()),
        ("Cost", money(cost, &plan.resources.currency)),
        ("% Complete", timing.percent_complete.to_string()),
    ]
}

fn resource_fields(plan: &Plan, schedule: &Schedule, id: ResourceId) -> Option<Fields> {
    let resource = plan.resources.pool.get(&id)?;
    let (work, cost) = schedule
        .resources
        .assignments
        .get(&id)
        .into_iter()
        .flatten()
        .fold((0_u64, 0_u128), |(work, cost), row| {
            (work + row.work.minutes(), cost + row.cost)
        });
    Some(vec![
        ("Name", resource.name.clone()),
        ("Type", resource.kind.to_string()),
        ("Group", resource.group.clone()),
        ("Material unit", resource.material_label.clone()),
        (
            "Maximum units",
            format!("{}%", f64::from(resource.max_units) / 100.0),
        ),
        (
            "Standard rate",
            money(u128::from(resource.standard_rate), &plan.resources.currency),
        ),
        (
            "Overtime rate",
            money(
                u128::from(resource.planning.overtime_rate),
                &plan.resources.currency,
            ),
        ),
        (
            "Cost per use",
            money(u128::from(resource.cost_per_use), &plan.resources.currency),
        ),
        (
            "Calendar",
            resource
                .planning
                .base_calendar
                .as_deref()
                .unwrap_or_default()
                .to_owned(),
        ),
        ("Work (minutes)", work.to_string()),
        ("Cost", money(cost, &plan.resources.currency)),
    ])
}

fn money(minor_units: u128, currency: &str) -> String {
    format!(
        "{currency} {}",
        jacaplan_core::display_minor_units(minor_units)
    )
}
