mod grid;

use crate::{App, ScheduleView, dialogs::TaskDraft, menu, table, theme::Palette};
use eframe::egui::{self, Context, Id, Ui};
use jacaplan_core::{
    Command, Plan, Schedule, Session, TaskId, WorkDuration,
    backlog::{self, Balance, Carryover, Details, Edit, Item, ItemId, Status, Summary},
    engineering::{Endpoint, outcomes::ReleaseId},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy)]
pub(super) enum BlockAction {
    Open(TaskId),
    Designate(TaskId),
    ConvertToTask(TaskId),
}

impl BlockAction {
    pub(super) fn for_task(plan: &Plan, schedule: &Schedule, task: TaskId) -> Option<Self> {
        if plan.backlog.blocks().contains(&task) {
            Some(Self::Open(task))
        } else if backlog::block_eligible(plan, schedule, task) {
            Some(Self::Designate(task))
        } else {
            None
        }
    }

    pub(super) fn available(self, access: jacaplan_core::server_api::ProjectAccess) -> bool {
        match self {
            Self::Open(_) => access.tasks.read,
            Self::Designate(task) => {
                crate::workspace::can_execute(access, &Command::Backlog(Edit::Designate(task)))
            }
            Self::ConvertToTask(task) => {
                crate::workspace::can_execute(access, &Command::Backlog(Edit::ConvertToTask(task)))
            }
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Open(_) => "Open backlog",
            Self::Designate(_) => "Use as time block",
            Self::ConvertToTask(_) => "Convert time block to task",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Filter {
    #[default]
    All,
    Unplanned,
    Block(TaskId),
}

impl Filter {
    fn includes(self, block: Option<TaskId>) -> bool {
        match self {
            Self::All => true,
            Self::Unplanned => block.is_none(),
            Self::Block(id) => block == Some(id),
        }
    }

    fn block(self) -> Option<TaskId> {
        match self {
            Self::Block(id) => Some(id),
            _ => None,
        }
    }

    fn label(self, plan: &Plan) -> String {
        match self {
            Self::All => "All".into(),
            Self::Unplanned => "Unplanned".into(),
            Self::Block(task) => block_label(plan, task),
        }
    }
}

#[derive(Default)]
pub(super) struct BacklogView {
    pub(super) filter: Filter,
    release: Option<ReleaseId>,
    selected: BTreeSet<ItemId>,
    collapsed: BTreeSet<ItemId>,
    scroll_to_item: Option<ItemId>,
    grid: grid::Grid,
    dialog: Option<Dialog>,
    error: Option<String>,
}

enum Dialog {
    Item(ItemDraft),
    Owner(ItemId),
    Transfer(TransferDraft),
}

enum Action {
    Grid(grid::Request),
    Edit(Edit),
    Reorder(table::reorder::Drop<ItemId>),
    OpenTask(TaskId),
    Undo,
    Redo,
}

impl App {
    pub(super) fn time_block_tools(&mut self, ui: &mut Ui) {
        let access = self.project_access();
        if let Some(action @ BlockAction::Open(_)) = self.selected.and_then(|task| {
            BlockAction::for_task(self.session.plan(), self.session.schedule(), task)
        }) && menu::command(ui, action.label(), action.available(access)).clicked()
        {
            self.run_block_action(action);
        }
    }

    pub(super) fn add_time_block_after(&mut self, after: Option<TaskId>) {
        let access = self.project_access();
        if access.tasks.read && access.tasks.edit && self.finish_edit() {
            self.task_draft = Some(TaskDraft::time_block(after));
        }
    }

    pub(super) fn run_block_action(&mut self, action: BlockAction) {
        if !self.finish_edit() {
            return;
        }
        match action {
            BlockAction::Open(task) => {
                self.select(task, true);
                self.backlog_view.set_filter(Filter::Block(task));
                self.view = ScheduleView::Backlog;
            }
            BlockAction::Designate(task) => {
                if self.command(Command::Backlog(Edit::Designate(task))) {
                    self.select(task, false);
                    self.status = Some("Time block designated".into());
                }
            }
            BlockAction::ConvertToTask(task) => {
                if self.command(Command::Backlog(Edit::ConvertToTask(task))) {
                    if self.backlog_view.filter == Filter::Block(task) {
                        self.backlog_view.set_filter(Filter::Unplanned);
                    }
                    self.status =
                        Some("Time block converted. Its backlog items moved to Unplanned.".into());
                }
            }
        }
    }

    pub(super) fn show_backlog(&mut self, ui: &mut Ui) {
        let access = self.project_access();
        let editable = self.view_editable(ScheduleView::Backlog);
        let peers = self
            .workspace
            .as_ref()
            .map_or(&[][..], |workspace| workspace.participants.as_slice());
        let result = self
            .backlog_view
            .show(ui, &self.session, access, editable, peers);
        if !matches!(result, Some(Action::Grid(_)))
            && (result.is_some() || self.backlog_view.dialog.is_some())
            && !self.finish_backlog_cell()
        {
            self.backlog_view.dialog = None;
            return;
        }
        match result {
            Some(Action::Edit(edit)) => {
                self.command(Command::Backlog(edit));
            }
            Some(Action::Reorder(drop)) => {
                if self.command(Command::Backlog(Edit::ReorderItems {
                    items: drop.rows.clone(),
                    anchor: drop.anchor,
                    after: drop.after,
                })) {
                    self.backlog_view.selected = drop.rows.into_iter().collect();
                }
            }
            Some(Action::OpenTask(id)) => {
                self.view = ScheduleView::Gantt;
                self.select(id, true);
            }
            Some(Action::Undo) => {
                self.command(Command::Undo);
            }
            Some(Action::Redo) => {
                self.command(Command::Redo);
            }
            Some(Action::Grid(request)) => self.handle_backlog_request(request, ui.ctx()),
            None => {}
        }
    }

    pub(super) fn show_backlog_dialog(&mut self, ctx: &Context) -> bool {
        let Some(mut dialog) = self.backlog_view.dialog.take() else {
            return false;
        };
        let modal = egui::Modal::new(Id::new("backlog-dialog")).show(ctx, |ui| {
            ui.set_width(390.0);
            let plan = self.session.plan();
            if let Some(error) = &self.backlog_view.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            match &mut dialog {
                Dialog::Owner(id) => {
                    ui.heading("Assign owner to all subtasks");
                    let Some(item) = plan.backlog.item(*id) else {
                        return DialogAction::Cancel;
                    };
                    let owner = item.details.owner
                        .and_then(|id| plan.resources.pool.get(&id))
                        .map_or("Unassigned", |owner| owner.name.as_str());
                    ui.label(format!(
                        "Set every subtask under “{}” to {owner}? This replaces individual assignments, including completed and hidden subtasks.",
                        item.details.title
                    ));
                    match buttons(ui, "Apply to all", true, false, |_| {}) {
                        FormAction::Submit => DialogAction::Commit(Edit::AssignOwnerToSubtasks(*id)),
                        FormAction::Stay => DialogAction::Stay,
                        FormAction::Cancel => DialogAction::Cancel,
                    }
                }
                Dialog::Item(draft) => draft.show(ui, plan),
                Dialog::Transfer(draft) => draft.show(ui, &self.session),
            }
        });
        let closing = modal.should_close();
        let mut action = modal.inner;
        if let Dialog::Item(draft) = &mut dialog {
            match draft.editor.finish(ctx, closing) {
                menu::SaveChoice::Save => {
                    let current = draft.id.and_then(|id| self.session.plan().backlog.item(id));
                    action = draft.submit(current);
                }
                menu::SaveChoice::Discard => action = DialogAction::Cancel,
                _ => {}
            }
        } else if closing {
            action = DialogAction::Cancel;
        }
        if matches!(action, DialogAction::Cancel) {
            self.backlog_view.error = None;
            return true;
        }
        match action {
            DialogAction::Commit(edit) => {
                let moved = matches!(edit, Edit::Assign { .. } | Edit::CarryOver { .. });
                if self.command(Command::Backlog(edit)) {
                    if moved {
                        self.backlog_view.selected.clear();
                    }
                    self.backlog_view.error = None;
                    return true;
                }
                self.backlog_view.error = self.error.take();
            }
            DialogAction::Error(error) => self.backlog_view.error = Some(error),
            DialogAction::Stay | DialogAction::Cancel => {}
        }
        self.backlog_view.dialog = Some(dialog);
        true
    }
}

impl BacklogView {
    pub(super) fn remap_ids(
        &mut self,
        items: &BTreeMap<ItemId, ItemId>,
        tasks: &BTreeMap<TaskId, TaskId>,
        resources: &BTreeMap<jacaplan_core::ResourceId, jacaplan_core::ResourceId>,
    ) {
        if items.is_empty() && tasks.is_empty() && resources.is_empty() {
            return;
        }
        let item_id = |id| items.get(&id).copied().unwrap_or(id);
        let task_id = |id| tasks.get(&id).copied().unwrap_or(id);
        let resource_id = |id| resources.get(&id).copied().unwrap_or(id);
        self.grid.remap_ids(item_id, task_id, resource_id);
        self.collapsed = std::mem::take(&mut self.collapsed)
            .into_iter()
            .map(item_id)
            .collect();
        self.scroll_to_item = self.scroll_to_item.map(item_id);
        self.selected = std::mem::take(&mut self.selected)
            .into_iter()
            .map(item_id)
            .collect();
        if let Filter::Block(id) = &mut self.filter {
            *id = task_id(*id);
        }
        match &mut self.dialog {
            Some(Dialog::Owner(id)) => *id = item_id(*id),
            Some(Dialog::Item(draft)) => {
                draft.id = draft.id.map(item_id);
                draft.block = draft.block.map(task_id);
                draft.details.owner = draft.details.owner.map(resource_id);
                if let Some(original) = &mut draft.original {
                    original.owner = original.owner.map(resource_id);
                }
            }
            Some(Dialog::Transfer(draft)) => {
                draft.blocks = std::mem::take(&mut draft.blocks)
                    .into_iter()
                    .map(|(item, block)| (item_id(item), block.map(task_id)))
                    .collect();
                draft.excluded = std::mem::take(&mut draft.excluded)
                    .into_iter()
                    .map(item_id)
                    .collect();
                draft.capacity_preview = None;
                draft.from = draft.from.map(task_id);
                if let Destination::Block(id) = &mut draft.destination {
                    *id = task_id(*id);
                }
            }
            None => {}
        }
    }

    pub(super) fn presence_target(
        &self,
        plan: &Plan,
    ) -> Option<jacaplan_core::server_api::PresenceTarget> {
        let item = match &self.dialog {
            Some(Dialog::Owner(id)) => Some(*id),
            Some(Dialog::Item(draft)) => draft.id,
            Some(Dialog::Transfer(draft)) => draft.blocks.keys().next().copied(),
            None => self
                .grid
                .active_item()
                .or_else(|| self.selected.iter().next().copied()),
        }?;
        plan.backlog.item(item)?;
        Some(jacaplan_core::server_api::PresenceTarget::Backlog { item })
    }

    pub(super) fn editing(&self) -> bool {
        self.dialog.is_some() || self.inline_active()
    }

    pub(super) fn has_dialog(&self) -> bool {
        self.dialog.is_some()
    }

    fn set_filter(&mut self, filter: Filter) {
        if self.filter != filter {
            self.filter = filter;
            self.selected.clear();
        }
    }

    fn expand_ancestors(&mut self, book: &backlog::Backlog, id: ItemId) {
        let mut row = book.row(id);
        while let Some(parent) = row.and_then(|row| book.parent(row)) {
            self.collapsed.remove(&book.items()[parent].id);
            row = Some(parent);
        }
    }

    fn matching(&self, plan: &Plan) -> impl Fn(&Item, Option<TaskId>) -> bool + use<> {
        let filter = self.filter;
        let release_items = self
            .release
            .and_then(|id| plan.engineering.readiness(plan, Endpoint::Release(id)))
            .map(|ready| {
                ready
                    .work
                    .into_iter()
                    .map(|work| work.item)
                    .collect::<BTreeSet<_>>()
            });
        move |item, block| {
            filter.includes(block)
                && release_items
                    .as_ref()
                    .is_none_or(|items| items.contains(&item.id))
        }
    }

    fn transfer_for_item(&self, plan: &Plan, id: ItemId, from: Option<TaskId>) -> TransferDraft {
        let includes = self.matching(plan);
        let selected = plan.backlog.selected_leaves(&[id].into());
        let items = plan
            .backlog
            .leaves()
            .filter(|item| selected.contains(&item.id) && includes(item, item.block));
        TransferDraft::new(items, from)
    }

    fn show(
        &mut self,
        ui: &mut Ui,
        session: &Session,
        access: jacaplan_core::server_api::ProjectAccess,
        editable: bool,
        peers: &[jacaplan_core::server_api::CollaboratorPresence],
    ) -> Option<Action> {
        let plan = session.plan();
        let schedule = session.schedule();
        if self
            .filter
            .block()
            .is_some_and(|id| !plan.backlog.blocks().contains(&id))
        {
            self.set_filter(Filter::All);
        }
        let mut filter = self.filter;
        let mut open = None;
        ui.scope(|ui| {
            jacaplan::menu_layout::control(ui.style_mut());
            ui.horizontal_wrapped(|ui| {
                ui.label("Time block");
                menu::combo("backlog-filter")
                    .accessible_name("Time block filter")
                    .selected_text(filter.label(plan))
                    .width(210.0)
                    .truncate()
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut filter, Filter::All, "All");
                        ui.selectable_value(&mut filter, Filter::Unplanned, "Unplanned");
                        for &block in plan.backlog.blocks() {
                            ui.selectable_value(
                                &mut filter,
                                Filter::Block(block),
                                block_label(plan, block),
                            );
                        }
                    });
                if let Some(block) = filter.block()
                    && menu::command(ui, "Show in Gantt", true).clicked()
                {
                    open = Some(Action::OpenTask(block));
                }
            });
        });
        self.set_filter(filter);

        let releases = plan.engineering.releases();
        self.release = self
            .release
            .filter(|id| access.can_read_engineering() && releases.contains_key(id));
        if access.can_read_engineering() && !releases.is_empty() {
            let label = self
                .release
                .and_then(|id| releases.get(&id))
                .map_or("All releases", |release| release.title.as_str());
            menu::combo("backlog-release-filter")
                .accessible_name("Release target filter")
                .selected_text(label)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.release, None, "All releases");
                    for (&id, release) in releases {
                        let title = release.phase.as_ref().map_or_else(
                            || release.title.clone(),
                            |phase| format!("{} · {phase}", release.title),
                        );
                        ui.selectable_value(&mut self.release, Some(id), title);
                    }
                });
        }
        let book = &plan.backlog;
        let includes = self.matching(plan);
        let summaries = book.summaries(&includes);
        let mut visible = Vec::new();
        let mut skip_to = 0;
        for (row, item) in book.items().iter().enumerate() {
            if row < skip_to {
                continue;
            }
            if let Some(summary) = &summaries[row] {
                if summary.count == 0 {
                    continue;
                }
                if self.collapsed.contains(&item.id) {
                    skip_to = book.end(row);
                }
            } else if !includes(item, item.block) {
                continue;
            }
            visible.push((row, item));
        }
        let selectable: BTreeSet<_> = visible.iter().map(|(_, item)| item.id).collect();
        self.selected.retain(|id| selectable.contains(id));

        if let Some(block) = filter.block() {
            if access.can_read_schedule() {
                capacity(ui, plan, schedule, block);
            }
            if plan
                .backlog
                .items()
                .iter()
                .any(|item| item.history.iter().any(|entry| entry.from.task == block))
            {
                egui::CollapsingHeader::new("Carryover from this block").show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("backlog-archive")
                        .max_height(105.0)
                        .show(ui, |ui| {
                            for item in plan.backlog.items() {
                                for entry in
                                    item.history.iter().filter(|entry| entry.from.task == block)
                                {
                                    ui.horizontal_wrapped(|ui| {
                                        ui.strong(&item.details.title);
                                        history_row(ui, entry);
                                    });
                                }
                            }
                        });
                });
            }
        }
        let mut action = open;
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if menu::command(ui, "Select visible", !selectable.is_empty()).clicked() {
                self.selected.clone_from(&selectable);
            }
            if menu::command(ui, "Clear selection", !self.selected.is_empty()).clicked() {
                self.selected.clear();
            }
            let selected = book.selected_leaves(&self.selected);
            let movable: Vec<_> = book
                .leaves()
                .filter(|item| {
                    item.details.status != Status::Done
                        && selected.contains(&item.id)
                        && includes(item, item.block)
                })
                .collect();
            if menu::command(ui, "Assign selected…", editable && !movable.is_empty()).clicked() {
                self.dialog = Some(Dialog::Transfer(TransferDraft::new(
                    movable.iter().copied(),
                    None,
                )));
            }
            if filter.block().is_some()
                && menu::command(ui, "Carry over selected…", editable && !movable.is_empty())
                    .clicked()
            {
                self.dialog = Some(Dialog::Transfer(TransferDraft::new(
                    movable.iter().copied(),
                    filter.block(),
                )));
            }
            let rank_target = if self.selected.len() == 1 {
                visible
                    .iter()
                    .find(|(_, item)| self.selected.contains(&item.id))
                    .map(|&(row, _)| row)
            } else {
                None
            };
            for (label, after) in [("Move up", false), ("Move down", true)] {
                let target = rank_target.and_then(|index| {
                    let adjacent = book.sibling(index, after)?;
                    let anchor = book.items()[adjacent].id;
                    if !selectable.contains(&anchor) {
                        return None;
                    }
                    Some(Edit::Reorder {
                        id: book.items()[index].id,
                        anchor,
                        after,
                    })
                });
                if menu::command(ui, label, editable && target.is_some()).clicked() {
                    action = target.map(Action::Edit);
                }
            }
            if menu::command(ui, "Undo", editable && session.can_undo()).clicked() {
                action = Some(Action::Undo);
            }
            if menu::command(ui, "Redo", editable && session.can_redo()).clicked() {
                action = Some(Action::Redo);
            }
            if !self.selected.is_empty() {
                if self.selected.len() == movable.len() {
                    ui.weak(format!("{} selected", self.selected.len()));
                } else {
                    ui.weak(format!(
                        "{} selected · {} unfinished",
                        self.selected.len(),
                        movable.len()
                    ));
                }
            }
        });
        if visible.is_empty() && !editable {
            ui.label("No backlog items match this filter.");
        }
        let grid_action = self.table(
            ui,
            session,
            &visible,
            &summaries,
            grid::GridAccess {
                resource_readable: access.resources.read,
                editable,
                peers,
            },
        );
        action.or(grid_action)
    }
}

