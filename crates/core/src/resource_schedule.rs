use crate::{
    Accrual, AssignmentAmount, AssignmentProgress, AssignmentTiming, BaselineCostSpan,
    BaselineWindow, DailyUsage, FULL_UNITS, LevelOptions, MATERIAL_UNIT, MINUTES_PER_DAY,
    MINUTES_PER_HOUR, Overallocation, PlanError, RATE_PRECISION, RateTable, Rates, Resource,
    ResourceId, ResourceSchedule, Task, TaskId, TaskPlanning, TaskResources, TaskSplit, TaskType,
    WorkDuration, planning::MINUTES_PER_CALENDAR_DAY as DAY, timetable::Timetable,
};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::{Bound, Range},
};

mod actual_cost;
mod backward;
mod effort;
mod periods;
pub(crate) use backward::PlacementBounds;
use effort::Band;

#[derive(Clone, Debug, Eq, PartialEq)]
struct Span {
    range: Range<u64>,
    units: u64,
}

#[derive(Clone)]
pub(crate) struct CapacityBooking {
    pub resource: ResourceId,
    pub start: NaiveDateTime,
    pub finish: NaiveDateTime,
    pub units: u64,
}

#[derive(Clone)]
pub(crate) struct PooledLeveling {
    pub options: LevelOptions,
    pub bookings: Vec<CapacityBooking>,
    pub limit: Option<NaiveDateTime>,
}

impl PooledLeveling {
    pub fn scheduler<'a>(
        &'a self,
        calendar: Timetable<'a>,
        index: usize,
    ) -> Result<ResourceScheduler<'a>, PlanError> {
        let mut scheduler = ResourceScheduler::new(calendar);
        scheduler.level_options = Some(&self.options);
        let first = calendar.point(0)?.datetime();
        for booking in &self.bookings {
            if booking.finish > first {
                scheduler.reserve_load(
                    booking.resource,
                    &Span {
                        range: calendar.minute(booking.start.max(first))
                            ..calendar.minute(booking.finish),
                        units: booking.units,
                    },
                );
            }
        }
        scheduler.reserve_actuals(&[index])?;
        Ok(scheduler)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Forecast {
    id: ResourceId,
    units: u64,
    spans: Vec<Span>,
    regular: Option<u64>,
    manual: Vec<crate::PlannedWorkPeriod>,
    overtime: u64,
    leveling_delay: Option<i64>,
    capacity_pauses: Vec<Range<u64>>,
}

struct ActualBounds {
    start: Option<u64>,
    finish: Option<u64>,
    last_posted: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Placement {
    pub start: u64,
    pub finish: u64,
    pub actual_start: Option<u64>,
    pub actual_finish: Option<u64>,
    pub remaining_start: Option<u64>,
    pub remaining_duration: u64,
    capacity_pauses: Vec<Range<u64>>,
    assignments: Vec<Forecast>,
}

impl Placement {
    pub fn has_assignment_leveling(&self) -> bool {
        self.assignments
            .iter()
            .any(|row| row.leveling_delay.is_some() || !row.capacity_pauses.is_empty())
    }

    fn refresh_assignments(
        &mut self,
        settings: &TaskResources,
        from_finish: bool,
        calendar: &Timetable<'_>,
    ) -> Result<(), PlanError> {
        let work = union_ranges(
            self.assignments
                .iter()
                .flat_map(|row| row.spans.iter().map(|span| span.range.clone()))
                .collect(),
        );
        let Some((first, last)) = work.first().zip(work.last()) else {
            return Ok(());
        };
        let fixed = settings.task_type == TaskType::FixedDuration;
        let has_start_delay = settings
            .planning
            .assignments
            .values()
            .any(|row| row.start_delay_minutes != 0);
        let start = if fixed && !from_finish || has_start_delay {
            self.remaining_start.unwrap_or(first.start).min(first.start)
        } else {
            first.start
        };
        self.start = self.actual_start.unwrap_or(start);
        self.remaining_start = Some(start);
        self.finish = if fixed || !from_finish {
            self.finish.max(last.end)
        } else {
            last.end
        };
        if !fixed {
            let leading_work = calendar.work_between(start, first.start, Some(settings))?;
            self.remaining_duration = leading_work
                + work
                    .iter()
                    .map(|range| range.end - range.start)
                    .sum::<u64>();
        }
        Ok(())
    }
}

pub(crate) struct ResourceScheduler<'a> {
    pub calendar: Timetable<'a>,
    loads: BTreeMap<ResourceId, BTreeMap<u64, u64>>,
    events: BTreeMap<ResourceId, BTreeMap<u64, Vec<(TaskId, i64)>>>,
    result: ResourceSchedule,
    level_options: Option<&'a LevelOptions>,
}

impl<'a> ResourceScheduler<'a> {
    pub fn new(calendar: Timetable<'a>) -> Self {
        Self {
            calendar,
            loads: BTreeMap::new(),
            events: BTreeMap::new(),
            result: ResourceSchedule::default(),
            level_options: None,
        }
    }

    fn level_options(&self) -> &LevelOptions {
        self.level_options
            .unwrap_or(&self.calendar.plan.resources.leveling)
    }

    fn level_segments(&self) -> bool {
        let options = self.level_options();
        (self.level_options.is_some() || self.calendar.plan.resources.leveled)
            && (options.split || options.independent)
    }

    fn actual_bounds(&self, settings: &TaskResources) -> Result<ActualBounds, PlanError> {
        let mut first = None::<u64>;
        let mut last = None::<u64>;
        for (&id, row) in &settings.planning.assignments {
            let resource = &self.calendar.plan.resources.pool[&id];
            let start_input = row.actual_start.map(|at| self.calendar.minute(at));
            let end_input = row
                .actual_finish
                .or(row.actual_stop)
                .map(|at| self.calendar.minute(at));
            let mut row_start = None::<u64>;
            let mut row_end = None::<u64>;
            for (date, hour, work) in row.actual_periods() {
                if work.regular.is_zero() && work.overtime.is_zero() {
                    continue;
                }
                let day = self.calendar.minute(date.and_time(NaiveTime::MIN));
                let ranges = self.posted_ranges(day, hour, settings, resource)?;
                let start = ranges.first().map_or_else(
                    || hour.map_or(day + 8 * 60, |at| self.calendar.minute(at)),
                    |range| range.start,
                );
                let end = ranges.last().map_or_else(
                    || hour.map_or(day + 17 * 60, |at| self.calendar.minute(at) + 60),
                    |range| range.end,
                );
                row_start = Some(row_start.map_or(start, |previous| previous.min(start)));
                row_end = Some(row_end.map_or(end, |previous| previous.max(end)));
            }
            if let Some(start) = start_input.or(row_start) {
                first = Some(first.map_or(start, |previous| previous.min(start)));
            }
            if let Some(end) = end_input.or(row_end) {
                last = Some(last.map_or(end, |previous| previous.max(end)));
            }
        }
        Ok(ActualBounds {
            start: settings
                .planning
                .actual_start
                .map(|time| self.calendar.minute(time))
                .or(first),
            finish: settings
                .planning
                .actual_finish
                .map(|time| self.calendar.minute(time)),
            last_posted: last,
        })
    }

    fn posted_ranges(
        &self,
        day: u64,
        hour: Option<NaiveDateTime>,
        settings: &TaskResources,
        resource: &Resource,
    ) -> Result<Vec<Range<u64>>, PlanError> {
        let ranges = self.calendar.ranges(day, Some(settings), Some(resource))?;
        let Some(hour) = hour else { return Ok(ranges) };
        let start = self.calendar.minute(hour);
        Ok(ranges
            .into_iter()
            .filter_map(|range| {
                let from = range.start.max(start);
                let through = range.end.min(start + 60);
                (from < through).then_some(from..through)
            })
            .collect())
    }

    pub fn natural(&self, index: usize, bound: u64) -> Result<Placement, PlanError> {
        self.forecast(index, bound, false, &[])
    }

    pub fn restore_group_splits_forward(
        &self,
        index: usize,
        bound: u64,
    ) -> Result<Placement, PlanError> {
        let pauses = self.recorded_group_pauses(index);
        let mut placement = self.forecast(index, bound, false, &pauses)?;
        placement.capacity_pauses = pauses;
        Ok(placement)
    }

    pub fn restore_assignment_delays_forward(
        &self,
        index: usize,
        mut placed: Placement,
    ) -> Result<Placement, PlanError> {
        let plan = self.calendar.plan;
        let task = plan.tasks[index].id;
        let Some(settings) = plan.resources.tasks.get(&task).filter(|settings| {
            !settings.planning.dates_pinned() && settings.planning.has_assignment_leveling()
        }) else {
            return Ok(placed);
        };
        let mut group = self.task_breaks(Some(settings));
        group.extend(placed.capacity_pauses.iter().cloned());
        for row in &mut placed.assignments {
            let Some(detail) = settings.planning.assignments.get(&row.id).filter(|detail| {
                detail.leveling_delay_minutes > 0 || !detail.leveling_splits.is_empty()
            }) else {
                continue;
            };
            if let Some(first) = row.spans.first() {
                let worker = &plan.resources.pool[&row.id];
                let delay = detail.leveling_delay_minutes;
                let from = self.calendar.shift_on(
                    first.range.start,
                    delay,
                    Some(settings),
                    Some(worker),
                )?;
                let mut pauses = group.clone();
                pauses.extend(self.pauses_from_splits(&detail.splits));
                let individual = self.pauses_from_splits(&detail.leveling_splits);
                pauses.extend(individual.iter().cloned());
                row.spans = self.collect_assignment(
                    settings,
                    task,
                    row.id,
                    from,
                    &effort::from_spans(&row.spans),
                    false,
                    &union_ranges(pauses),
                    &mut Vec::new(),
                )?;
                row.leveling_delay = Some(delay);
                row.capacity_pauses = individual;
            }
        }
        if placed.has_assignment_leveling() {
            placed.refresh_assignments(settings, false, &self.calendar)?;
        }
        Ok(placed)
    }

