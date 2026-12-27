mod grid;
use crate::{App, menu, table, theme::Palette};
use eframe::egui::{self, Context, Id, Key, Modifiers, RichText, Ui};
pub(super) use grid::parse_price;
use grid::{Column, Inline, Insertion};
use jacaplan_core::{
    Command, Plan, Schedule, Session, TaskDuration, TaskId,
    procurement::{Book, Details, Edit, Item, ItemId, Outline, Status},
};
use std::collections::{BTreeSet, HashMap};

#[derive(Default)]
pub(super) struct ProcurementView {
    selected: Option<ItemId>,
    total_selected: bool,
    collapsed: BTreeSet<ItemId>,
    reveal: bool,
    cursor: Option<Column>,
    drag_rows: Vec<ItemId>,
    inline: Option<Inline>,
    columns: grid::ColumnSettings,
    risk_editable: bool,
    skip_indent_warning: bool,
    dialog: Option<Dialog>,
    editor: menu::Editor,
    error: Option<String>,
}

enum Dialog {
    Item(Box<Draft>),
    Remove(ItemId),
    ConfirmIndent {
        children: Vec<ItemId>,
        parent: ItemId,
        remember: bool,
    },
}

struct Draft {
    id: Option<ItemId>,
    name: String,
    part_number: String,
    supplier: String,
    quantity: String,
    price: String,
    lead: String,
    planned: String,
    ordered: String,
    received: String,
    predecessors: BTreeSet<TaskId>,
    required_by: BTreeSet<TaskId>,
    search: String,
    focus: bool,
    reveal_links: bool,
}

#[derive(Clone, Copy)]
enum Action {
    Add,
    Insert(Insertion),
    Edit,
    Risk,
    Outline(Outline),
    Remove,
}

const MOVES: [(&str, Key, Outline); 4] = [
    ("Outdent", Key::ArrowLeft, Outline::Outdent),
    ("Indent", Key::ArrowRight, Outline::Indent),
    ("Move up", Key::ArrowUp, Outline::Up),
    ("Move down", Key::ArrowDown, Outline::Down),
];

fn outline_rows(
    book: &Book,
    row: usize,
    selection: &[ItemId],
    direction: Outline,
) -> Option<Vec<usize>> {
    if !matches!(direction, Outline::Indent | Outline::Outdent)
        || selection.len() < 2
        || !selection.contains(&book.items()[row].id)
    {
        return book.can_outline(row, direction).then_some(vec![row]);
    }
    let ids: BTreeSet<_> = selection.iter().copied().collect();
    let rows = book
        .items()
        .iter()
        .enumerate()
        .filter_map(|(i, item)| ids.contains(&item.id).then_some(i));
    let roots = table::outline_roots(rows, |i| book.end(i));
    // A BOM group must have one destination. Never turn a later sibling
    // into the child of the preceding selected item.
    if roots.windows(2).any(|pair| {
        book.end(pair[0]) != pair[1] || book.items()[pair[0]].depth != book.items()[pair[1]].depth
    }) || roots.iter().any(|&i| !book.can_outline(i, direction))
    {
        return None;
    }
    Some(roots)
}

fn outline_command(ids: &[ItemId], direction: Outline) -> Command {
    table::outline_command(
        ids.iter()
            .map(|&id| Command::Procurement(Edit::Outline(id, direction)))
            .collect(),
        direction == Outline::Outdent,
    )
}

impl App {
    pub(super) fn procurement_keyboard(&mut self, ctx: &Context) {
        if self.procurement_view.total_selected
            || !self.view_editable(self.view)
            || egui::Popup::is_any_open(ctx)
        {
            return;
        }
        let pressed = |key, modifiers| ctx.input_mut(|input| input.consume_key(modifiers, key));
        if pressed(Key::Insert, Modifiers::NONE) {
            self.purchase_action(Action::Insert(Insertion::Below(
                self.procurement_view.selected,
            )));
        } else if pressed(Key::Delete, Modifiers::NONE) {
            self.purchase_action(Action::Remove);
        } else if pressed(Key::Enter, Modifiers::ALT) {
            self.purchase_action(Action::Edit);
        } else if pressed(Key::F2, Modifiers::NONE) || pressed(Key::Enter, Modifiers::NONE) {
            self.procurement_view
                .edit_selected(self.session.plan(), None);
        } else if let Some(text) = crate::table_keys::typed_text(ctx) {
            self.procurement_view
                .edit_selected(self.session.plan(), Some(text));
        } else {
            for (_, key, action) in MOVES {
                if pressed(key, Modifiers::ALT) {
                    self.purchase_action(Action::Outline(action));
                    break;
                }
            }
        }
    }