fn capacity(ui: &mut Ui, plan: &Plan, schedule: &Schedule, block: TaskId) {
    let Some(info) = plan.backlog.capacity(plan, schedule, block) else {
        return;
    };
    let palette = Palette::ui(ui);
    egui::Frame::new()
        .fill(palette.panel)
        .stroke(egui::Stroke::new(1.0_f32, palette.line))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong("Remaining capacity");
                if backlog::block_eligible(plan, schedule, block)
                    && let Some(index) = plan.index(block)
                {
                    let row = &schedule.rows[index];
                    ui.weak(format!(
                        "{}–{}",
                        crate::locale::get().date(row.start.date),
                        crate::locale::get().date(row.finish.date)
                    ));
                } else {
                    ui.colored_label(
                        palette.critical_text,
                        "Time block has no active scheduled window",
                    );
                }
            });
            show_balance(ui, None, info.total, palette);
            if info.total.actual_minutes > 0 {
                ui.weak(format!(
                    "{} actual posted to this block",
                    effort(info.total.actual_minutes)
                ));
            }
            if info.unassigned > 0 || info.unestimated > 0 {
                ui.horizontal_wrapped(|ui| {
                    if info.unassigned > 0 {
                        ui.label(format!(
                            "{} unassigned · {} estimated",
                            info.unassigned,
                            effort(info.unassigned_minutes)
                        ));
                    }
                    if info.unestimated > 0 {
                        ui.label(format!("{} unestimated", info.unestimated));
                    }
                });
            }
            if !info.resources.is_empty() {
                egui::CollapsingHeader::new("By resource")
                    .default_open(true)
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt("backlog-capacity")
                            .max_height(100.0)
                            .show(ui, |ui| {
                                for (id, balance) in &info.resources {
                                    show_balance(
                                        ui,
                                        Some(&plan.resources.pool[id].name),
                                        *balance,
                                        palette,
                                    );
                                }
                            });
                    });
            }
        });
}

