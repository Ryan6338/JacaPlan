use crate::{
    Plan, PlanError, Resource, ResourceId, SchedulePoint, Shift, TaskId, TaskResources,
    WorkingCalendar,
    planning::{MINUTES_PER_CALENDAR_DAY as DAY, standard_shifts, valid_date},
};
use chrono::{Days, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use std::{borrow::Cow, collections::HashMap, ops::Range};

impl Plan {
    /// Working shifts from the project base calendar, including date exceptions.
    pub fn project_shifts(&self, date: NaiveDate) -> Vec<Shift> {
        self.resources
            .project_calendar
            .as_ref()
            .and_then(|name| self.resources.calendars.get(name))
            .and_then(|calendar| calendar.shifts(date))
            .map(<[Shift]>::to_vec)
            .unwrap_or_else(|| {
                if self.calendar.is_working(date) {
                    standard_shifts().to_vec()
                } else {
                    Vec::new()
                }
            })
    }

    pub fn resource_shifts(&self, id: ResourceId, date: NaiveDate) -> Option<Vec<Shift>> {
        let worker = self.resources.pool.get(&id)?;
        Some(Timetable::from_epoch(self, date).worker_shifts(
            &TaskResources::default(),
            worker,
            date,
        ))
    }
}

/// Calendar availability before explicit pauses and resource leveling.
pub struct WorkingTime<'a> {
    plan: Cow<'a, Plan>,
    indices: HashMap<TaskId, usize>,
}

impl<'a> WorkingTime<'a> {
    pub fn new(plan: &'a Plan) -> Result<Self, PlanError> {
        let indices = crate::schedule::validate(plan)?;
        plan.resources.validate(plan, &indices)?;
        Ok(Self {
            plan: crate::manual::project_inputs(plan)?.plan,
            indices,
        })
    }

    pub fn ranges(
        &self,
        task: TaskId,
        resource: Option<ResourceId>,
        start: NaiveDateTime,
        finish: NaiveDateTime,
    ) -> Result<Vec<Range<NaiveDateTime>>, PlanError> {
        if !self.indices.contains_key(&task) {
            return Err(PlanError::MissingTask(task));
        }
        if !crate::rules::valid_minute(start)
            || !crate::rules::valid_minute(finish)
            || finish < start
        {
            return Err(PlanError::DateRange);
        }
        let settings = self.plan.resources.tasks.get(&task);
        let worker = resource
            .map(|id| {
                self.plan
                    .resources
                    .pool
                    .get(&id)
                    .ok_or_else(|| PlanError::Invalid(format!("Missing resource #{id}")))
            })
            .transpose()?;
        let default = TaskResources::default();
        let settings = settings.or_else(|| worker.map(|_| &default));
        let calendar = Timetable::from_epoch(&self.plan, start.date());
        let mut at = calendar.minute(start);
        let end = calendar.minute(finish);
        let mut ranges = Vec::new();
        while at < end {
            let day = at / DAY * DAY;
            for range in calendar.ranges(day, settings, worker)? {
                let from = range.start.max(at);
                let through = range.end.min(end);
                if from < through {
                    ranges.push(
                        calendar.point(from)?.datetime()..calendar.point(through)?.datetime(),
                    );
                }
            }
            at = day + DAY;
        }
        Ok(ranges)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Timetable<'a> {
    pub plan: &'a Plan,
    pub end: u64,
    epoch: NaiveDate,
}

impl<'a> Timetable<'a> {
    pub fn new(plan: &'a Plan) -> Self {
        Self::including(plan, plan.start)
    }

