use anyhow::{Context, Result, ensure};
use chrono::{NaiveDate, NaiveDateTime, Timelike};
use jacaplan_core::{
    Accrual, ActualWork, AssignmentAmount, BaselineRollup, Command, ConstraintKind, CustomFieldId,
    DateConstraint, Dependency, DurationBasis, EarnedValueMethod, EarnedValueOptions,
    FieldDefinition, FieldFormula, FieldIndicators, FieldKind, FieldScope, FixedCost,
    IndicatorIcon, IndicatorOperand, IndicatorRule, IndicatorTest, LagKind, LevelOptions,
    LevelScope, Link, LinkType, ManualSchedule, NetworkArrangement, NetworkCardTemplates,
    NetworkLayout, NetworkPosition, Plan, Resource, ResourceId, ResourceKind, SchedulePlacement,
    Session, SessionDraft, StatusReschedule, TaskDuration, TaskId, TaskProgressEdit, TaskSplit,
    WorkDuration,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NetworkLegendInput {
    None,
    #[default]
    #[serde(alias = "first")]
    FirstPage,
    #[serde(alias = "every")]
    EveryPage,
    SeparatePage,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NetworkPaperInput {
    #[default]
    A4Landscape,
    A4Portrait,
    LetterLandscape,
    LetterPortrait,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
pub(crate) enum Reference {
    Id(u32),
    Alias {
        #[serde(rename = "ref")]
        alias: String,
    },
}

impl Reference {
    fn resolve(self, aliases: &BTreeMap<String, u32>) -> Result<u32> {
        match self {
            Self::Id(id) => Ok(id),
            Self::Alias { alias } => aliases
                .get(&alias)
                .copied()
                .with_context(|| format!("Unknown batch reference {alias}")),
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum LinkKind {
    Fs,
    Ss,
    Ff,
    Sf,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Predecessor {
    task: Reference,
    kind: LinkKind,
    /// Signed working minutes. A negative value is lead time.
    #[serde(default)]
    lag_minutes: i64,
    /// Use a signed whole percent of the predecessor's duration instead of minutes.
    lag_percent: Option<i64>,
    /// Count calendar time, including nonworking periods.
    #[serde(default)]
    elapsed: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    Work,
    Material,
    Cost,
}

impl From<Kind> for ResourceKind {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Work => Self::Work,
            Kind::Material => Self::Material,
            Kind::Cost => Self::Cost,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub(crate) enum Amount {
    /// Basis points, where 10000 is 100 percent.
    WorkUnits(u32),
    /// Thousandths of a material unit.
    MaterialQuantity(u32),
    /// Thousandths of a material unit per working day.
    MaterialPerDay(u32),
    /// Integer cents in the project's currency.
    Cost(u64),
}

impl From<Amount> for AssignmentAmount {
    fn from(amount: Amount) -> Self {
        match amount {
            Amount::WorkUnits(value) => Self::WorkUnits(value),
            Amount::MaterialQuantity(value) => Self::MaterialQuantity(value),
            Amount::MaterialPerDay(value) => Self::MaterialPerDay(value),
            Amount::Cost(value) => Self::Cost(value),
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Edge {
    Start,
    Finish,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Split {
    pause: String,
    resume: String,
}

impl Split {
    fn value(self) -> Result<TaskSplit> {
        Ok(TaskSplit {
            pause: datetime(&self.pause)?,
            resume: datetime(&self.resume)?,
        })
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "field", content = "value", rename_all = "snake_case")]
pub(crate) enum Progress {
    Percent(Option<u8>),
    ActualStart(Option<String>),
    ActualFinish(Option<String>),
    /// Confirm clearing the remaining estimates as part of recording the actual finish.
    /// Use null to finish at the scheduled time.
    FinishAndClearForecast(Option<String>),
    RemainingMinutes(Option<u64>),
}

impl Progress {
    fn value(self) -> Result<TaskProgressEdit> {
        Ok(match self {
            Self::Percent(value) => TaskProgressEdit::Percent(value),
            Self::ActualStart(value) => {
                TaskProgressEdit::ActualStart(value.as_deref().map(datetime).transpose()?)
            }
            Self::ActualFinish(value) => {
                TaskProgressEdit::ActualFinish(value.as_deref().map(datetime).transpose()?)
            }
            Self::FinishAndClearForecast(value) => TaskProgressEdit::FinishAndClearForecast(
                value.as_deref().map(datetime).transpose()?,
            ),
            Self::RemainingMinutes(value) => {
                TaskProgressEdit::RemainingDuration(value.map(WorkDuration::from_minutes))
            }
        })
    }
}

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DurationBasisInput {
    Working,
    Elapsed,
}

impl From<DurationBasisInput> for DurationBasis {
    fn from(value: DurationBasisInput) -> Self {
        match value {
            DurationBasisInput::Working => Self::Working,
            DurationBasisInput::Elapsed => Self::Elapsed,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CostAccrual {
    Start,
    Prorated,
    #[serde(alias = "finish")]
    End,
}

impl From<CostAccrual> for Accrual {
    fn from(value: CostAccrual) -> Self {
        match value {
            CostAccrual::Start => Self::Start,
            CostAccrual::Prorated => Self::Prorated,
            CostAccrual::End => Self::Finish,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ScopeInput {
    Task,
    Resource,
}

impl From<ScopeInput> for FieldScope {
    fn from(value: ScopeInput) -> Self {
        match value {
            ScopeInput::Task => Self::Task,
            ScopeInput::Resource => Self::Resource,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct IndicatorRuleInput {
    #[schemars(schema_with = "indicator_test_schema")]
    test: IndicatorTest,
    /// Enter values in the field's editable format, or reference a field such as [Cost] or [#188743767].
    #[serde(default)]
    values: Vec<String>,
    #[schemars(schema_with = "indicator_icon_schema")]
    icon: IndicatorIcon,
}

fn indicator_test_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": "string", "enum": IndicatorTest::ALL})
}

fn indicator_icon_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    schemars::json_schema!({"type": "string", "enum": IndicatorIcon::ALL})
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct FieldIndicatorsInput {
    /// Ordered rules for detail rows. The first match wins.
    #[serde(default)]
    tasks: Vec<IndicatorRuleInput>,
    /// Task summaries inherit the detail rules when this list is omitted.
    summaries: Option<Vec<IndicatorRuleInput>>,
    /// The project summary inherits the task summary rules when this list is omitted.
    project: Option<Vec<IndicatorRuleInput>>,
    show_values: Option<bool>,
}

impl FieldIndicatorsInput {
    fn value(self, plan: &Plan, scope: FieldScope, kind: FieldKind) -> Result<FieldIndicators> {
        let parse = |rules: Vec<IndicatorRuleInput>| {
            rules
                .into_iter()
                .enumerate()
                .map(|(index, rule)| {
                    let values = rule
                        .values
                        .iter()
                        .map(|text| {
                            IndicatorOperand::parse(plan, scope, kind, text)
                                .map_err(anyhow::Error::msg)
                        })
                        .collect::<Result<Vec<_>>>()
                        .with_context(|| format!("Indicator rule {}", index + 1))?;
                    Ok(IndicatorRule {
                        test: rule.test,
                        values,
                        icon: rule.icon,
                    })
                })
                .collect::<Result<Vec<_>>>()
        };
        Ok(FieldIndicators {
            tasks: parse(self.tasks)?,
            summaries: self.summaries.map(parse).transpose()?,
            project: self.project.map(parse).transpose()?,
            show_values: self.show_values.unwrap_or(true),
        })
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct FieldFormulaInput {
    /// Project formula using bracketed field names, for example [Work] / 60.
    expression: String,
    /// Evaluate on task summaries and the project summary.
    #[serde(default)]
    summary: bool,
}

impl From<FieldFormulaInput> for FieldFormula {
    fn from(input: FieldFormulaInput) -> Self {
        Self {
            expression: input.expression,
            summary: input.summary,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FieldRollupInput {
    #[default]
    None,
    Maximum,
    Minimum,
    CountAll,
    Sum,
    Average,
    AverageFirstLevel,
    CountFirstLevel,
    CountNonSummaries,
}

impl From<FieldRollupInput> for jacaplan_core::FieldRollup {
    fn from(input: FieldRollupInput) -> Self {
        match input {
            FieldRollupInput::None => Self::None,
            FieldRollupInput::Maximum => Self::Maximum,
            FieldRollupInput::Minimum => Self::Minimum,
            FieldRollupInput::CountAll => Self::CountAll,
            FieldRollupInput::Sum => Self::Sum,
            FieldRollupInput::Average => Self::Average,
            FieldRollupInput::AverageFirstLevel => Self::AverageFirstLevel,
            FieldRollupInput::CountFirstLevel => Self::CountFirstLevel,
            FieldRollupInput::CountNonSummaries => Self::CountNonSummaries,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FieldKindInput {
    Text,
    Number,
    Flag,
    Date,
    Duration,
    Cost,
    Start,
    Finish,
}

impl From<FieldKindInput> for FieldKind {
    fn from(value: FieldKindInput) -> Self {
        match value {
            FieldKindInput::Text => Self::Text,
            FieldKindInput::Number => Self::Number,
            FieldKindInput::Flag => Self::Flag,
            FieldKindInput::Date => Self::Date,
            FieldKindInput::Duration => Self::Duration,
            FieldKindInput::Cost => Self::Cost,
            FieldKindInput::Start => Self::Start,
            FieldKindInput::Finish => Self::Finish,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ContourInput {
    Flat,
    BackLoaded,
    FrontLoaded,
    DoublePeak,
    EarlyPeak,
    LatePeak,
    Bell,
    Turtle,
}

impl From<ContourInput> for jacaplan_core::WorkContour {
    fn from(value: ContourInput) -> Self {
        match value {
            ContourInput::Flat => Self::Flat,
            ContourInput::BackLoaded => Self::BackLoaded,
            ContourInput::FrontLoaded => Self::FrontLoaded,
            ContourInput::DoublePeak => Self::DoublePeak,
            ContourInput::EarlyPeak => Self::EarlyPeak,
            ContourInput::LatePeak => Self::LatePeak,
            ContourInput::Bell => Self::Bell,
            ContourInput::Turtle => Self::Turtle,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum NetworkArrangementInput {
    Dependencies,
    StartDay,
    StartWeek,
    StartMonth,
    CriticalFirst,
    CenteredAcross,
    CenteredDown,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct NetworkPositionInput {
    x: u32,
    y: u32,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct NetworkLayoutInput {
    arrangement: Option<NetworkArrangementInput>,
    grouping: Option<NetworkGroupingInput>,
    grid: Option<NetworkGridInput>,
    positions: BTreeMap<String, NetworkPositionInput>,
    manual: Option<bool>,
    column_spacing: Option<u16>,
    row_spacing: Option<u16>,
    zoom: Option<u16>,
    ids_only: Option<bool>,
    card_templates: Option<NetworkCardTemplatesInput>,
    show_summaries: Option<bool>,
    show_project_summary: Option<bool>,
    highlight: Option<NetworkHighlightInput>,
    task_path: Option<NetworkTaskPathInput>,
    group_summaries: Option<bool>,
    collapsed_summaries: Vec<u32>,
    progress_marks: Option<bool>,
    straight_links: Option<bool>,
    arrowheads: Option<bool>,
    link_labels: Option<bool>,
    routes: Vec<NetworkRouteInput>,
    #[schemars(with = "Option<NetworkLegendInput>")]
    print_legend: Option<jacaplan_core::NetworkLegend>,
    print_legend_labels: Option<NetworkLegendLabelsInput>,
    #[schemars(with = "Option<NetworkPaperInput>")]
    print_paper: Option<jacaplan_core::NetworkPaper>,
    keep_cards_together: Option<bool>,
    appearance: Option<NetworkAppearanceInput>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum NetworkGroupingInput {
    None,
    Status,
    Criticality,
    Category,
}

#[derive(Default, Debug, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct NetworkLegendLabelsInput {
    critical: String,
    dependency: String,
    predecessor_border: String,
    continuations: String,
}

#[derive(Default, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct NetworkHighlightInput {
    filter: NetworkHighlightFilterInput,
    search: String,
    only_matches: bool,
}

#[derive(Default, Debug, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct NetworkTaskPathInput {
    predecessors: bool,
    driving_predecessors: bool,
    successors: bool,
    driven_successors: bool,
}

#[derive(Default, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum NetworkHighlightFilterInput {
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

#[derive(Default, Debug, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct NetworkGridInput {
    fit_columns: Option<bool>,
    fit_rows: Option<bool>,
    column_alignment: Option<NetworkAlignmentInput>,
    row_alignment: Option<NetworkAlignmentInput>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum NetworkAlignmentInput {
    Fill,
    Start,
    Center,
    End,
}

#[derive(Default, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct NetworkCardTemplatesInput {
    templates: BTreeMap<String, NetworkCardTemplateInput>,
    /// Keys are task, critical, summary, milestone, in_progress, or complete.
    assignments: BTreeMap<String, String>,
    /// String keys are numeric task IDs.
    overrides: BTreeMap<String, String>,
}

#[derive(Default, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct NetworkCardTemplateInput {
    fields: Vec<NetworkCardFieldInput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    columns: Option<u8>,
    hide_field_labels: bool,
    square_corners: bool,
    strong_border: bool,
    fill: Option<String>,
    border: Option<String>,
    gridlines: bool,
    row_gridlines: Option<bool>,
    column_gridlines: Option<bool>,
    border_shape: Option<NetworkCardShapeInput>,
    border_width: Option<u8>,
    fill_pattern: NetworkCardPatternInput,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum NetworkCardShapeInput {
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

#[derive(Debug, Default, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum NetworkCardPatternInput {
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

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum NetworkCardFieldInput {
    Id,
    Start,
    Finish,
    Duration,
    Slack,
    Progress,
    Status,
    Predecessors,
    Empty,
    Custom(u32),
}

#[derive(Default, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct NetworkAppearanceInput {
    background: Option<String>,
    pattern: NetworkPatternInput,
    link_color: Option<String>,
    critical_link_color: Option<String>,
    match_predecessor_border: bool,
}

#[derive(Default, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum NetworkPatternInput {
    #[default]
    Plain,
    Grid,
    Dots,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NetworkRouteInput {
    source: u32,
    target: u32,
    corners: Vec<NetworkPositionInput>,
}

impl From<NetworkAlignmentInput> for jacaplan_core::NetworkAlignment {
    fn from(input: NetworkAlignmentInput) -> Self {
        match input {
            NetworkAlignmentInput::Fill => Self::Fill,
            NetworkAlignmentInput::Start => Self::Start,
            NetworkAlignmentInput::Center => Self::Center,
            NetworkAlignmentInput::End => Self::End,
        }
    }
}

impl TryFrom<NetworkLayoutInput> for NetworkLayout {
    type Error = anyhow::Error;

    fn try_from(input: NetworkLayoutInput) -> Result<Self> {
        let default = Self::default();
        let mut positions = BTreeMap::new();
        for (id, point) in input.positions {
            let task = TaskId(
                id.parse()
                    .context("Network position keys must be numeric task IDs")?,
            );
            ensure!(
                positions
                    .insert(
                        task,
                        NetworkPosition {
                            x: point.x,
                            y: point.y
                        }
                    )
                    .is_none(),
                "Duplicate Network position for task #{task}"
            );
        }
        Ok(Self {
            arrangement: match input.arrangement {
                None | Some(NetworkArrangementInput::Dependencies) => {
                    NetworkArrangement::Dependencies
                }
                Some(NetworkArrangementInput::StartDay) => NetworkArrangement::StartDay,
                Some(NetworkArrangementInput::StartWeek) => NetworkArrangement::StartWeek,
                Some(NetworkArrangementInput::StartMonth) => NetworkArrangement::StartMonth,
                Some(NetworkArrangementInput::CriticalFirst) => NetworkArrangement::CriticalFirst,
                Some(NetworkArrangementInput::CenteredAcross) => NetworkArrangement::CenteredAcross,
                Some(NetworkArrangementInput::CenteredDown) => NetworkArrangement::CenteredDown,
            },
            grouping: match input.grouping {
                None | Some(NetworkGroupingInput::None) => jacaplan_core::NetworkGrouping::None,
                Some(NetworkGroupingInput::Status) => jacaplan_core::NetworkGrouping::Status,
                Some(NetworkGroupingInput::Criticality) => {
                    jacaplan_core::NetworkGrouping::Criticality
                }
                Some(NetworkGroupingInput::Category) => jacaplan_core::NetworkGrouping::Category,
            },
            grid: input
                .grid
                .map_or_else(Default::default, |grid| jacaplan_core::NetworkGrid {
                    fit_columns: grid.fit_columns.unwrap_or(false),
                    fit_rows: grid.fit_rows.unwrap_or(false),
                    column_alignment: grid.column_alignment.map(Into::into).unwrap_or_default(),
                    row_alignment: grid.row_alignment.map(Into::into).unwrap_or_default(),
                }),
            positions,
            manual: input.manual.unwrap_or(default.manual),
            column_spacing: input.column_spacing.unwrap_or(default.column_spacing),
            row_spacing: input.row_spacing.unwrap_or(default.row_spacing),
            zoom: input.zoom.unwrap_or(default.zoom),
            ids_only: input.ids_only.unwrap_or(default.ids_only),
            card_templates: input
                .card_templates
                .map(|input| -> Result<NetworkCardTemplates> {
                    Ok(serde_json::from_value(serde_json::to_value(input)?)?)
                })
                .transpose()?
                .unwrap_or_default(),
            show_summaries: input.show_summaries.unwrap_or(default.show_summaries),
            show_project_summary: input
                .show_project_summary
                .unwrap_or(default.show_project_summary),
            highlight: input
                .highlight
                .map(|input| -> Result<jacaplan_core::NetworkHighlight> {
                    Ok(serde_json::from_value(serde_json::to_value(input)?)?)
                })
                .transpose()?
                .unwrap_or_default(),
            task_path: input.task_path.map_or_else(Default::default, |path| {
                jacaplan_core::TaskPathOptions {
                    predecessors: path.predecessors,
                    driving_predecessors: path.driving_predecessors,
                    successors: path.successors,
                    driven_successors: path.driven_successors,
                }
            }),
            group_summaries: input.group_summaries.unwrap_or(default.group_summaries),
            collapsed_summaries: input.collapsed_summaries.into_iter().map(TaskId).collect(),
            progress_marks: input.progress_marks.unwrap_or(default.progress_marks),
            straight_links: input.straight_links.unwrap_or(default.straight_links),
            arrowheads: input.arrowheads.unwrap_or(default.arrowheads),
            link_labels: input.link_labels.unwrap_or(default.link_labels),
            routes: input
                .routes
                .into_iter()
                .map(|route| jacaplan_core::NetworkRoute {
                    source: TaskId(route.source),
                    target: TaskId(route.target),
                    corners: route
                        .corners
                        .into_iter()
                        .map(|point| NetworkPosition {
                            x: point.x,
                            y: point.y,
                        })
                        .collect(),
                })
                .collect(),
            print_legend: input.print_legend.unwrap_or(default.print_legend),
            print_legend_labels: input.print_legend_labels.map_or_else(
                Default::default,
                |labels| jacaplan_core::NetworkLegendLabels {
                    critical: labels.critical,
                    dependency: labels.dependency,
                    predecessor_border: labels.predecessor_border,
                    continuations: labels.continuations,
                },
            ),
            print_paper: input.print_paper.unwrap_or(default.print_paper),
            keep_cards_together: input
                .keep_cards_together
                .unwrap_or(default.keep_cards_together),
            appearance: input
                .appearance
                .map(|input| -> Result<jacaplan_core::NetworkAppearance> {
                    Ok(serde_json::from_value(serde_json::to_value(input)?)?)
                })
                .transpose()?
                .unwrap_or_default(),
        })
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct Operation(OperationInput);

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(rename = "Operation")]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum OperationInput {
    SetCapacityProfile {
        resource: Reference,
        class: CapacityClassInput,
        #[serde(default)]
        tags: Vec<String>,
    },
    ReserveFacility {
        task: Reference,
        facility: Reference,
        units: u32,
        occupied_minutes: u64,
        contiguous: bool,
    },
    ClearFacilityReservation {
        task: Reference,
        facility: Reference,
    },
    RequireSpecialistCapability {
        task: Reference,
        capability: Option<String>,
    },
    AssignSpecialist {
        task: Reference,
        person: Reference,
        override_reason: Option<String>,
    },
    MoveToAvailableFacilitySlot {
        task: Reference,
        facility: Reference,
    },
    /// Save a bounded recovery alternative with a deterministic comparison.
    SaveRecoveryScenario {
        index: Option<usize>,
        name: String,
        #[serde(default)]
        assumptions: String,
        edits: Vec<RecoveryEditInput>,
    },
    RemoveRecoveryScenario {
        index: usize,
    },
    /// Apply a saved scenario only when its source is still current.
    ApplyRecoveryScenario {
        index: usize,
    },
    /// Replace the saved Network view. Omitted settings use defaults and position keys are task IDs.
    SetNetworkLayout {
        layout: Box<NetworkLayoutInput>,
    },
    AddTask {
        alias: Option<String>,
        after: Option<Reference>,
        name: String,
        /// Minutes in the selected duration basis. Zero creates a milestone.
        duration_minutes: u64,
        /// Defaults to working time. Elapsed time includes nonworking hours.
        duration_basis: Option<DurationBasisInput>,
        #[serde(default)]
        predecessors: Vec<Predecessor>,
    },
    AddRecurringTask {
        alias: Option<String>,
        after: Option<Reference>,
        name: String,
        recurrence: RecurrenceInput,
    },
    EditRecurringTask {
        task: Reference,
        name: Option<String>,
        recurrence: RecurrenceInput,
    },
    EditTask {
        task: Reference,
        name: Option<String>,
        duration_minutes: Option<u64>,
        /// Omit to keep the task's current duration basis.
        duration_basis: Option<DurationBasisInput>,
        /// Replaces the predecessor list. An empty array clears it.
        predecessors: Option<Vec<Predecessor>>,
    },
    RemoveTask {
        task: Reference,
    },
    IndentTask {
        task: Reference,
    },
    OutdentTask {
        task: Reference,
    },
    SetTaskActive {
        task: Reference,
        active: bool,
    },
    SetTaskMode {
        task: Reference,
        mode: ScheduleMode,
    },
    SetTaskPlacement {
        task: Reference,
        placement: Placement,
    },
    SetTaskConstraint {
        task: Reference,
        /// Use null to clear the dated constraint.
        constraint: Option<ConstraintInput>,
    },
    SetTaskDeadline {
        task: Reference,
        /// Local YYYY-MM-DDTHH:MM, or null to clear the deadline.
        at: Option<String>,
    },
    SetProjectAnchor {
        anchor: ProjectAnchor,
    },
    SaveCustomField {
        scope: ScopeInput,
        kind: FieldKindInput,
        /// Use the numbered local field, or omit to use the first available slot.
        slot: Option<u8>,
        name: String,
        #[serde(default)]
        lookup: Vec<String>,
        #[serde(default)]
        restricted: bool,
        default: Option<String>,
        #[serde(default)]
        rollup: FieldRollupInput,
        indicators: Option<FieldIndicatorsInput>,
        formula: Option<FieldFormulaInput>,
    },
    SetCustomFieldFormula {
        /// Field ID from the project snapshot.
        field: u32,
        /// Use null to restore direct editing on detail rows.
        formula: Option<FieldFormulaInput>,
    },
    SetCustomFieldIndicators {
        /// Field ID from the project snapshot.
        field: u32,
        /// Use null to display values instead of icons.
        indicators: Option<FieldIndicatorsInput>,
    },
    RemoveCustomField {
        /// Field ID from the project snapshot.
        field: u32,
    },
    SetCustomFieldValue {
        /// Field ID from the project snapshot.
        field: u32,
        /// Task ID or batch reference. Use task ID 0 for the project summary.
        task: Option<Reference>,
        /// Resource ID or batch reference.
        resource: Option<Reference>,
        /// Use the field's editable text format, or null to clear an override.
        value: Option<String>,
    },
    SetTaskDate {
        task: Reference,
        edge: Edge,
        /// Local YYYY-MM-DDTHH:MM, or null to clear the pinned date.
        at: Option<String>,
    },
    SetTaskSplits {
        task: Reference,
        splits: Vec<Split>,
    },
    SetEarnedValueOptions {
        /// Slot 0 selects the unnumbered baseline. Slots 1–10 select numbered baselines.
        baseline_slot: u8,
        /// Applies to newly added tasks.
        default_method: EarnedValueMethodInput,
    },
    SetTaskEarnedValue {
        task: Reference,
        method: EarnedValueMethodInput,
        /// A whole percentage, or null to clear the physical progress input.
        physical_percent_complete: Option<u8>,
    },
    SetTaskProgress {
        task: Reference,
        progress: Progress,
    },
    AddResource {
        alias: Option<String>,
        name: String,
        kind: Kind,
        group: Option<String>,
        material_label: Option<String>,
        max_units: Option<u32>,
        standard_rate_cents: Option<u64>,
        cost_per_use_cents: Option<u64>,
    },
    EditResource {
        resource: Reference,
        name: Option<String>,
        group: Option<String>,
        material_label: Option<String>,
        max_units: Option<u32>,
        standard_rate_cents: Option<u64>,
        cost_per_use_cents: Option<u64>,
    },
    RemoveResource {
        resource: Reference,
    },
    SetAssignment {
        task: Reference,
        resource: Reference,
        /// Use null to remove an assignment.
        amount: Option<Amount>,
    },
    SetManualActualCosts {
        enabled: bool,
    },
    SetFixedCost {
        /// Omit the task to edit the project summary's own expense.
        task: Option<Reference>,
        cents: u64,
        accrual: Option<CostAccrual>,
    },
    SetDefaultFixedCostAccrual {
        accrual: CostAccrual,
    },
    MoveTeamAssignment {
        task: Reference,
        /// Omit for an unassigned task.
        from: Option<Reference>,
        /// Omit to leave work unassigned.
        to: Option<Reference>,
        /// Local YYYY-MM-DDTHH:MM. Omit to reschedule using the destination calendar.
        start: Option<String>,
        #[serde(default)]
        prevent_overallocations: bool,
    },
    SetAssignmentPeriodWork {
        task: Reference,
        /// Omit to distribute the amount among the task’s work assignments.
        resource: Option<Reference>,
        /// First local date in the period, in YYYY-MM-DD.
        date: String,
        /// Number of days. Omit for a one-day edit.
        days: Option<u16>,
        /// Planned regular work. Zero clears the existing amount.
        work_minutes: u64,
    },
    SetAssignmentContour {
        task: Reference,
        resource: Reference,
        contour: ContourInput,
    },
    SetAssignmentActualCosts {
        task: Reference,
        resource: Reference,
        /// Replace the ledger, or use null to clear it.
        costs: Option<ActualCostInput>,
    },
    SetCompletedAssignmentActualCost {
        task: Reference,
        resource: Reference,
        /// Set a cost override in automatic mode, or use null to return to calculated costs.
        cost: Option<CompletedActualCostInput>,
    },
    SetAssignmentActual {
        task: Reference,
        resource: Reference,
        date: String,
        regular_minutes: u64,
        overtime_minutes: u64,
    },
    SetAssignmentLevelingDelay {
        task: Reference,
        resource: Reference,
        /// Signed working minutes. Use negative minutes in a finish-date schedule or zero to clear.
        minutes: i64,
    },
    SetAssignmentTiming {
        task: Reference,
        resource: Reference,
        /// Working minutes from the task's start. Zero clears the delay.
        start_delay_minutes: Option<u64>,
        /// Replaces the assignment's scheduled pauses. An empty array clears them.
        splits: Option<Vec<Split>>,
    },
    ApplyLeveling {
        /// Omit to level all work resources.
        scope: Option<LevelSelection>,
        #[serde(default)]
        within_slack: bool,
        #[serde(default)]
        split: bool,
        #[serde(default)]
        independent: bool,
    },
    ClearLeveling,
    CaptureBaseline {
        /// Baseline slot 0 through 10. Zero is the unnumbered Baseline.
        #[serde(default)]
        slot: u8,
        /// Capture date in YYYY-MM-DD.
        saved_on: String,
        /// Task IDs or batch references. Omit to save the entire project.
        tasks: Option<Vec<Reference>>,
        /// Recalculate all parent summaries of selected tasks from saved values.
        #[serde(default)]
        rollup_to_all_summaries: bool,
        /// Recalculate selected summaries from their saved subtasks.
        #[serde(default)]
        rollup_from_subtasks: bool,
    },
    ClearBaseline {
        /// Baseline slot 0 through 10. Zero is the unnumbered Baseline.
        #[serde(default)]
        slot: u8,
        /// Task IDs or batch references. Omit to clear the entire slot.
        tasks: Option<Vec<Reference>>,
    },
    SaveInterimPlan {
        /// Interim plan slot 1 through 10.
        slot: u8,
        /// Capture date in YYYY-MM-DD.
        saved_on: String,
        /// Omit to copy the current schedule dates.
        source: Option<InterimDateSource>,
        /// Task IDs or batch references. Omit to copy dates for the entire project.
        tasks: Option<Vec<Reference>>,
        /// Recalculate parent summaries from saved dates.
        #[serde(default)]
        rollup_to_all_summaries: bool,
        /// Rebuild selected summaries from their subtasks' saved dates.
        #[serde(default)]
        rollup_from_subtasks: bool,
    },
    ClearInterimPlan {
        /// Interim plan slot 1 through 10.
        slot: u8,
        /// Task IDs or batch references. Omit to clear the entire slot.
        tasks: Option<Vec<Reference>>,
    },
    SetStatusDate {
        /// YYYY-MM-DD, or null to clear the status date.
        date: Option<String>,
        #[serde(default)]
        reschedule: bool,
        /// Move unfinished work to working time after the entire status date.
        #[serde(default)]
        reschedule_after_status_date: bool,
    },
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum CapacityClassInput {
    Person,
    Role,
    Facility,
    ExternalService,
}

impl From<CapacityClassInput> for jacaplan_core::facilities::CapacityClass {
    fn from(class: CapacityClassInput) -> Self {
        match class {
            CapacityClassInput::Person => Self::Person,
            CapacityClassInput::Role => Self::Role,
            CapacityClassInput::Facility => Self::Facility,
            CapacityClassInput::ExternalService => Self::ExternalService,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum RecoveryEditInput {
    Duration {
        task: Reference,
        duration_minutes: u64,
        duration_basis: Option<DurationBasisInput>,
    },
    TaskRules {
        task: Reference,
        constraint: Option<ConstraintInput>,
        deadline: Option<String>,
    },
    Dependencies {
        task: Reference,
        predecessors: Vec<Predecessor>,
    },
    SupplierPromise {
        record: u32,
        task: Reference,
        recorded: String,
        promised: String,
    },
    Level {
        #[serde(default)]
        within_slack: bool,
        #[serde(default)]
        split: bool,
        #[serde(default)]
        independent: bool,
    },
}

impl RecoveryEditInput {
    fn value(self, ids: &Aliases) -> Result<jacaplan_core::scenarios::Edit> {
        use jacaplan_core::scenarios::Edit;
        Ok(match self {
            Self::Duration {
                task,
                duration_minutes,
                duration_basis,
            } => Edit::Duration {
                task: ids.task(task)?,
                duration: TaskDuration {
                    estimated: None,
                    length: WorkDuration::from_minutes(duration_minutes),
                    basis: duration_basis.map(Into::into).unwrap_or_default(),
                },
            },
            Self::TaskRules {
                task,
                constraint,
                deadline,
            } => Edit::TaskRules {
                task: ids.task(task)?,
                constraint: constraint.map(ConstraintInput::value).transpose()?,
                deadline: deadline
                    .map(|text| NaiveDateTime::parse_from_str(&text, "%Y-%m-%dT%H:%M"))
                    .transpose()
                    .context("Invalid local deadline")?,
            },
            Self::Dependencies { task, predecessors } => Edit::Dependencies {
                task: ids.task(task)?,
                predecessors: ids.predecessors(predecessors)?,
            },
            Self::SupplierPromise {
                record,
                task,
                recorded,
                promised,
            } => Edit::SupplierPromise {
                record: jacaplan_core::project_records::ProjectRecordId(record),
                task: ids.task(task)?,
                recorded: recorded
                    .parse()
                    .context("Invalid supplier recording date")?,
                promised: promised.parse().context("Invalid supplier promise date")?,
            },
            Self::Level {
                within_slack,
                split,
                independent,
            } => Edit::Level {
                options: LevelOptions {
                    scope: LevelScope::All,
                    within_slack,
                    split,
                    independent,
                    ..LevelOptions::default()
                },
            },
        })
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;

    #[test]
    fn named_recovery_operations_preview_save_and_apply_through_the_session() {
        let mut session = Session::new(Plan::new(
            "Recovery test",
            NaiveDate::from_ymd_opt(2026, 6, 8).unwrap(),
        ))
        .unwrap();
        let task = session
            .execute(Command::Add {
                after: None,
                name: "Enclosure lead time".into(),
                duration: WorkDuration::DAY,
                predecessors: Vec::new(),
            })
            .unwrap()
            .unwrap();
        let stage_one = |session: &Session, operation| {
            stage(
                session.draft(),
                [serde_json::from_value::<Operation>(operation).map_err(Into::into)],
                |_| Ok(()),
            )
            .unwrap()
            .0
        };
        let draft = stage_one(
            &session,
            serde_json::json!({"op":"save_recovery_scenario", "name":"Expedite enclosure",
            "assumptions":"Additional supplier shift", "edits":[{"kind":"duration", "task":task.0, "duration_minutes":240}]}),
        );
        assert!(session.plan().scenarios.is_empty());
        assert_eq!(draft.session().plan().tasks[0].duration, WorkDuration::DAY);
        assert_eq!(session.commit_draft(draft), Some(true));
        let draft = stage_one(
            &session,
            serde_json::json!({"op":"apply_recovery_scenario", "index":0}),
        );
        assert_eq!(session.plan().tasks[0].duration, WorkDuration::DAY);
        assert_eq!(session.commit_draft(draft), Some(true));
        assert_eq!(
            session.plan().tasks[0].duration,
            WorkDuration::from_minutes(240)
        );
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecurrenceInput {
    /// YYYY-MM-DD.
    start: String,
    duration_minutes: u64,
    duration_basis: Option<DurationBasisInput>,
    /// Number of days, weeks, months, or years per recurrence interval.
    every: u16,
    pattern: RecurrencePatternInput,
    end: RecurrenceEndInput,
    /// Defaults to next_working_day. Use skip to omit nonworking dates.
    #[serde(default)]
    #[schemars(with = "Option<String>")]
    nonworking: jacaplan_core::NonworkingOccurrence,
    calendar: Option<String>,
    #[serde(default)]
    ignore_resource_calendars: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum RecurrencePatternInput {
    Daily {
        #[serde(default)]
        working_days: bool,
    },
    Weekly {
        /// Monday through Sunday.
        weekdays: [bool; 7],
    },
    Monthly {
        on: MonthOccurrenceInput,
    },
    Yearly {
        month: u8,
        on: MonthOccurrenceInput,
    },
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum MonthOccurrenceInput {
    Day {
        day: u8,
    },
    Position {
        /// first, second, third, fourth, or last.
        #[schemars(with = "String")]
        position: jacaplan_core::MonthPosition,
        /// A weekday name, day, weekday, or weekend_day.
        #[schemars(with = "String")]
        item: jacaplan_core::MonthItem,
    },
}

impl From<MonthOccurrenceInput> for jacaplan_core::MonthOccurrence {
    fn from(on: MonthOccurrenceInput) -> Self {
        match on {
            MonthOccurrenceInput::Day { day } => Self::Day { day },
            MonthOccurrenceInput::Position { position, item } => Self::Position { position, item },
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum RecurrenceEndInput {
    Count { count: u32 },
    Date { through: String },
}

impl RecurrenceInput {
    fn rule(self) -> Result<jacaplan_core::Recurrence> {
        use jacaplan_core::{Recurrence, RecurrenceEnd, RecurrencePattern};
        Ok(Recurrence {
            start: self
                .start
                .parse()
                .context("Use YYYY-MM-DD for recurrence dates")?,
            every: self.every,
            pattern: match self.pattern {
                RecurrencePatternInput::Daily { working_days } => {
                    RecurrencePattern::Daily { working_days }
                }
                RecurrencePatternInput::Weekly { weekdays } => {
                    RecurrencePattern::Weekly { weekdays }
                }
                RecurrencePatternInput::Monthly { on } => {
                    RecurrencePattern::Monthly { on: on.into() }
                }
                RecurrencePatternInput::Yearly { month, on } => RecurrencePattern::Yearly {
                    month,
                    on: on.into(),
                },
            },
            end: match self.end {
                RecurrenceEndInput::Count { count } => RecurrenceEnd::Count { count },
                RecurrenceEndInput::Date { through } => RecurrenceEnd::Date {
                    through: through
                        .parse()
                        .context("Use YYYY-MM-DD for the recurrence end date")?,
                },
            },
            duration: TaskDuration {
                estimated: None,
                length: WorkDuration::from_minutes(self.duration_minutes),
                basis: self.duration_basis.map(Into::into).unwrap_or_default(),
            },
            nonworking: self.nonworking,
            calendar: self.calendar,
            ignore_resource_calendars: self.ignore_resource_calendars,
        })
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum LevelSelection {
    All,
    Resources { resources: Vec<Reference> },
    Tasks { tasks: Vec<Reference> },
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum InterimDateSource {
    #[default]
    Current,
    Baseline {
        slot: u8,
    },
    Interim {
        slot: u8,
    },
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Placement {
    ProjectDefault,
    AsSoonAsPossible,
    AsLateAsPossible,
}

impl Placement {
    fn value(self) -> SchedulePlacement {
        match self {
            Self::ProjectDefault => SchedulePlacement::ProjectDefault,
            Self::AsSoonAsPossible => SchedulePlacement::AsSoonAsPossible,
            Self::AsLateAsPossible => SchedulePlacement::AsLateAsPossible,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DateConstraintKind {
    StartNoEarlier,
    StartNoLater,
    FinishNoEarlier,
    FinishNoLater,
    MustStart,
    MustFinish,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConstraintInput {
    kind: DateConstraintKind,
    /// Local YYYY-MM-DDTHH:MM.
    at: String,
}

impl ConstraintInput {
    fn value(self) -> Result<DateConstraint> {
        let kind = match self.kind {
            DateConstraintKind::StartNoEarlier => ConstraintKind::StartNoEarlier,
            DateConstraintKind::StartNoLater => ConstraintKind::StartNoLater,
            DateConstraintKind::FinishNoEarlier => ConstraintKind::FinishNoEarlier,
            DateConstraintKind::FinishNoLater => ConstraintKind::FinishNoLater,
            DateConstraintKind::MustStart => ConstraintKind::MustStart,
            DateConstraintKind::MustFinish => ConstraintKind::MustFinish,
        };
        Ok(DateConstraint {
            kind,
            at: datetime(&self.at)?,
        })
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ProjectAnchor {
    Start {
        /// YYYY-MM-DD.
        date: String,
    },
    Finish {
        /// Local YYYY-MM-DDTHH:MM.
        at: String,
    },
}

impl ProjectAnchor {
    fn command(self, plan: &Plan) -> Result<Command> {
        Ok(match self {
            Self::Finish { at } => Command::SetProjectAnchor {
                finish: Some(datetime(&at)?),
            },
            Self::Start { date } => Command::Batch(vec![
                Command::SetProjectAnchor { finish: None },
                Command::Settings {
                    name: plan.name.clone(),
                    start: date
                        .parse()
                        .context("Expected a project start date in YYYY-MM-DD")?,
                    calendar: plan.calendar.clone(),
                    critical_path: plan.critical_path,
                },
            ]),
        })
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum ScheduleMode {
    Automatic,
    Manual {
        /// Local ISO date and time, a date, or planning text.
        #[serde(default)]
        start: String,
        #[serde(default)]
        finish: String,
        /// Task duration such as 2d or 2ed, or planning text.
        #[serde(default)]
        duration: String,
    },
}

impl ScheduleMode {
    fn manual_schedule(self) -> Option<ManualSchedule> {
        match self {
            Self::Automatic => None,
            Self::Manual {
                start,
                finish,
                duration,
            } => Some(ManualSchedule {
                start,
                finish,
                duration,
            }),
        }
    }
}

#[derive(Clone, Default, Serialize)]
pub struct Aliases {
    tasks: BTreeMap<String, u32>,
    resources: BTreeMap<String, u32>,
}

fn register(aliases: &mut BTreeMap<String, u32>, alias: Option<String>, id: u32) -> Result<()> {
    if let Some(alias) = alias {
        ensure!(
            !alias.is_empty() && !aliases.contains_key(&alias),
            "Batch references must be nonempty and unique within each entity type"
        );
        aliases.insert(alias, id);
    }
    Ok(())
}

fn datetime(value: &str) -> Result<NaiveDateTime> {
    let at = NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M")
        .or_else(|_| value.parse())
        .context("Use a local date and time such as 2026-01-09T08:00")?;
    ensure!(
        at.second() == 0 && at.nanosecond() == 0,
        "Use whole minutes"
    );
    Ok(at)
}

impl Aliases {
    fn task(&self, reference: Reference) -> Result<TaskId> {
        Ok(TaskId(reference.resolve(&self.tasks)?))
    }

    fn resource(&self, reference: Reference) -> Result<ResourceId> {
        Ok(ResourceId(reference.resolve(&self.resources)?))
    }

    fn predecessors(&self, values: Vec<Predecessor>) -> Result<Vec<Dependency>> {
        values
            .into_iter()
            .map(|value| {
                ensure!(
                    value.lag_percent.is_none() || value.lag_minutes == 0,
                    "Choose minutes or percent for lag"
                );
                let lag = value.lag_percent.unwrap_or(value.lag_minutes);
                let lag_kind = match (
                    lag != 0 && value.lag_percent.is_some(),
                    lag != 0 && value.elapsed,
                ) {
                    (false, false) => LagKind::Working,
                    (false, true) => LagKind::Elapsed,
                    (true, false) => LagKind::Percent,
                    (true, true) => LagKind::ElapsedPercent,
                };
                Ok(Dependency {
                    predecessor: self.task(value.task)?,
                    link: Link {
                        kind: match value.kind {
                            LinkKind::Fs => LinkType::FinishStart,
                            LinkKind::Ss => LinkType::StartStart,
                            LinkKind::Ff => LinkType::FinishFinish,
                            LinkKind::Sf => LinkType::StartFinish,
                        },
                        lag,
                        lag_kind,
                    },
                })
            })
            .collect()
    }
}

pub fn stage(
    mut draft: SessionDraft,
    operations: impl IntoIterator<Item = Result<Operation>, IntoIter: ExactSizeIterator>,
    authorize: impl Fn(&Command) -> Result<()>,
) -> Result<(SessionDraft, Aliases)> {
    let operations = operations.into_iter();
    ensure!(
        (1..=100).contains(&operations.len()),
        "A batch must contain between 1 and 100 operations"
    );
    let mut aliases = Aliases::default();
    let mut pending = Vec::new();
    let mut ids = std::collections::BTreeSet::new();
    for (index, operation) in operations.enumerate() {
        // A plain rename of a distinct leaf neither reads another name nor
        // changes timing. A recurring summary can rename its children.
        let rename = match &operation {
            Ok(Operation(OperationInput::EditTask {
                task: Reference::Id(id),
                name: Some(name),
                duration_minutes: None,
                duration_basis: None,
                predecessors: None,
            })) if !name.trim().is_empty() => {
                let plan = draft.session().plan();
                plan.index(TaskId(*id))
                    .filter(|&i| !plan.is_summary(i))
                    .map(|_| TaskId(*id))
            }
            _ => None,
        };
        if rename.is_none_or(|id| ids.contains(&id)) {
            flush_renames(&mut draft, &mut pending)?;
            ids.clear();
        }
        let run = || -> Result<()> {
            let command = operation?.0.translate(draft.session(), &mut aliases)?;
            authorize(&command)?;
            if let Some(id) = rename {
                ids.insert(id);
                pending.push((index, command));
            } else {
                draft.execute(command)?;
            }
            Ok(())
        };
        run().with_context(|| format!("Operation {}", index + 1))?;
    }
    flush_renames(&mut draft, &mut pending)?;
    Ok((draft, aliases))
}

fn flush_renames(draft: &mut SessionDraft, pending: &mut Vec<(usize, Command)>) -> Result<()> {
    if pending.len() > 1 {
        let batch = Command::Batch(pending.iter().map(|(_, cmd)| cmd.clone()).collect());
        if draft.execute(batch).is_ok() {
            pending.clear();
            return Ok(());
        }
        // Draft execution is atomic. Replay on failure to retain the offending
        // operation number and the exact validation error of the original path.
    }
    for (index, command) in pending.drain(..) {
        draft
            .execute(command)
            .with_context(|| format!("Operation {}", index + 1))?;
    }
    Ok(())
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum EarnedValueMethodInput {
    PercentComplete,
    PhysicalPercentComplete,
}

impl From<EarnedValueMethodInput> for EarnedValueMethod {
    fn from(input: EarnedValueMethodInput) -> Self {
        match input {
            EarnedValueMethodInput::PercentComplete => Self::PercentComplete,
            EarnedValueMethodInput::PhysicalPercentComplete => Self::PhysicalPercentComplete,
        }
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct ActualCostInput {
    /// Cost in cents for each posting date in YYYY-MM-DD.
    by_date: BTreeMap<String, u64>,
    undated_cents: u64,
    overtime_cents: u64,
}

impl ActualCostInput {
    fn value(self) -> Result<jacaplan_core::AssignmentActualCosts> {
        Ok(jacaplan_core::AssignmentActualCosts {
            by_date: self
                .by_date
                .into_iter()
                .filter(|(_, cents)| *cents != 0)
                .map(|(date, cents)| {
                    Ok((
                        date.parse::<NaiveDate>()
                            .context("Use YYYY-MM-DD for posting dates")?,
                        cents,
                    ))
                })
                .collect::<Result<_>>()?,
            undated: self.undated_cents,
            overtime: self.overtime_cents,
        })
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum CompletedActualCostInput {
    Total {
        cents: u64,
        overtime_cents: Option<u64>,
    },
    Timephased {
        #[serde(flatten)]
        costs: ActualCostInput,
    },
}

impl CompletedActualCostInput {
    fn value(self) -> Result<jacaplan_core::CompletedActualCost> {
        use jacaplan_core::CompletedActualCost;
        Ok(match self {
            Self::Total {
                cents,
                overtime_cents,
            } => CompletedActualCost::Total {
                cents,
                overtime_cents,
            },
            Self::Timephased { costs } => CompletedActualCost::Timephased(costs.value()?),
        })
    }
}

impl OperationInput {
    fn translate(self, session: &Session, ids: &mut Aliases) -> Result<Command> {
        let plan = session.plan();
        Ok(match self {
            Self::SetCapacityProfile {
                resource,
                class,
                tags,
            } => {
                let id = ids.resource(resource)?;
                let mut resource = plan
                    .resources
                    .pool
                    .get(&id)
                    .cloned()
                    .context("The resource does not exist")?;
                resource.planning.capacity_class = class.into();
                resource.planning.capabilities = tags
                    .into_iter()
                    .map(|tag| tag.trim().to_ascii_lowercase())
                    .collect();
                Command::SaveResource(resource)
            }
            Self::ReserveFacility {
                task,
                facility,
                units,
                occupied_minutes,
                contiguous,
            } => {
                let id = ids.task(task)?;
                let facility = ids.resource(facility)?;
                let mut settings = plan.resources.tasks.get(&id).cloned().unwrap_or_default();
                settings.planning.facility_reservations.insert(
                    facility,
                    jacaplan_core::facilities::Reservation {
                        units,
                        length: WorkDuration::from_minutes(occupied_minutes),
                        contiguous,
                    },
                );
                Command::SetTaskResources { id, settings }
            }
            Self::ClearFacilityReservation { task, facility } => {
                let id = ids.task(task)?;
                let mut settings = plan.resources.tasks.get(&id).cloned().unwrap_or_default();
                settings
                    .planning
                    .facility_reservations
                    .remove(&ids.resource(facility)?);
                Command::SetTaskResources { id, settings }
            }
            Self::RequireSpecialistCapability { task, capability } => {
                let id = ids.task(task)?;
                let mut settings = plan.resources.tasks.get(&id).cloned().unwrap_or_default();
                settings.planning.capability = capability.map(|capability| {
                    let override_assignment = settings
                        .planning
                        .capability
                        .filter(|previous| previous.capability == capability)
                        .and_then(|previous| previous.override_assignment);
                    jacaplan_core::facilities::CapabilityDemand {
                        capability,
                        override_assignment,
                    }
                });
                Command::SetTaskResources { id, settings }
            }
            Self::AssignSpecialist {
                task,
                person,
                override_reason,
            } => jacaplan_core::facilities::assign_capability(
                plan,
                ids.task(task)?,
                ids.resource(person)?,
                override_reason,
            )?,
            Self::MoveToAvailableFacilitySlot { task, facility } => {
                jacaplan_core::facilities::move_to_facility_slot(
                    session,
                    ids.resource(facility)?,
                    ids.task(task)?,
                )?
            }
            Self::SaveRecoveryScenario {
                index,
                name,
                assumptions,
                edits,
            } => Command::SaveScenario {
                index,
                proposal: jacaplan_core::scenarios::Proposal {
                    name,
                    assumptions,
                    edits: edits
                        .into_iter()
                        .map(|edit| edit.value(ids))
                        .collect::<Result<_>>()?,
                },
            },
            Self::RemoveRecoveryScenario { index } => Command::RemoveScenario(index),
            Self::ApplyRecoveryScenario { index } => Command::ApplyScenario(index),
            Self::AddTask {
                alias,
                after,
                name,
                duration_minutes,
                duration_basis,
                predecessors,
            } => {
                let command = Command::AddLinked {
                    after: after.map(|reference| ids.task(reference)).transpose()?,
                    name,
                    duration: TaskDuration {
                        estimated: None,
                        length: WorkDuration::from_minutes(duration_minutes),
                        basis: duration_basis.map(Into::into).unwrap_or_default(),
                    },
                    predecessors: ids.predecessors(predecessors)?,
                };
                register(&mut ids.tasks, alias, session.next_task_id().0)?;
                command
            }
            Self::AddRecurringTask {
                alias,
                after,
                name,
                recurrence,
            } => {
                let command = Command::AddRecurring {
                    after: after.map(|after| ids.task(after)).transpose()?,
                    name,
                    recurrence: recurrence.rule()?,
                };
                register(&mut ids.tasks, alias, session.next_task_id().0)?;
                command
            }
            Self::EditRecurringTask {
                task,
                name,
                recurrence,
            } => {
                let id = ids.task(task)?;
                let current = plan.index(id).context("Task does not exist")?;
                Command::UpdateRecurring {
                    id,
                    name: name.unwrap_or_else(|| plan.tasks[current].name.clone()),
                    recurrence: recurrence.rule()?,
                }
            }
            Self::EditTask {
                task,
                name,
                duration_minutes,
                duration_basis,
                predecessors,
            } => {
                let id = ids.task(task)?;
                let index = plan.index(id).context("Task does not exist")?;
                let task = &plan.tasks[index];
                let timing = &session.schedule().rows[index];
                let current = if timing.scheduled {
                    timing.duration_input()
                } else {
                    plan.manual_schedule(id)
                        .and_then(ManualSchedule::task_duration)
                        .unwrap_or_else(|| task.duration_input())
                };
                let duration =
                    (duration_minutes.is_some() || duration_basis.is_some()).then(|| {
                        TaskDuration {
                            estimated: None,
                            length: duration_minutes
                                .map_or(current.length, WorkDuration::from_minutes),
                            basis: duration_basis.map_or(current.basis, Into::into),
                        }
                    });
                Command::EditLinked {
                    id,
                    name: name.unwrap_or_else(|| task.name.clone()),
                    duration,
                    predecessors: match predecessors {
                        Some(values) => ids.predecessors(values)?,
                        None => plan.dependencies(task).collect(),
                    },
                    dates: None,
                }
            }
            Self::SetNetworkLayout { layout } => Command::SetNetworkLayout((*layout).try_into()?),
            Self::RemoveTask { task } => Command::Remove(ids.task(task)?),
            Self::IndentTask { task } => Command::Indent(ids.task(task)?),
            Self::OutdentTask { task } => Command::Outdent(ids.task(task)?),
            Self::SetTaskActive { task, active } => Command::SetTaskActive {
                id: ids.task(task)?,
                active,
            },
            Self::SetTaskMode { task, mode } => Command::SetManualSchedule {
                id: ids.task(task)?,
                schedule: mode.manual_schedule(),
            },
            Self::SetTaskPlacement { task, placement } => Command::SetTaskPlacement {
                id: ids.task(task)?,
                placement: placement.value(),
            },
            Self::SetTaskConstraint { task, constraint } => {
                let id = ids.task(task)?;
                Command::SetTaskRules {
                    id,
                    constraint: constraint.map(ConstraintInput::value).transpose()?,
                    deadline: plan.deadline(id),
                }
            }
            Self::SetTaskDeadline { task, at } => {
                let id = ids.task(task)?;
                Command::SetTaskRules {
                    id,
                    constraint: plan.constraint(id),
                    deadline: at.as_deref().map(datetime).transpose()?,
                }
            }
            Self::SetProjectAnchor { anchor } => anchor.command(plan)?,
            Self::SaveCustomField {
                scope,
                kind,
                slot,
                name,
                lookup,
                restricted,
                default,
                rollup,
                indicators,
                formula,
            } => {
                let scope = scope.into();
                let kind: FieldKind = kind.into();
                let field = match slot {
                    Some(slot) => CustomFieldId::slot(scope, kind, slot)
                        .context("Unknown custom field slot")?,
                    None => plan
                        .available_custom_field(scope, kind)
                        .context("No slots are available for this custom field type")?,
                };
                let parse = |text: &str| {
                    kind.parse(text)
                        .map_err(anyhow::Error::msg)?
                        .context("Enter a nonblank custom field value")
                };
                Command::SaveCustomField {
                    field,
                    definition: Some(FieldDefinition {
                        name,
                        restricted,
                        lookup: lookup
                            .iter()
                            .map(|text| parse(text))
                            .collect::<Result<_>>()?,
                        default: default.as_deref().map(parse).transpose()?,
                        rollup: rollup.into(),
                        indicators: indicators
                            .map(|input| input.value(plan, scope, kind))
                            .transpose()?,
                        formula: formula.map(Into::into),
                    }),
                }
            }
            Self::SetCustomFieldFormula { field, formula } => {
                let field = CustomFieldId(field);
                let mut definition = plan
                    .custom_fields
                    .get(&field)
                    .context("No field with that ID exists")?
                    .definition
                    .clone();
                definition.formula = formula.map(Into::into);
                Command::SaveCustomField {
                    field,
                    definition: Some(definition),
                }
            }
            Self::SetCustomFieldIndicators { field, indicators } => {
                let field = CustomFieldId(field);
                let spec = field.spec().context("Unknown custom field slot")?;
                let mut definition = plan
                    .custom_fields
                    .get(&field)
                    .context("No field with that ID exists")?
                    .definition
                    .clone();
                definition.indicators = indicators
                    .map(|input| input.value(plan, spec.scope, spec.kind))
                    .transpose()?;
                Command::SaveCustomField {
                    field,
                    definition: Some(definition),
                }
            }
            Self::RemoveCustomField { field } => {
                let field = CustomFieldId(field);
                ensure!(
                    plan.custom_fields.contains_key(&field),
                    "Unknown custom field"
                );
                Command::SaveCustomField {
                    field,
                    definition: None,
                }
            }
            Self::SetCustomFieldValue {
                field,
                task,
                resource,
                value,
            } => {
                let field = CustomFieldId(field);
                let spec = field.spec().context("Unknown custom field")?;
                let row = match (spec.scope, task, resource) {
                    (FieldScope::Task, Some(task), None) => ids.task(task)?.0,
                    (FieldScope::Resource, None, Some(resource)) => ids.resource(resource)?.0,
                    _ => anyhow::bail!(
                        "Specify one {} for this field",
                        spec.scope.label().to_lowercase()
                    ),
                };
                let value = plan
                    .parse_custom_value(field, value.as_deref().unwrap_or_default())
                    .map_err(anyhow::Error::msg)?;
                Command::SetCustomFieldValue { field, row, value }
            }
            Self::SetTaskDate { task, edge, at } => Command::SetTaskDate {
                id: ids.task(task)?,
                finish: matches!(edge, Edge::Finish),
                at: at.as_deref().map(datetime).transpose()?,
            },
            Self::SetTaskSplits { task, splits } => Command::SetTaskSplits {
                id: ids.task(task)?,
                splits: splits
                    .into_iter()
                    .map(Split::value)
                    .collect::<Result<_>>()?,
            },
            Self::SetEarnedValueOptions {
                baseline_slot,
                default_method,
            } => Command::SetEarnedValueOptions(EarnedValueOptions {
                baseline_slot,
                default_method: default_method.into(),
            }),
            Self::SetTaskEarnedValue {
                task,
                method,
                physical_percent_complete,
            } => Command::SetTaskEarnedValue {
                id: ids.task(task)?,
                method: method.into(),
                physical_percent_complete,
            },
            Self::SetTaskProgress { task, progress } => Command::SetTaskProgress {
                id: ids.task(task)?,
                edit: progress.value()?,
            },
            Self::SetFixedCost {
                task,
                cents,
                accrual,
            } => {
                let task = task
                    .map(|task| ids.task(task))
                    .transpose()?
                    .unwrap_or(TaskId(0));
                let accrual = accrual.map_or_else(|| plan.fixed_cost(task).accrual, Into::into);
                Command::SetFixedCost {
                    task,
                    cost: FixedCost { cents, accrual },
                }
            }
            Self::SetDefaultFixedCostAccrual { accrual } => {
                Command::SetDefaultFixedCostAccrual(accrual.into())
            }
            Self::AddResource {
                alias,
                name,
                kind,
                group,
                material_label,
                max_units,
                standard_rate_cents,
                cost_per_use_cents,
            } => {
                let mut resource = Resource::new(ResourceId(0), name, kind.into());
                resource.group = group.unwrap_or_default();
                resource.material_label = material_label.unwrap_or_default();
                resource.max_units = max_units.unwrap_or(resource.max_units);
                resource.standard_rate = standard_rate_cents.unwrap_or(0);
                resource.cost_per_use = cost_per_use_cents.unwrap_or(0);
                register(&mut ids.resources, alias, plan.resources.next_id)?;
                Command::SaveResource(resource)
            }
            Self::EditResource {
                resource,
                name,
                group,
                material_label,
                max_units,
                standard_rate_cents,
                cost_per_use_cents,
            } => {
                let id = ids.resource(resource)?;
                let mut resource = plan
                    .resources
                    .pool
                    .get(&id)
                    .context("Resource does not exist")?
                    .clone();
                resource.name = name.unwrap_or(resource.name);
                resource.group = group.unwrap_or(resource.group);
                resource.material_label = material_label.unwrap_or(resource.material_label);
                resource.max_units = max_units.unwrap_or(resource.max_units);
                if let Some(rate) = standard_rate_cents {
                    resource.standard_rate = rate;
                    resource.planning.standard_rate_detail.fraction = 0;
                }
                resource.cost_per_use = cost_per_use_cents.unwrap_or(resource.cost_per_use);
                Command::SaveResource(resource)
            }
            Self::RemoveResource { resource } => Command::RemoveResource(ids.resource(resource)?),
            Self::SetAssignment {
                task,
                resource,
                amount,
            } => {
                let id = ids.task(task)?;
                let resource = ids.resource(resource)?;
                ensure!(
                    plan.resources.pool.contains_key(&resource),
                    "Resource does not exist"
                );
                let mut settings = plan.assignment_settings(id);
                match amount {
                    Some(amount) => {
                        settings.assignments.insert(resource, amount.into());
                    }
                    None => {
                        settings.assignments.remove(&resource);
                        settings.planning.assignments.remove(&resource);
                    }
                }
                Command::SetTaskResources { id, settings }
            }
            Self::SetManualActualCosts { enabled } => Command::SetManualActualCosts(enabled),
            Self::MoveTeamAssignment {
                task,
                from,
                to,
                start,
                prevent_overallocations,
            } => Command::MoveTeamAssignment {
                task: ids.task(task)?,
                from: from.map(|reference| ids.resource(reference)).transpose()?,
                to: to.map(|reference| ids.resource(reference)).transpose()?,
                start: start.as_deref().map(datetime).transpose()?,
                prevent_overallocations,
            },
            Self::SetAssignmentPeriodWork {
                task,
                resource,
                date,
                days,
                work_minutes,
            } => Command::SetAssignmentPeriodWork {
                task: ids.task(task)?,
                resource: resource
                    .map(|reference| ids.resource(reference))
                    .transpose()?,
                date: date
                    .parse()
                    .context("Expected a period date in YYYY-MM-DD")?,
                days: days.unwrap_or(1),
                work: WorkDuration::from_minutes(work_minutes),
            },
            Self::SetAssignmentContour {
                task,
                resource,
                contour,
            } => Command::SetAssignmentContour {
                task: ids.task(task)?,
                resource: ids.resource(resource)?,
                contour: contour.into(),
            },
            Self::SetAssignmentActualCosts {
                task,
                resource,
                costs,
            } => Command::SetAssignmentActualCosts {
                task: ids.task(task)?,
                resource: ids.resource(resource)?,
                costs: costs
                    .map(ActualCostInput::value)
                    .transpose()?
                    .filter(|costs| *costs != Default::default()),
            },
            Self::SetCompletedAssignmentActualCost {
                task,
                resource,
                cost,
            } => Command::SetCompletedAssignmentActualCost {
                task: ids.task(task)?,
                resource: ids.resource(resource)?,
                edit: jacaplan_core::CompletedActualCostEdit::Replace(
                    cost.map(CompletedActualCostInput::value).transpose()?,
                ),
            },
            Self::SetAssignmentActual {
                task,
                resource,
                date,
                regular_minutes,
                overtime_minutes,
            } => {
                let id = ids.task(task)?;
                let resource = ids.resource(resource)?;
                let mut settings = plan
                    .resources
                    .tasks
                    .get(&id)
                    .cloned()
                    .context("Task has no assignments")?;
                ensure!(
                    settings.assignments.contains_key(&resource),
                    "Resource is not assigned to this task"
                );
                let actual = &mut settings
                    .planning
                    .assignments
                    .entry(resource)
                    .or_default()
                    .actual;
                let date: NaiveDate = date.parse().context("Use YYYY-MM-DD")?;
                if regular_minutes == 0 && overtime_minutes == 0 {
                    actual.remove(&date);
                } else {
                    actual.insert(
                        date,
                        ActualWork {
                            regular: WorkDuration::from_minutes(regular_minutes),
                            overtime: WorkDuration::from_minutes(overtime_minutes),
                        },
                    );
                }
                Command::SetTaskResources { id, settings }
            }
            Self::SetAssignmentLevelingDelay {
                task,
                resource,
                minutes,
            } => {
                let id = ids.task(task)?;
                let resource = ids.resource(resource)?;
                let mut settings = plan
                    .resources
                    .tasks
                    .get(&id)
                    .cloned()
                    .context("Task has no assignments")?;
                ensure!(
                    matches!(
                        settings.assignments.get(&resource),
                        Some(AssignmentAmount::WorkUnits(_))
                    ),
                    "Leveling delay requires a work assignment on this task"
                );
                settings
                    .planning
                    .assignments
                    .entry(resource)
                    .or_default()
                    .leveling_delay_minutes = minutes;
                Command::SetTaskResources { id, settings }
            }
            Self::SetAssignmentTiming {
                task,
                resource,
                start_delay_minutes,
                splits,
            } => {
                let id = ids.task(task)?;
                let resource = ids.resource(resource)?;
                let mut settings = plan
                    .resources
                    .tasks
                    .get(&id)
                    .cloned()
                    .context("Task has no assignments")?;
                ensure!(
                    matches!(
                        settings.assignments.get(&resource),
                        Some(AssignmentAmount::WorkUnits(_))
                    ),
                    "Assignment timing requires a work assignment on this task"
                );
                let detail = settings.planning.assignments.entry(resource).or_default();
                if let Some(delay) = start_delay_minutes {
                    detail.start_delay_minutes = delay;
                }
                if let Some(splits) = splits {
                    detail.splits = splits
                        .into_iter()
                        .map(Split::value)
                        .collect::<Result<_>>()?;
                }
                Command::SetTaskResources { id, settings }
            }
            Self::ApplyLeveling {
                scope,
                within_slack,
                split,
                independent,
            } => Command::ApplyLeveling(LevelOptions {
                scope: match scope.unwrap_or(LevelSelection::All) {
                    LevelSelection::All => LevelScope::All,
                    LevelSelection::Resources { resources } => LevelScope::Resources(
                        resources
                            .into_iter()
                            .map(|id| ids.resource(id))
                            .collect::<Result<_>>()?,
                    ),
                    LevelSelection::Tasks { tasks } => LevelScope::Tasks(
                        tasks
                            .into_iter()
                            .map(|id| ids.task(id))
                            .collect::<Result<_>>()?,
                    ),
                },
                within_slack,
                split,
                independent,
                ..LevelOptions::default()
            }),
            Self::ClearLeveling => Command::LevelResources(false),
            Self::CaptureBaseline {
                slot,
                saved_on,
                tasks,
                rollup_to_all_summaries,
                rollup_from_subtasks,
            } => {
                let saved_on = saved_on
                    .parse()
                    .context("Use YYYY-MM-DD for the baseline date")?;
                if let Some(tasks) = tasks {
                    Command::CaptureTaskBaselines {
                        slot,
                        saved_on,
                        tasks: tasks
                            .into_iter()
                            .map(|task| ids.task(task))
                            .collect::<Result<_>>()?,
                        rollup: BaselineRollup {
                            to_all_summaries: rollup_to_all_summaries,
                            from_subtasks: rollup_from_subtasks,
                        },
                    }
                } else {
                    ensure!(
                        !rollup_to_all_summaries && !rollup_from_subtasks,
                        "Rollup options require a task selection"
                    );
                    Command::CaptureBaselineSlot { slot, saved_on }
                }
            }
            Self::ClearBaseline { slot, tasks } => match tasks {
                Some(tasks) => Command::ClearTaskBaselines {
                    slot,
                    tasks: tasks
                        .into_iter()
                        .map(|task| ids.task(task))
                        .collect::<Result<_>>()?,
                },
                None => Command::ClearBaselineSlot(slot),
            },
            Self::SaveInterimPlan {
                slot,
                saved_on,
                source,
                tasks,
                rollup_to_all_summaries,
                rollup_from_subtasks,
            } => {
                use jacaplan_core::InterimSource;
                ensure!(
                    tasks.is_some() || !rollup_to_all_summaries && !rollup_from_subtasks,
                    "Rollup options require a task selection"
                );
                Command::SaveInterimPlan {
                    slot,
                    saved_on: saved_on
                        .parse()
                        .context("Use YYYY-MM-DD for the interim plan date")?,
                    source: match source.unwrap_or_default() {
                        InterimDateSource::Current => InterimSource::Current,
                        InterimDateSource::Baseline { slot } => InterimSource::Baseline(slot),
                        InterimDateSource::Interim { slot } => InterimSource::Interim(slot),
                    },
                    tasks: tasks
                        .map(|tasks| {
                            tasks
                                .into_iter()
                                .map(|task| ids.task(task))
                                .collect::<Result<_>>()
                        })
                        .transpose()?,
                    rollup: BaselineRollup {
                        to_all_summaries: rollup_to_all_summaries,
                        from_subtasks: rollup_from_subtasks,
                    },
                }
            }
            Self::ClearInterimPlan { slot, tasks } => Command::ClearInterimPlan {
                slot,
                tasks: tasks
                    .map(|tasks| {
                        tasks
                            .into_iter()
                            .map(|task| ids.task(task))
                            .collect::<Result<_>>()
                    })
                    .transpose()?,
            },
            Self::SetStatusDate {
                date,
                reschedule,
                reschedule_after_status_date,
            } => Command::SetStatus {
                date: date
                    .map(|value| value.parse().context("Use YYYY-MM-DD"))
                    .transpose()?,
                reschedule: if reschedule_after_status_date {
                    StatusReschedule::AfterStatusDate
                } else if reschedule {
                    StatusReschedule::FromStatusDate
                } else {
                    StatusReschedule::KeepSchedule
                },
            },
        })
    }
}

#[cfg(test)]
mod staging_tests {
    use super::*;
    use serde_json::json;

    fn edit(id: u32, name: &str) -> Result<Operation> {
        Ok(serde_json::from_value(
            json!({"op":"edit_task", "task":id, "name":name}),
        )?)
    }

    #[test]
    fn renames_preserve_authorization_order_and_undo() {
        let mut session = jacaplan_formats::parse_native_session(include_bytes!(
            "../../../examples/parallel-tracks.jplan"
        ))
        .unwrap();
        let before = session.plan().clone();
        let edits = || {
            [
                edit(2, "Renamed"),
                edit(3, "Also renamed"),
                edit(2, "Last"),
                Ok(serde_json::from_value(
                    json!({"op":"edit_task","task":3,"duration_minutes":960}),
                )
                .unwrap()),
            ]
        };
        let mut sequential = session.draft();
        for op in edits() {
            sequential = stage(sequential, [op], |_| Ok(())).unwrap().0;
        }
        let seen = std::cell::RefCell::new(Vec::new());
        let draft = stage(session.draft(), edits(), |cmd| {
            let Command::EditLinked { id, .. } = cmd else {
                panic!("authorize each edit separately")
            };
            seen.borrow_mut().push(id.0);
            Ok(())
        })
        .unwrap()
        .0;
        assert_eq!(seen.into_inner(), [2, 3, 2, 3]);
        assert_eq!(draft.session().plan(), sequential.session().plan());
        assert_eq!(
            draft.session().schedule().rows,
            sequential.session().schedule().rows
        );
        assert_eq!(session.commit_draft(draft), Some(true));
        session.execute(Command::Undo).unwrap();
        assert_eq!(session.plan(), &before);
        session.execute(Command::Redo).unwrap();
        assert_eq!(session.plan(), sequential.session().plan());
        for invalid in [edit(3, ""), edit(999, "Missing"), edit(3, "Denied")] {
            let error = stage(session.draft(), [edit(2, "First"), invalid], |cmd| {
                ensure!(
                    !matches!(cmd,Command::EditLinked{name,..} if name=="Denied"),
                    "Forbidden"
                );
                Ok(())
            })
            .err()
            .unwrap();
            assert!(format!("{error:#}").contains("Operation 2"));
            assert_eq!(session.plan(), sequential.session().plan());
        }
    }
}
