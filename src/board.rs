use crate::{
    App, Column,
    backlog_view::BlockAction,
    baseline_dialog::displayed_baselines,
    baseline_variance, edit_manual_cell, gantt_fields, gantt_predecessor_text, interim_variance,
    manual_cell_text, menu,
    table::{self, Grid, paint_label},
    table_keys::{self, GridRange, Position, TableKey},
    theme::Palette,
};
use chrono::{Datelike, Days, Duration, Months, NaiveDate, NaiveDateTime, Timelike, Weekday};
use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Id, Key, Modifiers, Painter, Rect, Response, Sense,
    Shape, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2,
};
use jacaplan_core::{BarLabel, BarPattern, BarStyle, Categories, CategoryId};
use jacaplan_core::{
    Command, CustomColumn, FieldScope, GANTT_COLUMNS, GanttColumns, GanttField, GanttView,
    MINUTES_PER_CALENDAR_DAY, PathLink, Plan, Schedule, SchedulePoint, TaskColumn, TaskId,
    TaskMode, TaskPath, TaskPathOptions, TaskPaths, TaskProgressEdit, TaskSplit, Timing,
    baseline_name, interim_name,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs, io,
    path::PathBuf,
    sync::{Arc, LazyLock},
};

const ROW: f32 = 38.0;
const BASELINE_Y: f32 = 12.0;
const BASELINE_SPACING: f32 = 8.0;
const HEADER: f32 = table::SHEET_HEADER;
const DIVIDER: f32 = 12.0;
const MIN_CHART_WIDTH: f32 = 150.0;
const MIN_GANTT_SCALE: f32 = 0.2;
const MAX_GANTT_SCALE: f32 = 1440.0;
const NEW_TASK_INPUTS: [(usize, Column, &str); 3] = [
    (1, Column::Name, "New task name"),
    (2, Column::Duration, "1d"),
    (5, Column::Predecessors, "IDs"),
];

pub(super) const COLUMN_LABELS: [&str; GANTT_COLUMNS] = [
    "ID",
    "Task name",
    "Duration",
    "Start",
    "Finish",
    "Predecessors",
    "Resources",
    "% Complete",
    "Total Slack",
    "Cost",
];
const MIN_COLUMN_WIDTHS: [f32; GANTT_COLUMNS] =
    [32.0, 96.0, 80.0, 50.0, 50.0, 68.0, 88.0, 75.0, 47.0, 72.0];

const TABLES: &[(&str, &[usize], &[GanttField])] = &[
    ("Entry", &[0, 1, 2, 3, 4, 5, 6], &[GanttField::Mode]),
    (
        "WBS",
        &[0, 1],
        &[GanttField::OutlineNumber, GanttField::WbsCode],
    ),
    (
        "Schedule",
        &[0, 1, 2, 3, 4, 5, 8],
        &[
            GanttField::EarlyStart,
            GanttField::EarlyFinish,
            GanttField::LateStart,
            GanttField::LateFinish,
            GanttField::FreeSlack,
            GanttField::StartVariance,
            GanttField::FinishVariance,
            GanttField::DurationVariance,
            GanttField::WorkVariance,
            GanttField::CostVariance,
            GanttField::OutlineNumber,
            GanttField::WbsCode,
            GanttField::Successors,
            GanttField::Mode,
            GanttField::Active,
            GanttField::ConstraintType,
            GanttField::ConstraintDate,
            GanttField::Deadline,
            GanttField::Priority,
            GanttField::Calendar,
        ],
    ),
    (
        "Work",
        &[0, 1, 2, 3, 4, 6],
        &[
            GanttField::Work,
            GanttField::ActualWork,
            GanttField::RemainingWork,
            GanttField::TaskType,
            GanttField::EffortDriven,
            GanttField::IgnoreResourceCalendar,
        ],
    ),
    (
        "Tracking",
        &[0, 1, 2, 3, 4, 7],
        &[
            GanttField::ActualStart,
            GanttField::ActualFinish,
            GanttField::ActualDuration,
            GanttField::RemainingDuration,
            GanttField::PhysicalProgress,
            GanttField::EarnedValueMethod,
            GanttField::BaselineStart,
            GanttField::BaselineFinish,
            GanttField::BaselineDuration,
        ],
    ),
    (
        "Cost",
        &[0, 1, 2, 3, 4, 9],
        &[
            GanttField::FixedCost,
            GanttField::FixedCostAccrual,
            GanttField::ActualCost,
            GanttField::RemainingCost,
            GanttField::BaselineCost,
        ],
    ),
    (
        "Schedule risk inputs",
        &[0, 1, 2],
        &[
            GanttField::RiskClass,
            GanttField::RiskP50,
            GanttField::RiskP80,
            GanttField::RiskP90,
            GanttField::RiskCriticality,
        ],
    ),
];

fn default_column_presets() -> BTreeMap<String, GanttColumns> {
    TABLES
        .iter()
        .map(|&(name, columns, fields)| {
            let preset = GanttColumns {
                columns: std::array::from_fn(|index| columns.contains(&index)),
                column_order: Vec::new(),
                custom_columns: Vec::new(),
                task_columns: fields.iter().copied().map(gantt_fields::column).collect(),
            };
            (name.to_owned(), preset)
        })
        .collect()
}

pub(super) fn column_presets(plan: &Plan) -> &BTreeMap<String, GanttColumns> {
    static DEFAULTS: LazyLock<BTreeMap<String, GanttColumns>> =
        LazyLock::new(default_column_presets);
    plan.gantt_column_presets.as_ref().unwrap_or(&DEFAULTS)
}

pub(super) fn apply_column_preset(view: &mut GanttView, preset: GanttColumns) {
    view.columns = preset.columns;
    view.column_order = preset.column_order;
    view.custom_columns = preset.custom_columns;
    view.task_columns = preset.task_columns;
}

fn column_choices(
    ui: &mut Ui,
    plan: &Plan,
    columns: &mut [bool; GANTT_COLUMNS],
    task_columns: &mut Vec<TaskColumn>,
    custom_columns: &mut Vec<CustomColumn>,
    include_categories: bool,
) {
    for (index, label) in COLUMN_LABELS.iter().enumerate() {
        if index != 1 {
            menu::check(ui, &mut columns[index], label);
        }
    }
    for &(group, fields) in gantt_fields::GROUPS {
        if !include_categories && fields == [GanttField::Categories] {
            continue;
        }
        ui.collapsing(group, |ui| {
            for &field in fields {
                let mut visible = task_columns.iter().any(|column| column.field == field);
                if menu::check(ui, &mut visible, gantt_fields::label(field)).changed() {
                    if visible {
                        task_columns.push(gantt_fields::column(field));
                    } else {
                        task_columns.retain(|column| column.field != field);
                    }
                }
            }
        });
    }
    for (field, definition) in plan.custom_fields_for(FieldScope::Task) {
        let mut visible = custom_columns.iter().any(|column| column.field == field);
        if menu::check(ui, &mut visible, &definition.definition.name).changed() {
            if visible {
                custom_columns.push(CustomColumn::new(field));
            } else {
                custom_columns.retain(|column| column.field != field);
            }
        }
    }
}

pub(super) struct ColumnPresetDraft {
    original: Option<BTreeMap<String, GanttColumns>>,
    default_columns: GanttColumns,
    selected: Option<String>,
    name: String,
    columns: GanttColumns,
    focus_name: bool,
}

impl ColumnPresetDraft {
    fn new(plan: &Plan, view: &GanttView) -> Self {
        let columns = GanttColumns::from(view);
        Self {
            original: plan.gantt_column_presets.clone(),
            default_columns: columns.clone(),
            selected: None,
            name: String::new(),
            columns,
            focus_name: true,
        }
    }
}

#[derive(Default)]
pub(super) struct BoardLayout {
    preferred_columns: Option<[f32; GANTT_COLUMNS]>,
    table_width: Option<f32>,
    table_offset: f32,
    cursor_column: Option<usize>,
    cursor_new: bool,
    range_anchor: Option<Position>,
    cell_drag: Option<(TaskId, usize)>,
    previous_cell_click: Option<(TaskId, usize)>,
    reveal_cell: bool,
    split_tool: bool,
    bar_drag: Option<BarDrag>,
    context_pause: Option<(TaskId, NaiveDateTime)>,
    pub(super) view: GanttView,
    pub(super) collapsed: BTreeSet<TaskId>,
    pub(super) collapsed_groups: BTreeSet<crate::sheet_view::GroupKey>,
    pub(super) date_range: Option<(NaiveDate, NaiveDate)>,
    print_viewport: Option<(NaiveDate, NaiveDate)>,
    collapse: Collapse,
    working_axis: Option<Arc<WorkingAxis>>,
    pub(super) preset_name: String,
}

#[derive(Deserialize, Serialize)]
#[serde(default)]
struct SavedGanttLayout {
    collapse: Collapse,
    columns: [bool; GANTT_COLUMNS],
    column_order: Vec<jacaplan_core::GanttColumnKey>,
    task_columns: Vec<TaskColumn>,
    custom_columns: Vec<SavedCustomColumn>,
}

impl Default for SavedGanttLayout {
    fn default() -> Self {
        Self {
            collapse: Collapse::default(),
            columns: GanttView::default().columns,
            column_order: Vec::new(),
            task_columns: Vec::new(),
            custom_columns: Vec::new(),
        }
    }
}

#[derive(Deserialize, Serialize)]
struct SavedCustomColumn {
    column: CustomColumn,
    name: String,
}

impl SavedCustomColumn {
    fn matches(&self, plan: &Plan) -> bool {
        plan.custom_fields
            .get(&self.column.field)
            .is_some_and(|field| field.definition.name == self.name)
    }
}

pub(super) struct GanttPreferences {
    file: PathBuf,
    saved: SavedGanttLayout,
}

impl GanttPreferences {
    pub(super) fn load(file: PathBuf) -> Self {
        let saved = fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self { file, saved }
    }

    pub(super) fn apply(&self, layout: &mut BoardLayout, plan: &Plan) {
        layout.collapse = self.saved.collapse;
        layout.view.columns = self.saved.columns;
        layout
            .view
            .column_order
            .clone_from(&self.saved.column_order);
        layout
            .view
            .task_columns
            .clone_from(&self.saved.task_columns);
        layout.view.custom_columns = self
            .saved
            .custom_columns
            .iter()
            .filter(|column| column.matches(plan))
            .map(|column| column.column)
            .collect();
        layout.refresh_view();
    }

    pub(super) fn update(&mut self, layout: &BoardLayout, plan: &Plan) -> io::Result<()> {
        let view = &layout.view;
        let custom_changed = self
            .saved
            .custom_columns
            .iter()
            .filter(|column| column.matches(plan))
            .map(|column| column.column)
            .ne(view.custom_columns.iter().copied());
        if !custom_changed
            && self.saved.collapse == layout.collapse
            && self.saved.columns == view.columns
            && self.saved.column_order == view.column_order
            && self.saved.task_columns == view.task_columns
        {
            return Ok(());
        }

        self.saved.collapse = layout.collapse;
        self.saved.columns = view.columns;
        self.saved.column_order.clone_from(&view.column_order);
        self.saved.task_columns.clone_from(&view.task_columns);
        if custom_changed {
            self.saved
                .custom_columns
                .retain(|column| !column.matches(plan));
            self.saved
                .custom_columns
                .extend(view.custom_columns.iter().filter_map(|&column| {
                    let field = plan.custom_fields.get(&column.field)?;
                    Some(SavedCustomColumn {
                        column,
                        name: field.definition.name.clone(),
                    })
                }));
        }
        if let Some(parent) = self.file.parent() {
            fs::create_dir_all(parent)?;
        }
        let bytes = serde_json::to_vec_pretty(&self.saved).map_err(io::Error::other)?;
        jacaplan_formats::atomic::private(&self.file, &bytes)
    }
}

impl BoardLayout {
    pub(super) fn reset_scroll(&mut self) {
        self.table_offset = 0.0;
        self.cursor_column = None;
        self.cursor_new = false;
        self.range_anchor = None;
        self.reveal_cell = false;
        self.cell_drag = None;
        self.previous_cell_click = None;
        self.cancel_chart_gesture();
        self.context_pause = None;
    }

    pub(super) fn reset_view(&mut self) {
        self.reset_scroll();
        self.preferred_columns = None;
        self.view = GanttView::default();
        self.collapsed.clear();
        self.collapsed_groups.clear();
        self.date_range = None;
        self.print_viewport = None;
        self.working_axis = None;
        self.preset_name.clear();
    }

    pub(super) fn change_view(&mut self, view: GanttView) {
        self.preferred_columns = view.widths.map(|widths| widths.map(f32::from));
        self.view = view;
        self.collapsed_groups.clear();
        self.date_range = None;
        self.refresh_view();
    }

    pub(super) fn snapshot(&self) -> GanttView {
        let mut view = self.view.clone();
        view.widths = self
            .preferred_columns
            .map(|widths| widths.map(|width| width.round() as u16));
        view
    }

    pub(super) fn refresh_view(&mut self) {
        self.view
            .task_columns
            .retain(|column| column.field != GanttField::RiskRange);
        self.range_anchor = None;
        if !self.view.includes_column(self.column()) {
            self.cursor_column = Some(1);
        }
        self.reveal_cell = true;
    }

    pub(super) fn split_tool(&self) -> bool {
        self.split_tool
    }

    pub(super) fn toggle_split_tool(&mut self) {
        self.split_tool = !self.split_tool;
        self.bar_drag = None;
    }

    pub(super) fn dragging_task(&self) -> Option<TaskId> {
        self.bar_drag.map(|drag| drag.task)
    }

    pub(super) fn cancel_chart_gesture(&mut self) -> bool {
        let active = self.split_tool || self.bar_drag.is_some();
        self.split_tool = false;
        self.bar_drag = None;
        active
    }

    pub(super) fn select_task(&mut self) {
        self.cursor_new = false;
        self.range_anchor = None;
    }

    pub(super) fn has_selected_cell(&self) -> bool {
        !self.cursor_new && self.cursor_column.is_some()
    }

    pub(super) fn column(&self) -> usize {
        self.cursor_column.unwrap_or(1)
    }

    pub(super) fn presence_column(&self) -> Option<jacaplan_core::server_api::PresenceTaskColumn> {
        column_field(&self.view, self.column()).map(crate::workspace::presence_column)
    }

    pub(super) fn select_editor(&mut self, column: Column, new_row: bool) {
        self.cursor_column = Some(grid_column(&self.view, column));
        self.cursor_new = new_row;
        self.reveal_cell = true;
    }

    fn resize(
        &mut self,
        ui: &Ui,
        header: Rect,
        body: Rect,
        plan: &Plan,
    ) -> (Grid, Vec<Response>, Response, Response) {
        let grid_left = header.left() + table::reorder::OUTLINE_WIDTH;
        let available = header.right() - grid_left;
        let max_table = (available - DIVIDER - MIN_CHART_WIDTH).max(0.0);
        let min_table = 145.0_f32.min(max_table);
        let defaults = {
            let name = (available * 0.43 - 332.0).clamp(137.0, 268.0);
            [43.0, name, 100.0, 68.0, 68.0, 84.0, 130.0, 88.0, 64.0, 91.0]
        };
        let bases: Vec<_> = self
            .preferred_columns
            .unwrap_or(defaults)
            .into_iter()
            .chain(
                self.view
                    .custom_columns
                    .iter()
                    .map(|column| f32::from(column.width)),
            )
            .chain(
                self.view
                    .task_columns
                    .iter()
                    .map(|column| f32::from(column.width)),
            )
            .collect();
        let minimums: Vec<_> = (0..self.view.column_count())
            .map(|i| {
                if self.view.includes_column(i) {
                    MIN_COLUMN_WIDTHS.get(i).copied().unwrap_or(64.0)
                } else {
                    0.0
                }
            })
            .collect();
        let preferred: Vec<_> = (0..minimums.len())
            .map(|i| {
                if self.view.includes_column(i) {
                    bases[i].max(minimums[i])
                } else {
                    0.0
                }
            })
            .collect();
        let preferred_width: f32 = preferred.iter().sum();
        let focused_risk_table = self.view.columns[3..].iter().all(|&visible| !visible)
            && self
                .view
                .task_columns
                .iter()
                .any(|column| column.field.is_risk_field());
        let default_width = if focused_risk_table {
            preferred_width
        } else {
            preferred[..6].iter().sum()
        };
        let width = self
            .table_width
            .unwrap_or(default_width)
            .clamp(min_table, max_table);
        let mut columns = fit_columns(preferred, &minimums, width.max(preferred_width));
        let offset = self
            .table_offset
            .clamp(0.0, (columns.iter().sum::<f32>() - width).max(0.0));
        let order = self.view.ordered_columns();
        let grid = Grid::ordered(grid_left, width, &columns, offset, order.clone());
        let header_response = ui.interact(
            grid.clip(header),
            Id::new("gantt-column-headers"),
            Sense::click_and_drag(),
        );
        let mut resized_width = width;
        let handles: Vec<_> = (0..grid.column_count())
            .filter(|&column| grid.shows(column))
            .map(|column| {
                let right = grid.cell(header, column).right();
                let mut response = table::column_resize_handle(
                    ui,
                    grid.clip(header),
                    right,
                    Id::new(("gantt-column-resize", column)),
                );
                let old = columns[column];
                columns[column] =
                    (old + table::resize_delta(&response)).clamp(minimums[column], 1200.0);
                if columns[column] != old {
                    response.mark_changed();
                    self.preferred_columns = Some(std::array::from_fn(|i| {
                        if minimums[i] > 0.0 {
                            columns[i]
                        } else {
                            bases[i]
                        }
                    }));
                    for (custom, width) in self
                        .view
                        .custom_columns
                        .iter_mut()
                        .zip(&columns[GANTT_COLUMNS..])
                    {
                        custom.width = width.round().clamp(64.0, 1200.0) as u16;
                    }
                    let first = self.view.first_task_column();
                    for (field, width) in self.view.task_columns.iter_mut().zip(&columns[first..]) {
                        field.width = width.round().clamp(64.0, 1200.0) as u16;
                    }
                    if offset == 0.0 && grid.max_offset() <= 0.1 {
                        resized_width = (width + columns[column] - old).clamp(min_table, max_table);
                        self.table_width = Some(resized_width);
                    }
                }
                response.widget_info(|| {
                    WidgetInfo::slider(
                        true,
                        columns[column].round() as f64,
                        format!("{} column width", column_name(plan, &self.view, column)),
                    )
                });
                response.on_hover_text(format!(
                    "Resize {} · drag or press ← / →",
                    column_name(plan, &self.view, column)
                ))
            })
            .collect();

        let mut split = table::resize_handle(
            ui,
            Rect::from_min_max(
                pos2(grid.edge(), header.top()),
                pos2(grid.edge() + DIVIDER, body.bottom()),
            ),
            Id::new("gantt-divider"),
        );
        let new_width = (resized_width + table::resize_delta(&split)).clamp(min_table, max_table);
        if new_width != resized_width {
            split.mark_changed();
            self.table_width = Some(new_width);
            let target = new_width.max(columns.iter().sum());
            columns = fit_columns(columns, &minimums, target);
        }
        self.table_offset = self
            .table_offset
            .clamp(0.0, (columns.iter().sum::<f32>() - new_width).max(0.0));
        let grid = Grid::ordered(grid_left, new_width, &columns, self.table_offset, order);
        split.widget_info(|| {
            WidgetInfo::slider(
                true,
                (grid.edge() - header.left()).round() as f64,
                "Gantt divider",
            )
        });
        if split.changed() || handles.iter().any(Response::changed) {
            ui.ctx().request_repaint();
        }
        (
            grid,
            handles,
            split.on_hover_text("Resize the task grid and Gantt chart · drag or press ← / →"),
            header_response,
        )
    }
}

fn fit_columns(mut widths: Vec<f32>, minimums: &[f32], target: f32) -> Vec<f32> {
    // Apportion available width according to each column's preferred space above its minimum.
    let extra = (target - minimums.iter().sum::<f32>()).max(0.0);
    let flexible: f32 = widths
        .iter()
        .zip(minimums)
        .map(|(width, min)| (width - min).max(0.0))
        .sum();
    if flexible <= f32::EPSILON {
        widths.copy_from_slice(minimums);
        widths[1] += extra;
    } else {
        for (width, min) in widths.iter_mut().zip(minimums) {
            *width = min + (*width - min).max(0.0) * extra / flexible;
        }
    }
    widths
}

fn horizontal_wheel(ui: &Ui) -> f32 {
    ui.input_mut(|input| std::mem::take(&mut input.smooth_scroll_delta.x))
}

fn horizontal_scrollbar(
    ui: &Ui,
    area: Rect,
    offset: &mut f32,
    max: f32,
    viewport: f32,
    label: &'static str,
) -> bool {
    let palette = Palette::ui(ui);
    let track = area.shrink2(vec2(4.0, 3.0));
    if !track.is_positive() {
        return false;
    }
    let thumb_width = if max > 0.0 {
        (track.width() * viewport / (viewport + max))
            .clamp(12.0_f32.min(track.width()), track.width())
    } else {
        track.width()
    };
    let travel = track.width() - thumb_width;
    let old = *offset;
    let thumb = |offset| {
        let position = if max > 0.0 {
            offset / max * travel
        } else {
            0.0
        };
        Rect::from_min_size(
            track.min + vec2(position, 0.0),
            vec2(thumb_width, track.height()),
        )
    };
    let response = ui.interact(area, Id::new(label), Sense::click_and_drag());
    if max > 0.0 && travel > 0.0 {
        if (response.clicked() || response.drag_started())
            && let Some(pointer) = response.interact_pointer_pos()
        {
            response.request_focus();
            if !thumb(*offset).contains(pointer) {
                *offset =
                    ((pointer.x - track.left() - thumb_width * 0.5) / travel * max).clamp(0.0, max);
            }
        }
        if response.dragged() {
            *offset = (*offset + ui.input(|input| input.pointer.delta().x) * max / travel)
                .clamp(0.0, max);
        }
        if response.has_focus() && !response.dragged() {
            *offset = (*offset + table::resize_delta(&response)).clamp(0.0, max);
        }
    }
    ui.painter().rect_filled(track, 3, palette.stripe);
    if max > 0.0 {
        ui.painter().rect_filled(
            thumb(*offset),
            3,
            if response.hovered() || response.dragged() {
                palette.accent
            } else {
                palette.muted
            },
        );
    }
    response.widget_info(|| WidgetInfo::slider(max > 0.0, f64::from(*offset), label));
    response.on_hover_text(label);
    if *offset != old {
        ui.ctx().request_repaint();
    }
    *offset != old
}

