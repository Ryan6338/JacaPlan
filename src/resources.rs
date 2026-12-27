mod budget;
mod shared_pool;

use crate::{
    App,
    planning::{CalendarLibrary, LevelDraft, ResourceDetails, StatusDraft, TaskDetails},
    resource_cells::{
        AssignmentField, Cell, ResourceField, TableEdits, decimal_text, rate_text, set_kind,
    },
    theme::Palette,
    usage_range::{Period, Scale},
    workspace::DialogHighlights,
};
#[cfg(test)]
use chrono::NaiveDate;
use eframe::egui::{self, Id, RichText, Ui};
use jacaplan_core::{
    Accrual, AssignmentAmount, AssignmentTiming, Calendar, Command, FieldScope, MATERIAL_UNIT,
    Plan, RateTable, Resource, ResourceId, ResourceKind, SchedulePoint, TaskId, TaskResources,
    TaskType, WorkDuration,
    server_api::{
        EditorEdit, PoolAssignmentEdit, PresenceResourceField, PresenceTarget, ProjectAccess,
    },
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(super) enum UsageMetric {
    #[default]
    Work,
    Remaining,
    Planned,
    Actual,
    Overtime,
    ActualOvertime,
    Cost,
    ActualCost,
    BaselineWork,
    BaselineCost,
}

impl UsageMetric {
    fn baseline(self) -> Option<crate::baseline_usage::SavedMetric> {
        match self {
            Self::BaselineWork => Some(crate::baseline_usage::SavedMetric::Work),
            Self::BaselineCost => Some(crate::baseline_usage::SavedMetric::Cost),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(super) enum ResourcePage {
    #[default]
    Sheet,
    Usage,
    Graph,
}

#[derive(Default)]
pub(super) struct ResourceView {
    pub(super) page: ResourcePage,
    pub(super) graph: crate::resource_graph::ResourceGraph,
    pub(super) metric: UsageMetric,
    pub selected: Option<ResourceId>,
    pub new_kind: ResourceKind,
    pub dialog: Option<ResourceDialog>,
    editor: crate::menu::Editor,
    pub table: TableEdits,
    sheet_rules: Option<jacaplan_core::SheetView>,
    sheet_collapsed: BTreeSet<crate::sheet_view::GroupKey>,
    usage_collapsed: BTreeSet<ResourceId>,
}

pub(super) enum ResourceDialog {
    Edit(Box<ResourceDraft>),
    Delete(Vec<ResourceId>),
    Assign(Box<AssignmentDraft>),
    Budget(budget::BudgetEditor),
    Calendars(CalendarLibrary),
    Status(StatusDraft),
    Level(LevelDraft),
    Facilities(Box<crate::facility_dialog::Dialog>),
}

impl ResourceDialog {
    pub(super) fn assignment_task(&self) -> Option<TaskId> {
        match self {
            Self::Assign(draft) => Some(draft.task),
            _ => None,
        }
    }

    pub(super) fn editing_resource(&self) -> Option<ResourceId> {
        match self {
            Self::Edit(draft) if draft.resource.id != ResourceId(0) => Some(draft.resource.id),
            _ => None,
        }
    }

    pub(super) fn focused_resource_field(&self) -> Option<PresenceResourceField> {
        match self {
            Self::Edit(draft) => draft.focused_field,
            _ => None,
        }
    }

    pub(super) fn focused_assignment(&self) -> Option<ResourceId> {
        match self {
            Self::Assign(draft) => draft.focused_assignment,
            _ => None,
        }
    }

    pub(super) fn blocks_shared_refresh(&self) -> bool {
        !matches!(self, Self::Edit(_) | Self::Assign(_))
    }
}

pub(super) struct ResourceDraft {
    resource: Resource,
    original: Resource,
    holidays: Vec<(String, String)>,
    details: ResourceDetails,
    shared_error: Option<String>,
    focused_field: Option<PresenceResourceField>,
}

impl ResourceDraft {
    fn new(resource: Resource) -> Self {
        let holidays = resource
            .calendar
            .iter()
            .flat_map(|calendar| {
                calendar
                    .holidays
                    .iter()
                    .map(|(date, name)| (date.to_string(), name.clone()))
            })
            .collect();
        let details = ResourceDetails::new(&resource);
        Self {
            original: resource.clone(),
            resource,
            holidays,
            details,
            shared_error: None,
            focused_field: None,
        }
    }

    fn refresh(&mut self, plan: &Plan, access: ProjectAccess) {
        use jacaplan_core::shared_workspace::{MergeError, merge_resource_edit};
        if self.resource.id == ResourceId(0) {
            return;
        }
        let Some(current) = plan.resources.pool.get(&self.resource.id) else {
            self.shared_error =
                Some("This resource was removed. You can copy your draft before closing.".into());
            return;
        };
        if current == &self.original {
            self.shared_error = None;
            return;
        }
        let merged = self.value().and_then(|draft| {
            merge_resource_edit(access, &self.original, &draft, current).map_err(|error| match error {
                MergeError::Conflict => "A collaborator changed a resource field you edited. Reopen the resource to see its shared values.".into(),
                error => error.to_string(),
            })
        });
        match merged {
            Ok(merged) => {
                *self = Self::new(merged);
                self.original.clone_from(current);
            }
            Err(error) => self.shared_error = Some(error),
        }
    }

    fn value(&self) -> Result<Resource, String> {
        let mut resource = self.resource.clone();
        if let Some(calendar) = &mut resource.calendar {
            let mut holidays = BTreeMap::new();
            for (date, name) in &self.holidays {
                let day = crate::locale::project_date(date)
                    .ok_or("Enter a resource exception date such as 25 Jan or YYYY-MM-DD.")?;
                let name = if name.trim().is_empty() {
                    "Unavailable"
                } else {
                    name.trim()
                };
                if holidays.insert(day, name.to_owned()).is_some() {
                    return Err(format!("An exception already exists for {day}."));
                }
            }
            calendar.holidays = holidays;
        }
        self.details.apply(&mut resource)?;
        Ok(resource)
    }

    fn command(&self) -> Result<Command, String> {
        if let Some(error) = &self.shared_error {
            return Err(error.clone());
        }
        let mut resource = self.value()?;
        resource.name = resource.name.trim().to_owned();
        Ok(Command::SaveResource(resource))
    }
}

pub(super) struct AssignmentDraft {
    task: TaskId,
    row_order: Vec<ResourceId>,
    insert_at: Option<usize>,
    settings: TaskResources,
    original: TaskResources,
    work: String,
    details: TaskDetails,
    conflict: bool,
    focused_assignment: Option<ResourceId>,
    pool: Option<shared_pool::Picker>,
    missing_actuals: Option<ResourceId>,
    review_actuals: Option<ResourceId>,
    forecast_drop: Option<(u128, u128)>,
}

impl AssignmentDraft {
    fn new(task: TaskId, settings: TaskResources, units: jacaplan_core::WorkTimeUnits) -> Self {
        Self {
            task,
            row_order: settings.assignments.keys().copied().collect(),
            insert_at: None,
            details: TaskDetails::new(&settings.planning, units),
            work: settings.work.map_or_else(String::new, |work| {
                work.display_with_units(units).to_string()
            }),
            original: settings.clone(),
            settings,
            conflict: false,
            focused_assignment: None,
            pool: None,
            missing_actuals: None,
            review_actuals: None,
            forecast_drop: None,
        }
    }

    fn refresh(&mut self, plan: &Plan) {
        use crate::workspace::refresh_draft_field;
        let current = plan.assignment_settings(self.task);
        let original = &mut self.original;
        let mut mode = (self.settings.task_type, self.settings.effort_driven);
        let mut opened = (original.task_type, original.effort_driven);
        let shared = (current.task_type, current.effort_driven);
        let mut conflict = refresh_draft_field(&mut mode, &mut opened, &shared);
        (self.settings.task_type, self.settings.effort_driven) = mode;
        (original.task_type, original.effort_driven) = opened;
        let units = self.details.units;
        let work_text = |work: Option<WorkDuration>| {
            work.map(|work| work.display_with_units(units).to_string())
                .unwrap_or_default()
        };
        if self.work == work_text(original.work) || self.work == work_text(current.work) {
            original.work = current.work;
            self.work = work_text(current.work);
        }
        conflict |= original.work != current.work;

        let ids: BTreeSet<_> = original
            .assignments
            .keys()
            .chain(current.assignments.keys())
            .chain(self.settings.assignments.keys())
            .copied()
            .collect();
        if original.planning != current.planning {
            match self.details.value(ids.iter().copied()) {
                Ok(planning) if planning == original.planning || planning == current.planning => {
                    self.details = TaskDetails::new(&current.planning, units);
                    original.planning.clone_from(&current.planning);
                }
                _ => conflict = true,
            }
        }
        for id in ids {
            let draft = self.settings.assignments.get(&id).copied();
            let opened = original.assignments.get(&id).copied();
            let shared = current.assignments.get(&id).copied();
            if draft == opened || draft == shared {
                if let Some(amount) = shared {
                    self.settings.assignments.insert(id, amount);
                    original.assignments.insert(id, amount);
                } else {
                    self.settings.assignments.remove(&id);
                    original.assignments.remove(&id);
                }
            } else {
                conflict |= opened != shared;
            }
        }
        self.conflict = conflict;
    }
}

pub(super) fn money(cents: u128, currency: &str) -> String {
    format!("{currency} {}", jacaplan_core::display_minor_units(cents))
}

fn point(value: SchedulePoint) -> String {
    crate::locale::get().date_time(value.datetime())
}

pub(super) fn decimal(
    ui: &mut Ui,
    value: &mut u64,
    scale: u64,
    precision: usize,
    min: u64,
    max: u64,
    suffix: &str,
) -> egui::Response {
    let mut display = *value as f64 / scale as f64;
    let response = ui.add(
        egui::DragValue::new(&mut display)
            .range(min as f64 / scale as f64..=max as f64 / scale as f64)
            .speed(1.0 / scale as f64)
            .max_decimals(precision)
            .suffix(suffix),
    );
    if response.changed() {
        *value = (display * scale as f64).round() as u64;
    }
    response
}

pub(super) fn rate_decimal(
    ui: &mut Ui,
    cents: &mut u64,
    detail: &mut jacaplan_core::RateDetail,
    suffix: &str,
) -> egui::Response {
    use jacaplan_core::{MAX_MONEY, RATE_PRECISION};
    let mut amount = detail.amount(*cents);
    let response = decimal(
        ui,
        &mut amount,
        RATE_PRECISION * 100,
        5,
        0,
        MAX_MONEY * RATE_PRECISION,
        suffix,
    );
    detail.set_amount(amount, cents);
    response
}

impl App {
    pub(super) fn open_team_resource(&mut self, id: ResourceId) {
        let access = self.project_access();
        if access.resources.read
            && access.resources.edit
            && let Some(resource) = self.session.plan().resources.pool.get(&id)
        {
            self.resource_view.dialog = Some(ResourceDialog::Edit(Box::new(ResourceDraft::new(
                resource.clone(),
            ))));
        }
    }

    pub(super) fn open_assignments(&mut self, task: TaskId) {
        let access = self.project_access();
        if !(access.tasks.read && access.resources.read && access.resources.edit) {
            return;
        }
        let settings = self.session.plan().assignment_settings(task);
        let mut draft = AssignmentDraft::new(task, settings, self.session.plan().work_time_units);
        if self.workspace.is_some() && access.tasks.edit {
            draft.pool = Some(shared_pool::Picker::default());
        }
        self.resource_view.dialog = Some(ResourceDialog::Assign(Box::new(draft)));
    }

    pub(super) fn start_resource_row(&mut self) {
        if !self.view_editable(crate::ScheduleView::Resources) {
            return;
        }
        self.resource_view.page = ResourcePage::Sheet;
        self.resource_view.table.start_new();
    }

    pub(super) fn resource_view_tools(&mut self, ui: &mut Ui) {
        use crate::{ScheduleView, menu};

        let can_read_schedule = self.project_access().can_read_schedule();
        for (page, label) in [
            (ResourcePage::Sheet, "Resource sheet"),
            (ResourcePage::Usage, "Resource usage"),
            (ResourcePage::Graph, "Resource graph"),
        ] {
            let active = self.view == ScheduleView::Resources && self.resource_view.page == page;
            if ui
                .add_enabled_ui(page == ResourcePage::Sheet || can_read_schedule, |ui| {
                    menu::toggle(ui, label, active)
                })
                .inner
                .clicked()
                && !active
            {
                self.show_resource_page(page);
            }
        }
        for (view, label) in [
            (ScheduleView::TaskUsage, "Task Usage"),
            (ScheduleView::TeamPlanner, "Team Planner"),
        ] {
            if ui
                .add_enabled_ui(can_read_schedule, |ui| {
                    menu::toggle(ui, label, self.view == view)
                })
                .inner
                .clicked()
            {
                self.show_schedule_view(view);
            }
        }
    }

    pub(super) fn show_resource_page(&mut self, page: ResourcePage) -> bool {
        if !self.show_schedule_view(crate::ScheduleView::Resources) || !self.finish_table_edit() {
            return false;
        }
        self.resource_view.page = page;
        if page == ResourcePage::Graph {
            self.resource_view
                .graph
                .focus_resource(self.resource_view.selected);
        }
        self.resource_view.table.reset_selection();
        true
    }

    pub(super) fn resource_tools(&mut self, ui: &mut Ui) {
        enum Action {
            Level,
            Facilities,
            Calendars,
            Budget,
            CustomFields,
        }
        let access = self.project_access();
        let editable = access.resources.edit && access.resources.read;
        let edit_analysis = crate::workspace::can_edit_analysis(access);
        let planning = editable && access.tasks.read;
        use crate::menu;
        let mut action = None;
        if menu::command(ui, "Leveling", planning).clicked() {
            action = Some(Action::Level);
        }
        menu::dropdown(ui, "Planning", 210.0, false, |ui| {
            if menu::item_with(ui, "Custom fields…", edit_analysis, None, false).clicked() {
                action = Some(Action::CustomFields);
                ui.close();
            }
            if menu::item_with(
                ui,
                "Facilities and capabilities",
                access.can_read_schedule()
                    && self
                        .workspace
                        .as_ref()
                        .is_none_or(crate::workspace::Workspace::supports_facilities),
                None,
                false,
            )
            .clicked()
            {
                action = Some(Action::Facilities);
                ui.close();
            }
            if menu::item_with(ui, "Base calendars", planning, None, false).clicked() {
                action = Some(Action::Calendars);
                ui.close();
            }
            if menu::item_with(
                ui,
                "Edit project budget…",
                access.can_read_reports() && access.reports.edit,
                None,
                false,
            )
            .clicked()
            {
                action = Some(Action::Budget);
                ui.close();
            }
        });
        if let Some(action) = action
            && self.finish_table_edit()
        {
            let plan = self.session.plan();
            self.resource_view.dialog = match action {
                Action::Level => Some(ResourceDialog::Level(LevelDraft::new(plan))),
                Action::Facilities => Some(ResourceDialog::Facilities(Box::default())),
                Action::Calendars => Some(ResourceDialog::Calendars(CalendarLibrary::new(plan))),
                Action::Budget => Some(ResourceDialog::Budget(budget::BudgetEditor::new(plan))),
                Action::CustomFields => {
                    self.open_custom_fields(FieldScope::Resource);
                    None
                }
            };
        }
    }

    pub(super) fn resource_sheet(&mut self, ui: &mut Ui) {
        self.resource_sheet_for(ui, None);
    }

    pub(super) fn resource_sheet_for(
        &mut self,
        ui: &mut Ui,
        linked_resources: Option<&BTreeSet<ResourceId>>,
    ) {
        let peers = self
            .workspace
            .as_ref()
            .map_or_else(Vec::new, |workspace| workspace.participants.clone());
        self.resource_view.table.set_peers(peers);
        let access = self.project_access();
        let editable = access.resources.read && access.resources.edit;
        if linked_resources.is_none()
            && self.resource_view.page == ResourcePage::Sheet
            && crate::workspace::can_edit_analysis(access)
        {
            let plan = self.session.plan();
            let mut rules = self
                .resource_view
                .sheet_rules
                .take()
                .unwrap_or_else(|| plan.resource_sheet_view.clone());
            rules
                .resource_order
                .clone_from(&plan.resource_sheet_view.resource_order);
            if crate::sheet_view::tools(ui, plan, FieldScope::Resource, &mut rules)
                && self.finish_table_edit()
                && self.command(Command::SetResourceSheetView(rules.clone()))
            {
                self.resource_view.table.reset_selection();
                self.resource_view.sheet_collapsed.clear();
            } else if rules != self.session.plan().resource_sheet_view {
                self.resource_view.sheet_rules = Some(rules);
            }
        }

        let mut jump = None;
        let mut delete_usage_resource = None;
        let mut insert_resource = None;
        let mut slot = self.baseline_slot;
        let view = &mut self.resource_view;
        view.table.set_permissions(
            editable,
            crate::workspace::can_edit_analysis(access),
            access.tasks.read && access.tasks.edit,
        );
        view.table.begin_frame(
            self.error.is_some()
                || self.finish_forecast.is_some()
                || self.pending.is_some()
                || view.dialog.is_some()
                || self.custom_fields.is_some(),
        );
        let plan = self.session.plan();
        let page = if linked_resources.is_some() {
            ResourcePage::Usage
        } else {
            view.page
        };
        let mut range = self.usage_range.clone();
        let mut metric = view.metric;
        if page == ResourcePage::Usage {
            ui.horizontal_wrapped(|ui| {
                let selected = match view.table.presence_target() {
                    Some(
                        PresenceTarget::Booking {
                            task,
                            resource: Some(resource),
                        }
                        | PresenceTarget::Assignment { task, resource, .. },
                    ) => self
                        .session
                        .schedule()
                        .resources
                        .assignments
                        .get(&resource)
                        .and_then(|rows| rows.iter().find(|row| row.task == task)),
                    _ => view
                        .selected
                        .and_then(|resource| {
                            self.session.schedule().resources.assignments.get(&resource)
                        })
                        .and_then(|rows| rows.iter().min_by_key(|row| row.start)),
                };
                range.controls(ui, plan.start, selected.map(|row| row.start.date));
                ui.separator();
                for (candidate, label) in [
                    (UsageMetric::Work, "Total work"),
                    (UsageMetric::Remaining, "Timephased remaining work"),
                    (UsageMetric::Planned, "Planned regular work"),
                    (UsageMetric::Actual, "Actual regular work"),
                    (UsageMetric::Overtime, "Total overtime"),
                    (UsageMetric::ActualOvertime, "Actual overtime"),
                    (UsageMetric::Cost, "Accrued cost"),
                    (UsageMetric::ActualCost, "Actual cost"),
                    (UsageMetric::BaselineWork, "Baseline work"),
                    (UsageMetric::BaselineCost, "Baseline cost"),
                ] {
                    ui.selectable_value(&mut metric, candidate, label);
                }
                if metric.baseline().is_some() {
                    crate::baseline_usage::slot_picker(
                        ui,
                        plan,
                        &mut slot,
                        "resource-usage-baseline",
                        |saved| !saved.resources.is_empty() || !saved.assignments.is_empty(),
                    );
                }
            });
            if (range.layout_changed(&self.usage_range)
                || view.metric != metric
                || slot != self.baseline_slot)
                && self.finish_table_edit()
            {
                self.usage_range = range.clone();
                self.resource_view.metric = metric;
                self.baseline_slot = slot;
                self.resource_view.table.reset_selection();
            }
            if !range.layout_changed(&self.usage_range) {
                self.usage_range = range;
            }
        }
        let view = &mut self.resource_view;
        let plan = self.session.plan();
        let project_schedule = self.session.schedule();
        let schedule = &project_schedule.resources;
        let currency = &plan.resources.currency;
        let periods = self.usage_range.periods(plan.start);
        if page == ResourcePage::Usage
            && let Some(metric) = view.metric.baseline()
        {
            view.table.set_read_only(!editable);
            if let Some(saved) = plan.baseline_at(self.baseline_slot) {
                crate::table::sheet_scroll(
                    ui,
                    egui::ScrollArea::both().id_salt("resource-baseline-scroll"),
                    |ui| {
                        crate::baseline_usage::Comparison {
                            plan,
                            schedule: project_schedule,
                            saved,
                            periods: &periods,
                            metric,
                        }
                        .resources(ui, &mut view.table, linked_resources);
                    },
                );
            } else {
                ui.label("Save a baseline to compare resource work and costs.");
            }
            return;
        }
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!(
                    "Forecast cost {}",
                    money(project_schedule.project_cost(), currency)
                ))
                .strong(),
            );
            if project_schedule.project_actual_cost() > 0 {
                ui.label(format!(
                    "Actual cost {}",
                    money(project_schedule.project_actual_cost(), currency)
                ));
            }
            if !schedule.overallocations.is_empty() {
                ui.label(
                    RichText::new(format!("{} overallocated", schedule.overallocations.len()))
                        .color(ui.visuals().error_fg_color),
                );
            }
        });
        ui.separator();
        if page == ResourcePage::Usage && plan.resources.pool.is_empty() {
            ui.label("Create a resource in the Resource sheet to see its usage here.");
        }
        match page {
            ResourcePage::Sheet => {
                let can_reorder = editable
                    && crate::workspace::can_edit_analysis(access)
                    && self.error.is_none()
                    && self.finish_forecast.is_none()
                    && self.pending.is_none()
                    && view.dialog.is_none()
                    && self.custom_fields.is_none();
                let (group, drop, insert) =
                    draw_resource_grid(ui, view, plan, project_schedule, can_reorder);
                let row = view.table.delete_row.take();
                let edit = view.table.edit_row.take();
                self.apply_table_actions();
                self.insert_resource_row(ui, insert);
                if let Some(id) = edit
                    && self.error.is_none()
                    && self.finish_table_edit()
                {
                    self.resource_view.selected = Some(id);
                    self.open_team_resource(id);
                }
                if let Some(key) = group
                    && self.error.is_none()
                    && self.finish_table_edit()
                {
                    if !self.resource_view.sheet_collapsed.remove(&key) {
                        self.resource_view.sheet_collapsed.insert(key);
                    }
                    self.resource_view.table.reset_selection();
                }
                if let Some(row) = row
                    && self.error.is_none()
                {
                    self.delete_resource_rows(Some(row));
                }
                if let Some(drop) = drop
                    && self.error.is_none()
                    && self.finish_table_edit()
                {
                    let plan = self.session.plan();
                    let mut rules = plan.resource_sheet_view.clone();
                    let mut order = rules.resource_ids(plan);
                    if drop.place(&mut order) {
                        if order.iter().eq(plan.resources.pool.keys()) {
                            order.clear();
                        }
                        rules.resource_order = order;
                        if self.command(Command::SetResourceSheetView(rules)) {
                            let visible = self.resource_view.visible_resources(&self.session);
                            self.resource_view
                                .table
                                .select_resource_block(&visible, &drop.rows);
                            self.resource_view.selected = drop.rows.last().copied();
                        }
                    }
                }
                return;
            }
            ResourcePage::Usage => crate::table::sheet_scroll(ui, egui::ScrollArea::both(), |ui| {
                let date_labels: Vec<_> = periods.iter().map(|period| period.label()).collect();
                let headers: Vec<_> = [
                    ("Resource / Task", 220.0),
                    ("Start", 146.0),
                    ("Finish", 146.0),
                    ("Assignment", 138.0),
                    ("Remaining work", 114.0),
                    ("Planned overtime", 125.0),
                    ("Rate table", 88.0),
                    ("Cost", 108.0),
                ]
                .into_iter()
                .chain((view.metric == UsageMetric::ActualCost).then_some(("Actual cost", 108.0)))
                .chain(date_labels.iter().map(|label| (label.as_str(), 100.0)))
                .chain([("Work contour", 104.0)])
                .collect();
                let first_date = 8 + usize::from(view.metric == UsageMetric::ActualCost);
                let (columns, _) = crate::table::resizable_header(
                    ui,
                    "resource-usage-columns",
                    headers.iter().enumerate().map(|(column, &(label, width))| {
                        let key = if (first_date..first_date + date_labels.len()).contains(&column)
                        {
                            Id::new(("resource-period", column - first_date))
                        } else {
                            Id::new(label)
                        };
                        (key, label, width)
                    }),
                    None,
                );
                #[derive(Clone, Copy)]
                enum UsageRow<'a> {
                    New,
                    Group(ResourceId, &'a [AssignmentTiming]),
                    Booking(&'a AssignmentTiming),
                }

                let mut display = Vec::new();
                for id in plan.resource_sheet_view.resource_ids(plan) {
                    if linked_resources.is_some_and(|resources| !resources.contains(&id)) {
                        continue;
                    }
                    let rows = schedule
                        .assignments
                        .get(&id)
                        .map(Vec::as_slice)
                        .unwrap_or_default();
                    display.push(UsageRow::Group(id, rows));
                    if !view.usage_collapsed.contains(&id) {
                        display.extend(rows.iter().map(UsageRow::Booking));
                    }
                }
                let metric = view.metric;
                if view.table.creating_resource() {
                    let at = view
                        .table
                        .insert_before
                        .and_then(|before| {
                            display.iter().position(
                                |row| matches!(row, UsageRow::Group(id, _) if *id == before),
                            )
                        })
                        .unwrap_or(display.len());
                    display.insert(at, UsageRow::New);
                    view.table.reveal_entry(at);
                }
                view.table.windowed_sheet(
                    ui,
                    "resource-usage-rows",
                    &columns,
                    0.0,
                    display.len(),
                    |table, ui, row| match display[row] {
                        UsageRow::New => {
                            table.begin_placeholder();
                            table.cell(ui, Cell::NewResource, String::new(), "New resource name");
                            for _ in 1..columns.len() {
                                table.label(ui, "");
                            }
                            ui.end_row();
                        }
                        UsageRow::Group(id, rows) => {
                            let resource = &plan.resources.pool[&id];
                            let collapsed = view.usage_collapsed.contains(&id);
                            table.begin_summary(!rows.is_empty());
                            let (response, arrow_clicked) = table.row_label_with_toggle(
                                ui,
                                Cell::Display(Id::new(("resource-usage-group", id))),
                                RichText::new(format!(
                                    "{} · {} assignments",
                                    resource.name,
                                    rows.len()
                                ))
                                .strong(),
                                18.0,
                                (!rows.is_empty()).then_some(collapsed),
                            );
                            table.paint_target(
                                ui,
                                &response,
                                PresenceTarget::Resource {
                                    resource: id,
                                    field: None,
                                },
                            );
                            crate::menu::context(&response, |ui| {
                                if crate::menu::item_with(
                                    ui,
                                    "Delete",
                                    editable && linked_resources.is_none(),
                                    None,
                                    true,
                                )
                                .clicked()
                                {
                                    delete_usage_resource = Some(id);
                                    ui.close();
                                }
                            });
                            if response.clicked() || arrow_clicked {
                                view.selected = Some(id);
                            }
                            if arrow_clicked {
                                if collapsed {
                                    view.usage_collapsed.remove(&id);
                                } else {
                                    view.usage_collapsed.insert(id);
                                }
                            }
                            let work = rows.iter().map(|row| row.work.minutes()).sum();
                            let remaining =
                                rows.iter().map(|row| row.remaining_work.minutes()).sum();
                            let cost = rows.iter().map(|row| row.cost).sum();
                            if let Some(conflicts) = schedule.overallocations.get(&id) {
                                let details = conflicts
                                    .iter()
                                    .map(|conflict| {
                                        let tasks = conflict
                                            .tasks
                                            .iter()
                                            .map(TaskId::to_string)
                                            .collect::<Vec<_>>()
                                            .join(", ");
                                        format!(
                                            "{} – {} · {:.2}% assigned · Tasks {tasks}",
                                            point(conflict.start),
                                            point(conflict.finish),
                                            conflict.peak_units as f64 / 100.0
                                        )
                                    })
                                    .collect::<Vec<_>>()
                                    .join("\n");
                                let cell = Cell::Display(ui.next_auto_id());
                                table
                                    .row_label(ui, cell, format!("{} conflicts", conflicts.len()))
                                    .on_hover_text(details);
                            } else {
                                table.label(ui, "");
                            }
                            table.label(ui, "");
                            table.label(
                                ui,
                                format!(
                                    "{} total",
                                    WorkDuration::from_minutes(work)
                                        .display_with_units(plan.work_time_units)
                                ),
                            );
                            table.label(
                                ui,
                                format!(
                                    "{} remaining",
                                    WorkDuration::from_minutes(remaining)
                                        .display_with_units(plan.work_time_units)
                                ),
                            );
                            table.label(ui, "");
                            table.label(ui, "");
                            table.label(ui, money(cost, currency));
                            if metric == UsageMetric::ActualCost {
                                table.label(
                                    ui,
                                    money(rows.iter().map(|row| row.actual_cost).sum(), currency),
                                );
                            }
                            for &period in &periods {
                                table.label(
                                    ui,
                                    format!(
                                        "{} total",
                                        resource_period_total(plan, metric, rows, period)
                                    ),
                                );
                            }
                            table.label(ui, "");
                            ui.end_row();
                        }
                        UsageRow::Booking(row) => {
                            let id = row.resource;
                            let resource = &plan.resources.pool[&id];
                            table.begin_row();
                            let index = self
                                .session
                                .task_index(row.task)
                                .expect("scheduled task exists");
                            let mut name = plan.tasks[index].name.clone();
                            if plan.resources.tasks[&row.task]
                                .planning
                                .assignments
                                .get(&id)
                                .is_some_and(|detail| detail.proposed)
                            {
                                name.push_str(" · Proposed");
                            }
                            let task_name = table.indented_row_label(
                                ui,
                                Cell::Booking(row.task, id),
                                RichText::new(name)
                                    .color(Palette::ui(ui).accent)
                                    .underline(),
                                12.0,
                            );
                            if task_name.clicked() {
                                view.selected = Some(id);
                            }
                            if linked_resources.is_none() && task_name.double_clicked() {
                                jump = Some(row.task);
                            }
                            table.label(ui, point(row.start));
                            table.label(ui, point(row.finish));
                            assignment_cells(ui, table, plan, resource, row, currency);
                            if metric == UsageMetric::ActualCost {
                                table.assignment_cost(
                                    ui,
                                    row,
                                    AssignmentField::CompletedActualCost(None),
                                    row.actual_cost,
                                    currency,
                                    row.completed
                                        && !plan.resources.manual_actual_costs
                                        && (row.units.is_some()
                                            || resource.kind != ResourceKind::Work),
                                );
                            }
                            for &period in &periods {
                                if row.units.is_some()
                                    || (resource.kind != ResourceKind::Work
                                        && matches!(
                                            metric,
                                            UsageMetric::Cost | UsageMetric::ActualCost
                                        ))
                                {
                                    usage_day_cell(ui, table, metric, plan, row, period);
                                } else {
                                    table.label(ui, "—");
                                }
                            }
                            table.assignment_contour(ui, plan, row);
                            ui.end_row();
                        }
                    },
                );
                if editable
                    && linked_resources.is_none()
                    && crate::workspace::can_edit_analysis(access)
                    && let Some(at) = view.table.insert_button(ui, 0..display.len())
                {
                    insert_resource = Some(display[at..].iter().find_map(|row| match row {
                        UsageRow::Group(id, _) => Some(*id),
                        _ => None,
                    }));
                }
            }),
            ResourcePage::Graph => return,
        }
        self.finish_usage_clipboard(ui.ctx());
        self.apply_table_actions();
        self.insert_resource_row(ui, insert_resource);
        if let Some(id) = delete_usage_resource
            && self.error.is_none()
            && self.finish_table_edit()
        {
            self.resource_view.dialog = Some(ResourceDialog::Delete(vec![id]));
        }
        if let Some(id) = jump
            && self.error.is_none()
            && self.finish_table_edit()
        {
            self.select(id, true);
            self.view = crate::ScheduleView::Gantt;
        }
    }

    fn insert_resource_row(&mut self, ui: &Ui, insert: Option<Option<ResourceId>>) {
        if let Some(before) = insert
            && self.error.is_none()
            && self.finish_table_edit()
        {
            let table = &mut self.resource_view.table;
            table.start_new();
            table.insert_before = before;
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn show_resource_dialog(&mut self, ctx: &egui::Context, mut dialog: ResourceDialog) {
        if let ResourceDialog::Facilities(draft) = &mut dialog {
            let access = self.project_access();
            let modal = egui::Modal::new(Id::new("facility-reservations")).show(ctx, |ui| {
                ui.set_width(650.0);
                egui::ScrollArea::vertical()
                    .max_height((ctx.screen_rect().height() - 150.0).max(180.0))
                    .show(ui, |ui| {
                        draft.show(ui, &self.session, access.resources.edit, access.tasks.edit)
                    })
                    .inner
            });
            if modal.should_close() || matches!(modal.inner, crate::facility_dialog::Action::Close)
            {
                return;
            }
            if let crate::facility_dialog::Action::Command(command) = modal.inner {
                if self.command(*command) {
                    draft.saved(self.session.plan());
                } else {
                    draft.error = self.error.take();
                }
            }
            self.resource_view.dialog = Some(dialog);
            return;
        }
        if let ResourceDialog::Assign(draft) = &mut dialog
            && let Some(pool) = &mut draft.pool
            && let Some(workspace) = &mut self.workspace
        {
            if let Some(result) = workspace.take_pool_save_result() {
                pool.saving = false;
                match result {
                    Ok(()) => return,
                    Err(error) => pool.save_error = Some(error),
                }
            } else if pool.saving && !workspace.pool_assignment_pending() {
                pool.saving = false;
                pool.save_error = Some("The project changed while assignments were saving. Reopen the assignment dialog to check the current assignments.".into());
            }
        }
        let pool_saving = matches!(&dialog, ResourceDialog::Assign(draft)
            if draft.pool.as_ref().is_some_and(|pool| pool.saving));
        let editor = !matches!(dialog, ResourceDialog::Delete(_) | ResourceDialog::Level(_));
        let mut state = std::mem::take(&mut self.resource_view.editor);
        let plan = self.session.plan();
        let modal = egui::Modal::new(Id::new("resources-dialog")).show(ctx, |ui| {
            ui.set_width(560.0);
            let response = egui::ScrollArea::vertical()
                .max_height((ctx.screen_rect().height() - 175.0).max(180.0))
                .show(ui, |ui| ui.add_enabled_ui(!pool_saving, |ui| match &mut dialog {
                    ResourceDialog::Edit(draft) => {
                        if self.workspace.is_some() {
                            draft.refresh(plan, self.project_access());
                        }
                        let id = draft.resource.id;
                        let mut highlights = DialogHighlights::new(self.workspace.as_ref(), |target| match target {
                            PresenceTarget::Resource { resource, field } if resource == id => field,
                            _ => None,
                        });
                        resource_fields(ui, draft, plan, &mut highlights);
                        draft.command()
                    }
                    ResourceDialog::Delete(ids) => {
                        let resources: Vec<_> = ids.iter().filter_map(|id| plan.resources.pool.get(id)).collect();
                        match resources.as_slice() {
                            [] => return Err("The selected resources have already been removed.".into()),
                            [resource] => {
                                ui.heading(format!("Delete {}?", resource.name));
                            }
                            _ => {
                                ui.heading(format!("Delete {} resources?", resources.len()));
                                for resource in &resources {
                                    ui.label(&resource.name);
                                }
                            }
                        }
                        ui.label("This removes the selected resources from all tasks. You can undo it.");
                        Ok(Command::Batch(resources.iter().map(|resource| Command::RemoveResource(resource.id)).collect()))
                    }
                    ResourceDialog::Assign(draft) => {
                        if self.workspace.is_some() {
                            draft.refresh(plan);
                        }
                        assignment_fields(ui, draft, plan, self)
                    }
                    ResourceDialog::Calendars(draft) => draft.show(ui),
                    ResourceDialog::Status(draft) => draft.show(ui),
                    ResourceDialog::Level(draft) => draft.show(ui, &self.session, self.selected, self.resource_view.selected),
                    ResourceDialog::Facilities(_) => Err("Use the facility reservations dialog.".into()),
                    ResourceDialog::Budget(editor) => {
                        let result = editor.draw(ui, plan);
                        if let Err(error) = &result {
                            ui.colored_label(Palette::ui(ui).critical_text, error);
                        }
                        result.map(Command::SetReportBudget)
                    }
                }).inner).inner;
            ui.separator();
            if let ResourceDialog::Assign(draft) = &dialog
                && let Some(pool) = &draft.pool
            {
                if pool.saving {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Saving assignments from the shared pool");
                    });
                } else if let Some(error) = &pool.save_error {
                    ui.colored_label(Palette::ui(ui).critical_text, error);
                }
            }
            if let ResourceDialog::Assign(draft) = &mut dialog
                && let Some(resource) = draft.missing_actuals
            {
                if let Some((previous, proposed)) = draft.forecast_drop {
                    ui.colored_label(ui.visuals().warn_fg_color, format!(
                        "Forecast falls from {} to {} with missing actual work.",
                        money(previous, &plan.resources.currency), money(proposed, &plan.resources.currency),
                    ));
                }
                if ui.button("Review missing actual work").clicked() {
                    draft.review_actuals = Some(resource);
                }
            }
            let submit = match dialog {
                ResourceDialog::Delete(ref ids) if ids.len() > 1 => "Delete resources",
                ResourceDialog::Delete(_) => "Delete resource",
                ResourceDialog::Level(_) => "Apply leveling",
                ResourceDialog::Budget(_) => "Save budget",
                ResourceDialog::Assign(ref draft) if draft.forecast_drop.is_some() => {
                    "Save with missing actual work"
                }
                _ => "Save changes",
            };
            let writable = match &dialog {
                ResourceDialog::Assign(draft) => !draft.conflict,
                ResourceDialog::Edit(draft) => draft.shared_error.is_none(),
                ResourceDialog::Budget(_) | ResourceDialog::Level(_) => response.is_ok(),
                _ => true,
            };
            ui.horizontal(|ui| {
                let submit = ui.add_enabled(
                    writable && !pool_saving,
                    egui::Button::new(RichText::new(submit).strong().color(Palette::ui(ui).accent)),
                ).clicked();
                let clear = matches!(dialog, ResourceDialog::Level(_))
                    && ui.add_enabled(plan.has_leveling(), egui::Button::new("Clear leveling")).clicked();
                let cancel = ui.add_enabled(!pool_saving, egui::Button::new("Cancel")).clicked();
                if editor {
                    let dirty = match (&dialog, &response) {
                        (ResourceDialog::Edit(draft), Ok(Command::SaveResource(proposed))) =>
                            proposed != &draft.original,
                        (ResourceDialog::Assign(draft), Ok(Command::SetTaskResources {settings, ..})) =>
                            settings != &draft.original || draft.pool.as_ref().is_some_and(shared_pool::Picker::has_selection),
                        (_, Ok(Command::SetReportBudget(budget))) => budget != &plan.report_budget,
                        (_, Ok(Command::SetCalendars { calendars, active })) =>
                            calendars != &plan.resources.calendars || active != &plan.resources.project_calendar,
                        (_, Ok(Command::SetStatus { date, reschedule })) =>
                            date != &plan.resources.status_date || *reschedule != plan.resources.status_reschedule(),
                        _ => true,
                    };
                    let clean = if matches!(&dialog, ResourceDialog::Edit(draft) if draft.original.id == ResourceId(0)) {
                        "New resource"
                    } else {
                        "Saved to plan"
                    };
                    state.status(ui, dirty, writable && !pool_saving, clean);
                }
                (submit, cancel, clear, response)
            }).inner
        });
        let closing = modal.should_close();
        let (mut submit, mut cancel, clear, response) = modal.inner;
        if editor && !pool_saving {
            match state.finish(ctx, closing) {
                crate::menu::SaveChoice::Save => submit = true,
                crate::menu::SaveChoice::Discard => cancel = true,
                _ => {}
            }
        } else {
            cancel |= closing;
        }
        if !pool_saving && cancel {
            return;
        }
        let action = if clear {
            Some(Ok(Command::LevelResources(false)))
        } else {
            submit.then_some(response)
        };
        if let Some(result) = action {
            match result {
                Ok(command) => {
                    let mut pool_draft = None;
                    if let ResourceDialog::Assign(draft) = &mut dialog
                        && let Some(pool) = &mut draft.pool
                    {
                        let resources = pool.selection();
                        if !resources.is_empty() {
                            pool_draft = Some((draft.task, pool, resources));
                        }
                    }
                    if let Some((task, pool, resources)) = pool_draft {
                        let result = self
                            .session
                            .preview(command)
                            .map_err(|error| error.to_string())
                            .and_then(|(edited, _)| {
                                let workspace = self
                                    .workspace
                                    .as_mut()
                                    .ok_or("The shared project is no longer open.")?;
                                workspace.save_pool_assignments(
                                    ctx,
                                    PoolAssignmentEdit {
                                        edit: EditorEdit {
                                            base: self.saved.clone(),
                                            edited,
                                        },
                                        task,
                                        resources,
                                    },
                                    self.session.plan(),
                                )
                            });
                        match result {
                            Ok(()) => {
                                pool.saving = true;
                                pool.save_error = None;
                            }
                            Err(error) => pool.save_error = Some(error),
                        }
                    } else if self.command(command) {
                        if matches!(dialog, ResourceDialog::Delete(_)) {
                            self.resource_view.selected = None;
                            self.resource_view.table.reset_selection();
                        }
                        return;
                    }
                }
                Err(error) => self.error = Some(error),
            }
        }
        self.resource_view.editor = state;
        self.resource_view.dialog = Some(dialog);
    }
}

impl ResourceView {
    // Header rows and collapsed descendants never occupy a selectable grid index.
    fn sheet_rows(
        &self,
        plan: &Plan,
        project_schedule: &jacaplan_core::Schedule,
    ) -> (
        Vec<crate::sheet_view::GroupedRow<ResourceId>>,
        Vec<ResourceId>,
    ) {
        let schedule = &project_schedule.resources;
        let rows = plan.resource_sheet_view.resource_rows(
            plan,
            project_schedule,
            chrono::Local::now().date_naive(),
        );
        let groups = crate::sheet_view::grouped_rows(
            rows.into_iter().map(|id| {
                (
                    id,
                    plan.resource_sheet_view
                        .resource_groups(plan, project_schedule, id),
                    Some(
                        schedule
                            .assignments
                            .get(&id)
                            .into_iter()
                            .flatten()
                            .map(|row| row.work.minutes())
                            .sum(),
                    ),
                )
            }),
            &self.sheet_collapsed,
        );
        let visible = groups
            .iter()
            .filter_map(|entry| match entry {
                crate::sheet_view::GroupedRow::Data(id) => Some(*id),
                _ => None,
            })
            .collect();
        (groups, visible)
    }

    pub(super) fn visible_resources(&self, session: &jacaplan_core::Session) -> Vec<ResourceId> {
        self.sheet_rows(session.plan(), session.schedule()).1
    }
}

fn draw_resource_grid(
    ui: &mut Ui,
    view: &mut ResourceView,
    plan: &Plan,
    project_schedule: &jacaplan_core::Schedule,
    can_reorder: bool,
) -> (
    Option<crate::sheet_view::GroupKey>,
    Option<crate::table::reorder::Drop<ResourceId>>,
    Option<Option<ResourceId>>,
) {
    let mut toggle_group = None;
    let mut drop = None;
    let mut insert = None;
    let manual_order = plan.resource_sheet_view.grouping_fields().next().is_none()
        && plan.resource_sheet_view.sort.is_empty();
    let gutter = crate::table::reorder::HANDLE_WIDTH;
    let schedule = &project_schedule.resources;
    let (groups, rows) = view.sheet_rows(plan, project_schedule);
    let custom = plan
        .custom_fields_for(FieldScope::Resource)
        .collect::<Vec<_>>();
    let headers: Vec<_> = [
        "Name",
        "Type",
        "Group",
        "Material unit",
        "Max units",
        "Standard rate",
        "Overtime rate",
        "Cost per use",
        "Accrual",
        "Base calendar",
    ]
    .into_iter()
    .zip(crate::resource_cells::SHEET_WIDTHS)
    .enumerate()
    .map(|(index, (label, width))| (egui::Id::new(("resource-field", index)), label, width))
    .chain(custom.iter().map(|(id, field)| {
        (
            egui::Id::new(("resource-custom-field", id)),
            field.definition.name.as_str(),
            136.0,
        )
    }))
    .collect();
    view.table.sheet = true;
    crate::table::sheet_scroll(
        ui,
        egui::ScrollArea::horizontal()
            .id_salt("resource-sheet-columns")
            .auto_shrink([false, false])
            .animated(!view.table.creating_resource()),
        |ui| {
            let (headers, _) = crate::table::resizable_header_with_gutter(
                ui,
                "resource-sheet-widths",
                headers.iter().copied(),
                None,
                gutter,
            );
            let width = headers.iter().map(|(_, width)| width).sum::<f32>() + gutter;
            ui.set_min_width(width);
            egui::ScrollArea::vertical()
                .id_salt("resource-sheet-rows")
                .auto_shrink([false, false])
                .animated(!view.table.creating_resource())
                .show(ui, |ui| {
                    let mut move_rows = crate::table::reorder::Drag::new(ui, "resource-reorder");
                    let bounds = egui::Rect::from_x_y_ranges(
                        ui.next_widget_position().x..=ui.next_widget_position().x + width,
                        ui.clip_rect().y_range(),
                    );
                    view.table
                        .sheet_body(ui, "resource-sheet", &headers, gutter, |table, ui| {
                            let mut index = 0;
                            let mut entry_shown = false;
                            let new_resource = |table: &mut TableEdits, ui: &mut Ui| {
                                table.resource_row = None;
                                table.begin_placeholder();
                                table.row_gutter(ui);
                                table.cell(
                                    ui,
                                    Cell::NewResource,
                                    String::new(),
                                    RichText::new("New resource name").weak().italics(),
                                );
                                let kind = view.new_kind.to_string();
                                table.cell_with_options(
                                    ui,
                                    Cell::NewResourceKind,
                                    kind.clone(),
                                    kind,
                                    None,
                                    &ResourceKind::ALL.map(|kind| kind.to_string()),
                                );
                                for _ in 2..headers.len() {
                                    table.label(ui, "");
                                }
                                ui.end_row();
                            };
                            for entry in groups {
                                let id = match entry {
                                    crate::sheet_view::GroupedRow::Data(id) => id,
                                    crate::sheet_view::GroupedRow::Group {
                                        key,
                                        label,
                                        count,
                                        work,
                                    } => {
                                        let collapsed = view.sheet_collapsed.contains(&key);
                                        let indent = "   ".repeat(key.len() - 1);
                                        let sign = if collapsed { "▸" } else { "▾" };
                                        ui.allocate_space(egui::vec2(gutter, 28.0));
                                        let name = RichText::new(format!("{indent}{sign} {label}"))
                                            .strong();
                                        let labels = [
                                            name,
                                            RichText::new(format!("{count} resources")).strong(),
                                            RichText::new(format!(
                                                "{} work",
                                                WorkDuration::from_minutes(work)
                                                    .display_with_units(plan.work_time_units)
                                            ))
                                            .strong(),
                                        ];
                                        for (field, &(_, width)) in headers.iter().enumerate() {
                                            let (rect, _) = ui.allocate_exact_size(
                                                egui::vec2(width, 28.0),
                                                egui::Sense::hover(),
                                            );
                                            if let Some(text) = labels.get(field) {
                                                let rect = rect.translate(egui::vec2(
                                                    headers.layout.offset(field),
                                                    0.0,
                                                ));
                                                let mut cell = ui.new_child(
                                                    egui::UiBuilder::new().max_rect(rect).layout(
                                                        egui::Layout::left_to_right(
                                                            egui::Align::Center,
                                                        ),
                                                    ),
                                                );
                                                let label =
                                                    egui::Label::new(text.clone()).truncate();
                                                if field == 0 {
                                                    if cell
                                                        .add(label.sense(egui::Sense::click()))
                                                        .clicked()
                                                    {
                                                        toggle_group = Some(key.clone());
                                                    }
                                                } else {
                                                    cell.add(label);
                                                }
                                            }
                                        }
                                        ui.end_row();
                                        continue;
                                    }
                                };
                                if table.insert_before == Some(id) {
                                    new_resource(table, ui);
                                    entry_shown = true;
                                }
                                let resource = &plan.resources.pool[&id];
                                table.begin_row();
                                let handle = table.row_gutter(ui);
                                if can_reorder {
                                    move_rows.handle(
                                        ui,
                                        handle,
                                        id,
                                        format!("Move resource {}", resource.name),
                                        manual_order,
                                        || {
                                            table
                                                .selection()
                                                .filter(|range| {
                                                    (range.first.0..=range.last.0).contains(&index)
                                                })
                                                .map_or_else(Vec::new, |range| {
                                                    rows.iter()
                                                        .skip(range.first.0)
                                                        .take(range.last.0 - range.first.0 + 1)
                                                        .copied()
                                                        .collect()
                                                })
                                        },
                                    );
                                }
                                index += 1;
                                table.resource_row = Some(id);
                                sheet_cells(
                                    ui,
                                    table,
                                    plan,
                                    resource,
                                    schedule.overallocations.contains_key(&id),
                                    &mut view.selected,
                                );
                                for &(field, definition) in &custom {
                                    let calculation =
                                        project_schedule.calculated_custom_value(field, id.0);
                                    let error = calculation
                                        == Some(&jacaplan_core::CalculatedField::OutOfRange);
                                    let text = if error {
                                        "#Error".into()
                                    } else {
                                        project_schedule
                                            .custom_value(plan, field, id.0)
                                            .map(ToString::to_string)
                                            .unwrap_or_default()
                                    };
                                    let label = if error {
                                        RichText::new(&text).color(Palette::ui(ui).critical_text)
                                    } else if definition.definition.indicators.is_some() {
                                        let icon =
                                            project_schedule.custom_indicator(plan, field, id.0);
                                        icon.map_or_else(
                                            || RichText::new(" "),
                                            |icon| {
                                                let (symbol, color) =
                                                    crate::field_indicators::glyph(
                                                        icon,
                                                        Palette::ui(ui),
                                                    );
                                                RichText::new(symbol).size(15.0).color(color)
                                            },
                                        )
                                    } else if text.is_empty() {
                                        RichText::new("—").weak()
                                    } else {
                                        RichText::new(&text)
                                    };
                                    table.cell_with_options(
                                        ui,
                                        if calculation.is_some() {
                                            Cell::CalculatedResourceCustom(id, field)
                                        } else {
                                            Cell::ResourceCustom(id, field)
                                        },
                                        text.clone(),
                                        label,
                                        None,
                                        &crate::table::dropdown::custom_values(plan, field),
                                    );
                                }
                                ui.end_row();
                            }
                            if !entry_shown {
                                new_resource(table, ui);
                            }
                        });
                    if can_reorder && let Some(at) = view.table.insert_button(ui, 0..rows.len()) {
                        insert = Some(rows.get(at).copied());
                    }
                    drop = move_rows.finish(
                        ui,
                        bounds,
                        can_reorder && manual_order,
                        true,
                        |selected, anchor, after, y| {
                            selected
                                .iter()
                                .all(|id| rows.contains(id))
                                .then_some((anchor, after, y))
                        },
                    );
                });
        },
    );
    view.table.sheet = false;
    (toggle_group, drop, insert)
}

fn sheet_cells(
    ui: &mut Ui,
    table: &mut TableEdits,
    plan: &Plan,
    resource: &Resource,
    conflict: bool,
    selected_resource: &mut Option<ResourceId>,
) {
    let id = resource.id;
    let label = if conflict {
        RichText::new(&resource.name).color(ui.visuals().error_fg_color)
    } else {
        RichText::new(&resource.name)
    };
    let label = if *selected_resource == Some(id) {
        label.strong()
    } else {
        label
    };
    if table.cell(
        ui,
        Cell::Resource(id, ResourceField::Name),
        resource.name.clone(),
        label,
    ) {
        *selected_resource = Some(id);
    }
    let kind = resource.kind.to_string();
    if table.cell_with_options(
        ui,
        Cell::ResourceChoice(id, PresenceResourceField::Kind),
        kind.clone(),
        kind,
        None,
        &ResourceKind::ALL.map(|kind| kind.to_string()),
    ) {
        *selected_resource = Some(id);
    }

    for (field, value, enabled) in [
        (ResourceField::Group, &resource.group, true),
        (
            ResourceField::MaterialLabel,
            &resource.material_label,
            resource.kind == ResourceKind::Material,
        ),
    ] {
        if enabled {
            let label = if value.is_empty() { "—" } else { value };
            if table.cell(ui, Cell::Resource(id, field), value.clone(), label) {
                *selected_resource = Some(id);
            }
        } else {
            table.label(ui, "—");
        }
    }

    if resource.kind == ResourceKind::Work {
        let value = format!("{}%", decimal_text(resource.max_units.into(), 2));
        if table.cell(
            ui,
            Cell::Resource(id, ResourceField::MaxUnits),
            value.clone(),
            value,
        ) {
            *selected_resource = Some(id);
        }
    } else {
        table.label(ui, "—");
    }

    for (field, rate, detail, enabled, suffix) in [
        (
            ResourceField::StandardRate,
            resource.standard_rate,
            resource.planning.standard_rate_detail,
            resource.kind != ResourceKind::Cost,
            if resource.kind == ResourceKind::Work {
                "/h"
            } else {
                ""
            },
        ),
        (
            ResourceField::OvertimeRate,
            resource.planning.overtime_rate,
            resource.planning.overtime_rate_detail,
            resource.kind == ResourceKind::Work,
            "/h",
        ),
        (
            ResourceField::CostPerUse,
            resource.cost_per_use,
            Default::default(),
            resource.kind != ResourceKind::Cost,
            "",
        ),
    ] {
        if enabled {
            let edited = rate_text(rate, detail);
            let label = format!("{} {edited}{suffix}", plan.resources.currency);
            if table.cell(ui, Cell::Resource(id, field), edited, label) {
                *selected_resource = Some(id);
            }
        } else {
            table.label(ui, "—");
        }
    }

    let accrual_label = |accrual| match accrual {
        Accrual::Start => "Start",
        Accrual::Prorated => "Prorated",
        Accrual::Finish => "Finish",
    };
    let accrual = accrual_label(resource.planning.accrual);
    if table.cell_with_options(
        ui,
        Cell::ResourceChoice(id, PresenceResourceField::Accrual),
        accrual.into(),
        accrual,
        None,
        &["Start", "Prorated", "Finish"].map(String::from),
    ) {
        *selected_resource = Some(id);
    }
    if resource.kind == ResourceKind::Work {
        let label = resource
            .planning
            .base_calendar
            .as_deref()
            .unwrap_or("Project calendar");
        let options: Vec<_> = std::iter::once("Project calendar".to_owned())
            .chain(plan.resources.calendars.keys().cloned())
            .collect();
        if table.cell_with_options(
            ui,
            Cell::ResourceChoice(id, PresenceResourceField::BaseCalendar),
            label.into(),
            label,
            None,
            &options,
        ) {
            *selected_resource = Some(id);
        }
    } else {
        table.label(ui, "—");
    }
}

fn resource_period_total(
    plan: &Plan,
    metric: UsageMetric,
    rows: &[AssignmentTiming],
    period: Period,
) -> String {
    if matches!(metric, UsageMetric::Cost | UsageMetric::ActualCost) {
        if period.hour.is_some() {
            return "—".into();
        }
        let amount = rows
            .iter()
            .map(|row| {
                let total = period.sum(row);
                if metric == UsageMetric::Cost {
                    total.cost
                } else {
                    total.actual_cost
                }
            })
            .sum();
        return money(amount, &plan.resources.currency);
    }
    let minutes: u64 = rows
        .iter()
        .map(|row| match metric {
            UsageMetric::Work => period.sum(row).work.minutes(),
            UsageMetric::Remaining => period.remaining(row).minutes(),
            UsageMetric::Planned => period.planned(row).minutes(),
            UsageMetric::Actual | UsageMetric::ActualOvertime => {
                let progress = plan.resources.tasks[&row.task]
                    .planning
                    .assignments
                    .get(&row.resource);
                period
                    .posted(progress, metric == UsageMetric::ActualOvertime)
                    .minutes()
            }
            UsageMetric::Overtime => period.sum(row).overtime.minutes(),
            _ => unreachable!("baseline and cost totals use their own data"),
        })
        .sum();
    WorkDuration::from_minutes(minutes)
        .display_with_units(plan.work_time_units)
        .to_string()
}

fn usage_day_cell(
    ui: &mut Ui,
    editor: &mut TableEdits,
    metric: UsageMetric,
    plan: &Plan,
    row: &AssignmentTiming,
    period: Period,
) {
    let currency = &plan.resources.currency;
    let date = period.start;
    let daily = period.sum(row);
    let work_label = |value: WorkDuration| {
        if value.is_zero() {
            "—".into()
        } else {
            value.display_with_units(plan.work_time_units).to_string()
        }
    };
    match metric {
        UsageMetric::Actual | UsageMetric::ActualOvertime => {
            let overtime = metric == UsageMetric::ActualOvertime;
            let details = plan.resources.tasks[&row.task]
                .planning
                .assignments
                .get(&row.resource);
            let value = period.posted(details, overtime);
            if let Some(hour) = period.hour_start() {
                editor.assignment_hour_work(ui, plan, row, hour, value, Some(overtime));
                return;
            }
            if period.scale != Scale::Days {
                editor.label(ui, work_label(value));
                return;
            }
            editor.cell(
                ui,
                Cell::Assignment(
                    row.task,
                    row.resource,
                    AssignmentField::Actual(date, overtime),
                ),
                if value.is_zero() {
                    String::new()
                } else {
                    value.display_with_units(plan.work_time_units).to_string()
                },
                work_label(value),
            );
        }
        UsageMetric::Cost => editor.label(
            ui,
            if daily.cost == 0 {
                "—".into()
            } else {
                money(daily.cost, currency)
            },
        ),
        UsageMetric::ActualCost => {
            if period.hour.is_some() {
                editor.label(ui, "—");
                return;
            }
            let manual = plan.resources.manual_actual_costs;
            let field = if manual {
                AssignmentField::ActualCost(Some(date))
            } else {
                AssignmentField::CompletedActualCost(Some(date))
            };
            editor.assignment_cost(
                ui,
                row,
                field,
                daily.actual_cost,
                currency,
                (manual || row.completed) && period.scale == Scale::Days,
            );
        }
        UsageMetric::Planned if period.hour.is_some() => {
            if let Some(hour) = period.hour_start() {
                editor.assignment_hour_work(ui, plan, row, hour, period.planned(row), None);
            }
        }
        UsageMetric::Planned if period.planned_editable() => {
            editor.assignment_planned_work(ui, plan, row, date, period.days() as u16)
        }
        UsageMetric::Planned => editor.label(ui, work_label(period.planned(row))),
        UsageMetric::Work => editor.label(ui, work_label(daily.work)),
        UsageMetric::Remaining => editor.label(ui, work_label(period.remaining(row))),
        UsageMetric::Overtime => editor.label(ui, work_label(daily.overtime)),
        UsageMetric::BaselineWork | UsageMetric::BaselineCost => {
            unreachable!("comparison uses saved periods")
        }
    }
}

fn assignment_cells(
    ui: &mut Ui,
    editor: &mut TableEdits,
    plan: &Plan,
    resource: &Resource,
    row: &AssignmentTiming,
    currency: &str,
) {
    let amount = plan.resources.tasks[&row.task].assignments[&resource.id];
    let progress = plan.resources.tasks[&row.task]
        .planning
        .assignments
        .get(&resource.id);
    let target = |field| Cell::Assignment(row.task, resource.id, field);
    match amount {
        AssignmentAmount::WorkUnits(_) if row.units.is_none() => {
            editor.label(ui, "Responsible");
        }
        AssignmentAmount::WorkUnits(units) => {
            let value = format!("{}%", decimal_text(units.into(), 2));
            let label = row
                .units
                .filter(|&effective| effective != u64::from(units))
                .map_or_else(
                    || value.clone(),
                    |effective| format!("{value} ({}% scheduled)", decimal_text(effective, 2)),
                );
            editor.cell(ui, target(AssignmentField::Amount), value, label);
        }
        AssignmentAmount::MaterialQuantity(quantity)
        | AssignmentAmount::MaterialPerDay(quantity) => {
            let per_day = if matches!(amount, AssignmentAmount::MaterialPerDay(_)) {
                "/d"
            } else {
                ""
            };
            let quantity = decimal_text(quantity.into(), 3);
            editor.cell(
                ui,
                target(AssignmentField::Amount),
                format!("{quantity}{per_day}"),
                format!("{quantity} {}{per_day}", resource.material_label),
            );
        }
        AssignmentAmount::Cost(_) => {
            editor.label(ui, "—");
        }
    }
    if row.units.is_some() {
        let remaining = progress
            .and_then(|progress| progress.remaining)
            .unwrap_or(row.remaining_work);
        let shown = remaining
            .display_with_units(plan.work_time_units)
            .to_string();
        editor.cell(ui, target(AssignmentField::Remaining), shown.clone(), shown);
        let overtime = progress
            .map_or(WorkDuration::ZERO, |progress| progress.overtime)
            .display_with_units(plan.work_time_units)
            .to_string();
        editor.cell(
            ui,
            target(AssignmentField::Overtime),
            overtime.clone(),
            overtime,
        );
    } else {
        editor.label(ui, "—");
        editor.label(ui, "—");
    }
    if row.units.is_some() || resource.kind == ResourceKind::Material {
        let value = format!(
            "{:?}",
            progress.map_or(RateTable::A, |detail| detail.rate_table)
        );
        editor.cell_with_options(
            ui,
            target(AssignmentField::RateTable),
            value.clone(),
            value,
            None,
            &RateTable::ALL.map(|table| format!("{table:?}")),
        );
    } else {
        editor.label(ui, "—");
    }
    if let AssignmentAmount::Cost(cents) = amount {
        editor.cell(
            ui,
            target(AssignmentField::Amount),
            decimal_text(cents, 2),
            money(cents.into(), currency),
        );
    } else {
        editor.label(ui, money(row.cost, currency));
    }
}

fn resource_fields(
    ui: &mut Ui,
    draft: &mut ResourceDraft,
    plan: &Plan,
    highlights: &mut DialogHighlights<'_, PresenceResourceField>,
) {
    use PresenceResourceField as Field;
    let resource = &mut draft.resource;
    ui.heading(if resource.id == ResourceId(0) {
        "Add resource"
    } else {
        "Edit resource"
    });
    if let Some(error) = &draft.shared_error {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
    egui::Grid::new("resource-fields")
        .spacing([18.0, 8.0])
        .show(ui, |ui| {
            ui.label("Name");
            highlights.field(Field::Name, ui.text_edit_singleline(&mut resource.name));
            ui.end_row();
            ui.label("Type");
            let kind = crate::menu::combo("resource-kind")
                .selected_text(resource.kind.to_string())
                .show_ui(ui, |ui| {
                    for kind in ResourceKind::ALL {
                        if ui
                            .selectable_value(&mut resource.kind, kind, kind.to_string())
                            .changed()
                        {
                            set_kind(resource, kind);
                            draft.details = ResourceDetails::new(resource);
                        }
                    }
                })
                .response;
            highlights.field(Field::Kind, kind);
            ui.end_row();
            ui.label("Group");
            highlights.field(Field::Group, ui.text_edit_singleline(&mut resource.group));
            ui.end_row();
            ui.label("Budget");
            ui.checkbox(&mut resource.budget, "Project summary only");
            ui.end_row();
            if resource.kind == ResourceKind::Work {
                ui.label("Max units");
                let mut units = u64::from(resource.max_units);
                highlights.field(
                    Field::MaxUnits,
                    decimal(ui, &mut units, 100, 2, 0, 10_000_000, "%"),
                );
                resource.max_units = units as u32;
                ui.end_row();
            }
            if resource.kind == ResourceKind::Material {
                ui.label("Material unit");
                highlights.field(
                    Field::MaterialLabel,
                    ui.text_edit_singleline(&mut resource.material_label)
                        .on_hover_text("For example, boxes or tonnes"),
                );
                ui.end_row();
            }
            if resource.kind != ResourceKind::Cost {
                ui.label(if resource.kind == ResourceKind::Work {
                    "Standard hourly rate"
                } else {
                    "Standard rate per unit"
                });
                highlights.field(
                    Field::StandardRate,
                    rate_decimal(
                        ui,
                        &mut resource.standard_rate,
                        &mut resource.planning.standard_rate_detail,
                        &format!(" {}", plan.resources.currency),
                    ),
                );
                ui.end_row();
                ui.label("Cost per use");
                highlights.field(
                    Field::CostPerUse,
                    decimal(
                        ui,
                        &mut resource.cost_per_use,
                        100,
                        2,
                        0,
                        1_000_000_000_000,
                        &format!(" {}", plan.resources.currency),
                    ),
                );
                ui.end_row();
            }
        });
    if resource.kind == ResourceKind::Work {
        ui.separator();
        let mut custom = resource.calendar.is_some();
        if ui.checkbox(&mut custom, "Custom availability").changed() {
            resource.calendar = custom.then(|| Calendar {
                working_week: plan.calendar.working_week,
                holidays: BTreeMap::new(),
            });
        }
        if let Some(calendar) = &mut resource.calendar {
            ui.label("Availability within the project calendar");
            ui.horizontal(|ui| {
                for (working, label) in calendar
                    .working_week
                    .iter_mut()
                    .zip(["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"])
                {
                    ui.checkbox(working, label);
                }
            });
            let mut remove = None;
            for (index, (date, name)) in draft.holidays.iter_mut().enumerate() {
                ui.push_id(index, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(date)
                                .hint_text("YYYY-MM-DD")
                                .desired_width(110.0),
                        );
                        ui.add(
                            egui::TextEdit::singleline(name)
                                .hint_text("Exception name")
                                .desired_width(210.0),
                        );
                        if ui.button("Remove").clicked() {
                            remove = Some(index);
                        }
                    })
                });
            }
            if let Some(index) = remove {
                draft.holidays.remove(index);
            }
            if ui.button("+ Exception").clicked() {
                draft.holidays.push((String::new(), String::new()));
            }
        }
    }
    draft.details.show(ui, resource, plan, highlights);
    draft.focused_field = highlights.focused;
}

