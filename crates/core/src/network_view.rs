use crate::{
    CalculatedField, CustomFieldId, CustomValue, FieldScope, Localisation, Plan, PlanError, Rgb,
    Schedule, Task, TaskId, Timing,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::RangeInclusive,
};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkArrangement {
    #[default]
    Dependencies,
    StartDay,
    StartWeek,
    StartMonth,
    CriticalFirst,
    CenteredAcross,
    CenteredDown,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkGrouping {
    #[default]
    None,
    Status,
    Criticality,
    Category,
}

impl NetworkGrouping {
    pub fn is_none(&self) -> bool {
        *self == Self::None
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct NetworkPosition {
    pub x: u32,
    pub y: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkCardKind {
    Task,
    Critical,
    Summary,
    Milestone,
    InProgress,
    Complete,
    CriticalSummary,
    CriticalMilestone,
    ProjectSummary,
    Highlighted,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkHighlightFilter {
    #[default]
    All,
    Critical,
    Overdue,
    Unassigned,
    Milestones,
    NotStarted,
    InProgress,
    Complete,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct NetworkHighlight {
    pub filter: NetworkHighlightFilter,
    pub search: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub only_matches: bool,
}

impl NetworkHighlight {
    pub fn is_default(&self) -> bool {
        !self.only_matches && !self.has_criteria()
    }

    pub fn has_criteria(&self) -> bool {
        self.filter != NetworkHighlightFilter::All || !self.search.trim().is_empty()
    }

    pub fn filters_cards(&self) -> bool {
        self.only_matches && self.has_criteria()
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkCardField {
    Id,
    Start,
    Finish,
    Duration,
    Slack,
    Progress,
    Status,
    Predecessors,
    Empty,
    Custom(CustomFieldId),
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct NetworkCardTemplate {
    pub fields: Vec<NetworkCardField>,
    pub columns: u8,
    pub hide_field_labels: bool,
    pub square_corners: bool,
    pub strong_border: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<Rgb>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border: Option<Rgb>,
    pub gridlines: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row_gridlines: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column_gridlines: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_shape: Option<NetworkCardShape>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub border_width: Option<u8>,
    #[serde(skip_serializing_if = "NetworkCardPattern::is_solid")]
    pub fill_pattern: NetworkCardPattern,
}

impl Default for NetworkCardTemplate {
    fn default() -> Self {
        Self {
            fields: Vec::new(),
            columns: 2,
            hide_field_labels: false,
            square_corners: false,
            strong_border: false,
            fill: None,
            border: None,
            gridlines: false,
            row_gridlines: None,
            column_gridlines: None,
            border_shape: None,
            border_width: None,
            fill_pattern: NetworkCardPattern::Solid,
        }
    }
}

impl NetworkCardTemplate {
    pub const MAX_COLUMNS: u8 = 4;
    pub const MAX_ROWS: usize = 4;

    pub fn shape(&self) -> NetworkCardShape {
        self.border_shape.unwrap_or(if self.square_corners {
            NetworkCardShape::Rectangle
        } else {
            NetworkCardShape::RoundedRectangle
        })
    }

    pub fn border_width(&self) -> u8 {
        self.border_width
            .unwrap_or(if self.strong_border { 2 } else { 1 })
    }

    pub fn row_gridlines(&self) -> bool {
        self.row_gridlines.unwrap_or(self.gridlines)
    }

    pub fn column_gridlines(&self) -> bool {
        self.column_gridlines.unwrap_or(self.gridlines)
    }

    pub fn column_count(&self) -> usize {
        usize::from(self.columns.clamp(1, Self::MAX_COLUMNS))
    }

    pub fn capacity(&self) -> usize {
        self.column_count() * Self::MAX_ROWS
    }

    pub fn row_count(&self) -> usize {
        self.fields.len().div_ceil(self.column_count())
    }

    pub fn content_height(&self) -> f32 {
        40.0 + self.row_count() as f32 * 16.0
    }

    pub fn field_text(
        &self,
        field: NetworkCardField,
        plan: &Plan,
        schedule: &Schedule,
        index: usize,
    ) -> String {
        if field == NetworkCardField::Empty {
            return String::new();
        }
        let task = &plan.tasks[index];
        self.format_field(field, plan, schedule, task.id.0, || {
            field.value_with_units(
                task,
                &schedule.rows[index],
                plan.localisation,
                plan.work_time_units,
            )
        })
    }

    pub(crate) fn format_field(
        &self,
        field: NetworkCardField,
        plan: &Plan,
        schedule: &Schedule,
        id: u32,
        value: impl FnOnce() -> String,
    ) -> String {
        if field == NetworkCardField::Empty {
            return String::new();
        }
        let value = if let NetworkCardField::Custom(field_id) = field {
            if matches!(
                schedule.calculated_custom_value(field_id, id),
                Some(CalculatedField::OutOfRange)
            ) {
                "#Error".into()
            } else {
                match schedule.custom_value(plan, field_id, id) {
                    Some(CustomValue::Date(at)) => plan.localisation.short_date_time(*at),
                    Some(value) => value.to_string(),
                    None => "—".into(),
                }
            }
        } else {
            value()
        };
        if self.hide_field_labels {
            value
        } else {
            format!("{} {value}", field.label_in(plan))
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkCardShape {
    #[default]
    RoundedRectangle,
    Rectangle,
    WideRoundedRectangle,
    WideRectangle,
    Capsule,
    PointedEnds,
    SlantLeft,
    SlantRight,
    TrapezoidUp,
    TrapezoidDown,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkCardPattern {
    #[default]
    Solid,
    Hollow,
    LightTint,
    MediumTint,
    DarkTint,
    DiagonalLeft,
    DiagonalRight,
    DenseDiagonalLeft,
    DenseDiagonalRight,
    ThinStripes,
    ThickStripes,
    LightDots,
    MediumDots,
    DenseDots,
}

impl NetworkCardPattern {
    fn is_solid(&self) -> bool {
        *self == Self::Solid
    }

    pub fn background(self, fill: Rgb, neutral: Rgb) -> Rgb {
        let amount = match self {
            Self::Hollow => 0.0,
            Self::LightTint => 0.3,
            Self::MediumTint => 0.55,
            Self::DarkTint => 0.8,
            _ => return fill,
        };
        neutral.blend(fill, amount)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct NetworkCardTemplates {
    pub templates: BTreeMap<String, NetworkCardTemplate>,
    pub assignments: BTreeMap<NetworkCardKind, String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub overrides: BTreeMap<TaskId, String>,
}

impl NetworkCardTemplates {
    pub const MAX_TEMPLATES: usize = 64;
    pub const MAX_NAME_LENGTH: usize = 80;

    pub fn is_empty(&self) -> bool {
        self.templates.is_empty() && self.assignments.is_empty() && self.overrides.is_empty()
    }

    pub fn for_project_summary(&self) -> Option<&NetworkCardTemplate> {
        self.assignments
            .get(&NetworkCardKind::ProjectSummary)
            .and_then(|name| self.templates.get(name))
    }

    pub fn for_task(
        &self,
        task: TaskId,
        timing: &Timing,
        summary: bool,
    ) -> Option<&NetworkCardTemplate> {
        self.for_card(task, timing, summary, false)
    }

    pub fn for_card(
        &self,
        task: TaskId,
        timing: &Timing,
        summary: bool,
        highlighted: bool,
    ) -> Option<&NetworkCardTemplate> {
        if let Some(template) = self
            .overrides
            .get(&task)
            .and_then(|name| self.templates.get(name))
        {
            return Some(template);
        }
        let critical = timing.critical();
        let milestone = timing.milestone;
        [
            (highlighted, NetworkCardKind::Highlighted),
            (summary && critical, NetworkCardKind::CriticalSummary),
            (
                !summary && milestone && critical,
                NetworkCardKind::CriticalMilestone,
            ),
            (summary, NetworkCardKind::Summary),
            (milestone, NetworkCardKind::Milestone),
            (timing.percent_complete == 100, NetworkCardKind::Complete),
            (critical, NetworkCardKind::Critical),
            (timing.percent_complete > 0, NetworkCardKind::InProgress),
            (true, NetworkCardKind::Task),
        ]
        .into_iter()
        .filter(|(applies, _)| *applies)
        .filter_map(|(_, kind)| self.assignments.get(&kind))
        .find_map(|name| self.templates.get(name))
    }

    pub fn remove(&mut self, name: &str) {
        self.templates.remove(name);
        self.assignments.retain(|_, target| target != name);
        self.overrides.retain(|_, target| target != name);
    }

    /// Import definitions with unique local names. Assignments refer to tasks
    /// and categories in the destination project and are left intact.
    pub fn import_definitions(&mut self, source: &Self) -> Result<usize, PlanError> {
        let mut merged = self.clone();
        let original_count = merged.templates.len();
        for (name, template) in &source.templates {
            let mut candidate = name.clone();
            let mut copy = 2;
            loop {
                match merged.templates.get(&candidate) {
                    Some(existing) if existing == template => break,
                    Some(_) => {
                        let suffix = format!(" ({copy})");
                        let prefix: String = name
                            .chars()
                            .take(Self::MAX_NAME_LENGTH - suffix.chars().count())
                            .collect();
                        candidate = prefix.trim_end().to_owned() + &suffix;
                        copy += 1;
                    }
                    None => {
                        merged.templates.insert(candidate, template.clone());
                        break;
                    }
                }
            }
        }
        merged.validate()?;
        let added = merged.templates.len() - original_count;
        *self = merged;
        Ok(added)
    }

    fn validate(&self) -> Result<(), PlanError> {
        if self.templates.len() > Self::MAX_TEMPLATES {
            return Err(PlanError::Invalid(
                "Too many Network card templates.".into(),
            ));
        }
        for (name, template) in &self.templates {
            if name.trim() != name
                || name.is_empty()
                || name.chars().count() > Self::MAX_NAME_LENGTH
                || name.chars().any(char::is_control)
            {
                return Err(PlanError::Invalid(
                    "Invalid Network card template name.".into(),
                ));
            }
            if !(1..=NetworkCardTemplate::MAX_COLUMNS).contains(&template.columns)
                || template.fields.len() > template.capacity()
            {
                return Err(PlanError::Invalid(
                    "Network card templates support up to four rows and four columns.".into(),
                ));
            }
            if template
                .border_width
                .is_some_and(|width| !(1..=4).contains(&width))
            {
                return Err(PlanError::Invalid(
                    "Choose a Network card border width from 1 to 4.".into(),
                ));
            }
            let mut unique = BTreeSet::new();
            for &field in template
                .fields
                .iter()
                .filter(|&&field| field != NetworkCardField::Empty)
            {
                if !unique.insert(field) {
                    return Err(PlanError::Invalid(
                        "Choose distinct fields per Network card template.".into(),
                    ));
                }
                if let NetworkCardField::Custom(id) = field
                    && id.spec().is_none_or(|spec| spec.scope != FieldScope::Task)
                {
                    return Err(PlanError::Invalid(
                        "Network cards require task custom fields.".into(),
                    ));
                }
            }
        }
        if self
            .assignments
            .values()
            .chain(self.overrides.values())
            .any(|name| !self.templates.contains_key(name))
        {
            return Err(PlanError::Invalid(
                "A Network card references a missing template.".into(),
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkLegend {
    None,
    #[default]
    FirstPage,
    EveryPage,
    SeparatePage,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct NetworkLegendLabels {
    pub critical: String,
    pub dependency: String,
    pub predecessor_border: String,
    pub continuations: String,
}

impl NetworkLegendLabels {
    pub const MAX_LENGTH: usize = 120;

    pub fn is_default(&self) -> bool {
        [
            &self.critical,
            &self.dependency,
            &self.predecessor_border,
            &self.continuations,
        ]
        .into_iter()
        .all(|label| label.trim().is_empty())
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkPaper {
    #[default]
    A4Landscape,
    A4Portrait,
    LetterLandscape,
    LetterPortrait,
}

impl NetworkPaper {
    pub const ALL: [Self; 4] = [
        Self::A4Landscape,
        Self::A4Portrait,
        Self::LetterLandscape,
        Self::LetterPortrait,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::A4Landscape => "A4 landscape",
            Self::A4Portrait => "A4 portrait",
            Self::LetterLandscape => "Letter landscape",
            Self::LetterPortrait => "Letter portrait",
        }
    }

    pub fn size(self) -> [f32; 2] {
        match self {
            Self::A4Landscape => [842.0, 595.0],
            Self::A4Portrait => [595.0, 842.0],
            Self::LetterLandscape => [792.0, 612.0],
            Self::LetterPortrait => [612.0, 792.0],
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkBackgroundPattern {
    #[default]
    Plain,
    Grid,
    Dots,
}

impl NetworkBackgroundPattern {
    pub const PITCH: f32 = 28.0;
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct NetworkAppearance {
    pub background: Option<Rgb>,
    pub pattern: NetworkBackgroundPattern,
    pub link_color: Option<Rgb>,
    pub critical_link_color: Option<Rgb>,
    pub match_predecessor_border: bool,
}

impl NetworkAppearance {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn dependency_color(self, critical: bool) -> Option<Rgb> {
        if critical {
            self.critical_link_color
        } else {
            self.link_color
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct NetworkRoute {
    pub source: TaskId,
    pub target: TaskId,
    pub corners: Vec<NetworkPosition>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct NetworkLayout {
    pub arrangement: NetworkArrangement,
    #[serde(skip_serializing_if = "NetworkGrouping::is_none")]
    pub grouping: NetworkGrouping,
    #[serde(skip_serializing_if = "NetworkGrid::is_default")]
    pub grid: NetworkGrid,
    pub positions: BTreeMap<TaskId, NetworkPosition>,
    pub manual: bool,
    pub column_spacing: u16,
    pub row_spacing: u16,
    pub zoom: u16,
    pub ids_only: bool,
    #[serde(skip_serializing_if = "NetworkCardTemplates::is_empty")]
    pub card_templates: NetworkCardTemplates,
    pub show_summaries: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub show_project_summary: bool,
    #[serde(skip_serializing_if = "NetworkHighlight::is_default")]
    pub highlight: NetworkHighlight,
    #[serde(skip_serializing_if = "crate::TaskPathOptions::is_empty")]
    pub task_path: crate::TaskPathOptions,
    pub group_summaries: bool,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub collapsed_summaries: BTreeSet<TaskId>,
    pub progress_marks: bool,
    pub straight_links: bool,
    pub arrowheads: bool,
    pub link_labels: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<NetworkRoute>,
    pub print_legend: NetworkLegend,
    #[serde(skip_serializing_if = "NetworkLegendLabels::is_default")]
    pub print_legend_labels: NetworkLegendLabels,
    pub print_paper: NetworkPaper,
    pub keep_cards_together: bool,
    #[serde(skip_serializing_if = "NetworkAppearance::is_default")]
    pub appearance: NetworkAppearance,
}

impl Default for NetworkLayout {
    fn default() -> Self {
        Self {
            arrangement: NetworkArrangement::Dependencies,
            grouping: NetworkGrouping::None,
            grid: NetworkGrid::default(),
            positions: BTreeMap::new(),
            manual: false,
            column_spacing: 54,
            row_spacing: 36,
            zoom: 100,
            ids_only: false,
            card_templates: NetworkCardTemplates::default(),
            show_summaries: true,
            show_project_summary: false,
            highlight: NetworkHighlight::default(),
            task_path: crate::TaskPathOptions::default(),
            group_summaries: false,
            collapsed_summaries: BTreeSet::new(),
            progress_marks: true,
            straight_links: false,
            arrowheads: true,
            link_labels: false,
            routes: Vec::new(),
            print_legend: NetworkLegend::default(),
            print_legend_labels: NetworkLegendLabels::default(),
            print_paper: NetworkPaper::default(),
            keep_cards_together: true,
            appearance: NetworkAppearance::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkAlignment {
    #[default]
    Fill,
    Start,
    Center,
    End,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct NetworkGrid {
    pub fit_columns: bool,
    pub fit_rows: bool,
    pub column_alignment: NetworkAlignment,
    pub row_alignment: NetworkAlignment,
}

impl NetworkGrid {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

impl NetworkLayout {
    pub const SPACING: RangeInclusive<u16> = 24..=200;
    pub const ZOOM: RangeInclusive<u16> = 60..=160;
    pub const MAX_COORDINATE: u32 = 10_000_000;
    pub const MAX_ROUTE_CORNERS: usize = 64;

    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub(crate) fn validate(&self, contains_task: impl Fn(TaskId) -> bool) -> Result<(), PlanError> {
        if !Self::SPACING.contains(&self.column_spacing)
            || !Self::SPACING.contains(&self.row_spacing)
            || !Self::ZOOM.contains(&self.zoom)
        {
            return Err(PlanError::Invalid(
                "Network spacing or zoom is outside its supported range.".into(),
            ));
        }
        self.card_templates.validate()?;
        let labels = &self.print_legend_labels;
        if [
            &labels.critical,
            &labels.dependency,
            &labels.predecessor_border,
            &labels.continuations,
        ]
        .into_iter()
        .any(|label| label.chars().count() > NetworkLegendLabels::MAX_LENGTH)
        {
            return Err(PlanError::Invalid(
                "A Network legend label is too long.".into(),
            ));
        }
        let mut routes = BTreeSet::new();
        for route in &self.routes {
            if route.source == route.target
                || !routes.insert((route.source, route.target))
                || route.corners.is_empty()
                || route.corners.len() > Self::MAX_ROUTE_CORNERS
                || route
                    .corners
                    .iter()
                    .any(|point| point.x > Self::MAX_COORDINATE || point.y > Self::MAX_COORDINATE)
            {
                return Err(PlanError::Invalid("Invalid Network link corners.".into()));
            }
            for id in [route.source, route.target] {
                if !contains_task(id) {
                    return Err(PlanError::MissingTask(id));
                }
            }
        }
        for &task in self
            .collapsed_summaries
            .iter()
            .chain(self.card_templates.overrides.keys())
        {
            if !contains_task(task) {
                return Err(PlanError::MissingTask(task));
            }
        }
        for (&task, position) in &self.positions {
            if !contains_task(task) {
                return Err(PlanError::MissingTask(task));
            }
            if position.x > Self::MAX_COORDINATE || position.y > Self::MAX_COORDINATE {
                return Err(PlanError::Invalid(
                    "A Network card position is outside the diagram.".into(),
                ));
            }
        }
        Ok(())
    }
}

impl NetworkCardField {
    pub fn label(self) -> &'static str {
        match self {
            Self::Id => "ID",
            Self::Start => "Start",
            Self::Finish => "Finish",
            Self::Duration => "Duration",
            Self::Slack => "Slack",
            Self::Progress => "Progress",
            Self::Status => "Status",
            Self::Predecessors => "Predecessors",
            Self::Empty => "Empty",
            Self::Custom(_) => "Custom field",
        }
    }

    pub fn label_in(self, plan: &Plan) -> &str {
        if let Self::Custom(id) = self
            && let Some(field) = plan.custom_fields.get(&id)
        {
            return &field.definition.name;
        }
        self.label()
    }

    pub fn value(self, task: &Task, timing: &Timing, locale: Localisation) -> String {
        self.value_with_units(task, timing, locale, Default::default())
    }

    pub fn value_with_units(
        self,
        task: &Task,
        timing: &Timing,
        locale: Localisation,
        units: crate::WorkTimeUnits,
    ) -> String {
        match self {
            Self::Id => format!("#{}", task.id),
            Self::Empty => String::new(),
            Self::Custom(_) => "—".into(),
            Self::Start if timing.scheduled => locale.short_date(timing.start.date),
            Self::Finish if timing.scheduled => locale.short_date(timing.finish.date),
            Self::Start | Self::Finish => "—".into(),
            Self::Duration => timing
                .duration_input()
                .display_with_units(units)
                .to_string(),
            Self::Slack => timing.slack_duration().map_or_else(
                || "—".into(),
                |duration| duration.display_with_units(units).to_string(),
            ),
            Self::Progress => format!("{}%", timing.percent_complete),
            Self::Status => {
                if timing.critical() {
                    "Critical".into()
                } else {
                    format!(
                        "{} slack",
                        timing
                            .slack_duration()
                            .unwrap_or_default()
                            .display_with_units(units)
                    )
                }
            }
            Self::Predecessors if task.predecessors.is_empty() => "—".into(),
            Self::Predecessors => task
                .predecessors
                .iter()
                .map(|id| id.to_string())
                .collect::<Vec<_>>()
                .join(", "),
        }
    }
}
