use crate::{
    App, parse_duration, table,
    table_keys::{self, GridRange, Position, TableKey},
    theme::Palette,
};
use chrono::NaiveDate;
use eframe::egui::{self, Context, Id, Response, RichText, Ui};
use jacaplan_core::{
    Accrual, AssignmentAmount, AssignmentTiming, Command, CustomFieldId, FieldScope, MAX_MONEY,
    MAX_UNITS, Plan, RATE_PRECISION, RateDetail, RateTable, Resource, ResourceId, ResourceKind,
    TaskId, WorkDuration,
    server_api::{CollaboratorPresence, PresenceResourceField, PresenceTarget},
};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum ResourceField {
    Name,
    Group,
    MaterialLabel,
    MaxUnits,
    StandardRate,
    OvertimeRate,
    CostPerUse,
}

pub(super) use jacaplan_core::server_api::{
    PresenceAssignmentField as AssignmentField, PresenceUsageField as TaskField,
};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum Cell {
    NewTask(table::TaskGap),
    NewResource,
    NewResourceKind,
    Display(Id),
    TaskRow(TaskId),
    TaskIdLabel(TaskId),
    AssignResource(TaskId),
    Booking(TaskId, ResourceId),
    Resource(ResourceId, ResourceField),
    ResourceChoice(ResourceId, PresenceResourceField),
    ResourceCustom(ResourceId, CustomFieldId),
    CalculatedResourceCustom(ResourceId, CustomFieldId),
    Assignment(TaskId, ResourceId, AssignmentField),
    Task(TaskId, TaskField),
}

fn resource_target(cell: Cell) -> Option<PresenceTarget> {
    let (resource, field) = match cell {
        Cell::Resource(resource, field) => {
            let field = match field {
                ResourceField::Name => PresenceResourceField::Name,
                ResourceField::Group => PresenceResourceField::Group,
                ResourceField::MaterialLabel => PresenceResourceField::MaterialLabel,
                ResourceField::MaxUnits => PresenceResourceField::MaxUnits,
                ResourceField::StandardRate => PresenceResourceField::StandardRate,
                ResourceField::OvertimeRate => PresenceResourceField::OvertimeRate,
                ResourceField::CostPerUse => PresenceResourceField::CostPerUse,
            };
            (resource, field)
        }
        Cell::ResourceChoice(resource, field) => (resource, field),
        Cell::ResourceCustom(resource, field) | Cell::CalculatedResourceCustom(resource, field) => {
            (resource, PresenceResourceField::Custom(field))
        }
        _ => return None,
    };
    Some(PresenceTarget::Resource {
        resource,
        field: Some(field),
    })
}

fn cell_target(cell: Cell) -> Option<PresenceTarget> {
    match cell {
        Cell::AssignResource(task) => Some(PresenceTarget::Task {
            task,
            column: Some(jacaplan_core::server_api::PresenceTaskColumn::Resources),
        }),
        Cell::TaskRow(task) | Cell::TaskIdLabel(task) => {
            Some(PresenceTarget::Task { task, column: None })
        }
        Cell::Booking(task, resource) => Some(PresenceTarget::Booking {
            task,
            resource: Some(resource),
        }),
        Cell::Task(task, field) => Some(PresenceTarget::TaskUsage { task, field }),
        Cell::Assignment(task, resource, field) => {
            let field = match field {
                AssignmentField::ActualHour(at, overtime) => {
                    AssignmentField::Actual(at.date(), overtime)
                }
                AssignmentField::PlannedHour(at) => AssignmentField::PlannedWork(at.date(), 1),
                field => field,
            };
            Some(PresenceTarget::Assignment {
                task,
                resource,
                field,
            })
        }
        _ => resource_target(cell),
    }
}

enum Choice {
    Kind(ResourceId, ResourceKind),
    Calendar(ResourceId, Option<String>),
    Accrual(ResourceId, Accrual),
    Rate(TaskId, ResourceId, RateTable),
}

struct Draft {
    cell: Cell,
    original: String,
    text: String,
    focus: Option<table::EditFocus>,
}

impl Draft {
    fn refocus(&mut self) {
        self.focus.get_or_insert(if self.text == self.original {
            table::EditFocus::SelectAll
        } else {
            table::EditFocus::End
        });
    }
}

enum SharedDraftValue {
    Awaiting,
    Current(String),
    Unavailable,
}

struct CellContent<'a> {
    value: String,
    label: RichText,
    hint: Option<&'a str>,
    options: &'a [String],
    assignment: Option<(&'a Plan, TaskId)>,
}

struct CellPosition {
    cell: Cell,
    section: Id,
    row: usize,
    column: usize,
    value: String,
    rect: egui::Rect,
}

#[derive(Default)]
pub(super) struct TableEdits {
    pub(super) sheet: bool,
    widths: Vec<f32>,
    layout: table::columns::Layout,
    resource_layout: table::columns::Layout,
    first_row: usize,
    sheet_gutter: f32,
    placeholder: bool,
    summary: bool,
    section: Option<Id>,
    selected_section: Option<Id>,
    virtual_section: Option<Id>,
    clipboard_request: Option<(GridRange, Id, TableKey)>,
    active: Option<Draft>,
    shared_draft_value: Option<SharedDraftValue>,
    next: Option<Draft>,
    step_edit: Option<(usize, usize, (i32, i32))>,
    commit: bool,
    shown: bool,
    shown_last_frame: bool,
    suspended: bool,
    read_only: bool,
    custom_read_only: bool,
    tasks_read_only: bool,
    peers: Vec<CollaboratorPresence>,
    selected: Option<Cell>,
    anchor: Option<Position>,
    cursor_position: Option<Position>,
    range_drag: Option<(Id, Position)>,
    pub(super) resource_row: Option<ResourceId>,
    pub(super) insert_before: Option<ResourceId>,
    pub(super) delete_row: Option<(ResourceId, usize)>,
    pub(super) edit_row: Option<ResourceId>,
    positions: Vec<CellPosition>,
    row: usize,
    column: usize,
    reveal: bool,
}

pub(super) const SHEET_WIDTHS: [f32; 10] = [
    200.0, 86.0, 132.0, 108.0, 88.0, 112.0, 112.0, 105.0, 100.0, 155.0,
];
impl TableEdits {
    pub(super) fn cell_rect(&self, cell: Cell) -> Option<egui::Rect> {
        self.positions
            .iter()
            .find(|p| p.cell == cell)
            .map(|p| p.rect)
    }

    pub(super) fn editing_value(&self, cell: Cell) -> Option<&str> {
        self.active
            .as_ref()
            .filter(|draft| draft.cell == cell)
            .map(|draft| draft.text.as_str())
    }

    #[cfg(test)]
    pub(super) fn rendered_cells(&self) -> usize {
        self.positions.len()
    }

    pub fn set_peers(&mut self, peers: Vec<CollaboratorPresence>) {
        self.peers = peers;
    }

    pub fn presence_target(&self) -> Option<PresenceTarget> {
        if matches!(self.shared_draft_value, Some(SharedDraftValue::Unavailable)) {
            return None;
        }
        self.active
            .as_ref()
            .map(|draft| draft.cell)
            .or(self.selected)
            .and_then(cell_target)
    }

    pub fn set_read_only(&mut self, read_only: bool) {
        self.set_permissions(!read_only, !read_only, !read_only);
    }

    pub fn set_permissions(&mut self, resources: bool, custom: bool, tasks: bool) {
        self.read_only = !resources;
        self.custom_read_only = !custom;
        self.tasks_read_only = !tasks;
        if self
            .active
            .as_ref()
            .is_some_and(|draft| !self.can_edit(draft.cell))
        {
            self.cancel();
        }
        if self
            .next
            .as_ref()
            .is_some_and(|draft| !self.can_edit(draft.cell))
        {
            self.next = None;
        }
    }

    fn can_edit(&self, cell: Cell) -> bool {
        match cell {
            Cell::NewTask(_) => !self.tasks_read_only,
            Cell::Display(_)
            | Cell::TaskRow(_)
            | Cell::TaskIdLabel(_)
            | Cell::Booking(..)
            | Cell::CalculatedResourceCustom(..) => false,
            Cell::ResourceCustom(..) => !self.custom_read_only,
            Cell::Task(_, TaskField::FixedCost | TaskField::FixedCostAccrual) => {
                !self.read_only && !self.tasks_read_only
            }
            Cell::Task(_, TaskField::PhysicalProgress | TaskField::EarnedValueMethod) => {
                !self.tasks_read_only
            }
            _ => !self.read_only,
        }
    }

    pub fn editing(&self) -> bool {
        !matches!(self.shared_draft_value, Some(SharedDraftValue::Unavailable))
            && self
                .active
                .as_ref()
                .is_some_and(|draft| self.can_edit(draft.cell))
    }

    pub fn active(&self) -> bool {
        self.active.is_some()
    }

    pub(super) fn prepare_shared_refresh(&mut self, resource_rows_changed: bool) {
        self.next = None;
        if resource_rows_changed && self.creating_resource() {
            self.reveal = true;
        }
        self.shared_draft_value = self
            .active
            .as_ref()
            .filter(|draft| !matches!(draft.cell, Cell::NewResource | Cell::NewTask(_)))
            .map(|_| SharedDraftValue::Awaiting);
    }

    fn shared_draft_blocked(&self) -> bool {
        let Some(draft) = &self.active else {
            return false;
        };
        if draft.text == draft.original {
            return false;
        }
        match &self.shared_draft_value {
            Some(SharedDraftValue::Awaiting | SharedDraftValue::Unavailable) => true,
            Some(SharedDraftValue::Current(current)) => {
                current != &draft.original && current != &draft.text
            }
            None => false,
        }
    }