fn assignment_clipboard_value(amount: AssignmentAmount) -> String {
    match amount {
        AssignmentAmount::WorkUnits(value) => format!("{}%", decimal_text(value.into(), 2)),
        AssignmentAmount::MaterialQuantity(value) => decimal_text(value.into(), 3),
        AssignmentAmount::MaterialPerDay(value) => format!("{}/d", decimal_text(value.into(), 3)),
        AssignmentAmount::Cost(value) => decimal_text(value, 2),
    }
}

fn paste_assignments(
    plan: &Plan,
    assignments: &BTreeMap<ResourceId, AssignmentAmount>,
    keys: &[ResourceId],
    milestone: bool,
    paste: &crate::table_keys::GridPaste,
) -> Result<BTreeMap<ResourceId, AssignmentAmount>, String> {
    let mut rows: Vec<_> = keys.iter().map(|id| (*id, assignments[id])).collect();
    for (position @ (row, column), text) in paste.cells() {
        let locate = |error| crate::table_keys::location(position, error);
        let (id, amount) = rows
            .get_mut(row)
            .ok_or_else(|| locate("Add an assignment row first."))?;
        let text = text.trim();
        match column {
            0 => {
                let mut matches = plan.resources.pool.values().filter(|resource| {
                    !resource.budget
                        && (resource.name.eq_ignore_ascii_case(text)
                            || text.strip_prefix('#').is_some_and(|value| {
                                value.parse::<u32>().ok() == Some(resource.id.0)
                            }))
                });
                let resource = matches
                    .next()
                    .ok_or_else(|| locate("Choose an available resource."))?;
                if matches.next().is_some() {
                    return Err(locate("More than one resource has this name. Use its #ID."));
                }
                *id = resource.id;
                if amount.kind() != resource.kind {
                    *amount = AssignmentAmount::for_resource(resource);
                }
            }
            1 if milestone && amount.kind() == ResourceKind::Work => {
                return Err(locate("Milestone owners have no assignment units."));
            }
            1 => {
                *amount = crate::resource_cells::parse_assignment_amount(*amount, text)
                    .map_err(|error| crate::table_keys::location(position, error))?;
            }
            2 if text.is_empty() => {}
            _ => return Err(locate("This cell is read-only.")),
        }
    }
    let proposed: BTreeMap<_, _> = rows.into_iter().collect();
    if proposed.len() != keys.len() {
        return Err("Each resource can be assigned to this task only once.".into());
    }
    Ok(proposed)
}

