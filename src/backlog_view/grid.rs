use super::*;
use crate::{table::EditFocus, table_keys};
use egui::{Key, Modifiers, RichText};
use jacaplan_core::{ResourceId, server_api::PresenceTarget};

const TABLE: &str = "backlog";

pub(super) struct GridAccess<'a> {
    pub(super) resource_readable: bool,
    pub(super) editable: bool,
    pub(super) peers: &'a [jacaplan_core::server_api::CollaboratorPresence],
}

#[derive(Clone, Copy)]
pub(super) enum Placement {
    Before(ItemId),
    After(ItemId),
    Subtask(ItemId),
}

impl Placement {
    fn anchor(self) -> ItemId {
        match self {
            Self::Before(id) | Self::After(id) | Self::Subtask(id) => id,
        }
    }

    fn parent(self, book: &backlog::Backlog) -> Option<usize> {
        let row = book.row(self.anchor())?;
        if matches!(self, Self::Subtask(_)) {
            Some(row)
        } else {
            book.parent(row)
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Field {
    Title,
    Status,
    Owner,
    Remaining,
    Block,
    Completed,
}

enum Choice {
    Status(Status),
    Owner(Option<ResourceId>),
    Block(Option<TaskId>),
}

impl Field {
    const ALL: [Self; 6] = [
        Self::Title,
        Self::Status,
        Self::Owner,
        Self::Remaining,
        Self::Block,
        Self::Completed,
    ];

    fn writable(self, status: Status) -> bool {
        status != Status::Done || !matches!(self, Self::Remaining | Self::Block)
    }

    fn dropdown(self) -> bool {
        matches!(self, Self::Status | Self::Owner | Self::Block)
    }

    fn label(self, ui: &Ui, value: &str, status: Status, new: bool) -> RichText {
        let text = RichText::new(value);
        if new {
            return text.weak();
        }
        if self != Self::Status {
            return text;
        }
        let palette = Palette::ui(ui);
        text.color(match status {
            Status::Ready => palette.local,
            Status::InProgress => palette.in_progress,
            Status::Blocked => palette.unsaved,
            Status::Done => palette.saved,
        })
    }

    fn choices(self, session: &Session) -> Vec<(String, Choice)> {
        let plan = session.plan();
        match self {
            Self::Status => Status::ALL
                .iter()
                .map(|&s| (s.label().into(), Choice::Status(s)))
                .collect(),
            Self::Owner => std::iter::once(("Unassigned".into(), Choice::Owner(None)))
                .chain(
                    plan.resources
                        .pool
                        .values()
                        .filter(|r| backlog::owner_eligible(plan, r.id))
                        .map(|r| (format!("{} · #{}", r.name, r.id), Choice::Owner(Some(r.id)))),
                )
                .collect(),
            Self::Block => std::iter::once(("Unplanned".into(), Choice::Block(None)))
                .chain(
                    plan.backlog
                        .blocks()
                        .iter()
                        .copied()
                        .filter(|&id| backlog::block_eligible(plan, session.schedule(), id))
                        .map(|id| (block_label(plan, id), Choice::Block(Some(id)))),
                )
                .collect(),
            _ => Vec::new(),
        }
    }

    fn value(
        self,
        plan: &Plan,
        details: &Details,
        block: Option<TaskId>,
        readable: bool,
    ) -> String {
        match self {
            Self::Title => details.title.clone(),
            Self::Status => details.status.label().into(),
            Self::Owner if !readable => "—".into(),
            Self::Owner => details
                .owner
                .and_then(|id| plan.resources.pool.get(&id))
                .map_or_else(|| "Unassigned".into(), |r| r.name.clone()),
            Self::Remaining if details.status == Status::Done => "—".into(),
            Self::Remaining => details
                .remaining
                .map_or_else(|| "Unestimated".into(), |d| effort(d.minutes())),
            Self::Completed => effort(details.completed.minutes()),
            Self::Block => block.map_or_else(|| "Unplanned".into(), |id| block_label(plan, id)),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Cell {
    item: Option<ItemId>,
    field: Field,
}

impl Cell {
    const NEW: Self = Self {
        item: None,
        field: Field::Title,
    };

    fn editor(self) -> Id {
        Id::new(("backlog-cell", self))
    }
}

#[derive(Default)]
pub(super) struct Grid {
    inline: Option<Inline>,
    cursor: Option<Cell>,
    range: BTreeSet<ItemId>,
    reveal: Option<Cell>,
}

impl Grid {
    pub(super) fn active_item(&self) -> Option<ItemId> {
        self.inline
            .as_ref()
            .and_then(|e| e.draft.id)
            .or_else(|| self.cursor.and_then(|c| c.item))
            .or_else(|| self.range.first().copied())
    }

    pub(super) fn remap_ids(
        &mut self,
        item: impl Fn(ItemId) -> ItemId,
        task: impl Fn(TaskId) -> TaskId,
        resource: impl Fn(ResourceId) -> ResourceId,
    ) {
        for cell in [&mut self.cursor, &mut self.reveal].into_iter().flatten() {
            cell.item = cell.item.map(&item);
        }
        self.range = std::mem::take(&mut self.range)
            .into_iter()
            .map(&item)
            .collect();
        if let Some(edit) = &mut self.inline {
            edit.position = edit.position.map(|p| match p {
                Placement::Before(id) => Placement::Before(item(id)),
                Placement::After(id) => Placement::After(item(id)),
                Placement::Subtask(id) => Placement::Subtask(item(id)),
            });
            edit.draft.id = edit.draft.id.map(&item);
            edit.draft.block = edit.draft.block.map(task);
            edit.draft.details.owner = edit.draft.details.owner.map(&resource);
            if let Some(original) = &mut edit.draft.original {
                original.owner = original.owner.map(resource);
            }
            edit.focus = Some(EditFocus::End);
            self.reveal = Some(edit.cell());
        }
    }
}

struct Inline {
    draft: ItemDraft,
    position: Option<Placement>,
    field: Field,
    original: String,
    text: String,
    focus: Option<EditFocus>,
    open: bool,
}

impl Inline {
    fn cell(&self) -> Cell {
        Cell {
            item: self.draft.id,
            field: self.field,
        }
    }

    fn begin(
        plan: &Plan,
        draft: ItemDraft,
        position: Option<Placement>,
        field: Field,
        typed: Option<String>,
        open: bool,
    ) -> Self {
        let original = match field {
            Field::Remaining => draft.remaining.clone(),
            Field::Completed => draft.completed.clone(),
            Field::Owner => draft
                .details
                .owner
                .and_then(|id| plan.resources.pool.get(&id))
                .map_or_else(
                    || "Unassigned".into(),
                    |r| format!("{} · #{}", r.name, r.id),
                ),
            _ => field.value(plan, &draft.details, draft.block, true),
        };
        let focus = Some(if typed.is_some() {
            EditFocus::End
        } else {
            EditFocus::SelectAll
        });
        let text = typed.unwrap_or_else(|| original.clone());
        Self {
            draft,
            position,
            field,
            original,
            text,
            focus,
            open,
        }
    }

    fn dirty(&self) -> bool {
        self.text != self.original
            || (self.draft.id.is_none()
                && (!self.draft.details.title.trim().is_empty()
                    || self.draft.details.status != Status::Ready
                    || !self.draft.remaining.is_empty()
                    || !self.draft.completed.is_empty()))
    }

    fn apply_input(&mut self, session: &Session) -> Result<(), String> {
        if self.text == self.original {
            return Ok(());
        }
        match self.field {
            Field::Title => self.draft.details.title.clone_from(&self.text),
            Field::Remaining | Field::Completed => {
                if !self.text.trim().is_empty() {
                    self.text
                        .parse::<WorkDuration>()
                        .map_err(|error| error.to_string())?;
                }
                if self.field == Field::Remaining {
                    self.draft.remaining.clone_from(&self.text);
                } else {
                    self.draft.completed.clone_from(&self.text);
                }
            }
            field => {
                let (labels, choices): (Vec<_>, Vec<_>) =
                    field.choices(session).into_iter().unzip();
                table::dropdown::complete(&mut self.text, &labels);
                let index = labels
                    .iter()
                    .position(|label| *label == self.text)
                    .ok_or("Choose a value from the list.")?;
                match choices[index] {
                    Choice::Status(status) => self.draft.details.status = status,
                    Choice::Owner(owner) => self.draft.details.owner = owner,
                    Choice::Block(block) => self.draft.block = block,
                }
            }
        }
        Ok(())
    }

    fn edit(&mut self, session: &Session) -> Result<Option<Edit>, String> {
        if !self.dirty() {
            return Ok(None);
        }
        let plan = session.plan();
        let current = self
            .draft
            .id
            .map(|id| {
                plan.backlog
                    .item(id)
                    .ok_or("This backlog item was removed.")
            })
            .transpose()?;
        if self.field == Field::Block
            && let Some(item) = current
        {
            if item.block != self.draft.block {
                return Err(
                    "A collaborator moved this item. Reopen the cell to review its new time block."
                        .into(),
                );
            }
            self.apply_input(session)?;
            return Ok((item.block != self.draft.block).then(|| Edit::Assign {
                items: [item.id].into(),
                block: self.draft.block,
            }));
        }
        self.apply_input(session)?;
        if current.is_none() && self.draft.details.title.trim().is_empty() {
            if self.draft.details == Details::default()
                && self.draft.remaining.is_empty()
                && self.draft.completed.is_empty()
            {
                return Ok(None);
            }
            self.field = Field::Title;
            self.text.clone_from(&self.draft.details.title);
            self.original.clone_from(&self.text);
            return Err("Enter a backlog item title.".into());
        }
        let edit = self.draft.edit(current)?;
        if let Edit::Update { details, .. } = &edit
            && current.is_some_and(|item| item.details == *details)
        {
            return Ok(None);
        }
        Ok(Some(match (edit, self.position) {
            (Edit::Add { details, block }, Some(Placement::Subtask(parent))) => Edit::AddSubtask {
                parent,
                details,
                block,
            },
            (Edit::Add { details, block }, Some(position)) => Edit::Insert {
                anchor: position.anchor(),
                after: matches!(position, Placement::After(_)),
                details,
                block,
            },
            (edit, _) => edit,
        }))
    }

    fn show(
        &mut self,
        ui: &mut Ui,
        rect: egui::Rect,
        session: &Session,
        event: &mut Event,
    ) -> egui::Response {
        let id = self.cell().editor();
        let focus = self.focus.take();
        let font = egui::TextStyle::Body.resolve(ui.style());
        event.step = table_keys::read_step(ui.ctx());
        let response = if self.field.dropdown() {
            let choices: Vec<_> = self
                .field
                .choices(session)
                .into_iter()
                .map(|(label, _)| label)
                .collect();
            if std::mem::take(&mut self.open) {
                table::dropdown::open(ui, id);
            }
            let result = if self.field == Field::Owner {
                table::resource_picker::edit(
                    ui,
                    rect,
                    id,
                    &mut self.text,
                    table::resource_picker::Field::Owner(&choices),
                    table::resource_picker::Cell {
                        focus,
                        font,
                        step: event.step,
                    },
                )
            } else {
                table::dropdown::edit(
                    ui,
                    rect,
                    id,
                    &mut self.text,
                    &choices,
                    table::dropdown::EditOptions {
                        focus,
                        autocomplete: true,
                        font,
                    },
                )
            };
            if result.picked && self.draft.id.is_none() {
                event.step = Some((0, 1));
            }
            event.commit = result.picked || !result.keep_editing && result.response.lost_focus();
            result.response
        } else {
            let hint = if self.field == Field::Title {
                "New backlog item"
            } else {
                "e.g. 3h"
            };
            let size = egui::vec2(ui.available_width().max(1.0), rect.height());
            let mut output =
                table::cell_editor(ui, &mut self.text, id, size, font, egui::Margin::ZERO, hint);
            if let Some(focus) = focus {
                output.response.request_focus();
                focus.place(&mut output, &self.text, ui.ctx());
            }
            event.commit = output.response.lost_focus();
            output.response
        };
        if focus.is_some() {
            response.scroll_to_me(None);
        }
        event.shown = true;
        response
    }
}

#[derive(Default)]
struct Event {
    shown: bool,
    commit: bool,
    step: Option<(i32, i32)>,
    request: Option<Request>,
}

pub(super) enum Request {
    Begin(Cell, Option<String>, bool),
    Insert(Option<Placement>),
    Toggle(ItemId),
    Outline(ItemId, bool),
    CopyOwner(ItemId),
    Details(Option<ItemId>),
    Transfer(ItemId, bool),
    Commit(Option<Cell>),
}

impl App {
    pub(crate) fn backlog_outline_key(&mut self, ctx: &Context) -> bool {
        if !self.view_editable(ScheduleView::Backlog) || egui::Popup::is_any_open(ctx) {
            return false;
        }
        let view = &self.backlog_view;
        let Some(id) = view
            .grid
            .active_item()
            .or_else(|| view.selected.first().copied())
        else {
            return false;
        };
        for (key, outdent) in [(Key::ArrowRight, false), (Key::ArrowLeft, true)] {
            if ctx.input_mut(|i| i.consume_key(Modifiers::ALT, key)) {
                self.handle_backlog_request(Request::Outline(id, outdent), ctx);
                return true;
            }
        }
        false
    }

    pub(crate) fn backlog_keyboard(&mut self, ctx: &Context) {
        if self.view_editable(ScheduleView::Backlog)
            && let Some(request) = self.backlog_view.keyboard(ctx)
        {
            self.handle_backlog_request(request, ctx);
        }
    }

    pub(crate) fn finish_backlog_cell(&mut self) -> bool {
        let Some(mut editor) = self.backlog_view.grid.inline.take() else {
            return true;
        };
        let result = editor.edit(&self.session);
        let error = match result {
            Ok(None) => return true,
            Ok(Some(edit)) => {
                if self.command(Command::Backlog(edit)) {
                    if editor.draft.id.is_none() {
                        // New work has no engineering release link yet.
                        self.backlog_view.release = None;
                    }
                    return true;
                }
                self.error
                    .take()
                    .or_else(|| self.status.take())
                    .unwrap_or_else(|| "Could not save the backlog item.".into())
            }
            Err(message) => message,
        };
        self.error = Some(error);
        self.backlog_view.retry(editor);
        false
    }

    pub(super) fn handle_backlog_request(&mut self, request: Request, ctx: &Context) {
        let current = self.backlog_view.grid.inline.as_ref().map(Inline::cell);
        let stay_in_row = matches!(request, Request::Begin(Cell { item: None, .. }, _, _))
            && current.is_some_and(|cell| cell.item.is_none());
        if !stay_in_row && !self.finish_backlog_cell() {
            return;
        }
        if let Some(cell) = current {
            ctx.memory_mut(|m| m.surrender_focus(cell.editor()));
            egui::Popup::close_all(ctx);
        }
        if let Request::Outline(id, outdent) = request {
            let book = &self.session.plan().backlog;
            let roots = self.backlog_view.outline_rows(book, id);
            if roots.is_empty() {
                return;
            }
            let ids: Vec<_> = roots.iter().map(|&row| book.items()[row].id).collect();
            let commands = ids
                .iter()
                .map(|&id| {
                    Command::Backlog(if outdent {
                        Edit::Outdent(id)
                    } else {
                        Edit::Indent(id)
                    })
                })
                .collect();
            if self.command(table::outline_command(commands, outdent)) {
                let view = &mut self.backlog_view;
                for root in ids {
                    view.expand_ancestors(&self.session.plan().backlog, root);
                }
                // The table tracks both ends by item ID across moves and undo.
                // Revealing a single cell would discard that selection.
                if view.grid.range.len() > 1 && view.grid.range.contains(&id) {
                    view.scroll_to_item = Some(id);
                } else {
                    view.grid.reveal = Some(Cell {
                        item: Some(id),
                        field: Field::Title,
                    });
                }
                ctx.request_repaint();
            }
            return;
        }
        let plan = self.session.plan();
        let view = &mut self.backlog_view;
        let block = view
            .filter
            .block()
            .filter(|&id| backlog::block_eligible(plan, self.session.schedule(), id));
        match request {
            Request::Outline(..) => unreachable!(),
            Request::Toggle(id) => {
                if !view.collapsed.remove(&id) {
                    view.collapsed.insert(id);
                }
            }
            Request::CopyOwner(id) => view.dialog = Some(Dialog::Owner(id)),
            Request::Commit(next) => {
                view.grid.reveal = next;
                if next.is_some() {
                    view.grid.cursor = next;
                }
            }
            Request::Details(id) => {
                let item = id.and_then(|id| plan.backlog.item(id));
                view.dialog = Some(Dialog::Item(ItemDraft::new(
                    item.map_or(block, |i| i.block),
                    item,
                )));
            }
            Request::Transfer(id, carry) => {
                let Some(item) = plan.backlog.item(id) else {
                    return;
                };
                let from = if carry {
                    item.block.or(view.filter.block())
                } else {
                    None
                };
                view.dialog = Some(Dialog::Transfer(view.transfer_for_item(plan, id, from)));
            }
            Request::Insert(mut position) => {
                if let Some(Placement::After(id)) = position
                    && let Some(row) = plan.backlog.row(id)
                {
                    let next = if view.collapsed.contains(&id) {
                        plan.backlog.end(row)
                    } else {
                        row + 1
                    };
                    if let Some(item) = plan.backlog.items().get(next) {
                        position = Some(Placement::Before(item.id));
                    }
                }
                let mut draft = ItemDraft::new(block, None);
                if let Some(parent) = position.and_then(|p| p.parent(&plan.backlog)) {
                    let parent = &plan.backlog.items()[parent];
                    view.collapsed.remove(&parent.id);
                    draft.details.owner = parent.details.owner;
                    if view.filter == Filter::All {
                        draft.block = parent
                            .block
                            .or_else(|| plan.backlog.summary(parent.id)?.single_block())
                            .filter(|&id| {
                                backlog::block_eligible(plan, self.session.schedule(), id)
                            });
                    }
                }
                view.grid.inline = Some(Inline::begin(
                    plan,
                    draft,
                    position,
                    Field::Title,
                    None,
                    false,
                ));
                view.grid.reveal = Some(Cell::NEW);
            }
            Request::Begin(mut cell, typed, open) => {
                let (draft, position) = if let Some(mut edit) = view.grid.inline.take() {
                    if let Err(error) = edit.apply_input(&self.session) {
                        self.error = Some(error);
                        view.retry(edit);
                        return;
                    }
                    (edit.draft, edit.position)
                } else if let Some(id) = cell.item {
                    let Some(item) = plan.backlog.item(id) else {
                        return;
                    };
                    if let Some(row) = plan.backlog.row(id)
                        && plan.backlog.is_summary(row)
                        && !matches!(cell.field, Field::Title | Field::Owner)
                    {
                        if cell.field == Field::Block {
                            let draft = view.transfer_for_item(plan, id, None);
                            if !draft.blocks.is_empty() {
                                view.dialog = Some(Dialog::Transfer(draft));
                            }
                        }
                        return;
                    }
                    if !cell.field.writable(item.details.status) {
                        return;
                    }
                    (ItemDraft::new(item.block, Some(item)), None)
                } else {
                    (ItemDraft::new(block, None), None)
                };
                // The preceding status edit can make the requested field read-only.
                if !cell.field.writable(draft.details.status) {
                    cell.field = Field::Title;
                }
                view.grid.inline = Some(Inline::begin(
                    plan, draft, position, cell.field, typed, open,
                ));
                view.grid.reveal = Some(cell);
            }
        }
        ctx.request_repaint();
    }
}

impl BacklogView {
    pub(crate) fn reveal_remaining(&mut self, item: ItemId) {
        self.grid.reveal = Some(Cell {
            item: Some(item),
            field: Field::Remaining,
        });
    }

    pub(crate) fn entry_editor_id(&self) -> Id {
        Cell::NEW.editor()
    }

    pub(crate) fn inline_active(&self) -> bool {
        self.grid.inline.is_some()
    }

    pub(crate) fn dirty(&self) -> bool {
        self.grid.inline.as_ref().is_some_and(Inline::dirty)
    }

    pub(crate) fn cancel_inline(&mut self, ctx: &Context) {
        if let Some(edit) = self.grid.inline.take() {
            ctx.memory_mut(|m| m.surrender_focus(edit.cell().editor()));
            egui::Popup::close_all(ctx);
            let mut cell = edit.cell();
            if let Some(position) = edit.position {
                cell.item = Some(position.anchor());
            }
            self.grid.reveal = Some(cell);
        }
    }

    fn retry(&mut self, mut editor: Inline) {
        editor.focus = Some(EditFocus::SelectAll);
        self.grid.reveal = Some(editor.cell());
        self.grid.inline = Some(editor);
    }

    fn outline_rows(&self, book: &backlog::Backlog, id: ItemId) -> Vec<usize> {
        let selected = if self.grid.range.len() > 1 && self.grid.range.contains(&id) {
            &self.grid.range
        } else if self.selected.contains(&id) {
            &self.selected
        } else {
            return book.row(id).into_iter().collect();
        };
        let rows = book
            .items()
            .iter()
            .enumerate()
            .filter_map(|(row, item)| selected.contains(&item.id).then_some(row));
        table::outline_roots(rows, |row| book.end(row))
    }

    fn keyboard(&self, ctx: &Context) -> Option<Request> {
        if self.inline_active() || self.dialog.is_some() || egui::Popup::is_any_open(ctx) {
            return None;
        }
        let pressed = |key, modifiers| ctx.input_mut(|i| i.consume_key(modifiers, key));
        let cell = self.grid.cursor.unwrap_or(Cell::NEW);
        if pressed(Key::Insert, Modifiers::NONE) {
            Some(Request::Insert(cell.item.map(Placement::After)))
        } else if pressed(Key::Enter, Modifiers::ALT) {
            Some(Request::Details(cell.item))
        } else if pressed(Key::F2, Modifiers::NONE) || pressed(Key::Enter, Modifiers::NONE) {
            Some(Request::Begin(cell, None, cell.field.dropdown()))
        } else {
            table_keys::typed_text(ctx).map(|text| Request::Begin(cell, Some(text), false))
        }
    }

    pub(super) fn table(
        &mut self,
        ui: &mut Ui,
        session: &Session,
        visible: &[(usize, &Item)],
        summaries: &[Option<Summary>],
        access: GridAccess<'_>,
    ) -> Option<Action> {
        let GridAccess {
            resource_readable,
            editable,
            peers,
        } = access;
        let plan = session.plan();
        let gutter = table::reorder::OUTLINE_WIDTH;
        let title_width = (ui.available_width() - 773.0 - gutter).max(235.0);
        let columns = [
            ("", 34.0),
            ("Rank", 48.0),
            ("Work item", title_width),
            ("Status", 176.0),
            ("Owner", 128.0),
            ("Remaining", 138.0),
            ("Time block", 140.0),
            ("Completed", 99.0),
        ];
        let keys: Vec<_> = (0..columns.len()).map(Id::new).collect();
        let order = table::columns::order(ui.ctx(), Id::new(TABLE), &keys);
        let field_at = |column: usize| order.get(column)?.checked_sub(2).map(|i| Field::ALL[i]);
        let column_of = |field: Field| order.iter().position(|&i| i == field as usize + 2).unwrap();
        let mut rows: Vec<_> = visible.iter().copied().map(Some).collect();
        if editable {
            let at = self
                .grid
                .inline
                .as_ref()
                .and_then(|edit| edit.position)
                .and_then(|position| {
                    let row = plan.backlog.row(position.anchor())?;
                    let at = if matches!(position, Placement::Before(_)) {
                        row
                    } else {
                        plan.backlog.end(row)
                    };
                    Some(visible.partition_point(|&(rank, _)| rank < at))
                })
                .unwrap_or(rows.len());
            rows.insert(at, None);
        }
        let row_key = |line: &Option<(usize, &Item)>| line.map(|(_, item)| item.id);
        let row_of = |id| rows.iter().position(|line| row_key(line) == id);
        // Preserve focus and the draft until a validation dialog has closed.
        let interactive = ui.memory(|m| m.allows_interaction(ui.layer_id()));
        if interactive
            && let Some(cell) = self.grid.reveal.take()
            && let Some(index) = row_of(cell.item)
        {
            table::select_cell(ui, TABLE, cell.item, column_of(cell.field));
            table::reveal_row(ui, TABLE, index);
        }
        if let Some(id) = self.scroll_to_item.take()
            && let Some(index) = row_of(Some(id))
        {
            table::reveal_row(ui, TABLE, index);
        }
        let mut event = Event::default();
        let mut reorder = table::reorder::Drag::new(ui, "backlog-reorder");
        let mut bounds = egui::Rect::NOTHING;
        let right = ui.available_rect_before_wrap().right();
        let output = table::show_grid(
            ui,
            TABLE,
            &columns,
            &rows,
            row_key,
            table::TableLayout {
                max_height: f32::INFINITY,
                gutter,
                fill_height: true,
                header_menu: None,
            },
            |row, &line| {
                let item = line.map(|(_, item)| item);
                let id = item.map(|item| item.id);
                let summary = line.and_then(|(row, _)| summaries[row].as_ref());
                let menu = |view: &Self, response: &egui::Response, field, event: &mut Event| {
                    row_menu(response, item, field, summary, view, &plan.backlog, event);
                };
                if editable
                    && item.is_some()
                    && !self
                        .grid
                        .inline
                        .as_ref()
                        .is_some_and(|edit| edit.draft.id.is_none())
                {
                    row.allow_insertion();
                }
                row.gutter(|ui, rect| {
                    if let Some(id) = id
                        && summary.is_some()
                    {
                        let closed = self.collapsed.contains(&id);
                        let arrow = table::summary_toggle(
                            ui,
                            ui.painter(),
                            table::reorder::toggle_rect(rect),
                            ui.id().with("summary"),
                            closed,
                        );
                        let label = if closed {
                            "Expand subtasks"
                        } else {
                            "Collapse subtasks"
                        };
                        arrow.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label)
                        });
                        if arrow.clicked() {
                            event.request = Some(Request::Toggle(id));
                        }
                    }
                    if let Some(item) = item
                        && editable
                    {
                        let clip = rect.intersect(ui.clip_rect());
                        if clip.is_positive() {
                            bounds = bounds.union(egui::Rect::from_min_max(
                                clip.min,
                                egui::pos2(right, clip.bottom()),
                            ));
                        }
                        reorder.handle(
                            ui,
                            table::reorder::handle_rect(rect),
                            item.id,
                            format!("Move backlog item {}", item.details.title),
                            true,
                            || {
                                visible
                                    .iter()
                                    .filter_map(|(_, row)| {
                                        self.selected.contains(&row.id).then_some(row.id)
                                    })
                                    .collect()
                            },
                        );
                    }
                });
                if let Some((rank, item)) = line {
                    let mut selected = self.selected.contains(&item.id);
                    let response =
                        row.widget_value(if selected { "TRUE" } else { "FALSE" }, |ui, cell| {
                            if ui
                                .checkbox(&mut selected, "")
                                .on_hover_text("Select backlog item")
                                .changed()
                            {
                                if selected {
                                    self.selected.insert(item.id);
                                } else {
                                    self.selected.remove(&item.id);
                                }
                            }
                            cell.clone()
                        });
                    if editable {
                        menu(self, &response, None, &mut event);
                    }
                    let number = RichText::new((rank + 1).to_string());
                    let rank = row.text(if summary.is_some() {
                        table::bold(number)
                    } else {
                        number
                    });
                    if editable {
                        menu(self, &rank, None, &mut event);
                        if rank.clicked() && !rank.ctx.input(|i| i.modifiers.shift) {
                            self.grid.reveal = Some(Cell {
                                item: id,
                                field: Field::Title,
                            });
                        }
                        if rank.double_clicked() {
                            event.request = Some(Request::Details(id));
                        }
                    }
                } else {
                    row.text("");
                    row.text("");
                }
                let entry = self
                    .grid
                    .inline
                    .as_ref()
                    .filter(|e| e.draft.id.is_none() && item.is_none());
                let depth = item
                    .map(|item| item.depth)
                    .or_else(|| {
                        entry?
                            .position?
                            .parent(&plan.backlog)
                            .map(|row| plan.backlog.items()[row].depth + 1)
                    })
                    .unwrap_or_default();
                let status = summary
                    .map(Summary::status)
                    .or_else(|| item.map(|i| i.details.status))
                    .or_else(|| entry.map(|e| e.draft.details.status))
                    .unwrap_or_default();
                let peer = id.and_then(|id| peers.iter().find(|peer| {
                    matches!(peer.activity.target, Some(PresenceTarget::Backlog { item }) if item == id)
                }));
                for field in Field::ALL {
                    let cell = Cell { item: id, field };
                    let value = if let Some(s) = summary
                        && !matches!(field, Field::Title | Field::Owner)
                    {
                        match field {
                            Field::Status => summary_status(s),
                            Field::Remaining => summary_remaining(s),
                            Field::Completed => effort(s.completed_minutes),
                            Field::Block => summary_block(plan, s),
                            _ => unreachable!(),
                        }
                    } else if let Some(item) = item {
                        if field == Field::Completed && !item.history.is_empty() {
                            effort(item.completed_in(|block| self.filter.includes(block)))
                        } else {
                            field.value(plan, &item.details, item.block, resource_readable)
                        }
                    } else if let Some(edit) =
                        self.grid.inline.as_ref().filter(|e| e.draft.id.is_none())
                    {
                        match field {
                            Field::Remaining => edit.draft.remaining.clone(),
                            Field::Completed => edit.draft.completed.clone(),
                            _ => field.value(plan, &edit.draft.details, edit.draft.block, true),
                        }
                    } else if field == Field::Title {
                        "New backlog item".into()
                    } else {
                        String::new()
                    };
                    row.interactive(&value, |ui, rect, response, _| {
                        let writable = editable
                            && field.writable(status)
                            && (summary.is_none() || matches!(field, Field::Title | Field::Owner));
                        let assign = editable
                            && summary.is_some()
                            && field == Field::Block
                            && status != Status::Done;
                        if !writable {
                            table::shade_calculated(ui, rect);
                        }
                        if field == Field::Title {
                            let indent =
                                (depth as f32 * 16.0).min((ui.available_width() - 120.0).max(0.0));
                            if let (Some(id), Some(s)) = (id, summary) {
                                let closed = self.collapsed.contains(&id);
                                ui.ctx().accesskit_node_builder(response.id, |node| {
                                    node.set_expanded(!closed);
                                });
                                if ui.available_width() - indent > 115.0 {
                                    let count = ui.painter().text(
                                        rect.right_center() - egui::vec2(8., 0.),
                                        egui::Align2::RIGHT_CENTER,
                                        format!("{}/{} done", s.done, s.count),
                                        egui::FontId::proportional(11.0),
                                        Palette::ui(ui).muted,
                                    );
                                    ui.set_max_width((count.left() - ui.max_rect().left() - 8.).max(1.));
                                }
                            }
                            // set_max_width resets the horizontal cursor.
                            ui.add_space(indent);
                            ui.set_clip_rect(ui.clip_rect().intersect(ui.available_rect_before_wrap()));
                        }
                        if field == Field::Title
                            && let Some(peer) = peer
                        {
                            crate::workspace::paint_presence(
                                ui.painter(),
                                &response,
                                [peer].into_iter(),
                            );
                        }
                        if interactive
                            && writable
                            && ui.is_visible()
                            && let Some(editor) =
                                self.grid.inline.as_mut().filter(|e| e.cell() == cell)
                        {
                            let input = editor.show(ui, rect, session, &mut event);
                            menu(self, &input, None, &mut event);
                            return;
                        }
                        let show_arrow = writable
                            && field.dropdown()
                            && ui.is_visible()
                            && (item.is_some() || self.inline_active());
                        let arrow = show_arrow && {
                            ui.set_max_width(
                                (ui.available_width() - table::dropdown::ARROW_WIDTH).max(1.0),
                            );
                            table::dropdown::arrow(ui, rect, cell.editor()).clicked()
                        };
                        let mut label = field.label(ui, &value, status, item.is_none());
                        if summary.is_some() {
                            label = table::bold(label);
                            if field == Field::Status && summary.is_some_and(|s| s.blocked > 0) {
                                label = label.color(Palette::ui(ui).unsaved);
                            }
                        }
                        let truncated = table::paint_label_truncated(ui, rect, label);
                        if !ui.is_visible() {
                            return;
                        }
                        if field == Field::Completed && let Some(item) = item
                            && !item.history.is_empty() {
                            response.clone().on_hover_text(format!(
                                "Includes carryover history. Editing changes only the current block ({}).",
                                effort(item.details.completed.minutes())
                            ));
                        } else if assign {
                            response.clone().on_hover_text("Assign unfinished subtasks…");
                        } else if truncated {
                            response.clone().on_hover_text(&value);
                        }
                        if editable {
                            menu(self, &response, writable.then_some(field), &mut event);
                            let clicked = response.clicked() && !ui.input(|i| i.modifiers.shift);
                            if assign && clicked {
                                event.request = Some(Request::Transfer(id.unwrap(), false));
                            } else if writable && (arrow || clicked) {
                                event.request = Some(Request::Begin(cell, None, field.dropdown()));
                            }
                        } else if response.clicked()
                            && let Some(id) = id
                        {
                            self.selected = [id].into();
                        }
                    });
                }
            },
        );
        if let Some(at) = output.insert {
            let position = visible
                .get(at)
                .map(|(_, item)| Placement::Before(item.id))
                .or_else(|| visible.last().map(|(_, item)| Placement::After(item.id)));
            return Some(Action::Grid(Request::Insert(position)));
        }
        self.grid.range.clear();
        if let Some((range, (row, column))) = output.selection {
            self.grid.range.extend(
                rows[range.first.0..=range.last.0]
                    .iter()
                    .filter_map(row_key),
            );
            self.grid.cursor = field_at(column).map(|field| Cell {
                item: row_key(&rows[row]),
                field,
            });
        } else {
            self.grid.cursor = None;
        }
        if let Some(drop) =
            reorder.finish(ui, bounds, editable, false, |selected, anchor, after, y| {
                selected
                    .iter()
                    .all(|id| {
                        visible.iter().any(|(_, row)| &row.id == id)
                            && !plan.backlog.row(*id).is_some_and(|row| {
                                plan.backlog.row(anchor).is_some_and(|target| {
                                    (row..plan.backlog.end(row)).contains(&target)
                                })
                            })
                    })
                    .then_some((anchor, after, y))
            })
        {
            return Some(Action::Reorder(drop));
        }
        if interactive && let Some(editor) = self.grid.inline.as_ref() {
            let cell = editor.cell();
            if let Some((dr, dc)) = event.step {
                if dc != 0 {
                    let column = column_of(cell.field);
                    let parent = cell
                        .item
                        .and_then(|id| plan.backlog.row(id))
                        .is_some_and(|i| summaries[i].is_some());
                    let next = (1..=order.len())
                        .map(|i| {
                            (column as i32 + i as i32 * dc).rem_euclid(order.len() as i32) as usize
                        })
                        .filter_map(field_at)
                        .find(|field| {
                            field.writable(editor.draft.details.status)
                                && (!parent || matches!(field, Field::Title | Field::Owner))
                        });
                    if let Some(field) = next {
                        return Some(Action::Grid(Request::Begin(
                            Cell { field, ..cell },
                            None,
                            false,
                        )));
                    }
                }
                let next = row_of(cell.item).map(|index| {
                    let i = index.saturating_add_signed(dr as isize).min(rows.len() - 1);
                    match row_key(&rows[i]) {
                        Some(id) => Cell {
                            item: Some(id),
                            field: cell.field,
                        },
                        None => Cell::NEW,
                    }
                });
                return Some(Action::Grid(Request::Commit(next)));
            }
            if (event.commit || !event.shown && editor.focus.is_none())
                && event.request.is_none()
                && !egui::Popup::is_any_open(ui.ctx())
            {
                event.request = Some(Request::Commit(None));
            }
        }
        event.request.map(Action::Grid)
    }
}

fn row_menu(
    response: &egui::Response,
    item: Option<&Item>,
    field: Option<Field>,
    summary: Option<&Summary>,
    view: &BacklogView,
    book: &backlog::Backlog,
    event: &mut Event,
) {
    menu::context(response, |ui| {
        let id = item.map(|i| i.id);
        let mut action = |ui: &mut Ui, label, request| {
            if menu::item(ui, label).clicked() {
                event.request = Some(request);
                ui.close();
            }
        };
        if let Some(item) = item {
            if let Some(field) = field {
                action(
                    ui,
                    "Edit cell",
                    Request::Begin(Cell { item: id, field }, None, field.dropdown()),
                );
            }
            action(ui, "Item information…", Request::Details(id));
            menu::divider(ui);
            action(
                ui,
                "Add item below",
                Request::Insert(Some(Placement::After(item.id))),
            );
            action(
                ui,
                "Add subtask",
                Request::Insert(Some(Placement::Subtask(item.id))),
            );
            let roots = view.outline_rows(book, item.id);
            if roots.iter().all(|&row| book.sibling(row, false).is_some()) {
                action(ui, "Indent", Request::Outline(item.id, false));
            }
            if roots.iter().all(|&row| book.items()[row].depth > 0) {
                action(ui, "Outdent", Request::Outline(item.id, true));
            }
            if summary.is_some() {
                menu::divider(ui);
                action(
                    ui,
                    "Assign owner to all subtasks…",
                    Request::CopyOwner(item.id),
                );
                if summary.is_some_and(|s| s.status() != Status::Done) {
                    action(
                        ui,
                        "Assign unfinished subtasks…",
                        Request::Transfer(item.id, false),
                    );
                }
            } else if item.details.status != Status::Done {
                menu::divider(ui);
                action(ui, "Assign item…", Request::Transfer(item.id, false));
                if item.block.is_some() {
                    action(ui, "Carry over item…", Request::Transfer(item.id, true));
                }
            }
        } else {
            action(ui, "Add item", Request::Insert(None));
            action(ui, "Add item with details…", Request::Details(None));
        }
    });
}
