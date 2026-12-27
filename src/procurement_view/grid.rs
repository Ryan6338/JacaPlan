use super::*;
use crate::{
    resource_cells,
    table::{EditFocus, bold, shade_calculated},
    table_keys::{self, GridPaste},
};
use jacaplan_core::schedule_risk::{ClassRanges, Edit as RiskEdit};
use jacaplan_core::{MAX_MONEY, procurement::Book};

const TABLE: &str = "procurement";

#[derive(Clone, Copy, PartialEq)]
enum Line {
    Total,
    Item(usize),
    Entry,
}

impl Line {
    fn index(self) -> Option<usize> {
        match self {
            Self::Item(i) => Some(i),
            Self::Total | Self::Entry => None,
        }
    }
}

#[derive(
    Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, serde::Deserialize, serde::Serialize,
)]
#[serde(rename_all = "snake_case")]
pub(super) enum Column {
    Bom,
    Name,
    Qty,
    Price,
    Total,
    Ordered,
    Lead,
    ActualLead,
    Available,
    Predecessors,
    Required,
    Part,
    Supplier,
    Received,
    Planned,
    Scheduled,
    Committed,
    Actual,
    PurchasedPercent,
    ReceivedPercent,
    Baseline,
    Variance,
    RiskClass,
    PriceRiskClass,
    P50,
    P80,
    P90,
}

impl Column {
    const ALL: [Self; 27] = [
        Self::Bom,
        Self::Name,
        Self::Qty,
        Self::Price,
        Self::Total,
        Self::Ordered,
        Self::Received,
        Self::Lead,
        Self::ActualLead,
        Self::Available,
        Self::Predecessors,
        Self::Required,
        Self::Part,
        Self::Supplier,
        Self::Planned,
        Self::Scheduled,
        Self::Committed,
        Self::Actual,
        Self::PurchasedPercent,
        Self::ReceivedPercent,
        Self::Baseline,
        Self::Variance,
        Self::RiskClass,
        Self::PriceRiskClass,
        Self::P50,
        Self::P80,
        Self::P90,
    ];

    fn header(self) -> (&'static str, f32) {
        match self {
            Self::Bom => ("BOM", 75.0),
            Self::Name => ("Item", 225.0),
            Self::Qty => ("Qty", 58.0),
            Self::Price => ("Price", 110.0),
            Self::Total => ("Total", 113.0),
            Self::Ordered => ("Ordered date", 130.0),
            Self::Lead => ("Estimated Lead Time", 158.0),
            Self::ActualLead => ("Actual Lead Time", 137.0),
            Self::Available => ("Available", 158.0),
            Self::Predecessors => ("Predecessors", 160.0),
            Self::Required => ("Required by", 155.0),
            Self::Part => ("Part number", 118.0),
            Self::Supplier => ("Supplier", 125.0),
            Self::Received => ("Received date", 134.0),
            Self::Planned => ("Planned procurement date", 193.0),
            Self::Scheduled => ("Scheduled cost", 138.0),
            Self::Committed => ("Committed cost", 138.0),
            Self::Actual => ("Actual cost", 130.0),
            Self::PurchasedPercent => ("Purchased %", 110.0),
            Self::ReceivedPercent => ("Received %", 105.0),
            Self::Baseline => ("Baseline cost", 134.0),
            Self::Variance => ("Cost variance", 138.0),
            Self::RiskClass => ("Lead time risk class", 196.0),
            Self::PriceRiskClass => ("Price risk class", 196.0),
            Self::P50 => ("Available P50", 155.0),
            Self::P80 => ("Available P80", 155.0),
            Self::P90 => ("Available P90", 155.0),
        }
    }

    fn risk_input(self) -> bool {
        matches!(self, Self::RiskClass | Self::PriceRiskClass)
    }

    fn class_text(self, plan: &Plan, id: ItemId) -> String {
        let risk = &plan.schedule_risk;
        let class = match self {
            Self::RiskClass => risk.purchases.get(&id).map(|profile| profile.class),
            Self::PriceRiskClass => risk.prices.get(&id).copied(),
            _ => None,
        };
        class.map_or_else(|| "None".to_owned(), |class| risk.ranges.label(class))
    }

    fn risk_command(self, plan: &Plan, item: ItemId, value: &str) -> Result<Command, String> {
        let value = value.trim();
        let class = if value.is_empty() || value.eq_ignore_ascii_case("None") {
            None
        } else {
            Some(
                plan.schedule_risk
                    .ranges
                    .parse_class(value)
                    .ok_or("Choose Low, Medium, High, Very high or None.")?,
            )
        };
        let edit = match self {
            Self::PriceRiskClass => RiskEdit::PriceClass { item, class },
            Self::RiskClass => {
                let profile = class.map(|class| {
                    let mut profile = plan
                        .schedule_risk
                        .purchases
                        .get(&item)
                        .copied()
                        .unwrap_or_default();
                    profile.class = class;
                    profile
                });
                RiskEdit::Purchase { item, profile }
            }
            _ => unreachable!(),
        };
        Ok(Command::ScheduleRisk(edit))
    }

    fn calculated(self) -> bool {
        matches!(
            self,
            Self::Bom
                | Self::Total
                | Self::ActualLead
                | Self::Available
                | Self::Scheduled
                | Self::Committed
                | Self::Actual
                | Self::PurchasedPercent
                | Self::ReceivedPercent
                | Self::Baseline
                | Self::Variance
                | Self::P50
                | Self::P80
                | Self::P90
        )
    }

