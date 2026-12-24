use crate::{
    AssignmentTiming, Plan, PlanError, PlannedWorkPeriod, PlannedWorkProfile, ResourceId, Schedule,
    TaskId, WorkContour, WorkDuration, WorkingTime, contour::apportioned, planning::ensure,
};
use chrono::{Days, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Timelike};
use std::ops::Range;

struct Slot {
    range: Range<NaiveDateTime>,
    work: u64,
}

pub(super) fn hour_window(hour: NaiveDateTime) -> Result<Range<NaiveDateTime>, PlanError> {
    ensure(
        crate::rules::valid_minute(hour) && hour.minute() == 0,
        "Choose the start of an hour.",
    )?;
    Ok(hour..hour
        .checked_add_signed(TimeDelta::hours(1))
        .ok_or(PlanError::DateRange)?)
}

pub(super) fn post_hour(
    plan: &mut Plan,
    task: TaskId,
    resource: ResourceId,
    hour: NaiveDateTime,
    overtime: bool,
    work: WorkDuration,
) -> Result<(), PlanError> {
    let window = hour_window(hour)?;
    let settings = plan
        .resources
        .tasks
        .get(&task)
        .filter(|settings| settings.work_resources().any(|(id, _)| id == resource))
        .ok_or_else(|| PlanError::Invalid("Choose an existing work assignment.".into()))?;
    let existing = settings
        .planning
        .assignments
        .get(&resource)
        .and_then(|progress| progress.actual_hours.get(&hour))
        .copied()
        .unwrap_or_default();
    if !work.is_zero() {
        let calendar = WorkingTime::new(plan)?;
        let available: u64 = calendar
            .ranges(task, Some(resource), window.start, window.end)?
            .iter()
            .map(minutes)
            .sum();
        let other = if overtime {
            existing.regular
        } else {
            existing.overtime
        };
        ensure(
            available != 0,
            "This hour has no working time on the assignment calendar.",
        )?;
        ensure(
            work.minutes().saturating_add(other.minutes()) <= available,
            "The regular and overtime work exceeds the working minutes in this hour.",
        )?;
    }
    let Some(settings) = plan.resources.tasks.get_mut(&task) else {
        return Err(PlanError::MissingTask(task));
    };
    let progress = settings.planning.assignments.entry(resource).or_default();
    let mut hour_row = existing;
    let total = progress.actual.entry(hour.date()).or_default();
    let (previous, daily) = if overtime {
        (&mut hour_row.overtime, &mut total.overtime)
    } else {
        (&mut hour_row.regular, &mut total.regular)
    };
    let amount = daily
        .minutes()
        .checked_sub(previous.minutes())
        .ok_or_else(|| {
            PlanError::Invalid("Hourly work exceeds the existing daily total.".into())
        })?;
    *daily = WorkDuration::from_minutes(amount + work.minutes());
    *previous = work;
    if hour_row == crate::ActualWork::default() {
        progress.actual_hours.remove(&hour);
    } else {
        progress.actual_hours.insert(hour, hour_row);
    }
    if *total == crate::ActualWork::default() {
        progress.actual.remove(&hour.date());
    }
    Ok(())
}

fn minutes(range: &Range<NaiveDateTime>) -> u64 {
    (range.end - range.start).num_minutes() as u64
}

fn clip(slot: &Slot, range: Range<NaiveDateTime>) -> Option<Slot> {
    let from = range.start.max(slot.range.start);
    let through = range.end.min(slot.range.end);
    if from >= through {
        return None;
    }
    let amount = |at| {
        apportioned(
            slot.work,
            minutes(&(slot.range.start..at)),
            minutes(&slot.range),
        )
    };
    Some(Slot {
        range: from..through,
        work: amount(through) - amount(from),
    })
}

