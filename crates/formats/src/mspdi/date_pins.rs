use super::{Element, planning};
use anyhow::{Context, Result, ensure};
use chrono::NaiveDateTime;
use jacaplan_core::{
    AssignmentAmount, ConstraintKind, DateConstraint, Plan, ResourceId, Schedule,
    SchedulePlacement, TaskDuration, TaskId, TaskRules, TaskSplit, Timing, WorkDuration,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt::Write};

const METADATA: &str = "jacaplan-task-date-pins";

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Projection {
    Unchanged,
    StartConstraint,
    FinishConstraint,
    Manual,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Pins {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    start: Option<NaiveDateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    finish: Option<NaiveDateTime>,
    duration: TaskDuration,
    projection: Projection,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    task_work: Option<WorkDuration>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    units: BTreeMap<ResourceId, Units>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    splits: Vec<TaskSplit>,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
struct Units {
    entered: u32,
    visible: u64,
}

pub(super) type DatePins = BTreeMap<TaskId, Pins>;

pub(super) fn collect(plan: &Plan, schedule: &Schedule) -> DatePins {
    if !plan
        .resources
        .tasks
        .values()
        .any(|settings| settings.planning.dates_pinned())
    {
        return DatePins::new();
    }
    let visible_units: BTreeMap<_, _> = schedule
        .resources
        .assignments
        .values()
        .flatten()
        .filter_map(|row| row.units.map(|units| ((row.task, row.resource), units)))
        .collect();
    plan.tasks
        .iter()
        .zip(&schedule.rows)
        .filter_map(|(task, timing)| {
            let settings = plan.resources.tasks.get(&task.id)?;
            let planning = &settings.planning;
            if !planning.dates_pinned() {
                return None;
            }
            let projection = if !timing.scheduled || plan.manual_schedule(task.id).is_some() {
                Projection::Unchanged
            } else if plan.constraint(task.id).is_some()
                || plan.placement(task.id) != SchedulePlacement::ProjectDefault
                || timing.actual_start.is_some()
            {
                Projection::Manual
            } else {
                match (planning.manual_start, planning.manual_finish) {
                    (Some(_), None) => Projection::StartConstraint,
                    (None, Some(_)) => Projection::FinishConstraint,
                    (Some(start), Some(finish)) if start == finish => Projection::StartConstraint,
                    _ => Projection::Manual,
                }
            };
            Some((
                task.id,
                Pins {
                    start: planning.manual_start,
                    finish: planning.manual_finish,
                    duration: task.duration_input(),
                    projection,
                    task_work: settings.work,
                    splits: planning.splits.clone(),
                    units: settings
                        .work_resources()
                        .map(|(resource, entered)| {
                            let visible = visible_units
                                .get(&(task.id, resource))
                                .copied()
                                .unwrap_or(entered.into());
                            (resource, Units { entered, visible })
                        })
                        .collect(),
                },
            ))
        })
        .collect()
}

impl Pins {
    pub(super) fn needs_manual(&self) -> bool {
        self.projection == Projection::Manual
    }

    pub(super) fn has_constraint(&self) -> bool {
        matches!(
            self.projection,
            Projection::StartConstraint | Projection::FinishConstraint
        )
    }

    pub(super) fn constraint(&self, timing: &Timing) -> Option<DateConstraint> {
        let (kind, at) = match self.projection {
            Projection::StartConstraint => (ConstraintKind::MustStart, timing.start),
            Projection::FinishConstraint => (ConstraintKind::MustFinish, timing.finish),
            _ => return None,
        };
        Some(DateConstraint {
            kind,
            at: at.datetime(),
        })
    }

    /// Restore the entered dates before scheduling and before interpreting work periods.
    pub(super) fn restore_task(
        &self,
        node: Element<'_, '_>,
        id: TaskId,
        rules: &mut TaskRules,
        display_duration: TaskDuration,
        plan: &mut Plan,
    ) -> Result<TaskDuration> {
        let label =
            || format!("Task #{id}: Schedule XML dates differ from the saved date pin projection");
        ensure!(
            (self.start.is_some() || self.finish.is_some())
                && [self.start, self.finish]
                    .into_iter()
                    .flatten()
                    .all(planning::in_range)
                && self
                    .start
                    .zip(self.finish)
                    .is_none_or(|(start, finish)| start <= finish),
            "Task #{id}: invalid JacaPlan date pins"
        );
        ensure!(
            self.splits.iter().all(|split| {
                planning::in_range(split.pause) && planning::in_range(split.resume)
            }),
            "Task #{id}: a saved split is outside the Schedule XML date range"
        );
        match self.projection {
            Projection::Unchanged => {
                ensure!(
                    rules.manual.is_some()
                        || planning::date(node, "Start")?.is_none()
                            && planning::date(node, "Finish")?.is_none(),
                    "{}",
                    label()
                );
            }
            Projection::StartConstraint | Projection::FinishConstraint => {
                let (field, kind) = if self.projection == Projection::StartConstraint {
                    ("Start", ConstraintKind::MustStart)
                } else {
                    ("Finish", ConstraintKind::MustFinish)
                };
                let at = planning::date(node, field)?.with_context(label)?;
                ensure!(
                    rules.manual.is_none() && rules.constraint == Some(DateConstraint { kind, at }),
                    "{}",
                    label()
                );
                rules.constraint = None;
            }
            Projection::Manual => {
                let manual = rules.manual.as_ref().with_context(label)?;
                let start = planning::date(node, "Start")?.with_context(label)?;
                let finish = planning::date(node, "Finish")?.with_context(label)?;
                ensure!(
                    manual.date(false) == Some(start)
                        && manual.date(true) == Some(finish)
                        && manual.task_duration() == Some(display_duration),
                    "{}",
                    label()
                );
                rules.manual = None;
            }
        }
        let settings = plan.resources.tasks.entry(id).or_default();
        settings.planning.manual_start = self.start;
        settings.planning.manual_finish = self.finish;
        settings.planning.splits.clone_from(&self.splits);
        settings.work = self.task_work;
        Ok(self.duration)
    }

    pub(super) fn restore_units(&self, id: TaskId, plan: &mut Plan) -> Result<()> {
        let settings = plan.resources.tasks.get_mut(&id).unwrap();
        ensure!(
            settings
                .work_resources()
                .map(|(id, _)| id)
                .eq(self.units.keys().copied()),
            "Task #{id}: assignments differ from those recorded with the date pins"
        );
        for (&resource, units) in &self.units {
            ensure!(
                settings.assignments.get(&resource).is_some_and(|amount| {
                    matches!(amount, AssignmentAmount::WorkUnits(visible) if u64::from(*visible) == units.visible)
                }),
                "Task #{id}: assignment units differ from those recorded with the date pins"
            );
            settings
                .assignments
                .insert(resource, AssignmentAmount::WorkUnits(units.entered));
        }
        Ok(())
    }
}

pub(super) fn read(root: Element<'_, '_>) -> Result<DatePins> {
    let Some(entry) =
        super::singleton_instruction(root, METADATA, "Duplicate JacaPlan task date pins")?
    else {
        return Ok(DatePins::new());
    };
    serde_json::from_str(entry.value.context("Missing JacaPlan task date pins")?)
        .context("Invalid JacaPlan task date pins")
}

pub(super) fn write(xml: &mut String, pins: &DatePins) -> Result<()> {
    if !pins.is_empty() {
        writeln!(xml, "<?{METADATA} {}?>", serde_json::to_string(pins)?).unwrap();
    }
    Ok(())
}