    fn cost_text(self, session: &Session, id: Option<ItemId>, slot: u8) -> String {
        let plan = session.plan();
        let forecast = &session.schedule().procurement;
        let currency = &plan.resources.currency;
        let costs = id.map_or(forecast.total_costs, |id| forecast.costs[&id]);
        match self {
            Self::Scheduled => price_text(costs.scheduled, currency),
            Self::Committed => price_text(costs.committed, currency),
            Self::Actual => price_text(costs.actual, currency),
            Self::PurchasedPercent => costs.progress(false),
            Self::ReceivedPercent => costs.progress(true),
            Self::Baseline | Self::Variance => {
                let Some(saved) = plan.baseline_at(slot) else {
                    return String::new();
                };
                let price = saved
                    .procurement
                    .as_ref()
                    .map_or_else(Default::default, |budget| {
                        id.map_or(budget.total, |id| {
                            budget.lines.get(&id).copied().unwrap_or_default()
                        })
                    });
                if self == Self::Baseline {
                    return price_text(price, &saved.currency);
                }
                if &saved.currency != currency {
                    return "—".into();
                }
                let current = costs.forecast();
                let sign = if current.cents < price.cents { "-" } else { "" };
                let amount = jacaplan_core::procurement::Price {
                    cents: current.cents.abs_diff(price.cents),
                    estimated: current.estimated || price.estimated,
                };
                format!("{sign}{}", price_text(amount, currency))
            }
            _ => String::new(),
        }
    }

    fn editable(self, item: Option<&Item>, summary: bool) -> bool {
        let Some(item) = item else {
            return self == Self::Name;
        };
        match self {
            _ if self.calculated() => false,
            Self::RiskClass | Self::PriceRiskClass => {
                !summary && item.details.received_date.is_none()
            }
            Self::Planned | Self::Ordered | Self::Received | Self::Lead | Self::Price => !summary,
            _ => true,
        }
    }

    fn display(
        self,
        session: &Session,
        tasks: &HashMap<TaskId, &str>,
        item: &Item,
        number: &str,
        slot: u8,
        risk: Option<&jacaplan_core::schedule_risk::SavedRun>,
    ) -> String {
        let plan = session.plan();
        let forecast = &session.schedule().procurement;
        let d = &item.details;
        match self {
            Self::Bom => number.to_owned(),
            Self::Name => d.name.clone(),
            Self::Qty => d.quantity.to_string(),
            Self::Price => price_text(forecast.price(item), &plan.resources.currency),
            Self::Total => price_text(forecast.total(item), &plan.resources.currency),
            Self::Lead | Self::ActualLead if forecast.summaries.contains_key(&item.id) => {
                String::new()
            }
            Self::ActualLead => match d.actual_lead_days() {
                None => String::new(),
                Some(1) => "1 day".into(),
                Some(days) => format!("{days} days"),
            },
            Self::Lead => d
                .lead_time
                .display_with_units(plan.work_time_units)
                .to_string(),
            Self::Available => available(plan, session.schedule(), item),
            Self::RiskClass | Self::PriceRiskClass => {
                if self.editable(Some(item), forecast.summaries.contains_key(&item.id)) {
                    self.class_text(plan, item.id)
                } else {
                    String::new()
                }
            }
            Self::P50 | Self::P80 | Self::P90 => {
                let Some(values) = risk.and_then(|run| run.simulation.purchases.get(&item.id))
                else {
                    return String::new();
                };
                plan.localisation.date_time(match self {
                    Self::P50 => values.percentiles.p50,
                    Self::P80 => values.percentiles.p80,
                    _ => values.percentiles.p90,
                })
            }
            Self::Predecessors => task_names(tasks, &d.predecessors),
            Self::Required => task_names(tasks, &d.required_by),
            Self::Part => d.part_number.clone(),
            Self::Supplier => d.supplier.clone(),
            Self::Planned | Self::Ordered | Self::Received => {
                if forecast.summaries.contains_key(&item.id) {
                    return String::new();
                }
                let date = match self {
                    Self::Planned => d.planned_date,
                    Self::Ordered => d.ordered_date,
                    _ => d.received_date,
                };
                date.map(|date| plan.localisation.date(date))
                    .unwrap_or_default()
            }
            _ => self.cost_text(session, Some(item.id), slot),
        }
    }