pub(super) fn edit(
    plan: &mut Plan,
    schedule: &Schedule,
    task: TaskId,
    resource: Option<ResourceId>,
    date: NaiveDate,
    days: u16,
    work: WorkDuration,
) -> Result<(), PlanError> {
    ensure(
        (1..=366).contains(&days),
        "Enter a work period from 1 to 366 days.",
    )?;
    let end = date
        .checked_add_days(Days::new(days.into()))
        .ok_or(PlanError::DateRange)?;
    edit_between(
        plan,
        schedule,
        task,
        resource,
        date.and_time(NaiveTime::MIN)..end.and_time(NaiveTime::MIN),
        work,
    )
}

pub(super) fn edit_between(
    plan: &mut Plan,
    schedule: &Schedule,
    task: TaskId,
    resource: Option<ResourceId>,
    input: Range<NaiveDateTime>,
    work: WorkDuration,
) -> Result<(), PlanError> {
    let index = super::find(plan, task)?;
    ensure(
        work.minutes() <= crate::work::MAX_WORK_DAYS * crate::MINUTES_PER_DAY,
        "Planned work exceeds the supported range.",
    )?;
    let timing = &schedule.rows[index];
    ensure(
        timing.active && timing.scheduled,
        "Schedule the task before entering planned work.",
    )?;
    let settings = plan
        .resources
        .tasks
        .get(&task)
        .ok_or_else(|| PlanError::Invalid("Choose an unfinished work assignment.".into()))?;
    let rows: Vec<_> = settings
        .work_resources()
        .filter(|(id, _)| resource.is_none_or(|resource| *id == resource))
        .filter_map(|(id, units)| {
            schedule
                .resources
                .assignments
                .get(&id)?
                .iter()
                .find(|row| row.task == task && !row.completed)
                .map(|row| (row, units))
        })
        .collect();
    ensure(!rows.is_empty(), "Choose an unfinished work assignment.")?;
    let mut forecasts = Vec::new();
    for (row, units) in rows {
        let slots = forecast_slots(plan, timing, row, &input, !work.is_zero())?;
        let (length, total) = slots
            .iter()
            .filter_map(|slot| clip(slot, input.clone()))
            .fold((0, 0), |(length, total), slot| {
                (length + minutes(&slot.range), total + slot.work)
            });
        if length > 0 {
            forecasts.push((row.resource, slots, length, total, units));
        }
    }
    if forecasts.is_empty() {
        ensure(
            work.is_zero(),
            "There is no remaining working time in this period.",
        )?;
        return Ok(());
    }
    if let Some(resource) = resource {
        let (_, slots, length, _, _) = forecasts.pop().expect("the edited assignment is present");
        return update_profile(plan, task, resource, &input, slots, length, work.minutes());
    }
    let total_work: u64 = forecasts.iter().map(|(_, _, _, total, _)| *total).sum();
    let weight = |length: u64, current: u64, units: u32| {
        if total_work == 0 {
            u128::from(length) * u128::from(units)
        } else {
            u128::from(current)
        }
    };
    let total_weight: u128 = forecasts
        .iter()
        .map(|(_, _, length, current, units)| weight(*length, *current, *units))
        .sum();
    let mut elapsed = 0u128;
    let mut allocated = 0;
    for (resource, slots, length, current, units) in forecasts {
        elapsed += weight(length, current, units);
        let subtotal =
            ((u128::from(work.minutes()) * elapsed + total_weight / 2) / total_weight) as u64;
        let replacement = subtotal - allocated;
        allocated = subtotal;
        if replacement != current {
            update_profile(plan, task, resource, &input, slots, length, replacement)?;
        }
    }
    Ok(())
}

