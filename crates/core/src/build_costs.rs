use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::{
    AssignmentAmount, Command, MAX_MONEY, Plan, PlanError, ResourceId, ResourceKind, Schedule,
    Session, TaskId,
    engineering::{builds::BuildId, configurations::ConfigurationId},
    planning::valid_date,
    project_records::{ChangeDecision, ChangeStatus, ProjectRecordId, ProjectRecordKind},
};

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Book {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attributions: Vec<Attribution>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<Accepted>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Source {
    Assignment { task: TaskId, resource: ResourceId },
    Fixed { task: TaskId },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Attribution {
    pub source: Source,
    pub build: BuildId,
    pub configuration: ConfigurationId,
    pub change: Option<ProjectRecordId>,
    pub commitment: Option<Commitment>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Commitment {
    pub reference: String,
    pub cents: u64,
    pub currency: String,
    pub state: CommitmentState,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CommitmentState {
    Open,
    Closed,
    Cancelled,
}

impl CommitmentState {
    pub const ALL: [Self; 3] = [Self::Open, Self::Closed, Self::Cancelled];

    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Closed => "Closed",
            Self::Cancelled => "Cancelled",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Estimate {
    pub currency: String,
    pub quantity: u32,
    pub spares: u32,
    pub yield_percent: u8,
    pub unit_cents: u64,
    pub tooling_cents: u64,
    pub expedite_cents: u64,
    pub rework_cents: u64,
    pub assumption: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Components {
    pub required_units: u64,
    pub recurring: u64,
    pub tooling: u64,
    pub expedite: u64,
    pub rework: u64,
    pub total: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Proposal {
    pub source: Source,
    pub change: ProjectRecordId,
    pub estimate: Estimate,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Accepted {
    pub proposal: Proposal,
    pub build: BuildId,
    pub configuration: ConfigurationId,
    pub approval: ChangeDecision,
    pub date: NaiveDate,
    pub previous_amount: u64,
    pub previous_forecast: u64,
    pub amount: u64,
    pub remaining_amount: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Preview {
    revision: u64,
    pub proposal: Proposal,
    pub date: NaiveDate,
    pub accepted: Option<Accepted>,
    pub components: Components,
    pub project_before: Spend,
    pub project_after: Spend,
}

#[derive(Clone, Debug)]
pub enum Edit {
    Attribute {
        source: Source,
        build: BuildId,
        change: Option<ProjectRecordId>,
        commitment: Option<Commitment>,
    },
    Unlink(Source),
    Apply(Box<Preview>),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
pub struct Spend {
    #[serde(serialize_with = "cents_text")]
    pub forecast: u128,
    #[serde(serialize_with = "cents_text")]
    pub actual: u128,
    #[serde(serialize_with = "cents_text")]
    pub open_commitment: u128,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct CostLine {
    pub attribution: Attribution,
    pub title: String,
    pub spend: Option<Spend>,
    pub separate_currency: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Report {
    pub currency: String,
    pub budget: Option<u64>,
    #[serde(serialize_with = "cents_text")]
    pub budget_resources: u128,
    pub project: Spend,
    pub unallocated: Spend,
    pub lines: Vec<CostLine>,
    pub builds: BTreeMap<BuildId, Spend>,
    pub changes: BTreeMap<ProjectRecordId, Spend>,
    pub decisions: Vec<Accepted>,
}

pub const REPORT_COLUMNS: [&str; 7] = [
    "Scope",
    "Name",
    "Currency",
    "Forecast",
    "Actual",
    "Open commitment",
    "Details",
];

impl Report {
    pub fn rows(&self, plan: &Plan) -> Vec<[String; REPORT_COLUMNS.len()]> {
        let currency = &self.currency;
        let mut rows = vec![
            self.row("Project", &plan.name, Some(self.project), ""),
            self.row(
                "Unallocated",
                "Costs outside build attributions",
                Some(self.unallocated),
                "",
            ),
            self.row(
                "Budget",
                "Project report budget",
                None,
                &self
                    .budget
                    .map_or_else(|| "Not set".into(), |amount| money(u128::from(amount))),
            ),
            self.row(
                "Budget",
                "Cost budget resources",
                None,
                &money(self.budget_resources),
            ),
        ];
        for (&id, &spend) in &self.builds {
            let name = &plan.engineering.builds()[&id].planned.title;
            rows.push(self.row("Build", name, Some(spend), ""));
        }
        for (&id, &spend) in &self.changes {
            let name = &plan.project_records.entries[&id].title;
            rows.push(self.row(
                "Change",
                name,
                Some(spend),
                "Same assignments grouped by change",
            ));
        }
        for line in &self.lines {
            let mut notes = format!(
                "Configuration {}",
                plan.engineering.configurations()[&line.attribution.configuration]
                    .manifest
                    .revision
            );
            if let Some(commitment) = &line.attribution.commitment {
                notes.push_str(&format!(
                    " · {} · {} · {} {}",
                    commitment.reference,
                    commitment.state.label(),
                    commitment.currency,
                    money(u128::from(commitment.cents))
                ));
                if line.separate_currency {
                    notes.push_str(" · Separate currency");
                }
            }
            rows.push(self.row("Cost source", &line.title, line.spend, &notes));
        }
        for accepted in &self.decisions {
            let record = &plan.project_records.entries[&accepted.proposal.change];
            let estimate = &accepted.proposal.estimate;
            rows.push([
                "Accepted estimate".into(),
                record.title.clone(),
                estimate.currency.clone(),
                money(u128::from(accepted.amount)),
                String::new(),
                String::new(),
                format!(
                    "Previous amount {} · {} units · {} spares · {}% yield · {} · {}{}",
                    money(u128::from(accepted.previous_forecast)),
                    estimate.quantity,
                    estimate.spares,
                    estimate.yield_percent,
                    accepted.approval.decided_by,
                    accepted.date,
                    if estimate.currency == *currency {
                        ""
                    } else {
                        " · Separate currency"
                    }
                ),
            ]);
        }
        rows
    }

    fn row(
        &self,
        scope: &str,
        name: &str,
        spend: Option<Spend>,
        notes: &str,
    ) -> [String; REPORT_COLUMNS.len()] {
        let amount = |value: Option<u128>| value.map_or_else(String::new, money);
        [
            scope.into(),
            name.into(),
            self.currency.clone(),
            amount(spend.map(|spend| spend.forecast)),
            amount(spend.map(|spend| spend.actual)),
            amount(spend.map(|spend| spend.open_commitment)),
            notes.into(),
        ]
    }
}

pub fn money(cents: u128) -> String {
    crate::display_minor_units(cents).to_string()
}

impl Book {
    pub fn is_default(&self) -> bool {
        self.attributions.is_empty() && self.decisions.is_empty()
    }
}

impl Preview {
    pub fn is_current(&self, session: &Session) -> bool {
        self.revision == session.revision()
    }
}

impl Plan {
    pub fn has_build_cost_details(&self) -> bool {
        !self.build_costs.is_default()
    }
}

impl Estimate {
    pub fn calculate(&self) -> Result<Components, PlanError> {
        if self.quantity == 0
            || !(1..=100).contains(&self.yield_percent)
            || self.assumption.trim().is_empty()
            || self.assumption.len() > 2000
            || self.currency.trim().is_empty()
        {
            return Err(invalid(
                "Enter build quantity, yield from 1 to 100 percent, currency and a stated estimate assumption.",
            ));
        }
        let units = ((u64::from(self.quantity) + u64::from(self.spares)) * 100)
            .div_ceil(u64::from(self.yield_percent));
        let recurring = u128::from(units) * u128::from(self.unit_cents);
        let total = recurring
            + u128::from(self.tooling_cents)
            + u128::from(self.expedite_cents)
            + u128::from(self.rework_cents);
        if total > u128::from(MAX_MONEY) {
            return Err(invalid(
                "The estimate exceeds the existing cost assignment limit.",
            ));
        }
        Ok(Components {
            required_units: units,
            recurring: recurring as u64,
            tooling: self.tooling_cents,
            expedite: self.expedite_cents,
            rework: self.rework_cents,
            total: total as u64,
        })
    }
}

impl Source {
    pub fn task(self) -> TaskId {
        match self {
            Self::Assignment { task, .. } | Self::Fixed { task } => task,
        }
    }

    pub fn label(self, plan: &Plan) -> String {
        let task = self.task();
        let task_name = if task == TaskId(0) {
            plan.name.as_str()
        } else {
            plan.index(task)
                .map_or("Unavailable task", |index| plan.tasks[index].name.as_str())
        };
        match self {
            Self::Assignment { resource, .. } => {
                let name = plan
                    .resources
                    .pool
                    .get(&resource)
                    .map_or("Unavailable resource", |resource| resource.name.as_str());
                format!("{task_name} · {name}")
            }
            Self::Fixed { .. } => format!("{task_name} · Fixed cost"),
        }
    }

    fn amount(self, plan: &Plan) -> Option<u64> {
        let Self::Assignment { task, resource } = self else {
            return None;
        };
        match plan
            .resources
            .tasks
            .get(&task)?
            .assignments
            .get(&resource)?
        {
            AssignmentAmount::Cost(cents) => Some(*cents),
            _ => None,
        }
    }

    fn exists(self, plan: &Plan) -> bool {
        match self {
            Self::Assignment { task, resource } => {
                plan.index(task).is_some()
                    && plan.resources.pool.contains_key(&resource)
                    && plan
                        .resources
                        .tasks
                        .get(&task)
                        .is_some_and(|settings| settings.assignments.contains_key(&resource))
            }
            Self::Fixed { task } => {
                (task == TaskId(0) || plan.index(task).is_some()) && plan.fixed_cost(task).cents > 0
            }
        }
    }

    fn spend(self, schedule: &Schedule) -> Option<Spend> {
        match self {
            Self::Assignment { task, resource } => schedule
                .resources
                .assignments
                .get(&resource)?
                .iter()
                .find(|row| row.task == task)
                .map(|row| Spend {
                    forecast: row.cost,
                    actual: row.actual_cost,
                    open_commitment: 0,
                }),
            Self::Fixed { task } => schedule.resources.fixed_costs.get(&task).map(|row| Spend {
                forecast: u128::from(row.total),
                actual: u128::from(row.actual),
                open_commitment: 0,
            }),
        }
    }
}

impl Spend {
    fn project(schedule: &Schedule) -> Self {
        Self {
            forecast: schedule.resources.total_cost,
            actual: schedule.resources.actual_cost,
            open_commitment: 0,
        }
    }

    fn add(&mut self, amount: Self) {
        self.forecast += amount.forecast;
        self.actual += amount.actual;
        self.open_commitment += amount.open_commitment;
    }
}

pub fn available_sources(plan: &Plan) -> Vec<Source> {
    let mut result: Vec<_> = plan
        .resources
        .tasks
        .iter()
        .flat_map(|(&task, settings)| {
            settings
                .assignments
                .keys()
                .map(move |&resource| Source::Assignment { task, resource })
        })
        .collect();
    result.extend(
        std::iter::once(TaskId(0))
            .chain(plan.tasks.iter().map(|task| task.id))
            .filter(|&task| plan.fixed_cost(task).cents > 0)
            .map(|task| Source::Fixed { task }),
    );
    result.sort_unstable();
    result
}

pub fn preview(
    session: &Session,
    proposal: Proposal,
    date: NaiveDate,
) -> Result<Preview, PlanError> {
    let plan = session.plan();
    let components = proposal.estimate.calculate()?;
    let source = proposal.source;
    let original = source.spend(session.schedule()).ok_or_else(|| {
        invalid("Schedule the attributed cost assignment before previewing its replacement.")
    })?;
    let remaining = forecast_amount(plan, components.total, original.actual)?;
    let accepted = acceptance(
        plan,
        &proposal,
        date,
        components.total,
        remaining,
        original.forecast,
    )?;
    let command = replacement(plan, source, remaining)?;
    let (_, schedule) = session.preview(command)?;
    let after = source.spend(&schedule).ok_or_else(|| {
        invalid("The cost assignment needs to remain scheduled after the estimate.")
    })?;
    if after.actual != original.actual
        || schedule.resources.actual_cost != session.schedule().resources.actual_cost
        || after.forecast != u128::from(components.total)
    {
        return Err(invalid(
            "This estimate would change existing actual costs. Use an assignment with a remaining forecast or a separate cost assignment.",
        ));
    }
    Ok(Preview {
        revision: session.revision(),
        proposal,
        date,
        accepted,
        components,
        project_before: Spend::project(session.schedule()),
        project_after: Spend::project(&schedule),
    })
}

pub(crate) fn apply(session: &Session, previewed: Preview) -> Result<Plan, PlanError> {
    if previewed.revision != session.revision()
        || preview(session, previewed.proposal.clone(), previewed.date)? != previewed
    {
        return Err(invalid(
            "The plan or accepted change changed after preview. Compare the estimate again.",
        ));
    }
    let accepted = previewed.accepted.ok_or_else(|| {
        invalid("The change needs an approved decision before applying the estimate.")
    })?;
    let (mut plan, _) = session.preview(replacement(
        session.plan(),
        accepted.proposal.source,
        accepted.remaining_amount,
    )?)?;
    plan.build_costs.decisions.push(accepted);
    validate(&plan)?;
    Ok(plan)
}

pub(crate) fn edit(plan: &mut Plan, edit: Edit) -> Result<(), PlanError> {
    match edit {
        Edit::Attribute {
            source,
            build,
            change,
            commitment,
        } => {
            let planned = plan
                .engineering
                .builds()
                .get(&build)
                .ok_or_else(|| invalid("Choose an existing prototype build."))?;
            let configuration = planned
                .actual
                .as_ref()
                .map_or(planned.planned.configuration, |actual| actual.configuration);
            if let Some(item) = &commitment
                && item.currency != plan.resources.currency
                && !plan.build_costs.attributions.iter().any(|line| {
                    line.source == source
                        && line
                            .commitment
                            .as_ref()
                            .is_some_and(|old| old.currency == item.currency)
                })
            {
                return Err(invalid(
                    "A new commitment must use the project currency. Foreign exchange is unavailable.",
                ));
            }
            if let Some(line) = plan
                .build_costs
                .attributions
                .iter_mut()
                .find(|line| line.source == source)
            {
                if line.build != build {
                    return Err(invalid(
                        "This existing assignment already belongs to another build.",
                    ));
                }
                line.change = change;
                line.commitment = commitment;
            } else {
                plan.build_costs.attributions.push(Attribution {
                    source,
                    build,
                    configuration,
                    change,
                    commitment,
                });
                plan.build_costs
                    .attributions
                    .sort_by_key(|line| line.source);
            }
        }
        Edit::Unlink(source) => {
            if plan
                .build_costs
                .decisions
                .iter()
                .any(|accepted| accepted.proposal.source == source)
            {
                return Err(invalid(
                    "An accepted estimate keeps its original cost attribution.",
                ));
            }
            plan.build_costs
                .attributions
                .retain(|line| line.source != source);
        }
        Edit::Apply(_) => {
            return Err(invalid(
                "Apply an accepted estimate through its current project preview.",
            ));
        }
    }
    validate(plan)
}

pub fn report(plan: &Plan, schedule: &Schedule) -> Result<Report, PlanError> {
    let mut project = Spend::project(schedule);
    let mut allocated = Spend::default();
    let mut lines = Vec::new();
    let mut builds = BTreeMap::<BuildId, Spend>::new();
    let mut changes = BTreeMap::<ProjectRecordId, Spend>::new();
    let currency = &plan.resources.currency;
    for attribution in &plan.build_costs.attributions {
        let separate_currency = attribution
            .commitment
            .as_ref()
            .is_some_and(|commitment| commitment.currency != *currency);
        let spend = attribution.source.spend(schedule).map(|mut spend| {
            if let Some(commitment) = &attribution.commitment
                && commitment.state == CommitmentState::Open
                && !separate_currency
            {
                spend.open_commitment = u128::from(commitment.cents).saturating_sub(spend.actual);
            }
            allocated.add(spend);
            builds.entry(attribution.build).or_default().add(spend);
            if let Some(change) = attribution.change {
                changes.entry(change).or_default().add(spend);
            }
            spend
        });
        lines.push(CostLine {
            attribution: attribution.clone(),
            title: attribution.source.label(plan),
            spend,
            separate_currency,
        });
    }
    project.open_commitment = allocated.open_commitment;
    let unallocated = Spend {
        forecast: project
            .forecast
            .checked_sub(allocated.forecast)
            .ok_or_else(|| {
                invalid("Attributed costs could not be reconciled with the project forecast.")
            })?,
        actual: project
            .actual
            .checked_sub(allocated.actual)
            .ok_or_else(|| {
                invalid("Attributed costs could not be reconciled with project actuals.")
            })?,
        open_commitment: 0,
    };
    let budget_resources = plan
        .report_budget
        .assignments
        .values()
        .filter(|resource| resource.kind == ResourceKind::Cost)
        .map(|resource| u128::from(resource.total))
        .sum();
    Ok(Report {
        currency: currency.clone(),
        budget: plan.report_budget.cost,
        budget_resources,
        project,
        unallocated,
        lines,
        builds,
        changes,
        decisions: plan.build_costs.decisions.clone(),
    })
}

pub(crate) fn validate(plan: &Plan) -> Result<(), PlanError> {
    let graph = &plan.engineering;
    let mut seen = BTreeSet::new();
    for line in &plan.build_costs.attributions {
        if !seen.insert(line.source)
            || !line.source.exists(plan)
            || !graph.builds().contains_key(&line.build)
            || !graph.configurations().contains_key(&line.configuration)
            || line.change.is_some_and(|id| !is_change(plan, id))
            || line.commitment.as_ref().is_some_and(|commitment| {
                commitment.cents > MAX_MONEY
                    || commitment.reference.trim().is_empty()
                    || commitment.reference.len() > 240
                    || commitment.currency.trim().is_empty()
                    || commitment.currency.len() > 20
            })
        {
            return Err(invalid(
                "Check the build, configuration, existing cost source and commitment reference. Each source can be attributed once.",
            ));
        }
    }
    for decision in &plan.build_costs.decisions {
        if !valid_date(decision.date)
            || decision.date < decision.approval.date
            || decision.amount != decision.proposal.estimate.calculate()?.total
            || decision.previous_amount > MAX_MONEY
            || decision.remaining_amount > decision.amount
            || !is_change(plan, decision.proposal.change)
            || !plan.build_costs.attributions.iter().any(|line| {
                line.source == decision.proposal.source
                    && line.build == decision.build
                    && line.configuration == decision.configuration
            })
        {
            return Err(invalid(
                "The saved cost decision no longer matches its original attribution and approval.",
            ));
        }
    }
    Ok(())
}

pub(crate) fn validate_shared(base: &Plan, edited: &Plan) -> Result<(), PlanError> {
    validate(edited)?;
    if !edited
        .build_costs
        .decisions
        .starts_with(&base.build_costs.decisions)
    {
        return Err(invalid(
            "Accepted build estimates retain their original approval history.",
        ));
    }
    let mut amounts = BTreeMap::new();
    if edited.build_costs.decisions.len() == base.build_costs.decisions.len() {
        return Ok(());
    }
    let old_schedule = Schedule::calculate(base)?;
    let new_schedule = Schedule::calculate(edited)?;
    for accepted in &edited.build_costs.decisions[base.build_costs.decisions.len()..] {
        let source = accepted.proposal.source;
        let original = source
            .spend(&old_schedule)
            .ok_or_else(|| invalid("The original charge is unavailable."))?;
        let (current, project_amount) = amounts
            .get(&source)
            .copied()
            .or_else(|| {
                source
                    .amount(base)
                    .map(|amount| (amount, original.forecast))
            })
            .ok_or_else(|| {
                invalid("Save the existing cost assignment before accepting a shared estimate.")
            })?;
        let remaining = forecast_amount(edited, accepted.amount, original.actual)?;
        let Some(mut expected) = acceptance(
            edited,
            &accepted.proposal,
            accepted.date,
            accepted.amount,
            remaining,
            project_amount,
        )?
        else {
            return Err(invalid(
                "The accepted estimate must retain its approved change.",
            ));
        };
        expected.previous_amount = current;
        if expected != *accepted {
            return Err(invalid(
                "The accepted estimate no longer matches its reviewed cost source and approval.",
            ));
        }
        amounts.insert(
            source,
            (accepted.remaining_amount, u128::from(accepted.amount)),
        );
    }
    for (source, (amount, forecast)) in amounts {
        let old = source
            .spend(&old_schedule)
            .ok_or_else(|| invalid("The original charge is unavailable."))?;
        let new = source
            .spend(&new_schedule)
            .ok_or_else(|| invalid("The accepted charge is unavailable."))?;
        if source.amount(edited) != Some(amount)
            || old.actual != new.actual
            || new.forecast != forecast
        {
            return Err(invalid(
                "Save the accepted amount through its existing assignment and preserve posted costs.",
            ));
        }
    }
    Ok(())
}

fn acceptance(
    plan: &Plan,
    proposal: &Proposal,
    date: NaiveDate,
    amount: u64,
    remaining_amount: u64,
    previous_forecast: u128,
) -> Result<Option<Accepted>, PlanError> {
    let source = proposal.source;
    let line = plan
        .build_costs
        .attributions
        .iter()
        .find(|line| line.source == source)
        .ok_or_else(|| {
            invalid(
                "Attribute the existing cost assignment to a build before comparing an estimate.",
            )
        })?;
    let approval = match plan
        .project_records
        .entries
        .get(&proposal.change)
        .map(|record| &record.kind)
    {
        Some(ProjectRecordKind::Change {
            status: ChangeStatus::Approved | ChangeStatus::Implemented,
            decision: Some(decision),
            ..
        }) => Some(decision.clone()),
        Some(ProjectRecordKind::Change {
            status: ChangeStatus::Proposed,
            ..
        }) => None,
        _ => {
            return Err(invalid(
                "Choose a proposed or approved engineering change for the estimate.",
            ));
        }
    };
    let active_build = &plan.engineering.builds()[&line.build];
    if !valid_date(date)
        || approval
            .as_ref()
            .is_some_and(|approval| date < approval.date)
        || proposal.estimate.currency != plan.resources.currency
        || line.configuration
            != active_build
                .actual
                .as_ref()
                .map_or(active_build.planned.configuration, |actual| {
                    actual.configuration
                })
    {
        return Err(invalid(
            "Use the project currency and the intended configuration, with a date on or after change approval.",
        ));
    }
    let previous_amount = source.amount(plan).ok_or_else(|| {
        invalid("Choose an attributed Cost resource assignment to hold the accepted estimate.")
    })?;
    let previous_forecast = u64::try_from(previous_forecast)
        .map_err(|_| invalid("The existing forecast exceeds the cost range."))?;
    Ok(approval.map(|approval| Accepted {
        proposal: proposal.clone(),
        build: line.build,
        configuration: line.configuration,
        approval,
        date,
        previous_amount,
        previous_forecast,
        amount,
        remaining_amount,
    }))
}

fn forecast_amount(plan: &Plan, total: u64, actual: u128) -> Result<u64, PlanError> {
    if actual > u128::from(total) {
        return Err(invalid(
            "The estimate cannot fall below the costs already posted.",
        ));
    }
    if plan.resources.manual_actual_costs {
        Ok(total - actual as u64)
    } else {
        Ok(total)
    }
}

pub(crate) fn reconcile_posted_cost(
    book: &Book,
    source: Source,
    old: u64,
    new: u64,
    amount: &mut AssignmentAmount,
) {
    if !book
        .decisions
        .iter()
        .any(|accepted| accepted.proposal.source == source)
    {
        return;
    }
    if let AssignmentAmount::Cost(remaining) = amount {
        *remaining = remaining
            .saturating_add(old)
            .saturating_sub(new)
            .min(MAX_MONEY);
    }
}

fn replacement(plan: &Plan, source: Source, cents: u64) -> Result<Command, PlanError> {
    let Source::Assignment { task, resource } = source else {
        return Err(invalid(
            "Choose an attributed Cost resource assignment for the estimate.",
        ));
    };
    let mut settings = plan
        .resources
        .tasks
        .get(&task)
        .cloned()
        .ok_or_else(|| invalid("The attributed cost assignment no longer exists."))?;
    let entry = settings
        .assignments
        .get_mut(&resource)
        .filter(|entry| matches!(entry, AssignmentAmount::Cost(_)))
        .ok_or_else(|| invalid("Choose an existing Cost resource assignment."))?;
    *entry = AssignmentAmount::Cost(cents);
    Ok(Command::SetTaskResources { id: task, settings })
}

fn is_change(plan: &Plan, id: ProjectRecordId) -> bool {
    matches!(
        plan.project_records
            .entries
            .get(&id)
            .map(|record| &record.kind),
        Some(ProjectRecordKind::Change { .. })
    )
}

fn cents_text<S: serde::Serializer>(value: &u128, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(value)
}

fn invalid(message: &str) -> PlanError {
    PlanError::Invalid(message.into())
}