    fn purchase_action(&mut self, action: Action) {
        if !self.finish_purchase_cell() {
            return;
        }
        if matches!(action, Action::Risk) {
            if self.project_access().can_read_schedule_risk() {
                self.schedule_risk = Some(crate::schedule_risk_dialog::Panel::for_purchase(
                    self.session.plan(),
                    self.procurement_view.selected,
                ));
            }
            return;
        }
        let plan = self.session.plan();
        let view = &mut self.procurement_view;
        let book = &plan.procurement;
        let selected = view.selected.and_then(|id| book.index(id));
        view.error = None;
        if let Action::Insert(position) = action {
            let position = match position {
                Insertion::Below(Some(id)) => book
                    .index(id)
                    .and_then(|row| {
                        let next = if view.collapsed.contains(&id) {
                            book.end(row)
                        } else {
                            row + 1
                        };
                        book.items().get(next)
                    })
                    .map_or(position, |next| Insertion::Before(next.id)),
                other => other,
            };
            view.insert(position, None);
            return;
        }
        if matches!(action, Action::Add) {
            view.dialog = Some(Dialog::Item(Box::new(Draft::new(plan, None))));
            return;
        }
        let Some(row) = selected else { return };
        let item = &book.items()[row];
        match action {
            Action::Edit => {
                view.dialog = Some(Dialog::Item(Box::new(Draft::new(plan, Some(item)))))
            }
            Action::Remove => view.dialog = Some(Dialog::Remove(item.id)),
            Action::Outline(direction) => {
                let Some(roots) = outline_rows(book, row, &view.drag_rows, direction) else {
                    if view.drag_rows.len() > 1 {
                        self.status = Some(
                            "Choose sibling items that can move together at this level.".into(),
                        );
                    }
                    return;
                };
                let first = roots[0];
                let children: Vec<_> = roots.iter().map(|&i| book.items()[i].id).collect();
                if !view.skip_indent_warning
                    && direction == Outline::Indent
                    && !book.is_summary(first - 1)
                {
                    view.dialog = Some(Dialog::ConfirmIndent {
                        children,
                        parent: book.items()[first - 1].id,
                        remember: false,
                    });
                    return;
                }
                if self.command(outline_command(&children, direction)) {
                    self.procurement_view.reveal = children.len() == 1;
                }
            }
            _ => {}
        }
    }

