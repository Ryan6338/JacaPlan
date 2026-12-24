use crate::{
    AssignmentAmount, ConstraintKind, DateConstraint, DurationBasis, MAX_DEPTH, MAX_TASKS,
    MonthItem, MonthPosition, Plan, PlanError, ResourceId, Schedule, Task, TaskDuration, TaskId,
    TaskPlanning, TaskResources, TaskRules, TaskType, WorkDuration, planning::valid_date,
    timetable::Timetable,
};
use chrono::{Datelike, Months, NaiveDate, NaiveTime};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MonthOccurrence {
    Day {
        day: u8,
    },
    Position {
        position: MonthPosition,
        item: MonthItem,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RecurrencePattern {
    Daily {
        #[serde(default)]
        working_days: bool,
    },
    Weekly {
        weekdays: [bool; 7],
    },
    Monthly {
        on: MonthOccurrence,
    },
    Yearly {
        month: u8,
        on: MonthOccurrence,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum RecurrenceEnd {
    Count { count: u32 },
    Date { through: NaiveDate },
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NonworkingOccurrence {
    #[default]
    NextWorkingDay,
    Skip,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Recurrence {
    pub start: NaiveDate,
    pub every: u16,
    pub pattern: RecurrencePattern,
    pub end: RecurrenceEnd,
    pub duration: TaskDuration,
    #[serde(default)]
    pub nonworking: NonworkingOccurrence,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calendar: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ignore_resource_calendars: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct RecurringTask {
    pub recurrence: Recurrence,
    /// Dates from the rule, before applying working time and dependencies.
    pub occurrences: BTreeMap<NaiveDate, TaskId>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub skipped: BTreeSet<NaiveDate>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub assignments: BTreeMap<ResourceId, AssignmentAmount>,
    #[serde(default, skip_serializing_if = "crate::EarnedValueMethod::is_default")]
    pub earned_value_method: crate::EarnedValueMethod,
    #[serde(default, skip_serializing_if = "crate::Accrual::is_default")]
    pub fixed_cost_accrual: crate::Accrual,
}

impl Recurrence {
    fn validate(&self, plan: &Plan) -> Result<(), PlanError> {
        let month_day = |on| match on {
            MonthOccurrence::Day { day } => (1..=31).contains(&day),
            MonthOccurrence::Position { .. } => true,
        };
        let pattern_valid = match self.pattern {
            RecurrencePattern::Daily { .. } => true,
            RecurrencePattern::Weekly { weekdays } => weekdays.contains(&true),
            RecurrencePattern::Monthly { on } => month_day(on),
            RecurrencePattern::Yearly { month, on } => {
                (1..=12).contains(&month)
                    && month_day(on)
                    && match on {
                        MonthOccurrence::Day { day } => {
                            NaiveDate::from_ymd_opt(2000, month.into(), day.into()).is_some()
                        }
                        MonthOccurrence::Position { .. } => true,
                    }
            }
        };
        let end_valid = match self.end {
            RecurrenceEnd::Count { count } => (1..=MAX_TASKS as u32).contains(&count),
            RecurrenceEnd::Date { through } => valid_date(through) && through >= self.start,
        };
        if self.every == 0 || !valid_date(self.start) || !pattern_valid || !end_valid {
            return Err(invalid(
                "Enter a valid recurrence pattern, interval, and end",
            ));
        }
        if self
            .calendar
            .as_ref()
            .is_some_and(|name| !plan.resources.calendars.contains_key(name))
        {
            return Err(invalid(
                "Choose an existing calendar for the recurring task",
            ));
        }
        Ok(())
    }

    fn dates(&self, plan: &Plan) -> Result<Vec<NaiveDate>, PlanError> {
        self.validate(plan)?;
        let timetable = Timetable::new(plan);
        let calendar = self
            .calendar
            .as_ref()
            .and_then(|name| plan.resources.calendars.get(name));
        let working = |date| !timetable.shifts(calendar, date).is_empty();
        let every = usize::from(self.every);
        let month_date = |month: NaiveDate, on| match on {
            MonthOccurrence::Day { day } => month.with_day(day.into()),
            MonthOccurrence::Position { position, item } => month
                .iter_days()
                .take_while(|day| day.month() == month.month())
                .find(|&day| position.matches(item, day)),
        };
        let candidates: Box<dyn Iterator<Item = NaiveDate> + '_> = match self.pattern {
            RecurrencePattern::Daily {
                working_days: false,
            } => Box::new(self.start.iter_days().step_by(every)),
            RecurrencePattern::Daily { working_days: true } => Box::new(
                self.start
                    .iter_days()
                    .take_while(|&date| valid_date(date))
                    .filter(|&date| working(date))
                    .step_by(every),
            ),
            RecurrencePattern::Weekly { weekdays } => {
                let monday = self.start
                    - chrono::Duration::days(self.start.weekday().num_days_from_monday().into());
                Box::new(monday.iter_days().step_by(7 * every).flat_map(move |week| {
                    week.iter_days()
                        .take(7)
                        .zip(weekdays)
                        .filter_map(|(date, wanted)| wanted.then_some(date))
                }))
            }
            RecurrencePattern::Monthly { on } | RecurrencePattern::Yearly { on, .. } => {
                let (first, months) = match self.pattern {
                    RecurrencePattern::Yearly { month, .. } => (
                        NaiveDate::from_ymd_opt(self.start.year(), month.into(), 1).unwrap(),
                        u32::from(self.every) * 12,
                    ),
                    _ => (self.start.with_day(1).unwrap(), u32::from(self.every)),
                };
                Box::new(
                    std::iter::successors(Some(first), move |date| {
                        date.checked_add_months(Months::new(months))
                    })
                    .take_while(|&date| valid_date(date))
                    .filter_map(move |month| month_date(month, on)),
                )
            }
        };
        let (end, count) = match self.end {
            RecurrenceEnd::Date { through } => (Some(through), MAX_TASKS + 1),
            RecurrenceEnd::Count { count } => (None, count as usize),
        };
        let dates: Vec<_> = candidates
            .filter(|&date| date >= self.start)
            .take_while(|&date| valid_date(date) && end.is_none_or(|end| date <= end))
            .filter(|&date| self.nonworking != NonworkingOccurrence::Skip || working(date))
            .take(count)
            .collect();
        if dates.is_empty() || (end.is_none() && dates.len() < count) {
            return Err(invalid(
                "The recurrence has too few dates within the supported calendar range",
            ));
        }
        if dates.len() > MAX_TASKS {
            return Err(invalid("The recurrence exceeds the task limit"));
        }
        Ok(dates)
    }

    fn settings(&self, assignments: BTreeMap<ResourceId, AssignmentAmount>) -> TaskResources {
        TaskResources {
            task_type: TaskType::FixedDuration,
            assignments,
            planning: TaskPlanning {
                calendar: self.calendar.clone(),
                ignore_resource_calendar: self.ignore_resource_calendars,
                priority: 1000,
                ..TaskPlanning::default()
            },
            ..TaskResources::default()
        }
    }
}

impl Plan {
    pub fn recurring_members(&self) -> BTreeSet<TaskId> {
        self.recurring_tasks
            .iter()
            .flat_map(|(&id, series)| {
                std::iter::once(id).chain(series.occurrences.values().copied())
            })
            .collect()
    }

    pub fn assignment_settings(&self, task: TaskId) -> TaskResources {
        if let Some(series) = self.recurring_tasks.get(&task) {
            series.recurrence.settings(series.assignments.clone())
        } else {
            self.resources.tasks.get(&task).cloned().unwrap_or_default()
        }
    }

    pub fn recurring_parent(&self, task: TaskId) -> Option<TaskId> {
        self.recurring_tasks.iter().find_map(|(&parent, series)| {
            (parent == task || series.occurrences.values().any(|&id| id == task)).then_some(parent)
        })
    }

    pub fn is_recurring(&self, task: TaskId) -> bool {
        self.recurring_parent(task).is_some()
            || self
                .task_rules
                .get(&task)
                .is_some_and(|rules| rules.recurring)
    }
}

pub(crate) fn validate(plan: &Plan, indices: &HashMap<TaskId, usize>) -> Result<(), PlanError> {
    for (&id, series) in &plan.recurring_tasks {
        series.recurrence.validate(plan)?;
        let &index = indices.get(&id).ok_or(PlanError::MissingTask(id))?;
        let children = &plan.tasks[index + 1..plan.subtree_end(index)];
        let members: BTreeSet<_> = series.occurrences.values().copied().collect();
        if children.is_empty()
            || members.len() != series.occurrences.len()
            || members.len() != children.len()
            || !children
                .iter()
                .all(|task| task.depth == plan.tasks[index].depth + 1 && members.contains(&task.id))
        {
            return Err(invalid(
                "Recurring occurrences must stay directly under their series",
            ));
        }
        if series
            .occurrences
            .keys()
            .chain(&series.skipped)
            .any(|&date| !valid_date(date))
            || series
                .occurrences
                .keys()
                .any(|date| series.skipped.contains(date))
        {
            return Err(invalid(
                "A recurring task has conflicting or invalid occurrence dates",
            ));
        }
        validate_assignments(plan, &series.assignments)?;
    }
    Ok(())
}

pub(crate) fn early_occurrences(plan: &Plan) -> BTreeSet<TaskId> {
    plan.recurring_tasks
        .values()
        .flat_map(|series| &series.occurrences)
        .filter_map(|(&date, &task)| {
            (plan.constraint(task) == Some(occurrence_constraint(date))).then_some(task)
        })
        .chain(plan.task_rules.iter().filter_map(|(&id, rules)| {
            (rules.recurring
                && rules
                    .constraint
                    .is_some_and(|rule| rule.kind == ConstraintKind::StartNoEarlier))
            .then_some(id)
        }))
        .collect()
}

pub(crate) fn add(
    plan: &mut Plan,
    after: Option<TaskId>,
    name: String,
    recurrence: Recurrence,
    next_id: u32,
) -> Result<TaskId, PlanError> {
    let (index, depth) = if let Some(after) = after {
        let after = plan.recurring_parent(after).unwrap_or(after);
        let index = plan.index(after).ok_or(PlanError::MissingTask(after))?;
        (plan.subtree_end(index), plan.tasks[index].depth)
    } else {
        (plan.tasks.len(), 0)
    };
    if depth >= MAX_DEPTH {
        return Err(invalid(
            "The outline is too deep to add recurring occurrences here",
        ));
    }
    let dates = recurrence.dates(plan)?;
    let first = allocate(plan, next_id, 1 + dates.len(), 0)?;
    let summary = Task {
        id: first,
        name,
        depth,
        duration: WorkDuration::DAY,
        duration_basis: DurationBasis::Working,
        predecessors: Vec::new(),
    };
    let mut series = RecurringTask {
        recurrence,
        occurrences: BTreeMap::new(),
        skipped: BTreeSet::new(),
        assignments: BTreeMap::new(),
        earned_value_method: plan.earned_value.default_method,
        fixed_cost_accrual: plan.resources.default_fixed_cost_accrual,
    };
    let rows = dates
        .into_iter()
        .enumerate()
        .map(|(offset, date)| {
            occurrence(
                plan,
                &summary,
                &mut series,
                date,
                TaskId(first.0 + offset as u32 + 1),
            )
        })
        .collect::<Vec<_>>();
    plan.tasks
        .splice(index..index, std::iter::once(summary).chain(rows));
    if !series.fixed_cost_accrual.is_default() {
        plan.task_rules.entry(first).or_default().fixed_cost.accrual = series.fixed_cost_accrual;
    }
    plan.recurring_tasks.insert(first, series);
    Ok(first)
}

pub(crate) fn update(
    plan: &mut Plan,
    schedule: &Schedule,
    id: TaskId,
    name: String,
    recurrence: Recurrence,
    next_id: u32,
) -> Result<(), PlanError> {
    let index = plan.index(id).ok_or(PlanError::MissingTask(id))?;
    let old = plan
        .recurring_tasks
        .get(&id)
        .cloned()
        .ok_or_else(|| invalid("Choose a recurring task with a saved pattern"))?;
    validate_assignments(plan, &old.assignments)?;
    let mut series = old.clone();
    series.recurrence = recurrence;
    series.occurrences.clear();
    let planned: BTreeSet<_> = series
        .recurrence
        .dates(plan)?
        .into_iter()
        .filter(|date| !old.skipped.contains(date))
        .collect();
    let mut dates = planned.clone();
    let end = plan.subtree_end(index);
    let by_id: BTreeMap<_, _> = plan.tasks[index + 1..end]
        .iter()
        .map(|task| (task.id, task))
        .collect();
    let linked: BTreeSet<_> = plan
        .tasks
        .iter()
        .flat_map(|task| task.predecessors.iter().copied())
        .collect();
    let original_name = &plan.tasks[index].name;
    let previous_settings = old.recurrence.settings(old.assignments.clone());
    for (&date, &task) in &old.occurrences {
        let row = by_id[&task];
        let customized = row.duration_input() != old.recurrence.duration
            || row.name != occurrence_name(original_name, date)
            || !row.predecessors.is_empty()
            || linked.contains(&task)
            || plan.task_rules.get(&task) != Some(&occurrence_rules(date, &old))
            || plan.resources.tasks.get(&task) != Some(&previous_settings)
            || plan
                .custom_fields_for(crate::FieldScope::Task)
                .any(|(_, field)| field.values.contains_key(&task.0))
            || plan
                .baselines()
                .any(|(_, saved)| saved.tasks.contains_key(&task))
            || plan
                .interim_plans
                .values()
                .any(|saved| saved.tasks.contains_key(&task));
        if customized {
            dates.insert(date);
        }
    }
    if dates.is_empty() {
        return Err(invalid("The recurrence has no remaining occurrences"));
    }
    let removed: BTreeSet<_> = old
        .occurrences
        .iter()
        .filter_map(|(date, &id)| (!dates.contains(date)).then_some(id))
        .collect();
    let added = dates
        .iter()
        .filter(|date| !old.occurrences.contains_key(date))
        .count();
    let mut next = allocate(plan, next_id, added, removed.len())?.0;
    let mut summary = plan.tasks[index].clone();
    let previous_name = std::mem::replace(&mut summary.name, name);
    let former: BTreeMap<_, _> = plan.tasks[index + 1..end]
        .iter()
        .cloned()
        .map(|task| (task.id, task))
        .collect();
    let mut rows = Vec::new();
    for date in dates {
        if let Some(&task) = old.occurrences.get(&date) {
            let mut row = former[&task].clone();
            if row.name == occurrence_name(&previous_name, date) {
                row.name = occurrence_name(&summary.name, date);
            }
            if planned.contains(&date) && !started(plan, schedule, task) {
                if row.duration_input() == old.recurrence.duration
                    && plan.manual_schedule(task).is_none()
                {
                    row.duration = series.recurrence.duration.length;
                    row.duration_basis = series.recurrence.duration.basis;
                }
                if let Some(settings) = plan.resources.tasks.get_mut(&task) {
                    if settings.planning.calendar == old.recurrence.calendar {
                        settings
                            .planning
                            .calendar
                            .clone_from(&series.recurrence.calendar);
                    }
                    if settings.planning.ignore_resource_calendar
                        == old.recurrence.ignore_resource_calendars
                    {
                        settings.planning.ignore_resource_calendar =
                            series.recurrence.ignore_resource_calendars;
                    }
                }
            }
            series.occurrences.insert(date, task);
            rows.push(row);
        } else {
            rows.push(occurrence(plan, &summary, &mut series, date, TaskId(next)));
            next += 1;
        }
    }
    plan.tasks
        .splice(index..end, std::iter::once(summary).chain(rows));
    plan.recurring_tasks.insert(id, series);
    crate::session::cleanup_removed_tasks(plan, &removed);
    Ok(())
}

fn allocate(
    plan: &mut Plan,
    next_id: u32,
    count: usize,
    replaced: usize,
) -> Result<TaskId, PlanError> {
    if plan.tasks.len() - replaced + count > MAX_TASKS {
        return Err(invalid("The recurring tasks exceed the task table limit"));
    }
    if count != 0 {
        plan.next_id = next_id
            .checked_add(count as u32)
            .ok_or_else(|| invalid("Task IDs exhausted"))?;
    }
    Ok(TaskId(next_id))
}

fn occurrence(
    plan: &mut Plan,
    summary: &Task,
    series: &mut RecurringTask,
    date: NaiveDate,
    id: TaskId,
) -> Task {
    series.occurrences.insert(date, id);
    plan.task_rules.insert(id, occurrence_rules(date, series));
    plan.resources
        .tasks
        .insert(id, series.recurrence.settings(series.assignments.clone()));
    Task {
        id,
        name: occurrence_name(&summary.name, date),
        depth: summary.depth + 1,
        duration: series.recurrence.duration.length,
        duration_basis: series.recurrence.duration.basis,
        predecessors: Vec::new(),
    }
}

fn occurrence_name(summary: &str, date: NaiveDate) -> String {
    format!("{summary} · {date}")
}

pub(crate) fn rename_children(plan: &mut Plan, index: usize, name: &str) {
    let parent = &plan.tasks[index];
    if parent.name == name {
        return;
    }
    let Some(series) = plan.recurring_tasks.get(&parent.id) else {
        return;
    };
    let end = plan.subtree_end(index);
    let dates: BTreeMap<_, _> = series
        .occurrences
        .iter()
        .map(|(&date, &id)| (id, date))
        .collect();
    let (siblings, children) = plan.tasks.split_at_mut(index + 1);
    let previous = &siblings[index].name;
    for task in &mut children[..end - index - 1] {
        if let Some(&date) = dates.get(&task.id)
            && task.name == occurrence_name(previous, date)
        {
            task.name = occurrence_name(name, date);
        }
    }
}

fn occurrence_rules(date: NaiveDate, series: &RecurringTask) -> TaskRules {
    TaskRules {
        earned_value_method: series.earned_value_method,
        fixed_cost: crate::FixedCost {
            cents: 0,
            accrual: series.fixed_cost_accrual,
        },
        constraint: Some(occurrence_constraint(date)),
        ..TaskRules::default()
    }
}

fn occurrence_constraint(date: NaiveDate) -> DateConstraint {
    DateConstraint {
        kind: ConstraintKind::StartNoEarlier,
        at: date.and_time(NaiveTime::MIN),
    }
}

fn started(plan: &Plan, schedule: &Schedule, task: TaskId) -> bool {
    plan.index(task).is_some_and(|index| {
        schedule.rows[index].actual_start.is_some() || schedule.rows[index].percent_complete > 0
    }) || plan.resources.tasks.get(&task).is_some_and(|settings| {
        let planning = &settings.planning;
        planning.actual_start.is_some()
            || planning.actual_finish.is_some()
            || planning.percent_complete.is_some_and(|percent| percent > 0)
            || planning
                .assignments
                .values()
                .any(crate::AssignmentProgress::has_postings)
    })
}

fn validate_assignments(
    plan: &Plan,
    assignments: &BTreeMap<ResourceId, AssignmentAmount>,
) -> Result<(), PlanError> {
    for (&id, &amount) in assignments {
        if !plan
            .resources
            .pool
            .get(&id)
            .is_some_and(|resource| amount.valid_for(resource.kind))
        {
            return Err(invalid(format!(
                "Resource #{id} has an invalid recurring assignment"
            )));
        }
    }
    Ok(())
}

pub(crate) fn set_assignments(
    plan: &mut Plan,
    schedule: &Schedule,
    id: TaskId,
    assignments: BTreeMap<ResourceId, AssignmentAmount>,
) -> Result<(), PlanError> {
    let series = plan
        .recurring_tasks
        .get(&id)
        .cloned()
        .ok_or_else(|| invalid("Choose a recurring task with a saved pattern"))?;
    validate_assignments(plan, &assignments)?;
    let resources: BTreeSet<_> = series
        .assignments
        .keys()
        .chain(assignments.keys())
        .copied()
        .collect();
    for task in series.occurrences.values().copied() {
        if started(plan, schedule, task) {
            continue;
        }
        let settings = plan
            .resources
            .tasks
            .entry(task)
            .or_insert_with(|| series.recurrence.settings(BTreeMap::new()));
        for &resource in &resources {
            if settings.assignments.get(&resource) != series.assignments.get(&resource) {
                continue;
            }
            if let Some(&amount) = assignments.get(&resource) {
                settings.assignments.insert(resource, amount);
            } else {
                settings.assignments.remove(&resource);
                settings.planning.assignments.remove(&resource);
            }
        }
        if settings.work_resources().next().is_none() {
            settings.work = None;
        }
    }
    plan.recurring_tasks.get_mut(&id).unwrap().assignments = assignments;
    Ok(())
}

fn invalid(message: impl Into<String>) -> PlanError {
    PlanError::Invalid(message.into())
}