struct Timeline<'a> {
    left: f32,
    right: f32,
    scale: f32,
    offset: f32,
    start: NaiveDate,
    working_axis: Option<&'a WorkingAxis>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
struct Collapse {
    days: bool,
    hours: bool,
}

impl Collapse {
    fn shifts(self, plan: &Plan, date: NaiveDate) -> Vec<jacaplan_core::Shift> {
        let whole_day = [jacaplan_core::Shift {
            start: 0,
            finish: MINUTES_PER_CALENDAR_DAY as u16,
        }];
        if self.hours {
            plan.project_shifts(date)
        } else if self.days && !plan.project_is_working(date) {
            Vec::new()
        } else {
            whole_day.to_vec()
        }
    }
}

#[derive(Debug)]
struct WorkingShift {
    start: i64,
    end: i64,
    elapsed: i64,
}

impl WorkingShift {
    fn elapsed_end(&self) -> i64 {
        self.elapsed + self.end - self.start
    }
}

#[derive(Debug)]
struct WorkingAxis {
    start: NaiveDate,
    end: NaiveDate,
    finish: NaiveDate,
    viewport_days: u32,
    calendar: jacaplan_core::Calendar,
    base: Option<jacaplan_core::WorkingCalendar>,
    shifts: Vec<WorkingShift>,
    collapse: Collapse,
}

impl WorkingAxis {
    fn base(plan: &Plan) -> Option<&jacaplan_core::WorkingCalendar> {
        plan.resources
            .project_calendar
            .as_ref()
            .and_then(|name| plan.resources.calendars.get(name))
    }

    fn new(
        plan: &Plan,
        start: NaiveDate,
        finish: NaiveDate,
        viewport_days: u32,
        collapse: Collapse,
    ) -> Self {
        let mut shifts = Vec::new();
        let mut elapsed = 0;
        let day = MINUTES_PER_CALENDAR_DAY as i64;
        let mut end = start;
        let mut required = i64::from(viewport_days) * day;
        // Leave room after the last task in displayed time, even across closures.
        // Bound the search for padding when a calendar has very little future work.
        let padding_limit = Days::new(366 + u64::from(viewport_days) * 7);
        let limit = finish
            .checked_add_days(padding_limit)
            .unwrap_or(NaiveDate::MAX);
        for date in start
            .iter_days()
            .take_while(|&date| date <= limit && date.year() <= 9999)
        {
            if date > finish && elapsed >= required {
                break;
            }
            let midnight = (date - start).num_days() * day;
            for shift in collapse.shifts(plan, date) {
                let from = midnight + i64::from(shift.start);
                let to = midnight + i64::from(shift.finish);
                shifts.push(WorkingShift {
                    start: from,
                    end: to,
                    elapsed,
                });
                elapsed += to - from;
            }
            end = date.succ_opt().unwrap_or(date);
            if date == finish {
                required = required.max(elapsed + 5 * day);
            }
        }
        Self {
            start,
            end,
            finish,
            viewport_days,
            calendar: plan.calendar.clone(),
            base: Self::base(plan).cloned(),
            shifts,
            collapse,
        }
    }

    fn matches(
        &self,
        plan: &Plan,
        start: NaiveDate,
        finish: NaiveDate,
        viewport_days: u32,
        collapse: Collapse,
    ) -> bool {
        self.collapse == collapse
            && self.start == start
            && self.finish == finish
            && self.viewport_days == viewport_days
            && self.calendar == plan.calendar
            && self.base.as_ref() == Self::base(plan)
    }

    fn edge_is_hidden(&self, at: SchedulePoint, finish: bool) -> bool {
        let minute = (at.date - self.start).num_days() * MINUTES_PER_CALENDAR_DAY as i64
            + i64::from(at.time.num_seconds_from_midnight() / 60);
        let index = self
            .shifts
            .partition_point(|shift| shift.end < minute || !finish && shift.end == minute);
        self.shifts
            .get(index)
            .is_none_or(|shift| minute < shift.start || finish && minute == shift.start)
    }

    fn project(&self, minute: f64) -> f64 {
        let index = self
            .shifts
            .partition_point(|shift| shift.end as f64 <= minute);
        self.shifts.get(index).map_or_else(
            || {
                self.shifts
                    .last()
                    .map_or(0.0, |shift| shift.elapsed_end() as f64)
            },
            |shift| shift.elapsed as f64 + (minute - shift.start as f64).max(0.0),
        )
    }

    fn unproject(&self, minute: f64) -> f64 {
        let index = self
            .shifts
            .partition_point(|shift| shift.elapsed_end() as f64 <= minute);
        self.shifts.get(index).map_or_else(
            || self.shifts.last().map_or(0.0, |shift| shift.end as f64),
            |shift| shift.start as f64 + (minute - shift.elapsed as f64).max(0.0),
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CalendarPeriod {
    Day,
    Week,
    Month,
    Quarter,
    Year,
}

impl CalendarPeriod {
    fn start(self, day: NaiveDate) -> NaiveDate {
        match self {
            Self::Day => day,
            Self::Week => day
                .checked_sub_days(Days::new(day.weekday().num_days_from_monday().into()))
                .unwrap_or(day),
            Self::Month | Self::Quarter | Self::Year => {
                let month = match self {
                    Self::Month => day.month(),
                    Self::Quarter => day.month0() / 3 * 3 + 1,
                    _ => 1,
                };
                NaiveDate::from_ymd_opt(day.year(), month, 1).unwrap_or(day)
            }
        }
    }

    fn next(self, start: NaiveDate) -> Option<NaiveDate> {
        match self {
            Self::Day => start.succ_opt(),
            Self::Week => start.checked_add_days(Days::new(7)),
            Self::Month => start.checked_add_months(Months::new(1)),
            Self::Quarter => start.checked_add_months(Months::new(3)),
            Self::Year => start.checked_add_months(Months::new(12)),
        }
    }
}

impl Timeline<'_> {
    fn x(&self, date: NaiveDate) -> f32 {
        self.minute_x(date, 0)
    }

    fn periods(&self, period: CalendarPeriod) -> impl Iterator<Item = (NaiveDate, NaiveDate)> + '_ {
        let mut next = self
            .start
            .checked_add_days(Days::new(
                (self.wall_minute(f64::from(self.offset)) / MINUTES_PER_CALENDAR_DAY as f64).floor()
                    as u64,
            ))
            .filter(|_| self.right > self.left)
            .map(|day| period.start(day));
        std::iter::from_fn(move || {
            let start = next.filter(|&date| {
                self.working_axis.is_none_or(|axis| date < axis.end) && self.x(date) < self.right
            })?;
            let end = period.next(start)?;
            next = Some(end);
            Some((start, end))
        })
    }

    fn timescale(&self) -> (CalendarPeriod, CalendarPeriod) {
        use CalendarPeriod::*;
        if self.scale >= 15.0 {
            (Day, Month)
        } else if self.scale >= 5.0 {
            (Week, Month)
        } else if self.scale >= 1.4 {
            (Month, Year)
        } else {
            (Quarter, Year)
        }
    }

    fn hours_per_tick(&self) -> Option<u32> {
        // Leave enough room for the full 24-hour clock label.
        Self::hour_step(self.scale)
    }

    fn hour_step(scale: f32) -> Option<u32> {
        [1, 3, 6]
            .into_iter()
            .find(|&hours| scale * hours as f32 / 24.0 >= 36.0)
    }

    fn clip(&self, rect: Rect) -> Rect {
        Rect::from_min_max(pos2(self.left, rect.top()), pos2(self.right, rect.bottom()))
    }

    fn endpoint(&self, timing: &Timing, start: bool) -> f32 {
        let point = if start { timing.start } else { timing.finish };
        self.clock_x(point)
    }

    fn clock_x(&self, point: SchedulePoint) -> f32 {
        self.time_x(point.datetime())
    }

    fn time_x(&self, datetime: NaiveDateTime) -> f32 {
        self.minute_x(
            datetime.date(),
            datetime.time().num_seconds_from_midnight() / 60,
        )
    }

    fn minute_x(&self, date: NaiveDate, minute: u32) -> f32 {
        let minute = (date - self.start).num_days() as f64 * MINUTES_PER_CALENDAR_DAY as f64
            + f64::from(minute);
        let projected = self
            .working_axis
            .map_or(minute, |axis| axis.project(minute));
        self.left
            + ((projected / MINUTES_PER_CALENDAR_DAY as f64 - f64::from(self.offset))
                * f64::from(self.scale)) as f32
    }

    fn wall_minute(&self, days: f64) -> f64 {
        let minute = days * MINUTES_PER_CALENDAR_DAY as f64;
        self.working_axis
            .map_or(minute, |axis| axis.unproject(minute))
    }

    fn time_at(&self, x: f32) -> Option<NaiveDateTime> {
        let days = f64::from((x - self.left) / self.scale) + f64::from(self.offset);
        let minutes = if self.working_axis.is_some() {
            let working_minutes = (days * MINUTES_PER_CALENDAR_DAY as f64 / 15.0).round() * 15.0;
            self.wall_minute(working_minutes / MINUTES_PER_CALENDAR_DAY as f64)
                .round()
        } else {
            (self.wall_minute(days) / 15.0).round() * 15.0
        };
        let snapped = minutes as i64;
        self.start
            .and_hms_opt(0, 0, 0)?
            .checked_add_signed(Duration::minutes(snapped))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BarMode {
    PlaceManual,
    Move,
    MoveSegment(usize),
    Resize { segment: usize, finish: bool },
    Split,
}

#[derive(Clone, Copy)]
struct BarDrag {
    task: TaskId,
    mode: BarMode,
    anchor: NaiveDateTime,
    origin_x: f32,
}

#[derive(Clone, Copy)]
enum BarChange {
    PlaceManual {
        start: NaiveDateTime,
        width: f32,
    },
    Move(NaiveDateTime),
    MoveSegment {
        index: usize,
        at: NaiveDateTime,
    },
    Resize {
        segment: Option<usize>,
        finish: bool,
        at: NaiveDateTime,
    },
    Split(TaskSplit),
}

impl BarDrag {
    fn change(
        self,
        timeline: &Timeline,
        timing: &Timing,
        x: f32,
        click: bool,
        placeholder: Option<Rect>,
    ) -> Option<BarChange> {
        if self.mode == BarMode::PlaceManual {
            let bar = placeholder?;
            let shift = x - self.origin_x;
            if click || shift.abs() < 1.0 {
                return None;
            }
            let start = timeline.time_at(bar.left() + shift)?;
            return Some(BarChange::PlaceManual {
                start,
                width: bar.width(),
            });
        }
        let target = timeline.time_at(x)?;
        let shift = target - self.anchor;
        let start = timing.start.datetime();
        if self.mode != BarMode::Split && (shift.is_zero() || (x - self.origin_x).abs() < 1.0) {
            return None;
        }
        match self.mode {
            BarMode::PlaceManual => None,
            BarMode::Move => Some(BarChange::Move(start.checked_add_signed(shift)?)),
            BarMode::MoveSegment(index) => {
                let (start, _) = timing.bar_segments().nth(index)?;
                Some(BarChange::MoveSegment {
                    index,
                    at: start.datetime().checked_add_signed(shift)?,
                })
            }
            BarMode::Resize { segment, finish } => {
                let (from, to) = timing.bar_segments().nth(segment)?;
                let at = if finish { to } else { from }
                    .datetime()
                    .checked_add_signed(shift)?;
                let valid = if finish {
                    at > from.datetime()
                } else {
                    at < to.datetime()
                };
                valid.then_some(BarChange::Resize {
                    segment: (!timing.split_gaps.is_empty()).then_some(segment),
                    finish,
                    at,
                })
            }
            BarMode::Split => {
                let pause = self.anchor.min(target);
                let resume = if click && (x - self.origin_x).abs() < 1.0 {
                    pause.checked_add_signed(Duration::hours(1))?
                } else {
                    self.anchor.max(target)
                };
                chart_split(timing, pause, resume).map(BarChange::Split)
            }
        }
    }
}

struct BarHandle {
    segment: usize,
    finish: bool,
    center: egui::Pos2,
    radius: f32,
    narrow: bool,
    collapsed: bool,
}

impl BarHandle {
    fn rect(&self, split: bool) -> Rect {
        let height = match (split, self.narrow) {
            (false, _) => 15.0,
            (true, true) => 6.0,
            (true, false) => 9.0,
        };
        Rect::from_center_size(self.center, vec2(3.0, height))
    }
}

fn bar_handles<'a>(
    timeline: &'a Timeline,
    timing: &'a Timing,
    y: f32,
) -> impl Iterator<Item = BarHandle> + 'a {
    let split = !timing.split_gaps.is_empty();
    timing
        .bar_segments()
        .enumerate()
        .flat_map(move |(segment, (from, to))| {
            let left = timeline.clock_x(from);
            let right = timeline.clock_x(to);
            let width = right - left;
            let narrow = width < 8.0;
            let spread = if split {
                0.0
            } else {
                (6.0 - width).max(0.0) * 0.5
            };
            // Stagger split grips so the two sides of a narrow gap stay individually grabbable.
            let lift = match (split, narrow) {
                (true, true) => 7.0,
                (true, false) => 5.0,
                (false, _) => 0.0,
            };
            [
                (false, pos2(left - spread, y - lift)),
                (true, pos2(right + spread, y + lift)),
            ]
            .into_iter()
            .filter_map(move |(finish, center)| {
                let collapsed = from < to
                    && timeline.working_axis.is_some_and(|axis| {
                        axis.edge_is_hidden(if finish { to } else { from }, finish)
                    });
                (collapsed || timing.can_resize_bar_edge((from, to), finish)).then_some(BarHandle {
                    segment,
                    finish,
                    center,
                    radius: (width * 0.25).clamp(2.0, 7.0),
                    narrow,
                    collapsed,
                })
            })
        })
}

fn mode_at(
    timeline: &Timeline,
    timing: &Timing,
    y: f32,
    point: egui::Pos2,
    split_tool: bool,
) -> Option<BarMode> {
    let start = timeline.endpoint(timing, true);
    let finish = timeline.endpoint(timing, false);
    if (point.y - y).abs() > 10.0 || timing.actual_finish.is_some() {
        return None;
    }
    if timing.start == timing.finish {
        return (!split_tool && timing.actual_start.is_none() && (point.x - start).abs() <= 8.0)
            .then_some(BarMode::Move);
    }
    let segment = timing.bar_segments().enumerate().find(|&(_, (from, to))| {
        point.x >= timeline.clock_x(from) && point.x <= timeline.clock_x(to)
    });
    if split_tool {
        let remaining = timing.remaining_start.map(|work| timeline.clock_x(work))?;
        return (segment.is_some() && point.x > remaining && point.x < finish)
            .then_some(BarMode::Split);
    }
    let handle = bar_handles(timeline, timing, y)
        .filter(|handle| !handle.collapsed)
        .filter(|handle| {
            let on_grip = if timing.split_gaps.is_empty() {
                (point.y - y).abs() >= 4.0
            } else {
                (point.y - handle.center.y).abs() <= 3.0
            };
            (point.x - handle.center.x).abs() <= handle.radius && (!handle.narrow || on_grip)
        })
        .min_by(|a, b| {
            point
                .distance_sq(a.center)
                .total_cmp(&point.distance_sq(b.center))
        });
    if let Some(handle) = handle {
        return Some(BarMode::Resize {
            segment: handle.segment,
            finish: handle.finish,
        });
    }
    let (index, (from, _)) = segment?;
    if timing.split_gaps.is_empty() {
        timing.actual_start.is_none().then_some(BarMode::Move)
    } else {
        timing
            .remaining_start
            .is_some_and(|remaining| from >= remaining)
            .then_some(BarMode::MoveSegment(index))
    }
}

fn collapsed_work_markers(timeline: &Timeline, timing: &Timing, y: f32) -> Vec<Rect> {
    let Some(axis) = timeline.working_axis else {
        return Vec::new();
    };
    let mut markers: Vec<_> = bar_handles(timeline, timing, y)
        .filter(|handle| handle.collapsed)
        .map(|handle| handle.rect(!timing.split_gaps.is_empty()))
        .collect();

    let wall_minute = |at: SchedulePoint| {
        (at.date - timeline.start).num_days() * MINUTES_PER_CALENDAR_DAY as i64
            + i64::from(at.time.num_seconds_from_midnight() / 60)
    };
    let working = timing.duration_basis.is_working();
    let mut work = timing
        .work_segments
        .iter()
        .copied()
        .filter(|_| working)
        .chain(timing.bar_segments().filter(|_| !working))
        .map(|(from, to)| (wall_minute(from), wall_minute(to)))
        .peekable();
    if work.peek().is_none() {
        return markers;
    }
    let endpoint_count = markers.len();
    let start = timeline.offset as f64 * MINUTES_PER_CALENDAR_DAY as f64;
    let first = axis
        .shifts
        .partition_point(|shift| (shift.elapsed_end() as f64) < start);
    for pair in axis.shifts[first..].windows(2) {
        let [before, after] = pair else {
            unreachable!()
        };
        let days = before.elapsed_end() as f64 / MINUTES_PER_CALENDAR_DAY as f64;
        let x = timeline.left
            + ((days - f64::from(timeline.offset)) * f64::from(timeline.scale)) as f32;
        if x > timeline.right {
            break;
        }
        if before.end == after.start {
            continue;
        }
        while work.peek().is_some_and(|&(_, finish)| finish <= before.end) {
            work.next();
        }
        if work.peek().is_some_and(|&(start, _)| start < after.start)
            && !markers[..endpoint_count]
                .iter()
                .any(|marker| (marker.center().x - x).abs() <= 4.0)
            && markers[endpoint_count..]
                .last()
                .is_none_or(|marker| x - marker.center().x > 4.0)
        {
            markers.push(Rect::from_center_size(pos2(x, y), vec2(3.0, 15.0)));
        }
    }
    markers
}

fn chart_split(timing: &Timing, pause: NaiveDateTime, resume: NaiveDateTime) -> Option<TaskSplit> {
    let first = timing.remaining_start?.datetime();
    let finish = timing.finish.datetime();
    let resume = if timing.manual_finish {
        resume.min(finish - Duration::minutes(1))
    } else {
        resume
    };
    let on_segment = timing
        .bar_segments()
        .any(|(from, to)| pause > from.datetime() && pause < to.datetime());
    (timing.actual_finish.is_none() && on_segment && pause > first && resume > pause)
        .then_some(TaskSplit { pause, resume })
}

fn paint_bar_preview(
    painter: &Painter,
    timeline: &Timeline,
    timing: &Timing,
    y: f32,
    change: BarChange,
) {
    let palette = Palette::current(painter.ctx());
    let start = timing.start.datetime();
    let finish = timing.finish.datetime();
    if let BarChange::PlaceManual { start, width } = change {
        let x = timeline.time_x(start);
        paint_unassigned_bar(
            painter,
            Rect::from_min_size(pos2(x, y - 4.0), vec2(width, 8.0)),
        );
        painter.text(
            pos2(x.max(timeline.left + 3.0), y - 10.0),
            Align2::LEFT_BOTTOM,
            format!("Start {}", crate::locale::get().short_date_time(start)),
            FontId::proportional(12.0),
            palette.muted,
        );
        return;
    }
    let (from, to, label) = match change {
        BarChange::PlaceManual { .. } => unreachable!(),
        BarChange::Move(at) => {
            let label = if timing.mode == TaskMode::Automatic {
                "Start no earlier than"
            } else {
                "Start"
            };
            (
                at,
                finish + (at - start),
                format!("{label} {}", crate::locale::get().short_date_time(at)),
            )
        }
        BarChange::MoveSegment { index, at } => {
            let Some((from, to)) = timing.bar_segments().nth(index) else {
                return;
            };
            (
                at,
                at + (to.datetime() - from.datetime()),
                format!(
                    "Segment {} · {}",
                    index + 1,
                    crate::locale::get().short_date_time(at)
                ),
            )
        }
        BarChange::Resize {
            segment,
            finish,
            at,
        } => {
            let Some((from, to)) = timing.bar_segments().nth(segment.unwrap_or(0)) else {
                return;
            };
            if finish {
                (
                    from.datetime(),
                    at,
                    format!("Finish {}", crate::locale::get().short_date_time(at)),
                )
            } else {
                (
                    at,
                    to.datetime(),
                    format!("Start {}", crate::locale::get().short_date_time(at)),
                )
            }
        }
        BarChange::Split(split) => (
            split.pause,
            split.resume,
            format!(
                "Pause {} · Resume {}",
                crate::locale::get().short_date_time(split.pause),
                crate::locale::get().short_date_time(split.resume)
            ),
        ),
    };
    let left = timeline.time_x(from);
    let right = timeline.time_x(to).max(left + 5.0);
    let rect = Rect::from_min_max(pos2(left, y - 8.0), pos2(right, y + 8.0));
    let color = if matches!(change, BarChange::Split(_)) {
        palette.critical
    } else {
        palette.accent
    };
    painter.rect_filled(rect, 2, color.gamma_multiply(0.18));
    painter.rect_stroke(rect, 2, Stroke::new(1.5_f32, color), StrokeKind::Inside);
    painter.text(
        pos2(left.max(timeline.left + 3.0), y - 10.0),
        Align2::LEFT_BOTTOM,
        label,
        FontId::proportional(12.0),
        color,
    );
}

struct BarGeometry<'a> {
    y: f32,
    collapsed_markers: &'a [Rect],
    placeholder: Option<Rect>,
}