    pub fn including(plan: &'a Plan, date: NaiveDate) -> Self {
        let epoch = plan
            .resources
            .tasks
            .values()
            .flat_map(|task| {
                task.planning
                    .actual_start
                    .into_iter()
                    .chain(task.planning.manual_start)
                    .chain(task.planning.manual_finish)
                    .chain(task.planning.splits.iter().map(|split| split.pause))
                    .chain(
                        task.planning
                            .leveling_splits
                            .iter()
                            .map(|split| split.pause),
                    )
                    .chain(task.planning.assignments.values().flat_map(|detail| {
                        detail
                            .splits
                            .iter()
                            .chain(&detail.leveling_splits)
                            .map(|split| split.pause)
                    }))
                    .map(|time| time.date())
                    .chain(
                        task.planning
                            .assignments
                            .values()
                            .flat_map(|progress| progress.actual.keys().copied()),
                    )
            })
            .chain(plan.task_rules.values().flat_map(|rules| {
                rules
                    .constraint
                    .map(|date| date.at.date())
                    .into_iter()
                    .chain(rules.deadline.map(|date| date.date()))
                    .chain(rules.manual.as_ref().into_iter().flat_map(|input| {
                        [input.date(false), input.date(true)]
                            .into_iter()
                            .flatten()
                            .map(|at| at.date())
                    }))
            }))
            .chain(plan.procurement.items().iter().filter_map(|item| {
                item.details
                    .received_date
                    .or(item.details.ordered_date)
                    .or(item.details.planned_date)
            }))
            .chain([plan.start, date])
            .min()
            .unwrap();
        Self::from_epoch(plan, epoch)
    }

    pub(crate) fn from_epoch(plan: &'a Plan, epoch: NaiveDate) -> Self {
        let end = (NaiveDate::from_ymd_opt(9999, 12, 31).unwrap() - epoch).num_days() as u64 + 1;
        Self {
            plan,
            end: end * DAY,
            epoch,
        }
    }

    pub fn project_start(&self) -> u64 {
        self.minute(self.plan.start.and_time(NaiveTime::MIN))
    }

    pub fn date(&self, minute: u64) -> Result<NaiveDate, PlanError> {
        self.epoch
            .checked_add_days(Days::new(minute / DAY))
            .filter(|&date| valid_date(date))
            .ok_or(PlanError::DateRange)
    }

    pub fn minute(&self, time: NaiveDateTime) -> u64 {
        (time.date() - self.epoch).num_days() as u64 * DAY
            + u64::from(time.time().num_seconds_from_midnight() / 60)
    }

    pub fn point(&self, minute: u64) -> Result<SchedulePoint, PlanError> {
        Ok(SchedulePoint {
            date: self.date(minute)?,
            time: NaiveTime::from_num_seconds_from_midnight_opt(((minute % DAY) * 60) as u32, 0)
                .ok_or(PlanError::DateRange)?,
        })
    }

    pub(crate) fn shifts(&self, calendar: Option<&WorkingCalendar>, date: NaiveDate) -> Vec<Shift> {
        calendar
            .and_then(|calendar| calendar.shifts(date))
            .map(<[Shift]>::to_vec)
            .unwrap_or_else(|| self.plan.project_shifts(date))
    }

    fn worker_shifts(
        &self,
        task: &TaskResources,
        resource: &Resource,
        date: NaiveDate,
    ) -> Vec<Shift> {
        let named = task
            .planning
            .calendar
            .as_ref()
            .map(|name| &self.plan.resources.calendars[name]);
        if task.planning.ignore_resource_calendar {
            return self.shifts(named, date);
        }
        let resource_base = resource
            .planning
            .base_calendar
            .as_ref()
            .map(|name| &self.plan.resources.calendars[name]);
        let mut resource_slots = resource
            .planning
            .calendar
            .shifts(date)
            .or_else(|| resource_base.and_then(|base| base.shifts(date)))
            .map(<[Shift]>::to_vec)
            .unwrap_or_else(|| self.shifts(None, date));
        if resource
            .calendar
            .as_ref()
            .is_some_and(|calendar| !calendar.is_working(date))
            && resource.planning.calendar.shifts(date).is_none()
            && resource_base.and_then(|base| base.shifts(date)).is_none()
        {
            resource_slots.clear();
        }
        if named.is_none() {
            return resource_slots;
        }
        let task_slots = self.shifts(named, date);
        resource_slots
            .iter()
            .flat_map(|resource| {
                task_slots.iter().filter_map(|task| {
                    let start = resource.start.max(task.start);
                    let finish = resource.finish.min(task.finish);
                    (start < finish).then_some(Shift { start, finish })
                })
            })
            .collect()
    }

