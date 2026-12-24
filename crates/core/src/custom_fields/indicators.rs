use crate::{
    CalculatedField, CustomFieldId, CustomValue, FieldKind, FieldScope, Plan, PlanError,
    ResourceId, Schedule, TaskDuration, TaskId, WorkDuration,
};
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, cmp::Ordering};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IndicatorIcon {
    #[default]
    GreenCircle,
    AmberTriangle,
    RedSquare,
    BlueDiamond,
    GreenCheck,
    RedCross,
    GrayDash,
}

impl IndicatorIcon {
    pub const ALL: [Self; 7] = [
        Self::GreenCircle,
        Self::AmberTriangle,
        Self::RedSquare,
        Self::BlueDiamond,
        Self::GreenCheck,
        Self::RedCross,
        Self::GrayDash,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::GreenCircle => "Green circle",
            Self::AmberTriangle => "Amber triangle",
            Self::RedSquare => "Red square",
            Self::BlueDiamond => "Blue diamond",
            Self::GreenCheck => "Green check",
            Self::RedCross => "Red cross",
            Self::GrayDash => "Gray dash",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IndicatorTest {
    #[default]
    Equals,
    NotEqual,
    GreaterThan,
    GreaterOrEqual,
    LessThan,
    LessOrEqual,
    Within,
    NotWithin,
    Contains,
    NotContains,
    ContainsExactly,
    Blank,
    NotBlank,
    AnyValue,
}

impl IndicatorTest {
    pub const ALL: [Self; 14] = [
        Self::Equals,
        Self::NotEqual,
        Self::GreaterThan,
        Self::GreaterOrEqual,
        Self::LessThan,
        Self::LessOrEqual,
        Self::Within,
        Self::NotWithin,
        Self::Contains,
        Self::NotContains,
        Self::ContainsExactly,
        Self::Blank,
        Self::NotBlank,
        Self::AnyValue,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Equals => "Equals",
            Self::NotEqual => "Does not equal",
            Self::GreaterThan => "Greater than",
            Self::GreaterOrEqual => "Greater than or equal",
            Self::LessThan => "Less than",
            Self::LessOrEqual => "Less than or equal",
            Self::Within => "Is within",
            Self::NotWithin => "Is outside",
            Self::Contains => "Contains",
            Self::NotContains => "Does not contain",
            Self::ContainsExactly => "Contains exactly",
            Self::Blank => "Is blank",
            Self::NotBlank => "Is not blank",
            Self::AnyValue => "Any value",
        }
    }

    pub fn arity(self) -> usize {
        match self {
            Self::Blank | Self::NotBlank | Self::AnyValue => 0,
            Self::Within | Self::NotWithin => 2,
            _ => 1,
        }
    }

    pub fn supports(self, kind: FieldKind) -> bool {
        match self {
            Self::Contains | Self::NotContains | Self::ContainsExactly => kind == FieldKind::Text,
            Self::GreaterThan
            | Self::GreaterOrEqual
            | Self::LessThan
            | Self::LessOrEqual
            | Self::Within
            | Self::NotWithin => !matches!(kind, FieldKind::Flag | FieldKind::Text),
            _ => true,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum IndicatorField {
    Name,
    Start,
    Finish,
    Duration,
    Work,
    ActualWork,
    RemainingWork,
    Cost,
    ActualCost,
    BaselineCost,
    BaselineStart,
    BaselineFinish,
    StatusDate,
    Deadline,
    Active,
    Milestone,
    PercentComplete,
    Critical,
    Priority,
    Group,
    MaxUnits,
    Overallocated,
}

impl IndicatorField {
    pub const ALL: [Self; 22] = [
        Self::Name,
        Self::Start,
        Self::Finish,
        Self::Duration,
        Self::Work,
        Self::ActualWork,
        Self::RemainingWork,
        Self::Cost,
        Self::ActualCost,
        Self::BaselineCost,
        Self::BaselineStart,
        Self::BaselineFinish,
        Self::StatusDate,
        Self::Deadline,
        Self::Active,
        Self::Milestone,
        Self::PercentComplete,
        Self::Critical,
        Self::Priority,
        Self::Group,
        Self::MaxUnits,
        Self::Overallocated,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Start => "Start",
            Self::Finish => "Finish",
            Self::Duration => "Duration",
            Self::Work => "Work",
            Self::ActualWork => "Actual Work",
            Self::RemainingWork => "Remaining Work",
            Self::Cost => "Cost",
            Self::ActualCost => "Actual Cost",
            Self::BaselineCost => "Baseline Cost",
            Self::BaselineStart => "Baseline Start",
            Self::BaselineFinish => "Baseline Finish",
            Self::StatusDate => "Status Date",
            Self::Deadline => "Deadline",
            Self::Active => "Active",
            Self::Milestone => "Milestone",
            Self::PercentComplete => "% Complete",
            Self::Critical => "Critical",
            Self::Priority => "Priority",
            Self::Group => "Group",
            Self::MaxUnits => "Max Units",
            Self::Overallocated => "Overallocated",
        }
    }

    pub fn supports(self, scope: FieldScope) -> bool {
        match self {
            Self::Name
            | Self::Start
            | Self::Finish
            | Self::Work
            | Self::ActualWork
            | Self::RemainingWork
            | Self::Cost
            | Self::ActualCost
            | Self::BaselineCost
            | Self::StatusDate => true,
            Self::Duration
            | Self::PercentComplete
            | Self::Critical
            | Self::Priority
            | Self::BaselineStart
            | Self::BaselineFinish
            | Self::Deadline
            | Self::Active
            | Self::Milestone => scope == FieldScope::Task,
            Self::Group | Self::MaxUnits | Self::Overallocated => scope == FieldScope::Resource,
        }
    }

    fn kind(self) -> FieldKind {
        match self {
            Self::Name | Self::Group => FieldKind::Text,
            Self::Start | Self::BaselineStart => FieldKind::Start,
            Self::Finish | Self::BaselineFinish => FieldKind::Finish,
            Self::StatusDate | Self::Deadline => FieldKind::Date,
            Self::Work | Self::ActualWork | Self::RemainingWork | Self::Duration => {
                FieldKind::Duration
            }
            Self::Cost | Self::ActualCost | Self::BaselineCost => FieldKind::Cost,
            Self::PercentComplete | Self::Priority | Self::MaxUnits => FieldKind::Number,
            Self::Critical | Self::Overallocated | Self::Active | Self::Milestone => {
                FieldKind::Flag
            }
        }
    }

    fn value(
        self,
        plan: &Plan,
        schedule: &Schedule,
        scope: FieldScope,
        row: u32,
    ) -> Option<CustomValue> {
        let task_index = (scope == FieldScope::Task && row != 0)
            .then(|| plan.index(TaskId(row)))
            .flatten();
        self.value_at(plan, schedule, scope, row, task_index)
    }

    pub(super) fn value_at(
        self,
        plan: &Plan,
        schedule: &Schedule,
        scope: FieldScope,
        row: u32,
        task_index: Option<usize>,
    ) -> Option<CustomValue> {
        let work_value = |minutes| {
            CustomValue::Duration(TaskDuration::from(WorkDuration::from_minutes(minutes)))
        };
        let cost_value = |cents: u128| i64::try_from(cents).ok().map(CustomValue::Cost);
        let number = |value: u64| CustomValue::Number(value.to_string());
        if self == Self::StatusDate {
            return plan
                .resources
                .status_date
                .and_then(|date| date.and_hms_opt(0, 0, 0))
                .map(CustomValue::Date);
        }
        match (scope, row) {
            (FieldScope::Task, 0) => match self {
                Self::Name => Some(CustomValue::Text(plan.name.clone())),
                Self::Start => schedule.start.map(|at| CustomValue::Date(at.datetime())),
                Self::Finish => schedule.finish.map(|at| CustomValue::Date(at.datetime())),
                Self::Duration => {
                    let (start, finish) = (schedule.start?.datetime(), schedule.finish?.datetime());
                    let calendar = crate::timetable::Timetable::from_epoch(plan, start.date());
                    Some(work_value(
                        calendar
                            .work_between(calendar.minute(start), calendar.minute(finish), None)
                            .ok()?,
                    ))
                }
                Self::Cost => cost_value(schedule.resources.total_cost),
                Self::ActualCost => cost_value(schedule.resources.actual_cost),
                Self::BaselineCost => cost_value(plan.baseline.as_ref()?.usage.cost),
                Self::BaselineStart => plan
                    .baseline
                    .as_ref()?
                    .tasks
                    .values()
                    .filter_map(|task| task.start)
                    .min()
                    .map(CustomValue::Date),
                Self::BaselineFinish => plan.baseline.as_ref()?.finish.map(CustomValue::Date),
                Self::ActualWork | Self::RemainingWork => Some(work_value(
                    plan.tasks
                        .iter()
                        .filter(|task| task.depth == 0)
                        .filter_map(|task| schedule.resources.task_progress.get(&task.id))
                        .map(|progress| {
                            if self == Self::ActualWork {
                                progress.actual_work.minutes()
                            } else {
                                progress.remaining_work.minutes()
                            }
                        })
                        .sum(),
                )),
                Self::Work => Some(work_value(
                    plan.tasks
                        .iter()
                        .filter(|task| task.depth == 0)
                        .filter_map(|task| schedule.resources.task_totals.get(&task.id))
                        .map(|(work, _)| work.minutes())
                        .sum(),
                )),
                _ => None,
            },
            (FieldScope::Task, _) => {
                let task = TaskId(row);
                let index = task_index?;
                let timing = &schedule.rows[index];
                let totals = schedule
                    .resources
                    .task_totals
                    .get(&task)
                    .copied()
                    .unwrap_or_default();
                Some(match self {
                    Self::Name => CustomValue::Text(plan.tasks[index].name.clone()),
                    Self::Start if timing.scheduled => CustomValue::Date(timing.start.datetime()),
                    Self::Finish if timing.scheduled => CustomValue::Date(timing.finish.datetime()),
                    Self::Duration if timing.scheduled => {
                        CustomValue::Duration(timing.duration_input())
                    }
                    Self::Work => work_value(totals.0.minutes()),
                    Self::ActualWork | Self::RemainingWork => {
                        let progress = schedule
                            .resources
                            .task_progress
                            .get(&task)
                            .copied()
                            .unwrap_or_default();
                        work_value(if self == Self::ActualWork {
                            progress.actual_work.minutes()
                        } else {
                            progress.remaining_work.minutes()
                        })
                    }
                    Self::BaselineStart => {
                        CustomValue::Date(plan.baseline.as_ref()?.tasks.get(&task)?.start?)
                    }
                    Self::BaselineFinish => {
                        CustomValue::Date(plan.baseline.as_ref()?.tasks.get(&task)?.finish?)
                    }
                    Self::BaselineCost => {
                        return cost_value(plan.baseline.as_ref()?.tasks.get(&task)?.usage.cost);
                    }
                    Self::Deadline => CustomValue::Date(timing.deadline?),
                    Self::Active => CustomValue::Flag(timing.active),
                    Self::Milestone if timing.scheduled => CustomValue::Flag(timing.milestone),
                    Self::Cost => return cost_value(totals.1),
                    Self::ActualCost => {
                        return cost_value(
                            schedule
                                .resources
                                .task_progress
                                .get(&task)
                                .map_or(0, |progress| progress.actual_cost),
                        );
                    }
                    Self::PercentComplete => number(u64::from(timing.percent_complete)),
                    Self::Critical => CustomValue::Flag(timing.critical()),
                    Self::Priority => number(u64::from(plan.task_priority(index)?)),
                    _ => return None,
                })
            }
            (FieldScope::Resource, _) => {
                let id = ResourceId(row);
                let resource = plan.resources.pool.get(&id)?;
                let assignments = schedule
                    .resources
                    .assignments
                    .get(&id)
                    .map_or(&[][..], Vec::as_slice);
                Some(match self {
                    Self::Name => CustomValue::Text(resource.name.clone()),
                    Self::Group if !resource.group.is_empty() => {
                        CustomValue::Text(resource.group.clone())
                    }
                    Self::Start => CustomValue::Date(
                        assignments
                            .iter()
                            .map(|assignment| assignment.start)
                            .min()?
                            .datetime(),
                    ),
                    Self::Finish => CustomValue::Date(
                        assignments
                            .iter()
                            .map(|assignment| assignment.finish)
                            .max()?
                            .datetime(),
                    ),
                    Self::Work | Self::ActualWork | Self::RemainingWork => work_value(
                        assignments
                            .iter()
                            .map(|assignment| match self {
                                Self::ActualWork => assignment.actual_work.minutes(),
                                Self::RemainingWork => assignment.remaining_work.minutes(),
                                _ => assignment.work.minutes(),
                            })
                            .sum(),
                    ),
                    Self::BaselineCost => {
                        return cost_value(plan.baseline.as_ref()?.resources.get(&id)?.cost);
                    }
                    Self::Cost => {
                        return cost_value(
                            assignments.iter().map(|assignment| assignment.cost).sum(),
                        );
                    }
                    Self::ActualCost => {
                        return cost_value(
                            assignments
                                .iter()
                                .map(|assignment| assignment.actual_cost)
                                .sum(),
                        );
                    }
                    Self::MaxUnits if resource.kind == crate::ResourceKind::Work => {
                        CustomValue::Number((f64::from(resource.max_units) / 100.0).to_string())
                    }
                    Self::Overallocated => {
                        CustomValue::Flag(schedule.resources.overallocations.contains_key(&id))
                    }
                    _ => return None,
                })
            }
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "value")]
pub enum IndicatorOperand {
    Literal(CustomValue),
    CustomField(CustomFieldId),
    ScheduleField(IndicatorField),
}

impl IndicatorOperand {
    pub fn parse(
        plan: &Plan,
        scope: FieldScope,
        kind: FieldKind,
        text: &str,
    ) -> Result<Self, String> {
        if kind == FieldKind::Text
            && let Some(quoted) = text
                .strip_prefix('"')
                .and_then(|text| text.strip_suffix('"'))
        {
            return kind
                .parse(&quoted.replace("\"\"", "\""))?
                .map(Self::Literal)
                .ok_or("Enter a comparison value.".into());
        }
        if let Some(name) = text
            .trim()
            .strip_prefix('[')
            .and_then(|text| text.strip_suffix(']'))
        {
            let name = name.trim();
            let id = name
                .strip_prefix('#')
                .and_then(|id| id.parse().ok())
                .map(CustomFieldId);
            let mut named = plan.custom_fields_for(scope).filter(|(id, field)| {
                field.definition.name.eq_ignore_ascii_case(name)
                    || id.spec().unwrap().name().eq_ignore_ascii_case(name)
            });
            let operand = if let Some(id) = id {
                Self::CustomField(id)
            } else if let Some((id, _)) = named.next() {
                if named.next().is_some() {
                    return Err(format!(
                        "There is more than one field named {name}. Use its numbered field name or ID."
                    ));
                }
                Self::CustomField(id)
            } else if let Some(field) = IndicatorField::ALL
                .into_iter()
                .find(|field| field.supports(scope) && field.label().eq_ignore_ascii_case(name))
            {
                Self::ScheduleField(field)
            } else {
                return Err(format!(
                    "Unknown field {name}. Quote square brackets to use them as text."
                ));
            };
            if !operand.valid_for(scope, kind) {
                return Err(format!("{name} does not have a compatible field type."));
            }
            return Ok(operand);
        }
        kind.parse(text)?
            .map(Self::Literal)
            .ok_or("Enter a comparison value.".into())
    }

    pub fn edit_text(&self) -> String {
        match self {
            Self::Literal(CustomValue::Text(text))
                if text.trim().starts_with('[') || text.starts_with('"') =>
            {
                format!("\"{}\"", text.replace('"', "\"\""))
            }
            Self::Literal(value) => value.to_string(),
            Self::CustomField(id) => format!("[#{id}]"),
            Self::ScheduleField(field) => format!("[{}]", field.label()),
        }
    }

    fn valid_for(&self, scope: FieldScope, kind: FieldKind) -> bool {
        let same_kind = |other| kind == other || (is_date_kind(kind) && is_date_kind(other));
        match self {
            Self::Literal(value) => value.valid_for(kind),
            Self::CustomField(id) => id
                .spec()
                .is_some_and(|spec| spec.scope == scope && same_kind(spec.kind)),
            Self::ScheduleField(field) => field.supports(scope) && same_kind(field.kind()),
        }
    }

    fn resolve<'a>(
        &'a self,
        plan: &'a Plan,
        schedule: &'a Schedule,
        scope: FieldScope,
        row: u32,
    ) -> Option<Cow<'a, CustomValue>> {
        match self {
            Self::Literal(value) => Some(Cow::Borrowed(value)),
            Self::CustomField(field) => schedule.custom_value(plan, *field, row).map(Cow::Borrowed),
            Self::ScheduleField(field) => field.value(plan, schedule, scope, row).map(Cow::Owned),
        }
    }
}

fn is_date_kind(kind: FieldKind) -> bool {
    matches!(kind, FieldKind::Date | FieldKind::Start | FieldKind::Finish)
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IndicatorRule {
    pub test: IndicatorTest,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<IndicatorOperand>,
    pub icon: IndicatorIcon,
}

impl IndicatorRule {
    fn matches(
        &self,
        value: Option<&CustomValue>,
        plan: &Plan,
        schedule: &Schedule,
        scope: FieldScope,
        row: u32,
    ) -> bool {
        use IndicatorTest::*;
        match self.test {
            AnyValue => return true,
            Blank => return value.is_none(),
            NotBlank => return value.is_some(),
            _ => {}
        }
        let Some(value) = value else { return false };
        let Some(first) = self
            .values
            .first()
            .and_then(|operand| operand.resolve(plan, schedule, scope, row))
        else {
            return false;
        };
        if matches!(self.test, Contains | NotContains | ContainsExactly) {
            return match (value, first.as_ref()) {
                (CustomValue::Text(value), CustomValue::Text(needle))
                    if self.test == ContainsExactly =>
                {
                    value == needle
                }
                (CustomValue::Text(value), CustomValue::Text(needle)) => {
                    value.to_lowercase().contains(&needle.to_lowercase()) == (self.test == Contains)
                }
                _ => false,
            };
        }
        let Some(order) = value.compare(first.as_ref()) else {
            return false;
        };
        match self.test {
            Equals => order.is_eq(),
            NotEqual => order.is_ne(),
            GreaterThan => order.is_gt(),
            GreaterOrEqual => order.is_ge(),
            LessThan => order.is_lt(),
            LessOrEqual => order.is_le(),
            Within | NotWithin => self
                .values
                .get(1)
                .and_then(|operand| operand.resolve(plan, schedule, scope, row))
                .is_some_and(|last| {
                    first.compare(last.as_ref()).is_some_and(Ordering::is_le)
                        && ((order.is_ge()
                            && value.compare(last.as_ref()).is_some_and(Ordering::is_le))
                            == (self.test == Within))
                }),
            _ => false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct FieldIndicators {
    pub tasks: Vec<IndicatorRule>,
    /// None inherits the rules for non-summary rows. An empty list has no rules.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summaries: Option<Vec<IndicatorRule>>,
    /// None inherits the task summary rules.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub project: Option<Vec<IndicatorRule>>,
    pub show_values: bool,
}

impl Default for FieldIndicators {
    fn default() -> Self {
        Self {
            tasks: Vec::new(),
            summaries: None,
            project: None,
            show_values: true,
        }
    }
}

impl FieldIndicators {
    pub(crate) fn validate(
        &self,
        scope: FieldScope,
        kind: FieldKind,
        name: &str,
    ) -> Result<(), PlanError> {
        if scope == FieldScope::Resource && (self.summaries.is_some() || self.project.is_some()) {
            return Err(PlanError::Invalid(format!(
                "{name} is a resource field and only accepts resource indicator rules."
            )));
        }
        for rule in self
            .tasks
            .iter()
            .chain(self.summaries.iter().flatten())
            .chain(self.project.iter().flatten())
        {
            let reversed = if let [
                IndicatorOperand::Literal(left),
                IndicatorOperand::Literal(right),
            ] = rule.values.as_slice()
            {
                left.compare(right) == Some(Ordering::Greater)
            } else {
                false
            };
            if !rule.test.supports(kind)
                || rule.values.len() != rule.test.arity()
                || rule
                    .values
                    .iter()
                    .any(|operand| !operand.valid_for(scope, kind))
                || reversed
            {
                return Err(PlanError::Invalid(format!(
                    "{name} has an invalid {} indicator rule.",
                    rule.test.label().to_lowercase()
                )));
            }
        }
        Ok(())
    }
}

impl Schedule {
    pub fn custom_indicator(
        &self,
        plan: &Plan,
        field: CustomFieldId,
        row: u32,
    ) -> Option<IndicatorIcon> {
        let scope = field.spec()?.scope;
        let rules = plan
            .custom_fields
            .get(&field)?
            .definition
            .indicators
            .as_ref()?;
        if self.calculated_custom_value(field, row) == Some(&CalculatedField::OutOfRange) {
            return None;
        }
        let rules_for_summary = || rules.summaries.as_ref().unwrap_or(&rules.tasks);
        let criteria = match scope {
            FieldScope::Task if row == 0 => {
                rules.project.as_ref().unwrap_or_else(rules_for_summary)
            }
            FieldScope::Task
                if plan
                    .index(TaskId(row))
                    .is_some_and(|index| plan.is_summary(index)) =>
            {
                rules_for_summary()
            }
            _ => &rules.tasks,
        };
        let value = self.custom_value(plan, field, row);
        criteria
            .iter()
            .find(|rule| rule.matches(value, plan, self, scope, row))
            .map(|rule| rule.icon)
    }
}