impl BoardLayout {
    fn bar_gesture(
        &mut self,
        ui: &Ui,
        response: &Response,
        timeline: &Timeline,
        timing: &Timing,
        selected: bool,
        geometry: BarGeometry<'_>,
    ) -> Option<Action> {
        let BarGeometry {
            y,
            collapsed_markers,
            placeholder,
        } = geometry;
        let palette = Palette::ui(ui);
        let painter = ui.painter().with_clip_rect(timeline.clip(ui.clip_rect()));
        let pointer = ui.input(|input| input.pointer.clone());
        let mode = |point| {
            if let Some(bar) = placeholder {
                return (!self.split_tool && bar.expand(2.0).contains(point))
                    .then_some(BarMode::PlaceManual);
            }
            if collapsed_markers
                .iter()
                .any(|marker| marker.expand(2.0).contains(point))
            {
                return None;
            }
            mode_at(timeline, timing, y, point, self.split_tool)
        };
        let hover = pointer
            .hover_pos()
            .filter(|_| response.hovered())
            .and_then(mode);
        if let Some(mode) = hover {
            ui.ctx().set_cursor_icon(match mode {
                BarMode::PlaceManual | BarMode::Move | BarMode::MoveSegment(_) => CursorIcon::Grab,
                BarMode::Resize { .. } => CursorIcon::ResizeHorizontal,
                BarMode::Split => CursorIcon::Crosshair,
            });
        }
        if placeholder.is_none() && !self.split_tool && (selected || hover.is_some()) {
            for handle in bar_handles(timeline, timing, y).filter(|handle| !handle.collapsed) {
                let rect = handle.rect(!timing.split_gaps.is_empty());
                if collapsed_markers
                    .iter()
                    .any(|marker| marker.intersects(rect))
                {
                    continue;
                }
                painter.rect(
                    rect,
                    1,
                    palette.panel,
                    Stroke::new(1.0_f32, palette.ink),
                    StrokeKind::Outside,
                );
            }
        }
        if self.bar_drag.is_none()
            && (pointer.primary_pressed() && response.is_pointer_button_down_on()
                || response.drag_started())
            && let Some(origin) = pointer.press_origin()
            && response.rect.contains(origin)
            && let Some(kind) = mode(origin)
            && let Some(anchor) = timeline.time_at(origin.x)
        {
            self.bar_drag = Some(BarDrag {
                task: timing.task,
                mode: kind,
                anchor,
                origin_x: origin.x,
            });
        }
        let drag = self.bar_drag.filter(|drag| drag.task == timing.task)?;
        let x = pointer
            .interact_pos()
            .map_or(drag.origin_x, |point| point.x);
        if pointer.primary_released() || response.drag_stopped() {
            self.bar_drag = None;
            let change = drag.change(timeline, timing, x, response.clicked(), placeholder)?;
            return Some(Action::ApplyBar(timing.task, change));
        }
        if let Some(change) = drag.change(timeline, timing, x, false, placeholder) {
            if matches!(
                drag.mode,
                BarMode::PlaceManual | BarMode::Move | BarMode::MoveSegment(_)
            ) {
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            }
            paint_bar_preview(&painter, timeline, timing, y, change);
        }
        None
    }
}

enum Action {
    Select(TaskId),
    ToggleSummary(TaskId),
    SelectCell(TaskId, usize, bool),
    DragCells(TaskId, usize, Position),
    ReorderTasks(table::reorder::Drop<TaskId>),
    Inspect(TaskId),
    Block(BlockAction),
    AddTaskBelow(TaskId),
    AddTaskAt(usize),
    AddTimeBlock(Option<TaskId>),
    AddMilestone,
    Recurring(Option<TaskId>),
    Organize(TaskId, OrganizeAction),
    AddTimeline(TaskId, usize),
    Comment(TaskId),
    DeleteComment(TaskId),
    ToggleCategory(TaskId, CategoryId, bool),
    Colour(TaskId),
    FormatBar(TaskId),
    ManageCategories,
    Split(TaskId),
    StartSplit(TaskId),
    ApplyBar(TaskId, BarChange),
    Edit(TaskId, Column, Option<egui::Pos2>),
    NewTask(Column),
    Commit,
    StepEdit(i32, i32),
}

#[derive(Clone, Copy)]
enum OrganizeAction {
    Indent,
    Outdent,
    Move { down: bool },
    SetActive(bool),
    Delete,
}

impl App {
    pub(super) fn gantt_view_tools(&mut self, ui: &mut Ui) {
        use jacaplan_core::GanttFilter;
        self.gantt_usage_menu(ui);
        let label = |filter| match filter {
            GanttFilter::All => "All tasks",
            GanttFilter::Overdue => "Overdue",
            GanttFilter::Critical => "Critical",
            GanttFilter::Unassigned => "Unassigned",
        };
        let writable = crate::workspace::can_edit_analysis(self.project_access());
        let local_project = self.workspace.is_none();
        let mut next = self.board_layout.view.clone();
        let mut load = None;
        let mut save = false;
        let mut remove = None;
        ui.add(
            egui::TextEdit::singleline(&mut next.search)
                .id(Id::new("gantt-search"))
                .desired_width(172.0_f32.min(ui.max_rect().width()))
                .margin(egui::Margin::symmetric(9, 5))
                .hint_text("Find tasks or field values"),
        );
        menu::wrap_dropdown(ui, label(next.filter));
        menu::combo("gantt-filter")
            .selected_text(label(next.filter))
            .show_ui(ui, |ui| {
                for filter in [
                    GanttFilter::All,
                    GanttFilter::Overdue,
                    GanttFilter::Critical,
                    GanttFilter::Unassigned,
                ] {
                    ui.selectable_value(&mut next.filter, filter, label(filter));
                }
            });
        crate::sheet_view::tools(ui, self.session.plan(), FieldScope::Task, &mut next.sheet);
        if next.sheet.date_prompt.is_some()
            && menu::command(ui, "Filter date range…", true).clicked()
            && self.finish_edit()
        {
            self.prompt_gantt_range(self.board_layout.preset_name.clone(), next.clone());
        }
        let mut open_custom_fields = false;
        menu::dropdown(ui, "Columns", 232.0, true, |ui| {
            if menu::item_with(ui, "WBS numbering…", writable, None, false).clicked()
                && self.finish_edit()
            {
                self.wbs_dialog = Some(crate::wbs_dialog::WbsDraft::new(
                    self.session.plan(),
                    self.selected,
                ));
                ui.close();
            }
            if menu::item_with(ui, "Custom fields…", writable, None, false).clicked() {
                open_custom_fields = true;
                ui.close();
            }
            let mut open_editor = false;
            let mut apply = None;
            menu::submenu(ui, "Presaved", |ui| {
                if menu::item_with(ui, "Edit Presaved Columns", writable, None, false).clicked() {
                    open_editor = true;
                    ui.close();
                }
                menu::divider(ui);
                egui::ScrollArea::vertical()
                    .max_height(250.0)
                    .show(ui, |ui| {
                        for (name, preset) in column_presets(self.session.plan()) {
                            if menu::item(ui, name).clicked() {
                                apply = Some(preset.clone());
                                ui.close();
                            }
                        }
                    });
            });
            if open_editor && self.finish_edit() {
                self.column_presets = Some(ColumnPresetDraft::new(
                    self.session.plan(),
                    &self.board_layout.view,
                ));
                ui.close();
            }
            if let Some(preset) = apply {
                apply_column_preset(&mut next, preset);
                ui.close();
            }
            column_picker_menu(
                ui,
                self.session.plan(),
                &mut next,
                &mut open_custom_fields,
                writable,
                local_project,
                false,
            );
        });
        if open_custom_fields {
            self.open_custom_fields(FieldScope::Task);
        }
        menu::dropdown(ui, "Task path", 196.0, true, |ui| {
            menu::check(ui, &mut next.task_path.predecessors, "Predecessors");
            menu::check(
                ui,
                &mut next.task_path.driving_predecessors,
                "Driving predecessors",
            );
            menu::check(ui, &mut next.task_path.successors, "Successors");
            menu::check(
                ui,
                &mut next.task_path.driven_successors,
                "Driven successors",
            );
            menu::divider(ui);
            if menu::item_with(
                ui,
                "Remove highlighting",
                !next.task_path.is_empty(),
                None,
                false,
            )
            .clicked()
            {
                next.task_path = TaskPathOptions::default();
                ui.close();
            }
        });
        menu::dropdown(ui, "Saved views", 245.0, true, |ui| {
            if menu::item(ui, "Default view").clicked() {
                load = Some((String::new(), GanttView::default()));
                ui.close();
            }
            let presets = &self.session.plan().gantt_views;
            if !presets.is_empty() {
                egui::ScrollArea::vertical()
                    .max_height(190.0)
                    .show(ui, |ui| {
                        for (name, view) in presets {
                            ui.horizontal(|ui| {
                                if menu::item(ui, name).clicked() {
                                    load = Some((name.clone(), view.clone()));
                                    ui.close();
                                }
                                if menu::item_with(ui, "Remove", writable, None, true)
                                    .on_hover_text(format!("Remove {name}"))
                                    .clicked()
                                {
                                    remove = Some(name.clone());
                                    ui.close();
                                }
                            });
                        }
                    });
            }
            menu::divider(ui);
            ui.add_enabled(
                writable,
                egui::TextEdit::singleline(&mut self.board_layout.preset_name)
                    .desired_width(ui.available_width())
                    .margin(egui::Margin::symmetric(8, 5))
                    .hint_text("View name"),
            );
            if menu::item_with(
                ui,
                "Save current view",
                writable && !self.board_layout.preset_name.trim().is_empty(),
                None,
                false,
            )
            .clicked()
            {
                save = true;
                ui.close();
            }
        });
        if !self.board_layout.collapsed.is_empty()
            && menu::command(ui, "Expand summaries", true).clicked()
        {
            self.board_layout.collapsed.clear();
            self.board_layout.refresh_view();
        }
        if self.gantt_rows().is_empty() && !self.session.plan().tasks.is_empty() {
            ui.label("No matching tasks");
        }
        if let Some((name, view)) = load {
            if self.finish_edit() {
                if view.sheet.date_prompt.is_some() {
                    self.prompt_gantt_range(name, view);
                } else {
                    self.board_layout.preset_name = name;
                    self.board_layout.change_view(view);
                }
            }
        } else if next != self.board_layout.view && self.finish_edit() {
            let saved = &self.board_layout.view.sheet;
            if (next.sheet.group, next.sheet.then_group) != (saved.group, saved.then_group) {
                self.board_layout.collapsed_groups.clear();
            }
            if next.sheet.date_prompt != saved.date_prompt {
                self.board_layout.date_range = None;
            }
            self.board_layout.view = next;
            self.board_layout.refresh_view();
        }
        if save && self.finish_edit() {
            self.command(Command::SaveGanttView {
                name: self.board_layout.preset_name.clone(),
                view: Some(self.board_layout.snapshot()),
            });
        }
        if let Some(name) = remove
            && self.finish_edit()
        {
            self.command(Command::SaveGanttView { name, view: None });
        }
    }