    pub(super) fn show_shared_conflict(&mut self, ui: &mut Ui) -> bool {
        if !self.shared_draft_blocked() {
            return false;
        }
        let Some(draft) = &mut self.active else {
            return false;
        };
        let current = match &self.shared_draft_value {
            Some(SharedDraftValue::Current(value)) => Some(value.as_str()),
            Some(SharedDraftValue::Unavailable) => None,
            _ => return false,
        };
        use crate::workspace::DraftChoice;
        match crate::workspace::draft_conflict_controls(ui, &draft.text, current) {
            Some(DraftChoice::Keep) => {
                if let Some(current) = current {
                    draft.original = current.to_owned();
                    return true;
                }
            }
            Some(DraftChoice::Discard) => self.cancel(),
            None => {}
        }
        false
    }

    pub fn start_new(&mut self) {
        if self.read_only {
            return;
        }
        self.insert_before = None;
        self.anchor = None;
        self.shared_draft_value = None;
        self.active = Some(Draft {
            cell: Cell::NewResource,
            original: String::new(),
            text: String::new(),
            focus: Some(table::EditFocus::SelectAll),
        });
    }

    pub fn empty_new_resource_column(&self) -> Option<usize> {
        if self.insert_before.is_some() {
            return None;
        }
        self.active
            .as_ref()
            .filter(|draft| draft.cell == Cell::NewResource && draft.text.is_empty())
            .map(|_| self.resource_layout.visual(0))
    }

