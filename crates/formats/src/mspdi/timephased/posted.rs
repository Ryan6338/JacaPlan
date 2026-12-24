use super::{Element, Period, PeriodUnit, Window, minutes, read, read_amounts};
use crate::mspdi::rates;
use anyhow::{Context, Result, ensure};
use chrono::{Months, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta};
use jacaplan_core::{ActualWork, ResourceId, TaskId, WorkDuration, WorkingTime};
use std::collections::BTreeMap;

const MINUTES_PER_CALENDAR_DAY: u64 = 24 * 60;

#[derive(Default)]
pub(crate) struct PostedWork {
    pub days: BTreeMap<NaiveDate, ActualWork>,
    pub first: Option<NaiveDateTime>,
    pub last: Option<NaiveDateTime>,
}

impl PostedWork {
    pub fn read(
        node: Element<'_, '_>,
        calendar: &WorkingTime<'_>,
        task: TaskId,
        resource: ResourceId,
        reported_work: Option<u64>,
        reported_overtime: Option<u64>,
    ) -> Result<Self> {
        let regular = read_track(node, "2", calendar, task, resource)?;
        let overtime = read_track(node, "3", calendar, task, resource)?;
        let (regular, overtime) =
            choose_layout(&regular, &overtime, reported_work, reported_overtime)?;
        let mut result = Self::default();
        for (track, extra) in [(regular, false), (overtime, true)] {
            for (&date, &amount) in &track.days {
                let row = result.days.entry(date).or_default();
                if extra {
                    row.overtime = WorkDuration::from_minutes(amount);
                } else {
                    row.regular = WorkDuration::from_minutes(amount);
                }
            }
            result.first = match (result.first, track.first) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (first, second) => first.or(second),
            };
            result.last = result.last.max(track.last);
        }
        Ok(result)
    }
}

#[derive(Default, Eq, PartialEq)]
struct Track {
    days: BTreeMap<NaiveDate, u64>,
    total: u64,
    first: Option<NaiveDateTime>,
    last: Option<NaiveDateTime>,
}

impl Track {
    fn add(&mut self, day: &Coverage, amount: u64) -> Option<()> {
        if amount != 0 {
            let entry = self.days.entry(day.first.date()).or_default();
            *entry = entry.checked_add(amount)?;
            self.total = self.total.checked_add(amount)?;
            self.first = Some(self.first.map_or(day.first, |first| first.min(day.first)));
            self.last = self.last.max(Some(day.last));
        }
        Some(())
    }

    fn distribute(&mut self, days: &[Coverage], amount: u64) -> Option<()> {
        let covered: u64 = days.iter().map(|day| day.minutes).sum();
        if covered == 0 {
            return Some(());
        }
        let mut used = 0;
        let mut previous = 0;
        for day in days {
            used += day.minutes;
            let next = scale(amount, used, covered)?;
            self.add(day, next - previous)?;
            previous = next;
        }
        Some(())
    }
}

#[derive(Default)]
struct Layouts {
    combined: Track,
    repeated: Option<Track>,
}

fn choose_layout<'a>(
    regular: &'a Layouts,
    overtime: &'a Layouts,
    reported_work: Option<u64>,
    reported_overtime: Option<u64>,
) -> Result<(&'a Track, &'a Track)> {
    // The interchange schema describes a value per unit. Some writers use the total
    // for the full window instead, so use the assignment's own totals when available.
    let choices = |track: &'a Layouts| {
        [
            track
                .repeated
                .as_ref()
                .filter(|&row| row != &track.combined),
            Some(&track.combined),
        ]
    };
    let mut options = Vec::new();
    for regular in choices(regular).into_iter().flatten() {
        for overtime in choices(overtime).into_iter().flatten() {
            if reported_overtime
                .is_some_and(|reported| overtime.total != 0 && overtime.total != reported)
            {
                continue;
            }
            let actual_overtime = reported_overtime.unwrap_or(overtime.total);
            if reported_work.is_some_and(|reported| {
                regular.total != 0 && regular.total.checked_add(actual_overtime) != Some(reported)
            }) {
                continue;
            }
            options.push((regular, overtime));
        }
    }
    if reported_work.is_some() {
        ensure!(
            options.len() <= 1,
            "Source actual work totals allow more than one daily allocation"
        );
    } else if reported_overtime.is_some()
        && let Some((_, chosen)) = options.first()
    {
        ensure!(
            options.iter().all(|(_, overtime)| overtime == chosen),
            "Source actual overtime totals allow more than one daily allocation"
        );
    }
    options
        .into_iter()
        .next()
        .context("Source actual work does not match its timephased work totals")
}

#[derive(Clone)]
struct Coverage {
    first: NaiveDateTime,
    last: NaiveDateTime,
    minutes: u64,
}

fn coverage(ranges: &[Window], window: &Window) -> Vec<Coverage> {
    let first = ranges.partition_point(|range| range.end <= window.start);
    let mut days: Vec<Coverage> = Vec::new();
    for range in ranges[first..]
        .iter()
        .take_while(|range| range.start < window.end)
    {
        let date = range.start.date();
        let start = range.start.max(window.start);
        let end = range.end.min(window.end);
        let minutes = (end - start).num_minutes() as u64;
        if let Some(day) = days.last_mut().filter(|day| day.first.date() == date) {
            day.last = end;
            day.minutes += minutes;
        } else {
            days.push(Coverage {
                first: start,
                last: end,
                minutes,
            });
        }
    }
    days
}