fn show_balance(ui: &mut Ui, owner: Option<&str>, balance: Balance, palette: &Palette) {
    ui.horizontal_wrapped(|ui| {
        if let Some(owner) = owner {
            ui.strong(owner);
        }
        ui.label(format!(
            "{} demand / {} reserved",
            effort(balance.demand_minutes),
            effort(balance.reserved_remaining_minutes)
        ));
        if balance.shortfall() > 0 {
            ui.colored_label(
                palette.critical_text,
                format!("{} over capacity", effort(balance.shortfall())),
            );
        }
    });
}

fn history_row(ui: &mut Ui, entry: &Carryover) {
    ui.label(format!(
        "{} → {} · {} completed · {} carried",
        entry.from.title,
        entry
            .to
            .as_ref()
            .map_or("Unplanned", |block| block.title.as_str()),
        effort(entry.completed.minutes()),
        entry
            .remaining
            .map_or_else(|| "Unestimated".into(), |work| effort(work.minutes()))
    ));
    if entry.source_actual.minutes() > 0 {
        let whose = entry.source_owner.as_deref().unwrap_or("whole block");
        ui.weak(format!(
            "{} posted actuals at source ({whose})",
            effort(entry.source_actual.minutes())
        ));
    }
}

fn effort(minutes: u64) -> String {
    match (minutes / 60, minutes % 60) {
        (hours, 0) => format!("{hours}h"),
        (0, minutes) => format!("{minutes}m"),
        (hours, minutes) => format!("{hours}h {minutes}m"),
    }
}