    pub(super) fn show_procurement(&mut self, ui: &mut Ui) {
        let editable = self.view_editable(self.view);
        self.procurement_view.risk_editable =
            self.project_access().can_edit_schedule_risk() && self.supports_schedule_risk();
        let mut layout = self.procurement_view.columns.layout.clone();
        ui.horizontal_wrapped(|ui| {
            menu::dropdown(ui, "Columns", 224.0, true, |ui| {
                grid::columns_menu(ui, &mut layout, &mut self.procurement_view.columns.presets)
            });
            self.baseline_tools(ui);
            if menu::command(
                ui,
                "Schedule risk",
                self.project_access().can_read_schedule_risk(),
            )
            .clicked()
            {
                self.purchase_action(Action::Risk);
            }
            let costs = self.session.schedule().procurement.total_costs;
            let currency = &self.session.plan().resources.currency;
            for (label, amount) in [
                ("Scheduled", costs.scheduled),
                ("Committed", costs.committed),
                ("Actual", costs.actual),
            ] {
                ui.separator();
                ui.label(format!("{label} {}", grid::price_text(amount, currency)));
            }
            ui.separator();
            ui.label(format!(
                "Purchased {}    Received {}",
                costs.progress(false),
                costs.progress(true)
            ));
        });
        if self
            .workspace
            .as_ref()
            .is_some_and(|workspace| !workspace.supports_procurement())
        {
            ui.weak("This project server does not yet support saving procurement items.");
        }
        ui.add_space(5.0);
        let view = &mut self.procurement_view;
        let book = &self.session.plan().procurement;
        if view.selected.is_some_and(|id| book.index(id).is_none()) {
            view.selected = None;
        }
        let items = book.items();
        let summaries = &self.session.schedule().procurement.summaries;
        let count = |status| {
            items
                .iter()
                .filter(|item| !summaries.contains_key(&item.id) && item.details.status() == status)
                .count()
        };
        ui.horizontal_wrapped(|ui| {
            ui.strong("Bill of materials");
            ui.separator();
            ui.weak(format!(
                "{} missing order date    ·    {} ordered    ·    {} received",
                count(Status::ToOrder),
                count(Status::Ordered),
                count(Status::Received)
            ));
            ui.separator();
            if let Some(saved) = self.session.plan().baseline_at(self.baseline_slot) {
                ui.weak(format!(
                    "{} · Project {} · Procurement {}",
                    jacaplan_core::baseline_name(self.baseline_slot),
                    crate::resources::money(saved.usage.cost, &saved.currency),
                    grid::price_text(
                        saved
                            .procurement
                            .as_ref()
                            .map_or_else(Default::default, |budget| budget.total),
                        &saved.currency
                    )
                ));
            } else if items.is_empty() {
                ui.weak("Add an item, then indent its components to build an assembly.");
            } else {
                ui.weak("Type to edit a cell. Double-click an item for details.");
            }
        });
        ui.add_space(5.0);
        let event = view.table(ui, &self.session, editable, &mut layout, self.baseline_slot);
        self.handle_grid_event(event, layout, ui.ctx());
    }

