use super::{Palette, schedule_bar};
use crate::{
    Column,
    table::{self, EditFocus, ROW_HEIGHT},
    table_keys::{self, GridPaste, GridRange, Position, TableKey},
    task_cell_command, task_cell_editable, task_cell_text,
};
use chrono::NaiveDateTime;
use eframe::egui::{self, Align, Context, Key, Modifiers, Rect, Sense, Stroke, StrokeKind, Ui};
use jacaplan_core::{
    Command, Plan, TaskId, WorkDuration,
    master::LinkedProject,
    server_api::{CollaboratorPresence, PresenceMode, PresenceTarget, ProjectAccess},
};

pub(super) const COLUMNS: [Column; 6] = [
    Column::Name,
    Column::Duration,
    Column::Start,
    Column::Finish,
    Column::Predecessors,
    Column::Progress,
];
const HEADERS: [&str; 7] = [
    "ID",
    "Task",
    "Duration",
    "Start",
    "Finish",
    "Predecessors",
    "% Complete",
];
const CELL_TEXT_SIZE: f32 = 13.0;
const WIDTHS: [f32; 7] = [42.0, 230.0, 75.0, 138.0, 138.0, 104.0, 88.0];

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(super) struct Cell {
    pub task: Option<TaskId>,
    pub column: Column,
}

impl Cell {
    fn new_row() -> Self {
        Self {
            task: None,
            column: Column::Name,
        }
    }
}

struct GridCell<'a> {
    rect: Rect,
    id: egui::Id,
    cell: Cell,
    position: Position,
    text: &'a str,
    editable: bool,
    summary: bool,
    inset: f32,
}

pub(super) struct CellEdit {
    pub gap: Option<table::TaskGap>,
    pub cell: Cell,
    pub text: String,
    original: String,
    focus: Option<EditFocus>,
}

impl CellEdit {
    pub fn dirty(&self) -> bool {
        self.text != self.original
    }

    pub fn refocus(&mut self) {
        self.focus = Some(EditFocus::End);
    }
}

#[derive(Default)]
pub(super) struct TaskGrid {
    pub edit: Option<CellEdit>,
    pub selected: Option<Cell>,
    visible: std::ops::Range<usize>,
    layout: table::columns::Layout,
    reveal: bool,
    display: Option<DisplayColumn>,
    anchor: Option<Position>,
    drag: Option<Position>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum DisplayColumn {
    Id,
    Schedule,
}

#[derive(Default)]
pub(super) struct GridInteraction {
    pub commit: bool,
    pub step: Option<(i32, i32)>,
    pub paste: Option<Result<jacaplan_core::Command, String>>,
    pub extend: bool,
    pub select: Option<(Cell, Option<EditFocus>, Option<DisplayColumn>)>,
}

#[derive(Clone, Copy)]
pub(super) struct GridAccess<'a> {
    pub editable: bool,
    pub shared: Option<ProjectAccess>,
    pub collaborators: &'a [CollaboratorPresence],
}

impl GridAccess<'_> {
    fn reads(self, column: Column) -> bool {
        self.shared
            .is_none_or(|access| crate::workspace::can_read_column(access, column))
    }

    pub fn writes(self, column: Column) -> bool {
        self.editable
            && self
                .shared
                .is_none_or(|access| crate::workspace::can_edit_column(access, column))
    }
}

impl TaskGrid {
    fn entry(&self, plan: &Plan) -> (usize, usize) {
        if let Some(gap) = self.edit.as_ref().and_then(|edit| edit.gap)
            && let Some(row) = plan.index(gap.anchor)
        {
            let at = if gap.after {
                plan.subtree_end(row)
            } else {
                row
            };
            return (at, plan.tasks[row].depth);
        }
        (plan.tasks.len(), 0)
    }

    pub fn dirty(&self) -> bool {
        self.edit.as_ref().is_some_and(CellEdit::dirty)
    }

    pub fn select(&mut self, cell: Cell, display: Option<DisplayColumn>) {
        self.selected = Some(cell);
        self.display = display;
        self.anchor = None;
    }

