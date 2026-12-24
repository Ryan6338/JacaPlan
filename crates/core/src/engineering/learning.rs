use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::{
    Plan, PlanError,
    backlog::ItemId,
    planning::valid_date,
    project_records::{ProjectRecordId, ProjectRecordKind, RiskStatus},
};

use super::{
    EngineeringGraph, builds::BuildId, gates::GateId, invalid, outcomes::OutcomeId,
    verification::EvidenceLink,
};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct QuestionId(pub u32);

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct FindingId(pub u32);

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Question {
    pub outcome: OutcomeId,
    pub question: String,
    pub owner: String,
    pub criterion: String,
    pub experiments: BTreeSet<ItemId>,
    pub gates: BTreeSet<GateId>,
    pub builds: BTreeSet<BuildId>,
    pub threshold: Threshold,
    pub risk: Option<ProjectRecordId>,
    pub follows: Option<FindingId>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Threshold {
    #[default]
    DecisiveResult,
    SupportsHypothesis,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Finding {
    pub question: QuestionId,
    pub date: NaiveDate,
    pub recorded_by: String,
    pub conclusion: Conclusion,
    pub summary: String,
    pub evidence: Vec<EvidenceLink>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Conclusion {
    Supported,
    Disproved,
    Inconclusive,
}

impl Conclusion {
    pub fn label(self) -> &'static str {
        match self {
            Self::Supported => "Supported",
            Self::Disproved => "Disproved",
            Self::Inconclusive => "Inconclusive",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReadinessTarget {
    Gate(GateId),
    Build(BuildId),
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct BlockingQuestion {
    pub id: QuestionId,
    pub question: String,
    pub owner: String,
    pub threshold: Threshold,
    pub latest: Option<FindingId>,
    pub conclusion: Option<Conclusion>,
    pub date: Option<NaiveDate>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RiskAction {
    pub finding: FindingId,
    pub risk: ProjectRecordId,
    pub status: RiskStatus,
    pub date: NaiveDate,
    pub decided_by: String,
    pub rationale: String,
}

impl EngineeringGraph {
    pub fn learning_questions(&self) -> &BTreeMap<QuestionId, Question> {
        &self.learning_questions
    }
    pub fn learning_findings(&self) -> &BTreeMap<FindingId, Finding> {
        &self.learning_findings
    }
    pub fn learning_risk_actions(&self) -> &[RiskAction] {
        &self.learning_risk_actions
    }

    pub fn latest_finding(&self, question: QuestionId) -> Option<(FindingId, &Finding)> {
        self.learning_findings
            .iter()
            .filter(|(_, finding)| finding.question == question)
            .max_by_key(|(id, finding)| (finding.date, **id))
            .map(|(&id, finding)| (id, finding))
    }

    pub fn learning_blockers(&self, target: ReadinessTarget) -> Vec<BlockingQuestion> {
        let linked = |question: &Question| match target {
            ReadinessTarget::Gate(id) => question.gates.contains(&id),
            ReadinessTarget::Build(id) => question.builds.contains(&id),
        };
        let followed: BTreeSet<_> = self
            .learning_questions
            .values()
            .filter(|question| linked(question))
            .filter_map(|question| {
                self.learning_findings
                    .get(&question.follows?)
                    .map(|finding| finding.question)
            })
            .collect();
        self.learning_questions
            .iter()
            .filter_map(|(&id, question)| {
                if !linked(question) || followed.contains(&id) {
                    return None;
                }
                let latest = self.latest_finding(id);
                let conclusion = latest.map(|(_, finding)| finding.conclusion);
                let resolved = matches!(conclusion, Some(Conclusion::Supported))
                    || (matches!(conclusion, Some(Conclusion::Disproved))
                        && question.threshold == Threshold::DecisiveResult);
                (!resolved).then(|| BlockingQuestion {
                    id,
                    question: question.question.clone(),
                    owner: question.owner.clone(),
                    threshold: question.threshold,
                    latest: latest.map(|(id, _)| id),
                    conclusion,
                    date: latest.map(|(_, finding)| finding.date),
                })
            })
            .collect()
    }

    pub(super) fn save_question(
        &mut self,
        id: Option<QuestionId>,
        question: Question,
    ) -> Result<(), PlanError> {
        if let Some(id) = id {
            if self.latest_finding(id).is_some() {
                return Err(invalid(
                    "Keep the reviewed question with its evidence. Create a follow-up iteration for changed work.",
                ));
            }
            let original = self
                .learning_questions
                .get_mut(&id)
                .ok_or_else(|| invalid("This learning question no longer exists."))?;
            if question.follows != original.follows {
                return Err(invalid(
                    "A learning iteration retains its original evidence link.",
                ));
            }
            *original = question;
        } else {
            let id = QuestionId(self.allocate_identity()?);
            self.learning_questions.insert(id, question);
        }
        Ok(())
    }

    pub(super) fn record_finding(&mut self, finding: Finding) -> Result<(), PlanError> {
        let id = FindingId(self.allocate_identity()?);
        self.learning_findings.insert(id, finding);
        Ok(())
    }

    pub(crate) fn record_risk_action(plan: &mut Plan, action: RiskAction) -> Result<(), PlanError> {
        if plan
            .engineering
            .learning_risk_actions
            .iter()
            .any(|old| old.finding == action.finding)
        {
            return Err(invalid("This result already has a recorded risk decision."));
        }
        plan.engineering.validate_risk_action(plan, &action)?;
        let Some(ProjectRecordKind::Risk { status }) = plan
            .project_records
            .entries
            .get_mut(&action.risk)
            .map(|record| &mut record.kind)
        else {
            return Err(invalid("Choose the risk linked to this learning question."));
        };
        *status = action.status;
        plan.engineering.learning_risk_actions.push(action);
        Ok(())
    }

    pub fn preserves_learning_history(&self, old: &Self) -> bool {
        self.learning_risk_actions
            .starts_with(&old.learning_risk_actions)
            && old.learning_findings.iter().all(|(id, finding)| {
                self.learning_findings.get(id) == Some(finding)
                    && self.learning_questions.get(&finding.question)
                        == old.learning_questions.get(&finding.question)
            })
            && old.learning_questions.iter().all(|(id, question)| {
                self.learning_questions
                    .get(id)
                    .is_some_and(|current| current.follows == question.follows)
            })
    }

    pub(super) fn validate_learning(&self, plan: &Plan) -> Result<(), PlanError> {
        for (&id, question) in &self.learning_questions {
            if !self.outcomes.contains_key(&question.outcome)
                || question.question.trim().is_empty()
                || question.owner.trim().is_empty()
                || question.criterion.trim().is_empty()
                || question.experiments.is_empty()
                || question
                    .experiments
                    .iter()
                    .any(|&item| plan.backlog.item(item).is_none())
                || question
                    .gates
                    .iter()
                    .any(|gate| !self.gates.contains_key(gate))
                || question
                    .builds
                    .iter()
                    .any(|build| !self.builds.contains_key(build))
            {
                return Err(invalid(
                    "Link an outcome and experiment work, and record the question, owner and decision criterion.",
                ));
            }
            if let Some(risk) = question.risk
                && !matches!(
                    plan.project_records
                        .entries
                        .get(&risk)
                        .map(|record| &record.kind),
                    Some(ProjectRecordKind::Risk { .. })
                )
            {
                return Err(invalid(
                    "A learning question can link an existing risk record.",
                ));
            }
            if let Some(previous) = question.follows {
                let prior = self
                    .learning_findings
                    .get(&previous)
                    .and_then(|finding| self.learning_questions.get(&finding.question));
                if previous.0 >= id.0
                    || prior.is_none_or(|prior| {
                        prior.outcome != question.outcome
                            || !prior.experiments.is_disjoint(&question.experiments)
                            || !prior.gates.is_subset(&question.gates)
                            || !prior.builds.is_subset(&question.builds)
                            || prior.threshold != question.threshold
                    })
                {
                    return Err(invalid(
                        "Follow-ups use new experiment items and retain the previous readiness targets and threshold.",
                    ));
                }
                let mut ancestor = prior.and_then(|prior| prior.follows);
                let mut cutoff = previous;
                while let Some(result_id) = ancestor.filter(|&result_id| result_id < cutoff) {
                    let Some(earlier) = self
                        .learning_findings
                        .get(&result_id)
                        .and_then(|finding| self.learning_questions.get(&finding.question))
                    else {
                        break;
                    };
                    if !earlier.experiments.is_disjoint(&question.experiments) {
                        return Err(invalid(
                            "Use new backlog work for the follow-up instead of reusing earlier experiments.",
                        ));
                    }
                    ancestor = earlier.follows;
                    cutoff = result_id;
                }
            }
        }
        for (&id, finding) in &self.learning_findings {
            let question = self
                .learning_questions
                .get(&finding.question)
                .ok_or_else(|| invalid("A learning result is missing its question."))?;
            if id.0 <= finding.question.0
                || !valid_date(finding.date)
                || finding.recorded_by.trim().is_empty()
                || finding.summary.trim().is_empty()
                || finding.evidence.is_empty()
                || question
                    .follows
                    .and_then(|id| self.learning_findings.get(&id))
                    .is_some_and(|previous| previous.date > finding.date)
            {
                return Err(invalid(
                    "Record a dated result with reviewer, learning summary and evidence after its preceding iteration.",
                ));
            }
            for evidence in &finding.evidence {
                evidence.validate()?;
            }
        }
        let mut decisions = BTreeSet::new();
        for action in &self.learning_risk_actions {
            if !decisions.insert(action.finding) {
                return Err(invalid(
                    "A learning result can record one attributed risk decision.",
                ));
            }
            self.validate_risk_action(plan, action)?;
        }
        Ok(())
    }

    fn validate_risk_action(&self, plan: &Plan, action: &RiskAction) -> Result<(), PlanError> {
        let valid = self
            .learning_findings
            .get(&action.finding)
            .is_some_and(|finding| {
                finding.conclusion != Conclusion::Inconclusive
                    && finding.date <= action.date
                    && self
                        .learning_questions
                        .get(&finding.question)
                        .and_then(|question| question.risk)
                        == Some(action.risk)
            });
        if !valid
            || !valid_date(action.date)
            || action.decided_by.trim().is_empty()
            || action.rationale.trim().is_empty()
            || !matches!(
                plan.project_records
                    .entries
                    .get(&action.risk)
                    .map(|record| &record.kind),
                Some(ProjectRecordKind::Risk { .. })
            )
        {
            return Err(invalid(
                "Use a decisive result, the linked risk, and a named reviewer, date and rationale.",
            ));
        }
        Ok(())
    }
}
