pub mod backlog;
mod bar_style;
mod baseline;
pub mod build_costs;
mod calendar_view;
mod categories;
mod comments;
mod contour;
mod custom_fields;
mod earned_curve;
mod earned_value;
pub mod engineering;
pub mod facilities;
mod fixed_cost;
mod interim;
mod locale;
mod manual;
pub mod master;
mod network_card_style;
mod network_diagram;
mod network_view;
mod outline;
mod planning;
pub mod procurement;
pub mod project_records;
mod recurrence;
pub mod report;
mod resource_schedule;
mod resource_usage;
mod resources;
mod rules;
pub mod scenarios;
mod schedule;
mod schedule_graph;
pub mod schedule_risk;
pub mod server_api;
mod session;
pub mod shared_master;
pub mod shared_workspace;
mod task_path;
pub mod team_capacity;
mod timeline;
mod timesheet;
mod timetable;
mod views;
mod work;

pub use bar_style::{BarHeight, BarLabel, BarPattern, BarSource, BarStyle};
pub use baseline::BaselineRollup;
pub use calendar_view::{
    CALENDAR_DAY, CalendarBar, CalendarSpan, CalendarStyle, CalendarWeek, calendar_weeks,
};
pub use categories::{
    Categories, Category, CategoryId, FontStyle, MAX_CATEGORIES, MAX_FONT_SIZE, MIN_FONT_SIZE, Rgb,
};
pub use comments::{
    CommentImage, ImageFormat, MAX_COMMENT_CHARS, MAX_COMMENT_IMAGE_BYTES, MAX_COMMENT_IMAGES,
    TaskComment,
};
pub use contour::{PlannedWorkPeriod, PlannedWorkProfile, WorkContour};
pub use custom_fields::{
    CalculatedField, CustomField, CustomFieldId, CustomValue, FieldDefinition, FieldFormula,
    FieldIndicators, FieldKind, FieldRollup, FieldScope, FieldSpec, IndicatorField, IndicatorIcon,
    IndicatorOperand, IndicatorRule, IndicatorTest,
};
pub use earned_value::{
    EarnedValue, EarnedValueMethod, EarnedValueOptions, EarnedValueReport, TaskEarnedValue,
};
pub use fixed_cost::{FixedCost, FixedCostTiming};
pub use interim::{InterimDates, InterimPlan, InterimSource, MAX_INTERIM_SLOT, interim_name};
pub use locale::{DateFormat, Localisation, ShortDateOrder, TimeFormat};
pub use manual::{ManualSchedule, TaskMode};
pub use network_card_style::{attach_network_route, network_card_marks, network_progress_segments};
pub use network_diagram::{
    NetworkBand, NetworkCell, NetworkDiagram, NetworkLink, NetworkPathRole, NetworkProjectSummary,
    NetworkRect, NetworkTaskPath, network_link_route, network_manual_route, network_rounded_route,
};
pub use network_view::{
    NetworkAlignment, NetworkAppearance, NetworkArrangement, NetworkBackgroundPattern,
    NetworkCardField, NetworkCardKind, NetworkCardPattern, NetworkCardShape, NetworkCardTemplate,
    NetworkCardTemplates, NetworkGrid, NetworkGrouping, NetworkHighlight, NetworkHighlightFilter,
    NetworkLayout, NetworkLegend, NetworkLegendLabels, NetworkPaper, NetworkPosition, NetworkRoute,
};
pub use planning::*;
pub use recurrence::{
    MonthOccurrence, NonworkingOccurrence, Recurrence, RecurrenceEnd, RecurrencePattern,
    RecurringTask,
};
pub use resource_usage::{ResourcePeriod, ResourceUsagePeriod};
pub use resources::*;
pub use rules::*;
mod milestone_rollup;
pub mod project_move;
pub use schedule::{Schedule, SchedulePoint, StartReason, Timing};
pub use session::{Command, GridEdit, Session, SessionDraft};
pub use task_path::{PathLink, TaskPath, TaskPathOptions, TaskPaths};
pub use timeline::{
    TimelineBar, TimelineColor, TimelineDates, TimelineEntry, TimelinePick, TimelineRange,
    pack_timeline_rows,
};
pub use timesheet::TimesheetPosting;
pub use timetable::WorkingTime;
pub use views::{
    CustomColumn, GANTT_COLUMNS, GanttColumnKey, GanttColumns, GanttField, GanttFilter, GanttView,
    TaskColumn,
};
mod sheet_view;
pub use sheet_view::{SheetComparison, SheetCondition, SheetField, SheetSort, SheetView};
mod wbs;
pub use wbs::{WbsLevel, WbsScheme, WbsSequence};
pub use work::{
    DurationBasis, InvalidTaskDuration, InvalidWorkDuration, MINUTES_PER_DAY, MINUTES_PER_HOUR,
    TaskDuration, WORK_PERIODS, WorkDuration, WorkTimeUnits,
};