    pub fn select_pointer(
        &mut self,
        plan: &Plan,
        cell: Cell,
        display: Option<DisplayColumn>,
        extend: bool,
    ) {
        let anchor = extend
            .then(|| self.anchor.or_else(|| self.position(plan)))
            .flatten();
        self.select(cell, display);
        self.anchor = anchor;
    }

    fn position(&self, plan: &Plan) -> Option<Position> {
        let cell = self.selected?;
        let row = cell
            .task
            .and_then(|id| plan.index(id))
            .unwrap_or_else(|| self.entry(plan).0);
        let column = match self.display {
            Some(DisplayColumn::Id) => 0,
            Some(DisplayColumn::Schedule) => COLUMNS.len() + 1,
            None => {
                COLUMNS
                    .iter()
                    .position(|&column| column == cell.column)
                    .unwrap_or(0)
                    + 1
            }
        };
        Some((row, self.layout.visual(column)))
    }

    pub fn start(
        &mut self,
        plan: &Plan,
        linked: &LinkedProject,
        cell: Cell,
        replacement: Option<String>,
        focus: EditFocus,
        editable: bool,
    ) {
        if !editable || !cell_editable(plan, cell) {
            return;
        }
        let original = match cell.task.and_then(|id| plan.index(id)) {
            Some(row) => task_cell_text(plan, &plan.tasks[row], &linked.rows()[row], cell.column),
            None => String::new(),
        };
        self.select(cell, None);
        self.edit = Some(CellEdit {
            gap: None,
            cell,
            text: replacement.unwrap_or_else(|| original.clone()),
            original,
            focus: Some(focus),
        });
        self.reveal = true;
    }