fn block_label(plan: &Plan, task: TaskId) -> String {
    plan.index(task).map_or_else(
        || format!("Time block #{task}"),
        |index| format!("{} · #{task}", plan.tasks[index].name),
    )
}

fn summary_block(plan: &Plan, summary: &Summary) -> String {
    if summary.blocks.is_empty() {
        "Unplanned".into()
    } else if summary.unplanned {
        "Partially planned".into()
    } else if let Some(id) = summary.single_block() {
        block_label(plan, id)
    } else {
        format!("Multiple ({})", summary.blocks.len())
    }
}

fn summary_status(summary: &Summary) -> String {
    let status = summary.status();
    if summary.blocked > 0 && status != Status::Blocked {
        format!("{} · {} blocked", status.label(), summary.blocked)
    } else {
        status.label().into()
    }
}

fn summary_remaining(summary: &Summary) -> String {
    let known = effort(summary.remaining_minutes);
    if summary.unestimated == 0 {
        known
    } else {
        format!("{known} + {} unestimated", summary.unestimated)
    }
}

enum DialogAction {
    Stay,
    Cancel,
    Commit(Edit),
    Error(String),
}

enum FormAction {
    Stay,
    Cancel,
    Submit,
}

struct ItemDraft {
    editor: menu::Editor,
    id: Option<ItemId>,
    block: Option<TaskId>,
    original: Option<Details>,
    details: Details,
    remaining: String,
    completed: String,
    focus: bool,
}

