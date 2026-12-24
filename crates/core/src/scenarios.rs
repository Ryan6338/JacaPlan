use std::collections::{BTreeMap, BTreeSet};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    Command, DateConstraint, Dependency, LevelOptions, Plan, PlanError, ResourceId, Schedule,
    Session, TaskDuration, TaskId, Timing,
    project_records::{
        DeliveryPromise, ProjectRecordId, ProjectRecordKind, supplier_schedule_command,
    },
};

const MAX_SCENARIOS: usize = 32;
const MAX_EDITS: usize = 32;

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Scenario {
    pub proposal: Proposal,
    pub source_name: String,
    pub source_revision: Revision,
    pub comparison: Comparison,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Proposal {
    pub name: String,
    pub assumptions: String,
    pub edits: Vec<Edit>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Edit {
    Level {
        options: LevelOptions,
    },
    TaskRules {
        task: TaskId,
        constraint: Option<DateConstraint>,
        deadline: Option<NaiveDateTime>,
    },
    Duration {
        task: TaskId,
        duration: TaskDuration,
    },
    Dependencies {
        task: TaskId,
        predecessors: Vec<Dependency>,
    },
    SupplierPromise {
        record: ProjectRecordId,
        task: TaskId,
        recorded: NaiveDate,
        promised: NaiveDate,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Revision(String);

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Comparison {
    pub start: Change<Option<NaiveDateTime>>,
    pub finish: Change<Option<NaiveDateTime>>,
    pub forecast_cost: Change<Cost>,
    pub overloads: Vec<ResourceChange>,
    pub milestones: Vec<MilestoneChange>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Change<T> {
    pub before: T,
    pub after: T,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Cost {
    pub currency: String,
    // A decimal string preserves the precision of the existing u128 cost total in JSON.
    pub cents: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ResourceChange {
    pub resource: ResourceId,
    pub name: String,
    pub conflicts: Change<usize>,
    pub affected_tasks: BTreeSet<TaskId>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct MilestoneChange {
    pub task: TaskId,
    pub name: String,
    pub timing: Change<MilestoneTiming>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct MilestoneTiming {
    pub finish: Option<NaiveDateTime>,
    pub slack_minutes: Option<i64>,
    pub deadline_margin_minutes: Option<i64>,
    pub critical: Option<bool>,
}

impl Scenario {
    pub fn can_apply(&self, access: crate::server_api::ProjectAccess) -> bool {
        access.can_read_recovery_scenarios()
            && self.proposal.edits.iter().all(|edit| match edit {
                Edit::Level { .. } => access.tasks.edit && access.resources.edit,
                Edit::TaskRules { .. } | Edit::Duration { .. } | Edit::Dependencies { .. } => {
                    access.tasks.edit
                }
                Edit::SupplierPromise { .. } => access.tasks.edit && access.settings.edit,
            })
    }

    pub fn preview(proposal: Proposal, source: &Session) -> Result<Self, PlanError> {
        Self::preview_with_schedule(proposal, source).map(|(scenario, _)| scenario)
    }

    /// The same deterministic preview with its proposed schedule for contextual inspection.
    pub fn preview_with_schedule(
        proposal: Proposal,
        source: &Session,
    ) -> Result<(Self, Session), PlanError> {
        proposal.validate()?;
        let draft = proposal.run(source)?;
        Ok((
            Self {
                proposal,
                source_name: source.plan().name.clone(),
                source_revision: Revision::of(source.plan())?,
                comparison: Comparison::between(
                    source.plan(),
                    source.schedule(),
                    draft.plan(),
                    draft.schedule(),
                ),
            },
            draft,
        ))
    }

    pub fn is_current(&self, revision: &Revision) -> bool {
        &self.source_revision == revision
    }

    pub(crate) fn apply(&self, source: &Session) -> Result<Plan, PlanError> {
        if !self.is_current(&Revision::of(source.plan())?) {
            return Err(invalid(
                "The source plan changed. Re-preview the scenario before applying it.",
            ));
        }
        let draft = self.proposal.run(source)?;
        let comparison = Comparison::between(
            source.plan(),
            source.schedule(),
            draft.plan(),
            draft.schedule(),
        );
        if comparison != self.comparison {
            return Err(invalid(
                "The current scheduler produced a different result. Re-preview the scenario before applying it.",
            ));
        }
        let mut plan = draft.plan().clone();
        plan.scenarios.clone_from(&source.plan().scenarios);
        Ok(plan)
    }
}

impl Revision {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn of(plan: &Plan) -> Result<Self, PlanError> {
        let mut plan = plan.clone();
        plan.scenarios.clear();
        let bytes = serde_json::to_vec(&plan)
            .map_err(|_| invalid("Could not identify the source plan for the scenario."))?;
        Ok(Self(URL_SAFE_NO_PAD.encode(Sha256::digest(&bytes))))
    }
}

impl Proposal {
    fn validate(&self) -> Result<(), PlanError> {
        if self.name.trim().is_empty() || self.name.chars().count() > 120 {
            return Err(invalid("Enter a scenario name of up to 120 characters."));
        }
        if self.assumptions.chars().count() > 4_000 {
            return Err(invalid(
                "Keep scenario assumptions to 4,000 characters or fewer.",
            ));
        }
        if self.edits.is_empty() || self.edits.len() > MAX_EDITS {
            return Err(invalid(format!(
                "Include between 1 and {MAX_EDITS} recovery edits."
            )));
        }
        Ok(())
    }

    fn run(&self, source: &Session) -> Result<Session, PlanError> {
        let mut draft = source.plan().clone();
        draft.scenarios.clear();
        let mut session = Session::new(draft)?;
        for edit in &self.edits {
            let command = edit.command(&session)?;
            session.execute(command)?;
            if let Edit::SupplierPromise { task, promised, .. } = edit {
                let row = timing(&session, *task)?;
                if !row.scheduled || row.finish.date != *promised {
                    return Err(invalid(
                        "The current calendar and dependencies cannot reach the proposed supplier date.",
                    ));
                }
            }
        }
        Ok(session)
    }
}

impl Edit {
    fn command(&self, session: &Session) -> Result<Command, PlanError> {
        match self {
            Self::Level { options } => Ok(Command::ApplyLeveling(options.clone())),
            Self::TaskRules {
                task,
                constraint,
                deadline,
            } => Ok(Command::SetTaskRules {
                id: *task,
                constraint: *constraint,
                deadline: *deadline,
            }),
            Self::Duration { task, duration } => duration_command(session, *task, *duration),
            Self::Dependencies { task, predecessors } => {
                let plan = session.plan();
                let index = plan.index(*task).ok_or(PlanError::MissingTask(*task))?;
                Ok(Command::EditLinked {
                    id: *task,
                    name: plan.tasks[index].name.clone(),
                    duration: None,
                    predecessors: predecessors.clone(),
                    dates: None,
                })
            }
            Self::SupplierPromise {
                record,
                task,
                recorded,
                promised,
            } => supplier_promise_command(session, *record, *task, *recorded, *promised),
        }
    }
}

impl Comparison {
    pub fn between(before: &Plan, current: &Schedule, after: &Plan, proposed: &Schedule) -> Self {
        let finish = |schedule: &Schedule| schedule.finish.map(|point| point.datetime());
        let start = |schedule: &Schedule| schedule.start.map(|point| point.datetime());
        let scheduled_cost = |plan: &Plan, schedule: &Schedule| Cost {
            currency: plan.resources.currency.clone(),
            cents: schedule.resources.total_cost.to_string(),
        };
        let mut milestones = Vec::new();
        let previous: BTreeMap<_, _> = current.rows.iter().map(|row| (row.task, row)).collect();
        for (task, row) in after.tasks.iter().zip(&proposed.rows) {
            if !row.milestone {
                continue;
            }
            let prior = MilestoneTiming::from(previous.get(&task.id).copied());
            let next = MilestoneTiming::from(Some(row));
            if prior != next {
                milestones.push(MilestoneChange {
                    task: task.id,
                    name: task.name.clone(),
                    timing: Change {
                        before: prior,
                        after: next,
                    },
                });
            }
        }

        let old = &current.resources.overallocations;
        let new = &proposed.resources.overallocations;
        let resources: BTreeSet<_> = old.keys().chain(new.keys()).copied().collect();
        let overloads = resources
            .into_iter()
            .map(|id| {
                let prior = old.get(&id).map_or(&[][..], Vec::as_slice);
                let next = new.get(&id).map_or(&[][..], Vec::as_slice);
                ResourceChange {
                    resource: id,
                    name: after
                        .resources
                        .pool
                        .get(&id)
                        .or_else(|| before.resources.pool.get(&id))
                        .map_or_else(
                            || format!("Resource #{}", id.0),
                            |resource| resource.name.clone(),
                        ),
                    conflicts: Change {
                        before: prior.len(),
                        after: next.len(),
                    },
                    affected_tasks: prior
                        .iter()
                        .chain(next)
                        .flat_map(|conflict| conflict.tasks.iter().copied())
                        .collect(),
                }
            })
            .collect();

        Self {
            start: Change {
                before: start(current),
                after: start(proposed),
            },
            finish: Change {
                before: finish(current),
                after: finish(proposed),
            },
            forecast_cost: Change {
                before: scheduled_cost(before, current),
                after: scheduled_cost(after, proposed),
            },
            overloads,
            milestones,
        }
    }
}

impl MilestoneTiming {
    fn from(row: Option<&Timing>) -> Self {
        let row = row.filter(|row| row.scheduled);
        let finish = row.map(|row| row.finish.datetime());
        Self {
            finish,
            slack_minutes: row.and_then(|row| {
                let minutes = i64::try_from(row.slack?.minutes()).ok()?;
                Some(if row.negative_slack {
                    -minutes
                } else {
                    minutes
                })
            }),
            deadline_margin_minutes: row
                .and_then(|row| row.deadline)
                .zip(finish)
                .map(|(deadline, finish)| (deadline - finish).num_minutes()),
            critical: row.map(Timing::critical),
        }
    }
}

pub(crate) fn validate_saved(scenarios: &[Scenario]) -> Result<(), PlanError> {
    if scenarios.len() > MAX_SCENARIOS {
        return Err(invalid(format!(
            "Keep at most {MAX_SCENARIOS} saved scenarios."
        )));
    }
    let mut names = BTreeSet::new();
    for scenario in scenarios {
        scenario.proposal.validate()?;
        if !names.insert(scenario.proposal.name.trim()) {
            return Err(invalid("Give each saved scenario a different name."));
        }
    }
    Ok(())
}

fn timing(session: &Session, task: TaskId) -> Result<&Timing, PlanError> {
    session
        .plan()
        .index(task)
        .map(|index| &session.schedule().rows[index])
        .ok_or(PlanError::MissingTask(task))
}

fn duration_command(
    session: &Session,
    task: TaskId,
    duration: TaskDuration,
) -> Result<Command, PlanError> {
    let plan = session.plan();
    let index = plan.index(task).ok_or(PlanError::MissingTask(task))?;
    let original = &plan.tasks[index];
    if plan.is_summary(index) || timing(session, task)?.actual_start.is_some() {
        return Err(invalid(
            "Choose an unstarted activity to change its planned duration.",
        ));
    }
    Ok(Command::EditLinked {
        id: task,
        name: original.name.clone(),
        duration: Some(duration),
        predecessors: plan.dependencies(original).collect(),
        dates: None,
    })
}

fn supplier_promise_command(
    session: &Session,
    record: ProjectRecordId,
    task: TaskId,
    recorded: NaiveDate,
    promised: NaiveDate,
) -> Result<Command, PlanError> {
    let plan = session.plan();
    let mut saved = plan
        .project_records
        .entries
        .get(&record)
        .cloned()
        .ok_or_else(|| invalid("The supplier commitment no longer exists."))?;
    let ProjectRecordKind::Supplier(delivery) = &mut saved.kind else {
        return Err(invalid(
            "Choose a supplier commitment for this recovery edit.",
        ));
    };
    if delivery.received.is_some() || delivery.acceptance.is_some() {
        return Err(invalid(
            "A received or accepted delivery cannot be rescheduled as a new promise.",
        ));
    }
    if !saved.tasks.contains(&task) {
        return Err(invalid(
            "Choose a delivery activity linked to this supplier commitment.",
        ));
    }
    delivery
        .promises
        .push(DeliveryPromise { recorded, promised });
    supplier_schedule_command(session, record, saved, task, promised)
}

fn invalid(message: impl Into<String>) -> PlanError {
    PlanError::Invalid(message.into())
}