    fn input(self, d: &Draft) -> String {
        let ids = |tasks: &BTreeSet<TaskId>| {
            tasks
                .iter()
                .map(TaskId::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        };
        match self {
            Self::Name => d.name.clone(),
            Self::Qty => d.quantity.clone(),
            Self::Price => d.price.clone(),
            Self::Planned => d.planned.clone(),
            Self::Ordered => d.ordered.clone(),
            Self::Lead => d.lead.clone(),
            Self::Predecessors => ids(&d.predecessors),
            Self::Required => ids(&d.required_by),
            Self::Part => d.part_number.clone(),
            Self::Supplier => d.supplier.clone(),
            Self::Received => d.received.clone(),
            _ => String::new(),
        }
    }

    fn update(self, draft: &mut Draft, text: &str) -> Result<(), String> {
        let text = text.trim();
        let ids = || {
            text.split(|ch: char| ch == ',' || ch == ';' || ch.is_whitespace())
                .filter(|part| !part.is_empty())
                .map(|part| {
                    part.trim_start_matches('#')
                        .parse()
                        .map(TaskId)
                        .map_err(|_| "Enter task IDs separated by commas.".to_owned())
                })
                .collect::<Result<BTreeSet<_>, _>>()
        };
        match self {
            Self::Name => draft.name = text.into(),
            Self::Qty => draft.quantity = text.into(),
            Self::Price => draft.price = text.into(),
            Self::Planned => draft.planned = text.into(),
            Self::Ordered => draft.ordered = text.into(),
            Self::Lead => draft.lead = text.into(),
            Self::Predecessors => draft.predecessors = ids()?,
            Self::Required => draft.required_by = ids()?,
            Self::Part => draft.part_number = text.into(),
            Self::Supplier => draft.supplier = text.into(),
            Self::Received => draft.received = text.into(),
            _ => return Err("This column is calculated.".into()),
        }
        Ok(())
    }
}

pub(super) fn price_text(price: jacaplan_core::procurement::Price, currency: &str) -> String {
    let mut text = crate::resources::money(price.cents, currency);
    if price.estimated {
        text.push('?');
    }
    text
}

pub(crate) fn parse_price(input: &str, currency: &str) -> Result<(u64, bool), String> {
    let value = input.trim();
    let value = value.strip_prefix(currency).unwrap_or(value).trim();
    if value.is_empty() {
        return Ok((0, false));
    }
    let amount = value.strip_suffix('?');
    let cents = resource_cells::number(amount.unwrap_or(value).trim_end(), 2, MAX_MONEY).map_err(
        |error| format!("{error} Use a trailing question mark for estimates, as in 1000?"),
    )?;
    Ok((cents, amount.is_some()))
}

#[derive(Clone, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(from = "StoredColumns")]
pub(super) struct ColumnSet {
    hidden: BTreeSet<Column>,
    order: Vec<Column>,
}

// Accept existing local visibility preferences, including [] for Show all.
#[derive(serde::Deserialize)]
#[serde(untagged)]
enum StoredColumns {
    Ordered {
        hidden: BTreeSet<Column>,
        order: Vec<Column>,
    },
    Visibility(BTreeSet<Column>),
}

impl From<StoredColumns> for ColumnSet {
    fn from(value: StoredColumns) -> Self {
        let (mut hidden, order) = match value {
            StoredColumns::Ordered { hidden, order } => (hidden, order),
            StoredColumns::Visibility(hidden) => (hidden, Vec::new()),
        };
        hidden.remove(&Column::Name);
        let mut order = order;
        let mut seen = BTreeSet::new();
        order.retain(|&field| seen.insert(field));
        Self { hidden, order }
    }
}

impl ColumnSet {
    fn preset(fields: &[Column]) -> Self {
        Self {
            hidden: hidden_for(fields),
            order: Vec::new(),
        }
    }

    fn visible(&self) -> Vec<Column> {
        if self.order.is_empty() {
            return columns(&self.hidden);
        }
        let mut fields: Vec<_> = Column::ALL
            .into_iter()
            .filter(|field| !self.hidden.contains(field))
            .collect();
        fields.sort_by_cached_key(|field| {
            self.order
                .iter()
                .position(|f| f == field)
                .unwrap_or(usize::MAX)
        });
        fields
    }

