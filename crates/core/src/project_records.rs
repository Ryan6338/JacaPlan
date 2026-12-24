use crate::{
    Command, ConstraintKind, DateConstraint, Plan, PlanError, Schedule, Session, TaskDuration,
    TaskId, TaskMode, WorkDuration, WorkingTime, backlog::Status, planning::valid_date,
};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt,
};

pub mod change_impact;
pub mod supplier_flow;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct ProjectRecordId(pub u32);

impl fmt::Display for ProjectRecordId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProjectRecord {
    pub title: String,
    pub owner: String,
    pub due: Option<NaiveDate>,
    pub details: String,
    pub tasks: BTreeSet<TaskId>,
    pub kind: ProjectRecordKind,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ProjectRecordKind {
    Risk {
        status: RiskStatus,
    },
    Issue {
        status: IssueStatus,
    },
    Change {
        status: ChangeStatus,
        decision: Option<ChangeDecision>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        impact: Option<Box<change_impact::ChangeImpact>>,
    },
    Supplier(SupplierCommitment),
}

impl ProjectRecordKind {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Risk { .. } => "Risk",
            Self::Issue { .. } => "Issue",
            Self::Change { .. } => "Change",
            Self::Supplier(_) => "Supplier commitment",
        }
    }

    pub fn status(&self) -> &'static str {
        match self {
            Self::Risk { status } => status.label(),
            Self::Issue { status } => status.label(),
            Self::Change { status, .. } => status.label(),
            Self::Supplier(delivery) => delivery.status(),
        }
    }
}

macro_rules! statuses {
    ($name:ident { $($value:ident => $label:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($value),+ }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$value),+];

            pub fn label(self) -> &'static str {
                match self { $(Self::$value => $label),+ }
            }
        }
    };
}

