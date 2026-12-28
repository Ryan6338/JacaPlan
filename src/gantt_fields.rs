use crate::{parse_duration, parse_predecessors, parse_progress, parse_task_duration};
use chrono::{NaiveDateTime, NaiveTime};
use jacaplan_core::{
    Accrual, AssignmentAmount, Command, ConstraintKind, DateConstraint, Dependency,
    EarnedValueMethod, FULL_UNITS, FixedCost, GanttField as Field, MATERIAL_UNIT, MAX_MONEY,
    ManualSchedule, Plan, ResourceId, ResourceKind, Schedule, SchedulePlacement, Session,
    TaskColumn, TaskDates, TaskDuration, TaskId, TaskMode, TaskProgressEdit, TaskResources,
    TaskType, Timing, WorkDuration,
    schedule_risk::{Class, Edit as RiskEdit, Profile, Range},
};
use std::collections::BTreeMap;

pub(super) const MIXED_PRIORITY: &str = "Mixed";

pub(super) const GROUPS: &[(&str, &[Field])] = &[
    (
        "Scheduling",
        &[
            Field::Mode,
            Field::Active,
            Field::Successors,
            Field::ConstraintType,
            Field::ConstraintDate,
            Field::Deadline,
            Field::Priority,
            Field::Calendar,
            Field::IgnoreResourceCalendar,
            Field::EarlyStart,
            Field::EarlyFinish,
            Field::LateStart,
            Field::LateFinish,
            Field::FreeSlack,
        ],
    ),
    (
        "Work and resources",
        &[
            Field::TaskType,
            Field::EffortDriven,
            Field::Work,
            Field::RemainingWork,
            Field::ActualWork,
        ],
    ),
    (
        "Tracking",
        &[
            Field::ActualStart,
            Field::ActualFinish,
            Field::ActualDuration,
            Field::RemainingDuration,
            Field::PhysicalProgress,
            Field::EarnedValueMethod,
        ],
    ),
    (
        "Costs",
        &[
            Field::FixedCost,
            Field::FixedCostAccrual,
            Field::ActualCost,
            Field::RemainingCost,
        ],
    ),
    (
        "Baseline",
        &[
            Field::BaselineStart,
            Field::BaselineFinish,
            Field::BaselineDuration,
            Field::BaselineWork,
            Field::BaselineCost,
            Field::StartVariance,
            Field::FinishVariance,
            Field::DurationVariance,
            Field::WorkVariance,
            Field::CostVariance,
        ],
    ),
    (
        "Organization",
        &[Field::OutlineNumber, Field::WbsCode, Field::Categories],
    ),
    (
        "Schedule risk",
        &[
            Field::RiskClass,
            Field::RiskP50,
            Field::RiskP80,
            Field::RiskP90,
            Field::RiskCriticality,
        ],
    ),
];

pub(super) fn label(field: Field) -> &'static str {
    match field {
        Field::Mode => "Task Mode",
        Field::Active => "Active",
        Field::Successors => "Successors",
        Field::ConstraintType => "Constraint Type",
        Field::ConstraintDate => "Constraint Date",
        Field::Deadline => "Deadline",
        Field::Priority => "Priority",
        Field::Calendar => "Task Calendar",
        Field::IgnoreResourceCalendar => "Ignore Resource Calendar",
        Field::TaskType => "Task Type",
        Field::EffortDriven => "Effort Driven",
        Field::Work => "Work",
        Field::RemainingWork => "Remaining Work",
        Field::ActualWork => "Actual Work",
        Field::ActualStart => "Actual Start",
        Field::ActualFinish => "Actual Finish",
        Field::ActualDuration => "Actual Duration",
        Field::RemainingDuration => "Remaining Duration",
        Field::PhysicalProgress => "Physical % Complete",
        Field::EarnedValueMethod => "Earned Value Method",
        Field::FixedCost => "Fixed Cost",
        Field::FixedCostAccrual => "Fixed Cost Accrual",
        Field::ActualCost => "Actual Cost",
        Field::RemainingCost => "Remaining Cost",
        Field::BaselineStart => "Baseline Start",
        Field::BaselineFinish => "Baseline Finish",
        Field::BaselineDuration => "Baseline Duration",
        Field::BaselineWork => "Baseline Work",
        Field::BaselineCost => "Baseline Cost",
        Field::EarlyStart => "Early Start",
        Field::EarlyFinish => "Early Finish",
        Field::LateStart => "Late Start",
        Field::LateFinish => "Late Finish",
        Field::FreeSlack => "Free Slack",
        Field::StartVariance => "Start Variance (elapsed)",
        Field::FinishVariance => "Finish Variance (elapsed)",
        Field::DurationVariance => "Duration Variance (minutes)",
        Field::WorkVariance => "Work Variance",
        Field::CostVariance => "Cost Variance",
        Field::OutlineNumber => "Outline Number",
        Field::WbsCode => "WBS",
        Field::Categories => "Categories",
        Field::RiskClass => "Risk class",
        Field::RiskRange => "Uncertainty range",
        Field::RiskCriticality => "Risk criticality",
        Field::RiskP50 => "P50",
        Field::RiskP80 => "P80",
        Field::RiskP90 => "P90",
    }
}

