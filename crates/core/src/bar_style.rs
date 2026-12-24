use crate::{Plan, PlanError, Rgb, TaskId};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BarHeight {
    Thin,
    #[default]
    Normal,
    Thick,
}

impl BarHeight {
    pub const ALL: [Self; 3] = [Self::Thin, Self::Normal, Self::Thick];

    pub fn label(self) -> &'static str {
        match self {
            Self::Thin => "Thin",
            Self::Normal => "Normal",
            Self::Thick => "Thick",
        }
    }

    /// Half the bar height in points.
    pub fn half(self) -> f32 {
        match self {
            Self::Thin => 3.5,
            Self::Normal => 6.0,
            Self::Thick => 9.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BarPattern {
    #[default]
    Solid,
    Hatched,
    Outline,
}

impl BarPattern {
    pub const ALL: [Self; 3] = [Self::Solid, Self::Hatched, Self::Outline];

    pub fn label(self) -> &'static str {
        match self {
            Self::Solid => "Solid",
            Self::Hatched => "Hatched",
            Self::Outline => "Outline only",
        }
    }
}

/// Text drawn to the right of a bar.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BarLabel {
    #[default]
    None,
    Name,
    Resources,
    Dates,
    Progress,
}

impl BarLabel {
    pub const ALL: [Self; 5] = [
        Self::None,
        Self::Name,
        Self::Resources,
        Self::Dates,
        Self::Progress,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "No text",
            Self::Name => "Task name",
            Self::Resources => "Resource names",
            Self::Dates => "Start and finish",
            Self::Progress => "% complete",
        }
    }
}

/// How a task's Gantt bar is drawn. Unset parts follow the task's
/// categories and then the automatic style.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BarStyle {
    /// Bar colour. `None` keeps the automatic colour.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<Rgb>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<BarHeight>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pattern: Option<BarPattern>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<BarLabel>,
}

impl BarStyle {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Fill unset parts from a lower-priority style.
    pub fn then(self, lower: Self) -> Self {
        Self {
            fill: self.fill.or(lower.fill),
            height: self.height.or(lower.height),
            pattern: self.pattern.or(lower.pattern),
            label: self.label.or(lower.label),
        }
    }

    /// True when the style sets more than a colour.
    pub fn has_format(&self) -> bool {
        self.height.is_some() || self.pattern.is_some() || self.label.is_some()
    }
}

/// Where a bar's look comes from, for tooltips and dialogs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BarSource<'a> {
    Task,
    Category(&'a crate::Category),
    Automatic,
}

impl Plan {
    /// The task's own bar style, without category styles.
    pub fn task_bar_style(&self, task: TaskId) -> BarStyle {
        self.task_styles.get(&task).copied().unwrap_or_default()
    }

    /// The style a task's bar is drawn with: the task's own settings, then
    /// each of its categories in list order.
    pub fn bar_style(&self, task: TaskId) -> BarStyle {
        self.categories
            .of(task)
            .fold(self.task_bar_style(task), |style, category| {
                style.then(category.bar)
            })
    }

    /// Where the bar colour comes from.
    pub fn bar_fill_source(&self, task: TaskId) -> BarSource<'_> {
        if self.task_bar_style(task).fill.is_some() {
            BarSource::Task
        } else if let Some(category) = self
            .categories
            .of(task)
            .find(|category| category.bar.fill.is_some())
        {
            BarSource::Category(category)
        } else {
            BarSource::Automatic
        }
    }

    /// The task and, when `subtasks` is set, every task in its outline branch.
    pub fn with_subtasks(&self, task: TaskId, subtasks: bool) -> Vec<TaskId> {
        match self.index(task) {
            Some(index) if subtasks => self.tasks[index..self.subtree_end(index)]
                .iter()
                .map(|task| task.id)
                .collect(),
            Some(_) => vec![task],
            None => Vec::new(),
        }
    }
}

pub(crate) fn validate(plan: &Plan, indices: &HashMap<TaskId, usize>) -> Result<(), PlanError> {
    match plan
        .task_styles
        .keys()
        .find(|task| !indices.contains_key(task))
    {
        Some(task) => Err(PlanError::Invalid(format!(
            "A bar style references missing task #{task}."
        ))),
        None => Ok(()),
    }
}
