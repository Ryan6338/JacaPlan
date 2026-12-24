use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

use crate::{Plan, PlanError, TaskId, planning::valid_date, project_records::AcceptanceEvidence};

use super::{
    ArtefactId, EngineeringGraph,
    builds::BuildId,
    configurations::{ConfigurationId, ReleasedConfiguration},
    gates::{
        Criterion, CriterionId, CriterionPhase, DecisionResult, EvidenceState, GateDecision,
        GateDefinition, GateId, ReviewState,
    },
    invalid,
    learning::ReadinessTarget,
    requirements::RequirementRevisionId,
    verification::{CoverageState, ResultId, ReviewId, Scope},
};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Template {
    Production,
    Prototype,
}

impl Template {
    pub const ALL: [Self; 2] = [Self::Production, Self::Prototype];

    pub fn label(self) -> &'static str {
        match self {
            Self::Production => "Production handover",
            Self::Prototype => "Prototype handover",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    Configuration,
    DesignForManufacture,
    Fixtures,
    Procedure,
    Instructions,
    Supplier,
    Verification,
    Additional,
}

impl Category {
    const DEFAULTS: [Self; 7] = [
        Self::Configuration,
        Self::DesignForManufacture,
        Self::Fixtures,
        Self::Procedure,
        Self::Instructions,
        Self::Supplier,
        Self::Verification,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Configuration => "Released configuration and BOM",
            Self::DesignForManufacture => "Manufacturing and assembly design review",
            Self::Fixtures => "Fixtures and calibration",
            Self::Procedure => "Production test procedure",
            Self::Instructions => "Work instructions",
            Self::Supplier => "Supplier readiness",
            Self::Verification => "Required verification",
            Self::Additional => "Additional handover criterion",
        }
    }