    fn keyboard(
        &mut self,
        ctx: &Context,
        plan: &Plan,
        linked: &LinkedProject,
        access: GridAccess<'_>,
        interaction: &mut GridInteraction,
    ) {
        let editable = access.writes(Column::Name);
        if self.edit.is_some() {
            if ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape)) {
                self.edit = None;
            }
            return;
        }
        if egui::Popup::is_any_open(ctx) || ctx.wants_keyboard_input() {
            return;
        }
        if editable && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Insert)) {
            self.start(
                plan,
                linked,
                Cell::new_row(),
                None,
                EditFocus::SelectAll,
                true,
            );
            return;
        }
        let Some(cell) = self.selected else { return };
        let can_edit =
            self.display.is_none() && access.writes(cell.column) && cell_editable(plan, cell);
        let Some(cursor) = self.position(plan) else {
            return;
        };
        let range = GridRange::new(self.anchor, cursor);
        match table_keys::read(ctx, can_edit, false) {
            Some(TableKey::Move {
                row,
                column,
                extend,
            }) => {
                let anchor = extend.then_some(self.anchor.unwrap_or(cursor));
                self.move_cursor(plan, access, (row, column));
                self.anchor = anchor;
            }
            Some(TableKey::Copy) => {
                let rows = (range.first.0..=range.last.0)
                    .filter(|&row| row < plan.tasks.len())
                    .map(|row| {
                        (range.first.1..=range.last.1)
                            .map(|column| {
                                clipboard_value(
                                    plan,
                                    linked,
                                    access,
                                    (row, self.layout.field(column)),
                                )
                            })
                            .collect()
                    })
                    .collect::<Vec<_>>();
                table_keys::copy(ctx, &rows);
            }
            Some(TableKey::Paste(text)) if editable => {
                interaction.paste =
                    Some(GridPaste::parse(range.first, &text).and_then(|mut paste| {
                        paste.map_columns(&self.layout.order);
                        paste_tasks(plan, linked, access, &paste)
                    }));
            }
            Some(TableKey::Edit) => {
                self.start(plan, linked, cell, None, EditFocus::SelectAll, can_edit)
            }
            Some(TableKey::Type(text)) => {
                self.start(plan, linked, cell, Some(text), EditFocus::End, can_edit)
            }
            _ => {}
        }
    }

    pub fn move_cursor(&mut self, plan: &Plan, access: GridAccess<'_>, (row, column): (i32, i32)) {
        let Some((index, current)) = self.position(plan) else {
            return;
        };
        let editable = access.writes(Column::Name);
        let entry_row = plan.tasks.len();
        let row = index.saturating_add_signed(row as isize).min(if editable {
            entry_row
        } else {
            entry_row.saturating_sub(1)
        });
        let next = current
            .saturating_add_signed(column as isize)
            .min(COLUMNS.len() + 1);
        self.select_position(plan, (row, next));
        self.reveal = true;
    }

    fn select_position(&mut self, plan: &Plan, (row, next): Position) {
        if let Some(task) = plan.tasks.get(row) {
            let display = match self.layout.field(next) {
                0 => Some(DisplayColumn::Id),
                next if next > COLUMNS.len() => Some(DisplayColumn::Schedule),
                _ => None,
            };
            self.select(
                Cell {
                    task: Some(task.id),
                    column: COLUMNS
                        .get(self.layout.field(next).wrapping_sub(1))
                        .copied()
                        .unwrap_or(Column::Name),
                },
                display,
            );
        } else {
            self.select(Cell::new_row(), None);
        }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        plan: &Plan,
        linked: &LinkedProject,
        span: Option<(NaiveDateTime, NaiveDateTime)>,
        access: GridAccess<'_>,
    ) -> GridInteraction {
        let editable = access.writes(Column::Name);
        let mut interaction = GridInteraction::default();
        let width = (ui.available_width() - WIDTHS.iter().sum::<f32>() - 65.0).max(128.0);
        let table_id = egui::Id::new("master-task-columns");
        let fields: Vec<_> = HEADERS
            .into_iter()
            .zip(WIDTHS)
            .chain([("Schedule", width)])
            .collect();
        let keys: Vec<_> = fields.iter().map(|c| egui::Id::new(c.0)).collect();
        let order = table::columns::order(ui.ctx(), table_id, &keys);
        if self.layout.order != order {
            self.anchor = None;
            self.layout =
                table::columns::Layout::new(order, &fields.iter().map(|c| c.1).collect::<Vec<_>>());
        }
        self.keyboard(ui.ctx(), plan, linked, access, &mut interaction);
        let (entry, depth) = self.entry(plan);
        let mut insert = table::InsertButton::new(ui);
        let selected_row = self
            .selected
            .map(|cell| cell.task.and_then(|id| plan.index(id)).unwrap_or(entry));
        let reveal = self.reveal;
        let columns: Vec<_> = self.layout.order.iter().map(|&i| fields[i]).collect();
        table::sheet_scroll(ui, egui::ScrollArea::horizontal(), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let origin = ui.next_widget_position();
            let header = Rect::from_x_y_ranges(
                ui.clip_rect().x_range(),
                origin.y..=origin.y + table::SHEET_HEADER,
            );
            let response = ui.interact(
                header,
                ui.make_persistent_id(table_id),
                Sense::click_and_drag(),
            );
            table::header(ui, &columns);
            if let Some(change) = table::columns::drag(
                ui,
                &response,
                origin.x,
                columns.iter().map(|c| c.1),
                |delta| ui.scroll_with_delta(egui::vec2(-delta, 0.0)),
            ) {
                table::columns::save(ui, table_id, &keys, &self.layout.order, change);
            }
            let mut scroll = egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .id_salt("master-task-rows");
            if reveal && let Some(row) = selected_row.filter(|row| !self.visible.contains(row)) {
                scroll = scroll.vertical_scroll_offset(row as f32 * ROW_HEIGHT);
            }
            let body = scroll.show_rows(
                ui,
                ROW_HEIGHT,
                plan.tasks.len() + usize::from(editable),
                |ui, rows| {
                    if self.drag.is_some() {
                        table::scroll_selection(ui);
                    }
                    self.visible = rows.clone();
                    for index in rows {
                        let source = index - usize::from(index > entry);
                        let task = plan.tasks.get(source).filter(|_| index != entry);
                        let summary = task.is_some() && plan.is_summary(source);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            for (visual, &(header, width)) in columns.iter().enumerate() {
                                let column = self.layout.field(visual);
                                let id = ui.make_persistent_id((
                                    "master-cell",
                                    task.map(|task| task.id),
                                    column,
                                ));
                                let (rect, mut ui) = table::grid_slot(
                                    ui,
                                    id,
                                    width,
                                    task.map(|_| index),
                                    visual == 0,
                                    selected_row == Some(index),
                                );
                                let position = (index, visual);
                                if editable
                                    && task.is_some()
                                    && self.edit.is_none()
                                    && ui.rect_contains_pointer(rect)
                                {
                                    insert.cell(rect, index);
                                }
                                if let Some(task) = task {
                                    if let Some(&column) = COLUMNS.get(column.wrapping_sub(1)) {
                                        let cell = Cell {
                                            task: Some(task.id),
                                            column,
                                        };
                                        let value = if access.reads(column) {
                                            task_cell_text(
                                                plan,
                                                task,
                                                &linked.rows()[source],
                                                column,
                                            )
                                        } else {
                                            String::new()
                                        };
                                        let pad = if column == Column::Name {
                                            9.0 + 9.0 * task.depth.min(15) as f32
                                        } else {
                                            9.0
                                        };
                                        self.cell(
                                            &mut ui,
                                            GridCell {
                                                rect,
                                                id,
                                                cell,
                                                position,
                                                text: &value,
                                                editable: access.writes(column)
                                                    && cell_editable(plan, cell),
                                                summary,
                                                inset: pad,
                                            },
                                            &mut interaction,
                                            access.collaborators,
                                        );
                                    } else {
                                        table::shade_calculated(&mut ui, rect);
                                        let display = if column == 0 {
                                            DisplayColumn::Id
                                        } else {
                                            DisplayColumn::Schedule
                                        };
                                        let active = selected_row == Some(index)
                                            && self.display == Some(display);
                                        let response = table::cell_response(
                                            &ui,
                                            rect,
                                            id,
                                            Sense::click_and_drag(),
                                        );
                                        if self.edit.is_none()
                                            && response
                                                .drag_started_by(egui::PointerButton::Primary)
                                        {
                                            response.surrender_focus();
                                            self.drag = Some(position);
                                        }
                                        let value = if column == 0 {
                                            let value = task.id.to_string();
                                            let label = egui::RichText::new(&value).weak();
                                            table::label(
                                                &mut ui,
                                                rect,
                                                if summary { table::bold(label) } else { label },
                                            );
                                            value
                                        } else {
                                            if let Some((from, through)) = span {
                                                let width = ui.available_width();
                                                schedule_bar(
                                                    &mut ui,
                                                    &linked.rows()[source],
                                                    width,
                                                    from,
                                                    through,
                                                );
                                            }
                                            String::new()
                                        };
                                        table::cell_access(&response, header, &value, active);
                                        if response.clicked() {
                                            response.surrender_focus();
                                            interaction.select = Some((
                                                Cell {
                                                    task: Some(task.id),
                                                    column: Column::Name,
                                                },
                                                None,
                                                Some(display),
                                            ));
                                            interaction.extend =
                                                ui.input(|input| input.modifiers.shift);
                                            interaction.commit |= self.edit.is_some();
                                        }
                                        if active && reveal {
                                            ui.scroll_to_rect(rect, None);
                                        }
                                    }
                                } else if column == 1 {
                                    self.cell(
                                        &mut ui,
                                        GridCell {
                                            rect,
                                            id,
                                            cell: Cell::new_row(),
                                            position,
                                            text: "+ Add task",
                                            editable: true,
                                            summary: false,
                                            inset: 9.0 + 9.0 * depth.min(15) as f32,
                                        },
                                        &mut interaction,
                                        &[],
                                    );
                                } else if column == 0 {
                                    table::label(&mut ui, rect, egui::RichText::new("+").weak());
                                }
                            }
                        });
                    }
                },
            );
            let widths = columns.iter().map(|(_, width)| *width).collect::<Vec<_>>();
            let cells = table::SheetCells::new(body.inner_rect, body.state.offset.y, 0.0, &widths);
            if let Some(anchor) = self.drag {
                if let Some(target) = cells.drag_target(ui, plan.tasks.len()) {
                    self.select_position(plan, target);
                    self.anchor = Some(anchor);
                }
                if !ui.input(|i| i.pointer.primary_down()) {
                    self.drag = None;
                }
            }
            if let Some(cursor) = self.position(plan) {
                cells.paint(ui, GridRange::new(self.anchor, cursor));
            }
            let top = body.inner_rect.top()
                + (plan.tasks.len() + usize::from(editable)) as f32 * ROW_HEIGHT
                - body.state.offset.y;
            table::sheet_tail(
                ui,
                body.inner_rect,
                top,
                0.0,
                columns.iter().map(|(_, width)| *width),
            );
        });
        self.reveal = false;
        if let Some(at) = insert.show(ui, table_id) {
            let below = plan.tasks.get(at).map(|task| task.id);
            self.start(
                plan,
                linked,
                Cell::new_row(),
                None,
                EditFocus::End,
                editable,
            );
            if let Some(draft) = &mut self.edit {
                draft.gap = table::TaskGap::at(plan, below, plan.tasks.last().map(|task| task.id));
            }
            ui.ctx().request_repaint();
        }
        interaction
    }

    fn cell(
        &mut self,
        ui: &mut Ui,
        grid_cell: GridCell<'_>,
        interaction: &mut GridInteraction,
        collaborators: &[CollaboratorPresence],
    ) {
        let GridCell {
            rect,
            id,
            cell,
            position,
            text,
            editable,
            summary,
            inset,
        } = grid_cell;
        let palette = Palette::ui(ui);
        if !editable {
            table::shade_calculated(ui, rect);
        }
        let width = rect.width();
        let selected = self.display.is_none() && self.selected == Some(cell);
        if selected && self.reveal {
            ui.scroll_to_rect(rect, None);
        }
        let mut peers = collaborators.iter().filter(|peer| {
            matches!(peer.activity.target,
                Some(PresenceTarget::Task { task, column: Some(column) })
                    if Some(task) == cell.task && column == crate::workspace::presence_column(cell.column))
        }).peekable();
        if peers.peek().is_some() {
            ui.painter().rect_stroke(
                rect.shrink(2.0),
                0.0,
                Stroke::new(2.0_f32, palette.accent),
                StrokeKind::Inside,
            );
        }
        if let Some(draft) = self.edit.as_mut().filter(|draft| draft.cell == cell) {
            let step = ui
                .memory(|memory| memory.has_focus(id))
                .then(|| table_keys::read_step(ui.ctx()))
                .flatten();
            let editor_rect = Rect::from_min_max(
                egui::pos2(rect.left() + inset.min(width - 10.0), rect.top()),
                rect.right_bottom(),
            );
            let mut editor = ui
                .scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(editor_rect)
                        .layout(egui::Layout::left_to_right(Align::Center)),
                    |ui| {
                        table::cell_editor(
                            ui,
                            &mut draft.text,
                            id,
                            editor_rect.size(),
                            egui::FontId::proportional(CELL_TEXT_SIZE),
                            egui::Margin::symmetric(4, 2),
                            "",
                        )
                    },
                )
                .inner;
            if let Some(focus) = draft.focus.take() {
                editor.response.request_focus();
                focus.place(&mut editor, &draft.text, ui.ctx());
            } else if step.is_some() || editor.response.lost_focus() {
                interaction.commit = true;
                interaction.step = step;
            }
            return;
        }

        let response = table::cell_response(ui, rect, id, Sense::click_and_drag());
        let heading = COLUMNS
            .iter()
            .position(|&column| column == cell.column)
            .map_or("", |index| HEADERS[index + 1]);
        table::cell_access(&response, heading, text, selected);
        if self.edit.is_none()
            && cell.task.is_some()
            && response.drag_started_by(egui::PointerButton::Primary)
        {
            response.surrender_focus();
            self.drag = Some(position);
        }
        if response.clicked() {
            interaction.extend = ui.input(|input| input.modifiers.shift);
            response.surrender_focus();
            let focus = if editable && !interaction.extend {
                if cell.task.is_none() {
                    Some(EditFocus::End)
                } else if selected {
                    response.interact_pointer_pos().map(EditFocus::At)
                } else {
                    None
                }
            } else {
                None
            };
            interaction.select = Some((cell, focus, None));
            interaction.commit |= self.edit.is_some();
        }
        let color = if cell.task.is_none() {
            palette.accent
        } else {
            if editable {
                palette.ink
            } else {
                ui.visuals().weak_text_color()
            }
        };
        let font = if summary {
            egui::FontId::new(CELL_TEXT_SIZE, table::bold_family())
        } else {
            egui::FontId::proportional(CELL_TEXT_SIZE)
        };
        table::paint_font_label(
            ui.painter(),
            rect,
            text,
            font,
            color,
            cell.column != Column::Name,
            inset,
        );
        let hint = if editable {
            "F2 or double-click to edit"
        } else {
            "Read-only"
        };
        let mut hover = hint.to_owned();
        for peer in peers {
            let activity = match peer.activity.mode {
                PresenceMode::Viewing => "viewing",
                PresenceMode::Editing => "editing",
            };
            hover.push_str(&format!("\n{} · {activity}", peer.display_name));
        }
        response.on_hover_text(hover);
    }
}