const USE_RISK_CLASS: &str = "Use risk class";

pub(super) fn choices(plan: &Plan, timing: &Timing, column: crate::Column) -> Vec<String> {
    match column {
        crate::Column::Custom(field) => crate::table::dropdown::custom_values(plan, field),
        crate::Column::Field(Field::Mode) => ["Automatic", "Manual"].map(String::from).into(),
        crate::Column::Field(
            Field::Active | Field::IgnoreResourceCalendar | Field::EffortDriven,
        ) => ["Yes", "No"].map(String::from).into(),
        crate::Column::Field(Field::ConstraintType) => [
            SchedulePlacement::ProjectDefault,
            SchedulePlacement::AsSoonAsPossible,
            SchedulePlacement::AsLateAsPossible,
        ]
        .into_iter()
        .map(|placement| placement_label(placement).to_owned())
        .chain(ConstraintKind::ALL.into_iter().map(|kind| kind.to_string()))
        .collect(),
        crate::Column::Field(Field::Calendar) => std::iter::once("Project calendar".to_owned())
            .chain(plan.resources.calendars.keys().cloned())
            .collect(),
        crate::Column::Field(Field::TaskType) => TaskType::ALL.map(|kind| kind.to_string()).into(),
        crate::Column::Field(Field::EarnedValueMethod) => [
            EarnedValueMethod::PercentComplete,
            EarnedValueMethod::PhysicalPercentComplete,
        ]
        .map(|method| method.label().to_owned())
        .into(),
        crate::Column::Field(Field::FixedCostAccrual) => {
            ["Start", "Prorated", "End"].map(String::from).into()
        }
        crate::Column::Field(Field::RiskClass) => risk_choices(&plan.schedule_risk.ranges),
        crate::Column::Field(Field::RiskRange) => {
            let mut choices = vec![USE_RISK_CLASS.to_owned()];
            for class in Class::ALL {
                if let Some(range) = plan
                    .schedule_risk
                    .class_range(class, timing.remaining_duration)
                {
                    let value = risk_range_text(range, timing, plan);
                    if !choices.contains(&value) {
                        choices.push(value);
                    }
                }
            }
            choices
        }
        _ => Vec::new(),
    }
}

pub(super) fn column(field: Field) -> TaskColumn {
    let width = match field {
        Field::Active | Field::Priority => 76,
        Field::ConstraintType | Field::IgnoreResourceCalendar | Field::EarnedValueMethod => 192,
        Field::RiskClass => 196,
        Field::RiskP50 | Field::RiskP80 | Field::RiskP90 => 147,
        Field::RiskRange => 172,
        Field::ConstraintDate
        | Field::Deadline
        | Field::ActualStart
        | Field::ActualFinish
        | Field::BaselineStart
        | Field::BaselineFinish => 147,
        _ => 130,
    };
    TaskColumn { field, width }
}

pub(super) fn editable(plan: &Plan, row: usize, field: Field) -> bool {
    let summary = plan.is_summary(row);
    match field {
        Field::Active
        | Field::Mode
        | Field::Priority
        | Field::Successors
        | Field::Deadline
        | Field::FixedCost
        | Field::FixedCostAccrual
        | Field::ConstraintType
        | Field::ConstraintDate => true,
        Field::Categories | Field::WbsCode => true,
        Field::ActualDuration
        | Field::ActualWork
        | Field::ActualCost
        | Field::RemainingCost
        | Field::BaselineStart
        | Field::BaselineFinish
        | Field::BaselineDuration
        | Field::BaselineWork
        | Field::BaselineCost
        | Field::EarlyStart
        | Field::EarlyFinish
        | Field::LateStart
        | Field::LateFinish
        | Field::FreeSlack
        | Field::StartVariance
        | Field::FinishVariance
        | Field::DurationVariance
        | Field::WorkVariance
        | Field::CostVariance
        | Field::OutlineNumber
        | Field::RiskCriticality
        | Field::RiskP50
        | Field::RiskP80
        | Field::RiskP90 => false,
        _ => !summary,
    }
}

pub(super) fn risk_input(column: crate::Column) -> bool {
    matches!(
        column,
        crate::Column::Field(Field::RiskClass | Field::RiskRange)
    )
}

pub(super) fn has_resource_editor(plan: &Plan, row: usize) -> bool {
    !plan.is_summary(row) || plan.recurring_tasks.contains_key(&plan.tasks[row].id)
}

fn zero_duration(plan: &Plan, task: TaskId) -> bool {
    plan.recurring_tasks.get(&task).map_or_else(
        || {
            plan.index(task)
                .is_some_and(|i| plan.tasks[i].duration.is_zero())
        },
        |series| series.recurrence.duration.length.is_zero(),
    )
}