    fn move_column(&mut self, change: table::columns::Move) {
        let mut fields = self.visible();
        change.apply(&mut fields);
        let mut reordered = fields.into_iter();
        if self.order.is_empty() {
            self.order = reordered.collect();
        } else {
            for field in &mut self.order {
                if !self.hidden.contains(field) {
                    *field = reordered.next().unwrap();
                }
            }
            self.order.extend(reordered);
        }
    }
}

fn columns(hidden: &BTreeSet<Column>) -> Vec<Column> {
    // Keep the standard paste order. In date-focused presets put planning first.
    for (_, preset) in defaults() {
        if preset.len() + hidden.len() == Column::ALL.len()
            && preset.iter().all(|field| !hidden.contains(field))
        {
            return preset.to_vec();
        }
    }
    Column::ALL
        .into_iter()
        .filter(|field| !hidden.contains(field))
        .collect()
}

const ENTRY_COLUMNS: &[Column] = &[
    Column::Bom,
    Column::Name,
    Column::Qty,
    Column::Price,
    Column::PriceRiskClass,
    Column::Planned,
    Column::Lead,
    Column::RiskClass,
    Column::Predecessors,
    Column::Required,
    Column::Part,
    Column::Supplier,
];

fn hidden_for(fields: &[Column]) -> BTreeSet<Column> {
    Column::ALL
        .into_iter()
        .filter(|field| !fields.contains(field))
        .collect()
}

pub(super) struct ColumnSettings {
    pub(super) layout: ColumnSet,
    pub(super) presets: Presets,
    pub(super) file: Option<std::path::PathBuf>,
}

impl Default for ColumnSettings {
    fn default() -> Self {
        Self {
            layout: ColumnSet::preset(ENTRY_COLUMNS),
            presets: Presets::default(),
            file: None,
        }
    }
}

#[derive(Default)]
pub(super) struct Presets {
    saved: std::collections::BTreeMap<String, ColumnSet>,
    name: String,
    dirty: bool,
}

fn defaults() -> [(&'static str, &'static [Column]); 7] {
    use Column::*;
    [
        ("Entry", ENTRY_COLUMNS),
        (
            "Scheduling",
            &[
                Bom,
                Name,
                Planned,
                Ordered,
                Received,
                Lead,
                ActualLead,
                Available,
                Predecessors,
                Required,
            ],
        ),
        (
            "Purchasing",
            &[
                Bom,
                Name,
                Part,
                Supplier,
                Qty,
                Price,
                PriceRiskClass,
                Total,
                Planned,
                Ordered,
                Received,
                Available,
            ],
        ),
        (
            "Cost tracking",
            &[
                Bom,
                Name,
                Total,
                Scheduled,
                Committed,
                Actual,
                PurchasedPercent,
                ReceivedPercent,
                Baseline,
                Variance,
            ],
        ),
        (
            "Parts list",
            &[Bom, Name, Part, Supplier, Qty, Price, Total],
        ),
        (
            "Lead time risk",
            &[Bom, Name, Lead, RiskClass, Available, P50, P80, P90],
        ),
        (
            "Risk inputs",
            &[
                Bom,
                Name,
                RiskClass,
                PriceRiskClass,
                Lead,
                Price,
                Total,
                Available,
            ],
        ),
    ]
}

pub(super) fn columns_menu(ui: &mut Ui, layout: &mut ColumnSet, presets: &mut Presets) {
    menu::submenu(ui, "Presaved", |ui| {
        ui.set_min_width(198.0);
        for (label, fields) in defaults() {
            if menu::item(ui, label).clicked() {
                *layout = ColumnSet::preset(fields);
                ui.close();
            }
        }
        menu::divider(ui);
        let mut remove = None;
        egui::ScrollArea::vertical()
            .id_salt("saved-column-presets")
            .max_height(180.0)
            .show(ui, |ui| {
                for (name, fields) in &presets.saved {
                    ui.horizontal(|ui| {
                        if ui
                            .small_button("×")
                            .on_hover_text("Delete saved preset")
                            .clicked()
                        {
                            remove = Some(name.clone());
                        }
                        if menu::item(ui, name).clicked() {
                            layout.clone_from(fields);
                            ui.close();
                        }
                    });
                }
            });
        if let Some(name) = remove {
            presets.saved.remove(&name);
            presets.dirty = true;
        }
        ui.add(
            egui::TextEdit::singleline(&mut presets.name)
                .hint_text("Preset name")
                .char_limit(36)
                .desired_width(198.0),
        );
        let name = presets.name.trim();
        let label = if presets.saved.contains_key(name) {
            "Replace saved preset"
        } else {
            "Save current columns"
        };
        let valid = !name.is_empty()
            && !defaults()
                .iter()
                .any(|(other, _)| other.eq_ignore_ascii_case(name));
        if menu::item_with(ui, label, valid, None, false).clicked() {
            presets.saved.insert(name.into(), layout.clone());
            presets.name.clear();
            presets.dirty = true;
            ui.close();
        }
    });
    if menu::item(ui, "Show all columns").clicked() {
        *layout = ColumnSet::preset(&Column::ALL);
    }
    if !layout.order.is_empty() && menu::item(ui, "Reset column order").clicked() {
        layout.order.clear();
        ui.close();
    }
    menu::divider(ui);
    egui::ScrollArea::vertical()
        .id_salt("purchase-columns")
        .max_height(368.0)
        .show(ui, |ui| {
            for field in Column::ALL {
                if field != Column::Name {
                    let mut visible = !layout.hidden.contains(&field);
                    if menu::check(ui, &mut visible, field.header().0).changed() {
                        if layout.order.is_empty() {
                            layout.order = layout.visible();
                        }
                        toggle(&mut layout.hidden, field, !visible);
                    }
                }
            }
        });
}

#[derive(Clone, Copy)]
pub(super) enum Insertion {
    Before(ItemId),
    Below(Option<ItemId>),
    Component(ItemId),
}

pub(super) struct Inline {
    id: Option<ItemId>,
    insert: Insertion,
    column: Column,
    text: String,
    original: String,
    focus: Option<EditFocus>,
}

fn editor_id(id: Option<ItemId>, column: Column) -> Id {
    Id::new(("purchase-edit", id, column))
}

impl Inline {
    fn edit(&self, plan: &Plan) -> Result<Option<Command>, String> {
        if self.original == self.text || self.id.is_none() && self.text.trim().is_empty() {
            return Ok(None);
        }
        let item = self
            .id
            .map(|id| {
                plan.procurement
                    .index(id)
                    .map(|row| &plan.procurement.items()[row])
                    .ok_or("The item has been removed.")
            })
            .transpose()?;
        if self.column.risk_input() {
            return self
                .column
                .risk_command(plan, item.ok_or("Select an item first.")?.id, &self.text)
                .map(Some);
        }
        let mut draft = Draft::new(plan, item);
        self.column.update(&mut draft, &self.text)?;
        let edit = match self.insert {
            Insertion::Below(after) => draft.edit(plan, after)?,
            Insertion::Before(anchor) => {
                let Edit::Add { details, .. } = draft.edit(plan, None)? else {
                    unreachable!()
                };
                Edit::InsertBefore { anchor, details }
            }
            Insertion::Component(parent) => {
                let Edit::Add { details, .. } = draft.edit(plan, None)? else {
                    unreachable!()
                };
                Edit::AddComponent { parent, details }
            }
        };
        Ok(Some(Command::Procurement(edit)))
    }

    fn show(&mut self, ui: &mut Ui, rect: egui::Rect, ranges: &ClassRanges, event: &mut Event) {
        let id = editor_id(self.id, self.column);
        let focus = self.focus.take();
        let step = table_keys::read_step(ui.ctx());
        let font = egui::TextStyle::Body.resolve(ui.style());
        if self.column.risk_input() {
            let choices = crate::gantt_fields::risk_choices(ranges);
            let result = table::dropdown::edit(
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
            );
            if focus.is_some() {
                result.response.scroll_to_me(None);
            }
            if step.is_some() {
                table::dropdown::complete(&mut self.text, &choices);
            }
            event.step = step;
            event.commit = result.picked
                || step.is_some()
                || (!result.keep_editing && result.response.lost_focus());
            return;
        }
        let response = {
            let hint = match self.column {
                Column::Predecessors | Column::Required => "Task IDs, e.g. 2, 5",
                Column::Lead => "5d or 5d? for an estimate",
                Column::Planned | Column::Ordered | Column::Received => {
                    crate::locale::get().date_hint()
                }
                Column::Name if self.id.is_none() => "Item name",
                _ => "",
            };
            let size = egui::vec2(ui.available_width().max(2.0), rect.height());
            let mut output =
                table::cell_editor(ui, &mut self.text, id, size, font, egui::Margin::ZERO, hint);
            if let Some(focus) = focus {
                output.response.request_focus();
                focus.place(&mut output, &self.text, ui.ctx());
            }
            output.response
        };
        if focus.is_some() {
            response.scroll_to_me(None);
        }
        event.step = step;
        event.commit = step.is_some() || response.lost_focus();
    }
}

#[derive(Default)]
pub(super) struct Event {
    commit: bool,
    step: Option<(i32, i32)>,
    request: Option<Request>,
}

enum Request {
    Action(Option<ItemId>, Action),
    Begin(Option<ItemId>, Column, EditFocus),
    Select(Option<ItemId>, Column),
    Move(table::reorder::Drop<ItemId>),
    Paste(Result<GridPaste, String>),
}

impl ProcurementView {
    pub(crate) fn entry_editor_id(&self) -> Id {
        editor_id(None, Column::Name)
    }