    pub fn ranges(
        &self,
        day: u64,
        task: Option<&TaskResources>,
        resource: Option<&Resource>,
    ) -> Result<Vec<Range<u64>>, PlanError> {
        let date = self.date(day)?;
        let shifts = match (task, resource) {
            (Some(task), Some(resource)) => self.worker_shifts(task, resource, date),
            (Some(task), None)
                if task.planning.calendar.is_none()
                    && !task.planning.ignore_resource_calendar
                    && task.work_resources().any(|(id, _)| {
                        let planning = &self.plan.resources.pool[&id].planning;
                        planning.base_calendar.is_some()
                            || planning.calendar != WorkingCalendar::default()
                    }) =>
            {
                let mut shifts: Vec<_> = task
                    .work_resources()
                    .flat_map(|(id, _)| {
                        self.worker_shifts(task, &self.plan.resources.pool[&id], date)
                    })
                    .collect();
                shifts.sort_unstable();
                let mut union: Vec<Shift> = Vec::new();
                for shift in shifts {
                    if let Some(previous) =
                        union.last_mut().filter(|last| last.finish >= shift.start)
                    {
                        previous.finish = previous.finish.max(shift.finish);
                    } else {
                        union.push(shift);
                    }
                }
                union
            }
            (task, _) => self.shifts(
                task.and_then(|task| task.planning.calendar.as_ref())
                    .map(|name| &self.plan.resources.calendars[name]),
                date,
            ),
        };
        Ok(shifts
            .into_iter()
            .map(|shift| day + u64::from(shift.start)..day + u64::from(shift.finish))
            .collect())
    }

    pub fn next_range(
        &self,
        mut from: u64,
        task: Option<&TaskResources>,
        resource: Option<&Resource>,
    ) -> Result<Range<u64>, PlanError> {
        let mut searched = 0;
        while from < self.end {
            let day = from / DAY * DAY;
            if let Some(shift) = self
                .ranges(day, task, resource)?
                .into_iter()
                .find(|shift| shift.end > from)
            {
                return Ok(shift.start.max(from)..shift.end);
            }
            from = day + DAY;
            searched += 1;
            if searched < 8 || from >= self.end {
                continue;
            }
            // With a fixed weekly pattern, eight empty dates prove there is no common shift
            // unless an exception or holiday affected those dates or changes the pattern later.
            let from_date = self.date(from)?;
            let window = self.date(from - 7 * DAY)?;
            let mut recent = self
                .plan
                .calendar
                .holidays
                .range(window..from_date)
                .next()
                .is_some();
            let mut future = None;
            let mut examine = |calendar: &WorkingCalendar| {
                for rule in &calendar.exceptions {
                    if rule.from < from_date && rule.through >= window {
                        recent = true;
                    }
                    if rule.from >= from_date {
                        future =
                            Some(future.map_or(rule.from, |date: NaiveDate| date.min(rule.from)));
                    }
                }
            };
            for name in [
                self.plan.resources.project_calendar.as_ref(),
                task.and_then(|task| task.planning.calendar.as_ref()),
            ]
            .into_iter()
            .flatten()
            {
                examine(&self.plan.resources.calendars[name]);
            }
            let mut old_holiday = false;
            let mut worker = |resource: &Resource| {
                examine(&resource.planning.calendar);
                if let Some(name) = &resource.planning.base_calendar {
                    examine(&self.plan.resources.calendars[name]);
                }
                old_holiday |= resource.calendar.as_ref().is_some_and(|calendar| {
                    calendar.holidays.range(window..from_date).next().is_some()
                });
            };
            match (task, resource) {
                (_, Some(resource)) => worker(resource),
                (Some(task), None) => {
                    for (id, _) in task.work_resources() {
                        worker(&self.plan.resources.pool[&id]);
                    }
                }
                _ => {}
            }
            if !recent && !old_holiday {
                let Some(date) = future else {
                    return Err(PlanError::Invalid(resource.map_or_else(
                        || "The task or project calendar has no available working time".into(),
                        |resource| {
                            format!(
                                "{} has no working time in common with the task calendar",
                                resource.name
                            )
                        },
                    )));
                };
                from = self.minute(date.and_time(NaiveTime::MIN));
                searched = 0;
            }
        }
        Err(PlanError::DateRange)
    }

