use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fmt,
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    Plan, PlanError, TaskId,
    backlog::ItemId,
    project_records::{ProjectRecordId, ProjectRecordKind},
};

pub mod builds;
pub mod configurations;
pub mod gates;
pub mod github;
pub mod handoff;
pub mod learning;
pub mod manufacturing;
pub mod outcomes;
pub mod readiness;
pub mod requirements;
#[cfg(test)]
mod tests;
pub mod verification;

use builds::{Build, BuildExecution, BuildId, BuildIssue, BuildIssueId, BuildPlan, EvidenceReview};
use configurations::{Configuration, ConfigurationId, DraftManifest, ReleaseApproval};
use gates::{GateDecision, GateDefinition, GateId, StageGate};
use learning::{Finding, FindingId, Question, QuestionId, RiskAction};
use outcomes::{Outcome, OutcomeId, ReleaseId, ReleaseTarget};
use requirements::{
    Requirement, RequirementDefinition, RequirementId, RequirementRevision, RequirementRevisionId,
    Retirement,
};
use verification::{Activity, ApplicabilityReview, ResultId, ReviewId, Run, VerificationId};

/// First protected part of the engineering history changed by a shared edit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HistoryViolation {
    GateDecision,
    ManufacturingReview,
    ReleasedConfiguration,
    Build,
    Requirement,
    Verification,
    Learning,
    ConnectorObservation,
    ArtefactIdentity,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct EngineeringGraph {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    handoffs: BTreeMap<String, handoff::Entry>,
    artefacts: BTreeMap<ArtefactId, Artefact>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    outcomes: BTreeMap<OutcomeId, Outcome>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    releases: BTreeMap<ReleaseId, ReleaseTarget>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    gates: BTreeMap<GateId, StageGate>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    handovers: BTreeMap<GateId, manufacturing::Handover>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    configurations: BTreeMap<ConfigurationId, Configuration>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    builds: BTreeMap<BuildId, Build>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    build_issues: BTreeMap<BuildIssueId, BuildIssue>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    requirements: BTreeMap<RequirementId, Requirement>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    requirement_revisions: BTreeMap<RequirementRevisionId, RequirementRevision>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    verification_activities: BTreeMap<VerificationId, Activity>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    verification_runs: BTreeMap<ResultId, Run>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    verification_reviews: BTreeMap<ReviewId, ApplicabilityReview>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    learning_questions: BTreeMap<QuestionId, Question>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    learning_findings: BTreeMap<FindingId, Finding>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    learning_risk_actions: Vec<RiskAction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    github: Option<github::Connector>,
    relationships: BTreeSet<Relationship>,
    pub(crate) next_id: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct ArtefactId(pub u32);

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Artefact {
    pub title: String,
    pub reference: ExternalReference,
    #[serde(default)]
    pub archived: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ExternalReference {
    pub source: String,
    pub object: String,
    pub url: String,
    pub revision: Option<String>,
    pub observation: Option<Observation>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Observation {
    pub state: String,
    pub at: DateTime<Utc>,
    pub stale: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "type", content = "id", rename_all = "snake_case")]
pub enum Endpoint {
    Task(TaskId),
    Backlog(ItemId),
    Artefact(ArtefactId),
    Record(ProjectRecordId),
    Outcome(OutcomeId),
    Release(ReleaseId),
    Build(BuildId),
    Requirement(RequirementRevisionId),
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Relationship {
    pub from: Endpoint,
    pub kind: RelationshipKind,
    pub to: Endpoint,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationshipKind {
    Produces,
    DependsOn,
    SuppliedBy,
    AffectedBy,
    ContributesTo,
    RequiredFor,
    ScheduledAs,
    AllocatedTo,
    ImplementedBy,
    Targets,
    VerificationPlannedBy,
}

#[derive(Clone, Debug)]
pub enum Edit {
    EvidenceHandoff {
        request: Box<handoff::Request>,
        actor: handoff::Person,
        date: chrono::NaiveDate,
    },
    SaveArtefact {
        id: Option<ArtefactId>,
        artefact: Artefact,
    },
    SetArchived {
        id: ArtefactId,
        archived: bool,
    },
    SaveOutcome {
        id: Option<OutcomeId>,
        outcome: Outcome,
    },
    SaveRelease {
        id: Option<ReleaseId>,
        release: ReleaseTarget,
    },
    SaveGate {
        id: Option<GateId>,
        definition: GateDefinition,
    },
    RecordGateDecision {
        id: GateId,
        decision: GateDecision,
    },
    SaveConfiguration {
        id: Option<ConfigurationId>,
        manifest: DraftManifest,
    },
    ReleaseConfiguration {
        id: ConfigurationId,
        approval: ReleaseApproval,
    },
    ReviseConfiguration {
        id: ConfigurationId,
        revision: String,
    },
    AddRelationship(Relationship),
    SaveBuild {
        id: Option<BuildId>,
        planned: Box<BuildPlan>,
    },
    RecordBuild {
        id: BuildId,
        execution: BuildExecution,
    },
    ReportBuildIssue {
        build: BuildId,
        reported: chrono::NaiveDate,
        title: String,
    },
    CarryBuildIssue {
        id: BuildIssueId,
        build: BuildId,
    },
    ResolveBuildIssue {
        id: BuildIssueId,
        review: EvidenceReview,
    },
    RemoveRelationship(Relationship),
    NewRequirement {
        key: String,
        definition: RequirementDefinition,
    },
    ReviseRequirement {
        previous: RequirementRevisionId,
        definition: RequirementDefinition,
    },
    UpdateRequirement {
        id: RequirementRevisionId,
        definition: RequirementDefinition,
    },
    RetireRequirement {
        id: RequirementRevisionId,
        retirement: Retirement,
    },
    SaveVerification {
        id: Option<VerificationId>,
        activity: Activity,
    },
    RecordVerification(Run),
    RecordApplicability(ApplicabilityReview),
    SaveQuestion {
        id: Option<QuestionId>,
        question: Box<Question>,
    },
    RecordFinding(Finding),
    ApplyLearningRisk(RiskAction),
    Manufacturing(Box<manufacturing::Edit>),
}

#[derive(Debug, Eq, PartialEq)]
pub struct Trace {
    pub relationships: Vec<Relationship>,
    pub truncated: bool,
}

impl Default for EngineeringGraph {
    fn default() -> Self {
        Self {
            handoffs: BTreeMap::new(),
            artefacts: BTreeMap::new(),
            outcomes: BTreeMap::new(),
            releases: BTreeMap::new(),
            gates: BTreeMap::new(),
            handovers: BTreeMap::new(),
            configurations: BTreeMap::new(),
            builds: BTreeMap::new(),
            build_issues: BTreeMap::new(),
            requirements: BTreeMap::new(),
            requirement_revisions: BTreeMap::new(),
            verification_activities: BTreeMap::new(),
            verification_runs: BTreeMap::new(),
            verification_reviews: BTreeMap::new(),
            learning_questions: BTreeMap::new(),
            learning_findings: BTreeMap::new(),
            learning_risk_actions: Vec::new(),
            github: None,
            relationships: BTreeSet::new(),
            next_id: 1,
        }
    }
}

impl EngineeringGraph {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn artefacts(&self) -> &BTreeMap<ArtefactId, Artefact> {
        &self.artefacts
    }

    pub fn relationships(&self) -> &BTreeSet<Relationship> {
        &self.relationships
    }

    pub fn github(&self) -> Option<&github::Connector> {
        self.github.as_ref()
    }

    pub fn check_history(&self, previous: &Self) -> Result<(), HistoryViolation> {
        use HistoryViolation::*;
        if !self.preserves_gate_history(previous) {
            return Err(GateDecision);
        }
        if !self.preserves_manufacturing(previous) {
            return Err(ManufacturingReview);
        }
        if !self.preserves_released_configurations(previous) {
            return Err(ReleasedConfiguration);
        }
        if !self.preserves_build_history(previous) {
            return Err(Build);
        }
        if !self.preserves_requirement_history(previous) {
            return Err(Requirement);
        }
        if !self.preserves_verification_history(previous) {
            return Err(Verification);
        }
        if !self.preserves_learning_history(previous) {
            return Err(Learning);
        }
        if self
            .github
            .as_ref()
            .zip(previous.github.as_ref())
            .is_some_and(|(current, previous)| !current.preserves_observations(previous))
        {
            return Err(ConnectorObservation);
        }
        if self.artefacts.iter().any(|(id, artefact)| {
            previous
                .artefacts
                .get(id)
                .is_some_and(|old| !old.reference.same_identity(&artefact.reference))
        }) {
            return Err(ArtefactIdentity);
        }
        Ok(())
    }

    /// Follow incident relationships in either direction, retaining edge direction in the result.
    pub fn trace(&self, origin: Endpoint, limit: usize) -> Trace {
        let mut incident = BTreeMap::<_, Vec<_>>::new();
        for &relationship in &self.relationships {
            incident
                .entry(relationship.from)
                .or_default()
                .push(relationship);
            incident
                .entry(relationship.to)
                .or_default()
                .push(relationship);
        }

        let mut queue = VecDeque::from([origin]);
        let mut nodes = BTreeSet::from([origin]);
        let mut seen = BTreeSet::new();
        let mut relationships = Vec::new();
        while let Some(endpoint) = queue.pop_front() {
            for &relationship in incident.get(&endpoint).into_iter().flatten() {
                if !seen.insert(relationship) {
                    continue;
                }
                if relationships.len() == limit {
                    return Trace {
                        relationships,
                        truncated: true,
                    };
                }
                relationships.push(relationship);
                let neighbour = if relationship.from == endpoint {
                    relationship.to
                } else {
                    relationship.from
                };
                if nodes.insert(neighbour) {
                    queue.push_back(neighbour);
                }
            }
        }
        Trace {
            relationships,
            truncated: false,
        }
    }

    pub fn validate(&self, plan: &Plan) -> Result<(), PlanError> {
        let ids = self
            .artefacts
            .keys()
            .map(|id| id.0)
            .chain(self.outcomes.keys().map(|id| id.0))
            .chain(self.releases.keys().map(|id| id.0))
            .chain(self.gates.keys().map(|id| id.0))
            .chain(self.configurations.keys().map(|id| id.0))
            .chain(self.builds.keys().map(|id| id.0))
            .chain(self.build_issues.keys().map(|id| id.0))
            .chain(self.requirements.keys().map(|id| id.0))
            .chain(self.requirement_revisions.keys().map(|id| id.0))
            .chain(self.verification_activities.keys().map(|id| id.0))
            .chain(self.verification_runs.keys().map(|id| id.0))
            .chain(self.verification_reviews.keys().map(|id| id.0))
            .chain(self.learning_questions.keys().map(|id| id.0))
            .chain(self.learning_findings.keys().map(|id| id.0));
        let mut seen = BTreeSet::new();
        if self.next_id == 0
            || ids
                .into_iter()
                .any(|id| id == 0 || id >= self.next_id || !seen.insert(id))
        {
            return Err(invalid("Invalid engineering identities."));
        }
        for artefact in self.artefacts.values() {
            artefact.validate()?;
        }
        self.validate_outcomes()?;
        self.validate_gates(plan)?;
        self.validate_configurations()?;
        self.validate_builds(plan)?;
        self.validates_requirements()?;
        self.validate_verification(plan)?;
        self.validate_learning(plan)?;
        self.validate_manufacturing(plan)?;
        self.validate_handoffs()?;
        if let Some(connector) = &self.github {
            github::validate(plan, connector)?;
        }
        if self.relationships.is_empty() {
            return Ok(());
        }
        let tasks: BTreeSet<_> = plan.tasks.iter().map(|task| task.id).collect();
        let backlog: BTreeSet<_> = plan.backlog.items().iter().map(|item| item.id).collect();
        let mut scheduled_items = BTreeSet::new();
        for relationship in &self.relationships {
            for endpoint in [relationship.from, relationship.to] {
                let exists = match endpoint {
                    Endpoint::Task(id) => tasks.contains(&id),
                    Endpoint::Backlog(id) => backlog.contains(&id),
                    Endpoint::Artefact(id) => self.artefacts.contains_key(&id),
                    Endpoint::Record(id) => plan.project_records.entries.contains_key(&id),
                    Endpoint::Outcome(id) => self.outcomes.contains_key(&id),
                    Endpoint::Release(id) => self.releases.contains_key(&id),
                    Endpoint::Build(id) => self.builds.contains_key(&id),
                    Endpoint::Requirement(id) => self.requirement_revisions.contains_key(&id),
                };
                if !exists {
                    return Err(invalid(format!(
                        "Engineering relationship target {endpoint} is missing. Remove the relationship before deleting its target."
                    )));
                }
            }
            if !relationship.is_compatible(plan) {
                return Err(invalid(format!(
                    "The ‘{}’ relationship cannot connect {} to {}. Choose a supported source and target.",
                    relationship.kind.label(),
                    relationship.from,
                    relationship.to
                )));
            }
            if relationship.kind == RelationshipKind::ScheduledAs
                && !scheduled_items.insert(relationship.from)
            {
                return Err(invalid(
                    "Choose one scheduling anchor for each backlog item.",
                ));
            }
        }
        Ok(())
    }

    pub(crate) fn edit(plan: &mut Plan, edit: Edit) -> Result<(), PlanError> {
        let graph = &mut plan.engineering;
        match edit {
            Edit::SaveArtefact {
                id: Some(id),
                artefact,
            } => {
                let previous = graph
                    .artefacts
                    .get_mut(&id)
                    .ok_or_else(|| missing_artefact(id))?;
                if !previous.reference.same_identity(&artefact.reference) {
                    return Err(invalid(
                        "Add a separate engineering artefact to reference a different external object or revision.",
                    ));
                }
                *previous = artefact;
            }
            Edit::SaveArtefact { id: None, artefact } => {
                let id = graph.allocate_identity()?;
                graph.artefacts.insert(ArtefactId(id), artefact);
            }
            Edit::SetArchived { id, archived } => {
                graph
                    .artefacts
                    .get_mut(&id)
                    .ok_or_else(|| missing_artefact(id))?
                    .archived = archived;
            }
            Edit::SaveOutcome { id, outcome } => graph.save_outcome(id, outcome)?,
            Edit::SaveRelease { id, release } => graph.save_release(id, release)?,
            Edit::SaveGate { id, definition } => {
                if id.is_some_and(|id| graph.handovers.contains_key(&id)) {
                    return Err(invalid(
                        "Edit this stage gate through Manufacturing handover.",
                    ));
                }
                graph.save_gate(id, definition)?;
            }
            Edit::RecordGateDecision { id, decision } => {
                if graph.handovers.contains_key(&id) {
                    return Err(invalid(
                        "Record this decision through Manufacturing handover.",
                    ));
                }
                graph.record_gate_decision(id, decision)?;
            }
            Edit::EvidenceHandoff {
                request,
                actor,
                date,
            } => Self::handoff(plan, *request, actor, date)?,
            Edit::Manufacturing(edit) => manufacturing::edit(plan, *edit)?,
            Edit::SaveConfiguration { id, manifest } => graph.save_configuration(id, manifest)?,
            Edit::ReleaseConfiguration { id, approval } => {
                graph.release_configuration(id, approval)?
            }
            Edit::ReviseConfiguration { id, revision } => {
                graph.revise_configuration(id, revision)?
            }
            Edit::SaveBuild { id, planned } => graph.save_build(id, *planned)?,
            Edit::RecordBuild { id, execution } => {
                let actual = plan.engineering.prepare_execution(id, execution, plan)?;
                plan.engineering
                    .builds
                    .get_mut(&id)
                    .ok_or_else(|| invalid("This prototype build no longer exists."))?
                    .actual = Some(actual);
            }
            Edit::ReportBuildIssue {
                build,
                reported,
                title,
            } => graph.record_build_issue(build, reported, title)?,
            Edit::CarryBuildIssue { id, build } => graph.carry_build_issue(id, build)?,
            Edit::ResolveBuildIssue { id, review } => graph.resolve_build_issue(id, review)?,
            Edit::NewRequirement { key, definition } => graph.new_requirement(key, definition)?,
            Edit::ReviseRequirement {
                previous,
                definition,
            } => graph.revise_requirement(previous, definition)?,
            Edit::UpdateRequirement { id, definition } => {
                graph.update_requirement(id, definition)?
            }
            Edit::RetireRequirement { id, retirement } => {
                graph.retire_requirement(id, retirement)?
            }
            Edit::SaveVerification { id, activity } => {
                graph.save_verification_activity(id, activity)?
            }
            Edit::RecordVerification(run) => graph.record_verification_run(run)?,
            Edit::RecordApplicability(review) => graph.record_applicability(review)?,
            Edit::SaveQuestion { id, question } => graph.save_question(id, *question)?,
            Edit::RecordFinding(finding) => graph.record_finding(finding)?,
            Edit::ApplyLearningRisk(action) => Self::record_risk_action(plan, action)?,
            Edit::AddRelationship(relationship) => {
                if let Endpoint::Requirement(id) = relationship.from {
                    graph.require_editable_revision(id)?;
                }
                graph.relationships.insert(relationship);
            }
            Edit::RemoveRelationship(relationship) => {
                if let Endpoint::Requirement(id) = relationship.from {
                    graph.require_editable_revision(id)?;
                }
                graph.relationships.remove(&relationship);
            }
        }
        Ok(())
    }

    fn allocate_identity(&mut self) -> Result<u32, PlanError> {
        let id = self.next_id;
        self.next_id = id
            .checked_add(1)
            .ok_or_else(|| invalid("The engineering identity limit was reached."))?;
        Ok(id)
    }
}

impl Edit {
    pub(crate) fn creates_identity(&self) -> bool {
        if let Self::EvidenceHandoff { request, .. } = self {
            return matches!(request.as_ref(),handoff::Request::Review(d) if d.disposition!=handoff::Disposition::Rework && d.scope.as_ref().is_some_and(|s|matches!(s.check,handoff::Check::Verification(_))));
        }
        if let Self::Manufacturing(edit) = self {
            return matches!(edit.as_ref(), manufacturing::Edit::Create { .. });
        }
        matches!(
            self,
            Self::SaveArtefact { id: None, .. }
                | Self::SaveOutcome { id: None, .. }
                | Self::SaveRelease { id: None, .. }
                | Self::SaveGate { id: None, .. }
                | Self::SaveConfiguration { id: None, .. }
                | Self::ReviseConfiguration { .. }
                | Self::SaveBuild { id: None, .. }
                | Self::ReportBuildIssue { .. }
                | Self::NewRequirement { .. }
                | Self::ReviseRequirement { .. }
                | Self::SaveVerification { id: None, .. }
                | Self::RecordVerification(_)
                | Self::RecordApplicability(_)
                | Self::SaveQuestion { id: None, .. }
                | Self::RecordFinding(_)
        )
    }
}

impl Artefact {
    fn validate(&self) -> Result<(), PlanError> {
        require_text(&self.title, "a title")?;
        require_text(&self.reference.source, "a reference source")?;
        require_text(&self.reference.object, "an external object ID")?;
        if let Some(revision) = &self.reference.revision {
            require_text(revision, "a revision")?;
        }
        if let Some(observation) = &self.reference.observation {
            require_text(&observation.state, "an observed state")?;
        }
        let url = &self.reference.url;
        let location = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"));
        if !location.is_some_and(|location| {
            !location
                .split(['/', '?', '#'])
                .next()
                .unwrap_or_default()
                .is_empty()
                && !location
                    .chars()
                    .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
        }) {
            return Err(invalid(
                "Enter an HTTP or HTTPS link for the engineering reference.",
            ));
        }
        Ok(())
    }
}

impl ExternalReference {
    fn same_identity(&self, other: &Self) -> bool {
        self.source == other.source
            && self.object == other.object
            && self.revision == other.revision
    }
}

impl Relationship {
    fn is_compatible(self, plan: &Plan) -> bool {
        use Endpoint::{Artefact, Backlog, Build, Outcome, Record, Release, Requirement, Task};
        use RelationshipKind::{
            AffectedBy, AllocatedTo, ContributesTo, DependsOn, ImplementedBy, Produces,
            RequiredFor, ScheduledAs, SuppliedBy, Targets, VerificationPlannedBy,
        };

        match (self.kind, self.from, self.to) {
            (Produces, Task(_) | Backlog(_), Artefact(_)) => true,
            (DependsOn, Artefact(from), Artefact(to)) => from != to,
            (SuppliedBy, Artefact(_), Record(id)) => plan
                .project_records
                .entries
                .get(&id)
                .is_some_and(|record| matches!(record.kind, ProjectRecordKind::Supplier(_))),
            (AffectedBy, Artefact(_), Record(id)) => plan
                .project_records
                .entries
                .get(&id)
                .is_some_and(|record| matches!(record.kind, ProjectRecordKind::Change { .. })),
            (ContributesTo, Backlog(_), Outcome(_))
            | (RequiredFor, Backlog(_) | Outcome(_), Release(_)) => true,
            (ScheduledAs, Backlog(_), Task(id)) => {
                plan.index(id).is_some_and(|row| !plan.is_summary(row))
                    && !plan.backlog.blocks().contains(&id)
            }
            (AllocatedTo, Requirement(_), Artefact(_)) => true,
            (ImplementedBy, Requirement(_), Task(_) | Backlog(_)) => true,
            (VerificationPlannedBy, Requirement(_), Task(_)) => true,
            (Targets, Requirement(_), Build(_) | Release(_)) => true,
            (Targets, Requirement(_), Task(id)) => plan
                .index(id)
                .is_some_and(|row| !plan.is_summary(row) && plan.tasks[row].duration.is_zero()),
            _ => false,
        }
    }
}

impl RelationshipKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Produces => "produces",
            Self::DependsOn => "depends on",
            Self::SuppliedBy => "is supplied by",
            Self::AffectedBy => "is affected by",
            Self::ContributesTo => "contributes to",
            Self::RequiredFor => "is required for",
            Self::ScheduledAs => "is scheduled as",
            Self::AllocatedTo => "is allocated to",
            Self::ImplementedBy => "is implemented by",
            Self::Targets => "targets",
            Self::VerificationPlannedBy => "has verification planned by",
        }
    }
}

impl Endpoint {
    pub(crate) fn exists_in(self, plan: &Plan) -> bool {
        match self {
            Self::Task(id) => plan.index(id).is_some(),
            Self::Backlog(id) => plan.backlog.item(id).is_some(),
            Self::Artefact(id) => plan.engineering.artefacts.contains_key(&id),
            Self::Record(id) => plan.project_records.entries.contains_key(&id),
            Self::Outcome(id) => plan.engineering.outcomes.contains_key(&id),
            Self::Release(id) => plan.engineering.releases.contains_key(&id),
            Self::Build(id) => plan.engineering.builds.contains_key(&id),
            Self::Requirement(id) => plan.engineering.requirement_revisions.contains_key(&id),
        }
    }
}

impl fmt::Display for ArtefactId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl fmt::Display for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Task(id) => write!(f, "task #{id}"),
            Self::Backlog(id) => write!(f, "backlog item #{}", id.0),
            Self::Artefact(id) => write!(f, "artefact #{id}"),
            Self::Record(id) => write!(f, "project record #{id}"),
            Self::Outcome(id) => write!(f, "outcome #{}", id.0),
            Self::Release(id) => write!(f, "release #{}", id.0),
            Self::Build(id) => write!(f, "build #{}", id.0),
            Self::Requirement(id) => write!(f, "requirement revision #{}", id.0),
        }
    }
}

fn require_text(value: &str, field: &str) -> Result<(), PlanError> {
    if value.trim().is_empty() {
        return Err(invalid(format!(
            "Enter {field} for the engineering artefact."
        )));
    }
    Ok(())
}

fn missing_artefact(id: ArtefactId) -> PlanError {
    invalid(format!("Engineering artefact #{id} no longer exists."))
}

fn invalid(message: impl Into<String>) -> PlanError {
    PlanError::Invalid(message.into())
}