    pub(super) fn show_procurement_dialog(&mut self, ctx: &Context) -> bool {
        let Some(mut dialog) = self.procurement_view.dialog.take() else {
            return false;
        };
        let mut cancel = false;
        let mut commit = None;
        let plan = self.session.plan();
        let modal = egui::Modal::new(Id::new("procurement-dialog")).show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width() - 80.0).clamp(320.0, 540.0));
            match &mut dialog {
                Dialog::Item(draft) => {
                    ui.heading(if draft.id.is_some() {
                        "Edit procurement item"
                    } else {
                        "New procurement item"
                    });
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical()
                        .id_salt("purchase-details")
                        .max_height((ctx.screen_rect().height() - 185.0).max(220.0))
                        .show(ui, |ui| draft.fields(ui, &self.session));
                    if let Some(message) = &self.procurement_view.error {
                        ui.colored_label(Palette::ui(ui).critical_text, message);
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        let label = if draft.id.is_some() {
                            "Save item"
                        } else {
                            "Add item"
                        };
                        if menu::primary(ui, label).clicked()
                            || ui.input_mut(|input| {
                                input.consume_key(Modifiers::COMMAND, Key::Enter)
                            })
                        {
                            match draft.edit(plan, self.procurement_view.selected) {
                                Ok(edit) => commit = Some(Command::Procurement(edit)),
                                Err(error) => self.procurement_view.error = Some(error),
                            }
                        }
                        cancel = menu::command(ui, "Cancel", true).clicked();
                        self.procurement_view.editor.status(
                            ui, draft.dirty(plan), true,
                            if draft.id.is_some() { "Saved to plan" } else { "New item" },
                        );
                    });
                }
                Dialog::ConfirmIndent { children, parent, remember } => {
                    let book = &plan.procurement;
                    let Some(row) = book.index(children[0]) else {
                        cancel = true;
                        return;
                    };
                    if !outline_rows(book,row,children,Outline::Indent).is_some_and(|roots|
                        roots.iter().map(|&i| book.items()[i].id).eq(children.iter().copied()))
                        || book.index(*parent) != row.checked_sub(1)
                        || book.is_summary(row - 1)
                    {
                        cancel = true;
                        return;
                    }
                    ui.heading("Create a parent item?");
                    let subject = if children.len() == 1 {
                        format!("“{}”",book.items()[row].details.name)
                    } else { format!("these {} items",children.len()) };
                    ui.label(format!("Indenting {subject} will make “{}” a parent item.", book.items()[row - 1].details.name));
                    ui.label("The parent’s lead time and purchase dates will be hidden. Its price and availability will be calculated from its components.");
                    ui.label("The original values return when you move all components out.");
                    ui.checkbox(remember, "Don’t show this again");
                    if let Some(message) = &self.procurement_view.error {
                        ui.colored_label(Palette::ui(ui).critical_text, message);
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        if menu::primary(ui, "Confirm indent").clicked() {
                            commit = Some(outline_command(children,Outline::Indent));
                        }
                        cancel = menu::command(ui, "Cancel", true).clicked();
                    });
                }
                Dialog::Remove(id) => {
                    let Some(row) = plan.procurement.index(*id) else {
                        cancel = true;
                        return;
                    };
                    let item = &plan.procurement.items()[row];
                    ui.heading("Delete procurement item?");
                    ui.label(format!(
                        "This removes “{}” and its task links. Any components move up one level.",
                        item.details.name
                    ));
                    ui.horizontal(|ui| {
                        if menu::command(ui, "Delete item", true).clicked() {
                            commit = Some(Command::Procurement(Edit::Remove(*id)));
                        }
                        cancel = menu::command(ui, "Cancel", true).clicked();
                    });
                }
            }
        });
        let closing = modal.should_close();
        if let Dialog::Item(draft) = &dialog {
            match self.procurement_view.editor.finish(ctx, closing) {
                menu::SaveChoice::Save => match draft.edit(plan, self.procurement_view.selected) {
                    Ok(edit) => commit = Some(Command::Procurement(edit)),
                    Err(error) => self.procurement_view.error = Some(error),
                },
                menu::SaveChoice::Discard => cancel = true,
                _ => {}
            }
        } else {
            cancel |= closing;
        }
        if cancel {
            self.procurement_view.error = None;
            return true;
        }
        if let Some(edit) = commit {
            let adding = matches!(edit, Command::Procurement(Edit::Add { .. }));
            let group = matches!(edit, Command::Batch(_));
            if self.command(edit) {
                let view = &mut self.procurement_view;
                if matches!(dialog, Dialog::ConfirmIndent { remember: true, .. }) {
                    view.skip_indent_warning = true;
                    if let Some(file) = &view.columns.file {
                        let path = file.with_file_name("procurement-skip-indent-warning.json");
                        let result = std::fs::create_dir_all(path.parent().unwrap())
                            .and_then(|_| std::fs::write(path, b"true"));
                        if let Err(error) = result {
                            self.status =
                                Some(format!("Could not save the indent preference. {error}"));
                        }
                    }
                }
                if adding {
                    view.selected = self
                        .session
                        .plan()
                        .procurement
                        .items()
                        .iter()
                        .map(|row| row.id)
                        .max();
                }
                view.reveal = !group;
                view.error = None;
                return true;
            }
            self.procurement_view.error = self.error.take().or_else(|| self.status.take());
        }
        self.procurement_view.dialog = Some(dialog);
        true
    }
}

pub(super) fn bom_label<'a>(numbers: impl Iterator<Item = &'a str>) -> String {
    let numbers = numbers.collect::<Vec<_>>();
    if numbers.is_empty() {
        String::new()
    } else {
        format!("BOM[{}]", numbers.join(", "))
    }
}

pub(super) fn task_summary(ui: &mut Ui, plan: &Plan, schedule: &Schedule, task: TaskId) {
    let required = plan.procurement.required_for(task);
    if required.is_empty() {
        return;
    }
    ui.strong("Required purchases");
    for item in plan
        .procurement
        .items()
        .iter()
        .filter(|item| required.contains(&item.id))
    {
        ui.label(format!(
            "{}  ·  {}  ·  {}",
            item.details.name,
            schedule.procurement.status(item).label(),
            available(plan, schedule, item)
        ));
    }
    let links = schedule
        .procurement
        .dependencies(task)
        .map(|d| {
            format!(
                "#{} {}",
                d.predecessor,
                d.link.display_with_units(plan.work_time_units)
            )
        })
        .collect::<Vec<_>>();
    if !links.is_empty() {
        ui.weak(format!(
            "Automatic procurement links  ·  {}",
            links.join(", ")
        ));
    }
}