pub(super) fn parse_resource_assignments(
    plan: &Plan,
    task: TaskId,
    text: &str,
    prior: Option<&BTreeMap<ResourceId, AssignmentAmount>>,
) -> Result<BTreeMap<ResourceId, AssignmentAmount>, String> {
    let mut assignments = BTreeMap::new();
    for token in text
        .split([',', ';'])
        .map(str::trim)
        .filter(|token| !token.is_empty())
    {
        let (name, entry) = if let Some((name, value)) = token.rsplit_once('[') {
            (
                name.trim(),
                Some(
                    value
                        .strip_suffix(']')
                        .ok_or("Close the assignment amount with ].")?
                        .trim(),
                ),
            )
        } else {
            (token, None)
        };
        let resource = if let Some(raw) = name.strip_prefix('#') {
            raw.parse::<u32>()
                .ok()
                .and_then(|id| plan.resources.pool.get(&ResourceId(id)))
        } else {
            let mut matches =
                plan.resources.pool.values().filter(|resource| {
                    !resource.budget && resource.name.eq_ignore_ascii_case(name)
                });
            let resource = matches.next();
            if matches.next().is_some() {
                return Err(format!(
                    "More than one resource is named {name}. Use its #ID."
                ));
            }
            resource
        }
        .ok_or_else(|| format!("Resource {name} was not found. Enter a resource name or #ID."))?;
        if resource.budget {
            return Err("Budget resources can only be assigned to the project summary.".into());
        }
        let initial = prior
            .and_then(|prior| prior.get(&resource.id))
            .copied()
            .unwrap_or(match resource.kind {
                ResourceKind::Work => AssignmentAmount::WorkUnits(FULL_UNITS),
                ResourceKind::Material => AssignmentAmount::MaterialQuantity(MATERIAL_UNIT),
                ResourceKind::Cost => AssignmentAmount::Cost(0),
            });
        if entry.is_some() && resource.kind == ResourceKind::Work && zero_duration(plan, task) {
            return Err("Enter the milestone owner's name without assignment units.".into());
        }
        let amount = entry.map_or(Ok(initial), |text| {
            crate::resource_cells::parse_assignment_amount(initial, text)
        })?;
        if assignments.insert(resource.id, amount).is_some() {
            return Err(format!("{} appears more than once.", resource.name));
        }
    }
    Ok(assignments)
}

pub(super) fn task_assignments(
    plan: &Plan,
    task: TaskId,
) -> Option<&BTreeMap<ResourceId, AssignmentAmount>> {
    plan.recurring_tasks
        .get(&task)
        .map(|series| &series.assignments)
        .or_else(|| {
            plan.resources
                .tasks
                .get(&task)
                .map(|settings| &settings.assignments)
        })
}

/// Use the same unambiguous spelling in the editor and in picked suggestions.
pub(super) fn resource_input(plan: &Plan, resource: &jacaplan_core::Resource) -> String {
    let name = &resource.name;
    if name.contains([',', ';', '[', ']'])
        || name.starts_with('#')
        || name.trim() != name
        || plan
            .resources
            .pool
            .values()
            .any(|other| other.id != resource.id && other.name.eq_ignore_ascii_case(name))
    {
        format!("#{}", resource.id)
    } else {
        name.clone()
    }
}

