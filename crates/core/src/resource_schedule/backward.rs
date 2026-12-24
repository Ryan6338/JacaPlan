use super::{DAY, Placement, ResourceScheduler, Span, effort, span_minutes, union_ranges};
use crate::{
    PlanError, ResourceId, TaskResources,
    schedule::{LateLinks, last_matching},
};
use chrono::NaiveTime;
use std::ops::{Bound, Range, RangeInclusive};

#[derive(Clone, Copy)]
pub(crate) struct PlacementBounds {
    pub earliest_start: u64,
    pub earliest_finish: u64,
    pub latest_start: u64,
    pub latest_finish: u64,
}

impl PlacementBounds {
    fn contains(self, placement: &Placement) -> bool {
        placement.start >= self.earliest_start
            && placement.start <= self.latest_start
            && placement.finish >= self.earliest_finish
            && placement.finish <= self.latest_finish
    }
}

struct WorkDeadline {
    resource: ResourceId,
    minutes: u64,
    finish: u64,
}

impl WorkDeadline {
    fn met(&self, placement: &Placement) -> bool {
        let assignment = placement
            .assignments
            .iter()
            .find(|row| row.id == self.resource);
        assignment.is_none_or(|row| {
            let mut left = self.minutes;
            for span in &row.spans {
                let length = span.range.end - span.range.start;
                if left <= length {
                    return span.range.start + left <= self.finish;
                }
                left -= length;
            }
            row.spans
                .last()
                .is_none_or(|span| span.range.end <= self.finish)
        })
    }
}

struct PercentageSearch<'a, 'plan, F, S> {
    scheduler: &'a ResourceScheduler<'plan>,
    links: &'a LateLinks,
    forecast: &'a F,
    fits: &'a S,
    segmented: bool,
}

impl<F, S> PercentageSearch<'_, '_, F, S>
where
    F: Fn(u64) -> Result<Placement, PlanError>,
    S: Fn(&Placement) -> bool,
{
    fn latest(
        &self,
        first: (u64, Placement),
        last: (u64, Placement),
    ) -> Result<Option<(u64, Placement)>, PlanError> {
        let calendar = &self.scheduler.calendar;
        if (self.fits)(&last.1) && self.links.accepts(calendar, &last.1) {
            return Ok(Some(last));
        }
        if first.0 == last.0
            || first.1 == last.1
            || !self.links.may_fit(
                calendar,
                &first.1,
                &last.1,
                working_duration_bounds(&first.1, &last.1, self.segmented),
            )
        {
            return Ok(None);
        }
        // A variable lag can become feasible again across a shift boundary. Search
        // the later half first and discard an interval only when its dates prove it infeasible.
        let middle = first.0 + (last.0 - first.0) / 2;
        let next = middle + 1;
        if next < last.0
            && let Some(match_) = self.latest((next, (self.forecast)(next)?), last)?
        {
            return Ok(Some(match_));
        }
        if middle == first.0 {
            return Ok(
                ((self.fits)(&first.1) && self.links.accepts(calendar, &first.1)).then_some(first),
            );
        }
        self.latest(first, (middle, (self.forecast)(middle)?))
    }
}

fn working_duration_bounds(
    first: &Placement,
    last: &Placement,
    segmented: bool,
) -> RangeInclusive<u64> {
    if segmented {
        // Each movable variable-duration assignment consumes a fixed amount of its own
        // calendar. Its union contains the longest assignment and is no larger than
        // their sum, plus calendar time before the first assignment.
        let longest = first
            .assignments
            .iter()
            .map(|row| span_minutes(&row.spans))
            .max()
            .unwrap_or_default();
        let combined: u64 = first
            .assignments
            .iter()
            .map(|row| span_minutes(&row.spans))
            .sum();
        let end_of_leading = last
            .assignments
            .iter()
            .filter_map(|row| row.spans.first())
            .map(|span| span.range.start)
            .min()
            .unwrap_or(last.finish);
        return longest..=combined.saturating_add(end_of_leading.saturating_sub(first.start));
    }
    // Working duration is measured across the task's calendar. Between these two
    // placements it can gain or lose at most the corresponding elapsed edge movement.
    let start_change = last.start.saturating_sub(first.start);
    let finish_change = last.finish.saturating_sub(first.finish);
    let minimum = first
        .remaining_duration
        .saturating_sub(start_change)
        .max(last.remaining_duration.saturating_sub(finish_change));
    let maximum = first
        .remaining_duration
        .saturating_add(finish_change)
        .min(last.remaining_duration.saturating_add(start_change));
    minimum..=maximum
}