fn available(plan: &Plan, schedule: &Schedule, item: &Item) -> String {
    let forecast = &schedule.procurement;
    let Some(at) = forecast.available.get(&item.id) else {
        return String::new();
    };
    let mut text = if at.time == chrono::NaiveTime::MIN {
        plan.localisation.date(at.date)
    } else {
        plan.localisation.date_time(at.datetime())
    };
    if forecast.estimated_availability.contains(&item.id) {
        text.push('?');
    }
    text
}

fn task_names(tasks: &HashMap<TaskId, &str>, ids: &BTreeSet<TaskId>) -> String {
    ids.iter()
        .map(|id| format!("#{id} {}", tasks[id]))
        .collect::<Vec<_>>()
        .join(", ")
}

impl ProcurementView {
    pub(super) fn reveal_task_links(&mut self) {
        if let Some(Dialog::Item(draft)) = &mut self.dialog {
            draft.reveal_links = true;
        }
    }

    pub(super) fn draft_lead_time(&self) -> Option<&str> {
        match &self.dialog {
            Some(Dialog::Item(draft)) => Some(&draft.lead),
            _ => None,
        }
    }

    pub(super) fn editing(&self) -> bool {
        self.dialog.is_some()
    }
}

impl Draft {
    fn new(plan: &Plan, item: Option<&Item>) -> Self {
        let details = item.map(|item| &item.details);
        Self {
            id: item.map(|item| item.id),
            name: details.map(|d| d.name.clone()).unwrap_or_default(),
            part_number: details.map(|d| d.part_number.clone()).unwrap_or_default(),
            supplier: details.map(|d| d.supplier.clone()).unwrap_or_default(),
            quantity: details.map_or(1, |d| d.quantity).to_string(),
            price: details.map_or_else(
                || "0.00".into(),
                |d| {
                    let mut value = crate::resource_cells::decimal_text(d.price_cents, 2);
                    if d.price_estimated {
                        value.push('?');
                    }
                    value
                },
            ),
            lead: details.map_or_else(
                || "0d".into(),
                |d| {
                    d.lead_time
                        .display_with_units(plan.work_time_units)
                        .to_string()
                },
            ),
            planned: details
                .and_then(|d| d.planned_date)
                .map(|date| plan.localisation.input_date(date))
                .unwrap_or_default(),
            ordered: details
                .and_then(|d| d.ordered_date)
                .map(|date| plan.localisation.input_date(date))
                .unwrap_or_default(),
            received: details
                .and_then(|d| d.received_date)
                .map(|date| plan.localisation.input_date(date))
                .unwrap_or_default(),
            predecessors: details.map(|d| d.predecessors.clone()).unwrap_or_default(),
            required_by: details.map(|d| d.required_by.clone()).unwrap_or_default(),
            search: String::new(),
            focus: true,
            reveal_links: false,
        }
    }

    fn dirty(&self, plan: &Plan) -> bool {
        let Ok(details) = self.details(plan) else {
            return true;
        };
        if let Some(id) = self.id {
            plan.procurement
                .index(id)
                .is_none_or(|i| plan.procurement.items()[i].details != details)
        } else {
            Self::new(plan, None).details(plan).as_ref() != Ok(&details)
        }
    }

    fn details(&self, plan: &Plan) -> Result<Details, String> {
        let parse = |text: &str| {
            let text = text.trim();
            if text.is_empty() {
                return Ok(None);
            }
            crate::locale::DateInput::project(plan)
                .date(text)
                .map(Some)
                .ok_or_else(|| format!("Enter a date using {}.", plan.localisation.date_hint()))
        };
        let ordered_date = parse(&self.ordered)?;
        let received_date = parse(&self.received)?;
        let (price_cents, price_estimated) =
            grid::parse_price(&self.price, &plan.resources.currency)?;
        Ok(Details {
            name: self.name.trim().into(),
            part_number: self.part_number.trim().into(),
            supplier: self.supplier.trim().into(),
            quantity: self
                .quantity
                .trim()
                .parse()
                .map_err(|_| "Enter a positive whole quantity.")?,
            price_cents,
            price_estimated,
            planned_date: parse(&self.planned)?,
            ordered_date,
            received_date,
            lead_time: TaskDuration::parse_task_entry(&self.lead, plan.work_time_units)
                .map_err(|_| "Enter a lead time such as 5d, 4h or 7ed?.")?,
            predecessors: self.predecessors.clone(),
            required_by: self.required_by.clone(),
        })
    }