pub(super) fn resource_text(plan: &Plan, task: TaskId, editing: bool) -> String {
    task_assignments(plan, task)
        .into_iter()
        .flatten()
        .filter_map(|(id, amount)| {
            let resource = plan.resources.pool.get(id)?;
            let name = if editing {
                resource_input(plan, resource)
            } else {
                resource.name.clone()
            };
            let decimal = |value, places| {
                crate::resource_cells::decimal_text(value, places)
                    .trim_end_matches('0')
                    .trim_end_matches('.')
                    .to_owned()
            };
            Some(match *amount {
                AssignmentAmount::WorkUnits(units)
                    if units != FULL_UNITS && !zero_duration(plan, task) =>
                {
                    format!("{name} [{}%]", decimal(units.into(), 2))
                }
                AssignmentAmount::MaterialQuantity(quantity) if editing => {
                    format!("{name} [{}]", decimal(quantity.into(), 3))
                }
                AssignmentAmount::MaterialPerDay(quantity) if editing => {
                    format!("{name} [{}/d]", decimal(quantity.into(), 3))
                }
                AssignmentAmount::Cost(cents) if editing => {
                    format!("{name} [{}]", decimal(cents, 2))
                }
                _ => name,
            })
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn date_text(date: Option<NaiveDateTime>) -> String {
    date.map(|at| crate::locale::get().input_date_time(at))
        .unwrap_or_default()
}

fn yes_no(value: bool) -> &'static str {
    if value { "Yes" } else { "No" }
}

fn duration(length: WorkDuration, timing: &Timing, plan: &Plan) -> String {
    TaskDuration {
        estimated: None,
        length,
        basis: timing.duration_basis,
    }
    .display_with_units(plan.work_time_units)
    .to_string()
}

pub(super) fn text(
    session: &Session,
    row: usize,
    field: Field,
    editing: bool,
    baseline_slot: u8,
) -> String {
    let plan = session.plan();
    let schedule = session.schedule();
    let task = &plan.tasks[row];
    let id = task.id;
    let timing = &schedule.rows[row];
    let settings = plan.resources.tasks.get(&id);
    let (work, cost) = schedule
        .resources
        .task_totals
        .get(&id)
        .copied()
        .unwrap_or_default();
    let progress = schedule
        .resources
        .task_progress
        .get(&id)
        .copied()
        .unwrap_or_default();
    let money = |cents| crate::resources::money(cents, &plan.resources.currency);
    let actual_cost = schedule
        .resources
        .task_progress
        .get(&id)
        .map_or(0, |totals| totals.actual_cost);
    let saved_baseline = plan.baseline_at(baseline_slot);
    let baseline = saved_baseline.and_then(|baseline| baseline.tasks.get(&id));
    let summary = plan.is_summary(row);
    match field {
        Field::Mode => match timing.mode {
            TaskMode::Automatic => "Automatic",
            TaskMode::Placeholder if editing => "Manual",
            TaskMode::Manual => "Manual",
            TaskMode::Placeholder => "Manual · unscheduled",
        }
        .into(),
        Field::Active => yes_no(if editing {
            plan.task_rules.get(&id).is_none_or(|rules| !rules.inactive)
        } else {
            timing.active
        })
        .into(),
        Field::Successors => session
            .successors(id)
            .iter()
            .map(|&(successor, link)| {
                Dependency {
                    predecessor: successor,
                    link,
                }
                .display_with_units(plan.work_time_units)
                .to_string()
            })
            .collect::<Vec<_>>()
            .join(", "),
        Field::ConstraintType => plan.constraint(id).map_or_else(
            || placement_label(plan.placement(id)).into(),
            |rule| rule.kind.to_string(),
        ),
        Field::ConstraintDate => date_text(plan.constraint(id).map(|rule| rule.at)),
        Field::Deadline => date_text(plan.deadline(id)),
        Field::Priority => plan
            .task_priority(row)
            .map_or_else(|| MIXED_PRIORITY.into(), |priority| priority.to_string()),
        Field::Calendar if !summary => settings
            .and_then(|settings| settings.planning.calendar.clone())
            .unwrap_or_else(|| {
                if editing {
                    String::new()
                } else {
                    "Project calendar".into()
                }
            }),
        Field::IgnoreResourceCalendar if !summary => {
            yes_no(settings.is_some_and(|settings| settings.planning.ignore_resource_calendar))
                .into()
        }
        Field::TaskType if !summary => settings
            .map_or(TaskType::default(), |settings| settings.task_type)
            .to_string(),
        Field::EffortDriven if !summary => yes_no(settings.is_some_and(|settings| {
            settings.effort_driven || settings.task_type == TaskType::FixedWork
        }))
        .into(),
        Field::Work => work.display_with_units(plan.work_time_units).to_string(),
        Field::RemainingWork => progress
            .remaining_work
            .display_with_units(plan.work_time_units)
            .to_string(),
        Field::ActualWork => progress
            .actual_work
            .display_with_units(plan.work_time_units)
            .to_string(),
        Field::ActualStart => date_text(timing.actual_start.map(|point| point.datetime())),
        Field::ActualFinish => date_text(timing.actual_finish.map(|point| point.datetime())),
        Field::ActualDuration if timing.scheduled => duration(timing.actual_duration, timing, plan),
        Field::RemainingDuration if timing.scheduled => {
            duration(timing.remaining_duration, timing, plan)
        }
        Field::PhysicalProgress if !summary => plan
            .task_earned_value(id)
            .1
            .map(|value| format!("{value}%"))
            .unwrap_or_default(),
        Field::EarnedValueMethod if !summary => plan.task_earned_value(id).0.label().into(),
        Field::FixedCost => {
            let cents = plan.fixed_cost(id).cents;
            if editing {
                crate::resource_cells::decimal_text(cents, 2)
            } else {
                money(cents.into())
            }
        }
        Field::FixedCostAccrual => match plan.fixed_cost(id).accrual {
            Accrual::Start => "Start",
            Accrual::Prorated => "Prorated",
            Accrual::Finish => "End",
        }
        .into(),
        Field::ActualCost => money(actual_cost),
        Field::RemainingCost => money(cost.saturating_sub(actual_cost)),
        Field::BaselineStart => date_text(baseline.and_then(|row| row.start)),
        Field::BaselineFinish => date_text(baseline.and_then(|row| row.finish)),
        Field::EarlyStart => date_text(timing.early_start.map(|point| point.datetime())),
        Field::EarlyFinish => date_text(timing.early_finish.map(|point| point.datetime())),
        Field::LateStart => date_text(timing.late_start.map(|point| point.datetime())),
        Field::LateFinish => date_text(timing.late_finish.map(|point| point.datetime())),
        Field::FreeSlack => timing
            .free_slack
            .map(|value| value.display_with_units(plan.work_time_units).to_string())
            .unwrap_or_default(),
        Field::StartVariance if timing.scheduled => crate::date_variance(
            Some(timing.start.datetime()),
            baseline.and_then(|row| row.start),
        ),
        Field::FinishVariance if timing.scheduled => crate::date_variance(
            Some(timing.finish.datetime()),
            baseline.and_then(|row| row.finish),
        ),
        Field::DurationVariance if timing.scheduled => baseline
            .map(|row| crate::duration_variance(timing.duration, row.duration))
            .unwrap_or_default(),
        Field::WorkVariance if timing.scheduled => baseline
            .map(|row| {
                let saved = row.usage.work;
                let amount = WorkDuration::from_minutes(work.minutes().abs_diff(saved.minutes()));
                format!(
                    "{}{}",
                    crate::variance_sign(work.cmp(&saved)),
                    amount.display_with_units(plan.work_time_units)
                )
            })
            .unwrap_or_default(),
        Field::CostVariance if timing.scheduled => saved_baseline
            .zip(baseline)
            .map(|(baseline, row)| {
                if baseline.currency == plan.resources.currency {
                    format!(
                        "{}{}",
                        crate::variance_sign(cost.cmp(&row.usage.cost)),
                        money(cost.abs_diff(row.usage.cost))
                    )
                } else {
                    format!(
                        "{} vs {}",
                        money(cost),
                        crate::resources::money(row.usage.cost, &baseline.currency)
                    )
                }
            })
            .unwrap_or_default(),
        Field::OutlineNumber => timing.outline_number.clone(),
        Field::WbsCode => plan.wbs_code(id).unwrap_or_default().into(),
        Field::BaselineDuration => baseline
            .map(|row| {
                TaskDuration {
                    estimated: None,
                    length: row.duration,
                    basis: row.duration_basis,
                }
                .display_with_units(plan.work_time_units)
                .to_string()
            })
            .unwrap_or_default(),
        Field::BaselineWork => baseline
            .map(|row| {
                row.usage
                    .work
                    .display_with_units(plan.work_time_units)
                    .to_string()
            })
            .unwrap_or_default(),
        Field::BaselineCost => baseline
            .zip(saved_baseline)
            .map(|(row, saved)| crate::resources::money(row.usage.cost, &saved.currency))
            .unwrap_or_default(),
        Field::Categories => plan.categories.names(id),
        Field::RiskClass => {
            if let Some(class) = plan.schedule_risk.task_class(plan, row) {
                plan.schedule_risk.ranges.label(class)
            } else if !plan.is_summary(row)
                && jacaplan_core::schedule_risk::task_profile_eligible(timing)
            {
                "None".into()
            } else {
                String::new()
            }
        }
        Field::RiskRange => {
            let explicit = plan
                .schedule_risk
                .profiles
                .get(&id)
                .and_then(|profile| profile.range);
            let range = explicit.or_else(|| {
                if editing {
                    None
                } else {
                    plan.schedule_risk.task_range(id, timing.remaining_duration)
                }
            });
            range.map_or_else(String::new, |range| risk_range_text(range, timing, plan))
        }
        field if field.is_risk_result() => risk_result_text(plan, id, field, None),
        _ => String::new(),
    }
}

pub(super) fn risk_choices(ranges: &jacaplan_core::schedule_risk::ClassRanges) -> Vec<String> {
    std::iter::once("None".to_owned())
        .chain(Class::ALL.map(|class| ranges.label(class)))
        .collect()
}

fn risk_range_text(range: Range, timing: &Timing, plan: &Plan) -> String {
    format!(
        "{} to {}",
        duration(range.optimistic, timing, plan),
        duration(range.pessimistic, timing, plan)
    )
}

pub(super) fn risk_result_text(
    plan: &Plan,
    task: TaskId,
    field: Field,
    current: Option<bool>,
) -> String {
    let Some(saved) = &plan.schedule_risk.saved else {
        return String::new();
    };
    if !current.unwrap_or_else(|| saved.simulation.is_current(plan)) {
        return "Stale".into();
    }
    if field != Field::RiskCriticality {
        let Some(dates) = saved.simulation.task_finishes.get(&task) else {
            return String::new();
        };
        return plan.localisation.date_time(match field {
            Field::RiskP50 => dates.p50,
            Field::RiskP80 => dates.p80,
            Field::RiskP90 => dates.p90,
            _ => unreachable!(),
        });
    }
    saved
        .simulation
        .criticality
        .get(&task)
        .and_then(|count| count.percent())
        .map_or_else(String::new, |value| format!("{value}%"))
}

fn placement_label(placement: SchedulePlacement) -> &'static str {
    match placement {
        SchedulePlacement::ProjectDefault => "Project default",
        SchedulePlacement::AsSoonAsPossible => "As soon as possible",
        SchedulePlacement::AsLateAsPossible => "As late as possible",
    }
}

fn boolean(value: &str) -> Result<bool, String> {
    match value.to_ascii_lowercase().as_str() {
        "yes" | "true" | "1" | "active" => Ok(true),
        "no" | "false" | "0" | "inactive" => Ok(false),
        _ => Err("Enter Yes or No.".into()),
    }
}

pub(super) fn manual_mode(value: &str) -> Result<bool, String> {
    match value.to_ascii_lowercase().as_str() {
        "manual" | "manually scheduled" => Ok(true),
        "" | "auto" | "automatic" | "automatically scheduled" => Ok(false),
        _ => Err("Enter Manual or Automatic.".into()),
    }
}

pub(super) struct TaskEdits<'a> {
    date_input: crate::locale::DateInput<'a>,
    plan: &'a Plan,
    schedule: &'a Schedule,
    timing: &'a Timing,
    settings: Option<TaskResources>,
    dates: Option<TaskDates>,
    cost: Option<FixedCost>,
    earned_value: Option<(EarnedValueMethod, Option<u8>)>,
    // The outer option tracks an edit, the inner one allows clearing the class.
    risk_profile: Option<Option<Profile>>,
    commands: Vec<Command>,
}