    pub(crate) fn load_columns(&mut self, file: std::path::PathBuf) {
        self.skip_indent_warning =
            std::fs::read(file.with_file_name("procurement-skip-indent-warning.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or(false);
        // An empty saved set means "Show all columns", a valid choice.
        self.columns.layout = std::fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_else(|| ColumnSet::preset(ENTRY_COLUMNS));
        self.columns.presets.saved = std::fs::read(file.with_file_name("procurement-presets.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        self.columns.file = Some(file);
    }

    fn save_columns(&self) -> std::io::Result<()> {
        let Some(path) = &self.columns.file else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if self.columns.presets.dirty {
            let data = serde_json::to_vec_pretty(&self.columns.presets.saved)
                .map_err(std::io::Error::other)?;
            jacaplan_formats::atomic::private(
                &path.with_file_name("procurement-presets.json"),
                &data,
            )?;
        }
        let bytes =
            serde_json::to_vec_pretty(&self.columns.layout).map_err(std::io::Error::other)?;
        jacaplan_formats::atomic::private(path, &bytes)
    }

    pub(crate) fn reset_document(&mut self) {
        *self = Self {
            skip_indent_warning: self.skip_indent_warning,
            columns: std::mem::take(&mut self.columns),
            ..Self::default()
        };
    }

    pub(crate) fn inline_active(&self) -> bool {
        self.inline.is_some()
    }

    pub(crate) fn dirty(&self) -> bool {
        self.inline
            .as_ref()
            .is_some_and(|edit| edit.text != edit.original)
    }

    pub(crate) fn cancel_inline(&mut self, ctx: &Context) {
        if let Some(cell) = self.inline.take() {
            ctx.memory_mut(|m| m.surrender_focus(editor_id(cell.id, cell.column)));
            egui::Popup::close_all(ctx);
            if cell.id.is_none() {
                self.selected = match cell.insert {
                    Insertion::Before(id) | Insertion::Component(id) => Some(id),
                    Insertion::Below(id) => id,
                };
            }
            self.reveal = true;
        }
    }

    pub(super) fn insert(&mut self, position: Insertion, typed: Option<String>) {
        if let Insertion::Component(id) = position {
            self.collapsed.remove(&id);
        }
        self.inline = Some(Inline {
            id: None,
            insert: position,
            column: Column::Name,
            text: typed.unwrap_or_default(),
            original: String::new(),
            focus: Some(EditFocus::End),
        });
        self.selected = None;
        self.cursor = Some(Column::Name);
        self.reveal = true;
    }

    pub(super) fn edit_selected(&mut self, plan: &Plan, typed: Option<String>) {
        let Some(id) = self.selected else {
            self.insert(Insertion::Below(None), typed);
            return;
        };
        let Some(row) = plan.procurement.index(id) else {
            return;
        };
        let item = &plan.procurement.items()[row];
        let column = self.cursor.unwrap_or(Column::Name);
        if (column.risk_input() && !self.risk_editable)
            || !column.editable(Some(item), plan.procurement.is_summary(row))
        {
            return;
        }
        let original = if column.risk_input() {
            column.class_text(plan, id)
        } else {
            column.input(&Draft::new(plan, Some(item)))
        };
        let focus = if typed.is_some() {
            EditFocus::End
        } else {
            EditFocus::SelectAll
        };
        self.inline = Some(Inline {
            id: Some(id),
            insert: Insertion::Below(None),
            column,
            text: typed.unwrap_or_else(|| original.clone()),
            original,
            focus: Some(focus),
        });
        self.reveal = true;
    }

    fn step(&mut self, book: &Book, step: (i32, i32)) {
        let fields = self.columns.layout.visible();
        let col = fields
            .iter()
            .position(|field| Some(*field) == self.cursor)
            .unwrap_or(0);
        let rows = self.visible(book);
        let row = self
            .selected
            .and_then(|id| rows.iter().position(|&i| book.items()[i].id == id))
            .unwrap_or(rows.len());
        let row = row.saturating_add_signed(step.0 as isize).min(rows.len());
        self.selected = rows.get(row).map(|&i| book.items()[i].id);
        self.cursor = Some(if self.selected.is_none() {
            Column::Name
        } else {
            let index = rows[row];
            let item = &book.items()[index];
            let mut next = col;
            if step.1 != 0 {
                let mut candidate = col;
                while let Some(i) = candidate
                    .checked_add_signed(step.1 as isize)
                    .filter(|&i| i < fields.len())
                {
                    if fields[i].editable(Some(item), book.is_summary(index)) {
                        next = i;
                        break;
                    }
                    candidate = i;
                }
            }
            fields[next]
        });
        self.reveal = true;
    }

    fn visible(&self, book: &Book) -> Vec<usize> {
        let mut rows = Vec::new();
        let mut row = 0;
        while row < book.items().len() {
            let item = &book.items()[row];
            rows.push(row);
            row = if self.collapsed.contains(&item.id) {
                book.end(row)
            } else {
                row + 1
            };
        }
        rows
    }
}

fn row_menu(
    response: &egui::Response,
    book: &Book,
    row: Option<usize>,
    selected: &[ItemId],
    writable: bool,
    field: Column,
    event: &mut Event,
) {
    let id = row.map(|i| book.items()[i].id);
    menu::context(response, |ui| {
        let mut action = |ui: &mut Ui, label, enabled, command| {
            if menu::item_with(ui, label, enabled, None, false).clicked() {
                event.request = Some(Request::Action(id, command));
                ui.close();
            }
        };
        if let Some(index) = row {
            let item = &book.items()[index];
            action(ui, "Item information…", true, Action::Edit);
            action(
                ui,
                "Lead time uncertainty…",
                !book.is_summary(index),
                Action::Risk,
            );
            menu::divider(ui);
            action(
                ui,
                "Add item below",
                true,
                Action::Insert(Insertion::Below(id)),
            );
            action(
                ui,
                "Add component",
                item.depth < jacaplan_core::MAX_DEPTH,
                Action::Insert(Insertion::Component(item.id)),
            );
            menu::divider(ui);
            for (label, _, direction) in MOVES {
                action(
                    ui,
                    label,
                    outline_rows(book, index, selected, direction).is_some(),
                    Action::Outline(direction),
                );
            }
            menu::divider(ui);
            action(ui, "Delete item…", true, Action::Remove);
            if writable && menu::item(ui, "Edit cell").clicked() {
                event.request = Some(Request::Begin(id, field, EditFocus::SelectAll));
                ui.close();
            }
        } else {
            action(ui, "Add item", true, Action::Insert(Insertion::Below(None)));
            action(ui, "Add item with details…", true, Action::Add);
        }
    });
}

impl ProcurementView {
    pub(super) fn table(
        &mut self,
        ui: &mut Ui,
        session: &Session,
        editable: bool,
        layout: &mut ColumnSet,
        slot: u8,
    ) -> Event {
        let plan = session.plan();
        let book = &plan.procurement;
        let items = book.items();
        let tasks: HashMap<_, _> = plan
            .tasks
            .iter()
            .map(|task| (task.id, task.name.as_str()))
            .collect();
        let fields = self.columns.layout.visible();
        let headers: Vec<_> = fields.iter().map(|field| field.header()).collect();
        let risk = if fields
            .iter()
            .any(|field| matches!(field, Column::P50 | Column::P80 | Column::P90))
        {
            plan.schedule_risk.current(plan)
        } else {
            None
        };
        if self.reveal
            && let Some(row) = self.selected.and_then(|id| book.index(id))
        {
            let mut depth = items[row].depth;
            for item in items[..row].iter().rev() {
                if depth == 0 {
                    break;
                }
                if item.depth < depth {
                    self.collapsed.remove(&item.id);
                    depth = item.depth;
                }
            }
        }
        let mut rows: Vec<_> = self.visible(book).into_iter().map(Line::Item).collect();
        let mut insert_depth = 0;
        if editable {
            let mut at = rows.len();
            if let Some(edit) = self.inline.as_ref().filter(|e| e.id.is_none()) {
                let (anchor, extra) = match edit.insert {
                    Insertion::Before(id) => (Some(id), 0),
                    Insertion::Below(id) => (id, 0),
                    Insertion::Component(id) => (Some(id), 1),
                };
                if let Some(row) = anchor.and_then(|id| book.index(id)) {
                    let end = if matches!(edit.insert, Insertion::Before(_)) {
                        row
                    } else {
                        book.end(row)
                    };
                    at = rows.partition_point(|line| line.index().is_some_and(|i| i < end));
                    insert_depth = items[row].depth + extra;
                }
            }
            rows.insert(at, Line::Entry);
        }
        rows.insert(0, Line::Total);
        let row_id = |line: Line| line.index().map(|i| items[i].id);
        let key = |line: Line| (line == Line::Total, row_id(line));
        let current = (self.total_selected, self.selected);
        if std::mem::take(&mut self.reveal)
            && let Some(row) = rows.iter().position(|line| key(*line) == current)
        {
            let column = fields
                .iter()
                .position(|field| Some(*field) == self.cursor)
                .unwrap_or_else(|| fields.iter().position(|f| *f == Column::Name).unwrap());
            table::select_cell(ui, TABLE, current, column);
            table::reveal_row(ui, TABLE, row);
        }
        let mut event = Event::default();
        let mut reorder = table::reorder::Drag::new(ui, "procurement-reorder");
        let mut bounds = egui::Rect::NOTHING;
        let right = ui.available_rect_before_wrap().right();
        let mut editor_shown = false;
        let output = table::show_grid(
            ui,
            TABLE,
            &headers,
            &rows,
            |line| key(*line),
            table::TableLayout {
                max_height: f32::INFINITY,
                gutter: table::reorder::OUTLINE_WIDTH,
                fill_height: true,
                header_menu: Some(&mut |response| {
                    menu::context_with(response, 214.0, true, |ui| {
                        columns_menu(ui, layout, &mut self.columns.presets)
                    })
                }),
            },
            |row, line| {
                if *line == Line::Total {
                    row.gutter(shade_calculated);
                    for &field in &fields {
                        let value = match field {
                            Column::Name => "Total Price".to_owned(),
                            Column::Total => price_text(
                                session.schedule().procurement.total_price,
                                &plan.resources.currency,
                            ),
                            _ => field.cost_text(session, None, slot),
                        };
                        row.interactive(&value, |ui, rect, _, _| {
                            shade_calculated(ui, rect);
                            if field == Column::Name {
                                ui.add_space(13.0);
                            }
                            if !value.is_empty() {
                                table::label(ui, rect, bold(RichText::new(&value)));
                            }
                        });
                    }
                    return;
                }
                let index = line.index();
                let item = index.map(|i| &items[i]);
                if editable
                    && item.is_some()
                    && !self.inline.as_ref().is_some_and(|edit| edit.id.is_none())
                {
                    row.allow_insertion();
                }
                let id = row_id(*line);
                let summary = index.is_some_and(|i| book.is_summary(i));
                let depth = item.map_or(insert_depth, |item| item.depth);
                row.stripe_after_summary(item.is_some());
                row.gutter(|ui, rect| {
                    if summary && let Some(id) = id {
                        let closed = self.collapsed.contains(&id);
                        if table::summary_toggle(
                            ui,
                            ui.painter(),
                            table::reorder::toggle_rect(rect),
                            ui.id().with("summary"),
                            closed,
                        )
                        .clicked()
                        {
                            toggle(&mut self.collapsed, id, !closed);
                            event.request = Some(Request::Select(Some(id), Column::Name));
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
                            format!("Move procurement item {}", item.details.name),
                            true,
                            || self.drag_rows.clone(),
                        );
                    }
                });
                for &field in &fields {
                    let value = match index {
                        Some(i) => field.display(
                            session,
                            &tasks,
                            &items[i],
                            &session.schedule().procurement.bom_numbers[i],
                            slot,
                            risk,
                        ),
                        None if field == Column::Name => "+ Add item".to_owned(),
                        None => String::new(),
                    };
                    row.interactive(&value, |ui, rect, response, selected| {
                        let mut label = RichText::new(&value);
                        if field == Column::Available
                            && let Some(item) = item
                        {
                            ui.ctx().accesskit_node_builder(response.id, |node| {
                                node.set_description(if value.ends_with('?') {
                                    "Estimated availability"
                                } else if session.schedule().procurement.status(item)
                                    == Status::Received
                                {
                                    "Received"
                                } else {
                                    "Ordered with a confirmed lead time"
                                });
                            });
                        }
                        if item.is_some()
                            && (!editable
                                || !field.editable(item, summary)
                                || field.risk_input() && !self.risk_editable)
                        {
                            shade_calculated(ui, rect);
                        }
                        if field == Column::Name {
                            let inset = (depth as f32 * 15.0).min((rect.width() - 55.0).max(0.0));
                            ui.add_space(inset);
                        }
                        let writable = editable
                            && field.editable(item, summary)
                            && (!field.risk_input() || self.risk_editable);
                        if writable
                            && ui.is_visible()
                            && let Some(edit) = self
                                .inline
                                .as_mut()
                                .filter(|e| e.id == id && e.column == field)
                        {
                            editor_shown = true;
                            edit.show(ui, rect, &plan.schedule_risk.ranges, &mut event);
                            return;
                        }
                        if summary {
                            label = bold(label);
                        }
                        if item.is_none() {
                            label = label.weak();
                        }
                        if writable && field.risk_input() && ui.is_visible() {
                            let editor = editor_id(id, field);
                            let arrow = table::dropdown::arrow(ui, rect, editor);
                            let name = format!(
                                "BOM {} · {} choices",
                                session.schedule().procurement.bom_numbers[index.unwrap()],
                                field.header().0
                            );
                            ui.ctx()
                                .accesskit_node_builder(arrow.id, |node| node.set_label(name));
                            ui.set_max_width(
                                (ui.available_width() - table::dropdown::ARROW_WIDTH).max(1.0),
                            );
                            if arrow.clicked() {
                                table::dropdown::open(ui, editor);
                                event.request =
                                    Some(Request::Begin(id, field, EditFocus::SelectAll));
                                return;
                            }
                        }
                        table::label(ui, rect, label);
                        if !ui.is_visible() {
                            return;
                        }
                        if response.double_clicked() && item.is_some() && editable {
                            event.request = Some(Request::Action(id, Action::Edit));
                        } else if response.clicked()
                            && writable
                            && (selected || id.is_none())
                            && !ui.input(|i| i.modifiers.shift)
                        {
                            let focus = response
                                .interact_pointer_pos()
                                .map_or(EditFocus::SelectAll, EditFocus::At);
                            event.request = Some(Request::Begin(id, field, focus));
                        } else if response.clicked() || response.secondary_clicked() {
                            event.request = Some(Request::Select(id, field));
                        }
                        if editable {
                            row_menu(
                                &response,
                                book,
                                index,
                                &self.drag_rows,
                                writable,
                                field,
                                &mut event,
                            );
                        }
                    });
                }
            },
        );
        if let Some(change) = output.column_move {
            layout.move_column(change);
        }
        if let Some(at) = output.insert {
            let position = match rows.get(at).copied().and_then(row_id) {
                Some(id) => Insertion::Before(id),
                None => Insertion::Below(row_id(rows[at - 1])),
            };
            event.request = Some(Request::Action(None, Action::Insert(position)));
            return event;
        }
        self.drag_rows.clear();
        if let Some((range, cursor)) = output.selection {
            self.drag_rows.extend(
                rows[range.first.0..=range.last.0]
                    .iter()
                    .filter_map(|&row| row_id(row)),
            );
            self.total_selected = rows[cursor.0] == Line::Total;
            if self.inline.is_none() {
                self.selected = row_id(rows[cursor.0]);
                self.cursor = Some(fields[cursor.1]);
            }
        }
        if self.inline.is_some() && !editor_shown {
            event.commit = true;
        }
        if let Some(drop) = reorder.finish(ui, bounds, editable, false, |ids, anchor, after, y| {
            book.can_reorder(ids, anchor, after)
                .then_some((anchor, after, y))
        }) {
            event.request = Some(Request::Move(drop));
        }
        if let Some(paste) = output.paste
            && editable
        {
            // Clipboard positions include the total row. The editable outline does not.
            if !matches!(&paste, Ok(block) if block.start.0 == 0) {
                event.request = Some(Request::Paste(paste.map(|mut block| {
                    block.start.0 -= 1;
                    block
                })));
            }
        }
        event
    }
}

impl App {
    pub(crate) fn paste_new_purchases(&mut self, ctx: &Context) -> bool {
        let view = &self.procurement_view;
        if !self.view_editable(self.view)
            || !view.inline.as_ref().is_some_and(|edit| {
                edit.id.is_none()
                    && edit.text.is_empty()
                    && matches!(edit.insert, Insertion::Below(None))
            })
        {
            return false;
        }
        let Some(text) = table_keys::take_grid_paste(ctx) else {
            return false;
        };
        let row = view.visible(&self.session.plan().procurement).len();
        let column = view
            .columns
            .layout
            .visible()
            .iter()
            .position(|c| *c == Column::Name)
            .unwrap();
        let paste = GridPaste::parse((row, column), &text);
        self.procurement_view.cancel_inline(ctx);
        self.paste_purchases(paste);
        true
    }

    fn paste_purchases(&mut self, paste: Result<GridPaste, String>) {
        match paste.and_then(|paste| self.procurement_view.paste(self.session.plan(), paste)) {
            Ok(commands) if !commands.is_empty() => {
                self.command(Command::Batch(commands));
            }
            Err(error) => self.error = Some(error),
            _ => {}
        }
    }

    pub(crate) fn finish_purchase_cell(&mut self) -> bool {
        let Some(mut edit) = self.procurement_view.inline.take() else {
            return true;
        };
        let result = match edit.edit(self.session.plan()) {
            Ok(None) => return true,
            Ok(Some(command)) => {
                if self.command(command) {
                    if edit.id.is_none() {
                        self.procurement_view.selected = self
                            .session
                            .plan()
                            .procurement
                            .items()
                            .iter()
                            .map(|item| item.id)
                            .max();
                    }
                    self.procurement_view.cursor = Some(edit.column);
                    return true;
                }
                self.error
                    .take()
                    .or_else(|| self.status.take())
                    .unwrap_or_else(|| "Could not save this item.".into())
            }
            Err(error) => error,
        };
        self.error = Some(result);
        edit.focus = Some(EditFocus::SelectAll);
        self.procurement_view.inline = Some(edit);
        self.procurement_view.reveal = true;
        false
    }

    pub(super) fn handle_grid_event(&mut self, event: Event, layout: ColumnSet, ctx: &Context) {
        let changed = self.procurement_view.columns.layout != layout;
        if (event.commit || changed || event.request.is_some()) && !self.finish_purchase_cell() {
            return;
        }
        let view = &mut self.procurement_view;
        if changed || view.columns.presets.dirty {
            view.columns.layout = layout;
            if let Err(error) = view.save_columns() {
                self.status = Some(format!("Could not save Procurement columns. {error}"));
            } else {
                view.columns.presets.dirty = false;
            }
            if view
                .cursor
                .is_some_and(|field| view.columns.layout.hidden.contains(&field))
            {
                view.cursor = Some(Column::Name);
            }
            view.reveal = true;
        }
        if let Some(step) = event.step {
            view.step(&self.session.plan().procurement, step);
        }
        match event.request {
            Some(Request::Action(id, action)) => {
                view.selected = id;
                self.purchase_action(action);
            }
            Some(Request::Begin(id, column, focus)) => {
                view.selected = id;
                view.cursor = Some(column);
                view.edit_selected(self.session.plan(), None);
                if let Some(edit) = &mut view.inline {
                    edit.focus = Some(focus);
                }
            }
            Some(Request::Select(id, column)) => {
                view.selected = id;
                view.cursor = Some(column);
                if ctx.input(|i| i.pointer.secondary_clicked())
                    && !id.is_some_and(|id| view.drag_rows.contains(&id))
                {
                    view.reveal = true;
                }
            }
            Some(Request::Move(drop)) => {
                let first = drop.rows.first().copied();
                if self.command(Command::Procurement(Edit::Reorder {
                    items: drop.rows,
                    anchor: drop.anchor,
                    after: drop.after,
                })) {
                    self.procurement_view.selected = first;
                    self.procurement_view.reveal = true;
                }
            }
            Some(Request::Paste(paste)) => self.paste_purchases(paste),
            None => {}
        }
    }
}

impl ProcurementView {
    fn paste(&self, plan: &Plan, paste: GridPaste) -> Result<Vec<Command>, String> {
        let fields = self.columns.layout.visible();
        let book = &plan.procurement;
        let visible = self.visible(book);
        let mut commands = Vec::new();
        let mut next_id = book.next_item_id();
        for (r, values) in paste.rows.iter().enumerate() {
            let index = visible.get(paste.start.0 + r).copied();
            let item = index.map(|row| &book.items()[row]);
            let mut draft = Draft::new(plan, item);
            let summary = index.is_some_and(|i| book.is_summary(i));
            let id = if let Some(item) = item {
                item.id
            } else {
                let id = next_id.ok_or("Procurement item IDs exhausted.")?;
                next_id = id.0.checked_add(1).map(ItemId);
                id
            };
            let mut update = item.is_none();
            for (c, text) in values.iter().enumerate() {
                let &field = fields
                    .get(paste.start.1 + c)
                    .ok_or("The pasted rows extend past the last column.")?;
                if field.calculated()
                    || (summary || field.risk_input() && item.is_some())
                        && !field.editable(item, summary)
                {
                    if values.len() == 1 {
                        return Err("This cell is calculated.".into());
                    }
                    continue;
                }
                if text.is_empty() && item.is_none() {
                    continue;
                }
                if field.risk_input() {
                    if field.class_text(plan, id) != *text {
                        commands.push(field.risk_command(plan, id, text)?);
                    }
                } else {
                    field.update(&mut draft, text)?;
                    update = true;
                }
            }
            if update {
                commands.push(Command::Procurement(draft.edit(plan, None)?));
            }
        }
        Ok(commands)
    }
}