    fn selected(&self, task: TaskId, resource: ResourceId) -> bool {
        self.level_options().scope.includes(task, resource) && self.count_booking(task, resource)
    }

    fn count_booking(&self, task: TaskId, resource: ResourceId) -> bool {
        self.level_options().include_proposed
            || !self
                .calendar
                .plan
                .resources
                .tasks
                .get(&task)
                .and_then(|settings| settings.planning.assignments.get(&resource))
                .is_some_and(|assignment| assignment.proposed)
    }

    fn allows_leveling_splits(&self, task: TaskId) -> bool {
        self.level_options().split
            && !self
                .calendar
                .plan
                .task_rules
                .get(&task)
                .is_some_and(|rules| rules.prevent_leveling_split)
    }

    pub fn level(
        &self,
        index: usize,
        bound: u64,
        natural: Placement,
        deadline: Option<u64>,
    ) -> Result<Placement, PlanError> {
        let plan = self.calendar.plan;
        let task = &plan.tasks[index];
        let Some(settings) = plan.resources.tasks.get(&task.id) else {
            return Ok(natural);
        };
        if settings.planning.priority == 1000
            || settings.planning.dates_pinned()
            || !natural
                .assignments
                .iter()
                .any(|row| self.selected(task.id, row.id))
        {
            return Ok(natural);
        }
        let options = self.level_options();
        let selected = natural
            .assignments
            .iter()
            .filter(|row| self.selected(task.id, row.id));
        for row in selected {
            let resource = &plan.resources.pool[&row.id];
            let maximum = resource
                .planning
                .capacity
                .iter()
                .map(|period| period.units)
                .chain([resource.max_units])
                .max()
                .unwrap();
            if row.units > u64::from(maximum)
                && row.spans.iter().any(|span| span.units > u64::from(maximum))
            {
                if deadline.is_some() {
                    return Ok(natural);
                }
                return Err(PlanError::Invalid(format!(
                    "{} on {} exceeds the resource's maximum units. Reduce assignment units or increase capacity before leveling.",
                    resource.name, task.name
                )));
            }
        }
        if !self.in_level_range(&natural) {
            return Ok(natural);
        }
        let deadline = self.level_deadline(deadline);
        if options.independent {
            let earned = self
                .forecast(index, bound, true, &[])
                .and_then(|mut earned| {
                    for (before, after) in natural.assignments.iter().zip(&mut earned.assignments) {
                        if before.spans == after.spans {
                            continue;
                        }
                        if let Some((before, first)) = before.spans.first().zip(after.spans.first())
                        {
                            let worker = &plan.resources.pool[&after.id];
                            let delay = self.calendar.work_between_on(
                                before.range.start,
                                first.range.start,
                                Some(settings),
                                Some(worker),
                            )?;
                            after.leveling_delay = Some(delay as i64);
                        }
                    }
                    Ok(earned)
                });
            return self.within_deadline(earned, natural, deadline);
        }
        let mut candidate = bound;
        let mut blocked = Vec::<Range<u64>>::new();
        loop {
            let placed = self.forecast(index, candidate, false, &blocked);
            let mut placed = match placed {
                Ok(placed) if deadline.is_none_or(|end| placed.finish <= end) => placed,
                _ if deadline.is_some() => return Ok(natural),
                failed => failed?,
            };
            let collision = placed
                .assignments
                .iter()
                .filter(|row| self.selected(task.id, row.id))
                .filter_map(|row| self.assignment_collision(row.id, &row.spans, false))
                .min_by_key(|range| (range.start, range.end));
            let Some(conflict) = collision else {
                placed.capacity_pauses = blocked;
                return Ok(placed);
            };
            if self.allows_leveling_splits(task.id) {
                blocked.push(conflict);
                blocked.sort_unstable_by_key(|range| range.start);
            } else {
                candidate = conflict.end.max(candidate + 1);
            }
            if deadline.is_some_and(|end| candidate >= end)
                || blocked
                    .last()
                    .is_some_and(|range| range.end >= self.calendar.end)
            {
                return if deadline.is_some() {
                    Ok(natural)
                } else {
                    Err(PlanError::DateRange)
                };
            }
        }
    }

    fn within_deadline(
        &self,
        placed: Result<Placement, PlanError>,
        natural: Placement,
        deadline: Option<u64>,
    ) -> Result<Placement, PlanError> {
        match (placed, deadline) {
            (Ok(placed), None) => Ok(placed),
            (Ok(placed), Some(end)) if placed.finish <= end => Ok(placed),
            (_, Some(_)) => Ok(natural),
            (Err(error), None) => Err(error),
        }
    }