fn assignment_fields(
    ui: &mut Ui,
    draft: &mut AssignmentDraft,
    plan: &Plan,
    app: &App,
) -> Result<Command, String> {
    draft.focused_assignment = None;
    draft.missing_actuals = None;
    draft.forecast_drop = None;
    let Some(index) = plan.index(draft.task) else {
        draft.conflict = true;
        ui.heading("Assign resources");
        ui.label("The task was removed while you were editing.");
        return Err("The task has been removed.".into());
    };
    let task = &plan.tasks[index];
    let mut highlights = DialogHighlights::new(app.workspace.as_ref(), |target| match target {
        PresenceTarget::Assignment {
            task: id,
            resource,
            field: AssignmentField::Amount,
        } if id == task.id => Some(resource),
        _ => None,
    });
    let schedule = app.session.schedule();
    let series = plan.recurring_tasks.get(&task.id);
    let milestone = series.map_or(task.duration.is_zero(), |series| {
        series.recurrence.duration.length.is_zero()
    });
    ui.heading("Assign resources");
    ui.label(RichText::new(&task.name).strong());
    if draft.conflict {
        ui.colored_label(
            ui.visuals().error_fg_color,
            "A collaborator changed an assignment field you edited. Reopen Assign Resources to see the shared values.",
        );
    }
    if series.is_some() {
        ui.label(RichText::new("Applies to occurrences that have yet to start.").weak());
    } else if !milestone {
        ui.horizontal(|ui| {
            crate::menu::combo("task-type")
                .selected_text(draft.settings.task_type.to_string())
                .show_ui(ui, |ui| {
                    for kind in TaskType::ALL {
                        ui.selectable_value(&mut draft.settings.task_type, kind, kind.to_string());
                    }
                });
            if draft.settings.task_type == TaskType::FixedWork {
                draft.settings.effort_driven = true;
            }
            ui.add_enabled(
                draft.settings.task_type != TaskType::FixedWork,
                egui::Checkbox::new(&mut draft.settings.effort_driven, "Effort driven"),
            );
        });
    }
    let assigned = &mut draft.settings.assignments;
    let candidates: Vec<_> = plan
        .resources
        .pool
        .values()
        .filter(|resource| !resource.budget && !assigned.contains_key(&resource.id))
        .collect();
    let mut remove = None;
    let mut replace = None;
    if candidates.is_empty()
        || assigned.is_empty()
        || draft.insert_at.is_some()
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        draft.insert_at = None;
    }
    if !assigned.is_empty() {
        // The plan keys assignments by resource. Keep the chosen row order in the dialog.
        let keys = &mut draft.row_order;
        keys.retain(|id| assigned.contains_key(id));
        let known: std::collections::BTreeSet<_> = keys.iter().copied().collect();
        keys.extend(assigned.keys().copied().filter(|id| !known.contains(id)));
        let mut rows: Vec<_> = keys.iter().copied().map(Some).collect();
        if let Some(at) = draft.insert_at {
            rows.insert(at.min(rows.len()), None);
        }
        let mut added = None;
        let columns = [("Resource", 202.0), ("Assignment", 234.0), ("", 88.0)];
        let grid = crate::table::show_grid(
            ui,
            "assignment-fields",
            &columns,
            &rows,
            |&id| id,
            crate::table::TableLayout {
                max_height: 350.0,
                ..Default::default()
            },
            |row, &id| {
                let Some(id) = id else {
                    row.widget(|ui, _| {
                        crate::menu::combo("insert-assignment")
                            .width(ui.available_width())
                            .selected_text("Choose resource")
                            .show_ui(ui, |ui| {
                                for resource in &candidates {
                                    if ui.button(&resource.name).clicked() {
                                        added = Some((
                                            resource.id,
                                            AssignmentAmount::for_resource(resource),
                                        ));
                                        ui.close();
                                    }
                                }
                            });
                    });
                    row.text("");
                    row.widget(|ui, _| {
                        if ui.button("Cancel row").clicked() {
                            draft.insert_at = None;
                        }
                    });
                    return;
                };
                if !candidates.is_empty() && draft.insert_at.is_none() {
                    row.allow_insertion();
                }
                let amount = assigned.get_mut(&id).expect("assignment exists");
                if let Some(resource) = plan.resources.pool.get(&id) {
                    row.widget_value(&resource.name, |ui, _| {
                        crate::menu::combo(("replace", id))
                            .width(ui.available_width())
                            .truncate()
                            .selected_text(&resource.name)
                            .show_ui(ui, |ui| {
                                for candidate in &candidates {
                                    if ui.button(&candidate.name).clicked() {
                                        replace = Some((
                                            id,
                                            candidate.id,
                                            if candidate.kind == amount.kind() {
                                                *amount
                                            } else {
                                                AssignmentAmount::for_resource(candidate)
                                            },
                                        ));
                                        ui.close();
                                    }
                                }
                            });
                    });
                    row.widget_value(assignment_clipboard_value(*amount), |ui, _| match amount {
                        AssignmentAmount::WorkUnits(_) if milestone => {
                            ui.label("Responsible (no work)");
                        }
                        AssignmentAmount::WorkUnits(units) => {
                            let mut value = u64::from(*units);
                            highlights
                                .field(id, decimal(ui, &mut value, 100, 2, 1, 10_000_000, "%"));
                            *units = value as u32;
                        }
                        AssignmentAmount::MaterialQuantity(_)
                        | AssignmentAmount::MaterialPerDay(_) => {
                            let mut per_day = matches!(amount, AssignmentAmount::MaterialPerDay(_));
                            let mut quantity = match amount {
                                AssignmentAmount::MaterialQuantity(quantity)
                                | AssignmentAmount::MaterialPerDay(quantity) => {
                                    u64::from(*quantity)
                                }
                                _ => unreachable!(),
                            };
                            highlights.field(
                                id,
                                decimal(
                                    ui,
                                    &mut quantity,
                                    u64::from(MATERIAL_UNIT),
                                    3,
                                    1,
                                    u64::from(u32::MAX),
                                    "",
                                ),
                            );
                            if !resource.material_label.is_empty() {
                                ui.label(&resource.material_label);
                            }
                            highlights.field(id, ui.checkbox(&mut per_day, "Per day"));
                            *amount = if per_day {
                                AssignmentAmount::MaterialPerDay(quantity as u32)
                            } else {
                                AssignmentAmount::MaterialQuantity(quantity as u32)
                            };
                        }
                        AssignmentAmount::Cost(cost) => {
                            highlights.field(
                                id,
                                decimal(
                                    ui,
                                    cost,
                                    100,
                                    2,
                                    0,
                                    1_000_000_000_000,
                                    &format!(" {}", plan.resources.currency),
                                ),
                            );
                        }
                    });
                } else {
                    row.text(format!("Removed resource #{id}"));
                    row.text("Unavailable");
                }
                row.widget(|ui, _| {
                    if ui.button("Remove").clicked() {
                        remove = Some(id);
                    }
                });
            },
        );
        crate::table::apply_paste(ui, ("assignment-fields", draft.task), grid.paste, |paste| {
            if draft.insert_at.is_some() {
                return Err("Choose a resource or cancel the new row before pasting.".into());
            }
            let proposed = paste_assignments(plan, assigned, keys, milestone, &paste)?;
            *assigned = proposed;
            Ok(())
        });
        if let Some(at) = grid.insert {
            draft.insert_at = Some(at);
            ui.ctx().request_repaint();
        }
        if let Some((id, amount)) = added
            && let Some(at) = draft.insert_at.take()
        {
            assigned.insert(id, amount);
            keys.insert(at.min(keys.len()), id);
        }
    }
    draft.focused_assignment = highlights.focused;
    if let Some(id) = remove {
        assigned.remove(&id);
    }
    if let Some((old, id, amount)) = replace {
        if let Some(key) = draft.row_order.iter_mut().find(|key| **key == old) {
            *key = id;
        }
        assigned.remove(&old);
        assigned.insert(id, amount);
    }
    if let Some(pool) = &mut draft.pool {
        pool.show_selections(ui);
    }
    crate::menu::combo("add-assignment")
        .accessible_name("+ Assign resource")
        .selected_text("+ Assign resource")
        .show_ui(ui, |ui| {
            for resource in candidates {
                if !resource.budget
                    && !assigned.contains_key(&resource.id)
                    && ui.button(&resource.name).clicked()
                {
                    assigned.insert(resource.id, AssignmentAmount::for_resource(resource));
                    ui.close();
                }
            }
            if let Some(pool) = &mut draft.pool
                && let Some(workspace) = &app.workspace
            {
                pool.update(ui, workspace);
                pool.choices(ui);
            }
        });
    if plan.resources.pool.is_empty()
        && draft
            .pool
            .as_ref()
            .is_none_or(shared_pool::Picker::catalog_empty)
    {
        if app.workspace.is_some() {
            ui.label("No resources are available. Ask an administrator to add a resource to the team pool.");
        } else {
            ui.label("Create resources in the resource sheet first.");
        }
    }
    let mut settings = draft.settings.clone();
    if series.is_none() {
        settings.planning = draft.details.show(
            ui,
            plan,
            settings.assignments.keys().copied().filter(|id| {
                !milestone
                    || plan
                        .resources
                        .pool
                        .get(id)
                        .is_some_and(|r| r.kind != ResourceKind::Work)
            }),
            draft.review_actuals.take(),
        )?;
    }
    if series.is_none()
        && !milestone
        && (settings.work_resources().next().is_some()
            || draft
                .pool
                .as_ref()
                .is_some_and(shared_pool::Picker::has_selected_work))
    {
        let current = schedule
            .resources
            .task_totals
            .get(&task.id)
            .map_or("Calculated".into(), |total| {
                total.0.display_with_units(draft.details.units).to_string()
            });
        ui.horizontal(|ui| {
            ui.label("Total work");
            ui.add(
                egui::TextEdit::singleline(&mut draft.work)
                    .hint_text(current)
                    .desired_width(115.0),
            );
            ui.label("e.g. 12h or 2d");
        });
        settings.work = if draft.work.trim().is_empty() {
            None
        } else {
            Some(crate::parse_duration(&draft.work, draft.details.units)?)
        };
    } else {
        settings.work = None;
    }
    if draft.conflict {
        return Err("Someone changed the same assignment settings.".into());
    }
    let command = Command::SetTaskResources {
        id: task.id,
        settings,
    };
    if draft
        .pool
        .as_ref()
        .is_some_and(shared_pool::Picker::has_selection)
    {
        ui.label("The schedule and costs recalculate when the shared assignments are saved.");
        return Ok(command);
    }
    match app.session.preview(command.clone()) {
        Ok((proposed, preview)) => {
            let timing = &preview.rows[index];
            let (work, cost) = preview
                .resources
                .task_totals
                .get(&task.id)
                .copied()
                .unwrap_or_default();
            ui.separator();
            ui.label(format!(
                "{} – {}   ·   {} duration",
                point(timing.start),
                point(timing.finish),
                timing
                    .duration_input()
                    .display_with_units(plan.work_time_units)
            ));
            ui.label(format!(
                "{} work   ·   {}",
                work.display_with_units(plan.work_time_units),
                money(cost, &plan.resources.currency)
            ));
            if let Some(progress) = preview.resources.task_progress.get(&task.id) {
                let currency = &plan.resources.currency;
                let prior_cost = schedule
                    .resources
                    .task_totals
                    .get(&task.id)
                    .map_or(0, |totals| totals.1);
                let prior = schedule
                    .resources
                    .task_progress
                    .get(&task.id)
                    .copied()
                    .unwrap_or_default();
                ui.label(format!(
                    "Remaining work {} → {}   ·   Remaining cost {} → {}",
                    prior.remaining_work,
                    progress.remaining_work,
                    money(prior_cost.saturating_sub(prior.actual_cost), currency),
                    money(cost.saturating_sub(progress.actual_cost), currency),
                ));
                ui.label(format!(
                    "Actual cost {} → {}   ·   Forecast cost {} → {}",
                    money(prior.actual_cost, currency),
                    money(progress.actual_cost, currency),
                    money(prior_cost, currency),
                    money(cost, currency),
                ));
                let total = progress.actual_work.minutes() + progress.remaining_work.minutes();
                let percent = (progress.actual_work.minutes() * 100)
                    .checked_div(total)
                    .unwrap_or(0);
                ui.label(format!(
                    "{} actual work · {} remaining · {percent}% work complete · {} actual cost",
                    progress.actual_work,
                    progress.remaining_work,
                    money(progress.actual_cost, &plan.resources.currency)
                ));
                if (timing.percent_complete > 0 || timing.actual_start.is_some())
                    && let Some(settings) = proposed.resources.tasks.get(&task.id)
                {
                    let missing: Vec<_> = settings
                        .work_resources()
                        .filter_map(|(resource, units)| {
                            (units > 0
                                && settings.planning.assignments.get(&resource).is_none_or(
                                    |actuals| {
                                        actuals.actual.is_empty() && !actuals.confirmed_zero_work
                                    },
                                ))
                            .then_some(resource)
                        })
                        .collect();
                    if let Some(&first) = missing.first() {
                        draft.missing_actuals = Some(first);
                        if cost < prior_cost {
                            draft.forecast_drop = Some((prior_cost, cost));
                        }
                        let names = missing
                            .iter()
                            .map(|resource| plan.resources.pool[resource].name.as_str())
                            .collect::<Vec<_>>()
                            .join(", ");
                        ui.colored_label(ui.visuals().warn_fg_color, format!("Actual work is missing for {names}. Post dated work or confirm zero work for the assignment."));
                    }
                }
            }
            if timing.actual_start.is_some() {
                ui.label(format!(
                    "{}% duration complete · {} remaining duration",
                    timing.percent_complete, timing.remaining_duration
                ));
            }
            if let Some(start) = timing.actual_start {
                ui.label(format!("Actual start {}", point(start)));
            }
            if let Some(finish) = timing.actual_finish {
                ui.label(format!("Actual finish {}", point(finish)));
            }
            if let Some(start) = timing.remaining_start {
                ui.label(format!("Remaining work starts {}", point(start)));
            }
        }
        Err(error) => {
            ui.label(RichText::new(error.to_string()).color(ui.visuals().error_fg_color));
        }
    }
    Ok(command)
}

