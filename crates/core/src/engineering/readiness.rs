use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use crate::{
    Plan, PlanError, Schedule, TaskId,
    project_records::{ProjectRecordId, ProjectRecordKind},
    scenarios::Revision,
    schedule_risk::Percentiles,
    server_api::{ProjectAccess, WorkTarget},
};

use super::{
    Endpoint, RelationshipKind,
    builds::{Build, BuildId, Prerequisite, ReadinessSource, ReadinessState},
    configurations::ConfigurationId,
    gates::{DecisionResult, EvidenceState, GateId, ReviewState, StageGate},
    learning::{QuestionId, ReadinessTarget},
    outcomes::{OutcomeId, ReleaseId},
    requirements::{RequirementRevisionId, RequirementStatus},
    verification::{CoverageState, Scope, VerificationId},
};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Report {
    pub revision: Revision,
    pub generated: DateTime<Utc>,
    pub status_date: Option<NaiveDate>,
    pub targets: Vec<Target>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "type", content = "id", rename_all = "snake_case")]
pub enum Destination {
    Build(BuildId),
    Gate(GateId),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Target {
    pub id: Destination,
    pub title: String,
    pub owner: String,
    pub milestone: TaskId,
    pub target_date: Option<NaiveDate>,
    pub current_forecast: Option<NaiveDate>,
    pub configuration: Option<Configuration>,
    pub releases: BTreeSet<String>,
    pub state: State,
    pub confidence: Confidence,
    pub work: BTreeSet<WorkTarget>,
    pub facts: Vec<Fact>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Configuration {
    pub id: ConfigurationId,
    pub title: String,
    pub revision: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Ready,
    Blocked,
    AwaitingEvidence,
    AwaitingReview,
    AcceptedException,
    Recorded,
    Unavailable,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "Ready",
            Self::Blocked => "Blocked",
            Self::AwaitingEvidence => "Awaiting evidence",
            Self::AwaitingReview => "Awaiting review",
            Self::AcceptedException => "Accepted exception",
            Self::Recorded => "Recorded",
            Self::Unavailable => "Unavailable",
        }
    }