statuses!(RiskStatus { Open => "Open", Monitoring => "Monitoring", Mitigated => "Mitigated", Closed => "Closed" });
statuses!(IssueStatus { Open => "Open", InProgress => "In progress", Resolved => "Resolved", Closed => "Closed" });
statuses!(ChangeStatus { Proposed => "Proposed", Approved => "Approved", Rejected => "Rejected", Implemented => "Implemented" });

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ChangeDecision {
    pub date: NaiveDate,
    pub decided_by: String,
    pub rationale: String,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct SupplierCommitment {
    pub supplier: String,
    pub reference: String,
    pub promises: Vec<DeliveryPromise>,
    pub received: Option<NaiveDate>,
    pub acceptance: Option<DeliveryAcceptance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_task: Option<TaskId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<Box<supplier_flow::SupplierFlow>>,
}

impl SupplierCommitment {
    pub fn status(&self) -> &'static str {
        if let Some(flow) = &self.flow {
            return flow.status();
        }
        if self.acceptance.is_some() {
            "Accepted"
        } else if self.received.is_some() {
            "Received"
        } else if self.promises.is_empty() {
            "Awaiting promise"
        } else {
            "Promised"
        }
    }

    pub fn current_promise(&self) -> Option<DeliveryPromise> {
        self.promises.last().copied()
    }

    pub fn current_forecast(&self) -> Option<NaiveDate> {
        self.flow
            .as_ref()
            .and_then(|flow| flow.forecast_delivery)
            .or_else(|| self.current_promise().map(|promise| promise.promised))
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DeliveryPromise {
    pub recorded: NaiveDate,
    pub promised: NaiveDate,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DeliveryAcceptance {
    pub date: NaiveDate,
    pub accepted_by: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AcceptanceCriterion {
    pub title: String,
    pub tasks: BTreeSet<TaskId>,
    pub evidence: Vec<AcceptanceEvidence>,
    pub outcome: AcceptanceOutcome,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AcceptanceEvidence {
    pub label: String,
    pub location: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum AcceptanceOutcome {
    Pending,
    Accepted,
    Exception(AcceptedException),
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct AcceptedException {
    pub description: String,
    pub approved_by: String,
    pub tasks: BTreeSet<TaskId>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProjectClosure {
    pub closed_on: NaiveDate,
    pub approvers: Vec<String>,
    pub exceptions: Vec<AcceptedException>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dispositions: BTreeMap<CloseoutCategory, CloseoutDisposition>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CloseoutCategory {
    Tasks,
    Backlog,
    Suppliers,
}

impl CloseoutCategory {
    pub fn label(self) -> &'static str {
        match self {
            Self::Tasks => "Unfinished tasks",
            Self::Backlog => "Open backlog",
            Self::Suppliers => "Supplier exceptions",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CloseoutItem {
    pub id: u32,
    pub title: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CloseoutDisposition {
    pub owner: String,
    pub rationale: String,
    pub items: Vec<CloseoutItem>,
}

pub fn closeout_items(
    plan: &Plan,
    schedule: &Schedule,
) -> BTreeMap<CloseoutCategory, Vec<CloseoutItem>> {
    use CloseoutCategory::{Backlog, Suppliers, Tasks};
    let tasks = plan
        .tasks
        .iter()
        .zip(&schedule.rows)
        .enumerate()
        .filter(|(index, (_, row))| {
            !plan.is_summary(*index) && row.active && row.percent_complete < 100
        })
        .map(|(_, (task, _))| CloseoutItem {
            id: task.id.0,
            title: task.name.clone(),
        })
        .collect();
    let backlog = plan
        .backlog
        .leaves()
        .filter(|item| item.details.status != Status::Done)
        .map(|item| CloseoutItem {
            id: item.id.0,
            title: item.details.title.clone(),
        })
        .collect();
    let suppliers = plan
        .project_records
        .entries
        .iter()
        .filter_map(|(id, record)| {
            let ProjectRecordKind::Supplier(delivery) = &record.kind else {
                return None;
            };
            let outstanding = if let Some(flow) = &delivery.flow {
                flow.availability()
                    .map_or(true, |quantity| quantity.accepted < flow.required)
            } else {
                delivery.acceptance.is_none()
            };
            outstanding.then(|| CloseoutItem {
                id: id.0,
                title: record.title.clone(),
            })
        })
        .collect();
    [(Tasks, tasks), (Backlog, backlog), (Suppliers, suppliers)]
        .into_iter()
        .filter(|(_, items): &(_, Vec<CloseoutItem>)| !items.is_empty())
        .collect()
}

/// Propose an atomic change linking the supplier promise to an existing delivery activity.
pub fn supplier_schedule_command(
    session: &Session,
    record_id: ProjectRecordId,
    mut record: ProjectRecord,
    id: TaskId,
    promise: NaiveDate,
) -> Result<Command, PlanError> {
    let invalid = |message: &str| PlanError::Invalid(message.into());
    let plan = session.plan();
    let ProjectRecordKind::Supplier(delivery) = &mut record.kind else {
        return Err(invalid(
            "Choose a supplier commitment for this schedule change.",
        ));
    };
    let index = plan
        .index(id)
        .ok_or_else(|| invalid("This delivery activity no longer exists."))?;
    let row = &session.schedule().rows[index];
    let resources = plan.resources.tasks.get(&id);
    if !row.scheduled
        || row.mode != TaskMode::Automatic
        || row.actual_start.is_some()
        || row.percent_complete > 0
        || plan.is_summary(index)
        || resources.is_some_and(|settings| {
            settings
                .planning
                .assignments
                .values()
                .any(|progress| progress.has_postings())
        })
    {
        return Err(invalid(
            "Choose an unstarted, automatically scheduled delivery activity.",
        ));
    }
    let task = &plan.tasks[index];
    let rules = plan.task_rules.get(&id);
    if rules.and_then(|rules| rules.constraint.as_ref()).is_some() {
        return Err(invalid(
            "This activity already has a date constraint. Review it in Gantt before changing the supplier forecast.",
        ));
    }
    if delivery.flow.is_some()
        && !task.duration.is_zero()
        && resources.is_some_and(|settings| settings.work_resources().next().is_some())
    {
        return Err(invalid(
            "Choose unassigned supplier waiting time or a delivery milestone. Release and inspection labour stay on their own tasks.",
        ));
    }
    let finish = promise.and_time(row.finish.time);
    let update = if task.duration.is_zero() {
        Command::SetTaskRules {
            id,
            constraint: Some(DateConstraint {
                kind: ConstraintKind::StartNoEarlier,
                at: finish,
            }),
            deadline: rules.and_then(|rules| rules.deadline),
        }
    } else {
        let start = row.start.datetime();
        if finish <= start {
            return Err(invalid(
                "The supplier promise precedes the start of the delivery activity.",
            ));
        }
        let minutes = if task.duration_basis.is_working() {
            WorkingTime::new(plan)?
                .ranges(id, None, start, finish)?
                .iter()
                .map(|span| (span.end - span.start).num_minutes())
                .sum()
        } else {
            (finish - start).num_minutes()
        };
        if minutes <= 0 {
            return Err(invalid(
                "There is no working time through the promised date.",
            ));
        }
        Command::EditLinked {
            id,
            name: task.name.clone(),
            duration: Some(TaskDuration {
                estimated: None,
                length: WorkDuration::from_minutes(minutes as u64),
                basis: task.duration_basis,
            }),
            predecessors: plan.dependencies(task).collect(),
            dates: None,
        }
    };
    delivery.schedule_task = Some(id);
    Ok(Command::Batch(vec![
        update,
        Command::SaveProjectRecord {
            id: Some(record_id),
            record: Box::new(record),
        },
    ]))
}

impl ProjectClosure {
    pub(crate) fn validate_dispositions(
        &self,
        plan: &Plan,
        schedule: &Schedule,
    ) -> Result<(), PlanError> {
        plan.project_records.validate_sign_off()?;
        let open = closeout_items(plan, schedule);
        ensure(
            open.len() == self.dispositions.len()
                && open.iter().all(|(category, items)| {
                    self.dispositions
                        .get(category)
                        .is_some_and(|disposition| &disposition.items == items)
                }),
            "Review the current unfinished tasks, open backlog and supplier exceptions before closing.",
        )
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ProjectRecords {
    pub entries: BTreeMap<ProjectRecordId, ProjectRecord>,
    pub criteria: Vec<AcceptanceCriterion>,
    pub closure: Option<ProjectClosure>,
    next_id: u32,
}

impl Default for ProjectRecords {
    fn default() -> Self {
        Self {
            entries: BTreeMap::new(),
            criteria: Vec::new(),
            closure: None,
            next_id: 1,
        }
    }
}

impl ProjectRecords {
    pub fn has_supplier_flow(&self) -> bool {
        self.entries.values().any(|record| matches!(&record.kind, ProjectRecordKind::Supplier(delivery) if delivery.flow.is_some()))
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    fn validate_sign_off(&self) -> Result<(), PlanError> {
        ensure(
            !self.criteria.is_empty()
                && self
                    .criteria
                    .iter()
                    .all(|criterion| !matches!(criterion.outcome, AcceptanceOutcome::Pending)),
            "Review every acceptance criterion before closing the project.",
        )
    }

    pub(crate) fn save(
        &mut self,
        id: Option<ProjectRecordId>,
        record: ProjectRecord,
    ) -> Result<(), PlanError> {
        if let ProjectRecordKind::Change {
            impact: Some(impact),
            ..
        } = &record.kind
            && impact.applied.is_some()
        {
            let existing = id
                .and_then(|id| self.entries.get(&id))
                .map(|record| &record.kind);
            ensure(
                existing == Some(&record.kind),
                "An applied change retains its recorded decision and impact snapshot.",
            )?;
        }
        if let Some(old) = id.and_then(|id| self.entries.get(&id))
            && matches!(&old.kind, ProjectRecordKind::Change { impact: Some(impact), .. } if impact.applied.is_some())
        {
            ensure(
                old.kind == record.kind,
                "An applied change retains its recorded decision and impact snapshot.",
            )?;
        }
        let id = if let Some(id) = id {
            ensure(
                self.entries.contains_key(&id),
                "The project record no longer exists.",
            )?;
            id
        } else {
            let id = ProjectRecordId(self.next_id);
            self.next_id = self.next_id.checked_add(1).ok_or_else(|| {
                PlanError::Invalid("The project record ID limit was reached.".into())
            })?;
            id
        };
        self.entries.insert(id, record);
        Ok(())
    }

    pub(crate) fn remove_task_links(&mut self, removed: &BTreeSet<TaskId>) {
        let retain = |tasks: &mut BTreeSet<TaskId>| tasks.retain(|task| !removed.contains(task));
        for record in self.entries.values_mut() {
            retain(&mut record.tasks);
            if let ProjectRecordKind::Supplier(delivery) = &mut record.kind {
                if delivery
                    .schedule_task
                    .is_some_and(|task| removed.contains(&task))
                {
                    delivery.schedule_task = None;
                }
                if let Some(flow) = &mut delivery.flow {
                    flow.anchors.retain(|_, task| !removed.contains(task));
                }
            }
        }
        for criterion in &mut self.criteria {
            retain(&mut criterion.tasks);
            if let AcceptanceOutcome::Exception(exception) = &mut criterion.outcome {
                retain(&mut exception.tasks);
            }
        }
        if let Some(closure) = &mut self.closure {
            for exception in &mut closure.exceptions {
                retain(&mut exception.tasks);
            }
        }
    }

    pub(crate) fn validate(&self, tasks: &HashMap<TaskId, usize>) -> Result<(), PlanError> {
        ensure(
            self.next_id > 0
                && self
                    .entries
                    .keys()
                    .all(|id| id.0 > 0 && id.0 < self.next_id),
            "Invalid project record ID.",
        )?;
        let valid_links = |links: &BTreeSet<TaskId>| {
            ensure(
                links.iter().all(|id| tasks.contains_key(id)),
                "A linked task or milestone no longer exists.",
            )
        };
        for record in self.entries.values() {
            ensure(
                nonblank(&record.title) && nonblank(&record.owner),
                "Enter a title and owner for each project record.",
            )?;
            ensure(
                record.due.is_none_or(valid_date),
                "Enter a valid record due date.",
            )?;
            valid_links(&record.tasks)?;
            match &record.kind {
                ProjectRecordKind::Change {
                    status, decision, ..
                } => {
                    if *status != ChangeStatus::Proposed || decision.is_some() {
                        ensure(
                            decision.as_ref().is_some_and(|decision| {
                                valid_date(decision.date)
                                    && nonblank(&decision.decided_by)
                                    && nonblank(&decision.rationale)
                            }),
                            "Record the change decision date, decision-maker, and rationale.",
                        )?;
                    }
                }
                ProjectRecordKind::Supplier(delivery) => {
                    validate_delivery(delivery)?;
                    if let Some(flow) = &delivery.flow {
                        flow.validate(&record.tasks)?;
                    }
                }
                ProjectRecordKind::Risk { .. } | ProjectRecordKind::Issue { .. } => {}
            }
        }

        let validate_exception = |exception: &AcceptedException| {
            ensure(
                nonblank(&exception.description) && nonblank(&exception.approved_by),
                "Give each accepted exception a description and approver.",
            )?;
            valid_links(&exception.tasks)
        };
        for criterion in &self.criteria {
            ensure(
                nonblank(&criterion.title),
                "Enter a title for each acceptance criterion.",
            )?;
            valid_links(&criterion.tasks)?;
            ensure(
                criterion
                    .evidence
                    .iter()
                    .all(|evidence| nonblank(&evidence.label) && nonblank(&evidence.location)),
                "Enter a label and location for each evidence link.",
            )?;
            if let AcceptanceOutcome::Exception(exception) = &criterion.outcome {
                validate_exception(exception)?;
            }
        }
        if let Some(closure) = &self.closure {
            ensure(
                valid_date(closure.closed_on)
                    && !closure.approvers.is_empty()
                    && closure.approvers.iter().all(|name| nonblank(name)),
                "Enter a valid actual close date and at least one approver.",
            )?;
            self.validate_sign_off()?;
            for disposition in closure.dispositions.values() {
                ensure(
                    nonblank(&disposition.owner)
                        && nonblank(&disposition.rationale)
                        && !disposition.items.is_empty()
                        && disposition
                            .items
                            .iter()
                            .all(|item| item.id > 0 && nonblank(&item.title)),
                    "Give each closeout disposition an owner, rationale and the work it covers.",
                )?;
            }
            for exception in &closure.exceptions {
                validate_exception(exception)?;
            }
        }
        Ok(())
    }
}

fn validate_delivery(delivery: &SupplierCommitment) -> Result<(), PlanError> {
    ensure(nonblank(&delivery.supplier), "Enter the supplier's name.")?;
    ensure(
        delivery
            .promises
            .iter()
            .all(|promise| valid_date(promise.recorded) && valid_date(promise.promised))
            && delivery
                .promises
                .windows(2)
                .all(|pair| pair[0].recorded <= pair[1].recorded),
        "Enter the supplier promises in the order they were recorded.",
    )?;
    ensure(
        delivery
            .received
            .is_none_or(|date| valid_date(date) && !delivery.promises.is_empty()),
        "Record a supplier promise before marking the delivery received.",
    )?;
    if let Some(acceptance) = &delivery.acceptance {
        ensure(
            valid_date(acceptance.date)
                && nonblank(&acceptance.accepted_by)
                && delivery
                    .received
                    .is_some_and(|received| received <= acceptance.date),
            "Record the receipt and enter an acceptance date on or after it with the name of the approver.",
        )?;
    }
    Ok(())
}

fn nonblank(value: &str) -> bool {
    !value.trim().is_empty()
}

fn ensure(condition: bool, message: &str) -> Result<(), PlanError> {
    if condition {
        Ok(())
    } else {
        Err(PlanError::Invalid(message.into()))
    }
}
