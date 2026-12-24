use crate::{Plan, PlanError, Schedule, Task, TaskId, Timing};
use chrono::{NaiveDate, NaiveDateTime, Timelike};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TimelineRange {
    pub from: NaiveDate,
    pub through: NaiveDate,
}

impl TimelineRange {
    pub fn days(self) -> i64 {
        (self.through - self.from).num_days() + 1
    }

    pub fn fraction(self, at: NaiveDateTime) -> f32 {
        let days = (at.date() - self.from).num_days() as f64;
        let time = f64::from(at.time().num_seconds_from_midnight()) / 86_400.0;
        ((days + time) / self.days() as f64) as f32
    }

    pub fn includes(self, timing: &Timing) -> bool {
        timing.scheduled && timing.start.date <= self.through && timing.finish.date >= self.from
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimelineDates {
    #[default]
    Short,
    Iso,
    Hidden,
}

impl TimelineDates {
    pub const OPTIONS: [(Self, &'static str); 3] = [
        (Self::Short, "Short"),
        (Self::Iso, "ISO"),
        (Self::Hidden, "Hide task dates"),
    ];

    pub fn label(self, date: NaiveDate) -> String {
        match self {
            Self::Short | Self::Hidden => date.format("%b %-d").to_string(),
            Self::Iso => date.to_string(),
        }
    }

    pub fn task_label(self, timing: &Timing) -> String {
        if self == Self::Hidden {
            String::new()
        } else if timing.start.date == timing.finish.date {
            self.label(timing.start.date)
        } else {
            format!(
                "{} – {}",
                self.label(timing.start.date),
                self.label(timing.finish.date)
            )
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimelineColor {
    #[default]
    Automatic,
    Blue,
    Violet,
    Green,
    Orange,
    Gray,
}

impl TimelineColor {
    pub const OPTIONS: [(Self, &'static str); 6] = [
        (Self::Automatic, "Automatic"),
        (Self::Blue, "Blue"),
        (Self::Violet, "Violet"),
        (Self::Green, "Green"),
        (Self::Orange, "Orange"),
        (Self::Gray, "Gray"),
    ];
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TimelineEntry {
    pub callout: bool,
    pub color: TimelineColor,
    pub row: Option<u16>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TimelineBar {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range: Option<TimelineRange>,
    #[serde(default)]
    pub dates: TimelineDates,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub entries: BTreeMap<TaskId, TimelineEntry>,
}

impl TimelineBar {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            range: None,
            dates: TimelineDates::default(),
            entries: BTreeMap::new(),
        }
    }

    pub fn tasks<'a>(
        &'a self,
        plan: &'a Plan,
        schedule: &'a Schedule,
    ) -> impl Iterator<Item = (&'a Task, &'a Timing, TimelineEntry)> {
        plan.tasks
            .iter()
            .zip(&schedule.rows)
            .filter_map(|(task, timing)| Some((task, timing, *self.entries.get(&task.id)?)))
    }

    pub fn visible_range(&self, plan: &Plan, schedule: &Schedule) -> TimelineRange {
        if let Some(dates) = self.range {
            return dates;
        }
        let mut bounds: Option<TimelineRange> = None;
        for (_, timing, _) in self
            .tasks(plan, schedule)
            .filter(|(_, timing, _)| timing.scheduled)
        {
            let range = bounds.get_or_insert(TimelineRange {
                from: timing.start.date,
                through: timing.finish.date,
            });
            range.from = range.from.min(timing.start.date);
            range.through = range.through.max(timing.finish.date);
        }
        bounds.unwrap_or(TimelineRange {
            from: schedule.start.map_or(plan.start, |point| point.date),
            through: schedule.finish.map_or(plan.start, |point| point.date),
        })
    }
}

/// A group of tasks that can fill a timeline in one step.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimelinePick {
    Milestones,
    SummaryTasks,
    TopLevelSummaries,
    CriticalTasks,
    Category(crate::CategoryId),
}

impl TimelinePick {
    pub const FIXED: [Self; 4] = [
        Self::Milestones,
        Self::SummaryTasks,
        Self::TopLevelSummaries,
        Self::CriticalTasks,
    ];

    /// The menu label, and the name for a timeline made from the pick.
    pub fn label(self, plan: &Plan) -> String {
        match self {
            Self::Milestones => "Milestones".into(),
            Self::SummaryTasks => "Summary tasks".into(),
            Self::TopLevelSummaries => "Top-level summary tasks".into(),
            Self::CriticalTasks => "Critical tasks".into(),
            Self::Category(id) => plan
                .categories
                .get(id)
                .map_or_else(|| "Category".into(), |category| category.name.clone()),
        }
    }
}

impl Plan {
    /// Tasks in outline order that match a pick.
    pub fn timeline_pick(&self, schedule: &Schedule, pick: TimelinePick) -> Vec<TaskId> {
        self.tasks
            .iter()
            .zip(&schedule.rows)
            .enumerate()
            .filter(|&(index, (task, timing))| {
                let summary = self.is_summary(index);
                match pick {
                    TimelinePick::Milestones => timing.scheduled && timing.milestone,
                    TimelinePick::SummaryTasks => summary,
                    TimelinePick::TopLevelSummaries => summary && task.depth == 0,
                    TimelinePick::CriticalTasks => {
                        timing.scheduled && !summary && timing.critical()
                    }
                    TimelinePick::Category(id) => self.categories.has(task.id, id),
                }
            })
            .map(|(_, (task, _))| task.id)
            .collect()
    }
}

impl TimelineBar {
    /// Add tasks that are not on the bar yet. Returns how many were added.
    pub fn add_tasks(&mut self, tasks: impl IntoIterator<Item = TaskId>) -> usize {
        let before = self.entries.len();
        for task in tasks {
            self.entries.entry(task).or_default();
        }
        self.entries.len() - before
    }
}

pub(crate) fn validate(plan: &Plan, indices: &HashMap<TaskId, usize>) -> Result<(), PlanError> {
    let mut names = HashSet::new();
    for bar in &plan.timeline {
        let name = bar.name.trim();
        if name.is_empty() || !names.insert(name.to_lowercase()) {
            return Err(PlanError::Invalid(
                "Enter a distinct name for each timeline bar.".into(),
            ));
        }
        if bar.range.is_some_and(|range| range.from > range.through) {
            return Err(PlanError::Invalid(format!(
                "Timeline dates for {name} are reversed."
            )));
        }
        if let Some(id) = bar.entries.keys().find(|id| !indices.contains_key(id)) {
            return Err(PlanError::Invalid(format!(
                "Timeline {name} references missing task #{id}."
            )));
        }
    }
    Ok(())
}

/// Assign display rows to horizontal spans, avoiding overlaps and preferring explicit rows.
pub fn pack_timeline_rows(spans: &[(i32, i32, Option<u16>)]) -> (Vec<usize>, usize) {
    let mut ordered = (0..spans.len()).collect::<Vec<_>>();
    ordered.sort_by_key(|&index| (spans[index].0, spans[index].2.is_none()));
    let mut assigned = vec![0; spans.len()];
    let mut occupied = BinaryHeap::new();
    let mut free = BTreeSet::new();
    let mut rows = 0;
    for index in ordered {
        let (left, right, preferred) = spans[index];
        while let Some(&Reverse((end, row))) = occupied.peek() {
            if end > left {
                break;
            }
            occupied.pop();
            free.insert(row);
        }
        let wanted = preferred.map(|row| usize::from(row).min(spans.len()));
        let row = if let Some(row) = wanted.filter(|&row| row >= rows) {
            free.extend(rows..row);
            rows = row + 1;
            row
        } else if let Some(row) = wanted
            .filter(|row| free.remove(row))
            .or_else(|| free.pop_first())
        {
            row
        } else {
            rows += 1;
            rows - 1
        };
        assigned[index] = row;
        occupied.push(Reverse((right, row)));
    }
    (assigned, rows)
}
