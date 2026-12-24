use crate::{CustomFieldId, FieldScope, Plan, Schedule, TaskId, TaskPathOptions};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const GANTT_COLUMNS: usize = 10;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GanttFilter {
    #[default]
    All,
    Overdue,
    Critical,
    Unassigned,
}

impl GanttFilter {
    pub(crate) fn matches(
        self,
        plan: &Plan,
        index: usize,
        timing: &crate::Timing,
        date: NaiveDate,
    ) -> bool {
        match self {
            Self::All => true,
            Self::Overdue => {
                timing.scheduled
                    && timing.percent_complete < 100
                    && timing.deadline.map_or(timing.finish.date, |due| due.date()) < date
            }
            Self::Critical => timing.critical(),
            Self::Unassigned => {
                !plan.is_summary(index)
                    && plan
                        .resources
                        .tasks
                        .get(&plan.tasks[index].id)
                        .is_none_or(|settings| settings.assignments.is_empty())
            }
        }
    }
}

pub(crate) fn task_matches_search(
    plan: &Plan,
    schedule: &Schedule,
    task: &crate::Task,
    query: &str,
    fields: &[CustomFieldId],
) -> bool {
    query.is_empty()
        || task.name.to_lowercase().contains(query)
        || query.trim_start_matches('#') == task.id.to_string()
        || fields.iter().any(|&id| {
            schedule
                .custom_value(plan, id, task.id.0)
                .is_some_and(|value| value.to_string().to_lowercase().contains(query))
        })
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct GanttView {
    pub search: String,
    pub filter: GanttFilter,
    #[serde(skip_serializing_if = "crate::SheetView::is_empty")]
    pub sheet: crate::SheetView,
    pub columns: [bool; GANTT_COLUMNS],
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub column_order: Vec<GanttColumnKey>,
    pub widths: Option<[u16; GANTT_COLUMNS]>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub custom_columns: Vec<CustomColumn>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub task_columns: Vec<TaskColumn>,
    #[serde(skip_serializing_if = "TaskPathOptions::is_empty")]
    pub task_path: TaskPathOptions,
}

/// Stable identities for interleaving standard, custom and optional task fields.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GanttColumnKey {
    Standard(usize),
    Custom(CustomFieldId),
    Task(GanttField),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct GanttColumns {
    pub columns: [bool; GANTT_COLUMNS],
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub column_order: Vec<GanttColumnKey>,
    pub custom_columns: Vec<CustomColumn>,
    pub task_columns: Vec<TaskColumn>,
}

impl From<&GanttView> for GanttColumns {
    fn from(view: &GanttView) -> Self {
        Self {
            columns: view.columns,
            column_order: view.column_order.clone(),
            custom_columns: view.custom_columns.clone(),
            task_columns: view.task_columns.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GanttField {
    Mode,
    Active,
    Successors,
    ConstraintType,
    ConstraintDate,
    Deadline,
    Priority,
    Calendar,
    IgnoreResourceCalendar,
    TaskType,
    EffortDriven,
    Work,
    RemainingWork,
    ActualWork,
    ActualStart,
    ActualFinish,
    ActualDuration,
    RemainingDuration,
    PhysicalProgress,
    EarnedValueMethod,
    FixedCost,
    FixedCostAccrual,
    ActualCost,
    RemainingCost,
    BaselineStart,
    BaselineFinish,
    BaselineDuration,
    BaselineWork,
    BaselineCost,
    EarlyStart,
    EarlyFinish,
    LateStart,
    LateFinish,
    FreeSlack,
    StartVariance,
    FinishVariance,
    DurationVariance,
    WorkVariance,
    CostVariance,
    OutlineNumber,
    WbsCode,
    Categories,
    RiskClass,
    RiskRange,
    RiskCriticality,
    RiskP50,
    RiskP80,
    RiskP90,
}

impl GanttField {
    pub fn is_risk_result(self) -> bool {
        matches!(
            self,
            Self::RiskCriticality | Self::RiskP50 | Self::RiskP80 | Self::RiskP90
        )
    }

    pub fn is_risk_field(self) -> bool {
        matches!(self, Self::RiskClass | Self::RiskRange) || self.is_risk_result()
    }

    pub fn is_schedule_analysis(self) -> bool {
        matches!(
            self,
            Self::EarlyStart
                | Self::EarlyFinish
                | Self::LateStart
                | Self::LateFinish
                | Self::FreeSlack
                | Self::StartVariance
                | Self::FinishVariance
                | Self::DurationVariance
                | Self::WorkVariance
                | Self::CostVariance
        )
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TaskColumn {
    pub field: GanttField,
    pub width: u16,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CustomColumn {
    pub field: CustomFieldId,
    pub width: u16,
}

impl CustomColumn {
    pub fn new(field: CustomFieldId) -> Self {
        Self { field, width: 136 }
    }
}

impl Default for GanttView {
    fn default() -> Self {
        Self {
            search: String::new(),
            filter: GanttFilter::All,
            sheet: crate::SheetView::default(),
            columns: [
                true, true, true, true, true, true, false, false, false, false,
            ],
            column_order: Vec::new(),
            widths: None,
            custom_columns: Vec::new(),
            task_columns: Vec::new(),
            task_path: TaskPathOptions::default(),
        }
    }
}

impl GanttView {
    pub fn column_key(&self, index: usize) -> GanttColumnKey {
        if let Some(field) = self.task_column(index) {
            GanttColumnKey::Task(field)
        } else if let Some(field) = self.custom_column(index) {
            GanttColumnKey::Custom(field)
        } else {
            GanttColumnKey::Standard(index)
        }
    }

    /// Return logical indices in display order. Ignore unavailable fields and
    /// append newly added columns without shifting existing field identities.
    pub fn ordered_columns(&self) -> Vec<usize> {
        let mut order: Vec<_> = (0..self.column_count()).collect();
        if !self.column_order.is_empty() {
            let ranks: std::collections::BTreeMap<_, _> = self
                .column_order
                .iter()
                .enumerate()
                .map(|(rank, &key)| (key, rank))
                .collect();
            order.sort_by_cached_key(|&i| {
                ranks
                    .get(&self.column_key(i))
                    .copied()
                    .unwrap_or(usize::MAX)
            });
        }
        order
    }

    pub fn visible_columns(&self) -> Vec<usize> {
        self.ordered_columns()
            .into_iter()
            .filter(|&i| self.includes_column(i))
            .collect()
    }

    pub fn includes_column(&self, column: usize) -> bool {
        // Explicit duration limits are edited in Task Information only.
        if self.task_column(column) == Some(GanttField::RiskRange) {
            return false;
        }
        column == 1
            || self
                .columns
                .get(column)
                .copied()
                .unwrap_or_else(|| column < self.column_count())
    }

    pub fn column_count(&self) -> usize {
        self.first_task_column() + self.task_columns.len()
    }

    pub fn first_task_column(&self) -> usize {
        GANTT_COLUMNS + self.custom_columns.len()
    }

    pub fn task_column(&self, index: usize) -> Option<GanttField> {
        self.task_columns
            .get(index.checked_sub(self.first_task_column())?)
            .map(|column| column.field)
    }

    pub fn custom_column(&self, index: usize) -> Option<CustomFieldId> {
        self.custom_columns
            .get(index.checked_sub(GANTT_COLUMNS)?)
            .map(|column| column.field)
    }

    pub fn rows(
        &self,
        plan: &Plan,
        schedule: &Schedule,
        collapsed: &BTreeSet<TaskId>,
        today: NaiveDate,
    ) -> Vec<usize> {
        self.rows_with_baseline(plan, schedule, collapsed, today, 0)
    }

    pub fn rows_with_baseline(
        &self,
        plan: &Plan,
        schedule: &Schedule,
        collapsed: &BTreeSet<TaskId>,
        today: NaiveDate,
        baseline_slot: u8,
    ) -> Vec<usize> {
        self.rows_with_prompt(plan, schedule, collapsed, today, baseline_slot, None)
    }

    pub fn rows_with_prompt(
        &self,
        plan: &Plan,
        schedule: &Schedule,
        collapsed: &BTreeSet<TaskId>,
        today: NaiveDate,
        baseline_slot: u8,
        range: Option<(NaiveDate, NaiveDate)>,
    ) -> Vec<usize> {
        let query = self.search.trim().to_lowercase();
        if query.is_empty()
            && self.filter == GanttFilter::All
            && collapsed.is_empty()
            && self.sheet.is_empty()
        {
            return (0..plan.tasks.len()).collect();
        }
        let date = plan.resources.status_date.unwrap_or(today);
        let searchable: Vec<_> = if query.is_empty() {
            Vec::new()
        } else {
            plan.custom_fields_for(FieldScope::Task)
                .map(|(id, _)| id)
                .collect()
        };
        let mut shown = Vec::with_capacity(plan.tasks.len());
        let parents: Vec<_> = plan.outline_parents().collect();
        for (index, (task, timing)) in plan.tasks.iter().zip(&schedule.rows).enumerate() {
            shown.push(
                task_matches_search(plan, schedule, task, &query, &searchable)
                    && self.filter.matches(plan, index, timing, date)
                    && self
                        .sheet
                        .includes_task(plan, schedule, index, date, baseline_slot)
                    && self
                        .sheet
                        .inside_prompt(plan, schedule, index, baseline_slot, range),
            );
        }
        if self.sheet.group.is_none() && self.sheet.sort.is_empty() {
            for index in (0..shown.len()).rev() {
                if shown[index]
                    && let Some(parent) = parents[index]
                {
                    shown[parent] = true;
                }
            }
        }
        let mut rows = Vec::new();
        let mut hidden_below = None;
        for (index, task) in plan.tasks.iter().enumerate() {
            if hidden_below.is_some_and(|depth| task.depth > depth) {
                continue;
            }
            hidden_below = collapsed.contains(&task.id).then_some(task.depth);
            if shown[index] {
                rows.push(index);
            }
        }
        self.sheet
            .order_tasks(plan, schedule, &mut rows, baseline_slot);
        rows
    }
}