impl ResourceScheduler<'_> {
    pub fn latest(
        &self,
        index: usize,
        bounds: PlacementBounds,
        links: &LateLinks,
    ) -> Result<Option<(u64, Placement)>, PlanError> {
        self.latest_excluding(index, bounds, &[], &[], links)
    }

    pub fn restore_group_splits_backward(
        &self,
        index: usize,
        bounds: PlacementBounds,
        links: &LateLinks,
    ) -> Result<Option<Placement>, PlanError> {
        let pauses = self.recorded_group_pauses(index);
        Ok(self
            .latest_excluding(index, bounds, &pauses, &[], links)?
            .map(|(_, mut placement)| {
                placement.capacity_pauses = pauses;
                placement
            }))
    }

    fn latest_excluding(
        &self,
        index: usize,
        bounds: PlacementBounds,
        blocked: &[Range<u64>],
        deadlines: &[WorkDeadline],
        links: &LateLinks,
    ) -> Result<Option<(u64, Placement)>, PlanError> {
        let ceiling = bounds.latest_start.min(bounds.latest_finish);
        if bounds.earliest_start > ceiling {
            return Ok(None);
        }
        let fits = |row: &Placement| {
            row.start <= bounds.latest_start
                && row.finish <= bounds.latest_finish
                && deadlines.iter().all(|deadline| deadline.met(row))
        };
        let forecast = |at| self.forecast(index, at, false, blocked);
        let first = match forecast(bounds.earliest_start) {
            Ok(row) if fits(&row) => row,
            Ok(_) | Err(PlanError::DateRange) => return Ok(None),
            // Excluding time can leave an otherwise valid fixed-duration assignment with no shift.
            Err(PlanError::Invalid(_)) if !blocked.is_empty() => return Ok(None),
            Err(error) => return Err(error),
        };
        let at = last_matching(bounds.earliest_start, ceiling, |at| {
            forecast(at).is_ok_and(|row| fits(&row))
        });
        let row = forecast(at)?;
        if !links.varies() || links.accepts(&self.calendar, &row) {
            return Ok(bounds.contains(&row).then_some((at, row)));
        }
        let settings = self
            .calendar
            .plan
            .resources
            .tasks
            .get(&self.calendar.plan.tasks[index].id);
        let leveled = self.level_segments();
        let segmented = leveled
            || !blocked.is_empty()
            || settings.is_some_and(|settings| {
                !settings.planning.splits.is_empty()
                    || settings
                        .planning
                        .assignments
                        .values()
                        .any(|row| !row.splits.is_empty())
            });
        let search = PercentageSearch {
            scheduler: self,
            links,
            forecast: &forecast,
            fits: &fits,
            segmented,
        };
        Ok(search
            .latest((bounds.earliest_start, first), (at, row))?
            .filter(|(_, row)| bounds.contains(row)))
    }

    pub fn level_backward(
        &self,
        index: usize,
        natural: &Placement,
        bounds: PlacementBounds,
        links: &LateLinks,
    ) -> Result<Option<Placement>, PlanError> {
        let plan = self.calendar.plan;
        let task = &plan.tasks[index];
        let Some(settings) = plan.resources.tasks.get(&task.id) else {
            return Ok(None);
        };
        let options = self.level_options();
        if !self.in_level_range(natural) {
            return Ok(None);
        }
        if options.independent {
            return self.level_assignments_backward(
                settings,
                natural,
                bounds,
                links,
                self.allows_leveling_splits(task.id),
                |id| self.selected(task.id, id),
            );
        }
        let mut candidate = natural.clone();
        let mut blocked = Vec::new();
        let mut deadlines = Vec::<WorkDeadline>::new();
        loop {
            let conflict = candidate
                .assignments
                .iter()
                .filter(|row| self.selected(task.id, row.id))
                .filter_map(|row| {
                    let conflict = self.assignment_collision(row.id, &row.spans, true)?;
                    let minutes = row
                        .spans
                        .iter()
                        .map(|span| {
                            span.range
                                .end
                                .min(conflict.end)
                                .saturating_sub(span.range.start)
                        })
                        .sum();
                    Some((conflict, row.id, minutes))
                })
                .max_by_key(|(conflict, _, _)| (conflict.end, conflict.start));
            let Some((conflict, resource, minutes)) = conflict else {
                candidate.capacity_pauses = blocked;
                return Ok(Some(candidate));
            };
            if self.allows_leveling_splits(task.id) {
                blocked.push(conflict);
                blocked = union_ranges(blocked);
            } else {
                deadlines.push(WorkDeadline {
                    resource,
                    minutes,
                    finish: conflict.start,
                });
            }
            let Some((_, row)) =
                self.latest_excluding(index, bounds, &blocked, &deadlines, links)?
            else {
                return Ok(None);
            };
            candidate = row;
        }
    }

    pub fn restore_assignment_delays_backward(
        &self,
        index: usize,
        mut placed: Placement,
        bounds: PlacementBounds,
        links: &LateLinks,
    ) -> Result<Option<Placement>, PlanError> {
        let plan = self.calendar.plan;
        let task = plan.tasks[index].id;
        let Some(settings) = plan
            .resources
            .tasks
            .get(&task)
            .filter(|settings| settings.planning.has_assignment_leveling())
        else {
            return Ok(Some(placed));
        };
        let mut group = self.task_breaks(Some(settings));
        group.extend(placed.capacity_pauses.iter().cloned());
        for row in &mut placed.assignments {
            let Some(last) = row.spans.last() else {
                continue;
            };
            let Some(detail) =
                settings.planning.assignments.get(&row.id).filter(|row| {
                    row.leveling_delay_minutes < 0 || !row.leveling_splits.is_empty()
                })
            else {
                continue;
            };
            let worker = &plan.resources.pool[&row.id];
            let end = self.calendar.shift_on(
                last.range.end,
                detail.leveling_delay_minutes,
                Some(settings),
                Some(worker),
            )?;
            let earliest = detail.resume.map_or(bounds.earliest_start, |at| {
                bounds.earliest_start.max(self.calendar.minute(at))
            });
            let individual = self.pauses_from_splits(&detail.leveling_splits);
            let mut blocked = group.clone();
            blocked.extend(self.pauses_from_splits(&detail.splits));
            blocked.extend(individual.iter().cloned());
            let Some(spans) = self.collect_before(
                settings,
                row.id,
                earliest..end,
                span_minutes(&row.spans),
                row.units,
                &union_ranges(blocked),
            )?
            else {
                return Ok(None);
            };
            row.spans = effort::overlay(spans, &effort::from_spans(&row.spans));
            row.leveling_delay = Some(detail.leveling_delay_minutes);
            row.capacity_pauses = individual;
        }
        if placed.has_assignment_leveling() {
            placed.refresh_assignments(settings, true, &self.calendar)?;
        }
        Ok((bounds.contains(&placed) && links.accepts(&self.calendar, &placed)).then_some(placed))
    }

    fn level_assignments_backward(
        &self,
        settings: &TaskResources,
        natural: &Placement,
        bounds: PlacementBounds,
        links: &LateLinks,
        split: bool,
        selected: impl Fn(ResourceId) -> bool,
    ) -> Result<Option<Placement>, PlanError> {
        let mut placed = natural.clone();
        for index in 0..placed.assignments.len() {
            let row = &placed.assignments[index];
            let Some(last) = row.spans.last() else {
                continue;
            };
            if !selected(row.id)
                || !row.spans.iter().any(|span| {
                    self.collision_before(row.id, &span.range, span.units)
                        .is_some()
                })
            {
                continue;
            }
            let earliest = settings
                .planning
                .assignments
                .get(&row.id)
                .and_then(|progress| progress.resume)
                .map_or(bounds.earliest_start, |resume| {
                    bounds.earliest_start.max(self.calendar.minute(resume))
                });
            let mut pauses = self.task_breaks(Some(settings));
            if let Some(detail) = settings.planning.assignments.get(&row.id) {
                pauses.extend(self.pauses_from_splits(&detail.splits));
                pauses = union_ranges(pauses);
            }
            let mut capacity_pauses = Vec::new();
            let mut end = last.range.end;
            let minutes = span_minutes(&row.spans);
            let bands = effort::from_spans(&row.spans);
            let spans = loop {
                let Some(spans) = self.collect_before(
                    settings,
                    row.id,
                    earliest..end,
                    minutes,
                    row.units,
                    &pauses,
                )?
                else {
                    break None;
                };
                let spans = effort::overlay(spans, &bands);
                let conflict = spans
                    .iter()
                    .rev()
                    .find_map(|span| self.collision_before(row.id, &span.range, span.units));
                let Some(conflict) = conflict else {
                    break Some(spans);
                };
                capacity_pauses.push(conflict.clone());
                if split {
                    pauses.push(conflict);
                    pauses = union_ranges(pauses);
                } else {
                    end = conflict.start;
                }
            };
            let Some(spans) = spans else { continue };
            if spans == row.spans {
                continue;
            }
            let worker = &self.calendar.plan.resources.pool[&row.id];
            let delay = match spans.last() {
                Some(before) => self.calendar.work_between_on(
                    before.range.end,
                    last.range.end,
                    Some(settings),
                    Some(worker),
                )?,
                None => 0,
            };
            let mut tentative = placed.clone();
            tentative.assignments[index].spans = spans;
            tentative.assignments[index].leveling_delay = Some(-(delay as i64));
            tentative.assignments[index].capacity_pauses = capacity_pauses;
            tentative.refresh_assignments(settings, true, &self.calendar)?;
            if bounds.contains(&tentative) && links.accepts(&self.calendar, &tentative) {
                placed = tentative;
            }
        }
        Ok(Some(placed))
    }

    fn collect_before(
        &self,
        settings: &TaskResources,
        id: ResourceId,
        window: Range<u64>,
        mut needed: u64,
        units: u64,
        pauses: &[Range<u64>],
    ) -> Result<Option<Vec<Span>>, PlanError> {
        let resource = &self.calendar.plan.resources.pool[&id];
        let mut end = window.end;
        let mut spans = Vec::new();
        while end > window.start && needed > 0 {
            let day = (end - 1) / DAY * DAY;
            let slots = self.calendar.ranges(day, Some(settings), Some(resource))?;
            for slot in slots.into_iter().rev() {
                let start = slot.start.max(window.start);
                end = end.min(slot.end);
                while end > start && needed > 0 {
                    let clipped = end.saturating_sub(needed).max(start);
                    let blocked = pauses
                        .iter()
                        .rev()
                        .find(|pause| pause.start < end && pause.end > clipped);
                    let from = blocked.map_or(clipped, |pause| clipped.max(pause.end));
                    if from < end {
                        spans.push(Span {
                            range: from..end,
                            units,
                        });
                        needed -= end - from;
                    }
                    end = blocked.map_or(from, |pause| pause.start);
                }
            }
            end = end.min(day);
        }
        spans.reverse();
        Ok((needed == 0).then_some(spans))
    }

    pub(super) fn collision_before(
        &self,
        id: ResourceId,
        span: &Range<u64>,
        units: u64,
    ) -> Option<Range<u64>> {
        if self.level_options().interval != crate::ConflictInterval::Minute {
            return self.period_collision(id, span, units, true);
        }
        if units == 0 {
            return None;
        }
        let resource = &self.calendar.plan.resources.pool[&id];
        let date = self.calendar.date(span.start).ok()?;
        let capacity = u64::from(resource.capacity_on(date));
        let day = span.start / DAY * DAY;
        if units > capacity {
            let periods = &resource.planning.capacity;
            let index = periods.partition_point(|period| period.through < date);
            let containing = periods.get(index).filter(|period| period.from <= date);
            let from = containing.map(|period| period.from).or_else(|| {
                index
                    .checked_sub(1)
                    .and_then(|prior| periods[prior].through.succ_opt())
            });
            let to = containing
                .and_then(|period| period.through.succ_opt())
                .or_else(|| periods.get(index).map(|period| period.from));
            let minute =
                |day: chrono::NaiveDate| self.calendar.minute(day.and_time(NaiveTime::MIN));
            return Some(from.map_or(0, minute)..to.map_or(self.calendar.end, minute));
        }
        let load = self.loads.get(&id)?;
        let spare = capacity - units;
        let mut end = span.end;
        for (&at, &used) in load
            .range((Bound::Unbounded, Bound::Excluded(span.end)))
            .rev()
        {
            if end <= span.start {
                break;
            }
            if used > spare {
                return Some(at.max(day)..end);
            }
            end = at;
        }
        None
    }
}