impl<'a> TaskEdits<'a> {
    pub fn new(plan: &'a Plan, schedule: &'a Schedule, row: usize) -> Self {
        Self {
            date_input: crate::locale::DateInput::near(plan, &schedule.rows, row),
            plan,
            schedule,
            timing: &schedule.rows[row],
            settings: None,
            dates: None,
            cost: None,
            earned_value: None,
            risk_profile: None,
            commands: Vec::new(),
        }
    }

    fn settings(&mut self) -> &mut TaskResources {
        self.settings.get_or_insert_with(|| {
            self.plan
                .resources
                .tasks
                .get(&self.timing.task)
                .cloned()
                .unwrap_or_default()
        })
    }

    fn dates(&mut self) -> &mut TaskDates {
        self.dates.get_or_insert_with(|| TaskDates {
            constraint: self.plan.constraint(self.timing.task),
            deadline: self.plan.deadline(self.timing.task),
        })
    }

    pub fn resources(&mut self, text: &str) -> Result<(), String> {
        let prior = self
            .settings
            .as_ref()
            .map(|settings| &settings.assignments)
            .or_else(|| task_assignments(self.plan, self.timing.task));
        let assignments = parse_resource_assignments(self.plan, self.timing.task, text, prior)?;
        self.settings().assignments = assignments;
        Ok(())
    }