use chrono::{Datelike, NaiveDate, NaiveDateTime, Weekday};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt};
use thiserror::Error;

pub const MAX_TASKS: usize = 10_000;
pub const MAX_DEPTH: usize = 32;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct TaskId(pub u32);

impl fmt::Display for TaskId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Calendar {
    /// Monday through Sunday.
    pub working_week: [bool; 7],
    pub holidays: BTreeMap<NaiveDate, String>,
}

impl Default for Calendar {
    fn default() -> Self {
        Self {
            working_week: [true, true, true, true, true, false, false],
            holidays: BTreeMap::new(),
        }
    }
}

impl Calendar {
    pub fn is_working(&self, date: NaiveDate) -> bool {
        self.working_week[date.weekday().num_days_from_monday() as usize]
            && !self.holidays.contains_key(&date)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Task {
    pub id: TaskId,
    pub name: String,
    pub depth: usize,
    #[serde(rename = "duration_minutes")]
    pub duration: WorkDuration,
    #[serde(default, skip_serializing_if = "DurationBasis::is_working")]
    pub duration_basis: DurationBasis,
    pub predecessors: Vec<TaskId>,
}

impl Task {
    pub fn duration_input(&self) -> TaskDuration {
        TaskDuration {
            estimated: None,
            length: self.duration,
            basis: self.duration_basis,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct CriticalPathOptions {
    pub slack_days: u16,
    pub multiple: bool,
}

impl CriticalPathOptions {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Plan {
    pub name: String,
    pub start: NaiveDate,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_anchor: Option<NaiveDateTime>,
    pub calendar: Calendar,
    #[serde(default, skip_serializing_if = "WorkTimeUnits::is_default")]
    pub work_time_units: WorkTimeUnits,
    #[serde(default, skip_serializing_if = "master::StandaloneLinks::is_empty")]
    pub external_links: master::StandaloneLinks,
    #[serde(default, skip_serializing_if = "procurement::Book::is_pristine")]
    pub procurement: procurement::Book,
    pub tasks: Vec<Task>,
    pub next_id: u32,
    #[serde(default, skip_serializing_if = "Resources::is_default")]
    pub resources: Resources,
    #[serde(default, skip_serializing_if = "EarnedValueOptions::is_default")]
    pub earned_value: EarnedValueOptions,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub task_rules: BTreeMap<TaskId, TaskRules>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<Baseline>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub numbered_baselines: BTreeMap<u8, Baseline>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub interim_plans: BTreeMap<u8, InterimPlan>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub recurring_tasks: BTreeMap<TaskId, RecurringTask>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub gantt_views: BTreeMap<String, GanttView>,
    #[serde(default, skip_serializing_if = "SheetView::is_empty")]
    pub resource_sheet_view: SheetView,
    #[serde(default, skip_serializing_if = "WbsScheme::is_default")]
    pub wbs_scheme: WbsScheme,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gantt_column_presets: Option<BTreeMap<String, GanttColumns>>,
    #[serde(default, skip_serializing_if = "NetworkLayout::is_default")]
    pub network_layout: NetworkLayout,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reports: Vec<report::Report>,
    #[serde(default, skip_serializing_if = "report::ReportBudget::is_empty")]
    pub report_budget: report::ReportBudget,
    #[serde(default = "monday", skip_serializing_if = "week_starts_on_monday")]
    pub report_week_start: Weekday,
    #[serde(
        default,
        skip_serializing_if = "project_records::ProjectRecords::is_default"
    )]
    pub project_records: project_records::ProjectRecords,
    #[serde(
        default,
        skip_serializing_if = "engineering::EngineeringGraph::is_default"
    )]
    pub engineering: engineering::EngineeringGraph,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenarios: Vec<scenarios::Scenario>,
    #[serde(
        default,
        skip_serializing_if = "schedule_risk::ScheduleRisk::is_default"
    )]
    pub schedule_risk: schedule_risk::ScheduleRisk,
    #[serde(default, skip_serializing_if = "build_costs::Book::is_default")]
    pub build_costs: build_costs::Book,
    #[serde(default, skip_serializing_if = "backlog::Backlog::is_default")]
    pub backlog: backlog::Backlog,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub timeline: Vec<TimelineBar>,
    #[serde(default, skip_serializing_if = "CalendarStyle::is_default")]
    pub calendar_style: CalendarStyle,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub custom_fields: BTreeMap<CustomFieldId, CustomField>,
    #[serde(default, skip_serializing_if = "CriticalPathOptions::is_default")]
    pub critical_path: CriticalPathOptions,
    #[serde(default, skip_serializing_if = "Localisation::is_default")]
    pub localisation: Localisation,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub comments: BTreeMap<TaskId, TaskComment>,
    #[serde(default, skip_serializing_if = "Categories::is_default")]
    pub categories: Categories,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub task_styles: BTreeMap<TaskId, BarStyle>,
}

