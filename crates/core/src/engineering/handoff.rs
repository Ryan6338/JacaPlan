//! A submission pins one work item to one engineering check. The engineering
//! record remains the authority for the accepted result.
use std::collections::BTreeMap;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{
    EngineeringGraph,
    builds::{BuildId, EvidenceReview, Prerequisite},
    configurations::ConfigurationId,
    invalid,
    verification::{EvidenceLink, Outcome, ResultId, Run, VerificationId},
};
use crate::{Plan, PlanError, TaskId, planning::valid_date, server_api::WorkTarget};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", content = "selection", rename_all = "snake_case")]
pub enum Check {
    Prerequisite { build: BuildId, name: String },
    Verification(VerificationId),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Scope {
    pub check: Check,
    pub work: Option<WorkTarget>,
    pub work_name: Option<String>,
    pub build: Option<BuildId>,
    pub build_name: Option<String>,
    pub configuration: ConfigurationId,
    pub configuration_name: String,
    pub title: String,
    pub requirement: Option<String>,
    pub procedure: Option<String>,
    pub owner: String,
    pub verification: Option<super::verification::Scope>,
    pub procedure_id: Option<super::ArtefactId>,
    pub previous_evidence: Option<EvidenceLink>,
    pub components: BTreeMap<String, super::configurations::ManifestEntry>,
    pub fingerprint: String,
    pub decision_blocker: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Person {
    /// An authenticated account in a shared project. Local projects use a name.
    pub account: Option<String>,
    pub name: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Submission {
    pub key: String,
    pub scope: Scope,
    pub reviewer: Person,
    pub evidence: EvidenceLink,
    pub note: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Disposition {
    Accept,
    Rework,
    Exception,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Decision {
    pub submission: String,
    pub scope: Option<Scope>,
    /// Changes to evidence on the same check require another comparison.
    pub evidence_revision: String,
    pub disposition: Disposition,
    pub rationale: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Reviewed {
    pub decision: Decision,
    pub by: Person,
    pub date: NaiveDate,
    pub result: Option<ResultId>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Entry {
    pub sequence: u64,
    pub submission: Submission,
    pub by: Person,
    pub date: NaiveDate,
    pub reviewed: Option<Reviewed>,
}

impl Entry {
    pub fn state(&self) -> &'static str {
        match self.reviewed.as_ref().map(|r| r.decision.disposition) {
            None => "Awaiting review",
            Some(Disposition::Rework) => "Rework requested",
            Some(Disposition::Accept) => "Accepted",
            Some(Disposition::Exception) => "Exception recorded",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", content = "details", rename_all = "snake_case")]
pub enum Request {
    Submit(Box<Submission>),
    Review(Box<Decision>),
}

fn digest(data: &impl Serialize) -> String {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    URL_SAFE_NO_PAD.encode(Sha256::digest(
        serde_json::to_vec(data).expect("serializable engineering facts"),
    ))
}

impl Plan {
    pub fn evidence_scopes(&self, work: Option<WorkTarget>, build: Option<BuildId>) -> Vec<Scope> {
        let g = &self.engineering;
        let checks = g
            .builds()
            .iter()
            .flat_map(|(&id, b)| {
                b.planned
                    .prerequisites
                    .iter()
                    .filter(|(_, v)| matches!(v, Prerequisite::Evidence { .. }))
                    .map(move |(name, _)| Check::Prerequisite {
                        build: id,
                        name: name.clone(),
                    })
            })
            .chain(
                g.verification_activities()
                    .keys()
                    .copied()
                    .map(Check::Verification),
            );
        checks
            .filter_map(|check| self.evidence_scope(&check))
            .filter(|s| {
                work.is_none_or(|w| s.work == Some(w)) && build.is_none_or(|b| s.build == Some(b))
            })
            .collect()
    }

    pub fn evidence_scope(&self, check: &Check) -> Option<Scope> {
        let g = &self.engineering;
        let (title, owner, build, config, task, requirement, procedure, basis) = match check {
            Check::Prerequisite { build, name } => {
                let b = g.builds().get(build)?;
                if b.actual.is_some() {
                    return None;
                }
                let p = b.planned.prerequisites.get(name)?;
                let Prerequisite::Evidence { task, .. } = p else {
                    return None;
                };
                let config = b
                    .actual
                    .as_ref()
                    .map_or(b.planned.configuration, |a| a.configuration);
                (
                    name.clone(),
                    b.planned.owner.clone(),
                    Some(*build),
                    config,
                    *task,
                    None,
                    None,
                    digest(&(p, &b.actual)),
                )
            }
            Check::Verification(id) => {
                let a = g.verification_activities().get(id)?;
                let rev = g.requirement_revisions().get(&a.scope.requirement)?;
                let req = g.requirements().get(&rev.requirement)?;
                let procedure = a.procedure.and_then(|id| g.artefacts().get(&id));
                let review = g.verification_coverage_with_impacts(self, a.scope);
                let basis = digest(&(
                    a,
                    rev,
                    req,
                    procedure,
                    review,
                    a.scope
                        .build
                        .and_then(|id| g.builds().get(&id))
                        .map(|b| (&b.actual, b.planned.configuration)),
                ));
                (
                    a.title.clone(),
                    a.owner.clone(),
                    a.scope.build,
                    a.scope.configuration,
                    a.task,
                    Some(format!("{} · {}", req.key, rev.definition.revision)),
                    procedure.map(|p| {
                        format!(
                            "{} · {}",
                            p.title,
                            p.reference.revision.as_deref().unwrap_or("unversioned")
                        )
                    }),
                    basis,
                )
            }
        };
        let config_record = g.configurations().get(&config)?;
        let task_name =
            task.and_then(|id: TaskId| self.index(id).map(|i| self.tasks[i].name.clone()));
        let build_name = build.and_then(|id| g.builds().get(&id).map(|b| b.planned.title.clone()));
        Some(Scope {
            check: check.clone(),
            title,
            owner,
            build,
            build_name,
            configuration: config,
            configuration_name: format!(
                "{} · {}",
                config_record.manifest.title, config_record.manifest.revision
            ),
            work: task.map(WorkTarget::Task),
            work_name: task_name,
            requirement,
            procedure,
            verification: match check {
                Check::Verification(id) => Some(g.verification_activities()[id].scope),
                _ => None,
            },
            procedure_id: match check {
                Check::Verification(id) => g.verification_activities()[id].procedure,
                _ => None,
            },
            previous_evidence: match check {
                Check::Verification(id) => g
                    .verification_runs()
                    .values()
                    .rev()
                    .find(|r| r.activity == *id)
                    .and_then(|r| {
                        r.evidence
                            .iter()
                            .find(|l| l.observation.is_none_or(|o| o.available))
                            .cloned()
                    }),
                _ => None,
            },
            components: g.configuration_entries(config).ok()?,
            fingerprint: digest(&(config_record, basis)),
            decision_blocker: if matches!(check, Check::Verification(_))
                && (config_record.release.is_none()
                    || build.and_then(|id| g.builds().get(&id)).is_some_and(|b| {
                        b.actual.as_ref().is_none_or(|a| a.configuration != config)
                    })) {
                Some("Verification decisions require a released configuration and a matching recorded actual for a build-specific run.".into())
            } else {
                None
            },
        })
    }

    pub fn evidence_revision(&self, check: &Check) -> String {
        digest(
            &self
                .engineering
                .handoffs
                .iter()
                .filter(|(_, e)| &e.submission.scope.check == check)
                .collect::<Vec<_>>(),
        )
    }
}

impl EngineeringGraph {
    pub fn handoffs(&self) -> &BTreeMap<String, Entry> {
        &self.handoffs
    }

    pub(super) fn validate_handoffs(&self) -> Result<(), PlanError> {
        let mut sequences = std::collections::BTreeSet::new();
        for (key, entry) in &self.handoffs {
            let s = &entry.submission;
            if key != &s.key
                || key.len() != 32
                || !key.bytes().all(|b| b.is_ascii_hexdigit())
                || !sequences.insert(entry.sequence)
                || entry.sequence == 0
                || !valid_date(entry.date)
                || [
                    entry.by.name.trim(),
                    s.reviewer.name.trim(),
                    s.scope.title.trim(),
                ]
                .contains(&"")
                || s.evidence.observation.is_some()
            {
                return Err(invalid("Invalid scoped evidence submission."));
            }
            s.evidence.validate()?;
            if let Some(r) = &entry.reviewed {
                if r.decision.submission != *key
                    || r.by != s.reviewer
                    || !valid_date(r.date)
                    || r.date < entry.date
                    || (r.decision.disposition != Disposition::Accept
                        && r.decision.rationale.trim().is_empty())
                {
                    return Err(invalid("Invalid scoped evidence decision."));
                }
                match (&s.scope.check, r.decision.disposition, r.result) {
                    (_, Disposition::Rework, None)
                    | (Check::Prerequisite { .. }, Disposition::Accept, None) => {}
                    (
                        Check::Verification(id),
                        Disposition::Accept | Disposition::Exception,
                        Some(run),
                    ) if self.verification_runs.get(&run).is_some_and(|run| {
                        run.activity == *id
                            && run.reviewer == r.by.name
                            && run.recorded == r.date
                            && run.evidence.contains(&s.evidence)
                    }) => {}
                    _ => {
                        return Err(invalid(
                            "The scoped decision must retain its canonical result.",
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn handoff(
        plan: &mut Plan,
        request: Request,
        actor: Person,
        date: NaiveDate,
    ) -> Result<(), PlanError> {
        if actor.name.trim().is_empty() || actor.name.len() > 240 || !valid_date(date) {
            return Err(invalid("Choose a named participant and a valid date."));
        }
        match request {
            Request::Submit(submission) => {
                let s = *submission;
                if let Some(old) = plan.engineering.handoffs.get(&s.key) {
                    return if old.submission == s && old.by == actor {
                        Ok(())
                    } else {
                        Err(invalid(
                            "This submission key already identifies different evidence.",
                        ))
                    };
                }
                if s.key.len() != 32
                    || !s.key.bytes().all(|b| b.is_ascii_hexdigit())
                    || s.note.len() > 4000
                    || s.reviewer.name.trim().is_empty()
                    || s.reviewer.name.len() > 240
                    || s.evidence.observation.is_some()
                {
                    return Err(invalid("Check the evidence details and named reviewer."));
                }
                s.evidence.validate()?;
                if plan.evidence_scope(&s.scope.check).as_ref() != Some(&s.scope) {
                    return Err(invalid(
                        "The check changed. Compare the current scope before submitting evidence.",
                    ));
                }
                plan.engineering.handoffs.insert(
                    s.key.clone(),
                    Entry {
                        sequence: plan.engineering.handoffs.len() as u64 + 1,
                        submission: s,
                        by: actor,
                        date,
                        reviewed: None,
                    },
                );
            }
            Request::Review(decision) => {
                let d = *decision;
                let old = plan
                    .engineering
                    .handoffs
                    .get(&d.submission)
                    .ok_or_else(|| invalid("The requested submission is unavailable."))?;
                if old.submission.reviewer != actor {
                    return Err(invalid("Only the named reviewer may record this decision."));
                }
                if let Some(r) = &old.reviewed {
                    return if r.decision == d && r.by == actor {
                        Ok(())
                    } else {
                        Err(invalid("A decision already exists for this submission."))
                    };
                }
                let s = &old.submission;
                let current = plan.evidence_scope(&s.scope.check);
                if d.scope != current
                    || d.evidence_revision != plan.evidence_revision(&s.scope.check)
                {
                    return Err(invalid(
                        "The scope or evidence changed. Refresh the comparison before deciding.",
                    ));
                }
                if date < old.date
                    || d.rationale.len() > 4000
                    || (d.disposition != Disposition::Accept && d.rationale.trim().is_empty())
                {
                    return Err(invalid(
                        "Enter a dated decision and an actionable reason for rework or exception.",
                    ));
                }
                let mut result = None;
                if d.disposition != Disposition::Rework {
                    if current.as_ref() != Some(&s.scope) {
                        return Err(invalid(
                            "The submitted scope changed. Request rework and new evidence for the current scope.",
                        ));
                    }
                    match &s.scope.check {
                        Check::Prerequisite { build, name } => {
                            if d.disposition == Disposition::Exception {
                                return Err(invalid(
                                    "This build prerequisite requires accepted evidence.",
                                ));
                            }
                            let mut planned = plan.engineering.builds[build].planned.clone();
                            let Some(Prerequisite::Evidence { review, .. }) =
                                planned.prerequisites.get_mut(name)
                            else {
                                return Err(invalid("The prerequisite is unavailable."));
                            };
                            *review = Some(EvidenceReview {
                                recorded: date,
                                checked_by: actor.name.clone(),
                                accepted: true,
                                note: format!("{} · {}", s.evidence.label, s.evidence.url),
                            });
                            plan.engineering.save_build(Some(*build), planned)?;
                        }
                        Check::Verification(id) => {
                            let run = Run {
                                activity: *id,
                                recorded: date,
                                reviewer: actor.name.clone(),
                                outcome: if d.disposition == Disposition::Exception {
                                    Outcome::Exception {
                                        approved_by: actor.name.clone(),
                                        reason: d.rationale.clone(),
                                    }
                                } else {
                                    Outcome::Passed
                                },
                                evidence: vec![s.evidence.clone()],
                                design: Default::default(),
                            };
                            result = Some(ResultId(plan.engineering.next_id));
                            plan.engineering.record_verification_run(run)?;
                        }
                    }
                }
                let key = d.submission.clone();
                plan.engineering
                    .handoffs
                    .get_mut(&key)
                    .expect("selected submission")
                    .reviewed = Some(Reviewed {
                    decision: d,
                    by: actor,
                    date,
                    result,
                });
            }
        }
        Ok(())
    }
}