impl ItemDraft {
    fn new(block: Option<TaskId>, item: Option<&Item>) -> Self {
        let details = item.map(|item| item.details.clone()).unwrap_or_default();
        Self {
            editor: menu::Editor::default(),
            id: item.map(|item| item.id),
            block,
            original: item.map(|item| item.details.clone()),
            remaining: effort_text(details.remaining),
            completed: effort_text(completed_effort(details.completed)),
            details,
            focus: true,
        }
    }

    fn show(&mut self, ui: &mut Ui, plan: &Plan) -> DialogAction {
        ui.heading(if self.id.is_some() {
            "Edit backlog item"
        } else {
            "Add backlog item"
        });
        let current = self.id.and_then(|id| plan.backlog.item(id));
        if let Some(item) = current {
            self.refresh(item);
        }
        if self.id.is_some() && current.is_none() {
            ui.label("This backlog item was removed. You can copy your draft before closing.");
        }
        let summary = self.id.and_then(|id| plan.backlog.summary(id));
        ui.weak(if let Some(s) = &summary {
            summary_block(plan, s)
        } else {
            current
                .map_or(self.block, |item| item.block)
                .map_or_else(|| "Unplanned".into(), |id| block_label(plan, id))
        });
        ui.label("Title");
        let name = ui
            .add(egui::TextEdit::singleline(&mut self.details.title).desired_width(f32::INFINITY));
        if std::mem::take(&mut self.focus) {
            name.request_focus();
        }
        if let Some(s) = &summary {
            ui.strong(format!(
                "{} · {}/{} done",
                summary_status(s),
                s.done,
                s.count
            ));
        } else {
            ui.label("Status");
            menu::combo("backlog-item-status")
                .selected_text(self.details.status.label())
                .show_ui(ui, |ui| {
                    for &status in Status::ALL {
                        ui.selectable_value(&mut self.details.status, status, status.label());
                    }
                });
        }
        ui.label("Owner");
        let owner = self
            .details
            .owner
            .and_then(|id| plan.resources.pool.get(&id))
            .map_or("Unassigned", |resource| &resource.name);
        menu::combo("backlog-item-owner")
            .selected_text(owner)
            .searchable()
            .show_ui(ui, |ui| {
                use crate::table::resource_picker::{Choice, search};
                let mut choices = vec![Choice::new("Unassigned".into(), None)];
                choices.extend(
                    plan.resources
                        .pool
                        .values()
                        .filter(|resource| backlog::owner_eligible(plan, resource.id))
                        .map(|r| Choice::new(format!("{} · #{}", r.name, r.id), Some(r.id))),
                );
                if let Some(owner) = search(ui, choices) {
                    self.details.owner = owner;
                }
            });
        let effort_focused = if let Some(s) = &summary {
            ui.label(format!(
                "{} remaining · {} completed across all blocks",
                summary_remaining(s),
                effort(s.completed_minutes)
            ));
            let book = &plan.backlog;
            if let Some(row) = self.id.and_then(|id| book.row(id)) {
                let mut totals = BTreeMap::<Option<TaskId>, u64>::new();
                for child in &book.items()[row + 1..book.end(row)] {
                    *totals.entry(child.block).or_default() += child.details.completed.minutes();
                    for entry in &child.history {
                        *totals.entry(Some(entry.from.task)).or_default() +=
                            entry.completed.minutes();
                    }
                }
                egui::ScrollArea::vertical()
                    .max_height(116.0)
                    .show(ui, |ui| {
                        for (block, minutes) in totals.into_iter().filter(|(_, m)| *m > 0) {
                            let label = block
                                .map_or_else(|| "Unplanned".into(), |id| block_label(plan, id));
                            ui.weak(format!("{label} · {} completed", effort(minutes)));
                        }
                    });
            }
            false
        } else {
            ui.label("Remaining effort");
            let remaining = ui.add(
                egui::TextEdit::singleline(&mut self.remaining)
                    .hint_text("e.g. 1d 3h 30m · blank if unestimated"),
            );
            ui.label("Completed effort in this block");
            let completed = ui.add(
                egui::TextEdit::singleline(&mut self.completed).hint_text("e.g. 3h · optional"),
            );
            remaining.has_focus() || completed.has_focus()
        };
        if let Some(item) = self.id.and_then(|id| plan.backlog.item(id))
            && !item.history.is_empty()
        {
            egui::CollapsingHeader::new("Carryover history").show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(112.0)
                    .show(ui, |ui| {
                        for entry in &item.history {
                            history_row(ui, entry);
                        }
                    });
            });
        }
        let enter = (name.has_focus() || effort_focused)
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        let dirty = !self
            .value()
            .is_ok_and(|value| value == self.original.clone().unwrap_or_default());
        let writable = self.id.is_none() || current.is_some();
        match buttons(ui, "Save item", writable, enter, |ui| {
            self.editor.status(
                ui,
                dirty,
                writable,
                if self.id.is_some() {
                    "Saved to plan"
                } else {
                    "New item"
                },
            );
        }) {
            FormAction::Submit => self.submit(current),
            FormAction::Cancel => DialogAction::Cancel,
            FormAction::Stay => DialogAction::Stay,
        }
    }

    fn submit(&self, current: Option<&Item>) -> DialogAction {
        match self.edit(current) {
            Ok(edit) => DialogAction::Commit(edit),
            Err(error) => DialogAction::Error(error),
        }
    }

    fn refresh(&mut self, item: &Item) {
        let Some(original) = &mut self.original else {
            return;
        };
        let current = &item.details;
        use crate::workspace::refresh_draft_field;
        refresh_draft_field(&mut self.details.title, &mut original.title, &current.title);
        refresh_draft_field(
            &mut self.details.status,
            &mut original.status,
            &current.status,
        );
        refresh_draft_field(&mut self.details.owner, &mut original.owner, &current.owner);
        if self.remaining == effort_text(original.remaining) {
            original.remaining = current.remaining;
            self.remaining = effort_text(current.remaining);
        }
        if self.completed == effort_text(completed_effort(original.completed)) {
            original.completed = current.completed;
            self.completed = effort_text(completed_effort(current.completed));
            self.block = item.block;
        }
    }

    fn edit(&self, current: Option<&Item>) -> Result<Edit, String> {
        let draft = self.value()?;
        let Some(original) = &self.original else {
            return Ok(Edit::Add {
                details: draft,
                block: self.block,
            });
        };
        let current = current.ok_or("This backlog item was removed.")?;
        if current.block != self.block && draft.completed != original.completed {
            return Err(
                "A collaborator moved this item. Reopen it to enter effort for its current block."
                    .into(),
            );
        }
        let mut details = current.details.clone();
        use crate::workspace::merge_draft_field;
        merge_draft_field(
            &mut details.title,
            &original.title,
            draft.title.trim().to_owned(),
        )?;
        merge_draft_field(&mut details.status, &original.status, draft.status)?;
        merge_draft_field(&mut details.owner, &original.owner, draft.owner)?;
        merge_draft_field(&mut details.remaining, &original.remaining, draft.remaining)?;
        merge_draft_field(&mut details.completed, &original.completed, draft.completed)?;
        Ok(Edit::Update {
            id: current.id,
            details,
        })
    }

    fn value(&self) -> Result<Details, String> {
        let parse = |text: &str| {
            (!text.trim().is_empty())
                .then(|| text.parse::<WorkDuration>())
                .transpose()
                .map_err(|error| error.to_string())
        };
        Ok(Details {
            remaining: parse(&self.remaining)?,
            completed: parse(&self.completed)?.unwrap_or_default(),
            ..self.details.clone()
        })
    }
}