    fn prompt_gantt_range(&mut self, name: String, view: GanttView) {
        let schedule = self.session.schedule();
        let from = schedule
            .start
            .map_or(self.session.plan().start, |point| point.date);
        let through = schedule.finish.map_or(from, |point| point.date);
        let (from, through) = self.board_layout.date_range.unwrap_or((from, through));
        self.sheet_date_prompt = Some(crate::sheet_view::DatePrompt::new(
            view, name, from, through,
        ));
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn open_gantt_print(&mut self) {
        use jacaplan_formats::reports::{GanttPrintColumn, GanttPrintRow};
        let plan = self.session.plan();
        let schedule = self.session.schedule();
        let view = &self.board_layout.view;
        let visible = view.visible_columns();
        let columns = visible
            .iter()
            .map(|&index| GanttPrintColumn {
                label: column_name(plan, view, index).into(),
                width: self
                    .board_layout
                    .preferred_columns
                    .as_ref()
                    .and_then(|widths| widths.get(index))
                    .copied()
                    .or_else(|| MIN_COLUMN_WIDTHS.get(index).copied())
                    .unwrap_or(110.0),
            })
            .collect();
        let tasks = self.gantt_rows();
        let display = DisplayRows::new(
            &self.gantt_rows_before_group_collapse(),
            &view.sheet,
            plan,
            schedule,
            self.baseline_slot,
            &self.board_layout.collapsed_groups,
        );
        let rows = display
            .entries
            .iter()
            .filter_map(|entry| match entry {
                DisplayRow::Task(row) => {
                    let index = *tasks.get(*row)?;
                    Some(GanttPrintRow {
                        task: Some(index),
                        group: None,
                        collapsed_summary: self
                            .board_layout
                            .collapsed
                            .contains(&plan.tasks[index].id),
                        cells: visible
                            .iter()
                            .map(|&column| {
                                gantt_cell_label(
                                    view,
                                    &self.session,
                                    index,
                                    column,
                                    None,
                                    self.baseline_slot,
                                )
                            })
                            .collect(),
                    })
                }
                DisplayRow::Group {
                    label, count, work, ..
                } => Some(GanttPrintRow {
                    task: None,
                    cells: Vec::new(),
                    collapsed_summary: false,
                    group: Some(format!(
                        "{label} · {count} tasks · {} work",
                        jacaplan_core::WorkDuration::from_minutes(*work)
                            .display_with_units(plan.work_time_units)
                    )),
                }),
            })
            .collect();
        let start = schedule.start.map_or(plan.start, |point| point.date);
        let finish = schedule.finish.map_or(start, |point| point.date);
        let (from, through) = self.board_layout.print_viewport.unwrap_or((start, finish));
        self.gantt_print = Some(crate::gantt_print::Draft::new(
            self.session.revision(),
            columns,
            rows,
            from,
            through,
        ));
    }

    pub(super) fn show_column_presets(
        &mut self,
        ctx: &egui::Context,
        mut draft: ColumnPresetDraft,
    ) {
        let plan = self.session.plan();
        let changed = draft.original != plan.gantt_column_presets;
        let writable = crate::workspace::can_edit_analysis(self.project_access()) && !changed;
        let mut presets = draft
            .original
            .clone()
            .unwrap_or_else(default_column_presets);
        let mut save = false;
        let mut delete = false;
        let mut reload = false;
        let dialog = egui::Modal::new(Id::new("column-presets")).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.heading("Edit Presaved Columns");
            ui.add_enabled_ui(writable, |ui| {
                ui.horizontal(|ui| {
                    menu::combo("column-preset")
                        .selected_text(draft.selected.as_deref().unwrap_or("New preset"))
                        .show_ui(ui, |ui| {
                            for (name, columns) in &presets {
                                if ui
                                    .selectable_label(draft.selected.as_ref() == Some(name), name)
                                    .clicked()
                                {
                                    draft.selected = Some(name.clone());
                                    draft.name.clone_from(name);
                                    draft.columns.clone_from(columns);
                                }
                            }
                        });
                    if ui.button("New preset").clicked() {
                        draft.selected = None;
                        draft.name.clear();
                        draft.columns.clone_from(&draft.default_columns);
                        draft.focus_name = true;
                    }
                });
                ui.horizontal(|ui| {
                    let label = ui.label("Preset name");
                    let name = ui
                        .text_edit_singleline(&mut draft.name)
                        .labelled_by(label.id);
                    if std::mem::take(&mut draft.focus_name) {
                        name.request_focus();
                    }
                });
                if ui.button("Use current columns and order").clicked() {
                    draft.columns.clone_from(&draft.default_columns);
                }
                egui::ScrollArea::vertical()
                    .max_height(360.0)
                    .show(ui, |ui| {
                        column_choices(
                            ui,
                            plan,
                            &mut draft.columns.columns,
                            &mut draft.columns.task_columns,
                            &mut draft.columns.custom_columns,
                            true,
                        );
                    });
                let name = draft.name.trim();
                let duplicate =
                    presets.contains_key(name) && draft.selected.as_deref() != Some(name);
                if duplicate {
                    ui.label("A column preset already uses this name.");
                }
                ui.horizontal(|ui| {
                    save = ui
                        .add_enabled(
                            !name.is_empty() && !duplicate,
                            egui::Button::new("Save preset"),
                        )
                        .clicked();
                    delete =
                        menu::item_with(ui, "Delete preset", draft.selected.is_some(), None, true)
                            .clicked();
                });
            });
            if changed {
                ui.label("The project’s column presets changed while this editor was open.");
                reload = ui.button("Reload presets").clicked();
            }
            ui.button("Close").clicked()
        });
        if reload {
            draft = ColumnPresetDraft::new(self.session.plan(), &self.board_layout.view);
        } else if save || delete {
            if let Some(previous) = &draft.selected {
                presets.remove(previous);
            }
            let name = draft.name.trim();
            if save {
                presets.insert(name.to_owned(), draft.columns.clone());
            }
            if self.command(Command::SetGanttColumnPresets(presets)) {
                draft
                    .original
                    .clone_from(&self.session.plan().gantt_column_presets);
                draft.selected = save.then(|| name.to_owned());
                if delete {
                    draft.name.clear();
                    draft.columns.clone_from(&draft.default_columns);
                    draft.focus_name = true;
                }
            }
        }
        if !dialog.inner && !dialog.should_close() {
            self.column_presets = Some(draft);
        }
    }

    pub(super) fn gantt_rows(&self) -> Vec<usize> {
        let mut rows = self.gantt_rows_before_group_collapse();
        if !self.board_layout.collapsed_groups.is_empty() {
            let view = &self.board_layout.view.sheet;
            rows.retain(|&index| {
                let key = crate::sheet_view::group_key(&view.task_groups(
                    self.session.plan(),
                    self.session.schedule(),
                    index,
                    self.baseline_slot,
                ));
                !(1..=key.len())
                    .any(|depth| self.board_layout.collapsed_groups.contains(&key[..depth]))
            });
        }
        rows
    }

    fn gantt_rows_before_group_collapse(&self) -> Vec<usize> {
        self.board_layout.view.rows_with_prompt(
            self.session.plan(),
            self.session.schedule(),
            &self.board_layout.collapsed,
            chrono::Local::now().date_naive(),
            self.baseline_slot,
            self.board_layout.date_range,
        )
    }

    pub(super) fn baseline_selection(&self) -> BTreeSet<TaskId> {
        if self.view != crate::ScheduleView::Gantt {
            return self.selected.into_iter().collect();
        }
        if self.board_layout.cursor_new {
            return BTreeSet::new();
        }
        let selected = self.gantt_row_selection();
        if selected.is_empty() {
            return self.selected.into_iter().collect();
        }
        selected
    }

    pub(super) fn gantt_row_selection(&self) -> BTreeSet<TaskId> {
        let plan = self.session.plan();
        let rows = self.gantt_rows();
        let row = if self.board_layout.cursor_new {
            rows.len()
        } else {
            let Some(row) = rows
                .iter()
                .position(|&index| self.selected == Some(plan.tasks[index].id))
            else {
                return BTreeSet::new();
            };
            row
        };
        let range = GridRange::new(
            self.board_layout.range_anchor,
            (row, self.board_layout.column()),
        );
        rows.iter()
            .skip(range.first.0)
            .take(range.last.0 - range.first.0 + 1)
            .map(|&index| plan.tasks[index].id)
            .collect()
    }

    pub(super) fn gantt_anchor_task(&self) -> Option<TaskId> {
        let (row, _) = self.board_layout.range_anchor?;
        self.gantt_rows()
            .get(row)
            .map(|&index| self.session.plan().tasks[index].id)
    }

    pub(super) fn restore_gantt_anchor(&mut self, id: TaskId) {
        let Some((_, column)) = self.board_layout.range_anchor else {
            return;
        };
        let plan = self.session.plan();
        let rows = self.gantt_rows();
        self.board_layout.range_anchor = rows
            .iter()
            .position(|&index| plan.tasks[index].id == id)
            .map(|row| (row, column));
    }

    pub(super) fn task_outline_command(&self, id: TaskId, outdent: bool) -> Command {
        let edit = |id| {
            if outdent {
                Command::Outdent(id)
            } else {
                Command::Indent(id)
            }
        };
        if self.view != crate::ScheduleView::Gantt || self.board_layout.range_anchor.is_none() {
            return edit(id);
        }
        let selected = self.gantt_row_selection();
        if !selected.contains(&id) {
            return edit(id);
        }
        let plan = self.session.plan();
        let rows = plan
            .tasks
            .iter()
            .enumerate()
            .filter_map(|(row, task)| selected.contains(&task.id).then_some(row));
        let roots = table::outline_roots(rows, |row| plan.subtree_end(row));
        table::outline_command(
            roots
                .into_iter()
                .map(|row| edit(plan.tasks[row].id))
                .collect(),
            outdent,
        )
    }

    pub(super) fn gantt_keyboard(&mut self, ctx: &egui::Context) {
        if egui::Popup::is_any_open(ctx)
            || table::resize_has_focus(ctx)
            || ctx.memory(|memory| memory.focused()).is_some_and(|id| {
                id == Id::new("gantt-search")
                    || id == Id::new("Scroll task table")
                    || id == Id::new("Scroll timeline")
            })
        {
            return;
        }
        let plan = self.session.plan();
        let rows = self.gantt_rows();
        let new = rows.len();
        let row = if self.board_layout.cursor_new {
            new
        } else {
            self.selected
                .and_then(|task| rows.iter().position(|&index| plan.tasks[index].id == task))
                .unwrap_or(if new == 0 { new } else { 0 })
        };
        let column = self.board_layout.cursor_column.unwrap_or(1);
        let task_row = rows.get(row).copied();
        let editable = editable_column(&self.board_layout.view, column, plan, task_row);
        if self.new_task_row.is_none()
            && matches!(editable, Some(Column::Duration | Column::Predecessors))
            && ctx.input_mut(|input| {
                if !input.modifiers.matches_exact(Modifiers::NONE)
                    || !input.consume_key(Modifiers::NONE, Key::F)
                {
                    return false;
                }
                // Native input also sends the letter as text. Keep it out of the editor.
                input.events.retain(
                    |event| !matches!(event, egui::Event::Text(text) if text.eq_ignore_ascii_case("f")),
                );
                true
            })
        {
            self.edit_gantt_cursor(task_row, column, None);
            return;
        }
        let range = GridRange::new(self.board_layout.range_anchor, (row, column));
        match table_keys::read(ctx, editable.is_some(), true) {
            Some(TableKey::Move {
                row: dy,
                column: dx,
                extend,
            }) => {
                self.move_gantt_cursor(&rows, (row, column), (dy, dx), extend);
            }
            Some(TableKey::Edit) => self.edit_gantt_cursor(rows.get(row).copied(), column, None),
            Some(TableKey::Type(text)) => {
                self.edit_gantt_cursor(rows.get(row).copied(), column, Some(text))
            }
            Some(TableKey::Copy) => {
                if range.first.0 < new {
                    let matrix = (range.first.0..=range.last.0.min(new - 1))
                        .map(|row| self.gantt_values(rows[row], range))
                        .collect::<Vec<_>>();
                    table_keys::copy(ctx, &matrix);
                }
            }
            Some(TableKey::Paste(text)) => {
                let start = selected_columns(&self.board_layout.view, range);
                if let Some(&column) = start.first() {
                    self.paste_gantt((range.first.0, column), &text);
                }
            }
            Some(TableKey::FillDown) if range.first.0 < range.last.0 && range.last.0 < new => {
                let source = self.gantt_values(rows[range.first.0], range);
                let paste = table_keys::GridPaste::fill_down(range, source);
                if let Some(&column) = selected_columns(&self.board_layout.view, range).first() {
                    self.apply_gantt_cells((paste.start.0, column), paste.rows);
                }
            }
            Some(TableKey::FillDown) => {}
            None => {}
        }
    }

    pub(super) fn insert_gantt_rows(&mut self) {
        let plan = self.session.plan();
        let rows = self.gantt_rows();
        let Some(row) = self
            .selected
            .and_then(|id| rows.iter().position(|&index| plan.tasks[index].id == id))
        else {
            return;
        };
        if self.board_layout.cursor_new {
            return;
        }
        let range = GridRange::new(
            self.board_layout.range_anchor,
            (row, self.board_layout.column()),
        );
        let last = range.last.0.min(rows.len() - 1);
        if self.command(Command::InsertTaskRows {
            after: plan.tasks[rows[last]].id,
            count: last - range.first.0 + 1,
            after_subtree: true,
        }) {
            self.board_layout.cursor_column = Some(1);
            self.board_layout.reveal_cell = true;
        }
    }

    fn gantt_values(&self, row: usize, range: GridRange) -> Vec<String> {
        let task = &self.session.plan().tasks[row];
        selected_columns(&self.board_layout.view, range)
            .into_iter()
            .map(|column| {
                if column_field(&self.board_layout.view, column).is_some_and(|field| {
                    !crate::workspace::can_read_column(self.project_access(), field)
                }) {
                    return String::new();
                }
                if let Some(field) = editable_column(
                    &self.board_layout.view,
                    column,
                    self.session.plan(),
                    Some(row),
                ) {
                    self.cell_text(task.id, field)
                } else {
                    gantt_cell_label(
                        &self.board_layout.view,
                        &self.session,
                        row,
                        column,
                        None,
                        self.baseline_slot,
                    )
                }
            })
            .collect()
    }

    pub(super) fn paste_gantt(&mut self, start: Position, text: &str) {
        match table_keys::clipboard(text) {
            Ok(matrix) => self.apply_gantt_cells(start, matrix),
            Err(error) => self.error = Some(error),
        }
    }

    fn apply_gantt_cells(&mut self, start: Position, matrix: Vec<Vec<String>>) {
        match self.gantt_batch(start, &matrix) {
            Ok(commands) => {
                self.command(Command::Batch(commands));
            }
            Err(error) => self.error = Some(error),
        }
    }

    fn gantt_batch(
        &self,
        (start_row, start_column): Position,
        matrix: &[Vec<String>],
    ) -> Result<Vec<Command>, String> {
        let plan = self.session.plan();
        let rows = self.gantt_rows();
        let view = &self.board_layout.view;
        let columns: Vec<_> = view
            .visible_columns()
            .into_iter()
            .skip_while(|&column| column != start_column)
            .collect();
        if start_row > rows.len()
            || plan.tasks.len()
                + start_row
                    .saturating_add(matrix.len())
                    .saturating_sub(rows.len())
                > jacaplan_core::MAX_TASKS
        {
            return Err("The paste exceeds the task table.".into());
        }
        let mut commands = Vec::new();
        let mut successors = Vec::new();
        let mut priorities = Vec::new();
        let mut next = self.session.next_task_id().0;
        for (offset, cells) in matrix.iter().enumerate() {
            let row = start_row + offset;
            let index = rows.get(row).copied();
            let task = index.map(|index| &plan.tasks[index]);
            let summary = index.is_some_and(|index| plan.is_summary(index));
            let mut name = task.map_or_else(String::new, |task| task.name.clone());
            let mut predecessors = task
                .map(|task| plan.dependencies(task).collect())
                .unwrap_or_default();
            let mut duration = None;
            let mut dates = Vec::new();
            let original_manual = task.and_then(|task| plan.manual_schedule(task.id));
            let mut manual = original_manual.cloned();
            let id = task.map_or(TaskId(next), |task| task.id);
            let schedule = self.session.schedule();
            let mut changes = index.map(|row| gantt_fields::TaskEdits::new(plan, schedule, row));
            let date_input = crate::locale::DateInput::near(
                plan,
                &schedule.rows,
                index.unwrap_or(plan.tasks.len()),
            );
            if let Some((index, value)) =
                index.zip(columns.iter().zip(cells).find_map(|(&col, value)| {
                    (view.task_column(col) == Some(GanttField::Mode)).then_some(value)
                }))
            {
                if gantt_fields::manual_mode(value.trim())? {
                    manual.get_or_insert_with(|| {
                        jacaplan_core::ManualSchedule::from_timing(&schedule.rows[index])
                    });
                } else {
                    manual = None;
                }
            }
            for (offset, text) in cells.iter().enumerate() {
                let Some(&column) = columns.get(offset) else {
                    return Err(format!("Task row {} exceeds the visible columns.", row + 1));
                };
                let text = if view.custom_column(column).is_some() {
                    text.as_str()
                } else {
                    text.trim()
                };
                let edit = || {
                    format!(
                        "Task row {}, column {} is read-only or outside the table.",
                        row + 1,
                        column + 1
                    )
                };
                if column == 0 {
                    continue;
                }
                let field = column_field(view, column).filter(|field| match *field {
                    Column::Start | Column::Finish | Column::Duration => {
                        !summary || manual.is_some()
                    }
                    Column::Field(GanttField::RiskClass | GanttField::RiskRange) => {
                        index.is_some_and(|row| self.gantt_cell_editable(row, *field))
                    }
                    _ => index.is_none_or(|row| crate::task_cell_editable(plan, row, *field)),
                });
                let Some(field) = field else {
                    if text.is_empty()
                        || index.is_some_and(|index| {
                            gantt_cell_label(
                                view,
                                &self.session,
                                index,
                                column,
                                None,
                                self.baseline_slot,
                            ) == text
                        })
                    {
                        continue;
                    }
                    return Err(edit());
                };
                let date_only = cells.len() == 1 && matches!(field, Column::Start | Column::Finish);
                let priority = field == Column::Field(GanttField::Priority);
                // A copied Mixed label is calculated from the pasted children.
                if priority && summary && text == gantt_fields::MIXED_PRIORITY {
                    continue;
                }
                // An earlier summary in the paste may change a child's original priority.
                let priority_override = priority && !priorities.is_empty();
                if !date_only
                    && !priority_override
                    && task.is_some()
                    && self.cell_text(id, field) == text
                {
                    continue;
                }
                if let Some(schedule) = &mut manual
                    && edit_manual_cell(schedule, field, text, plan.work_time_units, date_input)
                {
                    continue;
                }
                let cell_error = |error| {
                    format!(
                        "Task row {}, {}. {error}",
                        row + 1,
                        column_name(plan, view, column)
                    )
                };
                match field {
                    Column::Name => name = text.to_owned(),
                    Column::Duration if task.is_none() && text.is_empty() => {}
                    Column::Duration => {
                        duration = Some(
                            crate::parse_task_duration(text, plan.work_time_units)
                                .map_err(cell_error)?,
                        )
                    }
                    Column::Predecessors => {
                        let (links, purchase) =
                            crate::parse_gantt_predecessors(&self.session, id, text)
                                .map_err(cell_error)?;
                        predecessors = links;
                        dates.extend(purchase);
                    }
                    Column::Custom(field) => {
                        let value = date_input.custom_value(field, text).map_err(cell_error)?;
                        dates.push(Command::SetCustomFieldValue {
                            field,
                            row: id.0,
                            value,
                        });
                    }
                    Column::Progress => {
                        if task.is_none() {
                            if text.is_empty() {
                                continue;
                            }
                            return Err("Add the task before entering progress.".into());
                        }
                        let value = crate::parse_progress(text).map_err(cell_error)?;
                        dates.push(Command::SetTaskProgress {
                            id,
                            edit: TaskProgressEdit::Percent(value),
                        });
                    }
                    Column::Start | Column::Finish => {
                        if task.is_none() && text.is_empty() {
                            continue;
                        }
                        let finish = field == Column::Finish;
                        let time = task.map_or_else(
                            || {
                                chrono::NaiveTime::from_hms_opt(if finish { 17 } else { 8 }, 0, 0)
                                    .unwrap()
                            },
                            |_| {
                                let timing = &self.session.schedule().rows[index.unwrap()];
                                if finish {
                                    timing.finish.time
                                } else {
                                    timing.start.time
                                }
                            },
                        );
                        let at = date_input.gantt(text, time).map_err(cell_error)?;
                        dates.push(Command::SetGanttDate { id, finish, at });
                    }
                    Column::Resources | Column::Field(_) => {
                        let Some(changes) = &mut changes else {
                            if text.is_empty() {
                                continue;
                            }
                            return Err(cell_error(
                                "Add the task before entering these fields.".to_owned(),
                            ));
                        };
                        match field {
                            Column::Resources => changes.resources(text),
                            Column::Field(GanttField::Mode) => Ok(()),
                            Column::Field(field) => changes.edit(field, text),
                            _ => unreachable!(),
                        }
                        .map_err(cell_error)?;
                    }
                }
            }
            if name.is_empty() {
                return Err(format!("Enter a task name in row {}.", row + 1));
            }
            if let Some(changes) = changes {
                for command in changes.finish() {
                    match command {
                        Command::SetTaskRules { constraint, .. }
                            if dates
                                .iter()
                                .any(|edit| matches!(edit, Command::SetGanttDate { .. })) =>
                        {
                            if constraint != plan.constraint(id) {
                                return Err(format!(
                                    "Task row {}. Paste Start or Finish separately from a change to the constraint fields.",
                                    row + 1
                                ));
                            }
                            // The selected fields changed only the deadline. Apply it before the date boundary.
                            dates.insert(0, command);
                        }
                        Command::SetTaskSuccessors { .. } => successors.push(command),
                        Command::SetTaskPriority { .. } => priorities.push(command),
                        Command::SetTaskResources { .. } => commands.push(command),
                        Command::SetTaskProgress {
                            edit: TaskProgressEdit::ActualFinish(None),
                            ..
                        } => {
                            dates.insert(0, command);
                        }
                        _ => dates.push(command),
                    }
                }
            }
            if original_manual.is_some() && manual.is_none() {
                commands.push(Command::SetManualSchedule { id, schedule: None });
            }
            if let Some(task) = task {
                if task.name != name
                    || duration.is_some()
                    || plan.dependencies(task).ne(predecessors.iter().copied())
                {
                    commands.push(Command::EditLinked {
                        id,
                        name,
                        duration,
                        predecessors,
                        dates: None,
                    });
                }
            } else {
                next = next.checked_add(1).ok_or("Task IDs exhausted.")?;
                commands.push(Command::AddLinked {
                    after: None,
                    name,
                    duration: duration.unwrap_or_else(|| {
                        jacaplan_core::WorkDuration::from_minutes(u64::from(
                            plan.work_time_units.minutes_per_day,
                        ))
                        .into()
                    }),
                    predecessors,
                });
            }
            if manual.is_some() && original_manual != manual.as_ref() {
                dates.insert(
                    0,
                    Command::SetManualSchedule {
                        id,
                        schedule: manual,
                    },
                );
            }
            commands.extend(dates);
        }
        // Apply priorities in row order after the full resource settings for each row.
        commands.extend(priorities);
        commands.extend(successors);
        Ok(commands)
    }

    fn move_gantt_cursor(
        &mut self,
        rows: &[usize],
        (row, column): Position,
        (dy, dx): (i32, i32),
        extend: bool,
    ) {
        let new = rows.len();
        let anchor = extend.then_some(self.board_layout.range_anchor.unwrap_or((row, column)));
        let row = row.saturating_add_signed(dy as isize).min(new);
        let visible = self.board_layout.view.visible_columns();
        let column = visible
            .iter()
            .position(|&i| i == column)
            .and_then(|i| visible.get(i.saturating_add_signed(dx as isize)))
            .copied()
            .unwrap_or(column);
        self.board_layout.cursor_column = Some(column);
        self.board_layout.cursor_new = row == new;
        self.board_layout.reveal_cell = true;
        if let Some(&index) = rows.get(row) {
            let task = &self.session.plan().tasks[index];
            self.select(task.id, true);
        } else {
            self.scroll_to = true;
        }
        self.board_layout.range_anchor = anchor;
    }

    fn edit_gantt_cursor(&mut self, row: Option<usize>, column: usize, typed: Option<String>) {
        let plan = self.session.plan();
        let Some(field) = editable_column(&self.board_layout.view, column, plan, row) else {
            return;
        };
        if let Some(row) = row {
            let task = &plan.tasks[row];
            if self.start_edit(task.id, field)
                && let (Some(editor), Some(text)) = (&mut self.edit, typed)
            {
                editor.text = text;
                editor.focus = Some(table::EditFocus::End);
                editor.typed_replacement = matches!(field, Column::Start | Column::Finish);
            }
        } else {
            self.start_new_task_row(field);
            if let (Some(draft), Some(text)) = (&mut self.new_task_row, typed) {
                *draft.text(field) = text;
                draft.focus = Some((field, table::EditFocus::End));
            }
        }
        self.board_layout.reveal_cell = true;
    }

    pub(super) fn board(&mut self, ui: &mut Ui) {
        let access = self.project_access();
        let local_project = self.workspace.is_none();
        let can_edit_details = self.can_edit_task_details();
        let chart_visible = access.can_read_schedule();
        let palette = Palette::ui(ui);
        let plan = self.session.plan();
        let schedule = self.session.schedule();
        let recurring = plan.recurring_members();
        let baselines: Vec<_> = displayed_baselines(
            plan,
            self.tracking,
            self.baseline_slot,
            self.baseline_overlays.as_ref(),
        )
        .collect();
        let interim = self
            .interim_overlay
            .and_then(|slot| plan.interim_plans.get(&slot).map(|saved| (slot, saved)));
        let saved_lanes = baselines.len() + usize::from(interim.is_some());
        let interim_dates = || {
            interim
                .into_iter()
                .flat_map(|(_, saved)| saved.tasks.values().chain([&saved.project]))
                .flat_map(|dates| [dates.start, dates.finish])
                .flatten()
                .map(|date| date.date())
        };
        let focus = self
            .focused_baseline()
            .map(|(slot, _)| slot)
            .and_then(|slot| plan.baseline_at(slot).map(|baseline| (slot, baseline)));
        let paths = self.selected.map_or_else(TaskPaths::default, |task| {
            schedule.task_paths(plan, task, self.board_layout.view.task_path)
        });
        let path_marks = path_marks(&paths, palette);
        let show_risk_heat = access.can_read_schedule_risk()
            && self
                .board_layout
                .view
                .task_columns
                .iter()
                .any(|column| column.field == GanttField::RiskCriticality);
        let risk_current = access.can_read_schedule_risk()
            && self
                .board_layout
                .view
                .task_columns
                .iter()
                .any(|column| column.field.is_risk_result())
            && plan.schedule_risk.current(plan).is_some();
        let risk = plan
            .schedule_risk
            .saved
            .as_deref()
            .filter(|_| show_risk_heat && risk_current);
        let row_size = vec2(ui.available_width(), ui.spacing().interact_size.y);
        let legend_layout = egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true);
        ui.allocate_ui_with_layout(
            row_size,
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                let zoom_in = ui
                    .add_enabled(self.scale < MAX_GANTT_SCALE, egui::Button::new("+").small())
                    .on_hover_text("Zoom in");
                ui.ctx()
                    .accesskit_node_builder(zoom_in.id, |node| node.set_label("Zoom in"));
                if zoom_in.clicked() {
                    self.scale = (self.scale * 1.25).min(MAX_GANTT_SCALE);
                }
                let zoom_out = ui
                    .add_enabled(self.scale > MIN_GANTT_SCALE, egui::Button::new("−").small())
                    .on_hover_text("Zoom out");
                ui.ctx()
                    .accesskit_node_builder(zoom_out.id, |node| node.set_label("Zoom out"));
                if zoom_out.clicked() {
                    self.scale = (self.scale / 1.25).max(MIN_GANTT_SCALE);
                }
                ui.with_layout(legend_layout, |ui| {
                    for (label, color) in [
                        ("Critical", palette.critical),
                        ("Task", palette.task_bar),
                        ("Holiday", palette.holiday),
                        ("Complete", palette.progress),
                        ("In progress", palette.in_progress),
                    ] {
                        legend_mark(ui, label, color);
                    }
                    for &(slot, _) in &baselines {
                        let color = palette.baseline[usize::from(slot)];
                        let label = baseline_name(slot);
                        if baselines.len() > 1 {
                            let button = egui::Button::selectable(
                                focus.is_some_and(|(focused, _)| focused == slot),
                                egui::RichText::new(label).size(12.0).color(color),
                            );
                            let response = ui
                                .add(button)
                                .on_hover_text("Show variance for this baseline");
                            ui.ctx().accesskit_node_builder(response.id, |node| {
                                node.set_label(format!("Show variance · {}", baseline_name(slot)))
                            });
                            if response.clicked() {
                                self.baseline_slot = slot;
                            }
                        } else {
                            legend_mark(ui, &label, color);
                        }
                    }
                    if let Some((slot, _)) = interim {
                        legend_mark(ui, &interim_name(slot), palette.interim);
                    }
                    if risk.is_some() {
                        legend_mark(ui, "Risk criticality", palette.critical);
                    }
                    for (path, label, color) in path_marks {
                        if !path.tasks.is_empty() {
                            legend_mark(ui, label, color);
                        }
                    }
                    if chart_visible {
                        let font = egui::TextStyle::Body.resolve(ui.style());
                        let labels_width: f32 = ["Collapse:", "Days", "Hours"]
                            .into_iter()
                            .map(|label| {
                                ui.painter()
                                    .layout_no_wrap(label.into(), font.clone(), palette.ink)
                                    .size()
                                    .x
                            })
                            .sum();
                        let spacing = ui.spacing();
                        let width =
                            labels_width + 2.0 * spacing.icon_width + 6.0 * spacing.item_spacing.x;
                        let fits = width <= ui.available_size_before_wrap().x;
                        if !fits {
                            ui.end_row();
                        }
                        ui.horizontal(|ui| {
                            if fits {
                                ui.separator();
                            }
                            ui.label("Collapse:");
                            ui.add_enabled(
                                !self.board_layout.collapse.hours,
                                egui::Checkbox::new(&mut self.board_layout.collapse.days, "Days"),
                            )
                            .on_hover_text("Collapse non-working days")
                            .on_disabled_hover_text("Collapse non-working days");
                            ui.checkbox(&mut self.board_layout.collapse.hours, "Hours")
                                .on_hover_text("Collapse non-working hours");
                        });
                    }
                });
            },
        );
        let width = ui.available_width();
        let (_, header) = ui.allocate_space(vec2(width, HEADER));
        let scrollbar_space = 15.0 + ui.spacing().item_spacing.y;
        let body_height = (ui.available_height() - scrollbar_space).max(80.0);
        let body = Rect::from_min_size(ui.cursor().min, vec2(width, body_height));
        let (mut grid, column_handles, split, header_response) =
            self.board_layout.resize(ui, header, body, plan);
        let view = self.board_layout.view.clone();
        let mut next_view = view.clone();
        let mut open_custom_fields = false;
        menu::context_with(&header_response, 232.0, true, |ui| {
            column_picker_menu(
                ui,
                plan,
                &mut next_view,
                &mut open_custom_fields,
                crate::workspace::can_edit_analysis(access),
                local_project,
                true,
            );
        });
        let chart_left = grid.edge() + DIVIDER;
        let chart_width = if chart_visible {
            (header.right() - chart_left).max(0.0)
        } else {
            0.0
        };
        if self.board_layout.reveal_cell
            || self.scroll_to && (self.new_task_row.is_some() || self.edit.is_some())
        {
            // A sizing pass may have a wider grid than the final layout.
            self.board_layout.reveal_cell = ui.ctx().will_discard();
            let column = self
                .edit
                .as_ref()
                .map(|editor| grid_column(&view, editor.column))
                .or_else(|| {
                    self.new_task_row
                        .as_ref()
                        .and_then(|draft| draft.focus.map(|(field, _)| grid_column(&view, field)))
                })
                .unwrap_or(self.board_layout.cursor_column.unwrap_or(1));
            let cell = grid.cell(header, column);
            let old = self.board_layout.table_offset;
            let new = if cell.left() < grid.left {
                old + cell.left() - grid.left
            } else if cell.right() > grid.edge() {
                old + cell.right() - grid.edge()
            } else {
                old
            };
            self.board_layout.table_offset = new.clamp(0.0, grid.max_offset());
            grid.shift(old, self.board_layout.table_offset);
        }
        let manual_dates = || {
            plan.task_rules
                .values()
                .filter_map(|rules| rules.manual.as_ref())
                .flat_map(|manual| {
                    [manual.date(false), manual.date(true)]
                        .into_iter()
                        .flatten()
                        .map(|at| at.date())
                })
        };
        let project_date = plan.finish_anchor.map_or(plan.start, |at| {
            schedule.start.map_or(at.date(), |start| start.date)
        });
        let chart_start = schedule
            .rows
            .iter()
            .filter(|row| row.scheduled)
            .map(|row| row.start.date)
            .chain(manual_dates())
            .chain(plan.finish_anchor.is_none().then_some(plan.start))
            .chain(plan.resources.status_date)
            .chain(
                schedule
                    .rows
                    .iter()
                    .filter_map(|row| row.deadline.map(|date| date.date())),
            )
            .chain(baselines.iter().flat_map(|(_, baseline)| {
                baseline
                    .tasks
                    .values()
                    .filter_map(|task| task.dates().map(|(start, _)| start.date()))
            }))
            .chain(interim_dates())
            .min()
            .unwrap_or(project_date);
        let chart_finish = schedule
            .rows
            .iter()
            .filter(|row| row.scheduled)
            .map(|row| row.finish.date)
            .chain(manual_dates())
            .chain(plan.finish_anchor.map(|at| at.date()))
            .chain(baselines.iter().flat_map(|(_, baseline)| {
                baseline
                    .tasks
                    .values()
                    .filter_map(|task| task.dates().map(|(_, finish)| finish.date()))
            }))
            .chain(plan.resources.status_date)
            .chain(
                schedule
                    .rows
                    .iter()
                    .filter_map(|row| row.deadline.map(|date| date.date())),
            )
            .chain(
                baselines
                    .iter()
                    .filter_map(|(_, baseline)| baseline.finish.map(|at| at.date())),
            )
            .chain(interim_dates())
            .max()
            .unwrap_or(chart_start);
        let chart_end = chart_finish
            .checked_add_days(Days::new(6))
            .unwrap_or(chart_finish);
        let span = (chart_end - chart_start).num_days() as f32;
        let mut pointer_zoom = None;
        let old_scale = self.scale;
        if chart_visible {
            let chart = Rect::from_min_max(pos2(chart_left, header.top()), body.right_bottom());
            if let Some((pointer, factor)) = table::wheel_zoom(ui, chart) {
                pointer_zoom = Some(pointer.x - chart_left);
                self.scale = (self.scale * factor).clamp(MIN_GANTT_SCALE, MAX_GANTT_SCALE);
            }
        }
        let mut collapse = self.board_layout.collapse;
        collapse.days |= collapse.hours;
        let viewport_days = (chart_width / self.scale).ceil() as u32;
        let compressed = collapse.days || collapse.hours;
        if compressed
            && !self.board_layout.working_axis.as_ref().is_some_and(|axis| {
                axis.matches(plan, chart_start, chart_finish, viewport_days, collapse)
            })
        {
            self.board_layout.working_axis = Some(Arc::new(WorkingAxis::new(
                plan,
                chart_start,
                chart_finish,
                viewport_days,
                collapse,
            )));
        }
        let axis = self
            .board_layout
            .working_axis
            .clone()
            .filter(|_| compressed);
        let minutes_per_day = MINUTES_PER_CALENDAR_DAY as f64;
        let projected_days = |days: f32| {
            axis.as_ref().map_or(days, |axis| {
                (axis.project(f64::from(days) * minutes_per_day) / minutes_per_day) as f32
            })
        };
        let wall_days = |days: f32| {
            axis.as_ref().map_or(days, |axis| {
                (axis.unproject(f64::from(days) * minutes_per_day) / minutes_per_day) as f32
            })
        };
        let displayed_span = axis.as_ref().map_or(span, |axis| {
            axis.shifts.last().map_or(0.0, |shift| {
                (shift.elapsed_end() as f64 / minutes_per_day) as f32
            })
        });
        let max_offset = (displayed_span - chart_width / self.scale).max(0.0);
        let mut offset = projected_days(self.timeline_offset);
        if let Some(x) = pointer_zoom {
            offset += x / old_scale - x / self.scale;
        }
        offset = offset.clamp(0.0, max_offset);
        if let Some(pointer) = ui
            .ctx()
            .pointer_hover_pos()
            .filter(|&pos| header.union(body).contains(pos))
        {
            if pointer.x < grid.edge() && grid.max_offset() > 0.0 {
                let delta = horizontal_wheel(ui);
                let old = self.board_layout.table_offset;
                self.board_layout.table_offset = (old - delta).clamp(0.0, grid.max_offset());
                grid.shift(old, self.board_layout.table_offset);
            } else if pointer.x >= chart_left && max_offset > 0.0 {
                offset = (offset - horizontal_wheel(ui) / self.scale).clamp(0.0, max_offset);
            }
        }
        self.timeline_offset = wall_days(offset);
        let timeline = Timeline {
            left: chart_left,
            right: if chart_visible {
                header.right()
            } else {
                chart_left
            },
            scale: self.scale,
            offset,
            start: chart_start,
            working_axis: axis.as_deref(),
        };
        self.board_layout.print_viewport = chart_visible
            .then(|| {
                timeline
                    .time_at(timeline.left)
                    .zip(timeline.time_at(timeline.right))
                    .map(|(from, through)| (from.date(), through.date()))
            })
            .flatten();
        paint_header(ui.painter(), header, &grid, &timeline, plan, &view);
        let mut visible = view.visible_columns();
        if let Some(change) = table::columns::drag(
            ui,
            &header_response,
            grid.columns[0],
            visible
                .iter()
                .map(|&index| grid.cell(header, index).width()),
            |delta| {
                self.board_layout.table_offset =
                    (self.board_layout.table_offset + delta).clamp(0.0, grid.max_offset())
            },
        ) {
            change.apply(&mut visible);
            let mut fields = visible.into_iter();
            next_view.column_order = view
                .ordered_columns()
                .into_iter()
                .map(|i| {
                    view.column_key(if view.includes_column(i) {
                        fields.next().unwrap()
                    } else {
                        i
                    })
                })
                .collect();
        }
        let gutter_header = Rect::from_min_max(header.min, pos2(grid.left, header.bottom()));
        table::paint_header_background(ui.painter(), gutter_header, palette);
        ui.painter().rect_filled(body, 0, palette.panel);
        if chart_visible {
            paint_timescale(ui.painter(), body, &timeline, plan, false);
        }
        let rows = self.gantt_rows();
        let indices: HashMap<_, _> = rows
            .iter()
            .enumerate()
            .map(|(row, &index)| (plan.tasks[index].id, row))
            .collect();
        let selected_row = self.selected.and_then(|id| indices.get(&id).copied());
        let new_row = rows.len();
        let mut display = DisplayRows::new(
            &self.gantt_rows_before_group_collapse(),
            &view.sheet,
            plan,
            schedule,
            self.baseline_slot,
            &self.board_layout.collapsed_groups,
        );
        let mut draft_depth = 0;
        if let Some(gap) = self.new_task_row.as_ref().and_then(|draft| draft.gap)
            && let Some(index) = plan.index(gap.anchor)
        {
            draft_depth = plan.tasks[index].depth;
            let at = if gap.after {
                let end = plan.subtree_end(index);
                rows.iter()
                    .rposition(|&i| (index..end).contains(&i))
                    .map(|i| i + 1)
            } else {
                indices.get(&gap.anchor).copied()
            };
            if let Some(at) = at.filter(|&at| at < new_row) {
                // Keep task row indices stable for links, bars and selection.
                let position = display.positions[at];
                let draft = display.entries.pop().unwrap();
                display.entries.insert(position, draft);
                for entry in &mut display.positions[at..new_row] {
                    *entry += 1;
                }
                display.positions[new_row] = position;
            }
        }
        let cursor_column = self.board_layout.cursor_column;
        let active_column = cursor_column.unwrap_or(1);
        let cursor_new = self.board_layout.cursor_new;
        let range = GridRange::new(
            self.board_layout.range_anchor,
            (
                if cursor_new {
                    new_row
                } else {
                    selected_row.unwrap_or(0)
                },
                active_column,
            ),
        );
        let focus_row = if self.new_task_row.is_some() || cursor_new {
            Some(new_row)
        } else {
            selected_row
        };
        let mut action = None;
        let mut group_action = None;
        let mut clicked_cell = None;
        let cell_editing_enabled = self.error.is_none()
            && self.help.is_none()
            && self.pending.is_none()
            && self.task_information.is_none()
            && self.task_splits.is_none()
            && self.baseline_tasks.is_none()
            && self.baseline_comparison.is_none()
            && self.recurring_task.is_none()
            && self.interim_dialog.is_none()
            && self.earned_value.is_none()
            && self.custom_fields.is_none()
            && self.comment.is_none()
            && self.categories.is_none()
            && self.colour.is_none()
            && self.bar_format.is_none();
        let editing_enabled = access.tasks.edit && cell_editing_enabled;
        let reorder_enabled = editing_enabled
            && view.sheet.sort.is_empty()
            && view.sheet.grouping_fields().next().is_none();
        let supports_schedule_risk = self.supports_schedule_risk();
        let row_height = ROW + saved_lanes.saturating_sub(1) as f32 * BASELINE_SPACING;
        let mut scroll = egui::ScrollArea::vertical()
            .id_salt("schedule-rows")
            .auto_shrink([false, false])
            .animated(self.new_task_row.is_none())
            .max_height(body_height)
            .min_scrolled_height(body_height);
        if self.scroll_to {
            if let Some(row) = focus_row {
                // Set the offset only when selection moves beyond the visible rows.
                let id = ui.make_persistent_id(Id::new("schedule-rows"));
                let offset = egui::scroll_area::State::load(ui.ctx(), id)
                    .map_or(0.0, |state| state.offset.y);
                let top = display.positions[row] as f32 * row_height;
                if top < offset || top + row_height > offset + body_height {
                    scroll = scroll.vertical_scroll_offset(if top < offset {
                        top
                    } else {
                        top + row_height - body_height
                    });
                }
            } else {
                scroll = scroll.vertical_scroll_offset(0.0);
            }
            self.scroll_to = false;
        }
        let mut insert = table::InsertButton::new(ui);
        let spacing = ui.spacing().item_spacing.y;
        ui.spacing_mut().item_spacing.y = 0.0;
        scroll.show_rows(ui, row_height, display.entries.len(), |ui, uncut| {
            let layout = RowLayout {
                origin: ui.cursor().top() - uncut.start as f32 * row_height,
                height: row_height,
                positions: &display.positions,
            };
            let clip = ui.clip_rect().intersect(body);
            let chart = ui.painter().with_clip_rect(timeline.clip(clip));
            let table_clip = grid.clip(clip);
            let reorder_bounds = Rect::from_min_max(body.min, pos2(grid.edge(), body.bottom()));
            let table = ui.painter().with_clip_rect(table_clip);
            let table_rows = ui.painter().with_clip_rect(reorder_bounds.intersect(clip));
            let mut reorder = table::reorder::Drag::new(ui, "task-reorder");
            if editing_enabled {
                let blank = ui.interact(clip, Id::new("gantt-blank-menu"), Sense::click());
                new_task_context_menu(&blank, &mut action);
            }
            for entry in uncut.clone() {
                let row = match &display.entries[entry] {
                    DisplayRow::Task(row) => *row,
                    DisplayRow::Group { key, label, count, work } => {
                        let rect = layout.display_rect(body, entry);
                        let left = Rect::from_min_max(rect.min, pos2(grid.edge(), rect.bottom()));
                        table_rows.rect_filled(left, 0.0, palette.panel);
                        table_rows.hline(left.x_range(), left.bottom(), Stroke::new(1.0_f32, palette.line));
                        let collapsed = self.board_layout.collapsed_groups.contains(key);
                        if ui.interact(left.intersect(table_clip), Id::new(("gantt-sheet-group", key)), Sense::click()).clicked() {
                            group_action = Some(key.clone());
                        }
                        let inset = table::reorder::HANDLE_WIDTH + (key.len() - 1) as f32 * 14.0;
                        let icon = left.left_center() + vec2(8.0 + inset, 0.0);
                        let points = if collapsed { [(-2.0, -3.0), (1.0, 0.0), (-2.0, 3.0)] }
                            else { [(-3.0, -1.0), (0.0, 2.0), (3.0, -1.0)] };
                        table.add(egui::Shape::line(points.into_iter().map(|(x, y)| icon + vec2(x, y)).collect(), Stroke::new(1.2_f32, palette.accent)));
                        table.text(
                            left.left_center() + vec2(18.0 + inset, 0.0), Align2::LEFT_CENTER,
                            format!("{label} · {count} tasks · {} work",
                                jacaplan_core::WorkDuration::from_minutes(*work).display_with_units(plan.work_time_units)),
                            FontId::proportional(12.0), palette.accent,
                        );
                        chart.hline(rect.x_range(), rect.bottom(), Stroke::new(1.0_f32, palette.line));
                        continue;
                    }
                };
                let rect = layout.rect(body, row);
                if editing_enabled && self.new_task_row.is_none() && row < new_row && ui.rect_contains_pointer(rect) {
                    insert.row(&grid, rect, row);
                }
                let selected = (selected_row.is_some() || self.board_layout.range_anchor.is_some())
                    && row < new_row && range.contains((row, active_column))
                    || row == new_row && (cursor_new || self.new_task_row.is_some());
                table::paint_row(&table_rows, Rect::from_min_max(rect.min, pos2(grid.edge(), rect.bottom())), palette, row, selected, true);
                if editing_enabled && let Some(&index) = rows.get(row) {
                    let task = &plan.tasks[index];
                    let handle = Rect::from_min_max(rect.min, pos2(grid.left, rect.bottom()));
                    reorder.handle(ui, table::reorder::handle_rect(handle), task.id, format!("Move task {}", task.name), reorder_enabled, || {
                        if selected_row.is_some() && !cursor_new {
                            rows[range.first.0..=range.last.0.min(new_row - 1)]
                                .iter().map(|&index| plan.tasks[index].id).collect()
                        } else {
                            Vec::new()
                        }
                    });
                }
                if selected {
                    chart.rect_filled(rect, 0, palette.chart_selection);
                }
                if saved_lanes > 1 {
                    chart.hline(rect.x_range(), rect.bottom(), Stroke::new(1.0_f32, palette.line));
                }
            }
            paint_links(&chart, &timeline, plan, schedule, (&rows, &indices), layout, &path_marks);
            if let Some(status) = plan.resources.status_date {
                let x = timeline.x(status);
                if (timeline.left..=timeline.right).contains(&x) {
                    chart.vline(x, clip.y_range(), Stroke::new(1.5_f32, palette.status_date));
                    ui.painter().with_clip_rect(timeline.clip(header)).text(
                        pos2(x + 3.0, header.top() + 2.0), Align2::LEFT_TOP, "Status date",
                        FontId::proportional(10.0), palette.status_date,
                    );
                }
            }
            for row in uncut.clone().filter_map(|entry| match display.entries[entry] {
                DisplayRow::Task(row) if row < new_row => Some(row),
                _ => None,
            }) {
                let task_index = rows[row];
                let task = &plan.tasks[task_index];
                let timing = &schedule.rows[task_index];
                let rect = layout.rect(body, row);
                let bar_y = layout.bar_y(row);
                let summary = plan.is_summary(task_index);
                if summary {
                    let gutter = Rect::from_min_max(rect.min, pos2(grid.left, rect.bottom()));
                    let collapsed = self.board_layout.collapsed.contains(&task.id);
                    if table::summary_toggle(ui, &table_rows, table::reorder::toggle_rect(gutter), Id::new(("summary-toggle", task.id)), collapsed).clicked() {
                        action = Some(Action::ToggleSummary(task.id));
                    }
                }
                let manual = plan.manual_schedule(task.id);
                let criticality = risk.and_then(|run| run.simulation.criticality.get(&task.id)).and_then(|count| count.percent());
                let mut collapsed_markers = Vec::new();
                let mut placeholder = None;
                if timing.scheduled {
                    let color = path_marks.iter().find_map(|(path, _, color)| {
                        path.tasks.contains(&task.id).then_some(*color)
                    });
                    let style = plan.bar_style(task.id);
                    let label = style.label.map(|label| bar_label_text(plan, schedule, task_index, label));
                    let bar_color = paint_bar(&chart, &timeline, timing, summary, bar_y, color, &style, label.as_deref());
                    collapsed_markers = collapsed_work_markers(&timeline, timing, bar_y);
                    for &marker in &collapsed_markers {
                        chart.rect(marker, 1, bar_color, Stroke::new(1.0_f32, bar_color), StrokeKind::Outside);
                    }
                    if let Some(percent) = criticality.filter(|&percent| percent > 0) {
                        let left = timeline.time_x(timing.start.datetime());
                        let right = timeline.time_x(timing.finish.datetime());
                        if right > left {
                            chart.line_segment([pos2(left, bar_y - 7.0), pos2(left + (right - left) * percent as f32 / 100.0, bar_y - 7.0)],
                                Stroke::new(2.0_f32, palette.critical));
                        }
                    }
                } else if timing.active && let Some(input) = manual {
                    placeholder = paint_placeholder(&chart, &timeline, input, project_date, bar_y, task.duration);
                }
                let task_interim = interim.and_then(|(_, saved)| saved.tasks.get(&task.id).copied());
                let interim_y = layout.baseline_y(row, baselines.len());
                layout.paint_saved_lanes(&chart, &timeline, row, task.id, &baselines, task_interim);
                paint_deadline(&chart, &timeline, timing, bar_y);
                let chart_click = ui.interact(
                    timeline.clip(rect).intersect(clip),
                    Id::new(("chart-task", task.id)),
                    if summary { Sense::click() } else { Sense::click_and_drag() },
                );
                if summary && self.board_layout.collapsed.contains(&task.id) {
                    for (date, milestones) in plan.milestone_rollups(schedule, task_index) {
                        let x = timeline.time_x(date);
                        if !(timeline.left..=timeline.right).contains(&x) { continue; }
                        let y = bar_y;
                        chart.add(egui::Shape::convex_polygon(
                            vec![pos2(x, y - 5.0), pos2(x + 5.0, y), pos2(x, y + 5.0), pos2(x - 5.0, y)],
                            palette.accent, Stroke::new(1.0_f32, palette.panel),
                        ));
                        if chart_click.hover_pos().is_some_and(|pointer| pointer.distance(pos2(x, y)) <= 7.0) {
                            let text = milestones.iter().map(|task| task.name.as_str()).collect::<Vec<_>>().join("\n");
                            chart_click.clone().on_hover_text(text);
                        }
                    }
                }
                if let Some(pointer) = chart_click.hover_pos() {
                    if collapsed_markers.iter().any(|marker| marker.expand(2.0).contains(pointer)) {
                        chart_click.clone().on_hover_text("Work extends into collapsed period");
                    } else if let Some((slot, _)) = interim
                        && (baselines.is_empty() || (pointer.y - interim_y).abs() < BASELINE_SPACING / 2.0)
                    {
                        chart_click.clone().on_hover_text(format!("{}\n{}", interim_name(slot), interim_variance(plan, timing, task_interim)));
                    } else if let Some((slot, baseline)) = baselines.iter().enumerate()
                        .find(|&(lane, _)| (layout.baseline_y(row, lane) - pointer.y).abs() < BASELINE_SPACING / 2.0)
                        .map(|(_, &baseline)| baseline)
                        .or(focus)
                    {
                        chart_click.clone().on_hover_text(format!("{}\n{}", baseline_name(slot), baseline_variance(plan, schedule, baseline, timing)));
                    }
                }
                if chart_click.secondary_clicked() {
                    self.board_layout.context_pause = chart_click.interact_pointer_pos()
                        .and_then(|point| timeline.time_at(point.x))
                        .map(|pause| (task.id, pause));
                    if selected_row.is_none() || !range.contains((row, active_column)) {
                        action.get_or_insert(Action::Select(task.id));
                    }
                }
                let can_split = timing.scheduled && !summary && !timing.duration.is_zero() && timing.remaining_start.is_some();
                let split_here = self.board_layout.context_pause
                    .filter(|(id, _)| *id == task.id && can_split)
                    .and_then(|(_, pause)| chart_split(timing, pause, pause.checked_add_signed(Duration::hours(1))?));
                let comment = plan.comments.get(&task.id);
                let menu_options = TaskMenuOptions {
                    has_comment: comment.is_some(),
                    can_edit_details,
                    can_edit: access.tasks.edit,
                    can_edit_timeline: access.timelines.read && access.timelines.edit && access.tasks.read,
                    can_split,
                    split_here,
                    series: plan.recurring_parent(task.id),
                    explicitly_inactive: plan.explicitly_inactive(task.id),
                    active: timing.active,
                    block: BlockAction::for_task(plan, schedule, task.id)
                        .map(|action| (action, action.available(access))),
                };
                task_context_menu(
                    &chart_click,
                    task.id,
                    None,
                    menu_options,
                    &plan.timeline,
                    &plan.categories,
                    &mut action,
                );
                let gesture = if editing_enabled && !summary && (timing.scheduled || placeholder.is_some()) {
                    self.board_layout.bar_gesture(
                        ui,
                        &chart_click,
                        &timeline,
                        timing,
                        selected_row == Some(row),
                        BarGeometry { y: bar_y, collapsed_markers: &collapsed_markers, placeholder },
                    )
                } else {
                    None
                };
                if let Some(gesture) = gesture {
                    action = Some(gesture);
                } else if chart_click.double_clicked() && !self.board_layout.split_tool() {
                    chart_click.request_focus();
                    action = Some(Action::Inspect(task.id));
                } else if chart_click.clicked() {
                    action = Some(Action::Select(task.id));
                }
                let mut font = plan.categories.font(task.id);
                font.bold |= summary;
                for index in (0..grid.column_count()).filter(|&index| grid.shows(index)) {
                    let mut cell = grid.cell(rect, index);
                    let calculation = view.custom_column(index)
                        .and_then(|field| schedule.calculated_custom_value(field, task.id.0));
                    let field = column_field(&view, index);
                    let column = editable_column(&view, index, plan, Some(task_index)).filter(|&column| {
                        calculation.is_none()
                            && crate::workspace::can_edit_column(access, column)
                            && (!gantt_fields::risk_input(column)
                                || (supports_schedule_risk && jacaplan_core::schedule_risk::task_profile_eligible(timing)))
                    });
                    let can_edit_cell = editing_enabled
                        || (cell_editing_enabled && column.is_some_and(gantt_fields::risk_input));
                    let active = !cursor_new && selected_row == Some(row) && index == active_column;
                    let whole_cell = cell;
                    if index == 1 {
                        cell.min.x += (task.depth as f32 * 17.0).min(cell.width() - 36.0);
                    }
                    if !cell.intersects(table_clip) {
                        continue;
                    }
                    if column.is_none() {
                        table::paint_read_only(&table, whole_cell, ui.visuals().dark_mode);
                    }
                    if let Some(field) = field && !crate::workspace::can_read_column(access, field) {
                        paint_label(&table, cell, "—", 12.0, palette.muted, true, 0.0);
                        continue;
                    }
                    let text = if !chart_visible && field == Some(Column::Duration) {
                        task.duration_input().display_with_units(plan.work_time_units).to_string()
                    } else {
                        gantt_cell_label(&view, &self.session, task_index, index, Some(risk_current), self.baseline_slot)
                    };
                    if let Some(field) = field && let Some(workspace) = &self.workspace {
                        use jacaplan_core::server_api::{PresenceMode, PresenceTarget};
                        let presence = crate::workspace::presence_column(field);
                        if let Some(peer) = workspace.participants.iter().find(|peer| {
                            matches!(peer.activity.target.map(PresenceTarget::basic),
                                Some(PresenceTarget::Task { task: id, column })
                                    if id == task.id && (column == Some(presence)
                                        || column.is_none() && field == Column::Name))
                        }) {
                            let color = if peer.activity.mode == PresenceMode::Editing { palette.accent } else { palette.muted };
                            table.rect_stroke(whole_cell.shrink(2.3), 1.0, Stroke::new(1.5_f32, color), StrokeKind::Inside);
                            table.circle_filled(pos2(whole_cell.right() - 5.0, whole_cell.top() + 5.0), 2.5, color);
                        }
                    }
                    let recurring_name = index == 1
                        && (recurring.contains(&task.id)
                            || plan.task_rules.get(&task.id).is_some_and(|rules| rules.recurring));
                    let name_inset = if recurring_name { 23.0 } else { 9.0 };
                    let date_cell = (timing.scheduled && matches!(index, 3 | 4)
                        && manual.is_none_or(|manual| {
                            let raw = if index == 3 { &manual.start } else { &manual.finish };
                            raw.is_empty() || manual.date(index == 4).is_some()
                        }))
                        .then(|| Rect::from_min_max(cell.min, pos2(cell.right(), cell.center().y + 4.0)));
                    let editor = self
                        .edit
                        .as_mut()
                        .filter(|editor| editor.id == task.id && Some(editor.column) == column);
                    if let Some(editor) = editor {
                        // The first click on a selected name already opened its editor.
                        let inspect = can_edit_cell
                            && editor.inspect_until.is_some_and(|until| {
                                editor.text == editor.original && ui.input(|input| {
                                    input.time <= until
                                        && input.pointer.button_double_clicked(egui::PointerButton::Primary)
                                        && input.pointer.interact_pos().is_some_and(|position|
                                            whole_cell.intersect(table_clip).contains(position))
                                })
                            });
                        let mut edit_cell = cell;
                        let text_size = if editor.column == Column::Name {
                            edit_cell.min.x = (edit_cell.min.x + name_inset - 9.0).min(edit_cell.max.x - 10.0);
                            14.0
                        } else {
                            12.0
                        };
                        let editor_font = FontId::proportional(crate::categories_dialog::row_font_size(&font, text_size));
                        let result = if inspect {
                            Some(Action::Inspect(task.id))
                        } else {
                            input(
                                ui,
                                edit_cell.intersect(table_clip),
                                editor,
                                can_edit_cell,
                                plan,
                                &gantt_fields::choices(plan, timing, editor.column),
                                editor_font,
                            )
                        };
                        if let Some(result) = result {
                            if matches!(result, Action::Commit) {
                                action.get_or_insert(result);
                            } else {
                                action = Some(result);
                            }
                        }
                    } else {
                        let response = table::cell_response(ui, whole_cell.intersect(table_clip),
                            gantt_cell_id(task.id, index), Sense::click_and_drag());
                        table::cell_access(&response,
                            &format!("Task {} · {}", task.id.0, column_name(plan, &view, index)), &text, active);
                        if column == Some(Column::Field(GanttField::RiskClass))
                            && !plan.schedule_risk.profiles.contains_key(&task.id)
                        {
                            response.clone().on_hover_text("Choose a class to model uncertainty. Use Task Information for custom limits.");
                        }
                        let dropdown = column.filter(|&field| can_edit_cell
                            && (gantt_fields::risk_input(field)
                                || active && (field == Column::Resources || !gantt_fields::choices(plan, timing, field).is_empty())));
                        let opened_dropdown = dropdown.is_some_and(|field| {
                            let editor_id = gantt_editor_id(task.id, field);
                            let arrow = table::dropdown::arrow(ui, whole_cell.intersect(table_clip), editor_id);
                            if gantt_fields::risk_input(field) || field == Column::Resources {
                                cell.max.x = (cell.max.x - table::dropdown::ARROW_WIDTH).max(cell.min.x);
                                let label = format!("Task {} · {} choices", task.id.0, column_name(plan, &view, index));
                                ui.ctx().accesskit_node_builder(arrow.id, |node| node.set_label(label));
                            }
                            if arrow.clicked() {
                                table::dropdown::open(ui, editor_id);
                                action = Some(Action::Edit(task.id, field, None));
                            }
                            arrow.clicked()
                        });
                        if response.drag_started_by(egui::PointerButton::Primary) {
                            response.request_focus();
                            self.board_layout.cell_drag = Some((task.id, index));
                        }
                        if !opened_dropdown && response.clicked() {
                            let cell_id = (task.id, index);
                            let pointer = response.interact_pointer_pos();
                            let extend = ui.input(|input| input.modifiers.shift);
                            let double = self.board_layout.previous_cell_click == Some(cell_id)
                                && response.double_clicked_by(egui::PointerButton::Primary);
                            if pointer.is_some() {
                                clicked_cell = Some(cell_id);
                            }
                            action = Some(match column {
                                Some(field) if can_edit_cell && !extend && pointer.is_some()
                                    && (double && field != Column::Name
                                        || !double && active && cursor_column.is_some()) =>
                                {
                                    Action::Edit(task.id, field, pointer)
                                }
                                None | Some(Column::Name) if double && !extend => {
                                    response.request_focus();
                                    Action::Inspect(task.id)
                                }
                                _ => Action::SelectCell(task.id, index, extend),
                            });
                        }
                        if response.secondary_clicked()
                            && (selected_row.is_none() || !range.contains((row, active_column)))
                        {
                            action.get_or_insert(Action::SelectCell(task.id, index, false));
                        }
                        task_context_menu(&response, task.id, column, TaskMenuOptions { split_here: None, ..menu_options }, &plan.timeline, &plan.categories, &mut action);
                        let date_conflict = timing.constraint_conflict && timing.constraint.is_some_and(|rule| {
                            index == if rule.kind.on_finish() { 4 } else { 3 }
                        });
                        let color = if !timing.active { palette.muted }
                        else if calculation == Some(&jacaplan_core::CalculatedField::OutOfRange)
                            || date_conflict || (index == 3 && timing.dependency_conflict)
                            || (index == 4 && timing.deadline_missed) { palette.critical_text }
                        else if (index == 3 && timing.manual_start) || (index == 4 && timing.manual_finish) { palette.accent }
                        else if index == 0 {
                            palette.muted
                        } else if index == 5 && !task.predecessors.is_empty() {
                            palette.accent
                        } else {
                            palette.ink
                        };
                        if index == 1 {
                            let display = match (timing.active, timing.mode) {
                                (false, _) => format!("{text} · Inactive"),
                                (true, TaskMode::Placeholder) => format!("{text} · Placeholder"),
                                (true, TaskMode::Manual) => format!("{text} · Manual"),
                                _ => text.clone(),
                            };
                            let display = if plan.backlog.blocks().contains(&task.id) {
                                format!("Time block · {display}")
                            } else { display };
                            if recurring_name {
                                table.text(pos2(cell.left() + 9.0, cell.center().y), Align2::LEFT_CENTER, "↻",
                                    FontId::proportional(12.0), palette.accent);
                            }
                            let styled_color = if color == palette.ink {
                                font.color.map_or(color, crate::categories_dialog::color32)
                            } else {
                                color
                            };
                            if !crate::gantt_text::paint_shaped(&table, cell, cell.left_center() + vec2(name_inset, 0.0),
                                crate::categories_dialog::row_font_size(&font, 14.0), &display, styled_color)
                            {
                                crate::categories_dialog::paint_row_label(&table, cell, &display, 14.0, color, false, name_inset, &font, palette.ink);
                            }
                            if let Some(comment) = comment {
                                crate::comments::paint_marker(&table, whole_cell, palette.critical);
                                ui.interact(
                                    crate::comments::marker_rect(whole_cell).intersect(table_clip),
                                    Id::new(("comment-marker", task.id)),
                                    Sense::hover(),
                                )
                                .on_hover_text(crate::comments::marker_hover(comment));
                            }
                        } else if let Some(date) = date_cell {
                            let point = if index == 3 {
                                timing.start
                            } else {
                                timing.finish
                            };
                            let split = cell.center().y;
                            let time = Rect::from_min_max(pos2(cell.left(), split - 4.0), cell.max);
                            crate::categories_dialog::paint_row_label(&table, date, &text, 12.0, color, true, 0.0, &font, palette.ink);
                            if !summary {
                                response.clone().on_hover_text(if manual.is_some() {
                                    "Enter a local date and time, or keep a planning note.".to_owned()
                                } else {
                                    format!(
                                        "Enter 25 Jan, Jan 25, {} or {}. Clear the cell to restore the automatic date.",
                                        crate::locale::get().short_date_example(),
                                        crate::locale::get().date_time_hint()
                                    )
                                });
                            }
                            crate::categories_dialog::paint_row_label(
                                &table, time, &crate::locale::get().time(point.time), 10.0,
                                palette.muted, true, 0.0, &font, palette.ink,
                            );
                        } else if let Some(field) = view.custom_column(index)
                            .filter(|field| plan.custom_fields[field].definition.indicators.is_some())
                            .filter(|_| calculation != Some(&jacaplan_core::CalculatedField::OutOfRange))
                        {
                            let icon = schedule.custom_indicator(plan, field, task.id.0);
                            if let Some(icon) = icon {
                                let (symbol, color) = crate::field_indicators::glyph(icon, palette);
                                paint_label(&table, cell, symbol, 15.0, color, true, 0.0);
                            }
                        } else if index == 5 && let Some(split) = text.find("BOM[") {
                            use crate::categories_dialog::{row_font_size, text_format};
                            let mut job = egui::text::LayoutJob::default();
                            let size = row_font_size(&font, 12.0);
                            if split != 0 {
                                job.append(&text[..split], 0.0, text_format(&font, size, color));
                            }
                            job.append(&text[split..], 0.0, text_format(&font, size, palette.muted));
                            let (at, galley) = table::label_layout(&table, cell, job, false, 9.0);
                            table.with_clip_rect(cell).galley(at, galley, color);
                        } else if view.task_column(index) == Some(GanttField::Mode) {
                            let inset = crate::mode_glyph::paint(&table, cell, timing.mode, palette);
                            crate::categories_dialog::paint_row_label(&table, cell, &text, 12.0, color, false, inset, &font, palette.ink);
                        } else {
                            crate::categories_dialog::paint_row_label(&table, cell, &text, 12.0, color, !matches!(index, 5 | 6), 9.0, &font, palette.ink);
                        }
                    }
                }
            }
            for index in (0..grid.column_count()).filter(|&index| grid.shows(index)) {
                let edge = grid.cell(header, index).right();
                table.vline(edge, clip.y_range(), Stroke::new(1.0_f32, palette.line));
            }
            if uncut.contains(&display.positions[new_row]) && access.tasks.edit {
                let rect = layout.rect(body, new_row);
                if let Some(draft) = &mut self.new_task_row {
                    let focus = if editing_enabled {
                        draft.focus.take()
                    } else {
                        None
                    };
                    for (index, column, placeholder) in NEW_TASK_INPUTS {
                        let mut cell = grid.cell(rect, index);
                        if column == Column::Name {
                            cell.min.x += (draft_depth as f32 * 17.0).min((cell.width() - 36.0).max(0.0));
                        }
                        if !grid.shows(index) || !cell.intersects(table_clip) {
                            continue;
                        }
                        let id = Id::new(("new-gantt-task", index));
                        let response = text_editor(
                            ui,
                            cell.intersect(table_clip),
                            id,
                            draft.text(column),
                            focus.filter(|(field, _)| *field == column).map(|(_, focus)| focus),
                            placeholder,
                            FontId::proportional(12.0),
                        );
                        if response.has_focus() {
                            table::paint_selection(&table, cell.intersect(table_clip), palette, false);
                        }
                        if editing_enabled && (response.has_focus() || response.lost_focus()) {
                            if ui.input(|input| input.key_pressed(Key::Enter)) {
                                let row = if ui.input(|input| input.modifiers.shift) { -1 } else { 1 };
                                action = Some(Action::StepEdit(row, 0));
                            } else if ui.input(|input| input.key_pressed(Key::Tab)) {
                                let backwards = ui.input(|input| input.modifiers.shift);
                                let fields: Vec<_> = view.visible_columns().into_iter()
                                    .filter_map(|i| NEW_TASK_INPUTS.iter().find(|(index,_,_)| *index==i).map(|&(_,field,_)| field)).collect();
                                let position = fields.iter().position(|&field| field == column).unwrap();
                                let offset = if backwards { fields.len() - 1 } else { 1 };
                                draft.focus = Some((
                                    fields[(position + offset) % fields.len()],
                                    table::EditFocus::SelectAll,
                                ));
                                self.board_layout.reveal_cell = true;
                                ui.ctx().request_repaint();
                            }
                        }
                    }
                } else {
                    for (index, column, placeholder) in [
                        (1, Column::Name, "New task name"),
                        (2, Column::Duration, "1d"),
                        (5, Column::Predecessors, "—"),
                    ] {
                        if !grid.shows(index) { continue; }
                        let cell = grid.cell(rect, index);
                        let response = ui.interact(
                            cell.intersect(table_clip),
                            Id::new(("blank-gantt-task", index)),
                            Sense::click(),
                        );
                        ui.ctx().accesskit_node_builder(response.id, |node| {
                            node.set_role(egui::accesskit::Role::Cell);
                            node.set_label(format!("New task · {}", column_name(plan, &view, index)));
                        });
                        if response.clicked() {
                            action = Some(Action::NewTask(column));
                        }
                        if editing_enabled {
                            new_task_context_menu(&response, &mut action);
                        }
                        paint_label(
                            &table,
                            cell,
                            placeholder,
                            12.0,
                            palette.muted,
                            index == 2,
                            9.0,
                        );
                    }
                    if grid.shows(0) {
                        paint_label(&table, grid.cell(rect, 0), "+", 14.0, palette.accent, true, 0.0);
                    }
                }
            }
            if (selected_row.is_some() || cursor_new)
                && range.last.0 <= new_row && range.last.1 < grid.column_count()
            {
                let first = grid.cell(layout.rect(body, range.first.0), range.first.1);
                let last = grid.cell(layout.rect(body, range.last.0), range.last.1);
                table::paint_selection(&table, first.union(last), palette, range.first != range.last);
            }
            ui.set_min_height(uncut.len() as f32 * row_height);
            if let Some(drop) = reorder.finish(ui, reorder_bounds, reorder_enabled, true, |selection, anchor, after, y| {
                plan.can_reorder_tasks(selection, anchor, after).then_some((anchor, after, y))
            }) {
                action = Some(Action::ReorderTasks(drop));
            }
            if let Some((start, column)) = self.board_layout.cell_drag {
                let pointer = ui.input(|input| input.pointer.clone());
                if let Some(point) = pointer.interact_pos()
                    && let Some(&anchor) = indices.get(&start)
                    && table_clip.is_positive()
                    && new_row > 0
                {
                    let y = point.y.clamp(clip.top(), clip.bottom());
                    let entry = ((y - layout.origin) / row_height) as usize;
                    let row = display.positions[..new_row].partition_point(|&position| position <= entry)
                        .saturating_sub(1).min(new_row - 1);
                    let task = plan.tasks[rows[row]].id;
                    let x = table_clip.clamp(point).x;
                    let target = grid.column_at(x).unwrap_or(column);
                    if pointer.primary_down() && point.x != x {
                        let offset = &mut self.board_layout.table_offset;
                        let next = (*offset + (point.x - x).clamp(-30.0, 30.0)).clamp(0.0, grid.max_offset());
                        if next != *offset {
                            *offset = next;
                            ui.ctx().request_repaint();
                        }
                    }
                    if selected_row != Some(row) || active_column != target || self.board_layout.range_anchor != Some((anchor, column)) {
                        action = Some(Action::DragCells(task, target, (anchor, column)));
                    }
                    if point.y > clip.bottom() {
                        ui.scroll_to_rect(layout.rect(body, (row + 1).min(new_row - 1)), Some(egui::Align::BOTTOM));
                    } else if point.y < clip.top() {
                        ui.scroll_to_rect(layout.rect(body, row.saturating_sub(1)), Some(egui::Align::TOP));
                    }
                }
                if !pointer.primary_down() {
                    self.board_layout.cell_drag = None;
                }
            }
        });
        if ui.input(|input| input.pointer.primary_released()) {
            self.board_layout.bar_drag = None;
        }
        ui.spacing_mut().item_spacing.y = spacing;
        paint_resize_handles(ui.painter(), &grid, header, body, &column_handles, &split);
        table::sheet_border(ui, header.union(body));
        if let Some(gap) = insert.show(ui, Id::new("gantt-rows")) {
            action = Some(Action::AddTaskAt(gap));
        }
        let (_, tracks) = ui.allocate_space(vec2(width, 15.0));
        horizontal_scrollbar(
            ui,
            grid.clip(tracks),
            &mut self.board_layout.table_offset,
            grid.max_offset(),
            grid.width,
            "Scroll task table",
        );
        let mut timeline_pixels = offset * self.scale;
        if horizontal_scrollbar(
            ui,
            timeline.clip(tracks),
            &mut timeline_pixels,
            max_offset * self.scale,
            chart_width,
            "Scroll timeline",
        ) {
            self.timeline_offset = wall_days(timeline_pixels / self.scale);
        }
        if open_custom_fields {
            self.open_custom_fields(FieldScope::Task);
            ui.ctx().request_repaint();
        }
        if next_view != self.board_layout.view && self.finish_edit() {
            let moved = self.board_layout.view.column_order != next_view.column_order;
            self.board_layout.view = next_view;
            self.board_layout.refresh_view();
            // Keep the drop location visible after dragging beyond the viewport.
            if moved {
                self.board_layout.reveal_cell = false;
            }
            ui.ctx().request_repaint();
        }
        if action.is_some() {
            ui.ctx().request_repaint();
        }
        if let Some(key) = group_action
            && self.finish_edit()
        {
            if !self.board_layout.collapsed_groups.remove(&key) {
                self.board_layout.collapsed_groups.insert(key);
            }
            self.board_layout.refresh_view();
            ui.ctx().request_repaint();
        }
        if ui.input(|input| input.pointer.button_clicked(egui::PointerButton::Primary)) {
            self.board_layout.previous_cell_click = clicked_cell;
        }
        match action {
            Some(Action::ToggleSummary(id)) => {
                if self.finish_edit() {
                    if !self.board_layout.collapsed.remove(&id) {
                        self.board_layout.collapsed.insert(id);
                    }
                    self.select(id, false);
                }
            }
            Some(Action::Select(id)) => {
                if self.finish_edit() {
                    self.board_layout.cursor_new = false;
                    self.select(id, false);
                }
            }
            Some(Action::DragCells(id, column, anchor)) => {
                if self.finish_edit() {
                    self.board_layout.cursor_column = Some(column);
                    self.select(id, false);
                    self.board_layout.range_anchor = Some(anchor);
                    ui.memory_mut(|memory| memory.request_focus(gantt_cell_id(id, column)));
                }
            }
            Some(Action::ReorderTasks(drop)) => {
                if self.finish_edit()
                    && self.command(Command::ReorderTasks {
                        tasks: drop.rows.clone(),
                        anchor: drop.anchor,
                        after: drop.after,
                    })
                {
                    if drop.after {
                        self.board_layout.collapsed.remove(&drop.anchor);
                    }
                    let plan = self.session.plan();
                    let rows = self.gantt_rows();
                    let mut selected = rows.iter().enumerate().filter_map(|(position, &index)| {
                        let id = plan.tasks[index].id;
                        drop.rows.contains(&id).then_some((position, id))
                    });
                    if let Some(first) = selected.next() {
                        let (_, id) = selected.next_back().unwrap_or(first);
                        let column = self.board_layout.column();
                        self.select(id, false);
                        self.board_layout.range_anchor = Some((first.0, column));
                        ui.memory_mut(|memory| memory.request_focus(gantt_cell_id(id, column)));
                    }
                }
            }
            Some(Action::Inspect(id)) => self.open_task_information(id, ui.ctx()),
            Some(Action::Block(action)) => self.run_block_action(action),
            Some(action @ (Action::AddTaskBelow(_) | Action::AddTaskAt(_))) => {
                let at = match action {
                    Action::AddTaskBelow(id) => indices[&id] + 1,
                    Action::AddTaskAt(at) => at,
                    _ => unreachable!(),
                };
                let plan = self.session.plan();
                let task = |row: usize| rows.get(row).map(|&i| plan.tasks[i].id);
                let gap = table::TaskGap::at(plan, task(at), at.checked_sub(1).and_then(task));
                if self.finish_edit() {
                    self.board_layout.view.columns[1] = true;
                    self.start_new_task_row(Column::Name);
                    if let Some(draft) = &mut self.new_task_row {
                        draft.gap = gap;
                    }
                }
            }
            Some(Action::AddTimeBlock(after)) => self.add_time_block_after(after),
            Some(Action::AddMilestone) => self.add(true),
            Some(Action::Recurring(series)) => {
                if self.finish_edit() {
                    self.open_recurring_task(series);
                }
            }
            Some(Action::Organize(id, change)) => {
                if self.finish_edit() {
                    let command = match change {
                        OrganizeAction::Indent => Some(self.task_outline_command(id, false)),
                        OrganizeAction::Outdent => Some(self.task_outline_command(id, true)),
                        OrganizeAction::Move { down } => Some(Command::Move { id, down }),
                        OrganizeAction::SetActive(active) => {
                            Some(Command::SetTaskActive { id, active })
                        }
                        OrganizeAction::Delete => {
                            let selected = self.gantt_row_selection();
                            self.confirm_task_deletions(if selected.contains(&id) {
                                selected
                            } else {
                                [id].into()
                            });
                            None
                        }
                    };
                    if let Some(command) = command {
                        self.command(command);
                    }
                }
            }
            Some(Action::AddTimeline(id, bar)) => self.add_task_to_timeline(id, bar),
            Some(Action::Comment(id)) => self.open_comment(id),
            Some(Action::DeleteComment(id)) => self.delete_comment(id),
            Some(Action::ToggleCategory(id, category, on)) => {
                self.toggle_task_category(vec![id], category, on);
            }
            Some(Action::ManageCategories) => self.open_categories(),
            Some(Action::Colour(id)) => self.open_colour(id),
            Some(Action::FormatBar(id)) => self.open_bar_format(id),
            Some(Action::Split(id)) => self.open_task_splits(id),
            Some(Action::StartSplit(id)) => {
                if self.finish_edit() {
                    self.select(id, false);
                    if !self.board_layout.split_tool() {
                        self.board_layout.toggle_split_tool();
                    }
                }
            }
            Some(Action::ApplyBar(id, change)) => {
                if self.finish_edit() {
                    let command = match change {
                        BarChange::PlaceManual { start, .. } => {
                            let plan = self.session.plan();
                            let Some((task, input)) = plan.index(id).and_then(|index| {
                                plan.manual_schedule(id)
                                    .map(|input| (&plan.tasks[index], input))
                            }) else {
                                return;
                            };
                            if input.date(false).is_some() || input.date(true).is_some() {
                                return;
                            }
                            match input.place(start, task.duration) {
                                Ok(placed) => Command::SetManualSchedule {
                                    id,
                                    schedule: Some(placed),
                                },
                                Err(error) => {
                                    self.error = Some(error.to_string());
                                    return;
                                }
                            }
                        }
                        BarChange::Move(start) => Command::MoveTaskBar { id, start },
                        BarChange::MoveSegment { index, at } => Command::MoveTaskSegment {
                            id,
                            segment: index,
                            start: at,
                        },
                        BarChange::Resize {
                            segment: Some(segment),
                            finish,
                            at,
                        } => Command::ResizeTaskSegment {
                            id,
                            segment,
                            finish,
                            at,
                        },
                        BarChange::Resize {
                            segment: None,
                            finish,
                            at,
                        } => Command::ResizeTaskBar { id, finish, at },
                        BarChange::Split(split) => {
                            let mut splits = self
                                .session
                                .plan()
                                .resources
                                .tasks
                                .get(&id)
                                .map(|task| task.planning.splits.clone())
                                .unwrap_or_default();
                            splits.push(split);
                            splits = merge_splits(splits);
                            Command::SetTaskSplits { id, splits }
                        }
                    };
                    if self.command(command) {
                        self.select(id, false);
                    }
                }
            }
            Some(Action::SelectCell(id, column, extend)) => {
                if self.finish_edit() {
                    let anchor = extend
                        .then(|| {
                            self.board_layout.range_anchor.or_else(|| {
                                self.selected
                                    .and_then(|id| indices.get(&id).copied())
                                    .map(|row| (row, self.board_layout.cursor_column.unwrap_or(1)))
                            })
                        })
                        .flatten();
                    self.board_layout.cursor_new = false;
                    self.board_layout.cursor_column = Some(column);
                    self.select(id, false);
                    self.board_layout.range_anchor = anchor;
                }
            }
            Some(Action::Edit(id, column, pointer)) => {
                if self.start_edit(id, column)
                    && let (Some(editor), Some(pointer)) = (&mut self.edit, pointer)
                {
                    editor.focus = Some(table::EditFocus::At(pointer));
                    if column == Column::Name {
                        let delay = ui
                            .ctx()
                            .options(|options| options.input_options.max_double_click_delay);
                        editor.inspect_until = Some(ui.input(|input| input.time) + delay);
                    }
                }
            }
            Some(Action::NewTask(column)) => {
                self.board_layout.cursor_new = true;
                self.board_layout.cursor_column = Some(grid_column(&view, column));
                self.start_new_task_row(column);
            }
            Some(Action::Commit) => {
                self.finish_edit();
            }
            Some(Action::StepEdit(row_step, column_step)) if self.finish_edit() => {
                let rows = self.gantt_rows();
                let plan = self.session.plan();
                let row = self
                    .selected
                    .and_then(|id| rows.iter().position(|&index| plan.tasks[index].id == id))
                    .unwrap_or(rows.len());
                self.move_gantt_cursor(
                    &rows,
                    (row, self.board_layout.column()),
                    (row_step, column_step),
                    false,
                );
            }
            _ => {}
        }
    }
}