    fn forecast(
        &self,
        index: usize,
        from: u64,
        independent: bool,
        blocked: &[Range<u64>],
    ) -> Result<Placement, PlanError> {
        let plan = self.calendar.plan;
        let task = &plan.tasks[index];
        let settings = plan.resources.tasks.get(&task.id);
        let empty = TaskResources::default();
        let options = settings.unwrap_or(&empty);
        let ActualBounds {
            start: actual_start,
            finish: actual_finish,
            last_posted: last_actual,
        } = self.actual_bounds(options)?;
        let manual_start = options
            .planning
            .manual_start
            .or_else(|| {
                plan.constraint(task.id)
                    .filter(|constraint| {
                        constraint.kind == crate::ConstraintKind::MustStart
                            && actual_start.is_none()
                    })
                    .map(|constraint| constraint.at)
            })
            .map(|time| self.calendar.minute(time));
        let manual_finish = options
            .planning
            .manual_finish
            .map(|time| self.calendar.minute(time));
        let assignments = &options.planning.assignments;
        let has_assignment_resume = assignments.values().any(|row| row.resume.is_some());
        let mut from = manual_start
            .unwrap_or(from)
            .max(actual_start.unwrap_or_default());
        if !has_assignment_resume {
            from = from.max(last_actual.unwrap_or_default());
        }
        let mut moved_to_next_period = false;
        let remaining_not_before = plan
            .task_rules
            .get(&task.id)
            .and_then(|rules| rules.remaining_not_before);
        if manual_start.is_none()
            && !options.planning.dates_pinned()
            && actual_finish.is_none()
            && let Some(date) = plan.resources.reschedule_cutoff().max(remaining_not_before)
        {
            let cutoff = self.calendar.minute(date.and_time(NaiveTime::MIN));
            moved_to_next_period = cutoff > from
                && (remaining_not_before == Some(date)
                    || plan.resources.reschedule_after_status_date);
            from = from.max(cutoff);
        }
        let planned_breaks = self.task_breaks(settings);
        if (!task.duration_basis.is_working() || options.work_resources().next().is_none())
            && actual_finish.is_none()
            && let Some(start) = actual_start
            && let Some(completed) = duration_completed(task, &options.planning)
        {
            let (_, completed_end) =
                self.advance_excluding(start, completed, settings, &planned_breaks)?;
            from = from.max(completed_end);
        }
        let mut all_breaks = Vec::new();
        let blocked = if planned_breaks.is_empty() {
            blocked
        } else {
            all_breaks.extend_from_slice(blocked);
            all_breaks.extend(planned_breaks);
            all_breaks = union_ranges(all_breaks);
            &all_breaks
        };
        let duration = options
            .planning
            .remaining_duration
            .map(WorkDuration::minutes)
            .unwrap_or_else(|| {
                if task.duration_basis.is_working() {
                    task.duration.minutes()
                        * u64::from(100 - options.planning.percent_complete.unwrap_or(0))
                        / 100
                } else {
                    task.duration.minutes()
                        - duration_completed(task, &options.planning).unwrap_or_default()
                }
            });
        // Milestone owners stay in the assignment list without a forecast or per-use charge.
        let workers: Vec<_> = options
            .work_resources()
            .filter(|_| !task.duration.is_zero())
            .collect();
        let has_forecast = actual_finish.is_none()
            && (duration > 0
                || workers.iter().any(|(id, _)| {
                    options
                        .planning
                        .assignments
                        .get(id)
                        .is_some_and(|row| row.remaining.is_some_and(|time| !time.is_zero()))
                }));
        if !has_forecast {
            let end = match actual_finish
                .or(last_actual)
                .or(manual_finish)
                .or(manual_start)
            {
                Some(end) => end,
                None if task.predecessors.is_empty() || moved_to_next_period => {
                    self.calendar.next_range(from, settings, None)?.start
                }
                None => from,
            };
            return Ok(Placement {
                start: actual_start.or(manual_start).unwrap_or(end),
                finish: end,
                actual_start,
                actual_finish,
                remaining_start: None,
                remaining_duration: 0,
                capacity_pauses: Vec::new(),
                assignments: workers
                    .into_iter()
                    .map(|(id, units)| Forecast {
                        id,
                        units: units.into(),
                        spans: Vec::new(),
                        regular: Some(0),
                        manual: Vec::new(),
                        overtime: 0,
                        leveling_delay: None,
                        capacity_pauses: Vec::new(),
                    })
                    .collect(),
            });
        }
        if manual_finish.is_some_and(|finish| finish <= from) {
            return Err(PlanError::Invalid(format!(
                "The manual finish of {} must be after its remaining work starts",
                task.name
            )));
        }
        let duration = if let Some(finish) = manual_finish {
            let available = self.work_excluding(from, finish, settings, blocked)?;
            if available == 0 {
                return Err(PlanError::Invalid(format!(
                    "There is no working time before the manual finish of {}",
                    task.name
                )));
            }
            available
        } else {
            duration
        };
        if workers.is_empty() {
            let (start, scheduled_end) =
                self.advance_excluding(from, duration, settings, blocked)?;
            return Ok(Placement {
                start: actual_start.or(manual_start).unwrap_or(start),
                finish: manual_finish.unwrap_or(scheduled_end),
                actual_start,
                actual_finish,
                remaining_start: Some(start),
                remaining_duration: duration,
                capacity_pauses: Vec::new(),
                assignments: Vec::new(),
            });
        }

        let ready_from = |id| {
            let earliest = assignments
                .get(&id)
                .and_then(|row| row.resume)
                .map(|at| self.calendar.minute(at))
                .or(last_actual);
            from.max(earliest.unwrap_or_default())
        };
        let pending = |id| {
            assignments.get(&id).is_none_or(|row| {
                row.actual_finish.is_none() && row.remaining.is_none_or(|work| !work.is_zero())
            })
        };
        let has_pending = workers.iter().any(|&(id, _)| pending(id));
        let first = workers
            .iter()
            .filter(|&&(id, _)| !has_pending || pending(id))
            .map(|(id, _)| {
                self.calendar
                    .next_range(ready_from(*id), settings, Some(&plan.resources.pool[id]))
                    .map(|range| range.start)
            })
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .min()
            .unwrap();
        if manual_finish.is_some_and(|finish| first >= finish) {
            return Err(PlanError::Invalid(format!(
                "No assigned work resource is available before the manual finish of {}",
                task.name
            )));
        }
        let fixed = options.task_type == TaskType::FixedDuration || manual_finish.is_some();
        let (first, fixed_end) = if let Some(finish) = manual_finish {
            (first, finish)
        } else if fixed {
            self.advance_excluding(first, duration, settings, blocked)?
        } else {
            (first, self.calendar.end)
        };
        let mut fixed_spans = BTreeMap::new();
        let mut weights = BTreeMap::new();
        let mut delayed = BTreeMap::new();
        let mut individual_pauses = BTreeMap::new();
        for (&id, detail) in assignments {
            if !detail.splits.is_empty() {
                let mut pauses = self.pauses_from_splits(&detail.splits);
                pauses.extend_from_slice(blocked);
                individual_pauses.insert(id, union_ranges(pauses));
            }
            if detail.start_delay_minutes != 0
                && pending(id)
                && detail.actual_start.is_none()
                && detail.actual.is_empty()
            {
                let task_start = actual_start.unwrap_or(first);
                let at = self.calendar.shift_on(
                    task_start,
                    detail.start_delay_minutes as i64,
                    settings,
                    None,
                )?;
                delayed.insert(id, at);
            }
        }
        let ready = |id| {
            first
                .max(ready_from(id))
                .max(delayed.get(&id).copied().unwrap_or(0))
        };
        let pauses = |id| individual_pauses.get(&id).map_or(blocked, Vec::as_slice);
        for &(id, units) in &workers {
            let quantity = if fixed {
                let spans = self.collect(
                    options,
                    task.id,
                    id,
                    ready(id),
                    fixed_end,
                    u64::MAX,
                    units.into(),
                    false,
                    pauses(id),
                    &mut Vec::new(),
                )?;
                let minutes = span_minutes(&spans);
                fixed_spans.insert(id, spans);
                minutes
            } else {
                1
            };
            weights.insert(id, u128::from(quantity) * u128::from(units));
        }
        let profiles: BTreeMap<_, _> = assignments
            .iter()
            .filter_map(|(&id, row)| {
                let profile = row.work_profile.as_ref()?;
                let regular = row
                    .remaining
                    .map(|work| work.minutes().saturating_sub(row.overtime.minutes()));
                let mut periods = profile.remaining(row.actual_regular_minutes(), regular);
                if periods.is_empty()
                    && let Some(work) = regular.filter(|&work| work != 0)
                    && let Some(crate::AssignmentAmount::WorkUnits(units)) =
                        options.assignments.get(&id)
                {
                    periods.push(crate::PlannedWorkPeriod {
                        minutes: effort::minutes_for_work(
                            crate::WorkContour::Flat,
                            work,
                            u64::from(*units),
                        ),
                        work: WorkDuration::from_minutes(work),
                    });
                }
                Some((id, periods))
            })
            .collect();
        let explicit = |id| {
            options.planning.assignments.get(&id).and_then(|row| {
                if row.actual_finish.is_some() {
                    Some(WorkDuration::ZERO)
                } else if let Some(profile) = profiles.get(&id) {
                    let work: u64 = profile.iter().map(|period| period.work.minutes()).sum();
                    Some(WorkDuration::from_minutes(work + row.overtime.minutes()))
                } else {
                    row.remaining
                }
            })
        };
        let weight: u128 = weights
            .iter()
            .filter(|(id, _)| explicit(**id).is_none())
            .map(|(_, &weight)| weight)
            .sum();
        let stated: u64 = workers
            .iter()
            .filter_map(|&(id, _)| explicit(id))
            .map(WorkDuration::minutes)
            .sum();
        let actual: u64 = options
            .planning
            .assignments
            .values()
            .flat_map(|row| row.actual.values())
            .map(|work| work.regular.minutes() + work.overtime.minutes())
            .sum();
        let remaining_total = options.work.map(|work| {
            if actual == 0
                && let Some(percent) = options.planning.percent_complete
            {
                work.minutes() * u64::from(100 - percent) / 100
            } else {
                work.minutes().saturating_sub(actual)
            }
        });
        let mut allocated = 0;
        let mut start = if fixed || !delayed.is_empty() {
            first
        } else {
            self.calendar.end
        };
        let mut finish = if fixed { fixed_end } else { first };
        let mut assignments = Vec::with_capacity(workers.len());
        for (id, nominal) in workers {
            let mut capacity_pauses = Vec::new();
            let row = options.planning.assignments.get(&id);
            let share = remaining_total
                .filter(|_| weight > 0 && explicit(id).is_none())
                .map(|work| {
                    let work = work.saturating_sub(stated);
                    let start = u128::from(work) * allocated / weight;
                    allocated += weights[&id];
                    (u128::from(work) * allocated / weight - start) as u64
                });
            let total = explicit(id).map(WorkDuration::minutes).or(share);
            let overtime = row.map_or(0, |row| row.overtime.minutes());
            if total.is_some_and(|work| overtime > work) {
                return Err(PlanError::Invalid(format!(
                    "Overtime exceeds remaining work on {}",
                    task.name
                )));
            }
            let units = u64::from(nominal);
            let available = if fixed {
                span_minutes(&fixed_spans[&id])
            } else {
                duration
            };
            let actual_for_row: u64 = row
                .into_iter()
                .flat_map(|row| row.actual.values())
                .map(|work| work.regular.minutes() + work.overtime.minutes())
                .sum();
            let inferred = (available * units).div_ceil(u64::from(FULL_UNITS));
            let inferred = if manual_finish.is_none()
                && options.planning.remaining_duration.is_none()
                && options.planning.percent_complete.is_none()
            {
                inferred.saturating_sub(actual_for_row)
            } else {
                inferred
            };
            if total.unwrap_or(inferred) < overtime {
                return Err(PlanError::Invalid(format!(
                    "Overtime exceeds remaining work on {}",
                    task.name
                )));
            }
            let contour = row.map_or(crate::WorkContour::Flat, |row| row.contour);
            let manual = profiles
                .get(&id)
                .filter(|_| row.is_some_and(|row| row.actual_finish.is_none()));
            let regular = total
                .or((overtime > 0 || actual_for_row > 0 || !contour.is_flat()).then_some(inferred))
                .map(|total| total.saturating_sub(overtime));
            let (spans, effective) = if let Some(mut spans) = fixed_spans.remove(&id) {
                let minutes = span_minutes(&spans);
                if minutes == 0 && regular.is_some_and(|work| work > 0) {
                    return Err(PlanError::Invalid(format!(
                        "No working time is available for {} during {}",
                        plan.resources.pool[&id].name, task.name
                    )));
                }
                let (effort, effective) = if let Some(profile) = manual {
                    let effort = effort::planned(profile);
                    if effort.iter().map(|band| band.minutes).sum::<u64>() > minutes {
                        return Err(PlanError::Invalid(format!(
                            "Planned work extends beyond the available fixed duration of {}.",
                            task.name
                        )));
                    }
                    let peak = effort
                        .iter()
                        .map(|band| band.units)
                        .max()
                        .unwrap_or_default();
                    (effort, peak)
                } else if contour == crate::WorkContour::Contoured {
                    (Vec::new(), units)
                } else {
                    let effective = regular
                        .filter(|_| minutes > 0)
                        .map_or(units, |work| effort::peak_for_work(contour, work, minutes));
                    (effort::bands(contour, minutes, effective), effective)
                };
                spans = effort::overlay(spans, &effort);
                if independent
                    && self.selected(task.id, id)
                    && let Some(span) = spans.first()
                {
                    spans = self.collect_assignment(
                        options,
                        task.id,
                        id,
                        span.range.start,
                        &effort,
                        true,
                        pauses(id),
                        &mut capacity_pauses,
                    )?;
                }
                (spans, effective)
            } else {
                let (effort, effective) = if let Some(profile) = manual {
                    let effort = effort::planned(profile);
                    let peak = effort
                        .iter()
                        .map(|band| band.units)
                        .max()
                        .unwrap_or_default();
                    (effort, peak)
                } else if contour == crate::WorkContour::Contoured {
                    (Vec::new(), units)
                } else {
                    let minutes = regular.map_or(duration, |work| {
                        effort::minutes_for_work(contour, work, units)
                    });
                    (effort::bands(contour, minutes, units), units)
                };
                let respect_load = independent && self.selected(task.id, id);
                (
                    self.collect_assignment(
                        options,
                        task.id,
                        id,
                        ready(id),
                        &effort,
                        respect_load,
                        pauses(id),
                        &mut capacity_pauses,
                    )?,
                    effective,
                )
            };
            if let (Some(first), Some(last)) = (spans.first(), spans.last()) {
                start = start.min(first.range.start);
                finish = finish.max(last.range.end);
            }
            assignments.push(Forecast {
                id,
                units: effective,
                spans,
                regular,
                manual: manual.cloned().unwrap_or_default(),
                overtime,
                leveling_delay: None,
                capacity_pauses,
            });
        }
        let split_plan = self.level_segments();
        let remaining_duration = if fixed {
            duration
        } else if split_plan || !blocked.is_empty() || !individual_pauses.is_empty() {
            let working = union_ranges(
                assignments
                    .iter()
                    .flat_map(|forecast| forecast.spans.iter().map(|span| span.range.clone()))
                    .collect(),
            );
            let before_work = working.first().map_or(Ok(0), |first| {
                self.work_excluding(start.min(first.start), first.start, settings, blocked)
            })?;
            before_work
                + working
                    .iter()
                    .map(|range| range.end - range.start)
                    .sum::<u64>()
        } else {
            self.calendar
                .work_between(start.min(finish), finish, settings)?
        };
        let start = start.min(finish);
        Ok(Placement {
            start: actual_start.or(manual_start).unwrap_or(start),
            finish: manual_finish.unwrap_or(finish.max(last_actual.unwrap_or_default())),
            actual_start,
            actual_finish,
            remaining_start: Some(start),
            remaining_duration,
            capacity_pauses: Vec::new(),
            assignments,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_assignment(
        &self,
        options: &TaskResources,
        task: TaskId,
        id: ResourceId,
        mut at: u64,
        effort: &[Band],
        respect_load: bool,
        blocked: &[Range<u64>],
        capacity_pauses: &mut Vec<Range<u64>>,
    ) -> Result<Vec<Span>, PlanError> {
        let split = self.allows_leveling_splits(task)
            && self.level_options().interval == crate::ConflictInterval::Minute;
        loop {
            let mut spans = Vec::new();
            let mut start = at;
            for band in effort {
                let ranges = self.collect(
                    options,
                    task,
                    id,
                    start,
                    self.calendar.end,
                    band.minutes,
                    band.units,
                    respect_load && split,
                    blocked,
                    capacity_pauses,
                )?;
                if let Some(last) = ranges.last() {
                    start = last.range.end;
                }
                spans.extend(ranges);
            }
            if !respect_load || split {
                return Ok(spans);
            }
            let conflict = self.assignment_collision(id, &spans, false);
            match conflict {
                None => return Ok(spans),
                Some(range) if range.end < self.calendar.end => {
                    at = range.end;
                    capacity_pauses.push(range);
                }
                _ => return Err(PlanError::DateRange),
            }
        }
    }

    fn remaining_breaks(&self, task: &TaskResources, placement: &Placement) -> Vec<Range<u64>> {
        let Some(start) = placement.remaining_start else {
            return Vec::new();
        };
        self.task_breaks(Some(task))
            .into_iter()
            .filter_map(|gap| {
                let from = gap.start.max(start);
                (from < gap.end).then_some(from..gap.end)
            })
            .collect()
    }

    fn task_breaks(&self, task: Option<&TaskResources>) -> Vec<Range<u64>> {
        task.into_iter()
            .flat_map(|task| self.pauses_from_splits(&task.planning.splits))
            .collect()
    }

    fn pauses_from_splits(&self, splits: &[TaskSplit]) -> Vec<Range<u64>> {
        splits
            .iter()
            .map(|split| self.calendar.minute(split.pause)..self.calendar.minute(split.resume))
            .collect()
    }

    fn recorded_group_pauses(&self, index: usize) -> Vec<Range<u64>> {
        let plan = self.calendar.plan;
        plan.resources
            .tasks
            .get(&plan.tasks[index].id)
            .map_or_else(Vec::new, |settings| {
                self.pauses_from_splits(&settings.planning.leveling_splits)
            })
    }

    fn recorded_splits(
        &self,
        pauses: &[Range<u64>],
        start: u64,
        finish: u64,
    ) -> Result<Vec<TaskSplit>, PlanError> {
        union_ranges(pauses.to_vec())
            .into_iter()
            .filter(|pause| start < pause.start && pause.end < finish)
            .map(|pause| {
                Ok(TaskSplit {
                    pause: self.calendar.point(pause.start)?.datetime(),
                    resume: self.calendar.point(pause.end)?.datetime(),
                })
            })
            .collect()
    }

    pub fn group_leveling_splits(
        &self,
        placement: &Placement,
    ) -> Result<Vec<TaskSplit>, PlanError> {
        self.recorded_splits(
            &placement.capacity_pauses,
            placement.remaining_start.unwrap_or(placement.start),
            placement.finish,
        )
    }

    fn work_excluding(
        &self,
        start: u64,
        end: u64,
        task: Option<&TaskResources>,
        breaks: &[Range<u64>],
    ) -> Result<u64, PlanError> {
        let mut minutes = self.calendar.work_between(start, end, task)?;
        for gap in breaks {
            let (from, until) = (gap.start.max(start), gap.end.min(end));
            if from < until {
                minutes -= self.calendar.work_between(from, until, task)?;
            }
        }
        Ok(minutes)
    }

    fn advance_excluding(
        &self,
        start: u64,
        mut minutes: u64,
        task: Option<&TaskResources>,
        blocked: &[Range<u64>],
    ) -> Result<(u64, u64), PlanError> {
        if blocked.is_empty() || minutes == 0 {
            return self.calendar.advance(start, minutes, task);
        }
        let mut from = start;
        let mut first = None;
        loop {
            let mut range = self.calendar.next_range(from, task, None)?;
            from = range.end;
            if let Some(excluded) = blocked
                .iter()
                .find(|excluded| excluded.end > range.start && excluded.start < range.end)
            {
                from = excluded.end;
                range.end = range.end.min(excluded.start);
            }
            let available = range.end.saturating_sub(range.start);
            if available == 0 {
                continue;
            }
            first.get_or_insert(range.start);
            if minutes <= available {
                return Ok((first.unwrap(), range.start + minutes));
            }
            minutes -= available;
        }
    }

    pub fn actual_duration(&self, index: usize, placement: &Placement) -> Result<u64, PlanError> {
        let task = &self.calendar.plan.tasks[index];
        let Some(settings) = self.calendar.plan.resources.tasks.get(&task.id) else {
            return Ok(0);
        };
        let Some(start) = placement.actual_start else {
            return Ok(0);
        };
        if let Some(end) = placement.actual_finish {
            return self.calendar.work_between(start, end, Some(settings));
        }
        if let Some(completed) = duration_completed(task, &settings.planning) {
            return Ok(completed);
        }
        Ok(posted_duration_by_day(settings, NaiveDate::MAX)
            .values()
            .sum())
    }

    pub fn display_ranges(
        &self,
        index: usize,
        placement: &Placement,
    ) -> Result<Vec<(crate::SchedulePoint, crate::SchedulePoint)>, PlanError> {
        let plan = self.calendar.plan;
        let task = plan.resources.tasks.get(&plan.tasks[index].id);
        let split = self.level_segments()
            || placement.has_assignment_leveling()
            || !placement.capacity_pauses.is_empty();
        let custom = plan.resources.project_calendar.is_some()
            || task.is_some_and(|task| {
                !task.planning.is_default()
                    || task.work_resources().any(|(id, _)| {
                        let profile = &plan.resources.pool[&id].planning;
                        profile.base_calendar.is_some()
                            || profile.calendar != crate::WorkingCalendar::default()
                    })
            });
        if !split && !custom {
            return Ok(Vec::new());
        }
        let mut ranges: Vec<_> = placement
            .assignments
            .iter()
            .flat_map(|forecast| forecast.spans.iter().map(|span| span.range.clone()))
            .collect();
        if placement.assignments.is_empty() {
            let gaps = self.task_breaks(task);
            let mut day = placement.start / DAY * DAY;
            while day < placement.finish {
                ranges.extend(
                    self.calendar
                        .ranges(day, task, None)?
                        .into_iter()
                        .filter_map(|range| {
                            let start = range.start.max(placement.start);
                            let end = range.end.min(placement.finish);
                            (start < end).then_some(start..end)
                        })
                        .flat_map(|range| {
                            let mut intervals = vec![range];
                            for gap in &gaps {
                                if placement
                                    .remaining_start
                                    .is_none_or(|start| gap.end <= start)
                                {
                                    continue;
                                }
                                intervals = intervals
                                    .into_iter()
                                    .flat_map(|span| {
                                        if gap.start >= span.end || gap.end <= span.start {
                                            return vec![span];
                                        }
                                        [
                                            span.start..gap.start.min(span.end),
                                            gap.end.max(span.start)..span.end,
                                        ]
                                        .into_iter()
                                        .filter(|part| part.start < part.end)
                                        .collect()
                                    })
                                    .collect();
                            }
                            intervals
                        }),
                );
                day += DAY;
            }
        } else if let Some(start) = placement.actual_start {
            let end = placement
                .actual_finish
                .or(placement.remaining_start)
                .unwrap_or(placement.finish);
            // Posted calendar slices end at the latest actual entry, before any status-date gap.
            let end = if let Some(task) = task {
                self.actual_bounds(task)?
                    .last_posted
                    .unwrap_or(end)
                    .min(end)
            } else {
                end
            };
            if start < end {
                ranges.push(start..end);
            }
        }
        union_ranges(ranges)
            .into_iter()
            .map(|range| {
                Ok((
                    self.calendar.point(range.start)?,
                    self.calendar.point(range.end)?,
                ))
            })
            .collect()
    }

    /// The chart bridges calendar breaks. Keep only intentional pauses and gaps caused by
    /// capacity leveling where no assignment was working.
    pub fn chart_gaps(
        &self,
        index: usize,
        placement: &Placement,
        work: &[(crate::SchedulePoint, crate::SchedulePoint)],
    ) -> Result<Vec<(crate::SchedulePoint, crate::SchedulePoint)>, PlanError> {
        let plan = self.calendar.plan;
        let mut gaps = plan
            .resources
            .tasks
            .get(&plan.tasks[index].id)
            .map(|task| self.remaining_breaks(task, placement))
            .unwrap_or_default();
        let assignment_pauses: Vec<_> = plan
            .resources
            .tasks
            .get(&plan.tasks[index].id)
            .into_iter()
            .flat_map(|task| {
                task.planning
                    .assignments
                    .values()
                    .flat_map(|detail| self.pauses_from_splits(&detail.splits))
            })
            .collect();
        if !placement.capacity_pauses.is_empty()
            || !assignment_pauses.is_empty()
            || placement
                .assignments
                .iter()
                .any(|row| !row.capacity_pauses.is_empty())
        {
            for pair in work.windows(2) {
                let from = self.calendar.minute(pair[0].1.datetime());
                let to = self.calendar.minute(pair[1].0.datetime());
                if placement
                    .capacity_pauses
                    .iter()
                    .chain(&assignment_pauses)
                    .chain(
                        placement
                            .assignments
                            .iter()
                            .flat_map(|row| &row.capacity_pauses),
                    )
                    .any(|pause| pause.start < to && from < pause.end)
                {
                    gaps.push(from..to);
                }
            }
        }
        union_ranges(gaps)
            .into_iter()
            .filter_map(|gap| {
                let from = gap.start.max(placement.start);
                let to = gap.end.min(placement.finish);
                // The endpoints of the bar already show delays before work and after its finish.
                (placement.start < from && from < to && to < placement.finish)
                    .then(|| Ok((self.calendar.point(from)?, self.calendar.point(to)?)))
            })
            .collect()
    }

    #[allow(clippy::too_many_arguments)]
    fn collect(
        &self,
        task: &TaskResources,
        task_id: TaskId,
        id: ResourceId,
        mut start: u64,
        end: u64,
        mut required: u64,
        units: u64,
        respect_load: bool,
        blocked: &[Range<u64>],
        capacity_pauses: &mut Vec<Range<u64>>,
    ) -> Result<Vec<Span>, PlanError> {
        let resource = &self.calendar.plan.resources.pool[&id];
        let mut spans = Vec::new();
        while start < end && required > 0 {
            let mut range = match self.calendar.next_range(start, Some(task), Some(resource)) {
                Ok(range) => range,
                Err(_) if end < self.calendar.end => break,
                Err(error) => return Err(error),
            };
            range.end = range.end.min(end).min(range.start.saturating_add(required));
            if range.start >= range.end {
                break;
            }
            let excluded = blocked
                .iter()
                .filter(|blocked| blocked.start < range.end && blocked.end > range.start)
                .min_by_key(|range| range.start)
                .cloned();
            let conflict = if respect_load && self.selected(task_id, id) {
                self.selected_collision(id, &range, units)
            } else {
                None
            };
            if let Some(pause) = conflict.as_ref().filter(|pause| {
                excluded
                    .as_ref()
                    .is_none_or(|explicit| pause.start < explicit.start)
            }) {
                capacity_pauses.push(pause.clone());
            }
            let conflict = [excluded, conflict]
                .into_iter()
                .flatten()
                .min_by_key(|range| range.start);
            start = if let Some(conflict) = conflict {
                range.end = range.end.min(conflict.start);
                conflict.end
            } else {
                range.end
            };
            if range.start < range.end {
                required -= range.end - range.start;
                spans.push(Span { range, units });
            }
        }
        if required > 0 && end == self.calendar.end {
            return Err(PlanError::DateRange);
        }
        Ok(spans)
    }

    fn collision(&self, id: ResourceId, span: &Range<u64>, units: u64) -> Option<Range<u64>> {
        if units == 0 {
            return None;
        }
        let resource = &self.calendar.plan.resources.pool[&id];
        let date = self.calendar.date(span.start).ok()?;
        let capacity = u64::from(resource.capacity_on(date));
        let day_end = (span.start / DAY + 1) * DAY;
        if units > capacity {
            let index = resource
                .planning
                .capacity
                .partition_point(|period| period.through < date);
            let period = resource.planning.capacity.get(index);
            let next = period.and_then(|period| {
                if period.from <= date {
                    period.through.succ_opt()
                } else {
                    Some(period.from)
                }
            });
            let until = next.map_or(self.calendar.end, |next| {
                self.calendar.minute(next.and_time(NaiveTime::MIN))
            });
            return Some(span.start..until);
        }
        let load = self.loads.get(&id)?;
        let points = load.range((Bound::Excluded(span.start), Bound::Unbounded));
        let spare = capacity - units;
        let starts = std::iter::once((span.start, load_at(load, span.start)))
            .chain(points.map(|(&point, &used)| (point, used)));
        let (start, _) = starts
            .take_while(|(point, _)| *point < span.end)
            .find(|(_, used)| *used > spare)?;
        let end = load
            .range((Bound::Excluded(start), Bound::Unbounded))
            .find_map(|(&point, &used)| (used <= spare).then_some(point))
            .unwrap_or(day_end)
            .min(day_end);
        Some(start..end)
    }

    fn reserve_load(&mut self, id: ResourceId, span: &Span) {
        let load = self.loads.entry(id).or_default();
        let initial = load_at(load, span.range.start);
        let after = load_at(load, span.range.end);
        load.entry(span.range.start).or_insert(initial);
        load.entry(span.range.end).or_insert(after);
        for (_, value) in load.range_mut(span.range.clone()) {
            *value += span.units;
        }
    }

    fn reserve(&mut self, id: ResourceId, task: TaskId, span: Span) {
        if span.units == 0 || span.range.is_empty() {
            return;
        }
        self.reserve_load(id, &span);
        let units = span.units as i64;
        let events = self.events.entry(id).or_default();
        events
            .entry(span.range.start)
            .or_default()
            .push((task, units));
        events
            .entry(span.range.end)
            .or_default()
            .push((task, -units));
    }

    pub fn reserve_actuals(&mut self, scheduled_rows: &[usize]) -> Result<(), PlanError> {
        for &row in scheduled_rows {
            let id = self.calendar.plan.tasks[row].id;
            let Some(settings) = self.calendar.plan.resources.tasks.get(&id) else {
                continue;
            };
            for (&resource, progress) in &settings.planning.assignments {
                if progress.actual.is_empty() {
                    continue;
                }
                let worker = &self.calendar.plan.resources.pool[&resource];
                for (date, hour, work) in progress.actual_periods() {
                    let day = self.calendar.minute(date.and_time(NaiveTime::MIN));
                    let mut ranges = self.posted_ranges(day, hour, settings, worker)?;
                    if let Some(start) = progress.actual_start.or(settings.planning.actual_start) {
                        let start = self.calendar.minute(start);
                        for range in &mut ranges {
                            range.start = range.start.max(start);
                        }
                    }
                    if let Some(finish) = progress
                        .actual_finish
                        .or(progress.actual_stop)
                        .or(settings.planning.actual_finish)
                    {
                        let finish = self.calendar.minute(finish);
                        for range in &mut ranges {
                            range.end = range.end.min(finish);
                        }
                    }
                    let minutes: u64 = ranges
                        .iter()
                        .map(|range| range.end.saturating_sub(range.start))
                        .sum();
                    if minutes == 0 {
                        continue;
                    }
                    let units = (work.regular.minutes() * u64::from(FULL_UNITS)).div_ceil(minutes);
                    for range in ranges {
                        self.reserve(resource, id, Span { range, units });
                    }
                }
            }
        }
        Ok(())
    }

    pub fn record(&mut self, index: usize, placement: &Placement) -> Result<(), PlanError> {
        let plan = self.calendar.plan;
        let id = plan.tasks[index].id;
        let Some(settings) = plan.resources.tasks.get(&id) else {
            return Ok(());
        };
        let mut total = 0;
        let mut cost = 0;
        let mut progress = crate::ProgressTotals::default();
        self.reserve_remaining(id, placement);
        let mut forecasts = placement.assignments.iter();
        for (&resource_id, &amount) in &settings.assignments {
            let resource = &plan.resources.pool[&resource_id];
            let details = settings
                .planning
                .assignments
                .get(&resource_id)
                .cloned()
                .unwrap_or_default();
            let forecast = if amount.kind() == crate::ResourceKind::Work {
                forecasts.next()
            } else {
                None
            };
            let row = self.assignment(id, resource, amount, &details, forecast, placement)?;
            total += row.work.minutes();
            cost += row.cost;
            progress.actual_work = WorkDuration::from_minutes(
                progress.actual_work.minutes() + row.actual_work.minutes(),
            );
            progress.remaining_work = WorkDuration::from_minutes(
                progress.remaining_work.minutes() + row.remaining_work.minutes(),
            );
            progress.actual_overtime_work = WorkDuration::from_minutes(
                progress.actual_overtime_work.minutes() + row.actual_overtime_work.minutes(),
            );
            progress.overtime_work = WorkDuration::from_minutes(
                progress.overtime_work.minutes() + row.overtime_work.minutes(),
            );
            progress.actual_stop = progress.actual_stop.max(row.actual_stop);
            progress.actual_cost += row.actual_cost;
            self.result
                .assignments
                .entry(resource_id)
                .or_default()
                .push(row);
        }
        self.result.total_cost += cost;
        self.result.actual_cost += progress.actual_cost;
        self.result
            .task_totals
            .insert(id, (WorkDuration::from_minutes(total), cost));
        self.result.task_progress.insert(id, progress);
        Ok(())
    }

    pub fn reserve_remaining(&mut self, task: TaskId, placement: &Placement) {
        for forecast in &placement.assignments {
            if !self.count_booking(task, forecast.id) {
                continue;
            }
            for span in &forecast.spans {
                self.reserve(forecast.id, task, span.clone());
            }
        }
    }

    fn assignment(
        &self,
        task: TaskId,
        resource: &Resource,
        amount: AssignmentAmount,
        details: &AssignmentProgress,
        forecast: Option<&Forecast>,
        placement: &Placement,
    ) -> Result<AssignmentTiming, PlanError> {
        let mut daily = BTreeMap::<NaiveDate, DailyUsage>::new();
        let mut costs = Vec::<(Range<u64>, u128)>::new();
        let mut posted = 0;
        let mut overtime = 0;
        let mut posted_overtime = 0;
        let mut future = 0;
        let mut actual_costs = BTreeMap::<NaiveDate, u128>::new();
        let mut overtime_cost = 0;
        let mut posted_overtime_cost = 0;
        let mut start = self.calendar.point(placement.start)?;
        let mut finish = self.calendar.point(placement.finish)?;
        let actual_start_input = details.actual_start.map(|at| self.calendar.minute(at));
        let actual_stop_input = details.actual_stop.map(|at| self.calendar.minute(at));
        let actual_finish_input = details.actual_finish.map(|at| self.calendar.minute(at));
        let mut actual_start = actual_start_input;
        let mut actual_stop = actual_stop_input.or(actual_finish_input);
        let mut actual_finish = actual_finish_input;
        let settings = &self.calendar.plan.resources.tasks[&task];
        let manual = self.calendar.plan.resources.manual_actual_costs;
        let mut remaining_work_segments = Vec::new();
        // Work and variable material rates share this denominator so rounding only happens after rollup.
        let precision = u128::from(RATE_PRECISION);
        let scale = COST_SCALE;
        let table = details.rate_table;
        if let Some(forecast) = forecast {
            if let (Some(first), Some(last)) = (forecast.spans.first(), forecast.spans.last()) {
                start = self.calendar.point(first.range.start)?;
                finish = self.calendar.point(last.range.end)?;
            }
            for (date, hour, actual) in details.actual_periods() {
                let regular = actual.regular.minutes();
                let extra = actual.overtime.minutes();
                if regular + extra == 0 {
                    continue;
                }
                let day = self.calendar.minute(date.and_time(NaiveTime::MIN));
                let ranges = self.posted_ranges(day, hour, settings, resource)?;
                let hour_start = hour.map(|at| self.calendar.minute(at));
                let first = ranges
                    .first()
                    .map_or(hour_start.unwrap_or(day), |range| range.start)
                    .max(actual_start_input.or(placement.actual_start).unwrap_or(0));
                let last = ranges
                    .last()
                    .map_or(hour_start.map_or(day + DAY - 1, |at| at + 60), |range| {
                        range.end
                    })
                    .min(
                        actual_finish_input
                            .or(actual_stop_input)
                            .or(placement.actual_finish)
                            .unwrap_or(self.calendar.end - 1),
                    );
                if actual_start_input.is_none() {
                    actual_start = Some(actual_start.map_or(first, |previous| previous.min(first)));
                }
                if actual_stop_input.is_none() && actual_finish_input.is_none() {
                    actual_stop = Some(actual_stop.map_or(last, |previous| previous.max(last)));
                }
                posted += regular + extra;
                overtime += extra;
                posted_overtime += extra;
                let entry = daily.entry(date).or_default();
                entry.actual = WorkDuration::from_minutes(entry.actual.minutes() + regular + extra);
                entry.work = entry.actual;
                entry.overtime = WorkDuration::from_minutes(entry.overtime.minutes() + extra);
                let mut priced = Vec::new();
                for shift in ranges {
                    let from = shift.start.max(first);
                    let to = shift.end.min(last);
                    if from < to {
                        priced.extend(self.rate_slices(resource, table, from..to)?);
                    }
                }
                let elapsed: u64 = priced
                    .iter()
                    .map(|(window, _)| window.end - window.start)
                    .sum();
                let last_work = last.saturating_sub(1).max(first);
                let rates = resource.rates_at(table, self.calendar.point(last_work)?.datetime());
                let mut time = 0;
                let mut allocated = 0;
                let mut regular_cost = 0;
                for (window, rates) in priced {
                    time += window.end - window.start;
                    let cumulative =
                        (u128::from(regular) * u128::from(time)).div_ceil(u128::from(elapsed));
                    let portion = cumulative - allocated;
                    allocated = cumulative;
                    let cost =
                        portion * u128::from(rates.standard_amount()) * u128::from(FULL_UNITS);
                    regular_cost += cost;
                    if !manual {
                        charge_span(&mut costs, window, cost);
                    }
                }
                if elapsed == 0 {
                    regular_cost = u128::from(regular)
                        * u128::from(rates.standard_amount())
                        * u128::from(FULL_UNITS);
                    let at = first.clamp(day, day + DAY - 1);
                    if !manual {
                        charge_span(&mut costs, at..at, regular_cost);
                    }
                }
                let extra_cost = u128::from(extra)
                    * u128::from(rates.overtime_amount())
                    * u128::from(FULL_UNITS);
                posted_overtime_cost += extra_cost;
                let at = last_work.clamp(day, day + DAY - 1);
                if !manual {
                    charge_span(&mut costs, at..at, extra_cost);
                    *actual_costs.entry(date).or_default() += regular_cost + extra_cost;
                }
            }
            if posted != 0 {
                actual_finish = actual_finish.or(placement.actual_finish);
            }
            let actual_only = forecast.spans.is_empty() && forecast.overtime == 0;
            if let Some(first) = actual_start {
                let first = self.calendar.point(first)?;
                start = if actual_only { first } else { start.min(first) };
            }
            if let Some(last) = actual_finish.or(actual_stop) {
                let last = self.calendar.point(last)?;
                finish = if actual_only { last } else { finish.max(last) };
            }
            let weight: u128 = forecast
                .spans
                .iter()
                .map(|span| u128::from(span.range.end - span.range.start) * u128::from(span.units))
                .sum();
            let mut offset = 0;
            let mut regular_offset = 0;
            let mut planned = effort::WorkCursor::new(&forecast.manual);
            for span in &forecast.spans {
                let date = self.calendar.date(span.range.start)?;
                let work = |offset: u128| {
                    (offset * u128::from(forecast.regular.unwrap_or(0))).div_ceil(weight)
                };
                let previous = regular_offset;
                for (window, rates) in self.rate_slices(resource, table, span.range.clone())? {
                    let minutes = window.end - window.start;
                    let effort = u128::from(minutes) * u128::from(span.units);
                    let scaled = if let Some(cursor) = &mut planned {
                        u128::from(cursor.take(minutes)) * u128::from(FULL_UNITS)
                    } else {
                        forecast.regular.map_or(effort, |_| {
                            (work(offset + effort) - work(offset)) * u128::from(FULL_UNITS)
                        })
                    };
                    offset += effort;
                    regular_offset += scaled;
                    charge_span(
                        &mut costs,
                        window,
                        scaled * u128::from(rates.standard_amount()),
                    );
                }
                let work =
                    round(regular_offset, FULL_UNITS.into()) - round(previous, FULL_UNITS.into());
                remaining_work_segments.push((
                    self.calendar.point(span.range.start)?,
                    self.calendar.point(span.range.end)?,
                    WorkDuration::from_minutes(work as u64),
                ));
                future += work as u64;
                let daily = daily.entry(date).or_default();
                daily.work = WorkDuration::from_minutes(daily.work.minutes() + work as u64);
            }
            if forecast.overtime > 0 {
                let at = forecast.spans.last().map_or_else(
                    || placement.remaining_start.unwrap_or(placement.start),
                    |span| span.range.end - 1,
                );
                let point = self.calendar.point(at)?;
                let date = point.date;
                let entry = daily.entry(date).or_default();
                entry.work = WorkDuration::from_minutes(entry.work.minutes() + forecast.overtime);
                entry.overtime =
                    WorkDuration::from_minutes(entry.overtime.minutes() + forecast.overtime);
                future += forecast.overtime;
                overtime += forecast.overtime;
                overtime_cost = u128::from(forecast.overtime)
                    * u128::from(FULL_UNITS)
                    * u128::from(resource.rates_at(table, point.datetime()).overtime_amount());
                charge_span(&mut costs, at..at, overtime_cost);
            }
            let rate = resource.rates_at(table, start.datetime());
            let charge = u128::from(rate.per_use)
                * u128::from(forecast.units)
                * u128::from(MINUTES_PER_HOUR)
                * precision;
            let on = self.calendar.minute(start.datetime());
            let charge_incurred = actual_finish.is_some()
                || placement.actual_finish.is_some()
                || posted > 0 && resource.planning.accrual != Accrual::Finish;
            if !manual || !charge_incurred {
                let on = if manual {
                    placement.remaining_start.unwrap_or(on)
                } else {
                    on
                };
                charge_span(&mut costs, on..on, charge);
            }
            if charge_incurred && !manual {
                let incurred = self.calendar.date(
                    actual_start
                        .or(placement.actual_start)
                        .unwrap_or(placement.start),
                )?;
                *actual_costs.entry(incurred).or_default() += charge;
            }
        } else if !manual || placement.actual_finish.is_none() {
            let remaining_placement;
            let placement = if manual && let Some(start) = placement.remaining_start {
                remaining_placement = Placement {
                    start,
                    ..placement.clone()
                };
                &remaining_placement
            } else {
                placement
            };
            let date = self.calendar.point(placement.start)?;
            let rates = resource.rates_at(table, date.datetime());
            match amount {
                AssignmentAmount::Cost(value) => {
                    self.prorate(&mut costs, placement, settings, u128::from(value) * scale)?;
                }
                AssignmentAmount::MaterialQuantity(quantity) => {
                    let quantity_cost =
                        u128::from(quantity) * u128::from(rates.standard_amount()) * scale
                            / (u128::from(MATERIAL_UNIT) * precision);
                    self.prorate(&mut costs, placement, settings, quantity_cost)?;
                    let on = placement.start;
                    charge_span(&mut costs, on..on, u128::from(rates.per_use) * scale);
                }
                AssignmentAmount::MaterialPerDay(quantity) => {
                    let breaks = self.remaining_breaks(settings, placement);
                    let mut day = placement.start / DAY * DAY;
                    while day < placement.finish {
                        let date = self.calendar.date(day)?;
                        let rate = resource.rates_on(table, date).standard_amount();
                        let numerator = u128::from(quantity) * u128::from(rate) * scale;
                        let denominator =
                            u128::from(MATERIAL_UNIT) * u128::from(MINUTES_PER_DAY) * precision;
                        let mut elapsed = 0;
                        let mut allocated = 0;
                        for window in self.calendar.work_windows(
                            placement.start.max(day),
                            placement.finish.min(day + DAY),
                            Some(settings),
                            &breaks,
                        )? {
                            elapsed += window.end - window.start;
                            let cumulative = numerator * u128::from(elapsed) / denominator;
                            charge_span(&mut costs, window, cumulative - allocated);
                            allocated = cumulative;
                        }
                        day += DAY;
                    }
                    let on = placement.start;
                    charge_span(&mut costs, on..on, u128::from(rates.per_use) * scale);
                }
                AssignmentAmount::WorkUnits(_) => {}
            }
            if let Some(at) = placement.actual_finish {
                let incurred = self.calendar.date(at)?;
                actual_costs.insert(incurred, costs.iter().map(|(_, price)| price).sum());
            }
        }
        if manual
            && resource.planning.accrual == Accrual::Start
            && actual_start.or(placement.actual_start).is_some()
        {
            costs.clear();
            overtime_cost = 0;
        }
        let total = costs.iter().map(|(_, price)| price).sum();
        match resource.planning.accrual {
            Accrual::Start => {
                let on = if manual {
                    placement.remaining_start.unwrap_or(placement.start)
                } else {
                    self.calendar.minute(start.datetime())
                };
                costs.clear();
                charge_span(&mut costs, on..on, total);
                actual_costs.clear();
                if !manual && let Some(on) = actual_start.or(placement.actual_start) {
                    actual_costs.insert(self.calendar.date(on)?, total);
                }
            }
            Accrual::Finish => {
                let on = self.calendar.minute(finish.datetime());
                costs.clear();
                charge_span(&mut costs, on..on, total);
                actual_costs.clear();
                if !manual && let Some(on) = actual_finish.or(placement.actual_finish) {
                    actual_costs.insert(self.calendar.date(on)?, total);
                }
            }
            Accrual::Prorated => {}
        }
        let mut by_date = BTreeMap::<NaiveDate, u128>::new();
        let mut cost_spans = Vec::with_capacity(costs.len());
        for (span, scaled_cost) in costs {
            let start = self.calendar.point(span.start)?;
            let finish = self.calendar.point(span.end)?;
            *by_date.entry(start.date).or_default() += scaled_cost;
            cost_spans.push(BaselineCostSpan {
                window: BaselineWindow {
                    start: start.datetime(),
                    finish: finish.datetime(),
                },
                scaled_cost,
            });
        }
        let mut cumulative = 0;
        for (date, cost) in by_date {
            let previous = round(cumulative, scale);
            cumulative += cost;
            daily.entry(date).or_default().cost = round(cumulative, scale) - previous;
        }
        let mut actual_cost_scaled = 0;
        for (date, cost) in actual_costs.into_iter().filter(|(_, cost)| *cost != 0) {
            let previous = round(actual_cost_scaled, scale);
            actual_cost_scaled += cost;
            daily.entry(date).or_default().actual_cost =
                round(actual_cost_scaled, scale) - previous;
        }
        let recorded = details.actual_costs.as_ref().filter(|_| manual);
        let undated_actual_cost = recorded.map_or(0, |costs| costs.undated);
        if let Some(recorded) = recorded {
            for (&date, &amount) in &recorded.by_date {
                let amount = u128::from(amount);
                let day = daily.entry(date).or_default();
                day.cost += amount;
                day.actual_cost = amount;
                actual_cost_scaled += amount * scale;
                if amount != 0 {
                    let at = date.and_time(NaiveTime::MIN);
                    cost_spans.push(BaselineCostSpan {
                        window: BaselineWindow {
                            start: at,
                            finish: at,
                        },
                        scaled_cost: amount * scale,
                    });
                }
            }
        }
        let actual_cost = round(actual_cost_scaled, scale) + u128::from(undated_actual_cost);
        let actual_overtime_cost = if manual {
            recorded.map_or(0, |costs| u128::from(costs.overtime))
        } else {
            round(posted_overtime_cost, scale)
        };
        Ok(AssignmentTiming {
            task,
            resource: resource.id,
            start,
            finish,
            start_delay_minutes: details.start_delay_minutes,
            splits: details.splits.clone(),
            leveling_delay_minutes: forecast
                .and_then(|row| row.leveling_delay)
                .unwrap_or_default(),
            leveling_splits: forecast
                .map(|row| {
                    row.spans.first().zip(row.spans.last()).map_or_else(
                        || Ok(Vec::new()),
                        |(first, last)| {
                            self.recorded_splits(
                                &row.capacity_pauses,
                                first.range.start,
                                last.range.end,
                            )
                        },
                    )
                })
                .transpose()?
                .unwrap_or_default(),
            work: WorkDuration::from_minutes(posted + future),
            cost: round(total, scale) + if manual { actual_cost } else { 0 },
            units: forecast.map(|row| row.units),
            actual_work: WorkDuration::from_minutes(posted),
            remaining_work: WorkDuration::from_minutes(future),
            overtime_work: WorkDuration::from_minutes(overtime),
            actual_overtime_work: WorkDuration::from_minutes(posted_overtime),
            overtime_cost: if manual {
                actual_overtime_cost + round(overtime_cost, scale)
            } else {
                round(posted_overtime_cost + overtime_cost, scale)
            },
            actual_overtime_cost,
            remaining_overtime_cost: round(overtime_cost, scale),
            actual_start: actual_start.map(|at| self.calendar.point(at)).transpose()?,
            actual_stop: actual_stop.map(|at| self.calendar.point(at)).transpose()?,
            actual_finish: actual_finish
                .map(|at| self.calendar.point(at))
                .transpose()?,
            completed: false,
            actual_cost,
            undated_actual_cost,
            daily,
            actual_hours: details.actual_hours.clone(),
            remaining_work_segments,
            cost_spans,
        })
    }

    fn rate_slices(
        &self,
        resource: &Resource,
        table: RateTable,
        work: Range<u64>,
    ) -> Result<Vec<(Range<u64>, Rates)>, PlanError> {
        let start = self.calendar.point(work.start)?.datetime();
        let end = self.calendar.point(work.end)?.datetime();
        let mut from = work.start;
        let mut rate = resource.rates_at(table, start);
        let mut result = Vec::new();
        for change in resource.rate_changes(table, start, end) {
            let at = self.calendar.minute(change);
            result.push((from..at, rate));
            from = at;
            rate = resource.rates_at(table, change);
        }
        result.push((from..work.end, rate));
        Ok(result)
    }

    fn prorate(
        &self,
        costs: &mut Vec<(Range<u64>, u128)>,
        placement: &Placement,
        task: &TaskResources,
        cost: u128,
    ) -> Result<(), PlanError> {
        let breaks = self.remaining_breaks(task, placement);
        let windows =
            self.calendar
                .work_windows(placement.start, placement.finish, Some(task), &breaks)?;
        let duration: u64 = windows.iter().map(|span| span.end - span.start).sum();
        if duration == 0 {
            charge_span(costs, placement.start..placement.start, cost);
            return Ok(());
        }
        let mut elapsed = 0;
        let mut allocated = 0;
        for window in windows {
            elapsed += window.end - window.start;
            let cumulative = cost * u128::from(elapsed) / u128::from(duration);
            charge_span(costs, window, cumulative - allocated);
            allocated = cumulative;
        }
        Ok(())
    }

    pub fn finish(
        mut self,
        rows: &[crate::Timing],
        parents: &[Option<usize>],
        start: Option<crate::SchedulePoint>,
        finish: Option<crate::SchedulePoint>,
        collect_allocations: bool,
    ) -> Result<ResourceSchedule, PlanError> {
        let exact = self.level_options().interval == crate::ConflictInterval::Minute;
        if !exact {
            self.result.overallocations = self.period_conflicts()?;
        }
        for (id, load) in self.loads {
            let mut last = 0;
            let mut points = Vec::new();
            for (time, units) in load {
                if units != last {
                    points.push((self.calendar.point(time)?, units));
                    last = units;
                }
            }
            if !points.is_empty() {
                self.result.workload.insert(id, points);
            }
        }
        for (&id, events) in &self.events {
            let resource = &self.calendar.plan.resources.pool[&id];
            let mut used = 0i64;
            let mut active = BTreeMap::<TaskId, i64>::new();
            let mut previous = 0;
            for (&time, changes) in events {
                if collect_allocations {
                    let at = self.calendar.point(time)?;
                    self.result
                        .allocation_events
                        .entry(id)
                        .or_default()
                        .extend(changes.iter().map(|&(task, change)| (at, task, change)));
                }
                let mut from = previous;
                while exact && used > 0 && time > from {
                    let date = self.calendar.date(from)?;
                    let through = time.min((from / DAY + 1) * DAY);
                    if used > i64::from(resource.capacity_on(date)) {
                        let start = self.calendar.point(from)?;
                        let finish = self.calendar.point(through)?;
                        let tasks: BTreeSet<_> = active.keys().copied().collect();
                        let intervals = self.result.overallocations.entry(id).or_default();
                        if let Some(last) = intervals.last_mut().filter(|last| {
                            last.finish == start
                                && last.tasks == tasks
                                && last.peak_units == used as u64
                        }) {
                            last.finish = finish;
                        } else {
                            intervals.push(Overallocation {
                                start,
                                finish,
                                peak_units: used as u64,
                                tasks,
                            });
                        }
                    }
                    from = through;
                }
                for &(task, delta) in changes {
                    used += delta;
                    *active.entry(task).or_default() += delta;
                }
                active.retain(|_, value| *value > 0);
                previous = time;
            }
        }
        actual_cost::apply(self.calendar.plan, rows, &mut self.result);
        crate::fixed_cost::apply(
            self.calendar.plan,
            rows,
            parents,
            start.zip(finish),
            &mut self.result,
        );
        let plan = self.calendar.plan;
        for (task, &parent) in plan.tasks.iter().zip(parents).rev() {
            let Some(parent) = parent.map(|row| plan.tasks[row].id) else {
                continue;
            };
            if let Some(&(work, cost)) = self.result.task_totals.get(&task.id) {
                let total = self.result.task_totals.entry(parent).or_default();
                total.0 = WorkDuration::from_minutes(total.0.minutes() + work.minutes());
                total.1 += cost;
            }
            if let Some(progress) = self.result.task_progress.get(&task.id).copied() {
                let total = self.result.task_progress.entry(parent).or_default();
                total.actual_work = WorkDuration::from_minutes(
                    total.actual_work.minutes() + progress.actual_work.minutes(),
                );
                total.remaining_work = WorkDuration::from_minutes(
                    total.remaining_work.minutes() + progress.remaining_work.minutes(),
                );
                total.actual_overtime_work = WorkDuration::from_minutes(
                    total.actual_overtime_work.minutes() + progress.actual_overtime_work.minutes(),
                );
                total.overtime_work = WorkDuration::from_minutes(
                    total.overtime_work.minutes() + progress.overtime_work.minutes(),
                );
                total.actual_stop = total.actual_stop.max(progress.actual_stop);
                total.actual_cost += progress.actual_cost;
            }
        }
        Ok(self.result)
    }
}

fn union_ranges(mut ranges: Vec<Range<u64>>) -> Vec<Range<u64>> {
    ranges.sort_unstable_by_key(|range| range.start);
    let mut united = Vec::<Range<u64>>::new();
    for range in ranges {
        if let Some(previous) = united
            .last_mut()
            .filter(|previous| previous.end >= range.start)
        {
            previous.end = previous.end.max(range.end);
        } else {
            united.push(range);
        }
    }
    united
}

pub(crate) fn posted_duration_by_day(
    settings: &TaskResources,
    through: NaiveDate,
) -> BTreeMap<NaiveDate, u64> {
    let mut by_day = BTreeMap::<NaiveDate, u64>::new();
    for (resource, units) in settings.work_resources() {
        if let Some(detail) = settings.planning.assignments.get(&resource) {
            for (&date, entry) in detail.actual.range(..=through) {
                let elapsed = (entry.regular.minutes() * u64::from(FULL_UNITS))
                    .div_ceil(u64::from(units))
                    .min(DAY);
                let value = by_day.entry(date).or_default();
                *value = (*value).max(elapsed);
            }
        }
    }
    by_day
}

fn duration_completed(task: &Task, planning: &TaskPlanning) -> Option<u64> {
    let duration = task.duration.minutes();
    planning
        .remaining_duration
        .map(|remaining| duration.saturating_sub(remaining.minutes()))
        .or_else(|| {
            planning
                .percent_complete
                .map(|percent| duration * u64::from(percent) / 100)
        })
}

fn span_minutes(spans: &[Span]) -> u64 {
    spans
        .iter()
        .map(|span| span.range.end - span.range.start)
        .sum()
}

pub(crate) const COST_SCALE: u128 =
    FULL_UNITS as u128 * MINUTES_PER_HOUR as u128 * RATE_PRECISION as u128;

fn charge_span(costs: &mut Vec<(Range<u64>, u128)>, window: Range<u64>, cost: u128) {
    if cost != 0 {
        costs.push((window, cost));
    }
}

fn round(numerator: u128, denominator: u128) -> u128 {
    (numerator + denominator / 2) / denominator
}

fn load_at(load: &BTreeMap<u64, u64>, point: u64) -> u64 {
    load.range(..=point)
        .next_back()
        .map_or(0, |(_, &units)| units)
}