fn monday() -> Weekday {
    Weekday::Mon
}

fn week_starts_on_monday(day: &Weekday) -> bool {
    *day == Weekday::Mon
}

impl Plan {
    pub fn new(name: impl Into<String>, start: NaiveDate) -> Self {
        Self {
            name: name.into(),
            start,
            finish_anchor: None,
            calendar: Calendar::default(),
            work_time_units: WorkTimeUnits::default(),
            external_links: master::StandaloneLinks::default(),
            procurement: procurement::Book::default(),
            tasks: Vec::new(),
            next_id: 1,
            resources: Resources::default(),
            earned_value: EarnedValueOptions::default(),
            task_rules: BTreeMap::new(),
            baseline: None,
            numbered_baselines: BTreeMap::new(),
            interim_plans: BTreeMap::new(),
            recurring_tasks: BTreeMap::new(),
            gantt_views: BTreeMap::new(),
            resource_sheet_view: SheetView::default(),
            wbs_scheme: WbsScheme::default(),
            gantt_column_presets: None,
            network_layout: NetworkLayout::default(),
            reports: Vec::new(),
            report_budget: report::ReportBudget::default(),
            report_week_start: Weekday::Mon,
            project_records: project_records::ProjectRecords::default(),
            engineering: engineering::EngineeringGraph::default(),
            scenarios: Vec::new(),
            schedule_risk: schedule_risk::ScheduleRisk::default(),
            build_costs: build_costs::Book::default(),
            backlog: backlog::Backlog::default(),
            timeline: Vec::new(),
            calendar_style: CalendarStyle::default(),
            custom_fields: BTreeMap::new(),
            critical_path: CriticalPathOptions::default(),
            localisation: Localisation::default(),
            comments: BTreeMap::new(),
            categories: Categories::default(),
            task_styles: BTreeMap::new(),
        }
    }

    pub fn project_is_working(&self, date: NaiveDate) -> bool {
        self.resources
            .project_calendar
            .as_ref()
            .and_then(|name| self.resources.calendars.get(name))
            .and_then(|calendar| calendar.working_on(date))
            .unwrap_or_else(|| self.calendar.is_working(date))
    }

    /// Build once for operations matching many task IDs across two plans.
    pub fn task_indices(&self) -> BTreeMap<TaskId, usize> {
        self.tasks
            .iter()
            .enumerate()
            .map(|(i, task)| (task.id, i))
            .collect()
    }

    pub fn index(&self, id: TaskId) -> Option<usize> {
        self.tasks.iter().position(|task| task.id == id)
    }

    pub fn is_summary(&self, index: usize) -> bool {
        self.tasks
            .get(index + 1)
            .is_some_and(|next| next.depth > self.tasks[index].depth)
    }

    /// A summary reports the common priority of its leaves, or None for mixed priorities.
    pub fn task_priority(&self, index: usize) -> Option<u16> {
        let mut priorities = (index..self.subtree_end(index))
            .filter(|&row| !self.is_summary(row))
            .map(|row| {
                self.resources
                    .tasks
                    .get(&self.tasks[row].id)
                    .map_or(TaskPlanning::DEFAULT_PRIORITY, |settings| {
                        settings.planning.priority
                    })
            });
        let first = priorities.next()?;
        priorities
            .all(|priority| priority == first)
            .then_some(first)
    }

