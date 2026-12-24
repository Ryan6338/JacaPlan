use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::{Plan, PlanError, TaskId, planning::valid_date};

use super::{
    Artefact, ArtefactId, Endpoint, EngineeringGraph, ExternalReference, RelationshipKind,
    builds::BuildId,
    configurations::ConfigurationId,
    invalid,
    requirements::{RequirementRevisionId, VerificationMethod},
};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct VerificationId(pub u32);

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct ResultId(pub u32);

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct ReviewId(pub u32);

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Scope {
    pub requirement: RequirementRevisionId,
    pub configuration: ConfigurationId,
    pub build: Option<BuildId>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Activity {
    pub title: String,
    pub owner: String,
    pub scope: Scope,
    pub method: VerificationMethod,
    pub task: Option<TaskId>,
    pub procedure: Option<ArtefactId>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Run {
    pub activity: VerificationId,
    pub recorded: NaiveDate,
    pub reviewer: String,
    pub outcome: Outcome,
    pub evidence: Vec<EvidenceLink>,
    pub design: BTreeSet<ArtefactId>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Outcome {
    Passed,
    Failed,
    Inconclusive,
    Exception { approved_by: String, reason: String },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct EvidenceLink {
    pub label: String,
    pub url: String,
    pub observation: Option<LinkObservation>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct LinkObservation {
    pub checked: NaiveDate,
    pub available: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ApplicabilityReview {
    pub previous: ResultId,
    pub target: Scope,
    pub recorded: NaiveDate,
    pub reviewer: String,
    pub rationale: String,
    pub decision: ApplicabilityDecision,
    pub design: BTreeSet<ArtefactId>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ApplicabilityDecision {
    Applies,
    Retest { task: TaskId },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CoverageState {
    NotPlanned,
    AwaitingExecution,
    Failed,
    Passed,
    ReviewRequired,
    AcceptedException,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Coverage {
    pub scope: Scope,
    pub state: CoverageState,
    pub missing_method: bool,
    pub activity: Option<VerificationId>,
    pub latest: Option<ResultId>,
    pub review: Option<ReviewId>,
    pub changed_design: Vec<ArtefactId>,
    pub reason: &'static str,
}

impl EngineeringGraph {
    pub fn verification_coverage_with_impacts(&self, plan: &Plan, scope: Scope) -> Coverage {
        let mut coverage = self.verification_coverage(scope);
        if let Some(result) = coverage.latest {
            let affected = plan.project_records.entries.values().any(|record| {
                let crate::project_records::ProjectRecordKind::Change {
                    impact: Some(impact),
                    ..
                } = &record.kind
                else {
                    return false;
                };
                impact.applied.as_ref().is_some_and(|applied| {
                    applied.evidence_reviews.iter().any(|evidence| {
                        evidence.result == result && evidence.review_at_apply == coverage.review
                    })
                })
            });
            if affected {
                coverage.state = CoverageState::ReviewRequired;
                coverage.reason =
                    "An implemented engineering change requires an applicability review";
            }
        }
        coverage
    }

    pub fn verification_activities(&self) -> &BTreeMap<VerificationId, Activity> {
        &self.verification_activities
    }
    pub fn verification_runs(&self) -> &BTreeMap<ResultId, Run> {
        &self.verification_runs
    }
    pub fn verification_reviews(&self) -> &BTreeMap<ReviewId, ApplicabilityReview> {
        &self.verification_reviews
    }

    pub fn verification_coverage(&self, scope: Scope) -> Coverage {
        use CoverageState::{
            AcceptedException, AwaitingExecution, Failed, NotPlanned, Passed, ReviewRequired,
        };
        let planned = self
            .verification_activities
            .iter()
            .rev()
            .find(|(_, activity)| activity.scope.covers(scope));
        let design = self.verification_design(scope);
        let mut coverage = Coverage {
            scope,
            state: if planned.is_some() {
                AwaitingExecution
            } else {
                NotPlanned
            },
            missing_method: planned.is_none()
                && self
                    .requirement_revisions
                    .get(&scope.requirement)
                    .is_none_or(|revision| revision.definition.verification.is_none()),
            activity: planned.map(|(&id, _)| id),
            latest: None,
            review: None,
            changed_design: Vec::new(),
            reason: if planned.is_some() {
                "Verification activity awaits a result"
            } else {
                "No verification activity for this scope"
            },
        };
        let exact = self
            .verification_runs
            .iter()
            .filter(|(_, run)| {
                self.verification_activities
                    .get(&run.activity)
                    .is_some_and(|activity| activity.scope.covers(scope))
            })
            .max_by_key(|(id, run)| (run.recorded, **id));
        let review = self
            .verification_reviews
            .iter()
            .filter(|(_, review)| review.target.covers(scope))
            .max_by_key(|(id, review)| (review.recorded, **id));
        if let Some((&id, review)) = review
            && exact.is_none_or(|(run_id, run)| (review.recorded, id.0) > (run.recorded, run_id.0))
        {
            coverage.latest = Some(review.previous);
            coverage.review = Some(id);
            coverage.changed_design = review
                .design
                .symmetric_difference(&design)
                .copied()
                .collect();
            if review.design != design {
                coverage.state = ReviewRequired;
                coverage.reason = "The design changed after the applicability decision";
            } else {
                (coverage.state, coverage.reason) = match review.decision {
                    ApplicabilityDecision::Applies => {
                        (Passed, "A reviewer accepted prior evidence for this scope")
                    }
                    ApplicabilityDecision::Retest { .. } => {
                        (AwaitingExecution, "A reviewed retest is pending")
                    }
                };
            }
            return coverage;
        }
        if let Some((&id, run)) = exact {
            coverage.latest = Some(id);
            coverage.activity = Some(run.activity);
            coverage.changed_design = run.design.symmetric_difference(&design).copied().collect();
            (coverage.state, coverage.reason) = if run.design != design {
                (
                    ReviewRequired,
                    "The allocated design changed after the result",
                )
            } else {
                match run.outcome {
                    Outcome::Passed => (Passed, "Applicable pass recorded"),
                    Outcome::Failed => (Failed, "Applicable failure recorded"),
                    Outcome::Inconclusive => {
                        (AwaitingExecution, "The recorded run was inconclusive")
                    }
                    Outcome::Exception { .. } => (
                        AcceptedException,
                        "An attributed exception applies to this scope",
                    ),
                }
            };
            return coverage;
        }
        if let Some((&id, run)) = self
            .verification_runs
            .iter()
            .filter(|(_, run)| {
                self.verification_activities
                    .get(&run.activity)
                    .is_some_and(|activity| self.same_requirement(activity.scope, scope))
            })
            .max_by_key(|(id, run)| (run.recorded, **id))
        {
            let previous = self.verification_activities[&run.activity].scope;
            coverage.latest = Some(id);
            coverage.changed_design = run.design.symmetric_difference(&design).copied().collect();
            coverage.state = ReviewRequired;
            coverage.reason = if previous.requirement != scope.requirement {
                "Prior evidence addresses another requirement revision"
            } else if previous.configuration != scope.configuration {
                "Prior evidence addresses another configuration revision"
            } else {
                "Prior evidence addresses another build"
            };
        }
        coverage
    }

    pub fn verification_for_target(
        &self,
        target: Endpoint,
        configuration: ConfigurationId,
        build: Option<BuildId>,
    ) -> Vec<Coverage> {
        self.requirement_coverage(Some(target))
            .into_iter()
            .filter(|coverage| coverage.current && !coverage.retired)
            .map(|coverage| {
                self.verification_coverage(Scope {
                    requirement: coverage.id,
                    configuration,
                    build,
                })
            })
            .collect()
    }

    pub(super) fn save_verification_activity(
        &mut self,
        id: Option<VerificationId>,
        activity: Activity,
    ) -> Result<(), PlanError> {
        if let Some(id) = id {
            if self
                .verification_runs
                .values()
                .any(|run| run.activity == id)
            {
                return Err(invalid(
                    "Keep the activity that produced the recorded evidence. Create a new activity for changed scope or procedure.",
                ));
            }
            *self
                .verification_activities
                .get_mut(&id)
                .ok_or_else(|| invalid("This verification activity no longer exists."))? = activity;
        } else {
            let id = VerificationId(self.allocate_identity()?);
            self.verification_activities.insert(id, activity);
        }
        Ok(())
    }

    pub(super) fn record_verification_run(&mut self, mut run: Run) -> Result<(), PlanError> {
        let scope = self
            .verification_activities
            .get(&run.activity)
            .ok_or_else(|| invalid("Choose an existing verification activity."))?
            .scope;
        run.design = self.verification_design(scope);
        let id = ResultId(self.allocate_identity()?);
        self.verification_runs.insert(id, run);
        Ok(())
    }

    pub(super) fn record_applicability(
        &mut self,
        mut review: ApplicabilityReview,
    ) -> Result<(), PlanError> {
        review.design = self.verification_design(review.target);
        let id = ReviewId(self.allocate_identity()?);
        self.verification_reviews.insert(id, review);
        Ok(())
    }

    pub fn preserves_verification_history(&self, old: &Self) -> bool {
        old.verification_runs.iter().all(|(id, run)| {
            self.verification_runs.get(id) == Some(run)
                && self.verification_activities.get(&run.activity)
                    == old.verification_activities.get(&run.activity)
        }) && old
            .verification_reviews
            .iter()
            .all(|(id, review)| self.verification_reviews.get(id) == Some(review))
    }

    pub(crate) fn validates_new_verification_history(&self, old: &Self) -> Result<(), PlanError> {
        for (id, run) in &self.verification_runs {
            if !old.verification_runs.contains_key(id)
                && self
                    .verification_activities
                    .get(&run.activity)
                    .is_none_or(|activity| run.design != self.verification_design(activity.scope))
            {
                return Err(invalid(
                    "A new result must capture the design allocated to the reviewed requirement revision.",
                ));
            }
        }
        for (id, review) in &self.verification_reviews {
            if !old.verification_reviews.contains_key(id)
                && review.design != self.verification_design(review.target)
            {
                return Err(invalid(
                    "A new applicability review must capture its target design.",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn validate_verification(&self, plan: &Plan) -> Result<(), PlanError> {
        for activity in self.verification_activities.values() {
            self.validate_scope(activity.scope, false)?;
            if activity.title.trim().is_empty()
                || activity.owner.trim().is_empty()
                || activity.task.is_some_and(|task| plan.index(task).is_none())
                || activity.procedure.is_some_and(|id| {
                    self.artefacts.get(&id).is_none_or(|artefact| {
                        artefact
                            .reference
                            .revision
                            .as_ref()
                            .is_none_or(|revision| revision.trim().is_empty())
                    })
                })
            {
                return Err(invalid(
                    "Enter an activity title and owner. A procedure reference needs an explicit revision.",
                ));
            }
        }
        for run in self.verification_runs.values() {
            let activity = self
                .verification_activities
                .get(&run.activity)
                .ok_or_else(|| {
                    invalid("A recorded result is missing its verification activity.")
                })?;
            self.validate_scope(activity.scope, true)?;
            if run.reviewer.trim().is_empty()
                || !valid_date(run.recorded)
                || !self.scope_released_by(activity.scope, run.recorded)
                || run.design.iter().any(|id| !self.artefacts.contains_key(id))
            {
                return Err(invalid(
                    "Enter a dated reviewer and released scope for the result.",
                ));
            }
            match &run.outcome {
                Outcome::Exception {
                    approved_by,
                    reason,
                } if approved_by.trim().is_empty() || reason.trim().is_empty() => {
                    return Err(invalid(
                        "Enter an approver and rationale for the scoped exception.",
                    ));
                }
                Outcome::Passed | Outcome::Failed if run.evidence.is_empty() => {
                    return Err(invalid(
                        "Add an evidence reference to support a passed or failed result.",
                    ));
                }
                _ => {}
            }
            for evidence in &run.evidence {
                evidence.validate()?;
            }
        }
        for review in self.verification_reviews.values() {
            self.validate_scope(review.target, true)?;
            let previous = self
                .verification_runs
                .get(&review.previous)
                .ok_or_else(|| invalid("Choose the evidence result being reviewed."))?;
            let activity = &self.verification_activities[&previous.activity];
            if !matches!(previous.outcome, Outcome::Passed)
                || !self.same_requirement(activity.scope, review.target)
                || !valid_date(review.recorded)
                || review.recorded < previous.recorded
                || !self.scope_released_by(review.target, review.recorded)
                || review.reviewer.trim().is_empty()
                || review.rationale.trim().is_empty()
                || review
                    .design
                    .iter()
                    .any(|id| !self.artefacts.contains_key(id))
                || matches!(review.decision, ApplicabilityDecision::Retest { task } if plan.index(task).is_none())
            {
                return Err(invalid(
                    "Review a previous pass for the same requirement identity and record the target, reviewer, date, and rationale.",
                ));
            }
        }
        Ok(())
    }

    fn validate_scope(&self, scope: Scope, released: bool) -> Result<(), PlanError> {
        if !self.requirement_revisions.contains_key(&scope.requirement)
            || self
                .configurations
                .get(&scope.configuration)
                .is_none_or(|config| released && config.release.is_none())
        {
            return Err(invalid(
                "Choose an existing requirement revision and the appropriate configuration for the evidence.",
            ));
        }
        if let Some(id) = scope.build {
            let valid = self.builds.get(&id).is_some_and(|build| {
                build
                    .actual
                    .as_ref()
                    .is_some_and(|actual| actual.configuration == scope.configuration)
                    || (!released && build.planned.configuration == scope.configuration)
            });
            if !valid {
                return Err(invalid(
                    "The selected build must match the stated configuration. Results for a build require its recorded actual.",
                ));
            }
        }
        Ok(())
    }

    fn scope_released_by(&self, scope: Scope, date: NaiveDate) -> bool {
        self.configurations
            .get(&scope.configuration)
            .and_then(|config| config.release.as_ref())
            .is_some_and(|release| release.released <= date)
            && scope.build.is_none_or(|id| {
                self.builds
                    .get(&id)
                    .and_then(|build| build.actual.as_ref())
                    .is_some_and(|actual| actual.recorded <= date)
            })
    }

    fn verification_design(&self, scope: Scope) -> BTreeSet<ArtefactId> {
        let allocated =
            self.relationships
                .iter()
                .filter_map(|edge| match (edge.from, edge.kind, edge.to) {
                    (
                        Endpoint::Requirement(id),
                        RelationshipKind::AllocatedTo,
                        Endpoint::Artefact(artefact),
                    ) if id == scope.requirement => Some(artefact),
                    _ => None,
                });
        let configured = self
            .configuration_entries(scope.configuration)
            .ok()
            .into_iter()
            .flatten()
            .filter_map(|(_, entry)| entry.source.map(|source| source.pin.artefact));
        allocated.chain(configured).collect()
    }

    fn same_requirement(&self, left: Scope, right: Scope) -> bool {
        self.requirement_revisions
            .get(&left.requirement)
            .zip(self.requirement_revisions.get(&right.requirement))
            .is_some_and(|(left, right)| left.requirement == right.requirement)
    }
}

impl Scope {
    fn covers(self, target: Self) -> bool {
        self.requirement == target.requirement
            && self.configuration == target.configuration
            && self.build.is_none_or(|build| Some(build) == target.build)
    }
}

impl EvidenceLink {
    pub fn validate(&self) -> Result<(), PlanError> {
        if self
            .observation
            .is_some_and(|observation| !valid_date(observation.checked))
        {
            return Err(invalid("Check the reported link observation date."));
        }
        Artefact {
            title: self.label.clone(),
            archived: false,
            reference: ExternalReference {
                source: "Evidence".into(),
                object: self.label.clone(),
                url: self.url.clone(),
                revision: None,
                observation: None,
            },
        }
        .validate()
    }
}