#[cfg(test)]
mod assignment_draft_tests {
    use super::*;

    #[test]
    fn progress_previews_the_forecast_loss_until_actual_work_is_reconciled() {
        let mut app = App::new();
        let start = NaiveDate::from_ymd_opt(2027, 1, 11).unwrap();
        app.session = jacaplan_core::Session::new(Plan::new("Harborlight", start)).unwrap();
        let task = app
            .session
            .execute(Command::Add {
                after: None,
                name: "Mission scope and warehouse walk-through".into(),
                duration: "15d".parse().unwrap(),
                predecessors: vec![],
            })
            .unwrap()
            .unwrap();
        let mut settings = TaskResources::default();
        for (index, rate) in [13_500, 12_800, 10_400].into_iter().enumerate() {
            let id = app.session.next_resource_id();
            let mut resource =
                Resource::new(ResourceId(0), format!("Worker {index}"), ResourceKind::Work);
            resource.standard_rate = rate;
            app.session
                .execute(Command::SaveResource(resource))
                .unwrap();
            settings
                .assignments
                .insert(id, AssignmentAmount::WorkUnits(5000));
        }
        app.session
            .execute(Command::SetTaskResources {
                id: task,
                settings: settings.clone(),
            })
            .unwrap();

        let preview = |settings| {
            let mut draft =
                AssignmentDraft::new(task, settings, app.session.plan().work_time_units);
            let ctx = egui::Context::default();
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    assignment_fields(ui, &mut draft, app.session.plan(), &app).unwrap();
                });
            });
            draft
        };
        settings.planning.actual_start = Some(start.and_hms_opt(8, 0, 0).unwrap());
        settings.planning.actual_finish = Some(
            NaiveDate::from_ymd_opt(2027, 1, 29)
                .unwrap()
                .and_hms_opt(17, 0, 0)
                .unwrap(),
        );
        assert_eq!(
            preview(settings.clone()).forecast_drop,
            Some((2_202_000, 0))
        );
        settings.planning.actual_finish = None;
        settings.planning.percent_complete = Some(50);
        assert!(preview(settings.clone()).forecast_drop.is_some());
        for id in settings.assignments.keys() {
            settings
                .planning
                .assignments
                .entry(*id)
                .or_default()
                .confirmed_zero_work = true;
        }
        let persisted: TaskResources =
            serde_json::from_value(serde_json::to_value(settings).unwrap()).unwrap();
        assert!(preview(persisted).missing_actuals.is_none());
        assert_eq!(
            app.session.schedule().resources.task_totals[&task].1,
            2_202_000
        );
    }

    #[test]
    fn concurrent_amount_changes_keep_the_draft_until_resolved() {
        let task = TaskId(1);
        let resource = ResourceId(1);
        let mut base = TaskResources::default();
        base.assignments
            .insert(resource, AssignmentAmount::WorkUnits(10_000));
        let mut draft = AssignmentDraft::new(task, base.clone(), Default::default());
        draft
            .settings
            .assignments
            .insert(resource, AssignmentAmount::WorkUnits(8_000));
        let mut current = Plan::new("Shared project", Default::default());
        base.assignments
            .insert(resource, AssignmentAmount::WorkUnits(6_000));
        current.resources.tasks.insert(task, base);

        draft.refresh(&current);
        assert!(draft.conflict);
        assert_eq!(
            draft.settings.assignments[&resource],
            AssignmentAmount::WorkUnits(8_000)
        );
        draft
            .settings
            .assignments
            .insert(resource, AssignmentAmount::WorkUnits(6_000));
        draft.refresh(&current);
        assert!(!draft.conflict);
    }
}