    pub fn advance(
        &self,
        start: u64,
        minutes: u64,
        task: Option<&TaskResources>,
    ) -> Result<(u64, u64), PlanError> {
        self.advance_on(start, minutes, task, None)
    }

    fn advance_on(
        &self,
        start: u64,
        mut minutes: u64,
        task: Option<&TaskResources>,
        resource: Option<&Resource>,
    ) -> Result<(u64, u64), PlanError> {
        if minutes == 0 {
            return Ok((start, start));
        }
        let first = self.next_range(start, task, resource)?;
        let mut range = first.clone();
        while minutes > range.end - range.start {
            minutes -= range.end - range.start;
            range = self.next_range(range.end, task, resource)?;
        }
        Ok((first.start, range.start + minutes))
    }

    pub fn shift(&self, at: u64, lag: i64) -> Result<u64, PlanError> {
        self.shift_on(at, lag, None, None)
    }

    pub fn shift_on(
        &self,
        mut at: u64,
        lag: i64,
        task: Option<&TaskResources>,
        resource: Option<&Resource>,
    ) -> Result<u64, PlanError> {
        if lag >= 0 {
            return self
                .advance_on(at, lag as u64, task, resource)
                .map(|(_, end)| end);
        }
        let mut left = lag.unsigned_abs();
        while at > 0 {
            let day = (at - 1) / DAY * DAY;
            for slot in self.ranges(day, task, resource)?.into_iter().rev() {
                let end = slot.end.min(at);
                let available = end.saturating_sub(slot.start);
                if available >= left {
                    return Ok(end - left);
                }
                left -= available;
            }
            at = day;
        }
        Ok(0)
    }

    pub(crate) fn work_windows(
        &self,
        start: u64,
        finish: u64,
        task: Option<&TaskResources>,
        breaks: &[Range<u64>],
    ) -> Result<Vec<Range<u64>>, PlanError> {
        let mut result = Vec::new();
        let mut day = start / DAY * DAY;
        while day < finish {
            for window in self.ranges(day, task, None)? {
                let end = window.end.min(finish);
                let mut from = window.start.max(start);
                if from >= end {
                    continue;
                }
                for gap in breaks
                    .iter()
                    .filter(|gap| gap.end > window.start && gap.start < end)
                {
                    if from < gap.start {
                        result.push(from..gap.start);
                    }
                    from = from.max(gap.end);
                }
                if from < end {
                    result.push(from..end);
                }
            }
            day += DAY;
        }
        Ok(result)
    }

    pub fn work_between(
        &self,
        start: u64,
        end: u64,
        task: Option<&TaskResources>,
    ) -> Result<u64, PlanError> {
        self.work_between_on(start, end, task, None)
    }

    pub fn work_between_on(
        &self,
        start: u64,
        end: u64,
        task: Option<&TaskResources>,
        resource: Option<&Resource>,
    ) -> Result<u64, PlanError> {
        let mut total = 0;
        let mut day = start / DAY * DAY;
        while day < end {
            for slot in self.ranges(day, task, resource)? {
                total += slot.end.min(end).saturating_sub(slot.start.max(start));
            }
            day += DAY;
        }
        Ok(total)
    }
}