    pub fn has_leveling(&self) -> bool {
        self.resources.leveled
            || self
                .task_rules
                .values()
                .any(|rules| rules.leveling_delay_minutes != 0)
            || self.resources.tasks.values().any(|task| {
                !task.planning.leveling_splits.is_empty() || task.planning.has_assignment_leveling()
            })
    }

    pub fn leveling_delay_minutes(&self, task: TaskId) -> i64 {
        self.task_rules
            .get(&task)
            .map_or(0, |rules| rules.leveling_delay_minutes)
    }

    /// Direct parent row for each task in outline order. Root rows have no parent.
    pub fn outline_parents(&self) -> impl Iterator<Item = Option<usize>> + '_ {
        let mut ancestors = Vec::new();
        self.tasks.iter().enumerate().map(move |(row, task)| {
            ancestors.truncate(task.depth);
            let parent = ancestors.last().copied();
            ancestors.push(row);
            parent
        })
    }

    pub fn subtree_end(&self, index: usize) -> usize {
        let depth = self.tasks[index].depth;
        let children = self.tasks[index + 1..]
            .iter()
            .take_while(|task| task.depth > depth);
        index + 1 + children.count()
    }

    pub fn outline_numbers(&self) -> Vec<String> {
        let mut levels = Vec::<usize>::new();
        self.tasks
            .iter()
            .map(|task| {
                levels.truncate(task.depth + 1);
                if levels.len() <= task.depth {
                    levels.push(1);
                } else {
                    levels[task.depth] += 1;
                }
                levels
                    .iter()
                    .map(usize::to_string)
                    .collect::<Vec<_>>()
                    .join(".")
            })
            .collect()
    }

    pub fn explain_start(&self, timing: &Timing) -> String {
        if !timing.active {
            return "Inactive task. Its dates and assignments do not affect the schedule.".into();
        }
        if timing.mode == TaskMode::Placeholder {
            return "Enter two of start, finish, and duration to schedule this placeholder.".into();
        }
        if timing.mode == TaskMode::Manual {
            let mut description = String::from("Task dates come from the manual schedule.");
            if timing.dependency_conflict {
                description.push_str(" The scheduled dates conflict with a predecessor link.");
            }
            append_date_rules(self, timing, &mut description);
            return description;
        }
        if !timing.scheduled {
            return "This summary has no scheduled children.".into();
        }
        let (mut description, skipped) = match &timing.reason {
            StartReason::Children => {
                let mut description =
                    "Start comes from the earliest child. Finish comes from the latest child."
                        .into();
                append_date_rules(self, timing, &mut description);
                return description;
            }
            StartReason::ProjectStart { date, skipped } => (
                if timing.scheduled_late {
                    String::new()
                } else {
                    format!(
                        "Project start is {}.",
                        self.localisation.short_weekday_date(*date)
                    )
                },
                skipped,
            ),
            StartReason::Procurement {
                item,
                available,
                skipped,
            } => {
                let name = self
                    .procurement
                    .index(*item)
                    .map(|index| self.procurement.items()[index].details.name.as_str())
                    .unwrap_or("A required purchase");
                let available = self
                    .localisation
                    .short_weekday_date_time(available.datetime());
                (
                    format!(
                        "{name} sets an earliest start of {available} because of purchase availability."
                    ),
                    skipped,
                )
            }
            StartReason::Predecessors {
                links: dependencies,
                finish,
                skipped,
            } => {
                let name = |id| {
                    timing
                        .external_predecessors
                        .iter()
                        .find_map(|(predecessor, name)| {
                            (*predecessor == id).then_some(name.as_str())
                        })
                };
                let names = dependencies
                    .iter()
                    .map(|dependency| {
                        let id = dependency.predecessor;
                        if let Some(name) = name(id) {
                            name.to_owned()
                        } else if let Some(index) = self.index(id) {
                            format!("{} (#{id})", self.tasks[index].name)
                        } else {
                            format!("Task #{id}")
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                let finish = self.localisation.short_weekday_date_time(finish.datetime());
                if self
                    .index(timing.task)
                    .is_some_and(|index| self.is_summary(index))
                {
                    (
                        format!(
                            "Dates roll up from subtasks. The link from {names} sets a boundary of {finish}."
                        ),
                        skipped,
                    )
                } else if dependencies
                    .iter()
                    .any(|dependency| dependency.link != Link::default())
                {
                    let links = dependencies
                        .iter()
                        .map(|dependency| {
                            let id = dependency.predecessor;
                            if let Some(name) = name(id) {
                                format!(
                                    "{name} ({})",
                                    dependency.link.display_with_units(self.work_time_units)
                                )
                            } else {
                                let display = dependency.display_with_units(self.work_time_units);
                                self.index(id).map_or_else(
                                    || display.to_string(),
                                    |index| format!("{} ({display})", self.tasks[index].name),
                                )
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(", ");
                    (
                        format!("Driven by {links}. The link boundary is {finish}."),
                        skipped,
                    )
                } else {
                    let earliest = if timing.dependency_conflict {
                        "The task starts before this predecessor finishes.".into()
                    } else if timing.manual_start {
                        "The task keeps its manual start.".into()
                    } else if timing.resource_delay
                        || timing.leveling_delay
                        || timing.constraint.is_some()
                    {
                        "The finish-to-start link sets the earliest start.".into()
                    } else {
                        format!(
                            "The finish-to-start link places this task on {}.",
                            self.localisation
                                .short_weekday_date_time(timing.start.datetime())
                        )
                    };
                    (
                        format!("Driven by {names}, finishing {finish}. {earliest}"),
                        skipped,
                    )
                }
            }
        };
        if timing.scheduled_late {
            let placement = self.finish_anchor.map_or_else(
                || "Scheduled as late as possible.".into(),
                |at| {
                    format!(
                        "Scheduled back from the project finish on {}.",
                        self.localisation.short_weekday_date_time(at)
                    )
                },
            );
            description = if description.is_empty() {
                placement
            } else {
                format!("{placement} {description}")
            };
        }
        if !skipped.is_empty() {
            let mut names = skipped
                .iter()
                .take(7)
                .map(|date| {
                    let reason = self
                        .calendar
                        .holidays
                        .get(date)
                        .map_or("nonworking weekday", String::as_str);
                    format!("{} ({reason})", self.localisation.short_weekday_date(*date))
                })
                .collect::<Vec<_>>();
            if skipped.len() > 7 {
                names.push(format!("{} more nonworking days", skipped.len() - 7));
            }
            description.push_str(&format!(" Calendar skipped {}.", names.join(", ")));
        }
        if timing.manual_start && matches!(timing.reason, StartReason::ProjectStart { .. }) {
            description.push_str(" This task has a manual start.");
        }
        if timing.manual_finish {
            description.push_str(" The task has a manual finish.");
        }
        if timing.resource_delay {
            description.push_str(" Resource calendars affect the start.");
        }
        if timing.leveling_delay {
            description.push_str(if self.finish_anchor.is_some() {
                " Resource leveling moved some of this task's work earlier."
            } else {
                " Resource leveling delayed this task."
            });
        }
        if timing.dependency_conflict {
            description.push_str(" The scheduled dates conflict with a predecessor link.");
        }
        append_date_rules(self, timing, &mut description);
        description
    }
}

fn append_date_rules(plan: &Plan, timing: &Timing, description: &mut String) {
    if let Some(rule) = timing.constraint {
        description.push_str(&format!(
            " {} {}.",
            rule.kind,
            plan.localisation.date_time(rule.at)
        ));
    }
    if let Some((id, at)) = timing.summary_start_limit
        && let Some(index) = plan.index(id)
    {
        description.push_str(&format!(
            " {} sets an earliest start of {}.",
            plan.tasks[index].name,
            plan.localisation.date_time(at)
        ));
    }
    if timing.constraint_conflict {
        description.push_str(" The scheduled dates conflict with a date constraint.");
    }
    if let Some(at) = timing.deadline {
        description.push_str(&format!(" Deadline {}.", plan.localisation.date_time(at)));
    }
    if timing.deadline_missed {
        description.push_str(" The scheduled finish misses the deadline.");
    }
}

#[derive(Debug, Error)]
pub enum PlanError {
    #[error("{0}")]
    Invalid(String),
    #[error("Circular dependencies: {0}")]
    Cycle(String),
    #[error("Task #{0} no longer exists")]
    MissingTask(TaskId),
    #[error(
        "Task #{task} has a remaining forecast. Clear the estimates to record its actual finish."
    )]
    FinishWithRemainingForecast {
        task: TaskId,
        duration: Option<WorkDuration>,
        assignments: usize,
    },
    #[error("The schedule exceeds the supported date range (years 1–9999)")]
    DateRange,
}