    fn edit(&self, plan: &Plan, after: Option<ItemId>) -> Result<Edit, String> {
        let details = self.details(plan)?;
        Ok(match self.id {
            Some(id) => Edit::Update { id, details },
            None => Edit::Add { after, details },
        })
    }

    fn fields(&mut self, ui: &mut Ui, session: &Session) {
        let plan = session.plan();
        let summary = self
            .id
            .and_then(|id| plan.procurement.index(id))
            .filter(|&row| plan.procurement.is_summary(row))
            .map(|row| &plan.procurement.items()[row]);
        egui::Grid::new("purchase-fields")
            .num_columns(2)
            .spacing([14.0, 6.0])
            .show(ui, |ui| {
                for (label, text, hint) in [
                    ("Item name", &mut self.name, "Component or assembly"),
                    ("Part number", &mut self.part_number, "Optional"),
                    ("Supplier", &mut self.supplier, "Optional"),
                    ("Quantity", &mut self.quantity, "1"),
                ] {
                    let caption = ui.label(label);
                    let input = ui
                        .add(
                            egui::TextEdit::singleline(text)
                                .desired_width(305.0)
                                .hint_text(hint),
                        )
                        .labelled_by(caption.id);
                    if std::mem::take(&mut self.focus) {
                        input.request_focus();
                    }
                    ui.end_row();
                }
                let forecast = &session.schedule().procurement;
                if let Some(parent) = summary {
                    ui.label("Price");
                    ui.strong(grid::price_text(
                        forecast.price(parent),
                        &plan.resources.currency,
                    ));
                    ui.end_row();
                    ui.label("Available");
                    ui.strong(available(plan, session.schedule(), parent));
                    ui.end_row();
                    return;
                }
                for (label, text, hint) in [
                    ("Price", &mut self.price, plan.resources.currency.as_str()),
                    ("Estimated Lead Time", &mut self.lead, "5d, 4h or 7ed?"),
                    (
                        "Planned procurement date",
                        &mut self.planned,
                        plan.localisation.date_hint(),
                    ),
                    (
                        "Ordered date",
                        &mut self.ordered,
                        plan.localisation.date_hint(),
                    ),
                    (
                        "Received date",
                        &mut self.received,
                        plan.localisation.date_hint(),
                    ),
                ] {
                    let caption = ui.label(label);
                    let mut edit = egui::TextEdit::singleline(text)
                        .desired_width(305.0)
                        .hint_text(hint)
                        .show(ui);
                    if label == "Estimated Lead Time"
                        && text == "0d"
                        && edit.response.gained_focus()
                    {
                        crate::table::EditFocus::SelectAll.place(&mut edit, text, ui.ctx());
                    }
                    edit.response.labelled_by(caption.id);
                    ui.end_row();
                }
            });
        ui.add_space(4.0);
        if summary.is_some() {
            ui.weak("Price and availability come from the components. Task links apply to the whole assembly.");
        } else {
            ui.weak("Mark estimates with ? after the price or lead time (1000? or 5d?). The order date replaces the planned date. Receipt confirms availability.");
        }
        ui.separator();
        ui.horizontal(|ui| {
            let heading = ui.strong("Task links");
            if std::mem::take(&mut self.reveal_links) {
                heading.scroll_to_me(Some(egui::Align::TOP));
            }
            ui.weak(format!(
                "{} predecessors    ·    {} require this item",
                self.predecessors.len(),
                self.required_by.len()
            ));
        });
        if plan.tasks.is_empty() {
            ui.weak("Add tasks in Gantt to link them here.");
            return;
        }
        ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .hint_text("Find a task by name or ID")
                .desired_width(f32::INFINITY),
        );
        let query = self.search.trim().to_lowercase();
        let matches: Vec<_> = plan
            .tasks
            .iter()
            .enumerate()
            .filter(|(_, task)| {
                query.is_empty()
                    || task.name.to_lowercase().contains(&query)
                    || task.id.to_string().contains(query.trim_start_matches('#'))
            })
            .collect();
        let columns = [
            ("Task", (ui.available_width() - 220.0).max(160.0)),
            ("Predecessor", 104.0),
            ("Requires item", 108.0),
        ];
        table::show(
            ui,
            "purchase-tasks",
            &columns,
            &matches,
            |(_, task)| task.id,
            155.0,
            |row, &(index, task)| {
                let suffix = if session.schedule().rows[index].scheduled {
                    ""
                } else {
                    " (unscheduled)"
                };
                row.indented_text(
                    format!("#{} {}{suffix}", task.id, task.name),
                    task.depth as f32 * 10.0,
                );
                let pred = self.predecessors.contains(&task.id);
                let requires = self.required_by.contains(&task.id);
                for (label, set, disabled) in [
                    ("Predecessor", &mut self.predecessors, requires),
                    ("Requires item", &mut self.required_by, pred),
                ] {
                    let mut checked = set.contains(&task.id);
                    row.widget_value(checked.to_string(), |ui, _| {
                        ui.add_space(32.0);
                        let response =
                            ui.add_enabled(!disabled, egui::Checkbox::without_text(&mut checked));
                        ui.ctx().accesskit_node_builder(response.id, |node| {
                            node.set_label(format!("{label} · #{} {}", task.id, task.name))
                        });
                        if response.changed() {
                            toggle(set, task.id, checked);
                        }
                    });
                }
            },
        );
        ui.weak("Required tasks wait for this item and its components. Manual dates stay fixed.");
    }
}

