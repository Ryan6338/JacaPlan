use crate::{MINUTES_PER_CALENDAR_DAY, Plan, PlanError, Schedule, Timing, pack_timeline_rows};
use chrono::{Datelike, Days, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Weekday};
use serde::{Deserialize, Serialize};
use std::ops::RangeInclusive;

pub const CALENDAR_DAY: u16 = MINUTES_PER_CALENDAR_DAY as u16;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct CalendarStyle {
    pub sunday_first: bool,
    pub weekdays_only: bool,
    pub round_bars: bool,
    pub show_splits: bool,
    pub show_tasks: bool,
    pub show_summaries: bool,
    pub show_milestones: bool,
    pub show_resources: bool,
    pub show_progress: bool,
    pub show_duration: bool,
}

impl Default for CalendarStyle {
    fn default() -> Self {
        Self {
            sunday_first: false,
            weekdays_only: false,
            round_bars: true,
            show_splits: true,
            show_tasks: true,
            show_summaries: false,
            show_milestones: true,
            show_resources: false,
            show_progress: false,
            show_duration: false,
        }
    }
}

impl CalendarStyle {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn week_start(self, date: NaiveDate) -> Option<NaiveDate> {
        let offset = if self.sunday_first {
            date.weekday().num_days_from_sunday()
        } else {
            date.weekday().num_days_from_monday()
        };
        date.checked_sub_days(Days::new(u64::from(offset)))
    }

    pub fn label(self, plan: &Plan, timing: &Timing, index: usize) -> String {
        let task = &plan.tasks[index];
        let mut label = task.name.clone();
        if self.show_duration {
            label.push_str(&format!(
                " · {}",
                timing
                    .duration_input()
                    .display_with_units(plan.work_time_units)
            ));
        }
        if self.show_progress {
            label.push_str(&format!(" · {}%", timing.percent_complete));
        }
        if self.show_resources
            && let Some(settings) = plan.resources.tasks.get(&task.id)
            && !settings.assignments.is_empty()
        {
            let names = settings
                .assignments
                .keys()
                .map(|id| plan.resources.pool[id].name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            label.push_str(" · ");
            label.push_str(&names);
        }
        label
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CalendarSpan {
    /// Minutes from the first visible column, with hidden days removed.
    pub from: u16,
    pub until: u16,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CalendarBar {
    pub task_index: usize,
    pub lane: usize,
    pub milestone: bool,
    pub spans: Vec<CalendarSpan>,
}

impl CalendarBar {
    pub fn on_day(&self, column: usize) -> bool {
        let start = column as u16 * CALENDAR_DAY;
        let end = start + CALENDAR_DAY;
        self.spans
            .iter()
            .any(|span| span.from < end && start < span.until)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CalendarWeek {
    pub days: Vec<NaiveDate>,
    pub bars: Vec<CalendarBar>,
    pub lanes: usize,
}

pub fn calendar_weeks(
    plan: &Plan,
    schedule: &Schedule,
    range: RangeInclusive<NaiveDate>,
    style: CalendarStyle,
    includes_task: impl Fn(usize) -> bool,
) -> Result<Vec<CalendarWeek>, PlanError> {
    let first = *range.start();
    let last = *range.end();
    if first > last || !crate::planning::valid_date(first) || !crate::planning::valid_date(last) {
        return Err(PlanError::DateRange);
    }
    let mut start = style.week_start(first).ok_or(PlanError::DateRange)?;
    let mut weeks = Vec::new();
    let active: Vec<_> = schedule
        .rows
        .iter()
        .enumerate()
        .filter(|&(index, timing)| {
            if !timing.scheduled
                || !timing.active
                || timing.start.date > last
                || timing.finish.date < first
                || !includes_task(index)
            {
                return false;
            }
            if plan.is_summary(index) {
                return style.show_summaries;
            }
            if timing.milestone {
                style.show_milestones
            } else {
                style.show_tasks
            }
        })
        .collect();
    while start <= last {
        let end = start
            .checked_add_days(Days::new(7))
            .ok_or(PlanError::DateRange)?;
        let days = start
            .iter_days()
            .take(7)
            .filter(|date| {
                !style.weekdays_only || !matches!(date.weekday(), Weekday::Sat | Weekday::Sun)
            })
            .collect::<Vec<_>>();
        let mut bars = Vec::new();
        for &(index, timing) in &active {
            if timing.finish.date < start || timing.start.date >= end {
                continue;
            }
            let milestone = timing.milestone;
            let mut spans = Vec::new();
            if milestone {
                if range.contains(&timing.finish.date)
                    && let Some(column) = days.iter().position(|date| *date == timing.finish.date)
                {
                    spans.push(CalendarSpan {
                        from: column as u16 * CALENDAR_DAY,
                        until: (column as u16 + 1) * CALENDAR_DAY,
                    });
                }
            } else {
                let mut add = |from, until| {
                    add_segment(&mut spans, &days, &range, from, until, style.round_bars)
                };
                if style.show_splits {
                    for (from, until) in timing.bar_segments() {
                        add(from.datetime(), until.datetime());
                    }
                } else {
                    add(timing.start.datetime(), timing.finish.datetime());
                }
            }
            if !spans.is_empty() {
                bars.push(CalendarBar {
                    task_index: index,
                    lane: 0,
                    milestone,
                    spans,
                });
            }
        }
        let envelopes = bars
            .iter()
            .map(|bar| {
                (
                    i32::from(bar.spans[0].from),
                    i32::from(bar.spans.last().unwrap().until),
                    None,
                )
            })
            .collect::<Vec<_>>();
        let (assigned, lanes) = pack_timeline_rows(&envelopes);
        for (bar, lane) in bars.iter_mut().zip(assigned) {
            bar.lane = lane;
        }
        weeks.push(CalendarWeek { days, bars, lanes });
        start = end;
    }
    Ok(weeks)
}

fn add_segment(
    spans: &mut Vec<CalendarSpan>,
    days: &[NaiveDate],
    range: &RangeInclusive<NaiveDate>,
    from: NaiveDateTime,
    until: NaiveDateTime,
    round: bool,
) {
    if from == until
        && range.contains(&from.date())
        && let Some(column) = days.iter().position(|date| *date == from.date())
    {
        let start = column as u16 * CALENDAR_DAY;
        spans.push(CalendarSpan {
            from: start,
            until: start + CALENDAR_DAY,
        });
        return;
    }
    for (column, &date) in days.iter().enumerate() {
        if !range.contains(&date) {
            continue;
        }
        let start = date.and_time(NaiveTime::MIN);
        let end = start + TimeDelta::days(1);
        let left = from.max(start);
        let right = until.min(end);
        if left >= right {
            continue;
        }
        let offset = column as u16 * CALENDAR_DAY;
        let span = if round {
            CalendarSpan {
                from: offset,
                until: offset + CALENDAR_DAY,
            }
        } else {
            CalendarSpan {
                from: offset + (left - start).num_minutes() as u16,
                until: offset + (right - start).num_minutes() as u16,
            }
        };
        if let Some(previous) = spans
            .last_mut()
            .filter(|previous| previous.until >= span.from)
        {
            previous.until = previous.until.max(span.until);
        } else {
            spans.push(span);
        }
    }
}