fn clipboard_value(
    plan: &Plan,
    linked: &LinkedProject,
    access: GridAccess<'_>,
    (row, column): Position,
) -> String {
    let task = &plan.tasks[row];
    let timing = &linked.rows()[row];
    match column {
        0 => task.id.to_string(),
        column if let Some(&field) = COLUMNS.get(column - 1) => {
            if access.reads(field) {
                task_cell_text(plan, task, timing, field)
            } else {
                String::new()
            }
        }
        _ if timing.scheduled
            && access
                .shared
                .is_none_or(|shared| shared.can_read_schedule()) =>
        {
            format!(
                "{} – {}",
                crate::locale::get().input_date_time(timing.start.datetime()),
                crate::locale::get().input_date_time(timing.finish.datetime())
            )
        }
        _ => String::new(),
    }
}

fn paste_tasks(
    plan: &Plan,
    linked: &LinkedProject,
    access: GridAccess<'_>,
    paste: &GridPaste,
) -> Result<jacaplan_core::Command, String> {
    let mut edit = linked.grid_edit(plan);
    for (position @ (row, column), text) in paste.cells() {
        let locate = |error: String| table_keys::location(position, error);
        let task = edit
            .plan()
            .tasks
            .get(row)
            .ok_or_else(|| locate("The paste exceeds the linked tasks.".into()))?;
        if column > COLUMNS.len() + 1 {
            return Err(locate("The paste exceeds the task table.".into()));
        }
        let current = clipboard_value(plan, linked, access, position);
        if text == current {
            continue;
        }
        let field = COLUMNS.get(column.wrapping_sub(1)).copied();
        let Some(field) = field.filter(|&field| {
            access.writes(field)
                && cell_editable(
                    edit.plan(),
                    Cell {
                        task: Some(task.id),
                        column: field,
                    },
                )
        }) else {
            if text.is_empty() {
                continue;
            }
            return Err(locate("This cell is read-only.".into()));
        };
        if let Some(command) =
            crate::task_cell_command(edit.plan(), linked.rows(), row, field, text, &current)
                .map_err(locate)?
        {
            edit.push(command)
                .map_err(|error| locate(error.to_string()))?;
        }
    }
    Ok(edit.finish())
}

