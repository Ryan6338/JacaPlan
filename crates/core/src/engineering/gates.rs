use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    Plan, PlanError, TaskId,
    project_records::{AcceptanceEvidence, AcceptedException},
};

use super::{
    EngineeringGraph, invalid,
    outcomes::{OutcomeId, ReleaseId},
};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct GateId(pub u32);

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct StageGate {
    pub definition: GateDefinition,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<GateDecision>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct GateDefinition {
    pub title: String,
    pub milestone: TaskId,
    pub reviewer: String,
    pub stage: Option<String>,
    pub outcome: Option<OutcomeId>,
    pub release: Option<ReleaseId>,
    pub criteria: BTreeMap<CriterionId, Criterion>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct CriterionId(pub u32);

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Criterion {
    pub title: String,
    pub owner: String,
    pub phase: CriterionPhase,
    pub mandatory: bool,
    pub state: EvidenceState,
    pub evidence: Vec<AcceptanceEvidence>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CriterionPhase {
    Entry,
    Exit,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceState {
    Unknown,
    Unmet,
    Satisfied,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct GateDecision {
    pub recorded: DateTime<Utc>,
    pub decided_by: String,
    pub rationale: String,
    pub result: DecisionResult,
    pub reviewed: GateDefinition,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DecisionResult {
    Proceed,
    ProceedWithExceptions {
        #[serde(deserialize_with = "deserialize_exceptions")]
        exceptions: BTreeMap<CriterionId, AcceptedException>,
    },
    Hold {
        follow_up: FollowUp,
    },
    Rework {
        follow_up: FollowUp,
    },
}

// The internally tagged decision stores JSON object keys as strings before
// deserializing the selected variant.
fn deserialize_exceptions<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<CriterionId, AcceptedException>, D::Error> {
    BTreeMap::<String, AcceptedException>::deserialize(deserializer)?
        .into_iter()
        .map(|(id, exception)| {
            let id = id.parse().map_err(serde::de::Error::custom)?;
            Ok((CriterionId(id), exception))
        })
        .collect()
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct FollowUp {
    pub description: String,
    pub tasks: BTreeSet<TaskId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewState {
    AwaitingCriteria,
    AwaitingDecision,
    Proceed,
    ProceedWithExceptions,
    Hold,
    Rework,
    ReviewRequired,
}

impl EngineeringGraph {
    pub fn gates(&self) -> &BTreeMap<GateId, StageGate> {
        &self.gates
    }

    pub(super) fn save_gate(
        &mut self,
        id: Option<GateId>,
        definition: GateDefinition,
    ) -> Result<(), PlanError> {
        if let Some(id) = id {
            self.gates.get_mut(&id).ok_or_else(missing_gate)?.definition = definition;
        } else {
            let id = GateId(self.allocate_identity()?);
            self.gates.insert(
                id,
                StageGate {
                    definition,
                    decisions: Vec::new(),
                },
            );
        }
        Ok(())
    }

    pub(super) fn record_gate_decision(
        &mut self,
        id: GateId,
        decision: GateDecision,
    ) -> Result<(), PlanError> {
        let gate = self.gates.get_mut(&id).ok_or_else(missing_gate)?;
        if gate.definition != decision.reviewed {
            return Err(invalid(
                "The gate changed after this review. Inspect the current criteria and evidence again.",
            ));
        }
        gate.decisions.push(decision);
        Ok(())
    }

    pub(super) fn validate_gates(&self, plan: &Plan) -> Result<(), PlanError> {
        for gate in self.gates.values() {
            let definition = &gate.definition;
            definition.validate()?;
            if !plan.index(definition.milestone).is_some_and(|index| {
                !plan.is_summary(index) && plan.tasks[index].duration.is_zero()
            }) {
                return Err(invalid(
                    "A stage gate requires an existing milestone. Reassign the gate before changing or deleting its milestone.",
                ));
            }
            if definition
                .outcome
                .is_some_and(|id| !self.outcomes.contains_key(&id))
                || definition
                    .release
                    .is_some_and(|id| !self.releases.contains_key(&id))
            {
                return Err(invalid(
                    "The stage gate references an unavailable outcome or release.",
                ));
            }
            for decision in &gate.decisions {
                decision.validate()?;
            }
            if gate
                .decisions
                .windows(2)
                .any(|window| window[0].recorded > window[1].recorded)
            {
                return Err(invalid(
                    "Record stage-gate decisions in chronological order.",
                ));
            }
        }
        Ok(())
    }

    pub fn preserves_gate_history(&self, previous: &Self) -> bool {
        previous.gates.iter().all(|(id, old)| {
            old.decisions.is_empty()
                || self
                    .gates
                    .get(id)
                    .is_some_and(|gate| gate.decisions.starts_with(&old.decisions))
        })
    }
}

impl StageGate {
    pub fn review_state(&self) -> ReviewState {
        let Some(decision) = self.decisions.last() else {
            return if self.definition.unmet_mandatory().next().is_none() {
                ReviewState::AwaitingDecision
            } else {
                ReviewState::AwaitingCriteria
            };
        };
        match &decision.result {
            DecisionResult::Proceed | DecisionResult::ProceedWithExceptions { .. }
                if self.definition != decision.reviewed =>
            {
                ReviewState::ReviewRequired
            }
            DecisionResult::Proceed => ReviewState::Proceed,
            DecisionResult::ProceedWithExceptions { .. } => ReviewState::ProceedWithExceptions,
            DecisionResult::Hold { .. } => ReviewState::Hold,
            DecisionResult::Rework { .. } => ReviewState::Rework,
        }
    }

    pub fn blockers(&self) -> impl Iterator<Item = (CriterionId, &Criterion)> {
        let active_exceptions = self
            .decisions
            .last()
            .and_then(|decision| match &decision.result {
                DecisionResult::ProceedWithExceptions { exceptions }
                    if self.definition == decision.reviewed =>
                {
                    Some(exceptions)
                }
                _ => None,
            });
        self.definition.unmet_mandatory().filter(move |(id, _)| {
            active_exceptions.is_none_or(|exceptions| !exceptions.contains_key(id))
        })
    }
}

impl GateDefinition {
    fn unmet_mandatory(&self) -> impl Iterator<Item = (CriterionId, &Criterion)> {
        self.criteria.iter().filter_map(|(&id, criterion)| {
            (criterion.mandatory && criterion.state != EvidenceState::Satisfied)
                .then_some((id, criterion))
        })
    }

    fn validate(&self) -> Result<(), PlanError> {
        if self.title.trim().is_empty()
            || self.reviewer.trim().is_empty()
            || self.criteria.is_empty()
        {
            return Err(invalid(
                "Enter a stage gate title, responsible reviewer, and at least one criterion.",
            ));
        }
        for (id, criterion) in &self.criteria {
            if id.0 == 0 || criterion.title.trim().is_empty() || criterion.owner.trim().is_empty() {
                return Err(invalid(
                    "Each stage-gate criterion needs a title and owner.",
                ));
            }
            if criterion.evidence.iter().any(|evidence| {
                evidence.label.trim().is_empty() || evidence.location.trim().is_empty()
            }) {
                return Err(invalid(
                    "Give each gate evidence reference a label and location.",
                ));
            }
            if criterion.state == EvidenceState::Satisfied && criterion.evidence.is_empty() {
                return Err(invalid(
                    "Record evidence before marking a gate criterion satisfied.",
                ));
            }
        }
        Ok(())
    }
}

impl GateDecision {
    pub(crate) fn validate_linked_tasks(&self, plan: &Plan) -> Result<(), PlanError> {
        let valid = match &self.result {
            DecisionResult::Proceed => true,
            DecisionResult::ProceedWithExceptions { exceptions } => exceptions
                .values()
                .flat_map(|exception| &exception.tasks)
                .all(|id| plan.index(*id).is_some()),
            DecisionResult::Hold { follow_up } | DecisionResult::Rework { follow_up } => {
                follow_up.tasks.iter().all(|id| plan.index(*id).is_some())
            }
        };
        if !valid {
            return Err(invalid(
                "A follow-up task linked to this gate decision no longer exists.",
            ));
        }
        Ok(())
    }

    fn validate(&self) -> Result<(), PlanError> {
        self.reviewed.validate()?;
        if self.decided_by.trim().is_empty() || self.rationale.trim().is_empty() {
            return Err(invalid("Enter who made the stage-gate decision and why."));
        }
        let missing: BTreeSet<_> = self.reviewed.unmet_mandatory().map(|(id, _)| id).collect();
        match &self.result {
            DecisionResult::Proceed if !missing.is_empty() => Err(invalid(
                "Satisfy every mandatory criterion or record explicit exceptions before proceeding.",
            )),
            DecisionResult::ProceedWithExceptions { exceptions } => {
                let covered: BTreeSet<_> = exceptions.keys().copied().collect();
                if missing.is_empty()
                    || covered != missing
                    || exceptions.values().any(|exception| {
                        exception.approved_by.trim().is_empty()
                            || exception.description.trim().is_empty()
                    })
                {
                    return Err(invalid(
                        "Record an attributed exception and rationale for each unmet mandatory criterion.",
                    ));
                }
                Ok(())
            }
            DecisionResult::Hold { follow_up } | DecisionResult::Rework { follow_up }
                if follow_up.description.trim().is_empty() =>
            {
                Err(invalid(
                    "Record the follow-up work before holding or returning the gate for rework.",
                ))
            }
            _ => Ok(()),
        }
    }
}

fn missing_gate() -> PlanError {
    invalid("This stage gate no longer exists.")
}