pub(super) fn gantt_cell_id(task: TaskId, column: usize) -> Id {
    Id::new(("task-cell", task, column))
}

pub(super) fn gantt_editor_id(task: TaskId, column: Column) -> Id {
    Id::new(("edit-task", task, column))
}

fn input(
    ui: &mut Ui,
    cell: Rect,
    editor: &mut crate::EditCell,
    enabled: bool,
    plan: &Plan,
    choices: &[String],
    font: FontId,
) -> Option<Action> {
    let id = gantt_editor_id(editor.id, editor.column);
    let focus = enabled.then(|| editor.focus.take()).flatten();
    let step = enabled.then(|| table_keys::read_step(ui.ctx())).flatten();
    let autocomplete = editor.column != Column::Field(GanttField::RiskRange);
    if enabled
        && !ui.memory(|memory| memory.has_focus(id))
        && !ui.input(|input| input.pointer.any_pressed() || input.pointer.any_released())
    {
        ui.memory_mut(|memory| memory.request_focus(id));
    }
    let hint = match editor.column {
        Column::Predecessors => "2; BOM[1.1, 3]",
        Column::Field(
            GanttField::Deadline
            | GanttField::ConstraintDate
            | GanttField::ActualStart
            | GanttField::ActualFinish,
        ) => crate::locale::get().date_hint(),
        Column::Field(GanttField::Successors) => "IDs, e.g. 4FS",
        _ => "",
    };
    let (response, picked, keep_editing) = if editor.column == Column::Resources && enabled {
        let result = table::resource_picker::edit(
            ui,
            cell,
            id,
            &mut editor.text,
            table::resource_picker::Field::Assignments(plan, None),
            table::resource_picker::Cell { focus, font, step },
        );
        (result.response, result.picked, result.keep_editing)
    } else if choices.is_empty() {
        (
            text_editor(ui, cell, id, &mut editor.text, focus, hint, font),
            false,
            false,
        )
    } else {
        let result = table::dropdown::edit(
            ui,
            cell,
            id,
            &mut editor.text,
            choices,
            table::dropdown::EditOptions {
                focus,
                autocomplete,
                font,
            },
        );
        (result.response, result.picked, result.keep_editing)
    };
    if !enabled {
        return None;
    }
    if picked && step.is_none() {
        Some(Action::Commit)
    } else if let Some((row, column)) = step {
        if autocomplete {
            table::dropdown::complete(&mut editor.text, choices);
        }
        Some(Action::StepEdit(row, column))
    } else if !keep_editing && response.lost_focus() {
        Some(Action::Commit)
    } else {
        None
    }
}

