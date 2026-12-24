use super::{ResourceScheduler, load_at};
use crate::{
    ConflictInterval, Overallocation, PlanError, ResourceId, TaskId,
    planning::MINUTES_PER_CALENDAR_DAY as DAY,
};
use chrono::{Datelike, Days, NaiveDate, NaiveTime};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::{Bound, Range},
};

impl ResourceScheduler<'_> {
    pub(crate) fn in_level_range(&self, placement: &super::Placement) -> bool {
        let options = self.level_options();
        let first = options.from.map(|date| self.date_minute(date));
        let last = self.level_deadline(None);
        first.is_none_or(|from| placement.start >= from)
            && last.is_none_or(|to| placement.finish <= to)
    }

    pub(super) fn level_deadline(&self, deadline: Option<u64>) -> Option<u64> {
        let end = self
            .level_options()
            .through
            .and_then(|date| date.succ_opt())
            .map(|day| self.date_minute(day).min(self.calendar.end));
        match (end, deadline) {
            (Some(a), Some(b)) => Some(a.min(b)),
            _ => end.or(deadline),
        }
    }

    fn date_minute(&self, date: NaiveDate) -> u64 {
        let first = self
            .calendar
            .date(0)
            .expect("the timetable starts on a supported date");
        self.calendar
            .minute(date.max(first).and_time(NaiveTime::MIN))
    }

    fn bucket(&self, at: u64) -> Result<Range<u64>, PlanError> {
        let date = self.calendar.date(at)?;
        let (start, end) = match self.level_options().interval {
            ConflictInterval::Minute => return Ok(at..at + 1),
            ConflictInterval::Hour => return Ok((at / 60 * 60)..((at / 60 + 1) * 60)),
            ConflictInterval::Day => return Ok((at / DAY * DAY)..((at / DAY + 1) * DAY)),
            ConflictInterval::Week => {
                let start = date
                    .checked_sub_days(Days::new(u64::from(date.weekday().num_days_from_monday())))
                    .ok_or(PlanError::DateRange)?;
                (start, start.checked_add_days(Days::new(7)))
            }
            ConflictInterval::Month => {
                let start = date.with_day(1).ok_or(PlanError::DateRange)?;
                let next = start
                    .checked_add_days(Days::new(32))
                    .and_then(|day| day.with_day(1));
                (start, next)
            }
        };
        let minute = |date: NaiveDate| self.date_minute(date);
        Ok(minute(start)..end.map_or(self.calendar.end, minute).min(self.calendar.end))
    }

    fn capacity(&self, resource: ResourceId, bucket: &Range<u64>) -> Result<u128, PlanError> {
        let resource = &self.calendar.plan.resources.pool[&resource];
        let mut capacity = 0;
        for day in (bucket.start / DAY * DAY..bucket.end).step_by(DAY as usize) {
            let date = self.calendar.date(day)?;
            let minutes: u64 = self
                .calendar
                .ranges(day, Some(&crate::TaskResources::default()), Some(resource))?
                .into_iter()
                .map(|shift| overlap(&shift, bucket))
                .sum();
            capacity += u128::from(minutes) * u128::from(resource.capacity_on(date));
        }
        Ok(capacity)
    }

    fn load_in(&self, resource: ResourceId, range: &Range<u64>) -> u128 {
        let Some(load) = self.loads.get(&resource) else {
            return 0;
        };
        let mut last = range.start;
        let mut current = load_at(load, last);
        let mut total = 0;
        for (&at, &units) in load.range((Bound::Excluded(last), Bound::Excluded(range.end))) {
            total += u128::from(at - last) * u128::from(current);
            current = units;
            last = at;
        }
        total + u128::from(range.end - last) * u128::from(current)
    }

    pub(super) fn selected_collision(
        &self,
        resource: ResourceId,
        span: &Range<u64>,
        units: u64,
    ) -> Option<Range<u64>> {
        if self.level_options().interval == ConflictInterval::Minute {
            return self.collision(resource, span, units);
        }
        self.period_collision(resource, span, units, false)
    }

    pub(super) fn assignment_collision(
        &self,
        resource: ResourceId,
        spans: &[super::Span],
        last: bool,
    ) -> Option<Range<u64>> {
        let exact = self.level_options().interval == ConflictInterval::Minute;
        if exact {
            return if last {
                spans
                    .iter()
                    .rev()
                    .find_map(|span| self.collision_before(resource, &span.range, span.units))
            } else {
                spans
                    .iter()
                    .find_map(|span| self.collision(resource, &span.range, span.units))
            };
        }
        let mut buckets = BTreeMap::<u64, (u64, u128)>::new();
        for span in spans {
            let mut at = span.range.start;
            while at < span.range.end {
                let bucket = self.bucket(at).ok()?;
                let effort = u128::from(overlap(&span.range, &bucket)) * u128::from(span.units);
                buckets.entry(bucket.start).or_insert((bucket.end, 0)).1 += effort;
                at = bucket.end;
            }
        }
        let mut conflicts = buckets.into_iter().filter_map(|(start, (end, added))| {
            let bucket = start..end;
            (self.load_in(resource, &bucket) + added > self.capacity(resource, &bucket).ok()?)
                .then_some(bucket)
        });
        if last {
            conflicts.next_back()
        } else {
            conflicts.next()
        }
    }

    pub(super) fn period_collision(
        &self,
        resource: ResourceId,
        span: &Range<u64>,
        units: u64,
        last: bool,
    ) -> Option<Range<u64>> {
        if units == 0 || span.is_empty() {
            return None;
        }
        let mut at = span.start;
        let mut conflict = None;
        while at < span.end {
            let bucket = self.bucket(at).ok()?;
            let needed = u128::from(overlap(span, &bucket)) * u128::from(units);
            if self.load_in(resource, &bucket) + needed > self.capacity(resource, &bucket).ok()? {
                if !last {
                    return Some(bucket);
                }
                conflict = Some(bucket.clone());
            }
            at = bucket.end;
        }
        conflict
    }

    pub(super) fn period_conflicts(
        &self,
    ) -> Result<BTreeMap<ResourceId, Vec<Overallocation>>, PlanError> {
        let mut conflicts = BTreeMap::new();
        for (&resource, events) in &self.events {
            let mut buckets = BTreeMap::<u64, (u64, u64, BTreeSet<TaskId>)>::new();
            let mut active = BTreeMap::<TaskId, i64>::new();
            let mut previous = 0;
            for (&at, changes) in events {
                let units: i64 = active.values().sum();
                if units > 0 {
                    let mut from = previous;
                    while from < at {
                        let bucket = self.bucket(from)?;
                        let (end, peak, tasks) = buckets
                            .entry(bucket.start)
                            .or_insert_with(|| (bucket.end, 0, BTreeSet::new()));
                        *peak = (*peak).max(units as u64);
                        tasks.extend(active.keys().copied());
                        from = (*end).min(at);
                    }
                }
                for &(task, delta) in changes {
                    *active.entry(task).or_default() += delta;
                }
                active.retain(|_, units| *units > 0);
                previous = at;
            }
            for (start, (end, peak_units, tasks)) in buckets {
                let period = start..end;
                if self.load_in(resource, &period) > self.capacity(resource, &period)? {
                    conflicts
                        .entry(resource)
                        .or_insert_with(Vec::new)
                        .push(Overallocation {
                            start: self.calendar.point(start)?,
                            finish: self.calendar.point(end)?,
                            peak_units,
                            tasks,
                        });
                }
            }
        }
        Ok(conflicts)
    }
}

fn overlap(a: &Range<u64>, b: &Range<u64>) -> u64 {
    a.end.min(b.end).saturating_sub(a.start.max(b.start))
}