    fn required(self, template: Template) -> bool {
        template == Template::Production
            || !matches!(self, Self::DesignForManufacture | Self::Supplier)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Handover {
    pub configuration: ConfigurationId,
    pub build: Option<BuildId>,
    pub criteria: BTreeMap<CriterionId, Check>,
    pub reviews: Vec<Review>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Check {
    pub category: Category,
    pub artefacts: BTreeSet<ArtefactId>,
    pub requirement: Option<RequirementRevisionId>,
    pub assessment: Option<Assessment>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Assessment {
    pub disposition: Disposition,
    pub recorded: NaiveDate,
    pub reviewer: String,
    pub rationale: String,
    pub basis: Basis,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Disposition {
    Accepted,
    NotApplicable,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Basis {
    pub configuration: ConfigurationId,
    pub build: Option<BuildId>,
    pub artefacts: Vec<Source>,
    pub verification: Option<VerificationBasis>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Source {
    pub id: ArtefactId,
    pub title: String,
    pub revision: Option<String>,
    pub url: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct VerificationBasis {
    pub scope: Scope,
    pub result: Option<ResultId>,
    pub review: Option<ReviewId>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Manifest {
    pub id: ConfigurationId,
    pub title: String,
    pub revision: String,
    pub release: Option<ReleasedConfiguration>,
    pub unavailable: BTreeSet<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckState {
    Unresolved,
    Unavailable,
    Reassess,
    Accepted,
    NotApplicable,
}

impl CheckState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unresolved => "Unresolved",
            Self::Unavailable => "Evidence unavailable",
            Self::Reassess => "Reassessment required",
            Self::Accepted => "Evidence accepted",
            Self::NotApplicable => "Not applicable",
        }
    }

    pub fn resolved(self) -> bool {
        matches!(self, Self::Accepted | Self::NotApplicable)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Finding {
    pub id: CriterionId,
    pub title: String,
    pub category: Category,
    pub owner: String,
    pub required: bool,
    pub state: CheckState,
    pub reason: String,
    pub basis: Basis,
    pub verification_evidence: Vec<super::verification::EvidenceLink>,
    pub unavailable_sources: BTreeSet<ArtefactId>,
    pub assessment: Option<Assessment>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Review {
    pub configuration: Manifest,
    pub build: Option<BuildId>,
    pub decision: GateDecision,
    pub findings: Vec<Finding>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Index {
    pub gate: GateId,
    pub title: String,
    pub current: Manifest,
    pub build: Option<BuildId>,
    pub findings: Vec<Finding>,
    pub history: Vec<Review>,
    pub requires_review: bool,
}

#[derive(Clone, Debug)]
pub enum Edit {
    Create {
        template: Template,
        title: String,
        reviewer: String,
        milestone: TaskId,
        configuration: ConfigurationId,
        build: Option<BuildId>,
    },
    SelectConfiguration {
        gate: GateId,
        configuration: ConfigurationId,
        build: Option<BuildId>,
    },
    SaveCheck {
        gate: GateId,
        criterion: Option<CriterionId>,
        title: String,
        owner: String,
        required: bool,
        artefacts: BTreeSet<ArtefactId>,
        requirement: Option<RequirementRevisionId>,
    },
    Assess {
        gate: GateId,
        criterion: CriterionId,
        disposition: Disposition,
        recorded: NaiveDate,
        reviewer: String,
        rationale: String,
    },
    Decide {
        gate: GateId,
        recorded: DateTime<Utc>,
        reviewer: String,
        rationale: String,
        result: DecisionResult,
    },
}

impl EngineeringGraph {
    pub fn handovers(&self) -> &BTreeMap<GateId, Handover> {
        &self.handovers
    }

    pub fn manufacturing_index(&self, plan: &Plan, gate: GateId) -> Option<Index> {
        let handover = self.handovers.get(&gate)?;
        let definition = &self.gates.get(&gate)?.definition;
        let current = self.manifest(handover.configuration)?;
        let findings = handover
            .criteria
            .iter()
            .filter_map(|(&id, check)| {
                Some(self.finding(plan, handover, id, definition.criteria.get(&id)?, check))
            })
            .collect();
        Some(Index {
            gate,
            title: definition.title.clone(),
            current,
            build: handover.build,
            findings,
            history: handover.reviews.clone(),
            requires_review: self.manufacturing_requires_review(plan, gate),
        })
    }

    pub fn manufacturing_requires_review(&self, plan: &Plan, gate: GateId) -> bool {
        let Some(handover) = self.handovers.get(&gate) else {
            return false;
        };
        let Some(stage) = self.gates.get(&gate) else {
            return true;
        };
        let Some(review) = handover.reviews.last() else {
            return true;
        };
        if !matches!(
            stage.review_state(),
            ReviewState::Proceed | ReviewState::ProceedWithExceptions
        ) || review.configuration.id != handover.configuration
            || review.build != handover.build
            || self
                .manifest(handover.configuration)
                .is_none_or(|current| current != review.configuration)
            || check_scope(plan, handover.configuration, handover.build).is_err()
        {
            return true;
        }
        let exceptions = match &review.decision.result {
            DecisionResult::ProceedWithExceptions { exceptions } => Some(exceptions),
            _ => None,
        };
        handover.criteria.iter().any(|(&id, check)| {
            let Some(criterion) = stage.definition.criteria.get(&id) else {
                return true;
            };
            let finding = self.finding(plan, handover, id, criterion, check);
            let changed = review
                .findings
                .iter()
                .find(|prior| prior.id == id)
                .is_none_or(|prior| prior != &finding);
            changed
                || (criterion.mandatory
                    && !finding.state.resolved()
                    && !exceptions.is_some_and(|exceptions| exceptions.contains_key(&id)))
        })
    }

    pub(super) fn preserves_manufacturing(&self, previous: &Self) -> bool {
        previous.handovers.iter().all(|(id, handover)| {
            self.handovers
                .get(id)
                .is_some_and(|current| current.reviews.starts_with(&handover.reviews))
        })
    }

    pub(super) fn validate_manufacturing(&self, plan: &Plan) -> Result<(), PlanError> {
        for (id, handover) in &self.handovers {
            let stage = self
                .gates
                .get(id)
                .ok_or_else(|| invalid("A manufacturing handover requires its stage gate."))?;
            if !self.configurations.contains_key(&handover.configuration)
                || handover
                    .build
                    .is_some_and(|build| !self.builds.contains_key(&build))
                || handover
                    .criteria
                    .keys()
                    .ne(stage.definition.criteria.keys())
                || handover.reviews.len() != stage.decisions.len()
            {
                return Err(invalid(
                    "Check the manufacturing criteria, configuration and stage-gate review history.",
                ));
            }
            for check in handover.criteria.values() {
                if check
                    .artefacts
                    .iter()
                    .any(|id| !self.artefacts.contains_key(id))
                    || check
                        .requirement
                        .is_some_and(|id| !self.requirement_revisions.contains_key(&id))
                    || check.assessment.as_ref().is_some_and(|assessment| {
                        !valid_date(assessment.recorded)
                            || assessment.reviewer.trim().is_empty()
                            || assessment.rationale.trim().is_empty()
                    })
                {
                    return Err(invalid(
                        "Link existing engineering evidence and give each assessment a date, reviewer and rationale.",
                    ));
                }
            }
            for (decision, review) in stage.decisions.iter().zip(&handover.reviews) {
                if decision != &review.decision
                    || self.manifest(review.configuration.id).is_none()
                    || review.findings.iter().map(|finding| finding.id).ne(decision
                        .reviewed
                        .criteria
                        .keys()
                        .copied())
                {
                    return Err(invalid(
                        "Keep each stage decision with its original manufacturing evidence index.",
                    ));
                }
                let manifest = self
                    .manifest(review.configuration.id)
                    .ok_or_else(unavailable_handover)?;
                if review.configuration.release.is_some()
                    && (manifest.revision != review.configuration.revision
                        || manifest.release != review.configuration.release)
                {
                    return Err(invalid(
                        "Keep the exact released configuration with its manufacturing review.",
                    ));
                }
                validate_review(review)?;
                decision.validate_linked_tasks(plan)?;
            }
        }
        Ok(())
    }

    pub(crate) fn validate_new_manufacturing(
        &self,
        previous: &Self,
        plan: &Plan,
    ) -> Result<(), PlanError> {
        for (&gate, handover) in &self.handovers {
            if previous.gates.contains_key(&gate) && !previous.handovers.contains_key(&gate) {
                return Err(invalid(
                    "Create a new stage gate for the manufacturing handover.",
                ));
            }
            let prior = previous
                .handovers
                .get(&gate)
                .map_or(0, |old| old.reviews.len());
            if handover.reviews.len() <= prior {
                continue;
            }
            let index = self
                .manufacturing_index(plan, gate)
                .ok_or_else(|| invalid("Open the current manufacturing review again."))?;
            let latest = handover
                .reviews
                .last()
                .ok_or_else(|| invalid("The manufacturing review is missing."))?;
            if is_approval(&latest.decision.result) {
                check_scope(plan, latest.configuration.id, latest.build)?;
            }
            if latest.configuration != index.current
                || latest.build != index.build
                || latest.findings != index.findings
            {
                return Err(invalid(
                    "Save the reviewed manufacturing evidence before changing its configuration or criteria.",
                ));
            }
        }
        Ok(())
    }

    fn manifest(&self, id: ConfigurationId) -> Option<Manifest> {
        let configuration = self.configurations.get(&id)?;
        let unavailable = configuration
            .release
            .iter()
            .flat_map(|release| &release.entries)
            .filter(|(_, entry)| {
                entry
                    .source
                    .as_ref()
                    .is_some_and(|source| self.source_unavailable(source.pin.artefact))
            })
            .map(|(key, _)| key.clone())
            .collect();
        Some(Manifest {
            id,
            title: configuration.manifest.title.clone(),
            revision: configuration.manifest.revision.clone(),
            release: configuration.release.clone(),
            unavailable,
        })
    }

    fn source_unavailable(&self, id: ArtefactId) -> bool {
        self.artefacts.get(&id).is_none_or(|artefact| {
            artefact.archived
                || artefact
                    .reference
                    .observation
                    .as_ref()
                    .is_some_and(|observation| observation.stale)
        })
    }

    fn finding(
        &self,
        plan: &Plan,
        handover: &Handover,
        id: CriterionId,
        criterion: &Criterion,
        check: &Check,
    ) -> Finding {
        let artefacts: Vec<_> = check
            .artefacts
            .iter()
            .filter_map(|&id| {
                let artefact = self.artefacts.get(&id)?;
                Some(Source {
                    id,
                    title: artefact.title.clone(),
                    revision: artefact.reference.revision.clone(),
                    url: artefact.reference.url.clone(),
                })
            })
            .collect();
        let unavailable_sources: BTreeSet<_> = check
            .artefacts
            .iter()
            .copied()
            .filter(|&id| self.source_unavailable(id))
            .collect();
        let unavailable = !unavailable_sources.is_empty()
            || (check.category == Category::Configuration
                && self
                    .manifest(handover.configuration)
                    .is_some_and(|manifest| !manifest.unavailable.is_empty()));
        let coverage = check.requirement.map(|requirement| {
            self.verification_coverage_with_impacts(
                plan,
                Scope {
                    requirement,
                    configuration: handover.configuration,
                    build: handover.build,
                },
            )
        });
        let verification_evidence = coverage
            .as_ref()
            .and_then(|coverage| coverage.latest)
            .and_then(|result| self.verification_runs.get(&result))
            .map(|run| run.evidence.clone())
            .unwrap_or_default();
        let configuration =
            (check.category == Category::Configuration).then_some(handover.configuration);
        let basis = Basis {
            configuration: handover.configuration,
            build: handover.build,
            artefacts,
            verification: coverage.as_ref().map(|coverage| VerificationBasis {
                scope: coverage.scope,
                result: coverage.latest,
                review: coverage.review,
            }),
        };
        let mut state = CheckState::Unresolved;
        let mut reason = "Link and review evidence for this criterion.";
        if let Some(assessment) = &check.assessment {
            if assessment.basis != basis {
                state = CheckState::Reassess;
                reason = "The linked revision or verification result changed after the assessment.";
            } else if assessment.disposition == Disposition::NotApplicable {
                state = CheckState::NotApplicable;
                reason = "The reviewer approved a scoped not-applicable disposition.";
            } else {
                state = CheckState::Accepted;
                reason = "The reviewer accepted this evidence for the linked revisions.";
            }
        }
        if state != CheckState::NotApplicable && state != CheckState::Reassess {
            if unavailable
                || verification_evidence.iter().any(|link| {
                    link.observation
                        .is_some_and(|observation| !observation.available)
                })
            {
                state = CheckState::Unavailable;
                reason = "At least one linked evidence source is archived, stale or unavailable.";
            } else if coverage.as_ref().is_some_and(|coverage| {
                !matches!(
                    coverage.state,
                    CoverageState::Passed | CoverageState::AcceptedException
                )
            }) {
                state = if check.assessment.is_some() {
                    CheckState::Reassess
                } else {
                    CheckState::Unresolved
                };
                reason = "Verification is unresolved for this configuration and build.";
            } else if basis.artefacts.iter().any(|source| {
                source
                    .revision
                    .as_ref()
                    .is_none_or(|revision| revision.trim().is_empty())
            }) || (basis.artefacts.is_empty()
                && basis.verification.is_none()
                && configuration.is_none())
                || (check.category == Category::Verification && basis.verification.is_none())
            {
                state = CheckState::Unresolved;
                reason =
                    "Select revision-specific evidence or an applicable verification requirement.";
            } else if configuration.is_some_and(|id| {
                self.configurations
                    .get(&id)
                    .is_none_or(|config| config.release.is_none())
            }) {
                state = CheckState::Unresolved;
                reason = "A released configuration is required for this criterion.";
            }
        }
        Finding {
            id,
            title: criterion.title.clone(),
            category: check.category,
            owner: criterion.owner.clone(),
            required: criterion.mandatory,
            state,
            reason: reason.into(),
            basis,
            verification_evidence,
            unavailable_sources,
            assessment: check.assessment.clone(),
        }
    }
}

pub(super) fn edit(plan: &mut Plan, edit: Edit) -> Result<(), PlanError> {
    match edit {
        Edit::Create {
            template,
            title,
            reviewer,
            milestone,
            configuration,
            build,
        } => {
            check_scope(plan, configuration, build)?;
            let mut criteria = BTreeMap::new();
            let mut checks = BTreeMap::new();
            for (index, category) in Category::DEFAULTS.into_iter().enumerate() {
                let id = CriterionId(index as u32 + 1);
                criteria.insert(
                    id,
                    Criterion {
                        title: category.label().into(),
                        owner: reviewer.clone(),
                        phase: CriterionPhase::Exit,
                        mandatory: category.required(template),
                        state: EvidenceState::Unknown,
                        evidence: Vec::new(),
                    },
                );
                checks.insert(
                    id,
                    Check {
                        category,
                        artefacts: BTreeSet::new(),
                        requirement: None,
                        assessment: None,
                    },
                );
            }
            let graph = &mut plan.engineering;
            graph.save_gate(
                None,
                GateDefinition {
                    title,
                    milestone,
                    reviewer,
                    stage: Some(template.label().into()),
                    outcome: None,
                    release: None,
                    criteria,
                },
            )?;
            let id = *graph
                .gates
                .keys()
                .next_back()
                .ok_or_else(|| invalid("The manufacturing stage gate was not saved."))?;
            graph.handovers.insert(
                id,
                Handover {
                    configuration,
                    build,
                    criteria: checks,
                    reviews: Vec::new(),
                },
            );
        }
        Edit::SelectConfiguration {
            gate,
            configuration,
            build,
        } => {
            check_scope(plan, configuration, build)?;
            let handover = plan
                .engineering
                .handovers
                .get_mut(&gate)
                .ok_or_else(unavailable_handover)?;
            handover.configuration = configuration;
            handover.build = build;
            synchronize(plan, gate)?;
        }
        Edit::SaveCheck {
            gate,
            criterion,
            title,
            owner,
            required,
            artefacts,
            requirement,
        } => {
            let graph = &mut plan.engineering;
            let handover = graph
                .handovers
                .get_mut(&gate)
                .ok_or_else(unavailable_handover)?;
            let stage = graph
                .gates
                .get_mut(&gate)
                .ok_or_else(unavailable_handover)?;
            let criterion = match criterion {
                Some(id) if handover.criteria.contains_key(&id) => id,
                Some(_) => return Err(invalid("The manufacturing criterion no longer exists.")),
                None => CriterionId(
                    handover
                        .criteria
                        .keys()
                        .next_back()
                        .map_or(0, |id| id.0)
                        .checked_add(1)
                        .ok_or_else(|| {
                            invalid("No more manufacturing criterion IDs are available.")
                        })?,
                ),
            };
            let check = handover.criteria.entry(criterion).or_insert(Check {
                category: Category::Additional,
                artefacts: BTreeSet::new(),
                requirement: None,
                assessment: None,
            });
            if !required
                && stage
                    .definition
                    .criteria
                    .get(&criterion)
                    .is_some_and(|criterion| criterion.mandatory)
                && !check
                    .assessment
                    .as_ref()
                    .is_some_and(|assessment| assessment.disposition == Disposition::NotApplicable)
            {
                return Err(invalid(
                    "Record an attributed not-applicable disposition before disabling a required criterion.",
                ));
            }
            check.artefacts = artefacts;
            check.requirement = requirement;
            stage.definition.criteria.insert(
                criterion,
                Criterion {
                    title,
                    owner,
                    phase: CriterionPhase::Exit,
                    mandatory: required,
                    state: EvidenceState::Unknown,
                    evidence: Vec::new(),
                },
            );
            synchronize(plan, gate)?;
        }
        Edit::Assess {
            gate,
            criterion,
            disposition,
            recorded,
            reviewer,
            rationale,
        } => {
            let graph = &plan.engineering;
            let index = graph
                .manufacturing_index(plan, gate)
                .ok_or_else(unavailable_handover)?;
            let finding = index
                .findings
                .into_iter()
                .find(|finding| finding.id == criterion)
                .ok_or_else(|| invalid("The manufacturing criterion no longer exists."))?;
            let assessment = Assessment {
                recorded,
                reviewer,
                rationale,
                disposition,
                basis: finding.basis,
            };
            plan.engineering
                .handovers
                .get_mut(&gate)
                .and_then(|handover| handover.criteria.get_mut(&criterion))
                .ok_or_else(unavailable_handover)?
                .assessment = Some(assessment);
            if disposition == Disposition::Accepted
                && plan
                    .engineering
                    .manufacturing_index(plan, gate)
                    .and_then(|index| {
                        index
                            .findings
                            .into_iter()
                            .find(|finding| finding.id == criterion)
                    })
                    .is_none_or(|finding| finding.state != CheckState::Accepted)
            {
                return Err(invalid(
                    "Resolve missing, unavailable or out-of-scope evidence before accepting this criterion.",
                ));
            }
            synchronize(plan, gate)?;
        }
        Edit::Decide {
            gate,
            recorded,
            reviewer,
            rationale,
            result,
        } => {
            synchronize(plan, gate)?;
            let graph = &plan.engineering;
            let index = graph
                .manufacturing_index(plan, gate)
                .ok_or_else(unavailable_handover)?;
            if is_approval(&result) {
                check_scope(plan, index.current.id, index.build)?;
                if !graph
                    .learning_blockers(ReadinessTarget::Gate(gate))
                    .is_empty()
                {
                    return Err(invalid(
                        "Resolve the blocking learning questions before approving the manufacturing gate.",
                    ));
                }
            }
            let decision = GateDecision {
                recorded,
                decided_by: reviewer,
                rationale,
                reviewed: graph.gates[&gate].definition.clone(),
                result,
            };
            let review = Review {
                configuration: index.current,
                build: index.build,
                decision: decision.clone(),
                findings: index.findings,
            };
            validate_review(&review)?;
            decision.validate_linked_tasks(plan)?;
            plan.engineering.record_gate_decision(gate, decision)?;
            plan.engineering
                .handovers
                .get_mut(&gate)
                .ok_or_else(unavailable_handover)?
                .reviews
                .push(review);
        }
    }
    Ok(())
}

fn synchronize(plan: &mut Plan, gate: GateId) -> Result<(), PlanError> {
    let index = plan
        .engineering
        .manufacturing_index(plan, gate)
        .ok_or_else(unavailable_handover)?;
    let stage = plan
        .engineering
        .gates
        .get_mut(&gate)
        .ok_or_else(unavailable_handover)?;
    for finding in index.findings {
        let criterion = stage
            .definition
            .criteria
            .get_mut(&finding.id)
            .ok_or_else(unavailable_handover)?;
        criterion.state = if finding.state.resolved() {
            EvidenceState::Satisfied
        } else {
            EvidenceState::Unknown
        };
        criterion.evidence =
            if finding.state == CheckState::NotApplicable {
                finding
                    .assessment
                    .as_ref()
                    .map(|assessment| AcceptanceEvidence {
                        label: "Approved not applicable".into(),
                        location: format!(
                            "Disposition by {} on {}",
                            assessment.reviewer, assessment.recorded
                        ),
                    })
                    .into_iter()
                    .collect()
            } else {
                finding
                    .basis
                    .artefacts
                    .iter()
                    .map(|source| AcceptanceEvidence {
                        label: source.title.clone(),
                        location: source.url.clone(),
                    })
                    .chain(finding.verification_evidence.iter().map(|evidence| {
                        AcceptanceEvidence {
                            label: evidence.label.clone(),
                            location: evidence.url.clone(),
                        }
                    }))
                    .chain((finding.category == Category::Configuration).then(|| {
                        AcceptanceEvidence {
                            label: "Released configuration".into(),
                            location: format!("Configuration #{}", finding.basis.configuration.0),
                        }
                    }))
                    .collect()
            };
    }
    Ok(())
}

fn check_scope(
    plan: &Plan,
    configuration: ConfigurationId,
    build: Option<BuildId>,
) -> Result<(), PlanError> {
    let graph = &plan.engineering;
    if !graph.configurations.contains_key(&configuration)
        || build.is_some_and(|id| {
            graph.builds.get(&id).is_none_or(|build| {
                build
                    .actual
                    .as_ref()
                    .map_or(build.planned.configuration, |actual| actual.configuration)
                    != configuration
            })
        })
    {
        return Err(invalid(
            "Select an existing configuration and a build for that exact revision.",
        ));
    }
    Ok(())
}

fn validate_review(review: &Review) -> Result<(), PlanError> {
    if review.findings.iter().any(|finding| {
        let Some(criterion) = review.decision.reviewed.criteria.get(&finding.id) else {
            return true;
        };
        finding.title != criterion.title
            || finding.owner != criterion.owner
            || finding.required != criterion.mandatory
            || finding.basis.configuration != review.configuration.id
            || finding.basis.build != review.build
            || finding.state.resolved() != (criterion.state == EvidenceState::Satisfied)
            || (finding.state.resolved()
                && finding.assessment.as_ref().is_none_or(|assessment| {
                    assessment.basis != finding.basis
                        || !valid_date(assessment.recorded)
                        || assessment.reviewer.trim().is_empty()
                        || assessment.rationale.trim().is_empty()
                        || (finding.state == CheckState::NotApplicable)
                            != (assessment.disposition == Disposition::NotApplicable)
                }))
    }) {
        return Err(invalid(
            "Keep each finding with its reviewed criterion, scope and assessment.",
        ));
    }
    let result = &review.decision.result;
    if !is_approval(result) {
        return Ok(());
    }
    if review
        .configuration
        .release
        .as_ref()
        .is_none_or(|released| released.released > review.decision.recorded.date_naive())
    {
        return Err(invalid(
            "Manufacturing approval requires the exact configuration to have been released by the review date.",
        ));
    }
    let exceptions = match result {
        DecisionResult::ProceedWithExceptions { exceptions } => Some(exceptions),
        _ => None,
    };
    if exceptions.is_some_and(|exceptions| {
        exceptions
            .values()
            .any(|exception| exception.tasks.is_empty())
    }) {
        return Err(invalid(
            "Link the task or milestone covered by each manufacturing exception.",
        ));
    }
    if review.findings.iter().any(|finding| {
        finding.required
            && !finding.state.resolved()
            && !exceptions.is_some_and(|exceptions| exceptions.contains_key(&finding.id))
    }) {
        return Err(invalid(
            "Resolve every required manufacturing criterion or record an approved exception for its scope.",
        ));
    }
    if review.findings.iter().any(|finding| {
        finding.state.resolved()
            && finding.assessment.as_ref().is_none_or(|assessment| {
                assessment.recorded > review.decision.recorded.date_naive()
            })
    }) {
        return Err(invalid(
            "Manufacturing review dates cannot precede their accepted evidence or dispositions.",
        ));
    }
    Ok(())
}

fn is_approval(result: &DecisionResult) -> bool {
    matches!(
        result,
        DecisionResult::Proceed | DecisionResult::ProceedWithExceptions { .. }
    )
}

fn unavailable_handover() -> PlanError {
    invalid("The manufacturing handover no longer exists.")
}