fn effort_text(effort: Option<WorkDuration>) -> String {
    effort.map(|value| value.to_string()).unwrap_or_default()
}

fn completed_effort(effort: WorkDuration) -> Option<WorkDuration> {
    (!effort.is_zero()).then_some(effort)
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Destination {
    Pending,
    Unplanned,
    Block(TaskId),
}

struct TransferDraft {
    blocks: BTreeMap<ItemId, Option<TaskId>>,
    from: Option<TaskId>,
    destination: Destination,
    excluded: BTreeSet<ItemId>,
    capacity_preview: Option<(u64, Result<backlog::Capacity, String>)>,
}

impl TransferDraft {
    fn new<'a>(items: impl IntoIterator<Item = &'a Item>, from: Option<TaskId>) -> Self {
        Self {
            blocks: items
                .into_iter()
                .filter(|item| {
                    item.details.status != Status::Done
                        && from.is_none_or(|block| item.block == Some(block))
                })
                .map(|item| (item.id, item.block))
                .collect(),
            from,
            destination: Destination::Pending,
            excluded: BTreeSet::new(),
            capacity_preview: None,
        }
    }

    fn show(&mut self, ui: &mut Ui, session: &Session) -> DialogAction {
        let plan = session.plan();
        let schedule = session.schedule();
        let verb = if self.from.is_some() {
            "Carry over"
        } else {
            "Assign"
        };
        ui.heading(format!("{verb} selected items"));
        ui.label(format!(
            "{} selected",
            self.blocks.len() - self.excluded.len()
        ));
        if let Some(from) = self.from {
            ui.weak(format!("From {}", block_label(plan, from)));
        }
        ui.collapsing("Items to transfer", |ui| {
            egui::ScrollArea::vertical()
                .max_height(115.0)
                .show(ui, |ui| {
                    for &id in self.blocks.keys() {
                        let Some(item) = plan.backlog.item(id) else {
                            continue;
                        };
                        let mut included = !self.excluded.contains(&id);
                        if ui
                            .push_id(id.0, |ui| ui.checkbox(&mut included, &item.details.title))
                            .inner
                            .changed()
                        {
                            if included {
                                self.excluded.remove(&id);
                            } else {
                                self.excluded.insert(id);
                            }
                            self.capacity_preview = None;
                        }
                    }
                });
        });
        let previous = self.destination;
        let selected = match self.destination {
            Destination::Pending => "Choose a destination".into(),
            Destination::Unplanned => "Unplanned".into(),
            Destination::Block(id) => block_label(plan, id),
        };
        menu::combo("backlog-target")
            .accessible_name("Transfer destination")
            .selected_text(selected)
            .width(260.0)
            .truncate()
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.destination, Destination::Unplanned, "Unplanned");
                for &id in plan.backlog.blocks() {
                    let eligible = if let Some(from) = self.from {
                        backlog::carryover_target(plan, schedule, from, id)
                    } else {
                        backlog::block_eligible(plan, schedule, id)
                    };
                    if eligible {
                        ui.selectable_value(
                            &mut self.destination,
                            Destination::Block(id),
                            block_label(plan, id),
                        );
                    }
                }
            });
        if previous != self.destination {
            self.capacity_preview = None;
        }
        let edit = self.edit(plan);
        let mut enabled = edit.as_ref().is_ok_and(Option::is_some);
        if let Err(error) = &edit {
            ui.colored_label(ui.visuals().warn_fg_color, error);
        }
        if let (Ok(Some(edit)), Destination::Block(target)) = (&edit, self.destination) {
            if self
                .capacity_preview
                .as_ref()
                .is_none_or(|(revision, _)| *revision != session.revision())
            {
                let result = session
                    .preview(Command::Backlog(edit.clone()))
                    .map_err(|error| error.to_string())
                    .and_then(|(plan, schedule)| {
                        plan.backlog
                            .capacity(&plan, &schedule, target)
                            .ok_or_else(|| "This destination has no capacity to review.".into())
                    });
                self.capacity_preview = Some((session.revision(), result));
            }
            if let Some((_, result)) = &self.capacity_preview {
                match result {
                    Ok(capacity) => transfer_capacity(ui, plan, capacity),
                    Err(error) => {
                        ui.colored_label(ui.visuals().warn_fg_color, error);
                        enabled = false;
                    }
                }
            }
        }
        match buttons(ui, verb, enabled, false, |_| {}) {
            FormAction::Submit => edit
                .ok()
                .flatten()
                .map_or(DialogAction::Stay, DialogAction::Commit),
            FormAction::Cancel => DialogAction::Cancel,
            FormAction::Stay => DialogAction::Stay,
        }
    }

    fn edit(&self, plan: &Plan) -> Result<Option<Edit>, String> {
        let target = match self.destination {
            Destination::Pending => return Ok(None),
            Destination::Unplanned => None,
            Destination::Block(task) => Some(task),
        };
        let mut items = BTreeSet::new();
        for (&id, &block) in &self.blocks {
            if self.excluded.contains(&id) {
                continue;
            }
            if plan
                .backlog
                .item(id)
                .is_none_or(|item| item.block != block || item.details.status == Status::Done)
                || plan
                    .backlog
                    .row(id)
                    .is_some_and(|row| plan.backlog.is_summary(row))
            {
                return Err("A collaborator moved or removed a selected item. Reopen this dialog to review the selection.".into());
            }
            items.insert(id);
        }
        if items.is_empty() {
            return Ok(None);
        }
        Ok(Some(if let Some(from) = self.from {
            Edit::CarryOver {
                items,
                from,
                to: target,
            }
        } else {
            Edit::Assign {
                items,
                block: target,
            }
        }))
    }
}