pub(super) fn cell_command(
    plan: &Plan,
    project: &LinkedProject,
    cell: Cell,
    text: &str,
    gap: Option<table::TaskGap>,
) -> Result<Option<Command>, String> {
    if let Some(id) = cell.task {
        let row = plan
            .index(id)
            .ok_or("The selected task is missing from the source plan.")?;
        if !task_cell_editable(plan, row, cell.column) {
            return Err("The selected value is calculated from subtasks.".into());
        }
        let task = &plan.tasks[row];
        let timing = &project.rows()[row];
        let current = task_cell_text(plan, task, timing, cell.column);
        return task_cell_command(plan, project.rows(), row, cell.column, text, &current);
    }
    let name = text.trim();
    if let Some(gap) = gap {
        return Ok((!name.is_empty()).then(|| gap.new_task(plan, name)));
    }
    Ok((!name.is_empty()).then(|| Command::AddLinked {
        name: name.into(),
        duration: WorkDuration::DAY.into(),
        predecessors: Vec::new(),
        after: None,
    }))
}

pub(super) fn cell_editable(plan: &Plan, cell: Cell) -> bool {
    match cell.task {
        Some(id) => plan
            .index(id)
            .is_some_and(|row| task_cell_editable(plan, row, cell.column)),
        None => cell.column == Column::Name,
    }
}