pub(super) fn focused_new_task_input(ctx: &egui::Context) -> Option<Column> {
    ctx.memory(|memory| {
        NEW_TASK_INPUTS.iter().find_map(|&(index, column, _)| {
            memory
                .has_focus(Id::new(("new-gantt-task", index)))
                .then_some(column)
        })
    })
}

fn text_editor(
    ui: &mut Ui,
    cell: Rect,
    id: Id,
    text: &mut String,
    focus: Option<table::EditFocus>,
    hint: &str,
    font: FontId,
) -> Response {
    if focus.is_some() {
        ui.memory_mut(|memory| memory.request_focus(id));
    }
    ui.put(cell.shrink2(vec2(4.0, 0.0)), |ui: &mut Ui| {
        let mut output = table::cell_editor(
            ui,
            text,
            id,
            vec2(cell.width() - 8.0, cell.height()),
            font,
            egui::Margin::symmetric(5, 0),
            hint,
        );
        if let Some(focus) = focus {
            focus.place(&mut output, text, ui.ctx());
        }
        output.response
    })
}

#[derive(Clone, Copy)]
struct TaskMenuOptions {
    has_comment: bool,
    can_edit: bool,
    can_edit_timeline: bool,
    can_edit_details: bool,
    can_split: bool,
    split_here: Option<TaskSplit>,
    series: Option<TaskId>,
    explicitly_inactive: bool,
    active: bool,
    block: Option<(BlockAction, bool)>,
}