fn toggle<K: Ord>(set: &mut BTreeSet<K>, key: K, checked: bool) {
    if checked {
        set.insert(key);
    } else {
        set.remove(&key);
    }
}

pub(super) fn required_items(
    ui: &mut Ui,
    session: &Session,
    task: TaskId,
    selected: &mut BTreeSet<ItemId>,
) -> bool {
    let plan = session.plan();
    let items = plan.procurement.items();
    let names = items
        .iter()
        .filter(|item| selected.contains(&item.id))
        .map(|item| item.details.name.as_str())
        .collect::<Vec<_>>();
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label("Required items");
        menu::combo(("required-items", task))
            .accessible_name("Required procurement items")
            .selected_text(if names.is_empty() {
                "Select items…".into()
            } else {
                names.join(", ")
            })
            .width((ui.available_width() - 8.0).clamp(155.0, 344.0))
            .height(240.0)
            .truncate()
            .show_ui(ui, |ui| {
                for item in items {
                    let d = &item.details;
                    let mut checked = selected.contains(&item.id);
                    let label = format!(
                        "{}  ·  {}  ·  {}",
                        if d.part_number.is_empty() {
                            d.name.clone()
                        } else {
                            format!("{} ({})", d.name, d.part_number)
                        },
                        if session
                            .schedule()
                            .procurement
                            .summaries
                            .contains_key(&item.id)
                        {
                            session
                                .schedule()
                                .procurement
                                .status(item)
                                .label()
                                .to_owned()
                        } else {
                            d.lead_time
                                .display_with_units(plan.work_time_units)
                                .to_string()
                        },
                        available(plan, session.schedule(), item)
                    );
                    ui.push_id(item.id, |ui| {
                        ui.horizontal(|ui| {
                            ui.add_space(item.depth as f32 * 12.0);
                            if ui
                                .add_enabled(
                                    !d.predecessors.contains(&task),
                                    egui::Checkbox::new(&mut checked, label),
                                )
                                .on_disabled_hover_text(
                                    "This task is already a predecessor of the item.",
                                )
                                .changed()
                            {
                                toggle(selected, item.id, checked);
                                changed = true;
                            }
                        });
                    });
                }
            });
    });
    changed
}