fn read_track(
    node: Element<'_, '_>,
    kind: &str,
    calendar: &WorkingTime<'_>,
    task: TaskId,
    resource: ResourceId,
) -> Result<Layouts> {
    let mut result = Layouts {
        repeated: Some(Track::default()),
        ..Layouts::default()
    };
    let profile = if kind == "6" {
        read_amounts(node, kind, |row| {
            u64::try_from(rates::cost(row, "Value")?.unwrap_or_default())
                .context("Timephased actual cost exceeds the supported amount")
        })?
    } else {
        read(node, kind)?
    };
    let Some(profile) = profile else {
        return Ok(result);
    };
    for period in profile.periods.iter().filter(|period| period.amount > 0) {
        let window = &period.window;
        let ranges = calendar.ranges(task, Some(resource), window.start, window.end)?;
        if kind == "6" && window.start == window.end {
            let day = Coverage {
                first: window.start,
                last: window.end,
                minutes: 1,
            };
            result
                .combined
                .add(&day, period.amount)
                .context("Timephased actual cost exceeds the supported amount")?;
            if let Some(repeated) = &mut result.repeated
                && repeated.add(&day, period.amount).is_none()
            {
                result.repeated = None;
            }
            continue;
        }
        let mut days = coverage(&ranges, window);
        if days.is_empty() {
            // Explicit overtime can fall on a day when the resource calendar has no work.
            if minutes(window) <= MINUTES_PER_CALENDAR_DAY {
                days.push(Coverage {
                    first: window.start,
                    last: window.end,
                    minutes: minutes(window),
                });
            } else {
                ensure!(
                    matches!(kind, "3" | "6"),
                    "A timephased regular actual work period covers multiple nonworking dates"
                );
                days = coverage(&clock_days(window)?, window);
            }
        }
        result
            .combined
            .distribute(&days, period.amount)
            .context("Timephased actual amount exceeds the supported range")?;
        if let Some(repeated) = &mut result.repeated {
            let normalized = distribute_units(repeated, period, &ranges, &days);
            if normalized.is_none() {
                result.repeated = None;
            }
        }
    }
    Ok(result)
}

pub(crate) fn dated_actual_costs(
    node: Element<'_, '_>,
    calendar: &WorkingTime<'_>,
    task: TaskId,
    resource: ResourceId,
    reported: Option<u64>,
) -> Result<BTreeMap<NaiveDate, u64>> {
    let track = read_track(node, "6", calendar, task, resource)?;
    let repeated = track.repeated.filter(|row| row != &track.combined);
    let choices = repeated.into_iter().chain(std::iter::once(track.combined));
    let mut matching = choices.filter(|row| reported.is_none_or(|amount| row.total == amount));
    let chosen = matching
        .next()
        .context("ActualCost differs from its timephased amounts")?;
    ensure!(
        matching.next().is_none(),
        "ActualCost allows more than one dated allocation"
    );
    Ok(chosen.days)
}

fn clock_days(window: &Window) -> Result<Vec<Window>> {
    let mut start = window.start;
    let mut days = Vec::new();
    while start < window.end {
        let end = start
            .date()
            .succ_opt()
            .context("Invalid actual work date")?
            .and_time(NaiveTime::MIN)
            .min(window.end);
        days.push(start..end);
        start = end;
    }
    Ok(days)
}

fn distribute_units(
    out: &mut Track,
    period: &Period,
    ranges: &[Window],
    days: &[Coverage],
) -> Option<()> {
    if days.len() == 1 || period.unit.is_none() {
        return out.distribute(days, period.amount);
    }
    match period.unit? {
        unit @ (PeriodUnit::Minute | PeriodUnit::Hour) => {
            let covered = days.iter().map(|day| day.minutes).sum();
            let per = if unit == PeriodUnit::Minute { 1 } else { 60 };
            out.distribute(days, scale(period.amount, covered, per)?)
        }
        PeriodUnit::Day if minutes(&period.window) <= MINUTES_PER_CALENDAR_DAY => {
            out.distribute(days, period.amount)
        }
        PeriodUnit::Day => days.iter().try_for_each(|day| out.add(day, period.amount)),
        unit => {
            let fallback;
            let ranges = if ranges.is_empty() {
                fallback = clock_days(&period.window).ok()?;
                &fallback
            } else {
                ranges
            };
            let mut start = period.window.start;
            let mut bucket = 1;
            while start < period.window.end {
                let next = match unit {
                    PeriodUnit::Week => period
                        .window
                        .start
                        .checked_add_signed(TimeDelta::weeks(i64::from(bucket))),
                    PeriodUnit::Month => {
                        period.window.start.checked_add_months(Months::new(bucket))
                    }
                    PeriodUnit::Year => period
                        .window
                        .start
                        .checked_add_months(Months::new(12 * bucket)),
                    _ => None,
                }?;
                let finish = next.min(period.window.end);
                out.distribute(&coverage(ranges, &(start..finish)), period.amount)?;
                start = finish;
                bucket += 1;
            }
            Some(())
        }
    }
}

fn scale(amount: u64, part: u64, whole: u64) -> Option<u64> {
    let result =
        (u128::from(amount) * u128::from(part) + u128::from(whole) / 2) / u128::from(whole);
    result.try_into().ok()
}