fn forecast_slots(
    plan: &Plan,
    timing: &crate::Timing,
    row: &AssignmentTiming,
    input: &Range<NaiveDateTime>,
    extend: bool,
) -> Result<Vec<Slot>, PlanError> {
    let task = row.task;
    let resource = row.resource;
    let settings = &plan.resources.tasks[&task];
    let mut slots: Vec<_> = row
        .remaining_work_segments
        .iter()
        .map(|(start, end, work)| Slot {
            range: start.datetime()..end.datetime(),
            work: work.minutes(),
        })
        .collect();
    let start = slots.first().map_or_else(
        || timing.remaining_start.unwrap_or(row.start).datetime(),
        |slot| slot.range.start,
    );
    let old_end = slots.last().map_or(start, |slot| slot.range.end);

    if input.start >= old_end && extend {
        ensure(
            (input.end.date() - old_end.date()).num_days() <= crate::work::MAX_WORK_DAYS as i64,
            "The work period is outside the assignment planning range.",
        )?;
        let calendar = WorkingTime::new(plan)?;
        let horizon = old_end..input.end;
        let slots_in_calendar =
            calendar.ranges(task, Some(resource), horizon.start, horizon.end)?;
        let mut pauses: Vec<_> = settings
            .planning
            .splits
            .iter()
            .chain(&settings.planning.leveling_splits)
            .chain(row.splits.iter())
            .chain(&row.leveling_splits)
            .map(|split| split.pause..split.resume)
            .collect();
        pauses.sort_by_key(|pause| (pause.start, pause.end));
        let mut combined = Vec::<Range<NaiveDateTime>>::new();
        for pause in pauses {
            if let Some(last) = combined.last_mut().filter(|last| pause.start <= last.end) {
                last.end = last.end.max(pause.end);
            } else {
                combined.push(pause);
            }
        }
        let pauses = combined;
        let mut first = 0;
        for range in slots_in_calendar {
            first += pauses[first..].partition_point(|pause| pause.end <= range.start);
            let mut from = range.start;
            for pause in pauses[first..]
                .iter()
                .take_while(|pause| pause.start < range.end)
            {
                if from < pause.start {
                    slots.push(Slot {
                        range: from..pause.start,
                        work: 0,
                    });
                }
                from = from.max(pause.end);
            }
            if from < range.end {
                slots.push(Slot {
                    range: from..range.end,
                    work: 0,
                });
            }
        }
    }

    Ok(slots)
}

fn update_profile(
    plan: &mut Plan,
    task: TaskId,
    resource: ResourceId,
    input: &Range<NaiveDateTime>,
    slots: Vec<Slot>,
    affected: u64,
    work: u64,
) -> Result<(), PlanError> {
    let progress = plan
        .resources
        .tasks
        .get_mut(&task)
        .expect("task has assignments")
        .planning
        .assignments
        .entry(resource)
        .or_default();
    let mut periods = Vec::<PlannedWorkPeriod>::with_capacity(slots.len());
    let mut push = |slot: Slot| {
        let duration = minutes(&slot.range);
        if slot.work == 0
            && let Some(prior) = periods.last_mut().filter(|row| row.work.is_zero())
        {
            prior.minutes += duration;
        } else {
            periods.push(PlannedWorkPeriod {
                minutes: duration,
                work: WorkDuration::from_minutes(slot.work),
            });
        }
    };
    let mut elapsed = 0;
    let mut allocated = 0;
    for slot in slots {
        if let Some(before) = clip(&slot, slot.range.start..input.start) {
            push(before);
        }
        if let Some(mut replaced) = clip(&slot, input.clone()) {
            elapsed += minutes(&replaced.range);
            let total = apportioned(work, elapsed, affected);
            replaced.work = total - allocated;
            allocated = total;
            push(replaced);
        }
        if let Some(after) = clip(&slot, input.end..slot.range.end) {
            push(after);
        }
    }
    let profile = PlannedWorkProfile {
        posted: WorkDuration::from_minutes(progress.actual_regular_minutes()),
        periods,
    };
    ensure(
        profile.valid(),
        "The work profile exceeds the supported range.",
    )?;
    progress.remaining = None;
    progress.contour = WorkContour::Contoured;
    progress.work_profile = Some(profile);
    Ok(())
}