    fn prevents_progress(self) -> bool {
        matches!(
            self,
            Self::Blocked | Self::AwaitingEvidence | Self::AwaitingReview | Self::Unavailable
        )
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Domain {
    Configuration,
    Supply,
    Verification,
    Gate,
    Experiment,
    External,
}

impl Domain {
    pub fn label(self) -> &'static str {
        match self {
            Self::Configuration => "Configuration",
            Self::Supply => "Supply",
            Self::Verification => "Verification",
            Self::Gate => "Gate",
            Self::Experiment => "Experiment",
            Self::External => "External evidence",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceStateSummary {
    Missing,
    Unconfirmed,
    Stale,
    Unavailable,
    NotApplicable,
    Recorded,
}

impl EvidenceStateSummary {
    pub fn label(self) -> &'static str {
        match self {
            Self::Missing => "Missing",
            Self::Unconfirmed => "Unconfirmed",
            Self::Stale => "Stale",
            Self::Unavailable => "Unavailable",
            Self::NotApplicable => "Not applicable",
            Self::Recorded => "Recorded",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", content = "id", rename_all = "snake_case")]
pub enum Source {
    Configuration(ConfigurationId),
    Supplier(ProjectRecordId),
    Task(TaskId),
    Backlog(crate::backlog::ItemId),
    Gate(GateId),
    Build(BuildId),
    Learning(QuestionId),
    Requirement(RequirementRevisionId),
    Verification(VerificationId),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Fact {
    pub domain: Domain,
    pub title: String,
    pub owner: Option<String>,
    pub state: State,
    pub evidence: EvidenceStateSummary,
    pub reason: String,
    pub source: Source,
    pub observed: Option<NaiveDate>,
    pub forecast: Option<NaiveDate>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub work: BTreeSet<WorkTarget>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "state", content = "percentiles", rename_all = "snake_case")]
pub enum Confidence {
    NotCalculated,
    Stale,
    Current(Percentiles),
}

impl Confidence {
    pub fn summary(self) -> String {
        match self {
            Self::NotCalculated => "Not calculated".into(),
            Self::Stale => "Stale simulation".into(),
            Self::Current(values) => format!(
                "P50 {} · P80 {} · P90 {}",
                values.p50, values.p80, values.p90
            ),
        }
    }
}

impl Source {
    pub fn label(self) -> String {
        match self {
            Self::Configuration(id) => format!("Configuration #{}", id.0),
            Self::Supplier(id) => format!("Supplier commitment #{}", id.0),
            Self::Task(id) => format!("Task #{id}"),
            Self::Backlog(id) => format!("Backlog item #{}", id.0),
            Self::Gate(id) => format!("Gate #{}", id.0),
            Self::Build(id) => format!("Build #{}", id.0),
            Self::Learning(id) => format!("Learning question #{}", id.0),
            Self::Requirement(id) => format!("Requirement revision #{}", id.0),
            Self::Verification(id) => format!("Verification activity #{}", id.0),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "state", content = "targets", rename_all = "snake_case")]
pub enum Assignment {
    Unavailable,
    Linked(Vec<AssignmentTarget>),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AssignmentTarget {
    pub id: Destination,
    pub title: String,
    pub state: State,
    pub target_date: Option<NaiveDate>,
    pub current_forecast: Option<NaiveDate>,
    pub releases: BTreeSet<String>,
    pub blockers: Vec<Fact>,
}

impl Report {
    pub fn rows(&self) -> impl Iterator<Item = (&Target, Option<&Fact>)> {
        self.targets.iter().flat_map(|target| {
            std::iter::once((target, None))
                .chain(target.facts.iter().map(move |fact| (target, Some(fact))))
        })
    }

    pub fn assignment(&self, work: WorkTarget) -> Assignment {
        Assignment::Linked(
            self.targets
                .iter()
                .filter(|target| target.work.contains(&work))
                .map(|target| AssignmentTarget {
                    id: target.id,
                    title: target.title.clone(),
                    state: target.state,
                    target_date: target.target_date,
                    current_forecast: target.current_forecast,
                    releases: target.releases.clone(),
                    blockers: target
                        .facts
                        .iter()
                        .filter(|fact| {
                            fact.state.prevents_progress()
                                || fact.work.contains(&work)
                                    && matches!(
                                        fact.evidence,
                                        EvidenceStateSummary::Stale
                                            | EvidenceStateSummary::Unavailable
                                    )
                        })
                        .cloned()
                        .collect(),
                })
                .collect(),
        )
    }
}

impl Target {
    pub fn blockers(&self) -> impl Iterator<Item = &Fact> {
        self.facts
            .iter()
            .filter(|fact| fact.state.prevents_progress())
    }
}

pub fn calculate(
    plan: &Plan,
    schedule: &Schedule,
    generated: DateTime<Utc>,
) -> Result<Report, PlanError> {
    let revision = Revision::of(plan)?;
    let graph = &plan.engineering;
    let context = Context {
        plan,
        schedule,
        requirements: graph.requirement_coverage(None),
        risk: plan
            .schedule_risk
            .current(plan)
            .map(|run| &run.simulation.milestones),
        indexes: plan
            .tasks
            .iter()
            .enumerate()
            .map(|(index, task)| (task.id, index))
            .collect(),
    };
    let mut targets = graph
        .builds()
        .iter()
        .map(|(&id, build)| context.build(id, build))
        .collect::<Result<Vec<_>, _>>()?;
    targets.extend(
        graph
            .gates()
            .iter()
            .map(|(&id, gate)| context.gate(id, gate)),
    );
    targets.sort_by(|left, right| {
        (
            matches!(
                left.state,
                State::Recorded | State::Ready | State::AcceptedException
            ),
            left.target_date.is_none(),
            left.target_date,
            &left.title,
        )
            .cmp(&(
                matches!(
                    right.state,
                    State::Recorded | State::Ready | State::AcceptedException
                ),
                right.target_date.is_none(),
                right.target_date,
                &right.title,
            ))
    });
    Ok(Report {
        revision,
        generated,
        status_date: plan.resources.status_date,
        targets,
    })
}

pub fn for_access(
    plan: &Plan,
    schedule: Option<&Schedule>,
    access: ProjectAccess,
    generated: DateTime<Utc>,
) -> Option<Report> {
    if !access.can_read_engineering() || !access.can_read_schedule() {
        return None;
    }
    let visible = crate::shared_workspace::visible_plan(plan, access);
    calculate(&visible, schedule?, generated).ok()
}

struct Context<'a> {
    plan: &'a Plan,
    schedule: &'a Schedule,
    requirements: Vec<super::requirements::Coverage>,
    risk: Option<&'a BTreeMap<TaskId, crate::schedule_risk::Forecast>>,
    indexes: BTreeMap<TaskId, usize>,
}

impl Context<'_> {
    fn build(&self, id: BuildId, build: &Build) -> Result<Target, PlanError> {
        let plan = self.plan;
        let planned = &build.planned;
        let graph = &plan.engineering;
        let readiness = graph.build_readiness(id, plan, self.schedule)?;
        let configuration = graph
            .configurations()
            .get(&planned.configuration)
            .map(|config| Configuration {
                id: planned.configuration,
                title: config.manifest.title.clone(),
                revision: config.manifest.revision.clone(),
            });
        let mut work = BTreeSet::from([WorkTarget::Task(planned.milestone)]);
        let mut releases = BTreeSet::new();
        for prerequisite in planned.prerequisites.values() {
            if let Prerequisite::Gate { gate } = prerequisite
                && let Some(gate) = graph.gates().get(gate)
            {
                work.extend(self.outcome_work(gate.definition.outcome, gate.definition.release));
                if let Some(release) = gate
                    .definition
                    .release
                    .and_then(|release| graph.releases().get(&release))
                {
                    releases.insert(release.title.clone());
                }
            }
        }
        let mut facts: Vec<_> = readiness
            .checks
            .into_iter()
            .map(|check| {
                let (domain, owner, source, related) = self.check_source(id, &check);
                Fact {
                    domain,
                    title: check.title,
                    owner,
                    source,
                    work: related,
                    state: from_readiness(check.now),
                    evidence: evidence_from_readiness(check.now, check.observed),
                    reason: if check.forecast_reason.is_empty() {
                        check.reason
                    } else {
                        format!("{} · {}", check.reason, check.forecast_reason)
                    },
                    observed: check.observed,
                    forecast: check.forecast_date,
                    links: Vec::new(),
                }
            })
            .collect();
        let scopes = self.requirements.iter().filter(|coverage| {
            coverage.targets.contains(&Endpoint::Build(id))
                || coverage
                    .targets
                    .contains(&Endpoint::Task(planned.milestone))
                || planned
                    .prerequisites
                    .values()
                    .any(|prerequisite| match prerequisite {
                        Prerequisite::Gate { gate } => {
                            graph.gates().get(gate).is_some_and(|stage| {
                                stage.definition.release.is_some_and(|release| {
                                    coverage.targets.contains(&Endpoint::Release(release))
                                }) || stage.definition.outcome.is_some_and(|outcome| {
                                    coverage.targets.contains(&Endpoint::Outcome(outcome))
                                })
                            })
                        }
                        _ => false,
                    })
        });
        for coverage in scopes.filter(|coverage| coverage.current && !coverage.retired) {
            let definition = &graph.requirement_revisions()[&coverage.id].definition;
            if definition.status != RequirementStatus::Active {
                continue;
            }
            let scope = Scope {
                requirement: coverage.id,
                configuration: planned.configuration,
                build: Some(id),
            };
            facts.push(self.verification(scope, coverage));
        }
        for fact in &facts {
            work.extend(&fact.work);
        }
        self.include_time_blocks(&mut work);
        self.external(&work, &mut facts);
        let state = if build.actual.is_some() {
            State::Recorded
        } else {
            readiness_state(&facts, from_readiness(readiness.now))
        };
        Ok(Target {
            id: Destination::Build(id),
            title: planned.title.clone(),
            owner: planned.owner.clone(),
            milestone: planned.milestone,
            target_date: self
                .target_date(planned.milestone)
                .or(readiness.planned_milestone),
            current_forecast: readiness.forecast_by,
            configuration,
            releases,
            state,
            confidence: self.confidence(planned.milestone),
            work,
            facts,
        })
    }

    fn gate(&self, id: GateId, gate: &StageGate) -> Target {
        let definition = &gate.definition;
        let graph = &self.plan.engineering;
        let mut work = self.outcome_work(definition.outcome, definition.release);
        work.insert(WorkTarget::Task(definition.milestone));
        let last = gate.decisions.last();
        let manufacturing = graph.manufacturing_index(self.plan, id);
        let mut facts: Vec<_> = definition.criteria.iter().map(|(&criterion_id, criterion)| {
      let excepted = matches!(last.map(|decision| &decision.result), Some(DecisionResult::ProceedWithExceptions { exceptions })
        if gate.review_state() == ReviewState::ProceedWithExceptions && exceptions.contains_key(&criterion_id));
      let (state, evidence, reason) = match (criterion.mandatory, criterion.state, excepted) {
        (_, EvidenceState::Satisfied, _) => (State::Ready, EvidenceStateSummary::Recorded, "Criterion evidence was accepted"),
        (_, _, true) => (State::AcceptedException, EvidenceStateSummary::Recorded, "Reviewer approved a named exception"),
        (false, _, _) => (State::Recorded, EvidenceStateSummary::NotApplicable, "Optional criterion does not block the gate"),
        (true, EvidenceState::Unmet, _) => (State::Blocked, EvidenceStateSummary::Recorded, "Mandatory criterion was not met"),
        (true, EvidenceState::Unknown, _) => (State::AwaitingEvidence,
          if criterion.evidence.is_empty() { EvidenceStateSummary::Missing } else { EvidenceStateSummary::Unconfirmed },
          "Mandatory criterion has no accepted evidence"),
      };
      Fact { domain: Domain::Gate, title: criterion.title.clone(), owner: Some(criterion.owner.clone()), state, evidence, reason: reason.into(),
        source: Source::Gate(id), observed: None, forecast: None, links: Vec::new(), work: work.clone() }
    }).collect();
        if let Some(index) = &manufacturing {
            facts = index.findings.iter().map(|finding| {
        use super::manufacturing::CheckState;
        let excepted = !index.requires_review && matches!(last.map(|review| &review.result),
          Some(DecisionResult::ProceedWithExceptions { exceptions }) if exceptions.contains_key(&finding.id));
        let (state, evidence) = match finding.state {
          CheckState::Accepted => (State::Ready, EvidenceStateSummary::Recorded),
          CheckState::NotApplicable => (State::Recorded, EvidenceStateSummary::NotApplicable),
          _ if excepted => (State::AcceptedException, EvidenceStateSummary::Recorded),
          _ if !finding.required => (State::Recorded, EvidenceStateSummary::Unconfirmed),
          CheckState::Reassess => (State::AwaitingReview, EvidenceStateSummary::Stale),
          CheckState::Unavailable => (State::AwaitingEvidence, EvidenceStateSummary::Unconfirmed),
          CheckState::Unresolved => (State::AwaitingEvidence, EvidenceStateSummary::Missing),
        };
        let links = finding.basis.artefacts.iter().map(|source| source.url.clone())
          .chain(finding.verification_evidence.iter().map(|source| source.url.clone())).collect();
        let reason = if excepted { "Reviewer approved a named exception".into() } else { finding.reason.clone() };
        Fact { domain: Domain::Gate, title: finding.title.clone(), owner: Some(finding.owner.clone()),
          state, evidence, reason, source: Source::Gate(id), forecast: None,
          observed: finding.assessment.as_ref().map(|assessment| assessment.recorded), links, work: work.clone() }
      }).collect();
        }
        for question in graph.learning_blockers(ReadinessTarget::Gate(id)) {
            let experiment = &graph.learning_questions()[&question.id];
            let related = experiment
                .experiments
                .iter()
                .copied()
                .map(WorkTarget::Backlog)
                .collect();
            facts.push(Fact {
                domain: Domain::Experiment,
                title: question.question,
                owner: Some(question.owner),
                state: State::Blocked,
                evidence: if question.latest.is_some() {
                    EvidenceStateSummary::Unconfirmed
                } else {
                    EvidenceStateSummary::Missing
                },
                reason: question
                    .conclusion
                    .map_or(
                        "No experiment result recorded",
                        super::learning::Conclusion::label,
                    )
                    .into(),
                source: Source::Learning(question.id),
                observed: question.date,
                forecast: None,
                links: Vec::new(),
                work: related,
            });
        }
        let review = gate.review_state();
        let review = if matches!(
            review,
            ReviewState::Proceed | ReviewState::ProceedWithExceptions
        ) && manufacturing
            .as_ref()
            .is_some_and(|index| index.requires_review)
        {
            ReviewState::ReviewRequired
        } else {
            review
        };
        if matches!(
            review,
            ReviewState::Hold
                | ReviewState::Rework
                | ReviewState::AwaitingDecision
                | ReviewState::ReviewRequired
        ) {
            let (state, evidence, reason) = match review {
                ReviewState::Hold => (
                    State::Blocked,
                    EvidenceStateSummary::Recorded,
                    "Reviewer put the gate on hold",
                ),
                ReviewState::Rework => (
                    State::Blocked,
                    EvidenceStateSummary::Recorded,
                    "Reviewer requested rework",
                ),
                ReviewState::ReviewRequired => (
                    State::AwaitingReview,
                    EvidenceStateSummary::Stale,
                    "Gate evidence changed after the last decision",
                ),
                _ => (
                    State::AwaitingReview,
                    EvidenceStateSummary::Missing,
                    "Reviewer has yet to record a decision",
                ),
            };
            let related = match last.map(|decision| &decision.result) {
                Some(DecisionResult::Hold { follow_up } | DecisionResult::Rework { follow_up }) => {
                    follow_up
                        .tasks
                        .iter()
                        .copied()
                        .map(WorkTarget::Task)
                        .collect()
                }
                _ => BTreeSet::new(),
            };
            facts.push(Fact {
                domain: Domain::Gate,
                title: "Gate decision".into(),
                owner: Some(definition.reviewer.clone()),
                state,
                evidence,
                reason: reason.into(),
                source: Source::Gate(id),
                observed: last.map(|decision| decision.recorded.date_naive()),
                forecast: None,
                links: Vec::new(),
                work: related,
            });
        }
        for fact in &facts {
            work.extend(&fact.work);
        }
        self.include_time_blocks(&mut work);
        self.external(&work, &mut facts);
        let state = readiness_state(
            &facts,
            match review {
                ReviewState::Proceed => State::Ready,
                ReviewState::ProceedWithExceptions => State::AcceptedException,
                _ => State::AwaitingReview,
            },
        );
        Target {
            id: Destination::Gate(id),
            title: definition.title.clone(),
            owner: definition.reviewer.clone(),
            milestone: definition.milestone,
            target_date: self
                .target_date(definition.milestone)
                .or_else(|| self.finish(definition.milestone)),
            current_forecast: self.finish(definition.milestone),
            configuration: manufacturing.map(|index| Configuration {
                id: index.current.id,
                title: index.current.title,
                revision: index.current.revision,
            }),
            releases: definition
                .release
                .and_then(|release| graph.releases().get(&release))
                .map(|release| release.title.clone())
                .into_iter()
                .collect(),
            state,
            confidence: self.confidence(definition.milestone),
            work,
            facts,
        }
    }

    fn check_source(
        &self,
        build: BuildId,
        check: &super::builds::ReadinessCheck,
    ) -> (Domain, Option<String>, Source, BTreeSet<WorkTarget>) {
        let graph = &self.plan.engineering;
        match check.source {
            ReadinessSource::Configuration(id) => (
                Domain::Configuration,
                graph
                    .configurations()
                    .get(&id)
                    .map(|config| config.manifest.owner.clone()),
                Source::Configuration(id),
                BTreeSet::new(),
            ),
            ReadinessSource::Supplier(id) => {
                let record = &self.plan.project_records.entries[&id];
                let mut work: BTreeSet<_> =
                    record.tasks.iter().copied().map(WorkTarget::Task).collect();
                if let ProjectRecordKind::Supplier(supplier) = &record.kind
                    && let Some(flow) = &supplier.flow
                {
                    work.extend(flow.anchors.values().copied().map(WorkTarget::Task));
                }
                (
                    Domain::Supply,
                    Some(record.owner.clone()),
                    Source::Supplier(id),
                    work,
                )
            }
            ReadinessSource::Gate(id) => {
                let gate = &graph.gates()[&id].definition;
                (
                    Domain::Gate,
                    Some(gate.reviewer.clone()),
                    Source::Gate(id),
                    [WorkTarget::Task(gate.milestone)].into(),
                )
            }
            ReadinessSource::Task(id) => (
                Domain::Verification,
                self.task_owner(id),
                Source::Task(id),
                [WorkTarget::Task(id)].into(),
            ),
            ReadinessSource::Learning(id) => {
                let question = &graph.learning_questions()[&id];
                (
                    Domain::Experiment,
                    Some(question.owner.clone()),
                    Source::Learning(id),
                    question
                        .experiments
                        .iter()
                        .copied()
                        .map(WorkTarget::Backlog)
                        .collect(),
                )
            }
            ReadinessSource::Manual => (
                Domain::Verification,
                Some(graph.builds()[&build].planned.owner.clone()),
                Source::Build(build),
                BTreeSet::new(),
            ),
        }
    }

    fn verification(&self, scope: Scope, requirement: &super::requirements::Coverage) -> Fact {
        let graph = &self.plan.engineering;
        let coverage = graph.verification_coverage_with_impacts(self.plan, scope);
        let activity = coverage
            .activity
            .and_then(|id| graph.verification_activities().get(&id));
        let run = coverage
            .latest
            .and_then(|id| graph.verification_runs().get(&id));
        let definition = &graph.requirement_revisions()[&scope.requirement].definition;
        let work = requirement
            .work
            .iter()
            .chain(&requirement.verification_tasks)
            .copied()
            .filter_map(work_target)
            .chain(
                activity
                    .and_then(|activity| activity.task)
                    .map(WorkTarget::Task),
            )
            .collect();
        let state = match coverage.state {
            CoverageState::Passed => State::Ready,
            CoverageState::AcceptedException => State::AcceptedException,
            CoverageState::Failed => State::Blocked,
            CoverageState::ReviewRequired => State::AwaitingReview,
            _ => State::AwaitingEvidence,
        };
        let evidence = match (coverage.state, run) {
            (CoverageState::ReviewRequired, _) => EvidenceStateSummary::Stale,
            (_, None) => EvidenceStateSummary::Missing,
            (_, Some(run))
                if run.evidence.iter().any(|link| {
                    link.observation
                        .is_some_and(|observation| !observation.available)
                }) =>
            {
                EvidenceStateSummary::Unavailable
            }
            (_, Some(run))
                if run.evidence.iter().any(|link| {
                    link.observation
                        .is_none_or(|observation| observation.checked < run.recorded)
                }) =>
            {
                EvidenceStateSummary::Unconfirmed
            }
            _ => EvidenceStateSummary::Recorded,
        };
        Fact {
            domain: Domain::Verification,
            title: definition.statement.clone(),
            owner: Some(activity.map_or_else(
                || definition.owner.clone(),
                |activity| activity.owner.clone(),
            )),
            state,
            evidence,
            reason: coverage.reason.into(),
            source: coverage
                .activity
                .map_or(Source::Requirement(scope.requirement), Source::Verification),
            observed: run.map(|run| run.recorded),
            forecast: activity
                .and_then(|activity| activity.task)
                .and_then(|task| self.finish(task)),
            links: run
                .map(|run| run.evidence.iter().map(|link| link.url.clone()).collect())
                .unwrap_or_default(),
            work,
        }
    }

    fn external(&self, work: &BTreeSet<WorkTarget>, facts: &mut Vec<Fact>) {
        let Some(connector) = self.plan.engineering.github() else {
            return;
        };
        for link in connector.links() {
            let Some(related) = work_target(link.target).filter(|target| work.contains(target))
            else {
                continue;
            };
            if link.observation.is_some() && link.unavailable.is_none() {
                continue;
            }
            let source = match related {
                WorkTarget::Task(task) => Source::Task(task),
                WorkTarget::Backlog(item) => Source::Backlog(item),
            };
            facts.push(Fact {
                domain: Domain::External,
                title: "Linked external evidence".into(),
                owner: None,
                state: State::Recorded,
                evidence: if link.unavailable.is_some() && link.observation.is_some() {
                    EvidenceStateSummary::Stale
                } else if link.unavailable.is_some() {
                    EvidenceStateSummary::Unavailable
                } else {
                    EvidenceStateSummary::Unconfirmed
                },
                reason: link
                    .unavailable
                    .map_or(
                        "No remote observation recorded",
                        super::github::Unavailable::label,
                    )
                    .into(),
                source,
                observed: link.observed_at.map(|date| date.date_naive()),
                forecast: None,
                links: vec![link.reference.url(&connector.repository)],
                work: [related].into(),
            });
        }
    }

    fn include_time_blocks(&self, work: &mut BTreeSet<WorkTarget>) {
        let blocks: Vec<_> = work
            .iter()
            .filter_map(|source| {
                let WorkTarget::Backlog(item) = *source else {
                    return None;
                };
                self.plan.backlog.item(item)?.block.map(WorkTarget::Task)
            })
            .collect();
        work.extend(blocks);
    }

    fn outcome_work(
        &self,
        outcome: Option<OutcomeId>,
        release: Option<ReleaseId>,
    ) -> BTreeSet<WorkTarget> {
        let graph = &self.plan.engineering;
        let mut outcomes: BTreeSet<_> = outcome.into_iter().map(Endpoint::Outcome).collect();
        if let Some(release) = release {
            outcomes.extend(
                graph
                    .relationships()
                    .iter()
                    .filter(|relation| {
                        relation.kind == RelationshipKind::RequiredFor
                            && relation.to == Endpoint::Release(release)
                    })
                    .map(|relation| relation.from),
            );
        }
        let mut work: BTreeSet<_> = graph
            .relationships()
            .iter()
            .filter(|relation| {
                relation.kind == RelationshipKind::ContributesTo && outcomes.contains(&relation.to)
            })
            .filter_map(|relation| work_target(relation.from))
            .collect();
        work.extend(
            graph
                .relationships()
                .iter()
                .filter(|relation| {
                    relation.kind == RelationshipKind::ScheduledAs
                        && work_target(relation.from).is_some_and(|source| work.contains(&source))
                })
                .filter_map(|relation| work_target(relation.to))
                .collect::<Vec<_>>(),
        );
        work
    }

    fn confidence(&self, task: TaskId) -> Confidence {
        if let Some(milestones) = self.risk {
            milestones
                .get(&task)
                .map_or(Confidence::NotCalculated, |forecast| {
                    Confidence::Current(forecast.percentiles)
                })
        } else if self.plan.schedule_risk.saved.is_some() {
            Confidence::Stale
        } else {
            Confidence::NotCalculated
        }
    }

    fn target_date(&self, task: TaskId) -> Option<NaiveDate> {
        self.plan.deadline(task).map(|at| at.date()).or_else(|| {
            self.plan
                .baseline
                .as_ref()
                .and_then(|baseline| baseline.tasks.get(&task))
                .and_then(|task| task.finish)
                .map(|at| at.date())
        })
    }

    fn finish(&self, task: TaskId) -> Option<NaiveDate> {
        self.indexes
            .get(&task)
            .and_then(|&index| self.schedule.rows.get(index))
            .filter(|row| row.scheduled)
            .map(|row| row.finish.date)
    }

    fn task_owner(&self, task: TaskId) -> Option<String> {
        let assignments = &self.plan.resources.tasks.get(&task)?.assignments;
        let owners = assignments
            .keys()
            .filter_map(|id| self.plan.resources.pool.get(id))
            .filter(|resource| resource.kind == crate::ResourceKind::Work)
            .map(|resource| resource.name.as_str())
            .collect::<Vec<_>>();
        (!owners.is_empty()).then(|| owners.join(", "))
    }
}

fn evidence_from_readiness(
    state: ReadinessState,
    observed: Option<NaiveDate>,
) -> EvidenceStateSummary {
    if observed.is_some() {
        EvidenceStateSummary::Recorded
    } else if state == ReadinessState::Ready {
        EvidenceStateSummary::NotApplicable
    } else {
        EvidenceStateSummary::Missing
    }
}

fn from_readiness(state: ReadinessState) -> State {
    match state {
        ReadinessState::Ready => State::Ready,
        ReadinessState::Blocked => State::Blocked,
        ReadinessState::Unknown => State::AwaitingEvidence,
    }
}

fn readiness_state(facts: &[Fact], fallback: State) -> State {
    [
        State::Blocked,
        State::AwaitingReview,
        State::AwaitingEvidence,
        State::Unavailable,
    ]
    .into_iter()
    .find(|state| facts.iter().any(|fact| fact.state == *state))
    .unwrap_or(fallback)
}

fn work_target(endpoint: Endpoint) -> Option<WorkTarget> {
    match endpoint {
        Endpoint::Task(id) => Some(WorkTarget::Task(id)),
        Endpoint::Backlog(id) => Some(WorkTarget::Backlog(id)),
        _ => None,
    }
}