fn transfer_capacity(ui: &mut Ui, plan: &Plan, capacity: &backlog::Capacity) {
    let palette = Palette::ui(ui);
    ui.strong("Destination capacity after transfer");
    show_balance(ui, None, capacity.total, palette);
    egui::ScrollArea::vertical()
        .max_height(140.0)
        .id_salt("transfer-capacity")
        .show(ui, |ui| {
            let mut owners: Vec<_> = capacity.resources.iter().collect();
            owners.sort_by_key(|(id, balance)| (std::cmp::Reverse(balance.shortfall()), **id));
            for (&id, &balance) in owners {
                show_balance(ui, Some(&plan.resources.pool[&id].name), balance, palette);
            }
        });
    if capacity.unassigned > 0 || capacity.unestimated > 0 {
        ui.weak(format!(
            "{} unassigned · {} unestimated",
            capacity.unassigned, capacity.unestimated
        ));
    }
}

fn buttons(
    ui: &mut Ui,
    label: &str,
    enabled: bool,
    enter: bool,
    status: impl FnOnce(&mut Ui),
) -> FormAction {
    ui.horizontal(|ui| {
        let submit = ui
            .add_enabled_ui(enabled, |ui| menu::primary(ui, label).clicked())
            .inner;
        let cancel = ui.button("Cancel").clicked();
        status(ui);
        if cancel {
            FormAction::Cancel
        } else if submit || (enter && enabled) {
            FormAction::Submit
        } else {
            FormAction::Stay
        }
    })
    .inner
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_item_draft_preserves_text_and_protects_edit_conflicts() {
        let mut item = Item {
            id: ItemId(1),
            depth: 0,
            details: Details {
                title: "Original".into(),
                ..Details::default()
            },
            block: Some(TaskId(1)),
            history: Vec::new(),
        };
        let mut draft = ItemDraft::new(item.block, Some(&item));
        draft.details.title = "Local title".into();
        item.details.title = "Shared title".into();
        draft.refresh(&item);
        assert!(draft.edit(Some(&item)).is_err());
        assert_eq!(draft.details.title, "Local title");

        draft.details.title.clone_from(&item.details.title);
        draft.completed = "2h".into();
        item.block = Some(TaskId(2));
        draft.refresh(&item);
        assert!(draft.edit(Some(&item)).is_err());
        assert_eq!(draft.completed, "2h");
    }
}
