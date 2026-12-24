use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{
    Command, Plan, PlanError, Session, TaskDuration, TaskId, WorkDuration,
    backlog::{ItemId, Status},
};

use super::{Edit, Endpoint, EngineeringGraph, Relationship, RelationshipKind, invalid};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct OutcomeId(pub u32);

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct ReleaseId(pub u32);

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Outcome {
    pub title: String,
    pub learning_objective: String,
    pub completion_criteria: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReleaseTarget {
    pub title: String,
    pub phase: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Readiness {
    pub work: Vec<Work>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Work {
    pub item: ItemId,
    pub title: String,
    pub status: Status,
    pub remaining: Option<WorkDuration>,
    pub block: Option<TaskId>,
    pub carryovers: usize,
    pub scheduling_anchor: Option<TaskId>,
}

#[derive(Clone, Debug)]
pub enum Deliverable {
    Existing(TaskId),
    New {
        title: String,
        duration: TaskDuration,
    },
}

impl EngineeringGraph {
    pub fn outcomes(&self) -> &BTreeMap<OutcomeId, Outcome> {
        &self.outcomes
    }

    pub fn releases(&self) -> &BTreeMap<ReleaseId, ReleaseTarget> {
        &self.releases
    }

    pub fn has_outcome_data(&self) -> bool {
        !self.outcomes.is_empty()
            || !self.releases.is_empty()
            || self
                .relationships
                .iter()
                .any(|edge| edge.kind == RelationshipKind::ScheduledAs)
    }

    pub fn readiness(&self, plan: &Plan, target: Endpoint) -> Option<Readiness> {
        let mut relevant = BTreeSet::new();
        match target {
            Endpoint::Outcome(id) if self.outcomes.contains_key(&id) => {
                relevant.insert(target);
            }
            Endpoint::Release(id) if self.releases.contains_key(&id) => {
                relevant.extend(
                    self.relationships
                        .iter()
                        .filter(|edge| {
                            edge.kind == RelationshipKind::RequiredFor && edge.to == target
                        })
                        .map(|edge| edge.from),
                );
            }
            _ => return None,
        }
        let mut items: BTreeSet<_> = relevant
            .iter()
            .filter_map(|endpoint| {
                if let Endpoint::Backlog(item) = endpoint {
                    Some(*item)
                } else {
                    None
                }
            })
            .collect();
        let mut anchors = BTreeMap::new();
        for edge in &self.relationships {
            match (edge.kind, edge.from, edge.to) {
                (RelationshipKind::ContributesTo, Endpoint::Backlog(item), target)
                    if relevant.contains(&target) =>
                {
                    items.insert(item);
                }
                (RelationshipKind::ScheduledAs, Endpoint::Backlog(item), Endpoint::Task(task)) => {
                    anchors.insert(item, task);
                }
                _ => {}
            }
        }
        let items = plan.backlog.selected_leaves(&items);
        let work = plan
            .backlog
            .items()
            .iter()
            .filter(|row| items.contains(&row.id))
            .map(|row| Work {
                item: row.id,
                title: row.details.title.clone(),
                status: row.details.status,
                remaining: row.details.remaining,
                block: row.block,
                carryovers: row.history.len(),
                scheduling_anchor: anchors.get(&row.id).copied(),
            })
            .collect();
        Some(Readiness { work })
    }

    pub(super) fn validate_outcomes(&self) -> Result<(), PlanError> {
        for outcome in self.outcomes.values() {
            validate_title(&outcome.title, "outcome")?;
            if outcome.learning_objective.trim().is_empty()
                || outcome.completion_criteria.trim().is_empty()
            {
                return Err(invalid(
                    "Give the outcome a learning objective and completion criteria.",
                ));
            }
        }
        for release in self.releases.values() {
            validate_title(&release.title, "release")?;
            if let Some(phase) = &release.phase {
                validate_title(phase, "phase")?;
            }
        }
        Ok(())
    }

    pub(super) fn save_outcome(
        &mut self,
        id: Option<OutcomeId>,
        outcome: Outcome,
    ) -> Result<(), PlanError> {
        let id = match id {
            Some(id) if self.outcomes.contains_key(&id) => id,
            Some(_) => return Err(invalid("This engineering outcome no longer exists.")),
            None => OutcomeId(self.allocate_identity()?),
        };
        self.outcomes.insert(id, outcome);
        Ok(())
    }

    pub(super) fn save_release(
        &mut self,
        id: Option<ReleaseId>,
        release: ReleaseTarget,
    ) -> Result<(), PlanError> {
        let id = match id {
            Some(id) if self.releases.contains_key(&id) => id,
            Some(_) => return Err(invalid("This release target no longer exists.")),
            None => ReleaseId(self.allocate_identity()?),
        };
        self.releases.insert(id, release);
        Ok(())
    }
}

impl Readiness {
    pub fn all_work_complete(&self) -> Option<bool> {
        (!self.work.is_empty()).then(|| self.work.iter().all(|item| item.status == Status::Done))
    }
}

/// Build a previewable command. Linking preserves backlog effort and existing task actuals.
pub fn schedule_deliverable(
    session: &Session,
    item: ItemId,
    target: Deliverable,
) -> Result<Command, PlanError> {
    if session.plan().backlog.item(item).is_none() {
        return Err(invalid("This backlog item no longer exists."));
    }
    Ok(Command::ScheduleDeliverable {
        item,
        target,
        revision: session.revision(),
    })
}

pub(crate) fn deliverable_edits(
    session: &Session,
    item: ItemId,
    target: Deliverable,
) -> Result<Command, PlanError> {
    let (task, creation) = match target {
        Deliverable::Existing(task) => (task, None),
        Deliverable::New { title, duration } => {
            validate_title(&title, "deliverable")?;
            (
                session.next_task_id(),
                Some(Command::AddLinked {
                    after: None,
                    name: title,
                    duration,
                    predecessors: Vec::new(),
                }),
            )
        }
    };
    let link = Command::Engineering(Edit::AddRelationship(Relationship {
        from: Endpoint::Backlog(item),
        kind: RelationshipKind::ScheduledAs,
        to: Endpoint::Task(task),
    }));
    Ok(match creation {
        Some(create) => Command::Batch(vec![create, link]),
        None => link,
    })
}

fn validate_title(title: &str, kind: &str) -> Result<(), PlanError> {
    if title.trim().is_empty() || title.chars().count() > 255 {
        return Err(invalid(format!(
            "Enter a {kind} name of up to 255 characters."
        )));
    }
    Ok(())
}