    pub(super) fn creating_resource(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|draft| draft.cell == Cell::NewResource)
    }

    pub(super) fn task_entry(&self) -> Option<table::TaskGap> {
        match self.active.as_ref()?.cell {
            Cell::NewTask(gap) => Some(gap),
            _ => None,
        }
    }

    pub(super) fn start_task(&mut self, gap: table::TaskGap) {
        self.clear_selection();
        self.shared_draft_value = None;
        self.active = Some(Draft {
            cell: Cell::NewTask(gap),
            original: String::new(),
            text: String::new(),
            focus: Some(table::EditFocus::SelectAll),
        });
    }

    // Keep a draft after an expanded group in the virtual window until it can take focus.
    pub(super) fn reveal_entry(&mut self, row: usize) {
        if self
            .active
            .as_ref()
            .is_some_and(|draft| draft.focus.is_some())
        {
            self.cursor_position = Some((row, 0));
        }
    }

    pub(super) fn insert_button(&self, ui: &Ui, rows: std::ops::Range<usize>) -> Option<usize> {
        if self.creating_resource() || self.task_entry().is_some() || self.suspended {
            return None;
        }
        let mut insert = table::InsertButton::new(ui);
        for cell in &self.positions {
            if rows.contains(&(cell.row - 1)) {
                insert.cell(cell.rect, cell.row - 1);
            }
        }
        insert.show(ui, self.section?)
    }

    pub(super) fn remap_resources(
        &mut self,
        ids: &std::collections::BTreeMap<ResourceId, ResourceId>,
    ) {
        fn remap(
            cell: &mut Cell,
            ids: &std::collections::BTreeMap<ResourceId, ResourceId>,
        ) -> bool {
            let resource = match cell {
                Cell::Resource(id, _)
                | Cell::ResourceChoice(id, _)
                | Cell::ResourceCustom(id, _)
                | Cell::CalculatedResourceCustom(id, _)
                | Cell::Assignment(_, id, _)
                | Cell::Booking(_, id) => id,
                _ => return false,
            };
            if let Some(&assigned) = ids.get(resource)
                && assigned != *resource
            {
                *resource = assigned;
                return true;
            }
            false
        }

        if let Some(id) = self.insert_before
            && let Some(&new_id) = ids.get(&id)
        {
            self.insert_before = Some(new_id);
        }
        let selection_moved = self.selected.as_mut().is_some_and(|cell| remap(cell, ids));
        let editor_moved = self.active.as_mut().is_some_and(|draft| {
            let moved = remap(&mut draft.cell, ids);
            if moved {
                draft.refocus();
            }
            moved
        });
        if selection_moved || editor_moved {
            self.reveal = true;
            self.anchor = None;
        }
    }

    pub fn cancel(&mut self) {
        self.insert_before = None;
        self.active = None;
        self.shared_draft_value = None;
        self.commit = false;
    }

    pub fn dirty(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|draft| draft.text != draft.original)
    }

    pub fn begin_frame(&mut self, suspended: bool) {
        self.resource_row = None;
        self.delete_row = None;
        self.edit_row = None;
        self.shown_last_frame = self.shown;
        self.shown = false;
        self.suspended = suspended;
        self.step_edit = None;
        self.positions.clear();
        self.virtual_section = None;
        self.row = 0;
        self.column = 0;
    }

    pub fn begin_placeholder(&mut self) {
        self.begin_row();
        self.placeholder = true;
    }

    pub fn begin_summary(&mut self, summary: bool) {
        self.begin_row();
        self.summary = summary;
    }

    pub fn begin_row(&mut self) {
        self.placeholder = false;
        self.summary = false;
        self.row += 1;
        self.column = 0;
    }

    pub fn reset_selection(&mut self) {
        self.clear_selection();
        self.clipboard_request = None;
        self.positions.clear();
    }

    pub fn clear_selection(&mut self) {
        self.selected = None;
        self.anchor = None;
        self.cursor_position = None;
        self.selected_section = None;
        self.range_drag = None;
    }

    pub(super) fn select_resource_block(&mut self, visible: &[ResourceId], moved: &[ResourceId]) {
        let mut selected = visible
            .iter()
            .enumerate()
            .filter(|(_, id)| moved.contains(id));
        let Some(first) = selected.next() else { return };
        let (last, &id) = selected.next_back().unwrap_or(first);
        self.clear_selection();
        self.selected = Some(Cell::Resource(id, ResourceField::Name));
        let name = self.resource_layout.visual(0);
        self.cursor_position = Some((last, name));
        self.anchor = Some((first.0, name));
        self.reveal = true;
    }

    pub(super) fn selection(&self) -> Option<GridRange> {
        self.cursor_position
            .map(|position| GridRange::new(self.anchor, position))
    }

    fn keyboard(&mut self, ctx: &Context) -> Option<(GridRange, Id, TableKey)> {
        if self.active()
            || egui::Popup::is_any_open(ctx)
            || table::resize_has_focus(ctx)
            || self.positions.is_empty()
        {
            return None;
        }
        let index = self
            .positions
            .iter()
            .position(|entry| Some(entry.cell) == self.selected);
        let current = &self.positions[index.unwrap_or(0)];
        let position = (current.row - 1, current.column);
        let range = GridRange::new(self.anchor, position);
        let editable = self.can_edit(current.cell);
        match table_keys::read(ctx, editable, true) {
            Some(TableKey::Move {
                row,
                column,
                extend,
            }) => {
                if index.is_none() {
                    self.move_cursor(current.row, current.column, (0, 0), false);
                } else {
                    self.move_cursor(current.row, current.column, (row, column), extend);
                }
            }
            Some(TableKey::Edit) if editable => {
                self.anchor = None;
                self.selected = Some(current.cell);
                self.active = Some(Draft {
                    cell: current.cell,
                    original: current.value.clone(),
                    text: current.value.clone(),
                    focus: Some(table::EditFocus::SelectAll),
                });
                self.reveal = true;
            }
            Some(TableKey::Type(text)) if editable => {
                self.anchor = None;
                self.selected = Some(current.cell);
                self.active = Some(Draft {
                    cell: current.cell,
                    original: current.value.clone(),
                    text,
                    focus: Some(table::EditFocus::End),
                });
                self.reveal = true;
            }
            Some(key @ (TableKey::Copy | TableKey::Paste(_) | TableKey::FillDown)) => {
                let section = current.section;
                return Some((range, section, key));
            }
            _ => {}
        }
        None
    }

    fn move_cursor(&mut self, row: usize, column: usize, (dy, dx): (i32, i32), extend: bool) {
        let next_row = row.saturating_add_signed(dy as isize);
        let next_column = column.saturating_add_signed(dx as isize);
        let next = if dy == 0 {
            self.positions
                .iter()
                .find(|entry| entry.row == row && entry.column == next_column)
        } else {
            self.positions
                .iter()
                .filter(|entry| entry.row == next_row)
                .min_by_key(|entry| entry.column.abs_diff(column))
        };
        if let Some(next) = next {
            let same_table = self
                .selected_section
                .is_none_or(|section| section == next.section);
            if extend && !same_table {
                return;
            }
            self.anchor = extend.then_some(self.anchor.unwrap_or((row - 1, column)));
            self.selected = Some(next.cell);
            self.selected_section = Some(next.section);
            self.cursor_position = Some((next.row - 1, next.column));
            self.reveal = true;
        }
    }

    pub fn sheet_body<R>(
        &mut self,
        ui: &mut Ui,
        id: &str,
        columns: &table::SheetColumns<'_>,
        gutter: f32,
        show: impl FnOnce(&mut Self, &mut Ui) -> R,
    ) -> R {
        let origin = ui.next_widget_position();
        self.sheet_gutter = gutter;
        self.layout.clone_from(&columns.layout);
        if self.sheet {
            self.resource_layout.clone_from(&self.layout);
        }
        let result = self.grid_body(ui, id, columns, show);
        self.layout = Default::default();
        self.sheet_gutter = 0.0;
        let viewport = egui::Rect::from_min_max(origin, ui.clip_rect().max);
        table::sheet_tail(
            ui,
            viewport,
            ui.min_rect().bottom(),
            gutter,
            columns.layout.order.iter().map(|&i| columns[i].1),
        );
        result
    }

    pub fn grid_body<R>(
        &mut self,
        ui: &mut Ui,
        id: &str,
        columns: &[(impl AsRef<str>, f32)],
        show: impl FnOnce(&mut Self, &mut Ui) -> R,
    ) -> R {
        self.first_row = self.row + 1;
        self.section = Some(ui.make_persistent_id(id));
        self.widths = columns.iter().map(|(_, width)| *width).collect();
        let result = egui::Grid::new(id)
            .spacing([0.0, 0.0])
            .min_col_width(0.0)
            .min_row_height(0.0)
            .show(ui, |ui| show(self, ui))
            .inner;
        self.finish_grid(ui);
        result
    }

    fn finish_grid(&mut self, ui: &mut Ui) {
        if self
            .range_drag
            .is_some_and(|(section, _)| Some(section) == self.section)
        {
            table::scroll_selection(ui);
            self.update_range_drag(ui);
        }
        if self.selected_section == self.section
            && let Some(range) = self.selection()
        {
            let bounds = self
                .positions
                .iter()
                .filter(|p| {
                    Some(p.section) == self.section && range.contains((p.row - 1, p.column))
                })
                .fold(egui::Rect::NOTHING, |rect, p| rect.union(p.rect));
            if bounds.is_positive() {
                table::paint_selection(
                    ui.painter(),
                    bounds,
                    Palette::ui(ui),
                    range.first != range.last,
                );
            }
        }
        self.widths.clear();
    }

    /// Reserve the full scroll extent, but only construct cells in the viewport,
    /// at the keyboard cursor and in ranges requested by a clipboard operation.
    pub(super) fn windowed_sheet(
        &mut self,
        ui: &mut Ui,
        id: &str,
        columns: &table::SheetColumns<'_>,
        gutter: f32,
        count: usize,
        mut draw: impl FnMut(&mut Self, &mut Ui, usize),
    ) {
        let section = ui.make_persistent_id(id);
        self.section = Some(section);
        self.virtual_section = self.section;
        self.first_row = 1;
        self.sheet_gutter = gutter;
        self.layout.clone_from(&columns.layout);
        self.widths = columns.iter().map(|(_, width)| *width).collect();
        let width = self.widths.iter().sum::<f32>() + gutter;
        let height = table::ROW_HEIGHT;
        let (_, rect) = ui.allocate_space(egui::vec2(width, count as f32 * height));
        let clip = ui.clip_rect();
        let first = ((clip.top() - rect.top()) / height).floor() as usize;
        let end = ((clip.bottom() - rect.top()) / height).ceil() as usize;
        let viewport = first.saturating_sub(1)..end.saturating_add(1);
        let cursor = self.cursor_position.map(|pos| pos.0);
        let requested = self.clipboard_request.as_ref().map(|(range, _, key)| {
            let last = match key {
                TableKey::Paste(text) => range
                    .first
                    .0
                    .saturating_add(text.bytes().filter(|b| matches!(b, b'\n' | b'\r')).count()),
                _ => range.last.0,
            };
            range.first.0..=last
        });
        for row in 0..count {
            if !viewport.contains(&row)
                && !cursor.is_some_and(|at| row.abs_diff(at) <= 1)
                && !requested.as_ref().is_some_and(|rows| rows.contains(&row))
            {
                continue;
            }
            self.row = row;
            let top = rect.top() + row as f32 * height;
            let bounds =
                egui::Rect::from_min_size(egui::pos2(rect.left(), top), egui::vec2(width, height));
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt((section, row))
                    .max_rect(bounds)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            child.spacing_mut().item_spacing = egui::Vec2::ZERO;
            draw(self, &mut child, row);
        }
        self.row = count;
        self.finish_grid(ui);
        self.layout = Default::default();
        self.sheet_gutter = 0.0;
        table::sheet_tail(
            ui,
            egui::Rect::from_min_max(rect.min, clip.max),
            rect.bottom(),
            gutter,
            columns.layout.order.iter().map(|&i| columns[i].1),
        );
    }

    fn stripe(&self) -> Option<usize> {
        (!self.placeholder).then(|| self.row.saturating_sub(self.first_row))
    }

    fn row_selected(&self) -> bool {
        self.cursor_position
            .is_some_and(|position| position.0 + 1 == self.row)
    }

    pub fn outline_gutter(&self, ui: &mut Ui) -> (egui::Rect, Ui) {
        table::pinned_gutter(
            ui,
            Id::new(("sheet-gutter", self.row)),
            self.sheet_gutter,
            self.stripe(),
            self.row_selected(),
        )
    }

    pub fn row_gutter(&self, ui: &mut Ui) -> egui::Rect {
        if self.sheet_gutter == 0.0 {
            return egui::Rect::NOTHING;
        }
        table::grid_slot(
            ui,
            Id::new(("sheet-gutter", self.row)),
            self.sheet_gutter,
            self.stripe(),
            true,
            self.row_selected(),
        )
        .0
    }

    fn slot<R>(
        &mut self,
        ui: &mut Ui,
        id: Cell,
        show: impl FnOnce(&mut Self, &mut Ui, egui::Rect) -> R,
    ) -> R {
        let width = self.widths[self.column];
        let (rect, mut cell) = table::grid_slot_at(
            ui,
            Id::new(id),
            width,
            self.stripe(),
            self.layout.visual(self.column) == 0 && self.sheet_gutter == 0.0,
            self.row_selected(),
            self.layout.offset(self.column),
        );
        if !self.placeholder && !self.can_edit(id) {
            table::shade_calculated(&mut cell, rect);
        }
        show(self, &mut cell, rect)
    }

    fn record(
        &mut self,
        ui: &Ui,
        rect: egui::Rect,
        cell: Cell,
        response: &Response,
        value: String,
    ) {
        if let Some(id) = self.resource_row {
            crate::menu::context(response, |ui| {
                if crate::menu::item_with(ui, "Edit details", !self.read_only, None, false)
                    .clicked()
                {
                    self.edit_row = Some(id);
                    ui.close();
                }
                if crate::menu::item_with(
                    ui,
                    "Delete",
                    !self.read_only,
                    Some("Delete".into()),
                    true,
                )
                .clicked()
                {
                    self.delete_row = Some((id, self.row - 1));
                    ui.close();
                }
            });
        }
        if self.active.is_none()
            && response.drag_started_by(egui::PointerButton::Primary)
            && let Some(section) = self.section
        {
            self.select_cell(ui, cell);
            self.range_drag = Some((
                section,
                self.anchor
                    .unwrap_or((self.row - 1, self.layout.visual(self.column))),
            ));
            response.request_focus();
        }
        self.positions.push(CellPosition {
            cell,
            section: self.section.expect("cell is displayed inside a table"),
            row: self.row,
            column: self.layout.visual(self.column),
            value,
            rect,
        });
        self.column += 1;
        let position = (self.row - 1, self.layout.visual(self.column - 1));
        if let Some(target) = cell_target(cell) {
            self.paint_target(ui, response, target);
        }
        if self.selected == Some(cell) {
            self.cursor_position = Some(position);
            self.selected_section = self.section;
        }
        let active = self
            .active
            .as_ref()
            .map_or(self.selected == Some(cell), |draft| draft.cell == cell);
        if active && self.reveal {
            ui.scroll_to_rect(rect, None);
            if response.enabled() && (self.active.is_none() && self.sheet || !self.can_edit(cell)) {
                response.request_focus();
            }
            ui.ctx().request_repaint();
            self.reveal = false;
        }
    }

    fn update_range_drag(&mut self, ui: &Ui) {
        let ctx = ui.ctx();
        let Some((section, anchor)) = self.range_drag else {
            return;
        };
        let (pointer, down) =
            ctx.input(|input| (input.pointer.interact_pos(), input.pointer.primary_down()));
        let clip = ui.clip_rect();
        if clip.is_positive()
            && let Some(pointer) = pointer.map(|p| clip.clamp(p))
            && let Some(cell) = self
                .positions
                .iter()
                .find(|cell| cell.section == section && cell.rect.contains(pointer))
            && self.selected != Some(cell.cell)
        {
            self.selected = Some(cell.cell);
            self.selected_section = Some(section);
            self.cursor_position = Some((cell.row - 1, cell.column));
            self.anchor = Some(anchor);
            ctx.request_repaint();
        }
        if !down {
            self.range_drag = None;
        }
    }

    pub fn paint_target(&self, ui: &Ui, response: &Response, target: PresenceTarget) {
        crate::workspace::paint_presence(
            ui.painter(),
            response,
            self.peers
                .iter()
                .filter(|peer| peer.activity.target == Some(target)),
        );
    }

    fn select_cell(&mut self, ui: &Ui, cell: Cell) {
        if self.selected_section == self.section && ui.input(|input| input.modifiers.shift) {
            self.anchor = self.anchor.or(self.cursor_position);
        } else {
            self.anchor = None;
        }
        self.selected = Some(cell);
        self.selected_section = self.section;
        self.cursor_position = Some((self.row - 1, self.layout.visual(self.column)));
    }

    fn display_label(
        &self,
        ui: &mut Ui,
        rect: egui::Rect,
        cell: Cell,
        label: RichText,
    ) -> Response {
        let value = label.text().to_owned();
        let response = table::cell_response(
            ui,
            rect,
            ui.make_persistent_id("value"),
            egui::Sense::click_and_drag(),
        );
        response.widget_info(|| {
            let label = if value.is_empty() {
                "Empty cell"
            } else {
                &value
            };
            egui::WidgetInfo::selected(
                egui::WidgetType::Button,
                ui.is_enabled(),
                self.selected == Some(cell),
                label,
            )
        });
        table::cell_access(
            &response,
            if value.is_empty() {
                "Empty cell"
            } else {
                &value
            },
            &value,
            self.selected == Some(cell),
        );
        let label = if self.summary {
            table::bold(label)
        } else {
            label
        };
        match cell {
            Cell::TaskIdLabel(_) => {
                let palette = Palette::ui(ui);
                let font = if self.summary {
                    egui::FontId::new(12.0, table::bold_family())
                } else {
                    egui::FontId::proportional(12.0)
                };
                table::paint_font_label(ui.painter(), rect, &value, font, palette.muted, true, 0.0);
            }
            Cell::AssignResource(_) => {
                let palette = Palette::ui(ui);
                table::paint_label(ui.painter(), rect, &value, 12.0, palette.muted, false, 9.0);
            }
            _ => table::label(ui, rect, label),
        }
        response
    }

    pub fn label(&mut self, ui: &mut Ui, label: impl Into<RichText>) {
        let id = if self.virtual_section.is_some() && self.section == self.virtual_section {
            ui.make_persistent_id(("display", self.column))
        } else {
            ui.next_auto_id()
        };
        self.row_label(ui, Cell::Display(id), label);
    }

    pub fn row_label(&mut self, ui: &mut Ui, cell: Cell, label: impl Into<RichText>) -> Response {
        self.indented_row_label(ui, cell, label, 0.0)
    }

    pub fn indented_row_label(
        &mut self,
        ui: &mut Ui,
        cell: Cell,
        label: impl Into<RichText>,
        inset: f32,
    ) -> Response {
        self.row_label_with_toggle(ui, cell, label, inset, None).0
    }

    pub fn row_label_with_toggle(
        &mut self,
        ui: &mut Ui,
        cell: Cell,
        label: impl Into<RichText>,
        inset: f32,
        collapsed: Option<bool>,
    ) -> (Response, bool) {
        self.slot(ui, cell, |table, ui, rect| {
            let label = label.into();
            let value = label.text().to_owned();
            let mut content = rect;
            content.min.x = (content.min.x + inset).min(content.max.x);
            ui.add_space(content.left() - rect.left());
            let response = table.display_label(ui, content, cell, label);
            let toggled = collapsed.is_some_and(|closed| {
                ui.ctx().accesskit_node_builder(response.id, |node| {
                    node.set_expanded(!closed);
                });
                table::summary_toggle(ui, ui.painter(), rect, response.id.with("summary"), closed)
                    .clicked()
            });
            if response.clicked() || toggled {
                table.select_cell(ui, cell);
            }
            table.record(ui, rect, cell, &response, value);
            (response, toggled)
        })
    }

    pub fn assignment_planned_work(
        &mut self,
        ui: &mut Ui,
        plan: &Plan,
        row: &AssignmentTiming,
        date: NaiveDate,
        days: u16,
    ) {
        let work = row.planned_regular_work(date, days.into());
        let value = if work.is_zero() {
            String::new()
        } else {
            work.display_with_units(plan.work_time_units).to_string()
        };
        if row.units.is_some() && !row.completed {
            let label = if value.is_empty() {
                "—".to_owned()
            } else {
                value.clone()
            };
            self.cell(
                ui,
                Cell::Assignment(
                    row.task,
                    row.resource,
                    AssignmentField::PlannedWork(date, days),
                ),
                value,
                label,
            );
        } else {
            self.label(ui, if work.is_zero() { "—".into() } else { value });
        }
    }

    pub fn assignment_hour_work(
        &mut self,
        ui: &mut Ui,
        plan: &Plan,
        row: &AssignmentTiming,
        hour: chrono::NaiveDateTime,
        work: WorkDuration,
        actual: Option<bool>,
    ) {
        let editable = row.units.is_some() && (actual.is_some() || !row.completed);
        let text = if work.is_zero() {
            String::new()
        } else {
            work.display_with_units(plan.work_time_units).to_string()
        };
        let label = if text.is_empty() {
            "—".into()
        } else {
            text.clone()
        };
        if editable {
            let field = actual.map_or(AssignmentField::PlannedHour(hour), |overtime| {
                AssignmentField::ActualHour(hour, overtime)
            });
            self.cell(
                ui,
                Cell::Assignment(row.task, row.resource, field),
                text,
                label,
            );
        } else {
            self.label(ui, label);
        }
    }

    pub fn assignment_contour(&mut self, ui: &mut Ui, plan: &Plan, row: &AssignmentTiming) {
        if row.units.is_none() {
            self.label(ui, "—");
            return;
        }
        let contour = plan.resources.tasks[&row.task]
            .planning
            .assignments
            .get(&row.resource)
            .map_or(jacaplan_core::WorkContour::Flat, |detail| detail.contour)
            .to_string();
        self.cell(
            ui,
            Cell::Assignment(row.task, row.resource, AssignmentField::Contour),
            contour.clone(),
            contour,
        );
    }

    pub fn assignment_cost(
        &mut self,
        ui: &mut Ui,
        row: &AssignmentTiming,
        field: AssignmentField,
        cents: u128,
        currency: &str,
        editable: bool,
    ) {
        let label = crate::resources::money(cents, currency);
        if editable {
            let input = if cents == 0 && field != AssignmentField::CompletedActualCost(None) {
                String::new()
            } else {
                jacaplan_core::display_minor_units(cents).to_string()
            };
            self.cell(
                ui,
                Cell::Assignment(row.task, row.resource, field),
                input,
                label,
            );
        } else {
            self.label(ui, label);
        }
    }

    pub fn cell(
        &mut self,
        ui: &mut Ui,
        cell: Cell,
        value: String,
        label: impl Into<RichText>,
    ) -> bool {
        let options = match cell {
            Cell::Task(_, TaskField::FixedCostAccrual) => {
                ["Start", "Prorated", "End"].map(String::from).into()
            }
            Cell::Task(_, TaskField::EarnedValueMethod) => [
                jacaplan_core::EarnedValueMethod::PercentComplete,
                jacaplan_core::EarnedValueMethod::PhysicalPercentComplete,
            ]
            .map(|method| method.label().to_owned())
            .into(),
            Cell::Assignment(_, _, AssignmentField::Contour) => jacaplan_core::WorkContour::ALL
                .map(|contour| contour.to_string())
                .into(),
            _ => Vec::new(),
        };
        self.cell_with_options(ui, cell, value, label, None, &options)
    }

    pub(super) fn cell_with_options(
        &mut self,
        ui: &mut Ui,
        cell: Cell,
        value: String,
        label: impl Into<RichText>,
        hint: Option<&str>,
        options: &[String],
    ) -> bool {
        self.slot(ui, cell, |table, ui, rect| {
            table.editable_cell(
                ui,
                rect,
                cell,
                CellContent {
                    value,
                    label: label.into(),
                    hint,
                    options,
                    assignment: None,
                },
            )
        })
    }

    pub(super) fn assign_resource(&mut self, ui: &mut Ui, plan: &Plan, task: TaskId) {
        let cell = Cell::AssignResource(task);
        self.slot(ui, cell, |table, ui, rect| {
            table.editable_cell(
                ui,
                rect,
                cell,
                CellContent {
                    value: String::new(),
                    label: "Assign Resource".into(),
                    hint: Some("Type a name or #ID, then choose a resource or press Enter"),
                    options: &[],
                    assignment: Some((plan, task)),
                },
            )
        });
    }

    fn editable_cell(
        &mut self,
        ui: &mut Ui,
        rect: egui::Rect,
        cell: Cell,
        content: CellContent<'_>,
    ) -> bool {
        let CellContent {
            value,
            label,
            hint,
            options,
            assignment,
        } = content;
        let editor_id = ui.make_persistent_id(("resource-cell", cell));
        let editable = self.can_edit(cell);
        let label = if !editable && !matches!(cell, Cell::Display(_)) {
            label.weak()
        } else {
            label
        };
        if let Some(draft) = self.active.as_mut().filter(|draft| draft.cell == cell) {
            if self.shared_draft_value.is_some() {
                if matches!(
                    self.shared_draft_value,
                    Some(SharedDraftValue::Awaiting | SharedDraftValue::Unavailable)
                ) {
                    ui.ctx().request_repaint();
                }
                if draft.text == draft.original {
                    draft.original = value.clone();
                    draft.text = value.clone();
                }
                self.shared_draft_value = Some(SharedDraftValue::Current(value.clone()));
            }
            self.shown = true;
            let focused = ui.memory(|memory| memory.has_focus(editor_id));
            let step = focused.then(|| table_keys::read_step(ui.ctx())).flatten();
            let focus = (!self.suspended).then(|| draft.focus.take()).flatten();
            let font = if matches!(cell, Cell::AssignResource(_)) {
                egui::FontId::proportional(12.0)
            } else {
                egui::TextStyle::Body.resolve(ui.style())
            };
            let (response, picked, keep_editing) = if let Some((plan, task)) = assignment {
                let result = table::resource_picker::edit(
                    ui,
                    rect,
                    editor_id,
                    &mut draft.text,
                    table::resource_picker::Field::Assignments(plan, Some(task)),
                    table::resource_picker::Cell { focus, font, step },
                );
                (result.response, result.picked, result.keep_editing)
            } else if options.is_empty() {
                let width = ui.available_width();
                let mut output = table::cell_editor(
                    ui,
                    &mut draft.text,
                    editor_id,
                    egui::vec2(width, rect.height()),
                    font,
                    egui::Margin::symmetric(4, 2),
                    "",
                );
                if let Some(focus) = focus {
                    output.response.request_focus();
                    if matches!(cell, Cell::NewResource | Cell::NewTask(_)) {
                        output.response.scroll_to_me(None);
                    }
                    focus.place(&mut output, &draft.text, ui.ctx());
                }
                (output.response, false, false)
            } else {
                let output = table::dropdown::edit(
                    ui,
                    rect,
                    editor_id,
                    &mut draft.text,
                    options,
                    table::dropdown::EditOptions {
                        focus,
                        autocomplete: true,
                        font,
                    },
                );
                (output.response, output.picked, output.keep_editing)
            };
            let step = step.or_else(|| {
                response
                    .lost_focus()
                    .then(|| table_keys::read_step(ui.ctx()))
                    .flatten()
            });
            if step.is_some() && !picked {
                table::dropdown::complete(&mut draft.text, options);
            }
            self.commit |= picked
                || step.is_some()
                || !keep_editing && cell != Cell::NewResource && response.lost_focus();
            self.record(ui, rect, cell, &response, value);
            if let Some(step) = step
                && !matches!(cell, Cell::AssignResource(_))
            {
                self.step_edit = Some((self.row, self.layout.visual(self.column - 1), step));
            }
            false
        } else {
            let mut response = self.display_label(ui, rect, cell, label);
            if editable {
                response = response.on_hover_text(hint.unwrap_or(if cell == Cell::NewResource {
                    "Add a resource"
                } else {
                    "Click the selected cell, press F2, or type to edit"
                }));
            }
            let selected = self.selected == Some(cell);
            let arrow = editable
                && selected
                && (!options.is_empty() || assignment.is_some())
                && table::dropdown::arrow(ui, rect, editor_id).clicked();
            if arrow {
                table::dropdown::open(ui, editor_id);
            }
            let clicked = response.clicked() || arrow;
            if clicked {
                self.select_cell(ui, cell);
                self.commit |= self.active.is_some();
            }
            let focus = if arrow {
                Some(table::EditFocus::SelectAll)
            } else if editable && clicked && !ui.input(|input| input.modifiers.shift) {
                let pointer = response.interact_pointer_pos().map(table::EditFocus::At);
                if matches!(cell, Cell::NewResource | Cell::AssignResource(_)) {
                    Some(pointer.unwrap_or(table::EditFocus::SelectAll))
                } else if selected {
                    pointer
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(focus) = focus {
                self.next = Some(Draft {
                    cell,
                    original: value.clone(),
                    text: value.clone(),
                    focus: Some(focus),
                });
                self.commit |= self.active.is_some();
            }
            self.record(ui, rect, cell, &response, value);
            clicked
        }
    }

    fn range_values(&self, section: Id, range: GridRange) -> Vec<Vec<String>> {
        let width = range.last.1 - range.first.1 + 1;
        let mut rows = vec![vec![String::new(); width]; range.last.0 - range.first.0 + 1];
        for cell in &self.positions {
            let position = (cell.row - 1, cell.column);
            if cell.section == section && range.contains(position) {
                rows[position.0 - range.first.0][position.1 - range.first.1]
                    .clone_from(&cell.value);
            }
        }
        rows
    }

    fn take_command(&self, plan: &Plan, new_kind: ResourceKind) -> Result<Option<Command>, String> {
        let Some(draft) = &self.active else {
            return Ok(None);
        };
        if draft.text == draft.original
            || matches!(
                draft.cell,
                Cell::NewResource | Cell::NewTask(_) | Cell::AssignResource(_)
            ) && draft.text.trim().is_empty()
        {
            return Ok(None);
        }
        if matches!(&self.shared_draft_value, Some(SharedDraftValue::Current(current)) if current == &draft.text)
        {
            return Ok(None);
        }
        let text = if matches!(draft.cell, Cell::ResourceCustom(..)) {
            &draft.text
        } else {
            draft.text.trim()
        };
        draft.cell.command(plan, text, new_kind).map(Some)
    }
}

impl App {
    pub(super) fn task_usage_keyboard(&mut self, ctx: &Context) {
        self.table_clipboard_keyboard(ctx, false);
    }

    pub(super) fn resource_grid_keyboard(&mut self, ctx: &Context) {
        let sheet = self.resource_view.page == crate::resources::ResourcePage::Sheet;
        self.table_clipboard_keyboard(ctx, sheet);
    }

    fn table_clipboard_keyboard(&mut self, ctx: &Context, sheet: bool) {
        let Some((range, section, key)) = self.resource_view.table.keyboard(ctx) else {
            return;
        };
        if self.resource_view.table.virtual_section == Some(section) {
            // The next paint materializes the requested off-screen rows.
            self.resource_view.table.clipboard_request = Some((range, section, key));
        } else {
            self.apply_clipboard_key(ctx, sheet, range, section, key);
        }
    }

    pub(super) fn finish_usage_clipboard(&mut self, ctx: &Context) {
        let table = &mut self.resource_view.table;
        if let Some((range, section, key)) = table.clipboard_request.take()
            && table.virtual_section == Some(section)
        {
            self.apply_clipboard_key(ctx, false, range, section, key);
        }
    }

    fn apply_clipboard_key(
        &mut self,
        ctx: &Context,
        sheet: bool,
        range: GridRange,
        section: Id,
        key: TableKey,
    ) {
        if matches!(key, TableKey::Copy) {
            let table = &self.resource_view.table;
            let values = if sheet {
                let plan = self.session.plan();
                self.resource_view
                    .visible_resources(&self.session)
                    .into_iter()
                    .skip(range.first.0)
                    .take(range.last.0 - range.first.0 + 1)
                    .map(|id| {
                        sheet_values(
                            plan,
                            self.session.schedule(),
                            &plan.resources.pool[&id],
                            range,
                            &table.resource_layout,
                        )
                    })
                    .collect()
            } else {
                table.range_values(section, range)
            };
            table_keys::copy(ctx, &values);
            return;
        }
        if !sheet {
            let table = &self.resource_view.table;
            let paste = match key {
                TableKey::Paste(text) => table_keys::GridPaste::parse(range.first, &text),
                TableKey::FillDown if range.first.0 < range.last.0 => {
                    let first_row =
                        GridRange::new(Some(range.first), (range.first.0, range.last.1));
                    let source = table
                        .range_values(section, first_row)
                        .pop()
                        .unwrap_or_default();
                    Ok(table_keys::GridPaste::fill_down(range, source))
                }
                _ => return,
            };
            match paste.and_then(|paste| self.usage_paste(section, paste)) {
                Ok(command) => {
                    self.command(command);
                }
                Err(error) => self.error = Some(error),
            }
            return;
        }
        let plan = self.session.plan();
        match key {
            TableKey::Paste(text) => self.paste_resource_sheet(range.first, &text),
            TableKey::FillDown if range.first.0 < range.last.0 => {
                let rows = self.resource_view.visible_resources(&self.session);
                if range.last.0 >= rows.len() {
                    return;
                }
                let source = &plan.resources.pool[&rows[range.first.0]];
                let values = sheet_values(
                    plan,
                    self.session.schedule(),
                    source,
                    range,
                    &self.resource_view.table.resource_layout,
                );
                let paste = table_keys::GridPaste::fill_down(range, values);
                self.apply_resource_cells(&rows, paste.start, paste.rows);
            }
            _ => {}
        }
    }

    fn usage_paste(&self, section: Id, paste: table_keys::GridPaste) -> Result<Command, String> {
        let table = &self.resource_view.table;
        let first = if table.virtual_section == Some(section) {
            0
        } else {
            table
                .positions
                .iter()
                .find(|cell| cell.section == section)
                .map_or(0, |cell| cell.row - 1)
        };
        let entries: std::collections::BTreeMap<_, _> = table
            .positions
            .iter()
            .filter(|cell| cell.section == section)
            .map(|cell| ((cell.row - 1, cell.column), cell))
            .collect();
        let mut edit = jacaplan_core::GridEdit::new(self.session.plan(), self.session.schedule());
        for (position, text) in paste.cells() {
            let location = (position.0 - first, position.1);
            let cell = entries
                .get(&position)
                .ok_or_else(|| table_keys::location(location, "The paste exceeds this table."))?;
            if cell.value == text {
                continue;
            }
            if !table.can_edit(cell.cell) {
                if text.is_empty() {
                    continue;
                }
                return Err(table_keys::location(location, "This cell is read-only."));
            }
            let command = cell
                .cell
                .command(edit.plan(), text.trim(), self.resource_view.new_kind)
                .map_err(|error| table_keys::location(location, error))?;
            edit.push(command)
                .map_err(|error| table_keys::location(location, error))?;
        }
        Ok(edit.finish())
    }

    pub(super) fn delete_selected_resources(&mut self) {
        self.delete_resource_rows(None);
    }

    pub(super) fn delete_resource_rows(&mut self, clicked: Option<(ResourceId, usize)>) {
        if self.resource_view.page != crate::resources::ResourcePage::Sheet
            || !self.project_access().resources.edit
        {
            return;
        }
        let selected = self.resource_view.table.selection().filter(|range| {
            clicked.is_none_or(|(_, row)| (range.first.0..=range.last.0).contains(&row))
        });
        let ids: Vec<_> = if let Some(range) = selected {
            self.resource_view
                .visible_resources(&self.session)
                .into_iter()
                .skip(range.first.0)
                .take(range.last.0 - range.first.0 + 1)
                .collect()
        } else {
            clicked.into_iter().map(|(id, _)| id).collect()
        };
        if !ids.is_empty() && self.finish_table_edit() {
            self.resource_view.dialog = Some(crate::resources::ResourceDialog::Delete(ids));
        }
    }

    pub(super) fn paste_resource_sheet(&mut self, start: Position, text: &str) {
        let rows = self.resource_view.visible_resources(&self.session);
        self.paste_resource_rows(&rows, start, text);
    }

    pub(super) fn paste_resource_rows(&mut self, rows: &[ResourceId], start: Position, text: &str) {
        match table_keys::clipboard(text) {
            Ok(matrix) => self.apply_resource_cells(rows, start, matrix),
            Err(error) => self.error = Some(error),
        }
    }

    fn apply_resource_cells(
        &mut self,
        rows: &[ResourceId],
        start: Position,
        matrix: Vec<Vec<String>>,
    ) {
        let next = rows.len();
        match sheet_batch(
            &self.session,
            rows,
            self.resource_view.new_kind,
            self.session.next_resource_id(),
            start,
            &matrix,
            &self.resource_view.table.resource_layout,
        ) {
            Ok(commands) => {
                if self.command(Command::Batch(commands)) && start.0 + matrix.len() > next {
                    self.resource_view.selected = self
                        .session
                        .plan()
                        .resources
                        .pool
                        .keys()
                        .next_back()
                        .copied();
                }
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub(super) fn finish_table_edit(&mut self) -> bool {
        let table = &mut self.resource_view.table;
        if !table.active() {
            return true;
        }
        if table.shared_draft_blocked() {
            table.commit = false;
            return false;
        }
        if let Some(draft) = table
            .active
            .as_ref()
            .filter(|draft| draft.cell == Cell::NewResourceKind)
        {
            match parse_resource_kind(draft.text.trim()) {
                Ok(kind) => {
                    self.resource_view.new_kind = kind;
                    table.cancel();
                    return true;
                }
                Err(error) => {
                    self.error = Some(error);
                    table.commit = false;
                    return false;
                }
            }
        }
        let plan = self.session.plan();
        let command = table
            .take_command(plan, self.resource_view.new_kind)
            .and_then(|command| {
                let Some(anchor) = table.insert_before else {
                    return Ok(command);
                };
                let Some(save) = command else { return Ok(None) };
                let mut rules = plan.resource_sheet_view.clone();
                let mut order = rules.resource_ids(plan);
                let index = order
                    .iter()
                    .position(|&id| id == anchor)
                    .ok_or("The resource below the new row was removed.")?;
                order.insert(index, self.session.next_resource_id());
                rules.resource_order = order;
                Ok(Some(Command::Batch(vec![
                    save,
                    Command::SetResourceSheetView(rules),
                ])))
            });
        let creating = table.creating_resource() && matches!(&command, Ok(Some(_)));
        let saved = match command {
            Ok(Some(command)) => self.command(command),
            Ok(None) => true,
            Err(error) => {
                self.error = Some(error);
                false
            }
        };
        let table = &mut self.resource_view.table;
        table.commit = false;
        if saved {
            table.cancel();
        } else if let Some(draft) = &mut table.active {
            draft.refocus();
        }
        if saved && creating {
            self.resource_view.selected = self
                .session
                .plan()
                .resources
                .pool
                .keys()
                .next_back()
                .copied();
        }
        saved
    }

    pub(super) fn apply_table_actions(&mut self) {
        if self.error.is_some()
            || self.finish_forecast.is_some()
            || self.pending.is_some()
            || self.resource_view.dialog.is_some()
        {
            let table = &mut self.resource_view.table;
            if let Some(draft) = &mut table.active {
                draft.refocus();
            }
            table.commit = false;
            table.next = None;
            return;
        }
        let table = &mut self.resource_view.table;
        if let Some(selected) = table.selected
            && !table
                .positions
                .iter()
                .any(|position| position.cell == selected)
        {
            table.clear_selection();
        }
        if matches!(table.shared_draft_value, Some(SharedDraftValue::Awaiting)) {
            table.shared_draft_value = Some(SharedDraftValue::Unavailable);
        }
        let ready = !(table.commit || table.active() && table.shown_last_frame && !table.shown)
            || self.finish_table_edit();
        let table = &mut self.resource_view.table;
        let next = table.next.take();
        let step = table.step_edit.take();
        if ready {
            if next.is_none()
                && let Some((row, column, step)) = step
            {
                table.move_cursor(row, column, step, false);
            }
            if let Some(next) = next {
                table.shared_draft_value = None;
                table.active = Some(next);
            }
        }
    }
}

impl Cell {
    fn command(self, plan: &Plan, text: &str, new_kind: ResourceKind) -> Result<Command, String> {
        match self {
            Self::ResourceCustom(id, field) => Ok(Command::SetCustomFieldValue {
                field,
                row: id.0,
                value: crate::locale::DateInput::project(plan).custom_value(field, text)?,
            }),
            Self::Display(_)
            | Self::TaskRow(_)
            | Self::TaskIdLabel(_)
            | Self::Booking(..)
            | Self::CalculatedResourceCustom(..)
            | Self::NewResourceKind => Err("This cell is calculated.".into()),
            Self::ResourceChoice(id, field) => {
                let choice = match field {
                    PresenceResourceField::Kind => Choice::Kind(id, parse_resource_kind(text)?),
                    PresenceResourceField::Accrual => Choice::Accrual(
                        id,
                        match text.to_ascii_lowercase().as_str() {
                            "start" => Accrual::Start,
                            "prorated" => Accrual::Prorated,
                            "finish" | "end" => Accrual::Finish,
                            _ => return Err("Choose Start, Prorated or Finish.".into()),
                        },
                    ),
                    PresenceResourceField::BaseCalendar => Choice::Calendar(
                        id,
                        if text.is_empty() || text.eq_ignore_ascii_case("Project calendar") {
                            None
                        } else {
                            Some(
                                plan.resources
                                    .calendars
                                    .get_key_value(text)
                                    .map(|(key, _)| key)
                                    .or_else(|| {
                                        plan.resources
                                            .calendars
                                            .keys()
                                            .find(|name| name.eq_ignore_ascii_case(text))
                                    })
                                    .ok_or("Choose an available base calendar.")?
                                    .clone(),
                            )
                        },
                    ),
                    _ => return Err("This field has no predefined choices.".into()),
                };
                choice.command(plan)
            }
            Self::Assignment(task, id, AssignmentField::RateTable) => {
                let table = RateTable::ALL
                    .into_iter()
                    .find(|table| format!("{table:?}").eq_ignore_ascii_case(text))
                    .ok_or("Choose a rate table from A to E.")?;
                Choice::Rate(task, id, table).command(plan)
            }
            Self::NewTask(gap) => Ok(gap.new_task(plan, text)),
            Self::NewResource => Ok(Command::SaveResource(Resource::new(
                ResourceId(0),
                text,
                new_kind,
            ))),
            Self::AssignResource(id) => {
                let index = plan.index(id).ok_or("The task no longer exists.")?;
                if !crate::gantt_fields::has_resource_editor(plan, index) {
                    return Err("This task cannot have resource assignments.".into());
                }
                let mut settings = plan.assignment_settings(id);
                let additions =
                    crate::gantt_fields::parse_resource_assignments(plan, id, text, None)?;
                for (resource, amount) in additions {
                    settings.assignments.entry(resource).or_insert(amount);
                }
                Ok(Command::SetTaskResources { id, settings })
            }
            Self::Task(id, field) => {
                use jacaplan_core::TaskProgressEdit;
                let at = || {
                    (!text.is_empty())
                        .then(|| crate::parse_task_datetime(text))
                        .transpose()
                };
                let edit = match field {
                    TaskField::PlannedWork(date, days) => {
                        return Ok(Command::SetAssignmentPeriodWork {
                            task: id,
                            resource: None,
                            date,
                            days,
                            work: if text.is_empty() {
                                WorkDuration::ZERO
                            } else {
                                parse_duration(text, plan.work_time_units)?
                            },
                        });
                    }
                    TaskField::FixedCost | TaskField::FixedCostAccrual => {
                        let mut cost = plan.fixed_cost(id);
                        if field == TaskField::FixedCost {
                            cost.cents = if text.trim().is_empty() {
                                0
                            } else {
                                number(text, 2, MAX_MONEY)?
                            };
                        } else {
                            cost.accrual = match text.trim().to_ascii_lowercase().as_str() {
                                "start" => Accrual::Start,
                                "" | "prorated" => Accrual::Prorated,
                                "end" | "finish" => Accrual::Finish,
                                _ => return Err("Enter Start, Prorated or End.".into()),
                            };
                        }
                        return Ok(Command::SetFixedCost { task: id, cost });
                    }
                    TaskField::ActualStart => TaskProgressEdit::ActualStart(at()?),
                    TaskField::ActualFinish => TaskProgressEdit::ActualFinish(at()?),
                    TaskField::RemainingDuration => {
                        let duration = (!text.is_empty())
                            .then(|| crate::parse_task_duration(text, plan.work_time_units))
                            .transpose()?;
                        if let Some(duration) = duration
                            && !duration.length.is_zero()
                        {
                            let index = plan.index(id).ok_or("The task no longer exists.")?;
                            let basis = plan
                                .manual_schedule(id)
                                .and_then(jacaplan_core::ManualSchedule::task_duration)
                                .map_or(plan.tasks[index].duration_basis, |input| input.basis);
                            if duration.basis != basis {
                                return Err(
                                    "Use the same duration units as the task, such as 2h or 2eh."
                                        .into(),
                                );
                            }
                        }
                        TaskProgressEdit::RemainingDuration(duration.map(|input| input.length))
                    }
                    TaskField::Progress => TaskProgressEdit::Percent(crate::parse_progress(text)?),
                    TaskField::PhysicalProgress => {
                        let (method, _) = plan.task_earned_value(id);
                        let value = text.trim().trim_end_matches('%').trim();
                        let physical_percent_complete = if value.is_empty() {
                            None
                        } else {
                            Some(value.parse::<u8>().ok().filter(|&percent| percent <= 100)
                                .ok_or("Enter a whole physical percentage from 0 to 100, or clear the cell.")?)
                        };
                        return Ok(Command::SetTaskEarnedValue {
                            id,
                            method,
                            physical_percent_complete,
                        });
                    }
                    TaskField::EarnedValueMethod => {
                        use jacaplan_core::EarnedValueMethod;
                        let method = match text.trim().to_ascii_lowercase().as_str() {
                            "% complete" | "percent complete" | "duration" => {
                                EarnedValueMethod::PercentComplete
                            }
                            "physical % complete" | "physical percent complete" | "physical" => {
                                EarnedValueMethod::PhysicalPercentComplete
                            }
                            _ => return Err("Enter Duration or Physical.".into()),
                        };
                        let (_, physical_percent_complete) = plan.task_earned_value(id);
                        return Ok(Command::SetTaskEarnedValue {
                            id,
                            method,
                            physical_percent_complete,
                        });
                    }
                };
                Ok(Command::SetTaskProgress { id, edit })
            }
            Self::Resource(id, field) => {
                let mut resource = resource(plan, id)?;
                set_resource_field(&mut resource, field, text)?;
                Ok(Command::SaveResource(resource))
            }
            Self::Assignment(task, id, field) => {
                if let AssignmentField::PlannedHour(hour) | AssignmentField::ActualHour(hour, _) =
                    field
                {
                    let work = if text.is_empty() {
                        WorkDuration::ZERO
                    } else {
                        parse_duration(text, plan.work_time_units)?
                    };
                    return Ok(match field {
                        AssignmentField::ActualHour(_, overtime) => {
                            Command::SetAssignmentHourActual {
                                task,
                                resource: id,
                                hour,
                                overtime,
                                work,
                            }
                        }
                        _ => Command::SetAssignmentHourWork {
                            task,
                            resource: Some(id),
                            hour,
                            work,
                        },
                    });
                }
                if let AssignmentField::PlannedWork(date, days) = field {
                    return Ok(Command::SetAssignmentPeriodWork {
                        task,
                        resource: Some(id),
                        date,
                        days,
                        work: if text.is_empty() {
                            WorkDuration::ZERO
                        } else {
                            parse_duration(text, plan.work_time_units)?
                        },
                    });
                }
                if field == AssignmentField::Contour {
                    let contour = jacaplan_core::WorkContour::ALL.into_iter()
                        .find(|contour| contour.to_string().eq_ignore_ascii_case(text))
                        .ok_or("Enter Flat, Back loaded, Front loaded, Double peak, Early peak, Late peak, Bell, or Turtle.")?;
                    return Ok(Command::SetAssignmentContour {
                        task,
                        resource: id,
                        contour,
                    });
                }

                if let AssignmentField::CompletedActualCost(date) = field {
                    use jacaplan_core::{CompletedActualCost, CompletedActualCostEdit};
                    let cents = (!text.trim().is_empty())
                        .then(|| number(text, 2, MAX_MONEY))
                        .transpose()?;
                    let edit = if let Some(date) = date {
                        CompletedActualCostEdit::Day {
                            date,
                            cents: cents.unwrap_or_default(),
                        }
                    } else {
                        CompletedActualCostEdit::Replace(cents.map(|cents| {
                            CompletedActualCost::Total {
                                cents,
                                overtime_cents: None,
                            }
                        }))
                    };
                    return Ok(Command::SetCompletedAssignmentActualCost {
                        task,
                        resource: id,
                        edit,
                    });
                }
                if matches!(
                    field,
                    AssignmentField::ActualCost(_) | AssignmentField::ActualOvertimeCost
                ) {
                    let amount = if text.trim().is_empty() {
                        0
                    } else {
                        number(text, 2, MAX_MONEY)?
                    };
                    let mut costs = plan
                        .resources
                        .tasks
                        .get(&task)
                        .and_then(|settings| settings.planning.assignments.get(&id))
                        .and_then(|details| details.actual_costs.clone())
                        .unwrap_or_default();
                    match field {
                        AssignmentField::ActualCost(Some(date)) => {
                            if amount == 0 {
                                costs.by_date.remove(&date);
                            } else {
                                costs.by_date.insert(date, amount);
                            }
                        }
                        AssignmentField::ActualCost(None) => costs.undated = amount,
                        AssignmentField::ActualOvertimeCost => costs.overtime = amount,
                        _ => unreachable!(),
                    }
                    return Ok(Command::SetAssignmentActualCosts {
                        task,
                        resource: id,
                        costs: (costs != Default::default()).then_some(costs),
                    });
                }
                let mut settings = plan
                    .resources
                    .tasks
                    .get(&task)
                    .cloned()
                    .ok_or("Task has no assignments.")?;
                let amount = settings
                    .assignments
                    .get_mut(&id)
                    .ok_or("The assignment no longer exists.")?;
                match field {
                    AssignmentField::Amount => {
                        *amount = parse_assignment_amount(*amount, text)?;
                    }
                    field => {
                        let details = settings.planning.assignments.entry(id).or_default();
                        let work = if text.is_empty() {
                            None
                        } else {
                            Some(parse_duration(text, plan.work_time_units)?)
                        };
                        match field {
                            AssignmentField::Remaining => details.remaining = work,
                            AssignmentField::Overtime => {
                                details.overtime = work.unwrap_or_default()
                            }
                            AssignmentField::Actual(date, overtime) => {
                                let day = details.actual.entry(date).or_default();
                                if overtime {
                                    day.overtime = work.unwrap_or_default();
                                } else {
                                    day.regular = work.unwrap_or_default();
                                }
                                if day.regular == WorkDuration::ZERO
                                    && day.overtime == WorkDuration::ZERO
                                {
                                    details.actual.remove(&date);
                                }
                            }
                            AssignmentField::Amount
                            | AssignmentField::Contour
                            | AssignmentField::PlannedWork(..)
                            | AssignmentField::PlannedHour(..)
                            | AssignmentField::ActualHour(..)
                            | AssignmentField::ActualCost(_)
                            | AssignmentField::ActualOvertimeCost
                            | AssignmentField::CompletedActualCost(_)
                            | AssignmentField::RateTable => unreachable!(),
                        }
                    }
                }
                Ok(Command::SetTaskResources { id: task, settings })
            }
        }
    }
}

impl Choice {
    fn command(self, plan: &Plan) -> Result<Command, String> {
        let id = match self {
            Self::Kind(id, _) | Self::Calendar(id, _) | Self::Accrual(id, _) => id,
            Self::Rate(task, id, table) => {
                let mut settings = plan
                    .resources
                    .tasks
                    .get(&task)
                    .cloned()
                    .ok_or("Task has no assignments.")?;
                settings
                    .planning
                    .assignments
                    .entry(id)
                    .or_default()
                    .rate_table = table;
                return Ok(Command::SetTaskResources { id: task, settings });
            }
        };
        let mut resource = resource(plan, id)?;
        match self {
            Self::Kind(_, kind) if resource.kind != kind => set_kind(&mut resource, kind),
            Self::Kind(..) => {}
            Self::Calendar(_, selection) => resource.planning.base_calendar = selection,
            Self::Accrual(_, accrual) => resource.planning.accrual = accrual,
            Self::Rate(..) => unreachable!(),
        }
        Ok(Command::SaveResource(resource))
    }
}

fn parse_resource_kind(text: &str) -> Result<ResourceKind, String> {
    ResourceKind::ALL
        .into_iter()
        .find(|kind| kind.to_string().eq_ignore_ascii_case(text))
        .ok_or_else(|| "Choose Work, Material or Cost.".into())
}

pub(super) fn set_kind(resource: &mut Resource, kind: ResourceKind) {
    resource.kind = kind;
    resource.standard_rate = 0;
    resource.cost_per_use = 0;
    resource.calendar = None;
    *resource.planning = Default::default();
    resource.material_label.clear();
}

fn resource(plan: &Plan, id: ResourceId) -> Result<Resource, String> {
    plan.resources
        .pool
        .get(&id)
        .cloned()
        .ok_or_else(|| "The resource no longer exists.".into())
}

pub(super) fn decimal_text(value: u64, places: u32) -> String {
    let scale = 10u64.pow(places);
    format!(
        "{}.{:0width$}",
        value / scale,
        value % scale,
        width = places as usize
    )
}

pub(super) fn parse_assignment_amount(
    current: AssignmentAmount,
    text: &str,
) -> Result<AssignmentAmount, String> {
    Ok(match current {
        AssignmentAmount::WorkUnits(_) => AssignmentAmount::WorkUnits(percent(text, 1)?),
        AssignmentAmount::Cost(_) => AssignmentAmount::Cost(number(text, 2, MAX_MONEY)?),
        _ => {
            let per_day = text.strip_suffix("/d");
            let quantity = number(per_day.unwrap_or(text).trim(), 3, u64::from(u32::MAX))? as u32;
            if per_day.is_some() {
                AssignmentAmount::MaterialPerDay(quantity)
            } else {
                AssignmentAmount::MaterialQuantity(quantity)
            }
        }
    })
}

fn percent(input: &str, minimum: u32) -> Result<u32, String> {
    let value = number(input.trim_end_matches('%').trim(), 2, MAX_UNITS.into())? as u32;
    if value < minimum {
        return Err("Enter a percentage greater than zero.".into());
    }
    Ok(value)
}

pub(super) fn number(input: &str, places: u32, max: u64) -> Result<u64, String> {
    let invalid = || format!("Enter a nonnegative number with up to {places} decimal places.");
    let (whole, fraction) = input.split_once('.').unwrap_or((input, ""));
    let fraction = fraction.trim_end_matches('0');
    let length = fraction.len() as u32;
    if input.is_empty()
        || input == "."
        || length > places
        || !whole.bytes().all(|digit| digit.is_ascii_digit())
        || !fraction.bytes().all(|digit| digit.is_ascii_digit())
    {
        return Err(invalid());
    }
    let whole = if whole.is_empty() {
        0
    } else {
        whole.parse::<u64>().map_err(|_| invalid())?
    };
    let fraction = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<u64>().map_err(|_| invalid())?
    };
    jacaplan_core::scale_decimal_parts(whole.into(), fraction.into(), length, places)
        .and_then(|value| u64::try_from(value).ok())
        .filter(|&value| value <= max)
        .ok_or_else(|| "This value exceeds the supported range.".into())
}

fn set_resource_field(
    resource: &mut Resource,
    field: ResourceField,
    text: &str,
) -> Result<(), String> {
    match field {
        ResourceField::Name => resource.name = text.to_owned(),
        ResourceField::Group => resource.group = text.to_owned(),
        ResourceField::MaterialLabel => resource.material_label = text.to_owned(),
        ResourceField::MaxUnits => resource.max_units = percent(text, 0)?,
        ResourceField::StandardRate => resource.planning.standard_rate_detail.set_amount(
            number(text, 5, MAX_MONEY * RATE_PRECISION)?,
            &mut resource.standard_rate,
        ),
        ResourceField::OvertimeRate => {
            let planning = &mut resource.planning;
            planning.overtime_rate_detail.set_amount(
                number(text, 5, MAX_MONEY * RATE_PRECISION)?,
                &mut planning.overtime_rate,
            );
        }
        ResourceField::CostPerUse => resource.cost_per_use = number(text, 2, MAX_MONEY)?,
    }
    Ok(())
}

pub(super) fn rate_text(cents: u64, detail: RateDetail) -> String {
    if detail.fraction == 0 {
        decimal_text(cents, 2)
    } else {
        decimal_text(detail.amount(cents), 5)
    }
}

fn sheet_values(
    plan: &Plan,
    schedule: &jacaplan_core::Schedule,
    resource: &Resource,
    range: GridRange,
    layout: &table::columns::Layout,
) -> Vec<String> {
    let work = resource.kind == ResourceKind::Work;
    let cost = resource.kind == ResourceKind::Cost;
    let accrual = match resource.planning.accrual {
        Accrual::Start => "Start",
        Accrual::Prorated => "Prorated",
        Accrual::Finish => "Finish",
    };
    (range.first.1..=range.last.1)
        .map(|column| match layout.field(column) {
            0 => resource.name.clone(),
            1 => resource.kind.to_string(),
            2 => resource.group.clone(),
            3 if resource.kind == ResourceKind::Material => resource.material_label.clone(),
            4 if work => format!("{}%", decimal_text(resource.max_units.into(), 2)),
            5 if !cost => rate_text(
                resource.standard_rate,
                resource.planning.standard_rate_detail,
            ),
            6 if work => rate_text(
                resource.planning.overtime_rate,
                resource.planning.overtime_rate_detail,
            ),
            7 if !cost => decimal_text(resource.cost_per_use, 2),
            8 => accrual.into(),
            9 if work => resource.planning.base_calendar.clone().unwrap_or_default(),
            column if column >= 10 => plan
                .custom_fields_for(FieldScope::Resource)
                .nth(column - 10)
                .map(|(field, _)| sheet_custom_value(plan, schedule, field, resource.id.0))
                .unwrap_or_default(),
            _ => String::new(),
        })
        .collect()
}

fn sheet_custom_value(
    plan: &Plan,
    schedule: &jacaplan_core::Schedule,
    field: CustomFieldId,
    resource: u32,
) -> String {
    if schedule.calculated_custom_value(field, resource)
        == Some(&jacaplan_core::CalculatedField::OutOfRange)
    {
        "#Error".into()
    } else {
        schedule
            .custom_value(plan, field, resource)
            .map(ToString::to_string)
            .unwrap_or_default()
    }
}

fn sheet_batch(
    session: &jacaplan_core::Session,
    rows: &[ResourceId],
    new_kind: ResourceKind,
    next_resource: ResourceId,
    (row, column): Position,
    matrix: &[Vec<String>],
    layout: &table::columns::Layout,
) -> Result<Vec<Command>, String> {
    let plan = session.plan();
    let schedule = session.schedule();
    let resources = &plan.resources.pool;
    if row > rows.len() {
        return Err("The paste starts outside the Resource Sheet.".into());
    }
    let mut originals = rows.iter().skip(row).map(|id| &resources[id]);
    let fields: Vec<_> = plan
        .custom_fields_for(FieldScope::Resource)
        .map(|(id, _)| id)
        .collect();
    let mut next_id = next_resource.0;
    let mut commands = Vec::new();
    for (offset, cells) in matrix.iter().enumerate() {
        let mut resource = originals
            .next()
            .cloned()
            .unwrap_or_else(|| Resource::new(ResourceId(0), String::new(), new_kind));
        let row_id = if resource.id.0 == 0 {
            let id = next_id;
            next_id = next_id
                .checked_add(1)
                .ok_or("The resource ID limit has been reached.")?;
            id
        } else {
            resource.id.0
        };
        let mut custom_edits = Vec::new();
        // Resource type determines which other values are valid, even when
        // the Type column has been dragged to the right of those fields.
        let kind = cells
            .iter()
            .enumerate()
            .find(|(i, _)| layout.field(column + i) == 1);
        for (cell, value) in kind.into_iter().chain(
            cells
                .iter()
                .enumerate()
                .filter(|(i, _)| layout.field(column + i) != 1),
        ) {
            let col = layout.field(column + cell);
            let result = if col < 10 {
                edit_sheet_cell(plan, &mut resource, col, value.trim())
            } else if let Some(&field) = fields.get(col - 10) {
                if plan.is_calculated_custom_value(field, row_id) {
                    if value.is_empty()
                        || resource.id.0 != 0
                            && *value == sheet_custom_value(plan, schedule, field, row_id)
                    {
                        continue;
                    }
                    return Err(table_keys::location(
                        (row + offset, column + cell),
                        "This custom field is calculated.",
                    ));
                }
                crate::locale::DateInput::project(plan)
                    .custom_value(field, value)
                    .map(|value| {
                        custom_edits.push(Command::SetCustomFieldValue {
                            field,
                            row: row_id,
                            value,
                        });
                    })
            } else {
                Err("The paste exceeds the Resource Sheet columns.".into())
            };
            result.map_err(|error| {
                format!(
                    "Resource row {}, column {}. {error}",
                    row + offset + 1,
                    column + cell + 1
                )
            })?;
        }
        if resource.name.trim().is_empty() {
            return Err(format!(
                "Enter a resource name in row {}.",
                row + offset + 1
            ));
        }
        if (column..column + cells.len()).any(|i| layout.field(i) < 10) {
            commands.push(Command::SaveResource(resource));
        }
        commands.extend(custom_edits);
    }
    Ok(commands)
}

fn edit_sheet_cell(
    plan: &Plan,
    resource: &mut Resource,
    column: usize,
    value: &str,
) -> Result<(), String> {
    let work = resource.kind == ResourceKind::Work;
    let cost = resource.kind == ResourceKind::Cost;
    let field = match column {
        0 => ResourceField::Name,
        1 => {
            if !value.is_empty() {
                let kind = ResourceKind::ALL
                    .into_iter()
                    .find(|kind| kind.to_string().eq_ignore_ascii_case(value))
                    .ok_or("Enter Work, Material, or Cost.")?;
                if kind != resource.kind {
                    set_kind(resource, kind);
                }
            }
            return Ok(());
        }
        2 => ResourceField::Group,
        3 if resource.kind == ResourceKind::Material => ResourceField::MaterialLabel,
        4 if work => ResourceField::MaxUnits,
        5 if !cost => ResourceField::StandardRate,
        6 if work => ResourceField::OvertimeRate,
        7 if !cost => ResourceField::CostPerUse,
        8 => {
            resource.planning.accrual = match value.to_ascii_lowercase().as_str() {
                "start" => Accrual::Start,
                "" | "prorated" => Accrual::Prorated,
                "finish" => Accrual::Finish,
                _ => return Err("Enter Start, Prorated, or Finish.".into()),
            };
            return Ok(());
        }
        9 if work => {
            resource.planning.base_calendar =
                if value.is_empty() || value.eq_ignore_ascii_case("Project calendar") {
                    None
                } else if plan.resources.calendars.contains_key(value) {
                    Some(value.to_owned())
                } else {
                    return Err("This base calendar does not exist.".into());
                };
            return Ok(());
        }
        column if column < 10 && (value.is_empty() || value == "—") => return Ok(()),
        column if column < 10 => {
            return Err("This field is unavailable for this resource type.".into());
        }
        _ => return Err("The paste exceeds the Resource Sheet columns.".into()),
    };
    let value = if value.is_empty() && (4..=7).contains(&column) {
        "0"
    } else {
        value
    };
    set_resource_field(resource, field, value)
}

#[cfg(test)]
mod clipboard_tests {
    use super::*;

    use jacaplan_core::{FieldDefinition, FieldFormula, FieldKind, Session};

    #[test]
    fn grid_decimal_preserves_spelling_precision_and_range_errors() {
        assert_eq!(number(".0", 2, 200), Ok(0));
        assert_eq!(number("1.250", 2, 200), Ok(125));
        assert!(number("+1", 2, 200).is_err());
        assert!(number("1.001", 2, 200).is_err());
        assert!(number("3", 2, 200).unwrap_err().contains("range"));
    }

    #[test]
    fn resource_sheet_paste_can_include_an_unchanged_formula_cell() {
        let date = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
        let mut session = Session::new(Plan::new("Grid", date)).unwrap();
        session
            .execute(Command::SaveResource(Resource::new(
                ResourceId(0),
                "Crew",
                ResourceKind::Work,
            )))
            .unwrap();
        let field = session
            .plan()
            .available_custom_field(FieldScope::Resource, FieldKind::Number)
            .unwrap();
        session
            .execute(Command::SaveCustomField {
                field,
                definition: Some(FieldDefinition {
                    name: "Calculated capacity".into(),
                    formula: Some(FieldFormula {
                        expression: "2 + 1".into(),
                        summary: false,
                    }),
                    ..Default::default()
                }),
            })
            .unwrap();
        let paste = |value: &str| {
            sheet_batch(
                &session,
                &[ResourceId(1)],
                ResourceKind::Work,
                session.next_resource_id(),
                (0, 10),
                &[vec![value.to_owned()]],
                &Default::default(),
            )
        };
        assert!(paste("3").unwrap().is_empty());
        assert!(paste("").unwrap().is_empty());
        assert!(paste("4").unwrap_err().contains("calculated"));
    }
}

#[cfg(test)]
mod presence_tests {
    use super::*;
    use jacaplan_core::server_api::{PresenceActivity, PresenceMode};

    #[test]
    fn assignment_presence_marks_only_the_selected_resource_and_period() {
        let ctx = Context::default();
        crate::configure(&ctx);
        let date = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
        let task = TaskId(1);
        let resource = ResourceId(1);
        let selected = Cell::Assignment(task, resource, AssignmentField::PlannedWork(date, 1));
        let other_resource =
            Cell::Assignment(task, ResourceId(2), AssignmentField::PlannedWork(date, 1));
        let other_period = Cell::Assignment(
            task,
            resource,
            AssignmentField::PlannedWork(date.succ_opt().unwrap(), 1),
        );
        let mut table = TableEdits {
            selected: Some(selected),
            ..Default::default()
        };
        let target = table.presence_target().unwrap();
        table.set_peers(vec![CollaboratorPresence {
            session: "editor".into(),
            display_name: "Editor".into(),
            activity: PresenceActivity {
                mode: PresenceMode::Editing,
                target: Some(target),
            },
        }]);
        let output = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                table.begin_frame(false);
                table.grid_body(ui, "presence-cells", &[("", 90.0); 3], |table, ui| {
                    table.begin_row();
                    for cell in [other_resource, selected, other_period] {
                        table.cell(ui, cell, "1h".into(), "1h planned");
                    }
                    ui.end_row();
                });
            });
        });
        assert_eq!(
            target,
            PresenceTarget::Assignment {
                task,
                resource,
                field: AssignmentField::PlannedWork(date, 1)
            }
        );
        let markers = output
            .shapes
            .iter()
            .filter(|shape| {
                matches!(&shape.shape, egui::Shape::Circle(marker)
                if marker.radius == 2.7 && marker.fill == Palette::current(&ctx).accent)
            })
            .count();
        assert_eq!(markers, 1);
    }
}
