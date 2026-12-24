use std::collections::{BTreeMap, BTreeSet, VecDeque};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::{
    Plan, PlanError, Session, TaskId,
    engineering::{
        Endpoint, RelationshipKind,
        configurations::ConfigurationId,
        verification::{ResultId, ReviewId},
    },
    scenarios::{self, Comparison, Scenario},
};

use super::{ChangeStatus, ProjectRecordId, ProjectRecordKind, ProjectRecords, ensure, nonblank};

const MAX_TARGETS: usize = 100;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum Subject {
    Linked(Endpoint),
    Configuration(ConfigurationId),
    Evidence(ResultId),
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    DependentDesign,
    ProducingWork,
    Supplier,
    Requirement,
    Implementation,
    VerificationActivity,
    ReleaseTarget,
    ScheduleAnchor,
    ConfigurationPin,
    BuildConfiguration,
    BuildMilestone,
    VerificationScope,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Step {
    pub from: Subject,
    pub to: Subject,
    pub relation: Relation,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Candidate {
    pub subject: Subject,
    pub path: Vec<Step>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ImpactReport {
    pub candidates: Vec<Candidate>,
    pub truncated: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ChangeImpact {
    pub origins: BTreeSet<Subject>,
    pub assessments: Vec<Assessment>,
    pub edits: Vec<scenarios::Edit>,
    pub applied: Option<AppliedImpact>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Assessment {
    pub subject: Subject,
    pub owner: String,
    pub state: AssessmentState,
    pub rationale: String,
    pub external_action: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AssessmentState {
    ReviewRequired,
    Confirmed,
    NoImpact,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AppliedImpact {
    pub date: NaiveDate,
    pub report: ImpactReport,
    pub comparison: Comparison,
    pub evidence_reviews: Vec<AffectedEvidence>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AffectedEvidence {
    pub result: ResultId,
    pub review_at_apply: Option<ReviewId>,
}

#[derive(Clone, Debug)]
pub struct Preview {
    pub record: ProjectRecordId,
    pub revision: u64,
    pub scenario: Scenario,
    pub report: ImpactReport,
}

impl ProjectRecords {
    pub(crate) fn validate_new_applied_impacts(
        base: &Plan,
        edited: &Plan,
    ) -> Result<(), PlanError> {
        for (id, impact) in edited.project_records.impacts() {
            let Some(applied) = &impact.applied else {
                continue;
            };
            let old = base
                .project_records
                .entries
                .get(&id)
                .ok_or_else(|| invalid("Save the change record before applying its impact."))?;
            if matches!(&old.kind, ProjectRecordKind::Change { impact: Some(impact), .. } if impact.applied.is_some())
            {
                continue;
            }
            let mut source = base.clone();
            let mut record = edited.project_records.entries[&id].clone();
            let ProjectRecordKind::Change {
                status,
                impact: Some(proposed),
                ..
            } = &mut record.kind
            else {
                continue;
            };
            *status = ChangeStatus::Approved;
            proposed.applied = None;
            source.project_records.entries.insert(id, record);
            let session = Session::new(source)?;
            let preview = preview_change(&session, id)?;
            let verified = apply_change(&session, preview, applied.date)?;
            ensure(
                verified.project_records.entries.get(&id)
                    == edited.project_records.entries.get(&id),
                "The applied impact differs from the reviewed schedule preview.",
            )?;
            for task in impact
                .edits
                .iter()
                .filter_map(|edit| impact.edit_task(edit))
            {
                let expected = verified
                    .index(task)
                    .map(|index| verified.tasks[index].duration_input());
                let actual = edited
                    .index(task)
                    .map(|index| edited.tasks[index].duration_input());
                ensure(
                    expected == actual
                        && verified.task_rules.get(&task) == edited.task_rules.get(&task),
                    "The applied impact must include the reviewed task edits.",
                )?;
            }
        }
        Ok(())
    }

    pub(crate) fn hide_change_impact(&mut self) {
        for record in self.entries.values_mut() {
            if let ProjectRecordKind::Change { impact, .. } = &mut record.kind {
                *impact = None;
            }
        }
    }

    pub(crate) fn changed_impacts(&self, previous: &Self) -> bool {
        !self.impacts().eq(previous.impacts())
    }

    fn impacts(&self) -> impl Iterator<Item = (ProjectRecordId, &ChangeImpact)> {
        self.entries.iter().filter_map(|(id, record)| {
            let ProjectRecordKind::Change {
                impact: Some(impact),
                ..
            } = &record.kind
            else {
                return None;
            };
            Some((*id, impact.as_ref()))
        })
    }

    pub(crate) fn adds_applied_impact(&self, previous: &Self) -> bool {
        self.entries.iter().any(|(id, record)| {
      matches!(&record.kind, ProjectRecordKind::Change { impact: Some(impact), .. } if impact.applied.is_some())
        && !matches!(previous.entries.get(id).map(|record| &record.kind), Some(ProjectRecordKind::Change { impact: Some(impact), .. }) if impact.applied.is_some())
    })
    }

    pub fn has_change_impact(&self) -> bool {
        self.entries.values().any(|record| {
            matches!(
                record.kind,
                ProjectRecordKind::Change {
                    impact: Some(_),
                    ..
                }
            )
        })
    }

    pub fn preserves_applied_impacts(&self, previous: &Self) -> bool {
        previous.entries.iter().all(|(id, record)| {
      let ProjectRecordKind::Change { decision, impact: Some(old), .. } = &record.kind else { return true; };
      old.applied.is_none() || self.entries.get(id).is_some_and(|current| matches!(&current.kind,
        ProjectRecordKind::Change { status: ChangeStatus::Implemented, decision: current_decision, impact: Some(current_impact) }
        if current_decision == decision && current_impact == old))
    })
    }

    pub(crate) fn validate_impacts(&self, plan: &Plan) -> Result<(), PlanError> {
        for record in self.entries.values() {
            if let ProjectRecordKind::Change {
                status,
                decision,
                impact: Some(impact),
            } = &record.kind
            {
                ensure(
                    impact.applied.is_none() || *status == ChangeStatus::Implemented,
                    "Applied change impact belongs to an implemented change.",
                )?;
                ensure(
                    impact.applied.as_ref().is_none_or(|applied| {
                        crate::planning::valid_date(applied.date)
                            && decision
                                .as_ref()
                                .is_some_and(|decision| decision.date <= applied.date)
                    }),
                    "Record an application date on or after the change decision.",
                )?;
                impact.validate(plan)?;
            }
        }
        Ok(())
    }
}

impl ChangeImpact {
    pub fn report(&self, plan: &Plan) -> ImpactReport {
        use Endpoint::{Artefact, Build, Requirement, Task};
        use Relation as Via;
        use Subject::{Configuration, Evidence, Linked};
        let graph = &plan.engineering;
        let mut arcs = BTreeMap::<Subject, Vec<(Subject, Relation)>>::new();
        let mut connect = |from, to, relation| {
            arcs.entry(from).or_default().push((to, relation));
        };
        for edge in graph.relationships() {
            let from = Linked(edge.from);
            let to = Linked(edge.to);
            match edge.kind {
                RelationshipKind::DependsOn => connect(to, from, Via::DependentDesign),
                RelationshipKind::Produces => connect(to, from, Via::ProducingWork),
                RelationshipKind::SuppliedBy => connect(from, to, Via::Supplier),
                RelationshipKind::AllocatedTo => connect(to, from, Via::Requirement),
                RelationshipKind::ImplementedBy => connect(from, to, Via::Implementation),
                RelationshipKind::VerificationPlannedBy => {
                    connect(from, to, Via::VerificationActivity)
                }
                RelationshipKind::Targets => connect(from, to, Via::ReleaseTarget),
                RelationshipKind::ScheduledAs => connect(from, to, Via::ScheduleAnchor),
                _ => {}
            }
        }
        for &id in graph.configurations().keys() {
            if let Ok(entries) = graph.configuration_entries(id) {
                for entry in entries.values().filter_map(|entry| entry.source.as_ref()) {
                    connect(
                        Linked(Artefact(entry.pin.artefact)),
                        Configuration(id),
                        Via::ConfigurationPin,
                    );
                }
            }
        }
        for (&id, build) in graph.builds() {
            connect(
                Configuration(build.planned.configuration),
                Linked(Build(id)),
                Via::BuildConfiguration,
            );
            if let Some(actual) = &build.actual {
                connect(
                    Configuration(actual.configuration),
                    Linked(Build(id)),
                    Via::BuildConfiguration,
                );
            }
            connect(
                Linked(Build(id)),
                Linked(Task(build.planned.milestone)),
                Via::BuildMilestone,
            );
        }
        for (&id, result) in graph.verification_runs() {
            if let Some(activity) = graph.verification_activities().get(&result.activity) {
                for source in [
                    Linked(Requirement(activity.scope.requirement)),
                    Configuration(activity.scope.configuration),
                ] {
                    connect(source, Evidence(id), Via::VerificationScope);
                }
                if let Some(task) = activity.task {
                    connect(Linked(Task(task)), Evidence(id), Via::VerificationScope);
                }
            }
        }
        let mut visited = self.origins.clone();
        let mut pending: VecDeque<_> = self
            .origins
            .iter()
            .copied()
            .map(|origin| Candidate {
                subject: origin,
                path: Vec::new(),
            })
            .collect();
        let mut found = Vec::new();
        let mut truncated = false;
        while let Some(candidate) = pending.pop_front() {
            for &(to, relation) in arcs.get(&candidate.subject).into_iter().flatten() {
                if !visited.contains(&to) && visited.len() == MAX_TARGETS {
                    truncated = true;
                } else if visited.insert(to) {
                    let mut path = candidate.path.clone();
                    path.push(Step {
                        from: candidate.subject,
                        to,
                        relation,
                    });
                    pending.push_back(Candidate { subject: to, path });
                }
            }
            found.push(candidate);
        }
        ImpactReport {
            candidates: found,
            truncated,
        }
    }

    fn validate(&self, plan: &Plan) -> Result<(), PlanError> {
        ensure(
            self.origins.len() <= MAX_TARGETS && self.assessments.len() <= MAX_TARGETS,
            "Use at most 100 change origins or assessments.",
        )?;
        ensure(
            self.origins.iter().all(|subject| subject.exists(plan)),
            "A change origin no longer exists. Update the affected references.",
        )?;
        let mut seen = BTreeSet::new();
        for assessment in &self.assessments {
            ensure(
                assessment.subject.exists(plan)
                    && seen.insert(assessment.subject)
                    && nonblank(&assessment.owner)
                    && nonblank(&assessment.rationale),
                "Record one assessment per affected object with its owner and rationale.",
            )?;
        }
        ensure(
            self.edits.len() <= 32 && self.edits.iter().all(|edit| self.edit_task(edit).is_some()),
            "Use up to 32 concrete task duration or date constraint changes.",
        )
    }

    fn edit_task(&self, edit: &scenarios::Edit) -> Option<TaskId> {
        match edit {
            scenarios::Edit::Duration { task, .. } | scenarios::Edit::TaskRules { task, .. } => {
                Some(*task)
            }
            _ => None,
        }
    }
}

pub fn preview_change(source: &Session, id: ProjectRecordId) -> Result<Preview, PlanError> {
    let record = source
        .plan()
        .project_records
        .entries
        .get(&id)
        .ok_or_else(|| invalid("This change record no longer exists."))?;
    let ProjectRecordKind::Change {
        status: ChangeStatus::Proposed | ChangeStatus::Approved,
        impact: Some(impact),
        ..
    } = &record.kind
    else {
        return Err(invalid(
            "Choose an open change with recorded impact and concrete edits.",
        ));
    };
    check_schedule_edits(source, impact)?;
    let report = impact.report(source.plan());
    let proposal = scenarios::Proposal {
        name: record.title.clone(),
        assumptions: record.details.clone(),
        edits: impact.edits.clone(),
    };
    let scenario = Scenario::preview(proposal, source)?;
    Ok(Preview {
        record: id,
        revision: source.revision(),
        scenario,
        report,
    })
}

fn check_schedule_edits(source: &Session, impact: &ChangeImpact) -> Result<(), PlanError> {
    if impact.edits.is_empty() {
        return Err(invalid(
            "Record at least one concrete schedule edit before previewing the change.",
        ));
    }
    for edit in &impact.edits {
        let task = impact
            .edit_task(edit)
            .ok_or_else(|| invalid("Choose a supported concrete schedule edit."))?;
        let index = source
            .plan()
            .index(task)
            .ok_or(PlanError::MissingTask(task))?;
        let row = &source.schedule().rows[index];
        let has_postings = source
            .plan()
            .resources
            .tasks
            .get(&task)
            .is_some_and(|settings| {
                settings
                    .planning
                    .assignments
                    .values()
                    .any(|progress| progress.has_postings())
            });
        if row.actual_start.is_some() || row.percent_complete > 0 || has_postings {
            return Err(invalid(
                "Choose an unstarted schedule task. Recorded actuals and posted work are protected.",
            ));
        }
        if !impact.assessments.iter().any(|assessment| {
            assessment.subject == Subject::Linked(Endpoint::Task(task))
                && assessment.state == AssessmentState::Confirmed
        }) {
            return Err(invalid(
                "Record the owner's confirmed impact assessment for each proposed task edit.",
            ));
        }
    }
    Ok(())
}

pub(crate) fn apply_change(
    source: &Session,
    preview: Preview,
    date: NaiveDate,
) -> Result<Plan, PlanError> {
    let id = preview.record;
    let record = source
        .plan()
        .project_records
        .entries
        .get(&id)
        .ok_or_else(|| invalid("This change record no longer exists."))?;
    let ProjectRecordKind::Change {
        status: ChangeStatus::Approved,
        decision: Some(decision),
        impact: Some(impact),
    } = &record.kind
    else {
        return Err(invalid(
            "Approve the change and re-preview its current schedule edits before applying them.",
        ));
    };
    if !crate::planning::valid_date(date) || date < decision.date {
        return Err(invalid("Enter an application date on or after approval."));
    }
    if preview.revision != source.revision() {
        return Err(invalid(
            "The project changed. Preview the change again before applying it.",
        ));
    }
    check_schedule_edits(source, impact)?;
    if preview.scenario.proposal.edits != impact.edits
        || preview.scenario.proposal.name != record.title
        || preview.scenario.proposal.assumptions != record.details
        || impact.report(source.plan()) != preview.report
    {
        return Err(invalid(
            "The change or its impact report has changed. Review a fresh preview.",
        ));
    }
    let mut plan = preview.scenario.apply(source)?;
    let mut impact = impact.clone();
    let graph = &source.plan().engineering;
    let mut flagged: BTreeSet<_> = preview
        .report
        .candidates
        .iter()
        .filter_map(|candidate| {
            let Subject::Evidence(id) = candidate.subject else {
                return None;
            };
            candidate
                .path
                .last()
                .is_some_and(|step| matches!(step.from, Subject::Linked(Endpoint::Requirement(_))))
                .then_some(id)
        })
        .collect();
    for assessment in &impact.assessments {
        if let Subject::Evidence(id) = assessment.subject {
            if assessment.state == AssessmentState::NoImpact {
                flagged.remove(&id);
            } else {
                flagged.insert(id);
            }
        }
    }
    let evidence_reviews = flagged
        .into_iter()
        .filter_map(|id| {
            let scope = graph
                .verification_runs()
                .get(&id)
                .and_then(|run| graph.verification_activities().get(&run.activity))?
                .scope;
            Some(AffectedEvidence {
                result: id,
                review_at_apply: graph.verification_coverage(scope).review,
            })
        })
        .collect();
    impact.applied = Some(AppliedImpact {
        date,
        report: preview.report,
        comparison: preview.scenario.comparison,
        evidence_reviews,
    });
    let mut record = record.clone();
    record.kind = ProjectRecordKind::Change {
        status: ChangeStatus::Implemented,
        decision: Some(decision.clone()),
        impact: Some(impact),
    };
    plan.project_records.entries.insert(id, record);
    Ok(plan)
}

impl Subject {
    fn exists(self, plan: &Plan) -> bool {
        match self {
            Self::Linked(endpoint) => endpoint.exists_in(plan),
            Self::Configuration(id) => plan.engineering.configurations().contains_key(&id),
            Self::Evidence(id) => plan.engineering.verification_runs().contains_key(&id),
        }
    }
}

fn invalid(message: impl Into<String>) -> PlanError {
    PlanError::Invalid(message.into())
}
