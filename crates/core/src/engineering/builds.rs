use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::{
    Plan, PlanError, Schedule, TaskId,
    planning::valid_date,
    project_records::{ProjectRecordId, ProjectRecordKind, SupplierCommitment},
};

use super::{
    EngineeringGraph,
    configurations::ConfigurationId,
    gates::{GateId, ReviewState},
    invalid,
};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct BuildId(pub u32);

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct BuildIssueId(pub u32);

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Build {
    pub planned: BuildPlan,
    pub actual: Option<BuildActual>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BuildPlan {
    pub title: String,
    pub owner: String,
    pub objective: String,
    pub milestone: TaskId,
    pub configuration: ConfigurationId,
    pub quantity: u32,
    pub minimum: u32,
    pub prerequisites: BTreeMap<String, Prerequisite>,
    pub materials: BTreeMap<ProjectRecordId, MaterialDemand>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Prerequisite {
    Evidence {
        task: Option<TaskId>,
        review: Option<EvidenceReview>,
    },
    Gate {
        gate: GateId,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct EvidenceReview {
    pub recorded: NaiveDate,
    pub checked_by: String,
    pub note: String,
    pub accepted: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct MaterialDemand {
    pub per_unit: u32,
    pub spares: u32,
    pub yield_percent: u8,
    pub reserved: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BuildActual {
    pub recorded: NaiveDate,
    pub recorded_by: String,
    pub configuration: ConfigurationId,
    pub quantity: u32,
    pub reason: String,
    pub consumed: BTreeMap<ProjectRecordId, u32>,
}

#[derive(Clone, Debug)]
pub struct BuildExecution {
    pub recorded: NaiveDate,
    pub recorded_by: String,
    pub configuration: ConfigurationId,
    pub quantity: u32,
    pub reason: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BuildIssue {
    pub build: BuildId,
    pub configuration: ConfigurationId,
    pub reported: NaiveDate,
    pub title: String,
    pub resolved: Option<EvidenceReview>,
    pub carried_to: BTreeSet<BuildId>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadinessState {
    Ready,
    Blocked,
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Readiness {
    pub now: ReadinessState,
    pub forecast: ReadinessState,
    pub forecast_by: Option<NaiveDate>,
    pub planned_milestone: Option<NaiveDate>,
    pub max_buildable: Option<u32>,
    pub max_material_supported: Option<u32>,
    pub checks: Vec<ReadinessCheck>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ReadinessCheck {
    pub title: String,
    pub source: ReadinessSource,
    pub observed: Option<NaiveDate>,
    pub now: ReadinessState,
    pub reason: String,
    pub forecast_date: Option<NaiveDate>,
    pub forecast_reason: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum ReadinessSource {
    Configuration(ConfigurationId),
    Supplier(ProjectRecordId),
    Task(TaskId),
    Gate(GateId),
    Learning(super::learning::QuestionId),
    Manual,
}

impl EngineeringGraph {
    pub fn builds(&self) -> &BTreeMap<BuildId, Build> {
        &self.builds
    }

    pub fn build_issues(&self) -> &BTreeMap<BuildIssueId, BuildIssue> {
        &self.build_issues
    }

    pub(super) fn save_build(
        &mut self,
        id: Option<BuildId>,
        planned: BuildPlan,
    ) -> Result<(), PlanError> {
        if let Some(id) = id {
            let build = self.builds.get_mut(&id).ok_or_else(missing_build)?;
            if build.actual.is_some() {
                return Err(invalid(
                    "A recorded build retains its original plan. Create a new build for subsequent work.",
                ));
            }
            build.planned = planned;
        } else {
            let id = BuildId(self.allocate_identity()?);
            self.builds.insert(
                id,
                Build {
                    planned,
                    actual: None,
                },
            );
        }
        Ok(())
    }

    pub(super) fn record_build_issue(
        &mut self,
        build: BuildId,
        reported: NaiveDate,
        title: String,
    ) -> Result<(), PlanError> {
        let source = self.builds.get(&build).ok_or_else(missing_build)?;
        let configuration = source
            .actual
            .as_ref()
            .map_or(source.planned.configuration, |actual| actual.configuration);
        let id = BuildIssueId(self.allocate_identity()?);
        self.build_issues.insert(
            id,
            BuildIssue {
                build,
                configuration,
                reported,
                title,
                resolved: None,
                carried_to: BTreeSet::new(),
            },
        );
        Ok(())
    }

    pub(super) fn carry_build_issue(
        &mut self,
        id: BuildIssueId,
        build: BuildId,
    ) -> Result<(), PlanError> {
        if !self.builds.contains_key(&build) {
            return Err(missing_build());
        }
        let issue = self
            .build_issues
            .get_mut(&id)
            .ok_or_else(|| invalid("This build issue no longer exists."))?;
        if issue.resolved.is_some() || build <= issue.build {
            return Err(invalid("Carry an unresolved issue to a later build."));
        }
        issue.carried_to.insert(build);
        Ok(())
    }

    pub(super) fn resolve_build_issue(
        &mut self,
        id: BuildIssueId,
        review: EvidenceReview,
    ) -> Result<(), PlanError> {
        let issue = self
            .build_issues
            .get_mut(&id)
            .ok_or_else(|| invalid("This build issue no longer exists."))?;
        if issue.resolved.is_some()
            || !review.accepted
            || review.recorded < issue.reported
            || !review.valid()
        {
            return Err(invalid(
                "Record dated, attributed resolution evidence for an unresolved build issue.",
            ));
        }
        issue.resolved = Some(review);
        Ok(())
    }

    pub fn preserves_build_history(&self, previous: &Self) -> bool {
        previous
            .builds
            .iter()
            .all(|(id, build)| build.actual.is_none() || self.builds.get(id) == Some(build))
            && previous.build_issues.iter().all(|(id, issue)| {
                self.build_issues.get(id).is_some_and(|current| {
                    current.build == issue.build
                        && current.configuration == issue.configuration
                        && current.reported == issue.reported
                        && current.title == issue.title
                        && (issue.resolved.is_none() || issue.resolved == current.resolved)
                        && issue.carried_to.is_subset(&current.carried_to)
                })
            })
    }

    pub fn build_readiness(
        &self,
        id: BuildId,
        plan: &Plan,
        schedule: &Schedule,
    ) -> Result<Readiness, PlanError> {
        let build = self.builds.get(&id).ok_or_else(missing_build)?;
        Ok(self.evaluate(id, build, plan, Some(schedule)))
    }

    pub(crate) fn prepare_execution(
        &self,
        id: BuildId,
        input: BuildExecution,
        plan: &Plan,
    ) -> Result<BuildActual, PlanError> {
        let build = self.builds.get(&id).ok_or_else(missing_build)?;
        if build.actual.is_some() {
            return Err(invalid(
                "This build already has a recorded actual. Create a new build for subsequent work.",
            ));
        }
        let consumed = build
            .planned
            .materials
            .iter()
            .map(|(&id, demand)| {
                demand
                    .parts_for(input.quantity)
                    .map(|quantity| (id, quantity))
                    .ok_or_else(|| invalid("The consumed material quantity is too large."))
            })
            .collect::<Result<_, _>>()?;
        let actual = BuildActual {
            recorded: input.recorded,
            recorded_by: input.recorded_by,
            configuration: input.configuration,
            quantity: input.quantity,
            reason: input.reason,
            consumed,
        };
        self.validate_execution(id, build, &actual, plan)?;
        Ok(actual)
    }

    pub(crate) fn validates_new_executions(
        &self,
        previous: &Self,
        plan: &Plan,
    ) -> Result<(), PlanError> {
        for (id, build) in &self.builds {
            if let Some(actual) = &build.actual
                && previous
                    .builds
                    .get(id)
                    .is_none_or(|old| old.actual.is_none())
            {
                self.validate_execution(*id, build, actual, plan)?;
            }
        }
        Ok(())
    }

    fn validate_execution(
        &self,
        id: BuildId,
        build: &Build,
        actual: &BuildActual,
        plan: &Plan,
    ) -> Result<(), PlanError> {
        actual.validate(&build.planned, self)?;
        let readiness = self.evaluate(id, build, plan, None);
        if readiness.now != ReadinessState::Ready
            || readiness
                .max_buildable
                .is_none_or(|quantity| actual.quantity > quantity)
        {
            return Err(invalid(
                "Resolve every prerequisite and reserve enough accepted materials for the actual build quantity.",
            ));
        }
        if readiness.checks.iter().any(|check| {
            !matches!(check.source, ReadinessSource::Supplier(_))
                && check.observed.is_some_and(|date| date > actual.recorded)
        }) {
            return Err(invalid(
                "Record the build on or after the supporting prerequisite evidence.",
            ));
        }
        Ok(())
    }

    pub(super) fn validate_builds(&self, plan: &Plan) -> Result<(), PlanError> {
        let mut allocations = BTreeMap::<_, u64>::new();
        let mut consumption = BTreeMap::<_, BTreeMap<NaiveDate, u64>>::new();
        for build in self.builds.values() {
            let planned = &build.planned;
            if [&planned.title, &planned.owner, &planned.objective]
                .iter()
                .any(|value| value.trim().is_empty())
                || planned.minimum == 0
                || planned.minimum > planned.quantity
                || !self.configurations.contains_key(&planned.configuration)
                || !plan.index(planned.milestone).is_some_and(|index| {
                    !plan.is_summary(index) && plan.tasks[index].duration.is_zero()
                })
            {
                return Err(invalid(
                    "Enter a build title, owner, objective, planned and minimum quantities, configuration, and milestone.",
                ));
            }
            for (name, prerequisite) in &planned.prerequisites {
                let valid = match prerequisite {
                    Prerequisite::Evidence { task, review } => {
                        task.is_none_or(|id| plan.index(id).is_some())
                            && review.as_ref().is_none_or(EvidenceReview::valid)
                    }
                    Prerequisite::Gate { gate } => self.gates.contains_key(gate),
                };
                if name.trim().is_empty() || !valid {
                    return Err(invalid(
                        "Give each build prerequisite a name and valid review or source.",
                    ));
                }
            }
            if let Some(actual) = &build.actual {
                actual.validate(planned, self)?;
            }
            for (&id, &demand) in &planned.materials {
                if demand.per_unit == 0
                    || !(1..=100).contains(&demand.yield_percent)
                    || demand.parts_for(planned.quantity).is_none()
                {
                    return Err(invalid(
                        "Enter positive units per build and a yield of 1% to 100% within the supported quantity range.",
                    ));
                }
                let delivery = supplier(plan, id).ok_or_else(|| {
                    invalid("A required build material is missing its supplier commitment.")
                })?;
                let accepted = delivery
                    .flow
                    .as_ref()
                    .map(|flow| flow.availability())
                    .transpose()?
                    .map_or(0, |quantity| quantity.accepted);
                let quantity = build
                    .actual
                    .as_ref()
                    .and_then(|actual| actual.consumed.get(&id))
                    .copied()
                    .unwrap_or(demand.reserved);
                let total = allocations.entry(id).or_default();
                *total += u64::from(quantity);
                if let Some(actual) = &build.actual {
                    *consumption
                        .entry(id)
                        .or_default()
                        .entry(actual.recorded)
                        .or_default() += u64::from(quantity);
                }
                if *total > u64::from(accepted) {
                    return Err(invalid(format!(
                        "Only {accepted} units are accepted for supplier record {id}. Reduce reservations before allocating more."
                    )));
                }
            }
        }
        for (id, dates) in consumption {
            let Some(flow) = supplier(plan, id).and_then(|delivery| delivery.flow.as_ref()) else {
                return Err(invalid(
                    "A recorded build requires accepted material history.",
                ));
            };
            let mut accepted = 0u64;
            let mut consumed = 0u64;
            let mut events = flow.events.iter().peekable();
            for (date, units) in dates {
                while let Some(event) = events.next_if(|event| event.date <= date) {
                    if let crate::project_records::supplier_flow::MaterialEventKind::Inspection {
                        accepted: units,
                        ..
                    } = event.result
                    {
                        accepted += u64::from(units);
                    }
                }
                consumed += units;
                if consumed > accepted {
                    return Err(invalid(format!(
                        "Supplier record {id} had insufficient accepted material on {date}."
                    )));
                }
            }
        }
        for issue in self.build_issues.values() {
            if !self.builds.contains_key(&issue.build)
                || !self.configurations.contains_key(&issue.configuration)
                || issue.title.trim().is_empty()
                || !valid_date(issue.reported)
                || issue.resolved.as_ref().is_some_and(|review| {
                    !review.valid() || !review.accepted || review.recorded < issue.reported
                })
                || issue
                    .carried_to
                    .iter()
                    .any(|build| *build <= issue.build || !self.builds.contains_key(build))
            {
                return Err(invalid(
                    "A build issue requires a build, configuration, date and title. Carry it only to later builds.",
                ));
            }
        }
        Ok(())
    }

    fn evaluate(
        &self,
        build_id: BuildId,
        build: &Build,
        plan: &Plan,
        schedule: Option<&Schedule>,
    ) -> Readiness {
        use ReadinessState::{Blocked, Ready, Unknown};
        let planned = &build.planned;
        let date = |id| task_finish(plan, schedule, id);
        let released = self
            .configurations
            .get(&planned.configuration)
            .and_then(|config| config.release.as_ref())
            .map(|release| release.released);
        let mut checks = vec![ReadinessCheck {
            title: "Intended configuration".into(),
            source: ReadinessSource::Configuration(planned.configuration),
            observed: released,
            now: if released.is_some() { Ready } else { Blocked },
            reason: if released.is_some() {
                "Configuration released"
            } else {
                "Intended configuration is still a draft"
            }
            .into(),
            forecast_date: released,
            forecast_reason: if released.is_some() {
                "Release date recorded"
            } else {
                "Configuration release date unknown"
            }
            .into(),
        }];
        for blocker in self.learning_blockers(super::learning::ReadinessTarget::Build(build_id)) {
            use super::learning::Conclusion;
            checks.push(ReadinessCheck {
                title: blocker.question,
                source: ReadinessSource::Learning(blocker.id),
                observed: blocker.date,
                now: if blocker.conclusion == Some(Conclusion::Disproved) {
                    Blocked
                } else {
                    Unknown
                },
                reason: format!(
                    "Blocking learning question · {} · {}",
                    blocker.owner,
                    blocker.conclusion.map_or("Not tested", Conclusion::label)
                ),
                forecast_date: None,
                forecast_reason: "Awaiting a result that meets the learning threshold".into(),
            });
        }
        for (title, requirement) in &planned.prerequisites {
            let check = match requirement {
                Prerequisite::Evidence { task, review } => {
                    let observed = review.as_ref().map(|review| review.recorded);
                    let forecast_date = match review {
                        Some(review) if review.accepted => observed,
                        Some(_) => None,
                        None => task.and_then(date),
                    };
                    ReadinessCheck {
                        title: title.clone(),
                        source: task.map_or(ReadinessSource::Manual, ReadinessSource::Task),
                        observed,
                        now: review.as_ref().map_or(Unknown, |review| {
                            if review.accepted { Ready } else { Blocked }
                        }),
                        reason: review
                            .as_ref()
                            .map_or("No acceptance evidence recorded".into(), |review| {
                                format!("{} · {}", review.checked_by, review.note)
                            }),
                        forecast_date,
                        forecast_reason: match review {
                            Some(review) if review.accepted => "Accepted evidence date",
                            Some(_) => "Review found an unresolved prerequisite",
                            None if forecast_date.is_some() => {
                                "Linked task finish, pending acceptance"
                            }
                            None => "No scheduled finish or acceptance evidence",
                        }
                        .into(),
                    }
                }
                Prerequisite::Gate { gate } => {
                    let source = self.gates.get(gate);
                    let observed = source
                        .and_then(|gate| gate.decisions.last())
                        .map(|decision| decision.recorded.date_naive());
                    let learning_blocked = !self
                        .learning_blockers(super::learning::ReadinessTarget::Gate(*gate))
                        .is_empty();
                    let (now, reason) = match source.map(|gate| gate.review_state()) {
                        Some(_) if learning_blocked => {
                            (Blocked, "Gate has unresolved learning questions")
                        }
                        Some(ReviewState::Proceed | ReviewState::ProceedWithExceptions)
                            if self.manufacturing_requires_review(plan, *gate) =>
                        {
                            (Blocked, "Manufacturing evidence requires a new review")
                        }
                        Some(ReviewState::Proceed) => (Ready, "Gate approved"),
                        Some(ReviewState::ProceedWithExceptions) => {
                            (Ready, "Gate approved with attributed exceptions")
                        }
                        Some(ReviewState::Hold) => (Blocked, "Gate on hold"),
                        Some(ReviewState::Rework) => (Blocked, "Gate requires rework"),
                        Some(ReviewState::ReviewRequired) => {
                            (Blocked, "Changed evidence requires a new gate review")
                        }
                        _ => (Unknown, "No current gate decision"),
                    };
                    let forecast_date = match now {
                        Ready => observed,
                        Blocked => None,
                        Unknown => source.and_then(|gate| date(gate.definition.milestone)),
                    };
                    ReadinessCheck {
                        title: title.clone(),
                        source: ReadinessSource::Gate(*gate),
                        observed,
                        now,
                        reason: reason.into(),
                        forecast_date,
                        forecast_reason: match now {
                            Ready => "Gate decision recorded",
                            Blocked => "Gate decision blocks the forecast",
                            Unknown => "Gate milestone, pending decision",
                        }
                        .into(),
                    }
                }
            };
            checks.push(check);
        }
        let mut max_buildable = Some(planned.quantity);
        for (&id, &demand) in &planned.materials {
            let delivery = supplier(plan, id);
            let flow = delivery.and_then(|delivery| delivery.flow.as_ref());
            let quantity = flow.and_then(|flow| flow.availability().ok());
            let reserved = demand.reserved;
            let capacity =
                quantity.map(|quantity| demand.capacity(reserved.min(quantity.accepted)));
            max_buildable = max_buildable
                .zip(capacity)
                .map(|(limit, capacity)| limit.min(capacity));
            let observed = flow.and_then(|flow| {
                flow.events
                    .last()
                    .map(|event| event.date)
                    .or(flow.ordered_on)
            });
            let now = capacity.map_or(Unknown, |capacity| {
                if capacity >= planned.minimum {
                    Ready
                } else {
                    Blocked
                }
            });
            let reason = quantity.map_or("Accepted supply is unknown".into(), |quantity| {
        format!(
          "{} accepted · {reserved} reserved for this build · {} rejected · {} awaiting inspection",
          quantity.accepted, quantity.rejected, quantity.awaiting_inspection,
        )
      });
            let (forecast_date, forecast_reason) = if now == Ready {
                (observed, "Accepted reservation supports the minimum build")
            } else if let Some(flow) = flow
                && let Some(quantity) = quantity
            {
                let allocated_elsewhere = self
                    .builds
                    .iter()
                    .filter(|(other, _)| **other != build_id)
                    .filter_map(|(_, other)| {
                        other.planned.materials.get(&id).map(|demand| {
                            other
                                .actual
                                .as_ref()
                                .and_then(|actual| actual.consumed.get(&id))
                                .copied()
                                .unwrap_or(demand.reserved)
                        })
                    })
                    .map(u64::from)
                    .sum::<u64>();
                let potential = u64::from(flow.ordered.saturating_sub(quantity.rejected))
                    .saturating_sub(allocated_elsewhere) as u32;
                let delivery_date = delivery.and_then(SupplierCommitment::current_forecast);
                let inspection_date = flow
                    .anchors
                    .get(&crate::project_records::supplier_flow::SupplierStage::Inspection)
                    .and_then(|id| date(*id));
                let forecast = delivery_date
                    .map(|delivery_date| {
                        inspection_date
                            .map_or(delivery_date, |inspection| inspection.max(delivery_date))
                    })
                    .filter(|forecast| {
                        plan.resources
                            .status_date
                            .is_none_or(|status| *forecast >= status)
                    });
                if flow.ordered_on.is_some()
                    && demand.capacity(potential) >= planned.minimum
                    && forecast.is_some()
                {
                    (
                        forecast,
                        "Supplier forecast supports the minimum quantity, pending inspection and allocation",
                    )
                } else {
                    (
                        None,
                        "No current delivery forecast and order support the minimum quantity",
                    )
                }
            } else {
                (None, "Supply quantity or delivery forecast is unknown")
            };
            checks.push(ReadinessCheck {
                title: plan
                    .project_records
                    .entries
                    .get(&id)
                    .map_or_else(|| format!("Supplier {id}"), |record| record.title.clone()),
                source: ReadinessSource::Supplier(id),
                observed,
                now,
                reason,
                forecast_date,
                forecast_reason: forecast_reason.into(),
            });
        }
        let now = if checks.iter().any(|check| check.now == Blocked) {
            Blocked
        } else if checks.iter().any(|check| check.now == Unknown) {
            Unknown
        } else {
            Ready
        };
        let forecast_by = checks
            .iter()
            .map(|check| check.forecast_date)
            .try_fold(NaiveDate::MIN, |latest, date| Some(latest.max(date?)));
        let forecast = if forecast_by.is_some() {
            Ready
        } else if checks
            .iter()
            .any(|check| check.forecast_date.is_none() && check.now == Blocked)
        {
            Blocked
        } else {
            Unknown
        };
        Readiness {
            now,
            forecast,
            forecast_by,
            planned_milestone: date(planned.milestone),
            max_buildable: if now == Ready { max_buildable } else { None },
            max_material_supported: max_buildable,
            checks,
        }
    }
}

impl EvidenceReview {
    fn valid(&self) -> bool {
        valid_date(self.recorded)
            && !self.checked_by.trim().is_empty()
            && !self.note.trim().is_empty()
    }
}

impl MaterialDemand {
    fn parts_for(self, units: u32) -> Option<u32> {
        if self.per_unit == 0 || self.yield_percent == 0 {
            return None;
        }
        let units = u64::from(units).checked_mul(self.per_unit.into())?;
        let expected = units.checked_mul(100)?.div_ceil(self.yield_percent.into());
        u32::try_from(expected.checked_add(self.spares.into())?).ok()
    }

    fn capacity(self, parts: u32) -> u32 {
        let usable =
            u64::from(parts.saturating_sub(self.spares)) * u64::from(self.yield_percent) / 100;
        usable
            .checked_div(self.per_unit.into())
            .and_then(|value| u32::try_from(value).ok())
            .unwrap_or(0)
    }
}

impl BuildActual {
    fn validate(&self, planned: &BuildPlan, graph: &EngineeringGraph) -> Result<(), PlanError> {
        let release = graph
            .configurations
            .get(&self.configuration)
            .and_then(|config| config.release.as_ref());
        if !valid_date(self.recorded)
            || self.recorded_by.trim().is_empty()
            || self.quantity < planned.minimum
            || self.quantity > planned.quantity
            || release.is_none_or(|release| release.released > self.recorded)
            || ((self.quantity < planned.quantity || self.configuration != planned.configuration)
                && self.reason.trim().is_empty())
            || self.consumed.len() != planned.materials.len()
            || planned.materials.iter().any(|(id, demand)| {
                demand.parts_for(self.quantity).is_none_or(|parts| {
                    parts > demand.reserved || self.consumed.get(id) != Some(&parts)
                })
            })
        {
            return Err(invalid(
                "Record a released as-built configuration, a supported quantity, and a reason for a partial or different build.",
            ));
        }
        Ok(())
    }
}

fn supplier(plan: &Plan, id: ProjectRecordId) -> Option<&SupplierCommitment> {
    let ProjectRecordKind::Supplier(delivery) = &plan.project_records.entries.get(&id)?.kind else {
        return None;
    };
    Some(delivery)
}

fn task_finish(plan: &Plan, schedule: Option<&Schedule>, id: TaskId) -> Option<NaiveDate> {
    let timing = schedule?.rows.get(plan.index(id)?)?;
    timing.scheduled.then_some(timing.finish.date)
}

fn missing_build() -> PlanError {
    invalid("This prototype build no longer exists.")
}