fn new_task_context_menu(response: &Response, action: &mut Option<Action>) {
    menu::context(response, |ui| {
        for (label, selected) in [
            ("Add task…", Action::NewTask(Column::Name)),
            ("Add milestone", Action::AddMilestone),
            ("Add time block…", Action::AddTimeBlock(None)),
            ("New recurring task…", Action::Recurring(None)),
        ] {
            if menu::item(ui, label).clicked() {
                *action = Some(selected);
                ui.close();
            }
        }
    });
}

fn column_picker_menu(
    ui: &mut Ui,
    plan: &Plan,
    next: &mut GanttView,
    open_custom_fields: &mut bool,
    writable: bool,
    local_project: bool,
    show_custom_fields: bool,
) {
    if show_custom_fields && menu::item_with(ui, "Custom fields…", writable, None, false).clicked()
    {
        *open_custom_fields = true;
        ui.close();
    }
    if !next.column_order.is_empty() && menu::item(ui, "Reset column order").clicked() {
        next.column_order.clear();
        ui.close();
    }
    menu::divider(ui);
    egui::ScrollArea::vertical()
        .id_salt("gantt-columns-list")
        .max_height(360.0)
        .show(ui, |ui| {
            column_choices(
                ui,
                plan,
                &mut next.columns,
                &mut next.task_columns,
                &mut next.custom_columns,
                local_project,
            );
        });
}

fn task_context_menu(
    response: &Response,
    task: TaskId,
    column: Option<Column>,
    options: TaskMenuOptions,
    timeline: &[jacaplan_core::TimelineBar],
    categories: &Categories,
    action: &mut Option<Action>,
) {
    menu::context(response, |ui| {
        let mut chosen = None;
        if menu::item_with(
            ui,
            "Task information",
            true,
            Some(ui.ctx().format_shortcut(&crate::TASK_INFORMATION)),
            false,
        )
        .clicked()
        {
            chosen = Some(Action::Inspect(task));
        }
        if let Some(column) = column
            && menu::item(ui, "Edit cell").clicked()
        {
            chosen = Some(Action::Edit(task, column, None));
        }
        if options.can_edit {
            if menu::item(ui, "Add task below").clicked() {
                chosen = Some(Action::AddTaskBelow(task));
            }
            if menu::item(ui, "Add time block…").clicked() {
                chosen = Some(Action::AddTimeBlock(Some(task)));
            }
            menu::submenu(ui, "Organize", |ui| {
                if menu::item(ui, "New recurring task…").clicked() {
                    chosen = Some(Action::Recurring(None));
                }
                if menu::item_with(
                    ui,
                    "Edit recurring task…",
                    options.series.is_some(),
                    None,
                    false,
                )
                .clicked()
                {
                    chosen = Some(Action::Recurring(options.series));
                }
                menu::divider(ui);
                for (label, key, action) in [
                    ("Indent", Key::ArrowRight, OrganizeAction::Indent),
                    ("Outdent", Key::ArrowLeft, OrganizeAction::Outdent),
                    (
                        "Move up",
                        Key::ArrowUp,
                        OrganizeAction::Move { down: false },
                    ),
                    (
                        "Move down",
                        Key::ArrowDown,
                        OrganizeAction::Move { down: true },
                    ),
                ] {
                    let shortcut = menu::shortcut(ui.ctx(), Modifiers::ALT, key);
                    if menu::item_with(ui, label, true, Some(shortcut), false).clicked() {
                        chosen = Some(Action::Organize(task, action));
                    }
                }
                menu::divider(ui);
                let label = if options.explicitly_inactive {
                    "Reactivate task"
                } else {
                    "Inactivate task"
                };
                if menu::item_with(
                    ui,
                    label,
                    options.explicitly_inactive || options.active,
                    None,
                    false,
                )
                .clicked()
                {
                    chosen = Some(Action::Organize(
                        task,
                        OrganizeAction::SetActive(options.explicitly_inactive),
                    ));
                }
                let shortcut = menu::shortcut(ui.ctx(), Modifiers::NONE, Key::Delete);
                if menu::item_with(ui, "Delete task", true, Some(shortcut), true).clicked() {
                    chosen = Some(Action::Organize(task, OrganizeAction::Delete));
                }
            });
        }
        let shortcut = menu::shortcut(ui.ctx(), Modifiers::NONE, Key::Delete);
        if menu::item_with(ui, "Delete", options.can_edit, Some(shortcut), true).clicked() {
            chosen = Some(Action::Organize(task, OrganizeAction::Delete));
        }
        if let Some((block, enabled)) = options.block
            && menu::item_with(ui, block.label(), enabled, None, false).clicked()
        {
            chosen = Some(Action::Block(block));
        }
        if menu::item_with(
            ui,
            if options.has_comment && !options.can_edit_details {
                "View comment…"
            } else if options.has_comment {
                "Edit comment…"
            } else {
                "Add comment…"
            },
            options.can_edit_details || options.has_comment,
            None,
            false,
        )
        .on_disabled_hover_text("Task comments require task editing access and server support.")
        .clicked()
        {
            chosen = Some(Action::Comment(task));
        }
        if options.has_comment
            && menu::item_with(ui, "Delete comment", options.can_edit_details, None, true).clicked()
        {
            chosen = Some(Action::DeleteComment(task));
        }
        if timeline.len() > 1 {
            ui.add_enabled_ui(options.can_edit_timeline, |ui| {
                menu::submenu(ui, "Add to timeline", |ui| {
                    for (index, bar) in timeline.iter().enumerate() {
                        if menu::item_with(
                            ui,
                            &bar.name,
                            !bar.entries.contains_key(&task),
                            None,
                            false,
                        )
                        .clicked()
                        {
                            chosen = Some(Action::AddTimeline(task, index));
                        }
                    }
                });
            });
        } else if menu::item_with(
            ui,
            "Add to timeline",
            options.can_edit_timeline
                && timeline
                    .first()
                    .is_none_or(|bar| !bar.entries.contains_key(&task)),
            None,
            false,
        )
        .clicked()
        {
            chosen = Some(Action::AddTimeline(task, 0));
        }
        ui.add_enabled_ui(options.can_edit_details, |ui| {
            if menu::item(ui, "Format bar…").clicked() {
                chosen = Some(Action::FormatBar(task));
            }
            if menu::item(ui, "Colour and category…").clicked() {
                chosen = Some(Action::Colour(task));
            }
        });
        ui.add_enabled_ui(
            options.can_edit_details || !categories.list.is_empty(),
            |ui| {
                menu::submenu(ui, "Categories", |ui| {
                    for category in &categories.list {
                        let mut on = categories.has(task, category.id);
                        if ui
                            .add_enabled_ui(options.can_edit_details, |ui| {
                                menu::check(ui, &mut on, &category.name)
                            })
                            .inner
                            .clicked()
                        {
                            chosen = Some(Action::ToggleCategory(task, category.id, on));
                        }
                    }
                    if !categories.list.is_empty() {
                        menu::divider(ui);
                    }
                    if menu::item_with(
                        ui,
                        "Manage categories…",
                        options.can_edit_details,
                        None,
                        false,
                    )
                    .clicked()
                    {
                        chosen = Some(Action::ManageCategories);
                    }
                });
            },
        );
        if options.can_split && options.can_edit {
            menu::divider(ui);
            if let Some(split) = options.split_here
                && menu::item(ui, "Split here").clicked()
            {
                chosen = Some(Action::ApplyBar(task, BarChange::Split(split)));
            }
            if menu::item(ui, "Split on chart").clicked() {
                chosen = Some(Action::StartSplit(task));
            }
            if menu::item(ui, "Edit splits…").clicked() {
                chosen = Some(Action::Split(task));
            }
        }
        if chosen.is_some() {
            *action = chosen;
            ui.close();
        }
    });
}

fn merge_splits(mut splits: Vec<TaskSplit>) -> Vec<TaskSplit> {
    splits.sort_unstable();
    let mut merged = Vec::<TaskSplit>::new();
    for split in splits {
        if let Some(previous) = merged
            .last_mut()
            .filter(|previous| previous.resume >= split.pause)
        {
            previous.resume = previous.resume.max(split.resume);
        } else {
            merged.push(split);
        }
    }
    merged
}

fn selected_columns(view: &GanttView, range: GridRange) -> Vec<usize> {
    let visible = view.visible_columns();
    let pos = |column| visible.iter().position(|&i| i == column).unwrap_or(0);
    let a = pos(range.first.1);
    let b = pos(range.last.1);
    visible[a.min(b)..=a.max(b)].to_vec()
}

pub(super) fn grid_column(view: &GanttView, column: Column) -> usize {
    match column {
        Column::Name => 1,
        Column::Duration => 2,
        Column::Start => 3,
        Column::Finish => 4,
        Column::Predecessors => 5,
        Column::Resources => 6,
        Column::Progress => 7,
        Column::Field(field) => view
            .task_columns
            .iter()
            .position(|column| column.field == field)
            .map_or(1, |index| view.first_task_column() + index),
        Column::Custom(field) => view
            .custom_columns
            .iter()
            .position(|column| column.field == field)
            .map_or(1, |index| GANTT_COLUMNS + index),
    }
}

fn column_field(view: &GanttView, index: usize) -> Option<Column> {
    match index {
        1 => Some(Column::Name),
        2 => Some(Column::Duration),
        3 => Some(Column::Start),
        4 => Some(Column::Finish),
        5 => Some(Column::Predecessors),
        6 => Some(Column::Resources),
        7 => Some(Column::Progress),
        _ => view
            .custom_column(index)
            .map(Column::Custom)
            .or_else(|| view.task_column(index).map(Column::Field)),
    }
}

fn editable_column(
    view: &GanttView,
    column: usize,
    plan: &Plan,
    row: Option<usize>,
) -> Option<Column> {
    column_field(view, column).filter(|&field| match row {
        Some(row) => crate::task_cell_editable(plan, row, field),
        None => matches!(
            field,
            Column::Name | Column::Duration | Column::Predecessors
        ),
    })
}

fn gantt_cell_label(
    view: &GanttView,
    session: &jacaplan_core::Session,
    row: usize,
    column: usize,
    risk_current: Option<bool>,
    baseline_slot: u8,
) -> String {
    let plan = session.plan();
    let schedule = session.schedule();
    let task = &plan.tasks[row];
    if let Some(field) = view.task_column(column) {
        let value = if field.is_risk_result() {
            gantt_fields::risk_result_text(plan, task.id, field, risk_current)
        } else {
            gantt_fields::text(session, row, field, false, baseline_slot)
        };
        return if value.is_empty() {
            "—".into()
        } else {
            value
        };
    }
    if let Some(field) = view.custom_column(column) {
        if matches!(
            schedule.calculated_custom_value(field, task.id.0),
            Some(jacaplan_core::CalculatedField::OutOfRange)
        ) {
            return "#Error".into();
        }
        return schedule
            .custom_value(plan, field, task.id.0)
            .map_or_else(|| "—".into(), ToString::to_string);
    }
    let timing = &schedule.rows[row];
    if let Some(manual) = plan.manual_schedule(task.id)
        && let Some(field) = column_field(view, column)
        && let Some(value) = manual_cell_text(manual, field)
        && (!timing.scheduled
            || !value.is_empty()
                && match field {
                    Column::Duration => manual.task_duration().is_none(),
                    Column::Start | Column::Finish => {
                        manual.date(field == Column::Finish).is_none()
                    }
                    _ => false,
                })
    {
        return if value.is_empty() {
            "—".into()
        } else {
            value.to_owned()
        };
    }
    match column {
        0 => task.id.to_string(),
        1 => task.name.clone(),
        2 => if timing.scheduled {
            timing.duration_input()
        } else {
            task.duration_input()
        }
        .display_with_units(plan.work_time_units)
        .to_string(),
        3 | 4 | 7 | 9 if !timing.scheduled => "—".into(),
        3 => crate::locale::get().short_date(timing.start.date),
        4 => crate::locale::get().short_date(timing.finish.date),
        5 => {
            let text = gantt_predecessor_text(session, task);
            if text.is_empty() { "—".into() } else { text }
        }
        6 => {
            let names = gantt_fields::resource_text(plan, task.id, false);
            if names.is_empty() {
                "—".into()
            } else {
                names
            }
        }
        7 => format!("{}%", timing.percent_complete),
        8 => timing.slack_duration().map_or("—".into(), |slack| {
            let sign = if timing.negative_slack { "−" } else { "" };
            format!("{sign}{}", slack.display_with_units(plan.work_time_units))
        }),
        9 => crate::resources::money(
            schedule
                .resources
                .task_totals
                .get(&task.id)
                .map_or(0, |total| total.1),
            &plan.resources.currency,
        ),
        _ => unreachable!("a visible Gantt column"),
    }
}

enum DisplayRow {
    Task(usize),
    Group {
        key: crate::sheet_view::GroupKey,
        label: String,
        count: usize,
        work: u64,
    },
}

struct DisplayRows {
    entries: Vec<DisplayRow>,
    positions: Vec<usize>,
}

impl DisplayRows {
    fn new(
        rows: &[usize],
        view: &jacaplan_core::SheetView,
        plan: &Plan,
        schedule: &Schedule,
        baseline_slot: u8,
        collapsed: &BTreeSet<crate::sheet_view::GroupKey>,
    ) -> Self {
        use crate::sheet_view::GroupedRow;
        let mut display = Self {
            entries: Vec::with_capacity(rows.len() + 1),
            positions: Vec::with_capacity(rows.len() + 1),
        };
        let groups = crate::sheet_view::grouped_rows(
            rows.iter().map(|&index| {
                (
                    index,
                    view.task_groups(plan, schedule, index, baseline_slot),
                    (!plan.is_summary(index)).then(|| {
                        schedule
                            .resources
                            .task_totals
                            .get(&plan.tasks[index].id)
                            .map_or(0, |total| total.0.minutes())
                    }),
                )
            }),
            collapsed,
        );
        for row in groups {
            let entry = match row {
                GroupedRow::Data(_) => {
                    let row = display.positions.len();
                    display.positions.push(display.entries.len());
                    DisplayRow::Task(row)
                }
                GroupedRow::Group {
                    key,
                    label,
                    count,
                    work,
                } => DisplayRow::Group {
                    key,
                    label,
                    count,
                    work,
                },
            };
            display.entries.push(entry);
        }
        let new_row = display.positions.len();
        display.positions.push(display.entries.len());
        display.entries.push(DisplayRow::Task(new_row));
        display
    }
}

