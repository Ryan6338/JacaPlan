use crate::{
    ConstraintKind, DateConstraint, Dependency, DurationBasis, LagKind, LevelScope, Link,
    MAX_DEPTH, MAX_TASKS, MINUTES_PER_DAY, Plan, PlanError, ResourceSchedule, SchedulePlacement,
    TaskDuration, TaskId, TaskMode, TaskSplit, WorkDuration,
    planning::valid_date,
    resource_schedule::{Placement, PlacementBounds, PooledLeveling, ResourceScheduler},
    rules::valid_minute,
    schedule_graph::{Edge, ScheduleGraph},
    task_path::{Driver, PathLink},
    timetable::Timetable,
    work::MAX_WORK_DAYS,
};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashMap},
};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct SchedulePoint {
    pub date: NaiveDate,
    pub time: NaiveTime,
}

impl SchedulePoint {
    pub fn datetime(self) -> NaiveDateTime {
        self.date.and_time(self.time)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum StartReason {
    ProjectStart {
        date: NaiveDate,
        skipped: Vec<NaiveDate>,
    },
    Predecessors {
        links: Vec<Dependency>,
        finish: SchedulePoint,
        skipped: Vec<NaiveDate>,
    },
    Procurement {
        item: crate::procurement::ItemId,
        available: SchedulePoint,
        skipped: Vec<NaiveDate>,
    },
    Children,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Timing {
    pub task: TaskId,
    pub milestone: bool,
    pub estimated: bool,
    pub outline_number: String,
    /// Top-level row for O(1) phase lookup, including ungrouped leaves.
    pub(crate) outline_root: usize,
    pub active: bool,
    pub scheduled: bool,
    pub mode: TaskMode,
    pub start: SchedulePoint,
    pub finish: SchedulePoint,
    pub duration: WorkDuration,
    pub duration_basis: DurationBasis,
    pub slack: Option<WorkDuration>,
    pub free_slack: Option<WorkDuration>,
    pub early_start: Option<SchedulePoint>,
    pub early_finish: Option<SchedulePoint>,
    pub late_start: Option<SchedulePoint>,
    pub late_finish: Option<SchedulePoint>,
    pub negative_slack: bool,
    critical: bool,
    /// Longest predecessor chain in links. Only summaries with dependencies have a rank.
    pub dependency_rank: Option<usize>,
    pub reason: StartReason,
    pub(crate) external_predecessors: Vec<(TaskId, String)>,
    pub scheduled_late: bool,
    pub resource_delay: bool,
    pub leveling_delay: bool,
    /// Whole-task shift in elapsed minutes. Splits or independent adjustments may also apply.
    pub leveling_offset_minutes: i64,
    pub leveling_splits: Vec<TaskSplit>,
    pub manual_start: bool,
    pub manual_finish: bool,
    pub dependency_conflict: bool,
    pub constraint: Option<DateConstraint>,
    pub summary_start_limit: Option<(TaskId, NaiveDateTime)>,
    pub constraint_conflict: bool,
    pub deadline: Option<NaiveDateTime>,
    pub deadline_missed: bool,
    pub actual_start: Option<SchedulePoint>,
    pub actual_finish: Option<SchedulePoint>,
    pub actual_duration: WorkDuration,
    pub remaining_start: Option<SchedulePoint>,
    pub remaining_duration: WorkDuration,
    pub percent_complete: u8,
    pub work_segments: Vec<(SchedulePoint, SchedulePoint)>,
    pub split_gaps: Vec<(SchedulePoint, SchedulePoint)>,
}

impl Timing {
    pub fn duration_input(&self) -> TaskDuration {
        TaskDuration {
            estimated: self.estimated.then_some(true),
            length: self.duration,
            basis: self.duration_basis,
        }
    }

    pub fn slack_duration(&self) -> Option<TaskDuration> {
        self.slack.map(|length| TaskDuration {
            estimated: None,
            length,
            basis: self.duration_basis,
        })
    }

    pub fn progress_edge(&self) -> Option<NaiveDateTime> {
        if self.percent_complete == 0 {
            return None;
        }
        let span_minutes = |(start, finish): (SchedulePoint, SchedulePoint)| {
            (finish.datetime() - start.datetime()).num_minutes().max(0)
        };
        let total: i64 = self.work_segments.iter().copied().map(span_minutes).sum();
        let mut completed = total * i64::from(self.percent_complete) / 100;
        for &(start, finish) in &self.work_segments {
            let length = span_minutes((start, finish));
            if completed <= length {
                return start
                    .datetime()
                    .checked_add_signed(chrono::Duration::minutes(completed));
            }
            completed -= length;
        }
        None
    }
    pub fn bar_segments(&self) -> impl Iterator<Item = (SchedulePoint, SchedulePoint)> + '_ {
        std::iter::once(self.start)
            .chain(self.split_gaps.iter().map(|&(_, resume)| resume))
            .zip(
                self.split_gaps
                    .iter()
                    .map(|&(pause, _)| pause)
                    .chain(std::iter::once(self.finish)),
            )
    }

    pub fn can_resize_bar_edge(
        &self,
        (from, to): (SchedulePoint, SchedulePoint),
        finish: bool,
    ) -> bool {
        from < to
            && self.actual_finish.is_none()
            && self.remaining_start.is_some_and(|remaining| {
                if finish {
                    to > remaining
                } else {
                    self.actual_start.is_none() || (from > self.start && from >= remaining)
                }
            })
    }

    pub fn critical(&self) -> bool {
        self.critical
    }

    pub fn critical_link_from(&self, id: TaskId, predecessor: &Self) -> bool {
        self.critical()
            && predecessor.critical()
            && !self.leveling_delay
            && !self.manual_start
            && matches!(&self.reason, StartReason::Predecessors { links, .. } if links.iter().any(|link| link.predecessor == id))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Schedule {
    pub rows: Vec<Timing>,
    pub start: Option<SchedulePoint>,
    pub finish: Option<SchedulePoint>,
    pub project_percent_complete: Option<u8>,
    pub resources: ResourceSchedule,
    pub procurement: crate::procurement::Forecast,
    pub(crate) drivers: Vec<Driver>,
    pub(crate) custom_calculations: std::collections::BTreeMap<
        crate::CustomFieldId,
        std::collections::BTreeMap<u32, crate::CalculatedField>,
    >,
}

fn next_date(date: NaiveDate) -> Result<NaiveDate, PlanError> {
    date.succ_opt()
        .filter(|date| valid_date(*date))
        .ok_or(PlanError::DateRange)
}

fn skipped_days(from: NaiveDate, until: NaiveDate) -> Vec<NaiveDate> {
    std::iter::successors(Some(from), |date| date.succ_opt())
        .take_while(|date| *date < until)
        .collect()
}

fn invalid(message: impl Into<String>) -> PlanError {
    PlanError::Invalid(message.into())
}

pub(crate) fn validate(plan: &Plan) -> Result<HashMap<TaskId, usize>, PlanError> {
    validate_scope(plan, plan.tasks.len())
}

fn validate_scope(plan: &Plan, local_rows: usize) -> Result<HashMap<TaskId, usize>, PlanError> {
    plan.wbs_scheme.validate()?;
    let mut wbs_codes = std::collections::BTreeSet::new();
    if !plan.work_time_units.valid() {
        return Err(invalid(
            "Work time conversions must be positive and within a calendar day, week and month.",
        ));
    }
    crate::baseline::validate_usage(plan)?;
    if plan.earned_value.baseline_slot > crate::MAX_BASELINE_SLOT {
        return Err(invalid(format!(
            "Earned value baseline must use a slot from 0 through {}",
            crate::MAX_BASELINE_SLOT
        )));
    }
    crate::interim::validate(plan)?;
    if plan
        .numbered_baselines
        .keys()
        .any(|&slot| !(1..=crate::MAX_BASELINE_SLOT).contains(&slot))
    {
        return Err(invalid(format!(
            "Numbered baselines must use slots 1 through {}",
            crate::MAX_BASELINE_SLOT
        )));
    }
    if !valid_date(plan.start) || plan.calendar.holidays.keys().any(|date| !valid_date(*date)) {
        return Err(PlanError::DateRange);
    }
    if !plan.finish_anchor.is_none_or(valid_minute) {
        return Err(invalid("Enter a valid project finish date and time"));
    }
    if !plan.calendar.working_week.contains(&true) {
        return Err(invalid("Select at least one working weekday"));
    }
    if plan.name.trim().is_empty() {
        return Err(invalid("Enter a project name"));
    }
    if plan.next_id == 0 || local_rows > MAX_TASKS {
        return Err(invalid(format!(
            "Invalid task count or ID counter (limit: {MAX_TASKS} tasks)"
        )));
    }
    let mut indices = HashMap::new();
    for (index, task) in plan.tasks.iter().enumerate() {
        if task.id.0 == 0 || task.id.0 >= plan.next_id || indices.insert(task.id, index).is_some() {
            return Err(invalid(format!(
                "Invalid or duplicate task ID #{}",
                task.id
            )));
        }
        if task.name.trim().is_empty() {
            return Err(invalid(format!("Enter a name for task #{}", task.id)));
        }
        let allowed = if index == 0 {
            0
        } else {
            plan.tasks[index - 1].depth + 1
        };
        if task.depth > MAX_DEPTH || task.depth > allowed {
            return Err(invalid(format!("Invalid outline level for {}", task.name)));
        }
        if task.duration.minutes() > MAX_WORK_DAYS * MINUTES_PER_DAY {
            return Err(invalid(format!(
                "{} exceeds the supported duration range",
                task.name
            )));
        }
        if plan.is_summary(index)
            && (task.duration.is_zero()
                || plan
                    .task_rules
                    .get(&task.id)
                    .is_some_and(|rules| rules.milestone))
        {
            return Err(invalid(format!(
                "Summary task {} cannot be a milestone",
                task.name
            )));
        }
    }
    for (&id, rules) in &plan.task_rules {
        let index = *indices.get(&id).ok_or(PlanError::MissingTask(id))?;
        let task = &plan.tasks[index];
        if let Some(code) = &rules.wbs_code {
            crate::wbs::validate_text(code)?;
            if !wbs_codes.insert(code.to_ascii_lowercase()) {
                return Err(invalid(format!("Duplicate WBS code {code}")));
            }
        }
        if rules
            .remaining_not_before
            .is_some_and(|date| !valid_date(date))
        {
            return Err(PlanError::DateRange);
        }
        if rules.fixed_cost.cents > crate::MAX_MONEY {
            return Err(invalid(format!(
                "Fixed cost on {} is out of range",
                task.name
            )));
        }
        if rules
            .physical_percent_complete
            .is_some_and(|value| value > 100)
        {
            return Err(invalid(format!(
                "Physical progress on {} must be between 0 and 100",
                task.name
            )));
        }
        if (rules
            .constraint
            .is_some_and(|rule| rule.kind != ConstraintKind::StartNoEarlier)
            || rules.placement != SchedulePlacement::ProjectDefault)
            && plan.is_summary(index)
        {
            return Err(invalid(format!(
                "Use Start No Earlier Than on summary tasks such as {}",
                task.name
            )));
        }
        if rules.constraint.is_some() && rules.placement != SchedulePlacement::ProjectDefault {
            return Err(invalid(format!(
                "Choose one scheduling constraint for {}",
                task.name
            )));
        }
        if rules.leveling_delay_minutes != 0
            && (plan.is_summary(index)
                || rules.manual.is_some()
                || (rules.leveling_delay_minutes < 0) != plan.finish_anchor.is_some()
                || rules.leveling_delay_minutes.unsigned_abs() > MAX_WORK_DAYS * 24 * 60)
        {
            return Err(invalid(format!(
                "Leveling delay on {} must be within the supported range and follow the schedule direction on an automatic task",
                task.name
            )));
        }
        if !rules
            .constraint
            .is_none_or(|constraint| valid_minute(constraint.at))
            || !rules.deadline.is_none_or(valid_minute)
        {
            return Err(invalid(format!(
                "Enter a valid date and time for {}",
                task.name
            )));
        }
        for (&predecessor, link) in &rules.links {
            if !task.predecessors.contains(&predecessor)
                || link.lag.unsigned_abs() > MAX_WORK_DAYS * MINUTES_PER_DAY
            {
                return Err(invalid(format!(
                    "Invalid dependency from #{predecessor} to {}",
                    task.name
                )));
            }
        }
    }
    crate::recurrence::validate(plan, &indices)?;
    Ok(indices)
}

impl Schedule {
    /// Forecast for the entire project. Calculation checks this sum for overflow.
    pub fn project_cost(&self) -> u128 {
        self.resources.total_cost + self.procurement.total_price.cents
    }

    pub fn project_actual_cost(&self) -> u128 {
        self.resources.actual_cost + self.procurement.total_costs.actual.cents
    }

    pub fn calculate(plan: &Plan) -> Result<Self, PlanError> {
        if !plan.external_links.entries.is_empty() {
            return crate::master::calculate_standalone(plan);
        }
        Self::calculate_scope(plan, plan.tasks.len(), false, &BTreeMap::new())
    }

    pub(crate) fn calculate_for_master(plan: &Plan, local_rows: usize) -> Result<Self, PlanError> {
        Self::calculate_with_pool(plan, local_rows, &BTreeMap::new())
    }

    pub(crate) fn calculate_with_pool(
        plan: &Plan,
        local_rows: usize,
        pooled: &BTreeMap<TaskId, PooledLeveling>,
    ) -> Result<Self, PlanError> {
        Self::calculate_scope(plan, local_rows, true, pooled)
    }

    fn calculate_scope(
        plan: &Plan,
        local_rows: usize,
        collect_allocations: bool,
        pooled: &BTreeMap<TaskId, PooledLeveling>,
    ) -> Result<Self, PlanError> {
        let indices = validate_scope(plan, local_rows)?;
        plan.resources.validate(plan, &indices)?;
        plan.procurement.validate(&indices)?;
        crate::custom_fields::validate(plan, &indices)?;
        let formulas = crate::custom_fields::Formulas::compile(plan)?;
        crate::timeline::validate(plan, &indices)?;
        crate::comments::validate(plan, &indices)?;
        crate::categories::validate(plan, &indices)?;
        crate::bar_style::validate(plan, &indices)?;
        plan.network_layout
            .validate(|id| indices.contains_key(&id))?;
        crate::report::validate_plan(plan)?;
        plan.project_records.validate(&indices)?;
        plan.project_records.validate_impacts(plan)?;
        plan.engineering.validate(plan)?;
        crate::schedule_risk::validate(plan)?;
        crate::build_costs::validate(plan)?;
        crate::scenarios::validate_saved(&plan.scenarios)?;
        plan.backlog
            .validate(plan, |task| indices.contains_key(&task))?;
        let projection = crate::manual::project_inputs(plan)?;
        let plan = projection.plan.as_ref();
        let count = plan.tasks.len();
        let active = active_rows(plan);
        let mut graph = ScheduleGraph::new(plan, &indices, &active, &projection.modes)?;
        let summary_limits = summary_start_limits(plan, &graph, &projection.modes);
        let mut priorities: Vec<_> = plan
            .tasks
            .iter()
            .map(|task| leveling_priority(plan, task.id))
            .collect();
        // The backward pass may place a late date before project start when a target is
        // impossible. Leave room to walk those calendars without moving the forward schedule.
        let has_end_targets = plan.task_rules.values().any(|rules| {
            rules.deadline.is_some()
                || rules.constraint.is_some_and(|rule| {
                    !matches!(
                        rule.kind,
                        ConstraintKind::StartNoEarlier | ConstraintKind::FinishNoEarlier
                    )
                })
        });
        let has_late_tasks = plan.finish_anchor.is_some()
            || plan
                .task_rules
                .values()
                .any(|rules| rules.placement == SchedulePlacement::AsLateAsPossible);
        let calendar = if has_end_targets || plan.finish_anchor.is_some() {
            Timetable::including(plan, NaiveDate::from_ymd_opt(1, 1, 1).unwrap())
        } else if let Some(date) = projection
            .summary
            .iter()
            .flatten()
            .map(|summary| summary.start.date())
            .min()
        {
            Timetable::including(plan, date)
        } else {
            Timetable::new(plan)
        };
        let (mut procurement, procurement_limits) = crate::procurement::Forecast::prepare(
            &calendar,
            &indices,
            &mut graph,
            &projection.modes,
        )?;
        let mut order = graph.order(plan, &priorities)?;
        let mut resources = ResourceScheduler::new(calendar);
        let scope_start: Vec<_> = summary_limits
            .iter()
            .zip(&procurement_limits)
            .map(|(limit, &supply)| {
                limit
                    .map(|(_, at)| resources.calendar.minute(at))
                    .max(supply.map(|limit| limit.at))
            })
            .collect();
        let anchor = plan.finish_anchor.map(|at| resources.calendar.minute(at));
        let mut origin = anchor.unwrap_or_else(|| resources.calendar.project_start());
        let mut points = vec![
            PlacedTask {
                start: origin,
                finish: origin,
                duration: 0
            };
            count
        ];
        let mut reasons = vec![StartReason::Children; count];
        let mut drivers = Vec::new();
        let mut delay_drivers = projection.modes.contains(&TaskMode::Manual).then(Vec::new);
        let mut ranks = vec![None; count];
        let mut resource_delays = vec![false; count];
        let mut leveling_delays = vec![(false, 0); count];
        let mut leveling_splits = vec![Vec::new(); count];
        let mut dependency_conflicts = vec![false; count];
        let mut constraint_conflicts = vec![false; count];
        let mut progress = vec![(None, None, None, 0, 0); count];
        let mut leveling_deadlines = vec![None; count];
        let mut segments = vec![Vec::new(); count];
        let mut split_gaps = vec![Vec::new(); count];
        let task_deadlines = task_deadlines(plan, &resources.calendar);
        let backward_anchor = anchor.filter(|_| {
            plan.resources.leveled
                || !pooled.is_empty()
                || order.iter().any(|&row| {
                    let id = plan.tasks[row].id;
                    plan.leveling_delay_minutes(id) < 0 || has_recorded_resource_leveling(plan, id)
                })
        });
        let limit_leveling = backward_anchor.is_none()
            && plan.resources.leveled
            && plan.resources.leveling.within_slack;
        let mut preferred = vec![None; count];
        let early = EarlyOptions {
            origin: if anchor.is_some() { 0 } else { origin },
            scope_start: &scope_start,
            optimistic: false,
        };
        if !graph.summary_finishes.is_empty() {
            early_points(
                &resources,
                &graph,
                &projection.summary,
                &order,
                &mut points,
                early,
            )?;
            for edge in std::mem::take(&mut graph.summary_finishes) {
                let link = edge.link.unwrap();
                let source = points[edge.from];
                let boundary = if link.kind.from_finish() {
                    source.finish
                } else {
                    source.start
                };
                let bound = shift_link(&resources.calendar, source, boundary, link)?;
                let candidate = graph
                    .finish_candidates(edge)
                    .into_iter()
                    .max_by_key(|&row| {
                        let id = plan.tasks[row].id;
                        let fixed = projection.modes[row] != TaskMode::Automatic
                            || plan.constraint(id).is_some_and(|rule| rule.kind.fixed())
                            || plan.resources.tasks.get(&id).is_some_and(|settings| {
                                settings.planning.dates_pinned()
                                    || settings.planning.actual_finish.is_some()
                            });
                        (
                            points[row].finish >= bound,
                            !fixed,
                            points[row].finish,
                            Reverse(row),
                        )
                    });
                if let Some(to) = candidate {
                    graph.connect(Edge { to, ..edge });
                }
            }
            order = graph.order(plan, &priorities)?;
        }
        if plan.resources.leveled && backward_anchor.is_none() {
            for &row in order.iter().rev() {
                for edge in &graph.incoming[row] {
                    priorities[edge.from] = priorities[edge.from].max(priorities[row]);
                }
            }
            order = graph.order(plan, &priorities)?;
        }
        if has_late_tasks || limit_leveling {
            early_points(
                &resources,
                &graph,
                &projection.summary,
                &order,
                &mut points,
                EarlyOptions {
                    optimistic: anchor.is_some(),
                    ..early
                },
            )?;
            let finish = order
                .iter()
                .filter(|&&index| index < local_rows)
                .map(|&index| points[index].finish)
                .max()
                .unwrap_or(0);
            if has_late_tasks {
                let recurring = crate::recurrence::early_occurrences(plan);
                let movable: Vec<_> = plan
                    .tasks
                    .iter()
                    .map(|task| {
                        anchor.is_some() && !recurring.contains(&task.id)
                            || plan.placement(task.id) == SchedulePlacement::AsLateAsPossible
                    })
                    .collect();
                let latest = latest_times(
                    &resources,
                    &points,
                    &order,
                    &graph,
                    LateOptions {
                        finish: anchor.unwrap_or(finish),
                        movable: Some(&movable),
                        ..LateOptions::default()
                    },
                )?;
                if anchor.is_some() {
                    origin = order
                        .iter()
                        .filter(|&&index| index < local_rows)
                        .map(|&index| latest[index].start)
                        .min()
                        .unwrap_or(origin);
                }
                for &index in &order {
                    if movable[index]
                        && plan.placement(plan.tasks[index].id)
                            != SchedulePlacement::AsSoonAsPossible
                    {
                        preferred[index] = Some(latest[index].start);
                    }
                }
            }
            if limit_leveling {
                let latest = latest_times(
                    &resources,
                    &points,
                    &order,
                    &graph,
                    LateOptions {
                        finish: anchor.unwrap_or(finish),
                        deadlines: Some(&task_deadlines),
                        ..LateOptions::default()
                    },
                )?;
                leveling_deadlines = latest.into_iter().map(|row| Some(row.finish)).collect();
            }
        }
        let mut backward = if let Some(finish) = backward_anchor {
            let placed = backward_level(
                resources.calendar,
                &graph,
                &order,
                &priorities,
                &projection,
                finish,
                origin,
                &preferred,
                &scope_start,
                pooled,
            )?;
            origin = placed
                .iter()
                .take(local_rows)
                .flatten()
                .map(|row| row.placement.start)
                .min()
                .map_or(origin, |start| start.min(origin));
            Some(placed)
        } else {
            None
        };
        let origin_date = resources.calendar.date(origin)?;
        points.fill(PlacedTask {
            start: origin,
            finish: origin,
            duration: 0,
        });
        let leaves: Vec<_> = order
            .iter()
            .copied()
            .filter(|&row| !plan.is_summary(row))
            .collect();
        resources.reserve_actuals(&leaves)?;
        for &index in &order {
            let predecessors = &graph.incoming[index];
            ranks[index] = Some(
                predecessors
                    .iter()
                    .filter_map(|edge| {
                        ranks[edge.from].map(|rank| rank + usize::from(edge.link.is_some()))
                    })
                    .max()
                    .unwrap_or_default(),
            );
            let links = link_bounds(&resources.calendar, &points, predecessors, false)?;
            if plan.is_summary(index) {
                let point = summary_point(
                    &resources.calendar,
                    index,
                    &points,
                    predecessors,
                    projection.summary[index],
                )?;
                dependency_conflicts[index] = procurement_limits[index]
                    .is_some_and(|limit| point.start < limit.at)
                    || links
                        .iter()
                        .any(|link| link.at > link.target(point.start, point.finish));
                constraint_conflicts[index] = summary_limits[index]
                    .is_some_and(|(_, at)| point.start < resources.calendar.minute(at))
                    || projection.modes[index] == TaskMode::Automatic
                        && plan
                            .constraint(plan.tasks[index].id)
                            .is_some_and(|rule| point.start < resources.calendar.minute(rule.at));
                if !links.is_empty() {
                    reasons[index] =
                        start_reason(&resources.calendar, origin_date, &links, point, point.start)?;
                }
                points[index] = point;
                continue;
            }
            let (bound, natural, earlier, binding) =
                match backward.as_mut().and_then(|rows| rows[index].take()) {
                    Some(row) => (
                        row.bound,
                        row.natural,
                        Some((row.placement, row.leveled)),
                        None,
                    ),
                    None => {
                        let (bound, natural, binding) = forward(
                            &resources,
                            index,
                            &links,
                            origin,
                            preferred[index].max(scope_start[index]),
                        )?;
                        (bound, natural, None, Some(binding))
                    }
                };
            let natural_start = natural.start;
            let natural_finish = natural.finish;
            let natural_remaining = natural.remaining_start;
            let id = plan.tasks[index].id;
            let constraint = plan.constraint(id);
            let backward_delay = earlier.as_ref().map(|(_, leveled)| *leveled);
            let recorded_delay = plan.leveling_delay_minutes(id);
            let mut placement = if let Some((placement, _)) = earlier {
                placement
            } else if recorded_delay > 0 || has_recorded_resource_leveling(plan, id) {
                restore_forward_leveling(&resources, index, natural)?
            } else if plan.resources.leveled && !constraint.is_some_and(|value| value.kind.fixed())
            {
                let restriction =
                    constraint.map(|value| (value.kind, resources.calendar.minute(value.at)));
                let deadline = match restriction {
                    Some((ConstraintKind::FinishNoLater, at)) => {
                        Some(leveling_deadlines[index].map_or(at, |end| end.min(at)))
                    }
                    Some((ConstraintKind::StartNoLater, at)) if natural.start <= at => {
                        let end = resources.natural(index, at)?.finish;
                        Some(leveling_deadlines[index].map_or(end, |limit| limit.min(end)))
                    }
                    _ => leveling_deadlines[index],
                };
                let placed = resources.level(index, bound, natural, deadline)?;
                if restriction.is_some_and(|(kind, at)| {
                    kind == ConstraintKind::StartNoLater && natural_start <= at && placed.start > at
                }) {
                    resources.natural(index, bound)?
                } else {
                    placed
                }
            } else {
                natural
            };
            if backward_delay.is_none()
                && let Some(request) = pooled.get(&id)
                && projection.modes[index] == TaskMode::Automatic
                && !constraint.is_some_and(|rule| rule.kind.fixed())
            {
                let trial = request.scheduler(resources.calendar, index)?;
                let mut deadline = request.limit.map(|at| resources.calendar.minute(at));
                if let Some(finish) = constraint
                    .filter(|rule| rule.kind == ConstraintKind::FinishNoLater)
                    .map(|rule| resources.calendar.minute(rule.at))
                {
                    deadline = Some(deadline.map_or(finish, |limit| limit.min(finish)));
                }
                let start = placement.remaining_start.unwrap_or(placement.start);
                let adjusted = trial.level(index, bound.max(start), placement.clone(), deadline)?;
                if constraint.is_none_or(|rule| {
                    let at = resources.calendar.minute(rule.at);
                    rule.kind.respects(at, adjusted.start, adjusted.finish)
                        || !rule.kind.respects(at, placement.start, placement.finish)
                }) {
                    placement = adjusted;
                }
            }
            let (start, end) = (placement.start, placement.finish);
            let pinned = plan
                .resources
                .tasks
                .get(&plan.tasks[index].id)
                .is_some_and(|task| task.planning.manual_start.is_some());
            dependency_conflicts[index] = procurement_limits[index]
                .is_some_and(|limit| start < limit.at)
                || links.iter().any(|link| link.at > link.target(start, end));
            constraint_conflicts[index] = summary_limits[index]
                .is_some_and(|(_, at)| start < resources.calendar.minute(at))
                || constraint.is_some_and(|rule| {
                    !rule
                        .kind
                        .respects(resources.calendar.minute(rule.at), start, end)
                });
            let expected = if let Some(natural_start) = natural_remaining {
                let settings = plan
                    .resources
                    .tasks
                    .get(&plan.tasks[index].id)
                    .filter(|task| {
                        task.planning.calendar.is_some() || task.planning.ignore_resource_calendar
                    });
                resources
                    .calendar
                    .next_range(bound, settings, None)
                    .map_or(natural_start, |range| range.start)
            } else {
                natural_start
            };
            resource_delays[index] = natural_remaining.is_some_and(|start| start > expected)
                && placement.actual_start.is_none()
                && !plan.resources.reschedule_remaining
                && plan
                    .task_rules
                    .get(&id)
                    .is_none_or(|rules| rules.remaining_not_before.is_none())
                && !pinned;
            let individual = placement.has_assignment_leveling();
            let offset = if individual {
                recorded_delay
            } else if backward_delay.is_some() {
                end as i64 - natural_finish as i64
            } else {
                start as i64 - natural_start as i64
            };
            leveling_splits[index] = resources.group_leveling_splits(&placement)?;
            leveling_delays[index] = (
                individual
                    || !leveling_splits[index].is_empty()
                    || backward_delay.unwrap_or(
                        placement.remaining_start > natural_remaining || end > natural_finish,
                    ),
                offset,
            );
            if projection.modes[index] == TaskMode::Automatic
                && placement.actual_finish.is_none()
                && !plan
                    .resources
                    .tasks
                    .get(&id)
                    .is_some_and(|task| task.planning.dates_pinned())
                && !constraint.is_some_and(|rule| rule.kind.fixed())
            {
                for link in &links {
                    let bound = if link.link.kind.to_finish() {
                        (end == natural_finish)
                            .then_some(binding.map_or(Some(end), |binding| binding.finish))
                    } else {
                        (placement.actual_start.is_none() && start == natural_start)
                            .then_some(binding.map_or(Some(start), |binding| binding.start))
                    }
                    .flatten();
                    if bound == Some(link.at) {
                        let driver = Driver {
                            link: PathLink {
                                predecessor: plan.tasks[link.predecessor].id,
                                successor: plan.tasks[link.declared_target].id,
                            },
                            target: id,
                            source_finish: link.link.kind.from_finish(),
                        };
                        drivers.push(driver);
                        if let Some(delays) = &mut delay_drivers
                            && link.carries_delay(&resources.calendar, &points, start, end)
                        {
                            delays.push(driver);
                        }
                    }
                }
            }
            progress[index] = (
                placement.actual_start,
                placement.actual_finish,
                placement.remaining_start,
                placement.remaining_duration,
                resources.actual_duration(index, &placement)?,
            );
            segments[index] = resources.display_ranges(index, &placement)?;
            split_gaps[index] = resources.chart_gaps(index, &placement, &segments[index])?;
            resources.record(index, &placement)?;
            reasons[index] = if let Some(limit) = procurement_limits[index]
                && (binding.map_or(Some(natural_start), |binding| binding.start) == Some(limit.at)
                    || start < limit.at)
                && projection.modes[index] == TaskMode::Automatic
                && placement.actual_start.is_none()
                && !pinned
                && !constraint.is_some_and(|rule| rule.kind.fixed())
                && limit.at > origin
                && !links.iter().any(|link| {
                    if link.link.kind.to_finish() {
                        binding.is_some_and(|binding| binding.finish == Some(link.at))
                    } else {
                        link.at == limit.at
                    }
                }) {
                let available = resources.calendar.point(limit.at)?;
                StartReason::Procurement {
                    item: limit.item,
                    available,
                    skipped: skipped_nonworking_after(
                        &resources.calendar,
                        available.date,
                        resources.calendar.date(start)?,
                    )?,
                }
            } else {
                start_reason(
                    &resources.calendar,
                    origin_date,
                    &links,
                    PlacedTask {
                        start: natural_start,
                        finish: natural_finish,
                        duration: 0,
                    },
                    start,
                )?
            };
            points[index] = PlacedTask {
                start,
                finish: end,
                duration: progress[index].3 + progress[index].4,
            };
        }
        let finish = order
            .iter()
            .copied()
            .filter(|&index| index < local_rows)
            .map(|index| points[index].finish)
            .max();
        let network_finishes = plan
            .critical_path
            .multiple
            .then(|| network_finishes(&order, &points, &graph));
        let latest = latest_times(
            &resources,
            &points,
            &order,
            &graph,
            LateOptions {
                finish: anchor.or(finish).unwrap_or(0),
                deadlines: Some(&task_deadlines),
                network_finishes: network_finishes.as_deref(),
                ..LateOptions::default()
            },
        )?;
        let mut early = points.clone();
        if has_late_tasks || plan.resources.leveled || !pooled.is_empty() {
            early_points(
                &resources,
                &graph,
                &projection.summary,
                &order,
                &mut early,
                EarlyOptions {
                    origin,
                    scope_start: &scope_start,
                    optimistic: false,
                },
            )?;
        }
        let free = latest_times(
            &resources,
            &points,
            &order,
            &graph,
            LateOptions {
                finish: anchor.or(finish).unwrap_or(0),
                deadlines: Some(&task_deadlines),
                network_finishes: network_finishes.as_deref(),
                fixed_successors: Some(&latest),
                ..LateOptions::default()
            },
        )?;
        let mut slack = vec![None; count];
        for &index in &order {
            if plan.is_summary(index) && !graph.linked[index] {
                continue;
            }
            let settings = plan.resources.tasks.get(&plan.tasks[index].id);
            let at = points[index].start;
            let late = latest[index];
            let minutes = resources.calendar.work_between(
                at.min(late.start),
                at.max(late.start),
                settings,
            )?;
            let minutes = if plan.is_summary(index) {
                let end = points[index].finish;
                minutes.min(resources.calendar.work_between(
                    end.min(late.finish),
                    end.max(late.finish),
                    None,
                )?)
            } else {
                minutes
            };
            slack[index] = Some(WorkDuration::from_minutes(minutes.max(late.deficit)));
        }

        let mut completed = vec![(0_u64, 0_u64); count];
        for index in (0..count).rev() {
            if !active[index] {
                continue;
            }
            if graph.scheduled[index] && !plan.is_summary(index) {
                let (_, actual_finish, _, remaining_duration, actual_duration) = progress[index];
                let duration = actual_duration + remaining_duration;
                let percent = plan
                    .resources
                    .tasks
                    .get(&plan.tasks[index].id)
                    .and_then(|settings| settings.planning.percent_complete)
                    .map(u64::from)
                    .unwrap_or_else(|| {
                        if actual_finish.is_some() {
                            100
                        } else {
                            (actual_duration * 100).checked_div(duration).unwrap_or(0)
                        }
                    });
                let weight = duration.max(1);
                completed[index] = (percent * weight, weight);
            }
            if let Some(parent) = graph.parents[index] {
                let (progress, weight) = completed[index];
                completed[parent].0 += progress;
                completed[parent].1 += weight;
            }
        }
        let (project_done, project_weight) = completed
            .iter()
            .zip(&plan.tasks)
            .take(local_rows)
            .filter(|(_, task)| task.depth == 0)
            .fold(
                (0_u64, 0_u64),
                |(done, weight), (&(completed, duration), _)| (done + completed, weight + duration),
            );
        let critical_slack_limit = WorkDuration::from_minutes(
            u64::from(plan.critical_path.slack_days)
                * u64::from(plan.work_time_units.minutes_per_day),
        );
        let outlines = plan.outline_numbers();
        let mut outline_root = 0;
        let rows = points
            .into_iter()
            .zip(reasons)
            .zip(slack)
            .enumerate()
            .map(|(index, ((point, reason), slack))| {
                let mode = projection.modes[index];
                let summary = projection.summary[index].filter(|_| active[index]);
                let (start, end) = (point.start, point.finish);
                let scheduled = graph.scheduled[index];
                let settings = plan.resources.tasks.get(&plan.tasks[index].id);
                let (
                    actual_start,
                    actual_finish,
                    remaining_start,
                    remaining_duration,
                    actual_duration,
                ) = progress[index];
                let duration = point.duration;
                let (done, weight) = completed[index];
                let percent = done.checked_div(weight).unwrap_or(0) as u8;
                let visible_point = |minute| {
                    scheduled
                        .then(|| resources.calendar.point(minute))
                        .transpose()
                };
                let free_slack = if scheduled && slack.is_some() {
                    Some(WorkDuration::from_minutes(
                        resources.calendar.work_between(
                            start,
                            free[index].start.max(start),
                            settings,
                        )?,
                    ))
                } else {
                    None
                };
                let negative_slack = scheduled
                    && (latest[index].deficit > 0
                        || start > latest[index].start && !plan.is_summary(index));
                if plan.tasks[index].depth == 0 {
                    outline_root = index;
                }
                Ok(Timing {
                    outline_root,
                    task: plan.tasks[index].id,
                    milestone: !plan.is_summary(index)
                        && (scheduled && duration == 0
                            || plan
                                .task_rules
                                .get(&plan.tasks[index].id)
                                .is_some_and(|rules| rules.milestone)),
                    estimated: plan
                        .task_rules
                        .get(&plan.tasks[index].id)
                        .is_some_and(|rules| rules.estimated),
                    outline_number: outlines[index].clone(),
                    active: active[index],
                    scheduled,
                    mode,
                    start: resources.calendar.point(start)?,
                    finish: resources.calendar.point(end)?,
                    duration: WorkDuration::from_minutes(duration),
                    duration_basis: if let Some(summary) = summary {
                        summary.duration.basis
                    } else if plan.is_summary(index) {
                        DurationBasis::Working
                    } else {
                        plan.tasks[index].duration_basis
                    },
                    slack,
                    free_slack,
                    early_start: visible_point(early[index].start)?,
                    early_finish: visible_point(early[index].finish)?,
                    late_start: visible_point(latest[index].start)?,
                    late_finish: visible_point(latest[index].finish)?,
                    negative_slack,
                    critical: negative_slack
                        || slack.is_some_and(|value| value <= critical_slack_limit),
                    dependency_rank: ranks[index]
                        .filter(|_| !plan.is_summary(index) || graph.linked[index]),
                    reason,
                    external_predecessors: Vec::new(),
                    scheduled_late: preferred[index].is_some()
                        && actual_start.is_none()
                        && !settings.is_some_and(|task| task.planning.dates_pinned())
                        && !plan
                            .constraint(plan.tasks[index].id)
                            .is_some_and(|rule| rule.kind.fixed()),
                    resource_delay: resource_delays[index],
                    leveling_delay: leveling_delays[index].0,
                    leveling_offset_minutes: leveling_delays[index].1,
                    leveling_splits: std::mem::take(&mut leveling_splits[index]),
                    manual_start: summary.is_some()
                        || settings
                            .is_some_and(|settings| settings.planning.manual_start.is_some()),
                    manual_finish: summary.is_some()
                        || settings
                            .is_some_and(|settings| settings.planning.manual_finish.is_some()),
                    dependency_conflict: dependency_conflicts[index],
                    constraint: plan.constraint(plan.tasks[index].id),
                    summary_start_limit: summary_limits[index],
                    constraint_conflict: constraint_conflicts[index],
                    deadline: plan.deadline(plan.tasks[index].id),
                    deadline_missed: scheduled
                        && task_deadlines[index].is_some_and(|deadline| end > deadline),
                    actual_start: actual_start
                        .map(|time| resources.calendar.point(time))
                        .transpose()?,
                    actual_finish: actual_finish
                        .map(|time| resources.calendar.point(time))
                        .transpose()?,
                    actual_duration: WorkDuration::from_minutes(actual_duration),
                    remaining_start: remaining_start
                        .map(|time| resources.calendar.point(time))
                        .transpose()?,
                    remaining_duration: WorkDuration::from_minutes(remaining_duration),
                    percent_complete: percent,
                    work_segments: std::mem::take(&mut segments[index]),
                    split_gaps: std::mem::take(&mut split_gaps[index]),
                })
            })
            .collect::<Result<Vec<_>, PlanError>>()?;
        let start = rows
            .iter()
            .take(local_rows)
            .filter(|row| row.scheduled)
            .map(|row| row.start)
            .min();
        let finish = finish
            .map(|point| resources.calendar.point(point))
            .transpose()?;
        procurement.finish(&resources.calendar, &indices, &rows)?;
        let costs = resources.finish(&rows, &graph.parents, start, finish, collect_allocations)?;
        if costs
            .total_cost
            .checked_add(procurement.total_price.cents)
            .is_none()
        {
            return Err(PlanError::Invalid(
                "Project cost exceeds the supported range.".into(),
            ));
        }
        let mut schedule = Self {
            rows,
            start,
            finish,
            project_percent_complete: project_done
                .checked_div(project_weight)
                .map(|percent| percent as u8),
            resources: costs,
            procurement,
            drivers,
            custom_calculations: Default::default(),
        };
        // Fixed manual dates have no scheduling slack even when a delay
        // would be absorbed. Keep that slack for reporting and date checks.
        if let Some(delays) = delay_drivers {
            let drivers = schedule.finish_drivers(plan, local_rows, &delays);
            for row in &mut schedule.rows {
                if row.mode == TaskMode::Manual {
                    row.critical = drivers.contains(&row.task);
                }
            }
        }
        formulas.calculate(plan, &mut schedule, &graph.parents);
        Ok(schedule)
    }
}

fn active_rows(plan: &Plan) -> Vec<bool> {
    let mut inactive_depth = None;
    plan.tasks
        .iter()
        .map(|task| {
            if inactive_depth.is_some_and(|depth| task.depth <= depth) {
                inactive_depth = None;
            }
            if inactive_depth.is_none() && plan.explicitly_inactive(task.id) {
                inactive_depth = Some(task.depth);
            }
            inactive_depth.is_none()
        })
        .collect()
}

fn leveling_priority(plan: &Plan, id: TaskId) -> u16 {
    let settings = plan.resources.tasks.get(&id);
    let eligible = match &plan.resources.leveling.scope {
        LevelScope::All => true,
        LevelScope::Tasks(tasks) => tasks.contains(&id),
        LevelScope::Resources(resources) => settings.is_some_and(|settings| {
            settings
                .work_resources()
                .any(|(resource, _)| resources.contains(&resource))
        }),
    };
    let priority = settings.map_or(500, |settings| {
        if settings.planning.dates_pinned() {
            1000
        } else {
            settings.planning.priority
        }
    });
    let priority = if plan
        .constraint(id)
        .is_some_and(|constraint| constraint.kind.fixed())
    {
        1000
    } else {
        priority
    };
    if !plan.resources.leveled {
        0
    } else if !eligible {
        1000
    } else {
        match plan.resources.leveling.order {
            crate::LevelOrder::Id if priority < 1000 => 0,
            crate::LevelOrder::Standard if priority < 1000 => {
                match plan.constraint(id).map(|rule| rule.kind) {
                    Some(ConstraintKind::StartNoLater | ConstraintKind::FinishNoLater) => 999,
                    _ if plan.deadline(id).is_some() => 998,
                    _ => priority,
                }
            }
            _ => priority,
        }
    }
}

#[derive(Clone, Copy)]
struct PlacedTask {
    start: u64,
    finish: u64,
    duration: u64,
}

fn shift_link(
    calendar: &Timetable<'_>,
    predecessor: PlacedTask,
    at: u64,
    link: Link,
) -> Result<u64, PlanError> {
    let (minutes, elapsed) = resolved_lag(
        predecessor.duration,
        predecessor.finish.saturating_sub(predecessor.start),
        link,
    )?;
    if elapsed {
        let shifted = at.saturating_add_signed(minutes);
        if shifted >= calendar.end {
            return Err(PlanError::DateRange);
        }
        Ok(shifted)
    } else {
        calendar.shift(at, minutes)
    }
}

pub(crate) fn resolved_lag(
    duration: u64,
    elapsed_duration: u64,
    link: Link,
) -> Result<(i64, bool), PlanError> {
    let (basis, elapsed) = match link.lag_kind {
        LagKind::Working => (None, false),
        LagKind::Elapsed => (None, true),
        LagKind::Percent => (Some(duration), false),
        LagKind::ElapsedPercent => (Some(elapsed_duration), true),
    };
    let minutes = if let Some(basis) = basis {
        let minutes = (u128::from(basis) * u128::from(link.lag.unsigned_abs()) + 50) / 100;
        if minutes > u128::from(MAX_WORK_DAYS * MINUTES_PER_DAY) {
            return Err(invalid("Percentage lag exceeds the supported date range"));
        }
        minutes as i64 * link.lag.signum()
    } else {
        link.lag
    };
    Ok((minutes, elapsed))
}

#[derive(Clone, Copy)]
struct LinkBound {
    predecessor: usize,
    declared_target: usize,
    link: Link,
    at: u64,
}

impl LinkBound {
    /// A binding link can still have time to spare before the next shift.
    /// Test one working minute on the source calendar, including link lag.
    fn carries_delay(
        self,
        calendar: &Timetable<'_>,
        points: &[PlacedTask],
        start: u64,
        finish: u64,
    ) -> bool {
        let target = self.target(start, finish);
        if self.link.lag == 0 && self.at == target {
            return true;
        }
        let source = points[self.predecessor];
        let at = if self.link.kind.from_finish() {
            source.finish
        } else {
            source.start
        };
        let settings = calendar
            .plan
            .resources
            .tasks
            .get(&calendar.plan.tasks[self.predecessor].id);
        calendar
            .shift_on(at, 1, settings, None)
            .and_then(|later| shift_link(calendar, source, later, self.link))
            .is_ok_and(|later| later > target)
    }

    fn target(self, start: u64, finish: u64) -> u64 {
        if self.link.kind.to_finish() {
            finish
        } else {
            start
        }
    }
}

fn summary_point(
    calendar: &Timetable<'_>,
    index: usize,
    points: &[PlacedTask],
    edges: &[Edge],
    manual: Option<crate::manual::Resolved>,
) -> Result<PlacedTask, PlanError> {
    if let Some(manual) = manual {
        return Ok(PlacedTask {
            start: calendar.minute(manual.start),
            finish: calendar.minute(manual.finish),
            duration: manual.duration.length.minutes(),
        });
    }
    let mut children = edges
        .iter()
        .filter(|edge| edge.link.is_none())
        .map(|edge| points[edge.from]);
    let first = children
        .next()
        .expect("A scheduled summary has dates or scheduled children");
    let (start, finish) = children.fold((first.start, first.finish), |(start, finish), next| {
        (start.min(next.start), finish.max(next.finish))
    });
    let settings = calendar
        .plan
        .resources
        .tasks
        .get(&calendar.plan.tasks[index].id);
    Ok(PlacedTask {
        start,
        finish,
        duration: calendar.work_between(start, finish, settings)?,
    })
}

#[derive(Clone, Copy)]
struct EarlyOptions<'a> {
    origin: u64,
    scope_start: &'a [Option<u64>],
    optimistic: bool,
}

fn early_points(
    scheduler: &ResourceScheduler<'_>,
    graph: &ScheduleGraph,
    manual: &[Option<crate::manual::Resolved>],
    order: &[usize],
    points: &mut [PlacedTask],
    options: EarlyOptions<'_>,
) -> Result<(), PlanError> {
    for &index in order {
        let edges = &graph.incoming[index];
        points[index] = if scheduler.calendar.plan.is_summary(index) {
            summary_point(&scheduler.calendar, index, points, edges, manual[index])?
        } else {
            let links = link_bounds(&scheduler.calendar, points, edges, options.optimistic)?;
            let (_, natural, _) = forward(
                scheduler,
                index,
                &links,
                options.origin,
                options.scope_start[index],
            )?;
            let natural = restore_forward_leveling(scheduler, index, natural)?;
            PlacedTask {
                start: natural.start,
                finish: natural.finish,
                duration: natural.remaining_duration
                    + scheduler.actual_duration(index, &natural)?,
            }
        };
    }
    Ok(())
}

fn summary_start_limits(
    plan: &Plan,
    graph: &ScheduleGraph,
    modes: &[TaskMode],
) -> Vec<Option<(TaskId, NaiveDateTime)>> {
    let mut inherited = vec![None; plan.tasks.len()];
    let mut limits: Vec<Option<(TaskId, NaiveDateTime)>> = vec![None; plan.tasks.len()];
    for (index, task) in plan.tasks.iter().enumerate() {
        inherited[index] = graph.parents[index]
            .filter(|&parent| modes[parent] != TaskMode::Manual)
            .and_then(|parent| limits[parent]);
        let own = (plan.is_summary(index) && modes[index] == TaskMode::Automatic)
            .then(|| plan.constraint(task.id).map(|rule| (task.id, rule.at)))
            .flatten();
        limits[index] = inherited[index]
            .into_iter()
            .chain(own)
            .max_by_key(|&(_, at)| at);
    }
    inherited
}

fn start_reason(
    calendar: &Timetable<'_>,
    origin: NaiveDate,
    links: &[LinkBound],
    point: PlacedTask,
    scheduled_start: u64,
) -> Result<StartReason, PlanError> {
    let date = calendar.date(scheduled_start)?;
    let skipped = |from| {
        skipped_days(from, date)
            .into_iter()
            .filter(|date| !calendar.plan.project_is_working(*date))
            .collect()
    };
    if links.is_empty() {
        return Ok(StartReason::ProjectStart {
            date: origin,
            skipped: skipped(origin),
        });
    }
    let drivers = driving_links(links, point.start, point.finish);
    let finish = calendar.point(drivers.iter().map(|link| link.at).max().unwrap())?;
    let mut links = Vec::new();
    for driver in drivers {
        let dependency = Dependency {
            predecessor: calendar.plan.tasks[driver.predecessor].id,
            link: driver.link,
        };
        if !links.contains(&dependency) {
            links.push(dependency);
        }
    }
    Ok(StartReason::Predecessors {
        links,
        finish,
        skipped: skipped_nonworking_after(calendar, finish.date, date)?,
    })
}

fn skipped_nonworking_after(
    calendar: &Timetable<'_>,
    from: NaiveDate,
    until: NaiveDate,
) -> Result<Vec<NaiveDate>, PlanError> {
    if until <= from {
        return Ok(Vec::new());
    }
    Ok(skipped_days(next_date(from)?, until)
        .into_iter()
        .filter(|date| !calendar.plan.project_is_working(*date))
        .collect())
}

fn link_bounds(
    calendar: &Timetable<'_>,
    points: &[PlacedTask],
    edges: &[Edge],
    optimistic: bool,
) -> Result<Vec<LinkBound>, PlanError> {
    edges
        .iter()
        .filter_map(|edge| {
            edge.link
                .map(|link| (edge.from, edge.declared_target, link))
        })
        .map(|(predecessor, declared_target, link)| {
            let placed = points[predecessor];
            let source = if link.kind.from_finish() {
                placed.finish
            } else {
                placed.start
            };
            let at = if optimistic
                && lag_varies(calendar.plan, predecessor, link)
                && could_move_late(calendar.plan, predecessor)
            {
                // An early forecast can have a longer lag, or a shorter lead, than a
                // later forecast. Use a lower bound here and verify the real link later.
                if link.lag > 0 { source } else { 0 }
            } else {
                shift_link(calendar, placed, source, link)?
            };
            Ok(LinkBound {
                predecessor,
                declared_target,
                link,
                at,
            })
        })
        .collect()
}

fn driving_links(links: &[LinkBound], start: u64, finish: u64) -> Vec<LinkBound> {
    let margin = |link: &LinkBound| link.target(start, finish) as i64 - link.at as i64;
    let least = links.iter().map(margin).min().unwrap_or_default();
    links
        .iter()
        .copied()
        .filter(|link| margin(link) <= least.max(0))
        .collect()
}

#[derive(Clone, Copy, Default)]
struct Binding {
    start: Option<u64>,
    finish: Option<u64>,
}

fn forward(
    scheduler: &ResourceScheduler<'_>,
    index: usize,
    links: &[LinkBound],
    origin: u64,
    preferred: Option<u64>,
) -> Result<(u64, Placement, Binding), PlanError> {
    let calendar = &scheduler.calendar;
    let plan = calendar.plan;
    let id = plan.tasks[index].id;
    let constraint = plan
        .constraint(id)
        .map(|rule| (rule.kind, calendar.minute(rule.at)));
    // Existing zero-lag FS chains can follow posted work that predates the project start.
    let zero_lag_finish_to_start =
        !links.is_empty() && links.iter().all(|link| link.link == Link::default());
    let origin = if !plan.tasks[index].duration_basis.is_working()
        && plan.manual_schedule(id).is_none()
        && plan.finish_anchor.is_none()
        && origin == calendar.project_start()
    {
        calendar.next_range(origin, None, None)?.start
    } else {
        origin
    };
    let mut start = if zero_lag_finish_to_start { 0 } else { origin };
    start = start.max(preferred.unwrap_or_default());
    let mut finish = 0;
    for link in links {
        let edge = if link.link.kind.to_finish() {
            &mut finish
        } else {
            &mut start
        };
        *edge = (*edge).max(link.at);
    }
    match constraint {
        Some((ConstraintKind::StartNoEarlier, at)) => start = start.max(at),
        Some((ConstraintKind::FinishNoEarlier, at)) => finish = finish.max(at),
        Some((ConstraintKind::MustFinish, at)) => {
            let settings = plan.resources.tasks.get(&id);
            if !settings.is_some_and(|task| task.planning.dates_pinned()) {
                let earliest = scheduler.natural(index, origin)?;
                if earliest.actual_finish.is_none() && earliest.finish <= at {
                    let bound = last_matching(origin, at, |time| {
                        scheduler
                            .natural(index, time)
                            .is_ok_and(|row| row.finish <= at)
                    });
                    let mut placement = scheduler.natural(index, bound)?;
                    if plan.tasks[index].duration.is_zero() && placement.actual_start.is_none() {
                        placement.start = at;
                    }
                    placement.finish = at;
                    return Ok((bound, placement, Binding::default()));
                }
            }
        }
        _ => {}
    }
    let earliest = scheduler.natural(index, start)?;
    if earliest.finish >= finish
        || earliest.actual_finish.is_some()
        || constraint.is_some_and(|(kind, _)| kind == ConstraintKind::MustStart)
        || plan
            .resources
            .tasks
            .get(&id)
            .is_some_and(|task| task.planning.dates_pinned())
    {
        let binding = Binding {
            start: Some(start),
            finish: (earliest.finish == finish).then_some(finish),
        };
        return Ok((start, earliest, binding));
    }
    // A finish link delays placement just enough to satisfy its finish, including shifts and splits.
    let bound = last_matching(start, finish, |time| {
        scheduler
            .natural(index, time)
            .is_ok_and(|row| row.finish < finish)
    });
    let at = (bound + 1).min(finish);
    Ok((
        at,
        scheduler.natural(index, at)?,
        Binding {
            start: None,
            finish: Some(finish),
        },
    ))
}

fn task_deadlines(plan: &Plan, calendar: &Timetable<'_>) -> Vec<Option<u64>> {
    let mut parents = Vec::<Option<u64>>::new();
    plan.tasks
        .iter()
        .map(|task| {
            parents.truncate(task.depth);
            let parent = parents.last().copied().flatten();
            let own = plan.deadline(task.id).map(|time| calendar.minute(time));
            let deadline = match (parent, own) {
                (Some(parent), Some(own)) => Some(parent.min(own)),
                (parent, own) => parent.or(own),
            };
            parents.push(deadline);
            deadline
        })
        .collect()
}

fn has_recorded_resource_leveling(plan: &Plan, id: TaskId) -> bool {
    plan.resources.tasks.get(&id).is_some_and(|settings| {
        !settings.planning.leveling_splits.is_empty() || settings.planning.has_assignment_leveling()
    })
}

fn restore_forward_leveling(
    scheduler: &ResourceScheduler<'_>,
    index: usize,
    mut natural: Placement,
) -> Result<Placement, PlanError> {
    let plan = scheduler.calendar.plan;
    let id = plan.tasks[index].id;
    let delay = plan.leveling_delay_minutes(id);
    if plan.finish_anchor.is_some() || plan.constraint(id).is_some_and(|rule| rule.kind.fixed()) {
        return Ok(natural);
    }
    let settings = plan.resources.tasks.get(&id);
    let delay = if delay > 0
        && natural.actual_start.is_none()
        && natural.actual_finish.is_none()
        && !settings.is_some_and(|settings| settings.planning.dates_pinned())
    {
        delay as u64
    } else {
        0
    };
    if settings.is_some_and(|settings| !settings.planning.leveling_splits.is_empty()) {
        let start = natural.remaining_start.unwrap_or(natural.start);
        natural = scheduler.restore_group_splits_forward(index, start + delay)?;
    } else if delay > 0 {
        natural = scheduler.natural(index, natural.start + delay)?;
    }
    scheduler.restore_assignment_delays_forward(index, natural)
}

#[derive(Clone, Copy)]
struct LatePlacement {
    start: u64,
    finish: u64,
    deficit: u64,
}

#[derive(Default)]
struct LateOptions<'a> {
    finish: u64,
    deadlines: Option<&'a [Option<u64>]>,
    network_finishes: Option<&'a [u64]>,
    movable: Option<&'a [bool]>,
    fixed_successors: Option<&'a [LatePlacement]>,
}

struct BackwardAllocation {
    bound: u64,
    natural: Placement,
    placement: Placement,
    leveled: bool,
}

fn placed_task(
    scheduler: &ResourceScheduler<'_>,
    index: usize,
    placement: &Placement,
) -> Result<PlacedTask, PlanError> {
    Ok(PlacedTask {
        start: placement.start,
        finish: placement.finish,
        duration: placement.remaining_duration + scheduler.actual_duration(index, placement)?,
    })
}

#[allow(clippy::too_many_arguments)]
fn backward_level(
    calendar: Timetable<'_>,
    graph: &ScheduleGraph,
    order: &[usize],
    priorities: &[u16],
    projection: &crate::manual::Projection<'_>,
    finish: u64,
    origin: u64,
    preferred: &[Option<u64>],
    scope_start: &[Option<u64>],
    pooled: &BTreeMap<TaskId, PooledLeveling>,
) -> Result<Vec<Option<BackwardAllocation>>, PlanError> {
    let plan = calendar.plan;
    let recurring = crate::recurrence::early_occurrences(plan);
    let mut scheduler = ResourceScheduler::new(calendar);
    let count = plan.tasks.len();
    let empty = PlacedTask {
        start: origin,
        finish: origin,
        duration: 0,
    };
    let mut baseline = vec![empty; count];
    let mut natural = vec![None; count];
    let mut fixed = vec![false; count];
    let mut workers = Vec::new();
    for &index in order {
        let predecessors = &graph.incoming[index];
        if plan.is_summary(index) {
            baseline[index] = summary_point(
                &calendar,
                index,
                &baseline,
                predecessors,
                projection.summary[index],
            )?;
            fixed[index] = projection.summary[index].is_some();
            continue;
        }
        let task = plan.tasks[index].id;
        let links = link_bounds(&calendar, &baseline, predecessors, false)?;
        let (bound, row, _) = forward(
            &scheduler,
            index,
            &links,
            origin,
            preferred[index].max(scope_start[index]),
        )?;
        baseline[index] = placed_task(&scheduler, index, &row)?;
        fixed[index] = row.actual_start.is_some()
            || plan.resources.leveled && !scheduler.in_level_range(&row)
            || projection.modes[index] != TaskMode::Automatic
            || plan.constraint(task).is_some_and(|rule| rule.kind.fixed())
            || plan.placement(task) == SchedulePlacement::AsSoonAsPossible
            || recurring.contains(&task)
            || plan.resources.tasks.get(&task).is_some_and(|task| {
                (plan.resources.leveled && task.planning.priority == 1000)
                    || task.planning.dates_pinned()
            });
        workers.push(index);
        natural[index] = Some((bound, row));
    }
    scheduler.reserve_actuals(&workers)?;
    for &index in &workers {
        if fixed[index] {
            scheduler.reserve_remaining(plan.tasks[index].id, &natural[index].as_ref().unwrap().1);
        }
    }

    // The forward pass finds the earliest placements allowed by fixed bookings and links.
    // With slack-only leveling, it runs from the start of the unleveled schedule.
    let earliest_origin = if plan.resources.leveled && plan.resources.leveling.within_slack {
        order
            .iter()
            .map(|&index| baseline[index].start)
            .min()
            .unwrap_or(origin)
    } else {
        0
    };
    let mut earliest = vec![empty; count];
    let mut priorities = priorities.to_vec();
    for &index in order {
        earliest[index] = if fixed[index] {
            priorities[index] = 1000;
            baseline[index]
        } else if plan.is_summary(index) {
            summary_point(
                &calendar,
                index,
                &earliest,
                &graph.incoming[index],
                projection.summary[index],
            )?
        } else {
            let links = link_bounds(&calendar, &earliest, &graph.incoming[index], true)?;
            let (_, row, _) = forward(
                &scheduler,
                index,
                &links,
                earliest_origin,
                scope_start[index],
            )?;
            placed_task(&scheduler, index, &row)?
        };
        for edge in &graph.outgoing[index] {
            priorities[edge.to] = priorities[edge.to].max(priorities[index]);
        }
    }

    let mut allocation: Vec<Option<BackwardAllocation>> =
        std::iter::repeat_with(|| None).take(count).collect();
    let mut latest = vec![
        LatePlacement {
            start: finish,
            finish,
            deficit: 0
        };
        count
    ];
    let options = LateOptions {
        finish,
        ..LateOptions::default()
    };
    for index in graph.backward_order(plan, &priorities) {
        let source = baseline[index];
        let limits = late_limits(&calendar, index, &baseline, graph, &latest, &options);
        if plan.is_summary(index) {
            latest[index] = if fixed[index] {
                LatePlacement {
                    start: source.start,
                    finish: source.finish,
                    deficit: 0,
                }
            } else {
                LatePlacement {
                    start: limits.start.min(limits.finish),
                    finish: limits.finish,
                    deficit: 0,
                }
            };
            continue;
        }
        let (mut bound, mut reference) = natural[index].take().unwrap();
        let mut leveled = false;
        let placement = if fixed[index] {
            reference.clone()
        } else {
            let bounds = PlacementBounds {
                earliest_start: earliest[index].start,
                earliest_finish: earliest[index].finish,
                latest_start: limits.start.min(source.start),
                latest_finish: limits.finish.min(source.finish),
            };
            if let Some((start, row)) = scheduler.latest(index, bounds, &limits.links)? {
                bound = start;
                reference = row;
            }
            let id = plan.tasks[index].id;
            let delay = plan.leveling_delay_minutes(id);
            let settings = plan.resources.tasks.get(&id);
            let recorded_assignments =
                settings.is_some_and(|settings| settings.planning.has_assignment_leveling());
            let recorded_group =
                settings.is_some_and(|settings| !settings.planning.leveling_splits.is_empty());
            let shifted = if delay < 0 || recorded_group {
                let latest_finish = reference.finish.saturating_add_signed(delay);
                let delayed_bounds = PlacementBounds {
                    latest_finish,
                    ..bounds
                };
                scheduler.restore_group_splits_backward(index, delayed_bounds, &limits.links)?
            } else if !recorded_assignments
                && plan.resources.leveled
                && limits.links.accepts(&calendar, &reference)
            {
                scheduler.level_backward(index, &reference, bounds, &limits.links)?
            } else {
                None
            };
            let adjusted = if recorded_assignments {
                let base = shifted.as_ref().unwrap_or(&reference).clone();
                scheduler
                    .restore_assignment_delays_backward(index, base, bounds, &limits.links)?
                    .or(shifted)
            } else {
                shifted
            };
            let mut placed = adjusted.unwrap_or_else(|| reference.clone());
            if let Some(request) = pooled.get(&id) {
                let trial = request.scheduler(calendar, index)?;
                let mut trial_bounds = PlacementBounds {
                    latest_start: bounds.latest_start.min(placed.start),
                    latest_finish: bounds.latest_finish.min(placed.finish),
                    ..bounds
                };
                if let Some(earliest) = request.limit {
                    trial_bounds.earliest_start =
                        trial_bounds.earliest_start.max(calendar.minute(earliest));
                }
                if trial_bounds.earliest_start <= trial_bounds.latest_start
                    && limits.links.accepts(&calendar, &placed)
                    && let Some(candidate) =
                        trial.level_backward(index, &placed, trial_bounds, &limits.links)?
                {
                    placed = candidate;
                }
            }
            leveled = placed != reference;
            placed
        };
        if !fixed[index] {
            scheduler.reserve_remaining(plan.tasks[index].id, &placement);
        }
        latest[index] = LatePlacement {
            start: placement.start,
            finish: placement.finish,
            deficit: 0,
        };
        allocation[index] = Some(BackwardAllocation {
            bound,
            natural: reference,
            placement,
            leveled,
        });
    }
    Ok(allocation)
}

fn network_finishes(order: &[usize], points: &[PlacedTask], graph: &ScheduleGraph) -> Vec<u64> {
    let mut connected_rollup = vec![false; points.len()];
    for row in 0..points.len() {
        connected_rollup[row] =
            graph.linked[row] || graph.parents[row].is_some_and(|parent| connected_rollup[parent]);
    }
    let mut visited = vec![false; points.len()];
    let mut finishes = vec![0; points.len()];
    let mut pending = Vec::new();
    let mut network = Vec::new();
    for &first in order {
        if std::mem::replace(&mut visited[first], true) {
            continue;
        }
        pending.push(first);
        let mut finish = 0;
        while let Some(row) = pending.pop() {
            network.push(row);
            finish = finish.max(points[row].finish);
            for edge in graph.incoming[row]
                .iter()
                .chain(&graph.outgoing[row])
                .filter(|edge| edge.link.is_some() || connected_rollup[edge.to])
            {
                let neighbor = if edge.from == row { edge.to } else { edge.from };
                if !std::mem::replace(&mut visited[neighbor], true) {
                    pending.push(neighbor);
                }
            }
        }
        for row in network.drain(..) {
            finishes[row] = finish;
        }
    }
    finishes
}

#[derive(Clone, Copy)]
struct LagTarget {
    link: Link,
    date: u64,
}

#[derive(Default)]
pub(crate) struct LateLinks(Vec<LagTarget>);

impl LateLinks {
    pub fn varies(&self) -> bool {
        !self.0.is_empty()
    }

    pub fn accepts(&self, calendar: &Timetable<'_>, row: &Placement) -> bool {
        self.accepts_point(
            calendar,
            PlacedTask {
                start: row.start,
                finish: row.finish,
                duration: row.remaining_duration,
            },
        )
    }

    fn accepts_point(&self, calendar: &Timetable<'_>, point: PlacedTask) -> bool {
        self.0.iter().all(|target| {
            let at = if target.link.kind.from_finish() {
                point.finish
            } else {
                point.start
            };
            shift_link(calendar, point, at, target.link).is_ok_and(|date| date <= target.date)
        })
    }

    /// Bound the earliest linked date across an interval of otherwise admissible starts.
    pub fn may_fit(
        &self,
        calendar: &Timetable<'_>,
        first: &Placement,
        last: &Placement,
        working_duration: std::ops::RangeInclusive<u64>,
    ) -> bool {
        self.0.iter().all(|target| {
            let link = target.link;
            if link.lag_kind == LagKind::ElapsedPercent {
                // In the elapsed case the linked date is a weighted sum of the two edges.
                // Either weight can be negative. Use the corresponding upper edge for it.
                let start_weight = i128::from(if link.kind.from_finish() { 0 } else { 100 })
                    - i128::from(link.lag);
                let finish_weight = 100 - start_weight;
                let start = i128::from(if start_weight < 0 {
                    last.start
                } else {
                    first.start
                });
                let finish = i128::from(if finish_weight < 0 {
                    last.finish
                } else {
                    first.finish
                });
                let earliest = (start_weight * start + finish_weight * finish - 50).div_euclid(100);
                return earliest <= i128::from(target.date);
            }
            let at = if link.kind.from_finish() {
                first.finish
            } else {
                first.start
            };
            let duration = if link.lag < 0 {
                *working_duration.end()
            } else {
                *working_duration.start()
            };
            let point = PlacedTask {
                start: first.start,
                finish: first.finish,
                duration,
            };
            // An overlarge negative lead used as a bound cannot rule out the other placements.
            shift_link(calendar, point, at, link).map_or(link.lag < 0, |date| date <= target.date)
        })
    }
}

struct LateLimits {
    start: u64,
    finish: u64,
    horizon: u64,
    links: LateLinks,
}

impl LateLimits {
    fn apply_link(&mut self, calendar: &Timetable<'_>, placed: PlacedTask, target: LagTarget) {
        let limit = if target.link.lag == 0 {
            target.date
        } else {
            last_matching(0, self.horizon, |time| {
                shift_link(calendar, placed, time, target.link)
                    .is_ok_and(|date| date <= target.date)
            })
        };
        let edge = if target.link.kind.from_finish() {
            &mut self.finish
        } else {
            &mut self.start
        };
        *edge = (*edge).min(limit);
    }

    fn at_reference(mut self, calendar: &Timetable<'_>, placed: PlacedTask) -> Self {
        for target in std::mem::take(&mut self.links.0) {
            self.apply_link(calendar, placed, target);
        }
        self
    }

    fn fits_dates(&self, row: &Placement) -> bool {
        row.start <= self.start && row.finish <= self.finish
    }
}

fn lag_varies(plan: &Plan, index: usize, link: Link) -> bool {
    !plan.is_summary(index)
        && link.lag != 0
        && match link.lag_kind {
            LagKind::ElapsedPercent => true,
            LagKind::Percent => {
                plan.resources
                    .tasks
                    .get(&plan.tasks[index].id)
                    .is_some_and(|settings| {
                        settings.task_type != crate::TaskType::FixedDuration
                            && settings.work_resources().next().is_some()
                    })
            }
            _ => false,
        }
}

fn could_move_late(plan: &Plan, index: usize) -> bool {
    let id = plan.tasks[index].id;
    plan.placement(id) != SchedulePlacement::AsSoonAsPossible
        && plan.manual_schedule(id).is_none()
        && !plan
            .constraint(id)
            .is_some_and(|constraint| constraint.kind.fixed())
        && !plan.resources.tasks.get(&id).is_some_and(|task| {
            task.planning.dates_pinned()
                || task.planning.actual_start.is_some()
                || task.planning.actual_finish.is_some()
                || task
                    .planning
                    .assignments
                    .values()
                    .any(|row| row.actual_start.is_some() || !row.actual.is_empty())
        })
}

fn late_limits(
    calendar: &Timetable<'_>,
    index: usize,
    points: &[PlacedTask],
    graph: &ScheduleGraph,
    latest: &[LatePlacement],
    options: &LateOptions<'_>,
) -> LateLimits {
    let finish = options.network_finishes.map_or(options.finish, |finishes| {
        finishes[index].min(options.finish)
    });
    let placed = points[index];
    let id = calendar.plan.tasks[index].id;
    let mut limits = LateLimits {
        start: finish,
        finish: options
            .deadlines
            .and_then(|deadlines| deadlines[index])
            .map_or(finish, |time| time.min(finish)),
        horizon: finish,
        links: LateLinks::default(),
    };
    if let Some(rule) = calendar.plan.constraint(id) {
        let at = calendar.minute(rule.at);
        match rule.kind {
            ConstraintKind::MustStart | ConstraintKind::StartNoLater => {
                limits.start = limits.start.min(at);
            }
            ConstraintKind::MustFinish | ConstraintKind::FinishNoLater => {
                limits.finish = limits.finish.min(at);
            }
            _ => {}
        }
    }
    for edge in &graph.outgoing[index] {
        let next = if options.fixed_successors.is_some() {
            LatePlacement {
                start: points[edge.to].start,
                finish: points[edge.to].finish,
                deficit: 0,
            }
        } else {
            latest[edge.to]
        };
        let Some(link) = edge.link else {
            limits.finish = limits.finish.min(next.finish);
            if placed.start == points[edge.to].start {
                limits.start = limits.start.min(next.start);
            }
            continue;
        };
        let date = if link.kind.to_finish() {
            next.finish
        } else {
            next.start
        };
        let target = LagTarget { link, date };
        if lag_varies(calendar.plan, index, link) {
            limits.links.0.push(target);
            // Positive lags also impose a date bound even when their length changes.
            if link.lag > 0 {
                let edge = if link.kind.from_finish() {
                    &mut limits.finish
                } else {
                    &mut limits.start
                };
                *edge = (*edge).min(date);
            }
        } else {
            limits.apply_link(calendar, placed, target);
        }
    }
    limits
}

fn latest_times(
    scheduler: &ResourceScheduler<'_>,
    points: &[PlacedTask],
    order: &[usize],
    graph: &ScheduleGraph,
    options: LateOptions<'_>,
) -> Result<Vec<LatePlacement>, PlanError> {
    let calendar = &scheduler.calendar;
    let plan = calendar.plan;
    let mut latest = vec![
        LatePlacement {
            start: options.finish,
            finish: options.finish,
            deficit: 0
        };
        points.len()
    ];
    for &index in order.iter().rev() {
        if let Some(total_slack) = options.fixed_successors
            && graph.outgoing[index].is_empty()
        {
            latest[index] = total_slack[index];
            continue;
        }
        let placed = points[index];
        let (start, scheduled_finish) = (placed.start, placed.finish);
        let id = plan.tasks[index].id;
        let settings = plan.resources.tasks.get(&id);
        let constraint = plan.constraint(id);
        let limits = late_limits(calendar, index, points, graph, &latest, &options);

        if plan.is_summary(index) {
            let fixed = plan.manual_schedule(id).is_some();
            let deficit = if options.movable.is_none()
                && (start > limits.start || scheduled_finish > limits.finish)
            {
                calendar
                    .work_between(limits.start.min(start), start, None)?
                    .max(calendar.work_between(
                        limits.finish.min(scheduled_finish),
                        scheduled_finish,
                        None,
                    )?)
                    .max(1)
            } else {
                0
            };
            latest[index] = if fixed {
                LatePlacement {
                    start,
                    finish: scheduled_finish,
                    deficit,
                }
            } else {
                LatePlacement {
                    start: limits.start.min(limits.finish),
                    finish: limits.finish,
                    deficit,
                }
            };
            continue;
        }

        let at_start = scheduler.natural(index, start)?;
        let fixed = at_start.actual_start.is_some()
            || settings.is_some_and(|task| task.planning.dates_pinned())
            || constraint.is_some_and(|rule| rule.kind.fixed());
        let start_fits_dates = limits.fits_dates(&at_start);
        if options
            .movable
            .is_some_and(|movable| fixed || !movable[index] || !start_fits_dates)
        {
            latest[index] = LatePlacement {
                start,
                finish: scheduled_finish,
                deficit: 0,
            };
            continue;
        }
        let search_start = if !fixed
            && start_fits_dates
            && (options.movable.is_some() || limits.links.accepts_point(calendar, placed))
        {
            start
        } else {
            0
        };
        if !fixed
            && let Some((_, row)) = scheduler.latest(
                index,
                PlacementBounds {
                    earliest_start: search_start,
                    earliest_finish: 0,
                    latest_start: limits.start,
                    latest_finish: limits.finish,
                },
                &limits.links,
            )?
        {
            latest[index] = LatePlacement {
                start: row.start,
                finish: row.finish,
                deficit: 0,
            };
            continue;
        }
        let reference = if fixed {
            placed
        } else {
            let first = scheduler.natural(index, search_start)?;
            placed_task(scheduler, index, &first)?
        };
        let limits = limits.at_reference(calendar, reference);
        let start_deficit = reference.start.saturating_sub(limits.start);
        let end_deficit = reference.finish.saturating_sub(limits.finish);
        let elapsed = start_deficit.max(end_deficit);
        let deficit = calendar
            .work_between(limits.start.min(reference.start), reference.start, settings)?
            .max(calendar.work_between(
                limits.finish.min(reference.finish),
                reference.finish,
                settings,
            )?)
            .max(u64::from(elapsed > 0));
        latest[index] = LatePlacement {
            start: reference.start.saturating_sub(elapsed),
            finish: reference.finish.saturating_sub(elapsed),
            deficit,
        };
    }
    Ok(latest)
}

/// Last minute satisfying a monotone predicate. The caller supplies a feasible lower bound.
pub(crate) fn last_matching(
    mut low: u64,
    mut high: u64,
    mut matches: impl FnMut(u64) -> bool,
) -> u64 {
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        if matches(mid) {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    low
}