    pub fn edit(&mut self, field: Field, value: &str) -> Result<(), String> {
        let id = self.timing.task;
        let finish = || NaiveTime::from_hms_opt(17, 0, 0).unwrap();
        let start = || NaiveTime::from_hms_opt(8, 0, 0).unwrap();
        let date_input = self.date_input;
        let command = match field {
            Field::WbsCode => Command::SetWbsCode {
                id,
                code: (!value.trim().is_empty()).then(|| value.trim().to_owned()),
            },
            Field::Mode => {
                let manual = manual_mode(value)?;
                Command::SetManualSchedule {
                    id,
                    schedule: manual.then(|| {
                        self.plan
                            .manual_schedule(id)
                            .cloned()
                            .unwrap_or_else(|| ManualSchedule::from_timing(self.timing))
                    }),
                }
            }
            Field::Active => Command::SetTaskActive {
                id,
                active: boolean(value)?,
            },
            Field::Categories => Command::SetTaskCategories {
                tasks: vec![id],
                categories: self.plan.categories.parse_names(value)?,
            },
            Field::RiskClass | Field::RiskRange => {
                let profile = self
                    .risk_profile
                    .get_or_insert_with(|| self.plan.schedule_risk.profiles.get(&id).copied());
                if field == Field::RiskClass {
                    if value.is_empty() || value.eq_ignore_ascii_case("None") {
                        *profile = None;
                    } else {
                        let class = self
                            .plan
                            .schedule_risk
                            .ranges
                            .parse_class(value)
                            .ok_or("Choose None, Low, Medium, High, or Very high.")?;
                        profile.get_or_insert_with(Profile::default).class = class;
                    }
                } else if let Some(profile) = profile {
                    profile.range = if value.is_empty()
                        || value.eq_ignore_ascii_case(USE_RISK_CLASS)
                    {
                        None
                    } else {
                        let (optimistic, pessimistic) = value.split_once(" to ").ok_or(
                            "Enter optimistic and pessimistic durations, such as 2d to 4d.",
                        )?;
                        let parse = |text: &str| -> Result<WorkDuration, String> {
                            let input =
                                parse_task_duration(text.trim(), self.plan.work_time_units)?;
                            if input.basis != self.timing.duration_basis {
                                return Err("Use the task's working or elapsed duration units for both bounds.".into());
                            }
                            Ok(input.length)
                        };
                        Some(Range {
                            optimistic: parse(optimistic)?,
                            pessimistic: parse(pessimistic)?,
                        })
                    };
                }
                return Ok(());
            }
            Field::Successors => Command::SetTaskSuccessors {
                id,
                successors: parse_predecessors(value, self.plan.work_time_units)?
                    .into_iter()
                    .map(|link| (link.predecessor, link.link))
                    .collect(),
            },
            Field::ConstraintType => {
                let key = value.to_ascii_lowercase();
                let placement = match key.as_str() {
                    "" | "none" | "project default" => Some(SchedulePlacement::ProjectDefault),
                    "asap" | "as soon as possible" => Some(SchedulePlacement::AsSoonAsPossible),
                    "alap" | "as late as possible" => Some(SchedulePlacement::AsLateAsPossible),
                    _ => None,
                };
                if let Some(placement) = placement {
                    self.dates().constraint = None;
                    self.commands
                        .push(Command::SetTaskPlacement { id, placement });
                    return Ok(());
                }
                let kind = ConstraintKind::ALL.into_iter().find(|kind| kind.to_string().eq_ignore_ascii_case(value))
                    .ok_or("Enter a constraint type such as Start no earlier than, Must finish on, ASAP or ALAP.")?;
                let point = if self.timing.scheduled {
                    if kind.on_finish() {
                        self.timing.finish
                    } else {
                        self.timing.start
                    }
                    .datetime()
                } else {
                    self.plan
                        .start
                        .and_time(if kind.on_finish() { finish() } else { start() })
                };
                let dates = self.dates();
                let at = dates.constraint.map_or(point, |rule| rule.at);
                dates.constraint = Some(DateConstraint { kind, at });
                return Ok(());
            }
            Field::ConstraintDate => {
                let kind = if self.plan.finish_anchor.is_some()
                    && self
                        .plan
                        .index(id)
                        .is_some_and(|row| !self.plan.is_summary(row))
                {
                    ConstraintKind::FinishNoLater
                } else {
                    ConstraintKind::StartNoEarlier
                };
                let dates = self.dates();
                let kind = dates.constraint.map_or(kind, |rule| rule.kind);
                let time = dates.constraint.map_or_else(
                    || if kind.on_finish() { finish() } else { start() },
                    |rule| rule.at.time(),
                );
                dates.constraint = date_input
                    .gantt(value, time)?
                    .map(|at| DateConstraint { kind, at });
                return Ok(());
            }
            Field::Deadline => {
                self.dates().deadline = date_input.gantt(value, finish())?;
                return Ok(());
            }
            Field::Priority => Command::SetTaskPriority {
                id,
                priority: if value.is_empty() {
                    jacaplan_core::TaskPlanning::DEFAULT_PRIORITY
                } else {
                    value
                        .parse::<u16>()
                        .ok()
                        .filter(|&number| number <= 1000)
                        .ok_or("Enter a priority from 0 to 1000.")?
                },
            },
            Field::Calendar => {
                let calendar = if value.is_empty() || value.eq_ignore_ascii_case("project calendar")
                {
                    None
                } else if let Some(name) = self
                    .plan
                    .resources
                    .calendars
                    .get_key_value(value)
                    .map(|(name, _)| name)
                    .or_else(|| {
                        self.plan
                            .resources
                            .calendars
                            .keys()
                            .find(|name| name.eq_ignore_ascii_case(value))
                    })
                {
                    Some(name.clone())
                } else {
                    return Err("Enter the name of a defined calendar or clear the cell.".into());
                };
                self.settings().planning.calendar = calendar;
                return Ok(());
            }
            Field::IgnoreResourceCalendar => {
                self.settings().planning.ignore_resource_calendar = boolean(value)?;
                return Ok(());
            }
            Field::TaskType => {
                self.settings().task_type = TaskType::ALL
                    .into_iter()
                    .find(|kind| kind.to_string().eq_ignore_ascii_case(value))
                    .ok_or("Enter Fixed units, Fixed duration or Fixed work.")?;
                return Ok(());
            }
            Field::EffortDriven => {
                let enabled = boolean(value)?;
                let settings = self.settings();
                if settings.task_type == TaskType::FixedWork && !enabled {
                    return Err("Fixed work tasks are effort driven.".into());
                }
                settings.effort_driven = enabled;
                return Ok(());
            }
            Field::Work => {
                let work = (!value.is_empty())
                    .then(|| parse_duration(value, self.plan.work_time_units))
                    .transpose()?;
                let settings = self.settings();
                if work.is_some() && settings.work_resources().next().is_none() {
                    return Err("Assign a work resource before entering work.".into());
                }
                settings.work = work;
                return Ok(());
            }
            Field::RemainingWork => {
                self.remaining_work(
                    (!value.is_empty())
                        .then(|| parse_duration(value, self.plan.work_time_units))
                        .transpose()?,
                )?;
                return Ok(());
            }
            Field::ActualStart | Field::ActualFinish | Field::RemainingDuration => {
                let edit = match field {
                    Field::ActualStart => {
                        TaskProgressEdit::ActualStart(date_input.gantt(value, start())?)
                    }
                    Field::ActualFinish => {
                        TaskProgressEdit::ActualFinish(date_input.gantt(value, finish())?)
                    }
                    _ => {
                        let length = (!value.is_empty())
                            .then(|| parse_task_duration(value, self.plan.work_time_units))
                            .transpose()?;
                        if length.is_some_and(|input| {
                            !input.length.is_zero() && input.basis != self.timing.duration_basis
                        }) {
                            return Err("Use the task's duration units, such as 2h or 2eh.".into());
                        }
                        TaskProgressEdit::RemainingDuration(length.map(|input| input.length))
                    }
                };
                Command::SetTaskProgress { id, edit }
            }
            Field::PhysicalProgress | Field::EarnedValueMethod => {
                let (method, physical) = self
                    .earned_value
                    .get_or_insert_with(|| self.plan.task_earned_value(id));
                if field == Field::PhysicalProgress {
                    *physical = parse_progress(value)?;
                } else {
                    *method = match value.to_ascii_lowercase().as_str() {
                        "% complete" | "percent complete" | "duration" => {
                            EarnedValueMethod::PercentComplete
                        }
                        "physical % complete" | "physical percent complete" | "physical" => {
                            EarnedValueMethod::PhysicalPercentComplete
                        }
                        _ => return Err("Enter % Complete or Physical % Complete.".into()),
                    };
                }
                return Ok(());
            }
            Field::FixedCost | Field::FixedCostAccrual => {
                let cost = self.cost.get_or_insert_with(|| self.plan.fixed_cost(id));
                if field == Field::FixedCost {
                    cost.cents = if value.is_empty() {
                        0
                    } else {
                        crate::resource_cells::number(value, 2, MAX_MONEY)?
                    };
                } else {
                    cost.accrual = match value.to_ascii_lowercase().as_str() {
                        "start" => Accrual::Start,
                        "finish" | "end" => Accrual::Finish,
                        "" | "prorated" => Accrual::Prorated,
                        _ => return Err("Enter Start, Prorated or End.".into()),
                    };
                }
                return Ok(());
            }
            _ => return Err("This field is calculated.".into()),
        };
        self.commands.push(command);
        Ok(())
    }