#[derive(Clone, Copy)]
struct RowLayout<'a> {
    origin: f32,
    height: f32,
    positions: &'a [usize],
}

impl RowLayout<'_> {
    fn bar_y(self, row: usize) -> f32 {
        self.origin + self.positions[row] as f32 * self.height + ROW / 2.0
    }

    fn baseline_y(self, row: usize, lane: usize) -> f32 {
        self.bar_y(row) + BASELINE_Y + lane as f32 * BASELINE_SPACING
    }

    fn paint_saved_lanes(
        self,
        chart: &Painter,
        timeline: &Timeline,
        row: usize,
        task: TaskId,
        baselines: &[(u8, &jacaplan_core::Baseline)],
        task_interim: Option<jacaplan_core::InterimDates>,
    ) {
        let palette = Palette::current(chart.ctx());
        for (lane, &(slot, baseline)) in baselines.iter().enumerate() {
            if let Some(saved) = baseline.tasks.get(&task)
                && let Some(range) = saved.dates()
            {
                paint_saved_dates(
                    chart,
                    timeline,
                    range,
                    &saved.splits,
                    self.baseline_y(row, lane),
                    palette.baseline[usize::from(slot)],
                );
            }
        }
        let interim_y = self.baseline_y(row, baselines.len());
        if let Some(saved) = task_interim {
            if let Some(range) = saved.range() {
                paint_saved_dates(chart, timeline, range, &[], interim_y, palette.interim);
            } else {
                for at in [saved.start, saved.finish].into_iter().flatten() {
                    let x = timeline.time_x(at);
                    chart.line_segment(
                        [pos2(x, interim_y - 3.0), pos2(x, interim_y + 3.0)],
                        Stroke::new(2.0_f32, palette.interim),
                    );
                }
            }
        }
    }

    fn rect(self, body: Rect, row: usize) -> Rect {
        self.display_rect(body, self.positions[row])
    }

    fn display_rect(self, body: Rect, row: usize) -> Rect {
        Rect::from_min_size(
            pos2(body.left(), self.origin + row as f32 * self.height),
            vec2(body.width(), self.height),
        )
    }
}

fn paint_deadline(chart: &Painter, timeline: &Timeline, timing: &Timing, bar_y: f32) {
    let palette = Palette::current(chart.ctx());
    if let Some(deadline) = timing.deadline.filter(|_| timing.scheduled) {
        let x = timeline.time_x(deadline);
        let y = bar_y - 12.0;
        let color = if timing.finish.datetime() > deadline {
            palette.unsaved
        } else {
            palette.accent
        };
        chart.add(Shape::convex_polygon(
            vec![
                pos2(x - 4.0, y - 4.0),
                pos2(x + 4.0, y - 4.0),
                pos2(x, y + 2.0),
            ],
            color,
            Stroke::NONE,
        ));
        chart.line_segment(
            [pos2(x, y + 2.0), pos2(x, y + 7.0)],
            Stroke::new(1.0_f32, color),
        );
    }
}

fn legend_mark(ui: &mut Ui, label: &str, color: Color32) {
    ui.horizontal(|ui| {
        let (mark, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
        ui.painter().rect_filled(mark, 2, color);
        ui.label(egui::RichText::new(label).size(12.0).weak());
    });
}

fn column_name<'a>(plan: &'a Plan, view: &GanttView, column: usize) -> &'a str {
    COLUMN_LABELS
        .get(column)
        .copied()
        .or_else(|| view.task_column(column).map(gantt_fields::label))
        .or_else(|| {
            let field = view.custom_column(column)?;
            plan.custom_fields
                .get(&field)
                .map(|field| field.definition.name.as_str())
        })
        .unwrap_or("")
}

fn paint_header(
    painter: &Painter,
    header: Rect,
    grid: &Grid,
    timeline: &Timeline,
    plan: &Plan,
    view: &GanttView,
) {
    let palette = Palette::current(painter.ctx());
    table::paint_header_background(painter, header, palette);
    let table = painter.with_clip_rect(grid.clip(header));
    for column in 0..grid.column_count() {
        if !grid.shows(column) {
            continue;
        }
        table::paint_header_label(
            &table,
            grid.cell(header, column),
            palette,
            column_name(plan, view, column),
            matches!(column, 0 | 2 | 3 | 4),
        );
    }
    paint_timescale(painter, header, timeline, plan, true);
    painter.hline(
        header.x_range(),
        header.bottom(),
        Stroke::new(1.0_f32, palette.line),
    );
}

fn paint_resize_handles(
    painter: &Painter,
    grid: &Grid,
    header: Rect,
    body: Rect,
    columns: &[Response],
    split: &Response,
) {
    let palette = Palette::current(painter.ctx());
    let active = |handle: &Response| handle.hovered() || handle.dragged() || handle.has_focus();
    let table = painter.with_clip_rect(grid.clip(header));
    for (column, handle) in (0..grid.column_count())
        .filter(|&column| grid.shows(column))
        .zip(columns)
    {
        table::paint_column_resize(&table, grid.cell(header, column), handle, palette);
    }
    let divider = Rect::from_min_max(
        pos2(grid.edge(), header.top()),
        pos2(grid.edge() + DIVIDER, body.bottom()),
    );
    let highlighted = active(split);
    painter.rect_filled(
        divider,
        0,
        if highlighted {
            palette.cell_selection
        } else {
            palette.stripe
        },
    );
    let x = divider.center().x;
    painter.vline(
        x,
        divider.y_range(),
        Stroke::new(
            1.0_f32,
            if highlighted {
                palette.accent
            } else {
                palette.line
            },
        ),
    );
    let grip = Rect::from_center_size(pos2(x, header.center().y), vec2(4.0, 19.0));
    painter.rect_filled(
        grip,
        2,
        if highlighted {
            palette.accent
        } else {
            palette.muted
        },
    );
}

fn paint_timescale(painter: &Painter, rect: Rect, timeline: &Timeline, plan: &Plan, header: bool) {
    use CalendarPeriod::*;
    let palette = Palette::current(painter.ctx());
    let painter = painter.with_clip_rect(timeline.clip(rect));
    let (minor, mut major) = timeline.timescale();
    let hours = timeline.hours_per_tick();
    if hours.is_some() {
        major = Day;
    }
    let span = |start, end| {
        egui::Rangef::new(
            timeline.x(start).max(timeline.left),
            timeline.x(end).min(timeline.right),
        )
    };
    let collapse = timeline
        .working_axis
        .map_or(Collapse::default(), |axis| axis.collapse);
    if matches!(minor, Day | Week) {
        for (date, end) in timeline.periods(Day) {
            let shade = |left, right| {
                if left >= right {
                    return;
                }
                painter.rect_filled(
                    Rect::from_min_max(pos2(left, rect.top()), pos2(right, rect.bottom())),
                    0,
                    if plan.calendar.holidays.contains_key(&date) {
                        palette.holiday
                    } else {
                        palette.nonworking
                    },
                );
            };
            if hours.is_some() {
                let mut minute = 0;
                for shift in plan.project_shifts(date) {
                    let start = u32::from(shift.start);
                    if minute < start {
                        shade(
                            timeline.minute_x(date, minute),
                            timeline.minute_x(date, start),
                        );
                    }
                    minute = u32::from(shift.finish);
                }
                if u64::from(minute) < MINUTES_PER_CALENDAR_DAY {
                    shade(timeline.minute_x(date, minute), timeline.x(end));
                }
            } else if !plan.project_is_working(date) {
                shade(timeline.x(date), timeline.x(end));
            }
        }
    }
    if let Some(hours) = hours {
        let step = hours * 60;
        for (date, _) in timeline.periods(Day) {
            for shift in collapse.shifts(plan, date) {
                let mut minute = u32::from(shift.start);
                let finish = u32::from(shift.finish);
                while minute < finish {
                    let next = ((minute / step + 1) * step).min(finish);
                    let x = timeline.minute_x(date, minute);
                    let end = timeline.minute_x(date, next);
                    if x < timeline.right && end > timeline.left {
                        painter.vline(x, rect.y_range(), Stroke::new(1.0_f32, palette.day_line));
                        if header {
                            let label = format!("{:02}:{:02}", minute / 60, minute % 60);
                            let galley = painter.layout_no_wrap(
                                label,
                                FontId::proportional(12.0),
                                palette.ink,
                            );
                            let visible =
                                egui::Rangef::new(x.max(timeline.left), end.min(timeline.right));
                            if visible.span() >= galley.size().x {
                                let at = pos2(visible.center(), rect.bottom() - 15.0)
                                    - galley.size() / 2.0;
                                painter.galley(at, galley, palette.ink);
                            }
                        }
                    }
                    minute = next;
                }
            }
        }
    }
    for (date, end) in timeline.periods(minor).filter(|_| hours.is_none()) {
        if collapse.days && timeline.x(date) == timeline.x(end) {
            continue;
        }
        let line = if minor == Day && date.weekday() == Weekday::Mon {
            palette.line
        } else {
            palette.day_line
        };
        painter.vline(timeline.x(date), rect.y_range(), Stroke::new(1.0_f32, line));
        if header {
            let label = match minor {
                Day if timeline.scale >= 32.0 => date.format("%d").to_string(),
                Day | Week => date.day().to_string(),
                Month => date.format("%b").to_string(),
                Quarter => format!("Q{}", date.month0() / 3 + 1),
                Year => date.year().to_string(),
            };
            let color = if minor == Day && plan.calendar.holidays.contains_key(&date) {
                palette.critical
            } else {
                palette.ink
            };
            let galley = painter.layout_no_wrap(label, FontId::proportional(12.0), color);
            let visible = span(date, end);
            if visible.span() >= galley.size().x {
                let at = pos2(visible.center(), rect.bottom() - 15.0) - galley.size() / 2.0;
                painter.galley(at, galley, color);
            }
        }
    }
    for (date, end) in timeline.periods(major) {
        if timeline.working_axis.is_some() && timeline.x(date) == timeline.x(end) {
            continue;
        }
        painter.vline(
            timeline.x(date),
            rect.y_range(),
            Stroke::new(1.0_f32, palette.line),
        );
        if header {
            let label = match major {
                Day => date.format("%a %d %b %Y").to_string(),
                Month => date.format("%b %Y").to_string(),
                _ => date.year().to_string(),
            };
            let galley = painter.layout_no_wrap(label, FontId::proportional(11.0), palette.muted);
            let visible = span(date, end);
            if visible.span() >= galley.size().x + 7.0 {
                let y = rect.top() + 11.0 - galley.size().y / 2.0;
                painter.galley(pos2(visible.min + 7.0, y), galley, palette.muted);
            }
        }
    }
}

fn paint_placeholder(
    painter: &Painter,
    timeline: &Timeline,
    input: &jacaplan_core::ManualSchedule,
    anchor: NaiveDate,
    y: f32,
    fallback: jacaplan_core::WorkDuration,
) -> Option<Rect> {
    let palette = Palette::current(painter.ctx());
    let start = input.date(false);
    let finish = input.date(true);
    for date in [start, finish].into_iter().flatten() {
        let x = timeline.time_x(date);
        painter.line_segment(
            [pos2(x, y - 6.0), pos2(x, y + 6.0)],
            Stroke::new(2.0_f32, palette.muted),
        );
    }
    if start.is_some() || finish.is_some() {
        return None;
    }
    let duration = input.task_duration().unwrap_or_else(|| fallback.into());
    let width = (timeline.scale * duration.length.minutes() as f32
        / duration.basis.minutes_per_day() as f32)
        .max(6.0);
    let bar = Rect::from_min_size(pos2(timeline.x(anchor), y - 4.0), vec2(width, 8.0));
    paint_unassigned_bar(painter, bar);
    Some(bar)
}

fn paint_unassigned_bar(painter: &Painter, bar: Rect) {
    let palette = Palette::current(painter.ctx());
    painter.rect_filled(bar, 2, palette.muted.gamma_multiply(0.35));
}

type PathMark<'a> = (&'a TaskPath, &'static str, Color32);

fn path_marks<'a>(paths: &'a TaskPaths, palette: &Palette) -> [PathMark<'a>; 4] {
    [
        (
            &paths.driving_predecessors,
            "Driving predecessors",
            palette.path_driving,
        ),
        (
            &paths.driven_successors,
            "Driven successors",
            palette.path_driven,
        ),
        (
            &paths.predecessors,
            "Predecessors",
            palette.path_predecessor,
        ),
        (&paths.successors, "Successors", palette.path_successor),
    ]
}

#[allow(clippy::too_many_arguments)]
fn paint_bar(
    painter: &Painter,
    timeline: &Timeline,
    timing: &Timing,
    summary: bool,
    y: f32,
    highlight: Option<Color32>,
    style: &BarStyle,
    label: Option<&str>,
) -> Color32 {
    let palette = Palette::current(painter.ctx());
    let start = timeline.endpoint(timing, true);
    let finish = timeline.endpoint(timing, false);
    let fill = style.fill.map(crate::categories_dialog::color32);
    let color = fill.unwrap_or(if timing.critical() {
        palette.critical
    } else if timing.mode == TaskMode::Manual {
        palette.accent
    } else {
        palette.task_bar
    });
    let half = style.height.unwrap_or_default().half();
    let pattern = style.pattern.unwrap_or_default();
    // A chosen colour hides the critical fill, so outline critical tasks.
    let highlight = highlight
        .or_else(|| (fill.is_some() && timing.critical() && !summary).then_some(palette.critical));
    let mut text_x = finish;
    let summary_color = highlight.or(fill).unwrap_or(palette.muted);
    if summary {
        let left = start.min(finish - 6.0);
        let x = finish.max(start + 6.0);
        let weight = (half / 2.0).max(2.0);
        painter.line_segment(
            [pos2(left, y - 2.0), pos2(x, y - 2.0)],
            Stroke::new(weight, summary_color),
        );
        for point in [left, x] {
            painter.line_segment(
                [pos2(point, y - 2.0), pos2(point, y + 4.0)],
                Stroke::new(2.0_f32, summary_color),
            );
        }
        text_x = x;
    } else if timing.milestone {
        let center = pos2(finish, y);
        let size = half + 1.0;
        let points = [
            vec2(0.0, -size),
            vec2(size, 0.0),
            vec2(0.0, size),
            vec2(-size, 0.0),
        ]
        .into_iter()
        .map(|offset| center + offset)
        .collect();
        let stroke = highlight.map_or(Stroke::NONE, |color| Stroke::new(2.0_f32, color));
        if pattern == BarPattern::Outline {
            painter.add(Shape::convex_polygon(
                points,
                palette.panel,
                Stroke::new(2.0_f32, highlight.unwrap_or(color)),
            ));
        } else {
            painter.add(Shape::convex_polygon(points, color, stroke));
        }
        text_x = finish + size;
    } else {
        let draw_block = |left: f32, right: f32| {
            if left < right {
                let block = Rect::from_min_max(pos2(left, y - half), pos2(right, y + half));
                match pattern {
                    BarPattern::Solid => {
                        painter.rect_filled(block, 2, color);
                    }
                    BarPattern::Hatched => paint_hatched(painter, block, color),
                    BarPattern::Outline => {
                        painter.rect_filled(block, 2, palette.panel);
                        painter.rect_stroke(
                            block,
                            2,
                            Stroke::new(2.0_f32, color),
                            StrokeKind::Inside,
                        );
                    }
                }
                if let Some(highlight) = highlight {
                    painter.rect_stroke(
                        block,
                        2,
                        Stroke::new(2.0_f32, highlight),
                        StrokeKind::Outside,
                    );
                }
            }
        };
        let mut left = start;
        for &(pause, resume) in &timing.split_gaps {
            let pause = timeline.clock_x(pause);
            let resume = timeline.clock_x(resume);
            draw_block(left, pause);
            painter.line_segment(
                [pos2(pause, y), pos2(resume, y)],
                Stroke::new(1.0_f32, color.gamma_multiply(0.45)),
            );
            left = resume;
        }
        draw_block(left, finish.max(start + 1.0));
        if timing.percent_complete > 0 {
            if timing.percent_complete == 100 {
                for (from, to) in timing.bar_segments() {
                    paint_progress(
                        painter,
                        timeline.clock_x(from),
                        timeline.clock_x(to),
                        y,
                        half,
                        palette.progress,
                    );
                }
            } else if let Some(cutoff) = timing.progress_edge() {
                for (from, to) in timing.bar_segments() {
                    paint_progress(
                        painter,
                        timeline.clock_x(from),
                        timeline.time_x(to.datetime().min(cutoff)),
                        y,
                        half,
                        palette.in_progress,
                    );
                }
            }
        }
    }
    if let Some(text) = label.filter(|text| !text.is_empty()) {
        painter.text(
            pos2(text_x + 7.0, y),
            Align2::LEFT_CENTER,
            text,
            FontId::proportional(11.0),
            palette.muted,
        );
    }
    if summary { summary_color } else { color }
}

/// A light fill crossed by diagonal lines in the bar colour.
fn paint_hatched(painter: &Painter, block: Rect, color: Color32) {
    painter.rect_filled(block, 2, color.gamma_multiply(0.25));
    let clipped = painter.with_clip_rect(painter.clip_rect().intersect(block));
    let height = block.height();
    let mut x = block.left() - height;
    while x < block.right() {
        clipped.line_segment(
            [pos2(x, block.bottom()), pos2(x + height, block.top())],
            Stroke::new(1.5_f32, color),
        );
        x += 6.0;
    }
    painter.rect_stroke(block, 2, Stroke::new(1.0_f32, color), StrokeKind::Inside);
}

/// The text a bar label shows for a task.
pub(super) fn bar_label_text(
    plan: &Plan,
    schedule: &Schedule,
    index: usize,
    label: BarLabel,
) -> String {
    let task = &plan.tasks[index];
    let timing = &schedule.rows[index];
    match label {
        BarLabel::None => String::new(),
        BarLabel::Name => task.name.clone(),
        BarLabel::Resources => gantt_fields::resource_text(plan, task.id, false),
        BarLabel::Dates if timing.start.date == timing.finish.date => {
            timing.start.date.format("%d %b").to_string()
        }
        BarLabel::Dates => format!(
            "{} – {}",
            timing.start.date.format("%d %b"),
            timing.finish.date.format("%d %b")
        ),
        BarLabel::Progress => format!("{}%", timing.percent_complete),
    }
}

fn paint_progress(painter: &Painter, from: f32, to: f32, y: f32, half: f32, color: Color32) {
    if from < to {
        painter.rect_filled(
            Rect::from_min_max(pos2(from, y + half / 6.0), pos2(to, y + half * 5.0 / 6.0)),
            1,
            color,
        );
    }
}

fn paint_saved_dates(
    painter: &Painter,
    timeline: &Timeline,
    (start, finish): (NaiveDateTime, NaiveDateTime),
    splits: &[TaskSplit],
    y: f32,
    color: Color32,
) {
    let mut from = start;
    let stroke = Stroke::new(4.0_f32, color);
    for split in splits {
        painter.line_segment(
            [
                pos2(timeline.time_x(from), y),
                pos2(timeline.time_x(split.pause), y),
            ],
            stroke,
        );
        from = split.resume;
    }
    if start == finish {
        painter.circle_filled(pos2(timeline.time_x(start), y), 3.0, color);
    } else {
        painter.line_segment(
            [
                pos2(timeline.time_x(from), y),
                pos2(timeline.time_x(finish), y),
            ],
            stroke,
        );
    }
}

fn paint_links(
    painter: &Painter,
    timeline: &Timeline,
    plan: &Plan,
    schedule: &Schedule,
    (rows, indices): (&[usize], &HashMap<TaskId, usize>),
    layout: RowLayout<'_>,
    path_marks: &[PathMark<'_>],
) {
    let palette = Palette::current(painter.ctx());
    for (row, &index) in rows.iter().enumerate() {
        let task = &plan.tasks[index];
        let timing = &schedule.rows[index];
        if !timing.scheduled {
            continue;
        }
        let end_y = layout.bar_y(row);
        for dependency in plan
            .dependencies(task)
            .chain(schedule.procurement.dependencies(task.id))
        {
            let Some(&from_row) = indices.get(&dependency.predecessor) else {
                continue;
            };
            let predecessor = &schedule.rows[rows[from_row]];
            if !predecessor.scheduled {
                continue;
            }
            let source_finish = dependency.link.kind.from_finish();
            let target_finish = dependency.link.kind.to_finish();
            let source = timeline.endpoint(predecessor, !source_finish);
            let target = timeline.endpoint(timing, !target_finish);
            let from_y = layout.bar_y(from_row);
            if end_y.max(from_y) < painter.clip_rect().top()
                || end_y.min(from_y) > painter.clip_rect().bottom()
                || source.max(target) < timeline.left - timeline.scale
                || source.min(target) > timeline.right + timeline.scale
            {
                continue;
            }
            let link = PathLink {
                predecessor: dependency.predecessor,
                successor: task.id,
            };
            let highlight = path_marks
                .iter()
                .find_map(|(path, _, color)| path.links.contains(&link).then_some(*color));
            let stroke = if let Some(highlight) = highlight {
                Stroke::new(2.2_f32, highlight)
            } else if timing.critical_link_from(dependency.predecessor, predecessor) {
                Stroke::new(1.5_f32, palette.critical)
            } else {
                Stroke::new(1.2_f32, palette.dependency)
            };
            let direction = if target_finish { -1.0 } else { 1.0 };
            let end = target - direction * if timing.duration.is_zero() { 7.0 } else { 0.0 };
            let approach = end - direction * 9.0;
            let departure = source + if source_finish { 8.0 } else { -8.0 };
            let middle_y = end_y + if from_y < end_y { -15.0 } else { 15.0 };
            painter.add(Shape::line(
                vec![
                    pos2(source, from_y),
                    pos2(departure, from_y),
                    pos2(departure, middle_y),
                    pos2(approach, middle_y),
                    pos2(approach, end_y),
                    pos2(end, end_y),
                ],
                stroke,
            ));
            painter.add(Shape::line(
                vec![
                    pos2(end - direction * 4.0, end_y - 3.0),
                    pos2(end, end_y),
                    pos2(end - direction * 4.0, end_y + 3.0),
                ],
                stroke,
            ));
        }
    }
}