    fn remaining_work(&mut self, amount: Option<WorkDuration>) -> Result<(), String> {
        let task = self.timing.task;
        let schedule = self.schedule;
        let settings = self.settings();
        let Some(amount) = amount else {
            for detail in settings.planning.assignments.values_mut() {
                detail.remaining = None;
            }
            return Ok(());
        };
        let mut weights = Vec::new();
        for (id, units) in settings.work_resources() {
            let booked = schedule
                .resources
                .assignments
                .get(&id)
                .and_then(|rows| rows.iter().find(|row| row.task == task));
            let details = settings.planning.assignments.get(&id);
            if !booked.is_some_and(|row| row.completed) {
                let overtime = details.map_or(0, |row| row.overtime.minutes());
                let regular = booked.map_or(0, |row| {
                    row.remaining_work.minutes().saturating_sub(overtime)
                });
                weights.push((id, u64::from(units), overtime, regular));
            }
        }
        if weights.is_empty() {
            return Err("Assign an available work resource before entering remaining work.".into());
        }
        let overtime: u64 = weights.iter().map(|row| row.2).sum();
        let total = amount
            .minutes()
            .checked_sub(overtime)
            .ok_or("Remaining work must cover planned overtime. Adjust overtime in Task Usage.")?;
        let forecast: u64 = weights.iter().map(|row| row.3).sum();
        let divisor = if forecast == 0 {
            weights.iter().map(|row| row.1).sum()
        } else {
            forecast
        };
        let mut cumulative = 0;
        let mut prior = 0;
        for (id, units, overtime, regular) in weights {
            cumulative += if forecast == 0 { units } else { regular };
            let portion = (u128::from(total) * u128::from(cumulative) / u128::from(divisor)) as u64;
            settings
                .planning
                .assignments
                .entry(id)
                .or_default()
                .remaining = Some(WorkDuration::from_minutes(portion - prior + overtime));
            prior = portion;
        }
        Ok(())
    }

    pub fn finish(mut self) -> Vec<Command> {
        let id = self.timing.task;
        if let Some(settings) = self.settings {
            self.commands
                .insert(0, Command::SetTaskResources { id, settings });
        }
        if let Some(TaskDates {
            constraint,
            deadline,
        }) = self.dates
        {
            self.commands.push(Command::SetTaskRules {
                id,
                constraint,
                deadline,
            });
        }
        if let Some(cost) = self.cost {
            self.commands.push(Command::SetFixedCost { task: id, cost });
        }
        if let Some((method, physical_percent_complete)) = self.earned_value {
            self.commands.push(Command::SetTaskEarnedValue {
                id,
                method,
                physical_percent_complete,
            });
        }
        if let Some(profile) = self.risk_profile {
            self.commands.push(Command::ScheduleRisk(RiskEdit::Profile {
                task: id,
                profile,
            }));
        }
        self.commands
    }
}
