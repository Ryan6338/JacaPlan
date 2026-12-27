use crate::{
    App,
    baseline_usage::{self, Comparison, SavedMetric},
    menu,
    resource_cells::{AssignmentField, Cell, TableEdits, TaskField},
    usage_range::{Period, Scale},
};
use eframe::egui::{self, RichText, Ui};
use jacaplan_core::{
    Accrual, AssignmentTiming, Command, Plan, ResourceId, ResourceKind, Schedule, TaskId, Timing,
    WorkDuration, server_api::PresenceTarget,
};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Metric {
    #[default]
    Scheduled,
    Planned,
    Actual,
    ActualOvertime,
    Cost,
    ActualCost,
    FixedCost,
    ActualFixedCost,
    Remaining,
    BaselineWork,
    BaselineCost,
}

impl Metric {
    fn baseline(self) -> Option<SavedMetric> {
        match self {
            Self::BaselineWork => Some(SavedMetric::Work),
            Self::BaselineCost => Some(SavedMetric::Cost),
            _ => None,
        }
    }
}

const SUMMARY_COLUMNS: [(&str, f32); 4] = [
    ("Work", 92.0),
    ("Actual", 92.0),
    ("Remaining", 100.0),
    ("% Complete", 58.0),
];

#[derive(Clone, Copy)]
enum UsageRow<'a> {
    New(crate::table::TaskGap),
    Task {
        index: usize,
        expanded: bool,
        end: usize,
    },
    Total(usize),
    Assignment(usize, &'a AssignmentTiming),
    Placeholder(usize),
}

fn usage_rows<'a>(
    ui: &Ui,
    session: &jacaplan_core::Session,
    by_task: &jacaplan_core::AssignmentsByTask<'a>,
    visible_tasks: std::ops::Range<usize>,
    selected: Option<TaskId>,
    linked: bool,
    planned: bool,
) -> Vec<UsageRow<'a>> {
    let plan = session.plan();
    let schedule = session.schedule();
    let mut display = Vec::with_capacity(visible_tasks.len());
    let mut closed_depth = None;
    ui.data(|data| {
        for index in visible_tasks {
            let task = &plan.tasks[index];
            if closed_depth.is_some_and(|depth| task.depth > depth) {
                continue;
            }
            let summary = plan.is_summary(index);
            let milestone = schedule.rows[index].milestone;
            let id = ui.make_persistent_id(("task-usage-expanded", task.id));
            let expanded = data.get_temp::<bool>(id).unwrap_or(
                linked || summary || selected == Some(task.id) || selected.is_none() && index == 0,
            );
            closed_depth = (summary && !expanded).then_some(task.depth);
            let rows = by_task.get(&task.id).map(Vec::as_slice).unwrap_or_default();
            let details = !summary && (milestone || expanded);
            let total = planned && !rows.is_empty();
            let end = display.len()
                + 1
                + if details {
                    usize::from(total) + rows.len() + usize::from(!milestone)
                } else {
                    0
                };
            display.push(UsageRow::Task {
                index,
                expanded,
                end,
            });
            if details {
                if total {
                    display.push(UsageRow::Total(index));
                }
                display.extend(rows.iter().map(|&row| UsageRow::Assignment(index, row)));
                if !milestone {
                    display.push(UsageRow::Placeholder(index));
                }
            }
        }
    });
    display
}

pub(super) struct TaskUsage {
    metric: Metric,
    details: Option<(TaskId, Option<ResourceId>)>,
    summary_columns: [bool; 4],
}

impl TaskUsage {
    pub(super) fn metric_label(&self) -> &'static str {
        metric_label(self.metric)
    }
}

impl Default for TaskUsage {
    fn default() -> Self {
        Self {
            metric: Metric::default(),
            details: None,
            summary_columns: [true; 4],
        }
    }
}

impl App {
    pub(super) fn clear_task_usage_details(&mut self) {
        self.task_usage.details = None;
    }

    pub(super) fn task_usage(&mut self, ui: &mut Ui) {
        self.task_usage_for(ui, None);
    }

    pub(super) fn task_usage_for(&mut self, ui: &mut Ui, linked_task: Option<TaskId>) {
        let access = self.project_access();
        let resources_writable = access.resources.read && access.resources.edit;
        let tasks_writable = access.tasks.read && access.tasks.edit;
        let mut range = self.usage_range.clone();
        let mut metric = self.task_usage.metric;
        let mut slot = self.baseline_slot;
        let mut summary_columns = self.task_usage.summary_columns;
        let details_target = match self.resource_view.table.presence_target() {
            Some(PresenceTarget::Booking { task, resource }) => Some((task, resource)),
            Some(PresenceTarget::Assignment { task, resource, .. }) => Some((task, Some(resource))),
            Some(PresenceTarget::Task { task, .. } | PresenceTarget::TaskUsage { task, .. }) => {
                Some((task, None))
            }
            _ => linked_task.or(self.selected).map(|task| (task, None)),
        };
        let mut details = false;
        let mut status = false;
        let mut earned_value = false;
        let mut change_cost_mode = false;
        let mut default_accrual = self.session.plan().resources.default_fixed_cost_accrual;
        ui.horizontal_wrapped(|ui| {
            earned_value = menu::command(ui, "Earned value…", access.can_read_reports()).clicked();
            let selected_start = details_target
                .and_then(|(id, _)| self.session.plan().index(id))
                .and_then(|index| self.session.schedule().rows.get(index))
                .filter(|row| row.scheduled)
                .map(|row| row.start.date);
            range.controls(ui, self.session.plan().start, selected_start);
            menu::wrap_dropdown(ui, metric_label(metric));
            crate::menu::combo("task-usage-metric")
                .height(300.0)
                .selected_text(metric_label(metric))
                .show_ui(ui, |ui| {
                    for value in [
                        Metric::Scheduled,
                        Metric::Planned,
                        Metric::Actual,
                        Metric::ActualOvertime,
                        Metric::Cost,
                        Metric::ActualCost,
                        Metric::Remaining,
                        Metric::BaselineWork,
                        Metric::BaselineCost,
                        Metric::FixedCost,
                        Metric::ActualFixedCost,
                    ] {
                        ui.selectable_value(&mut metric, value, metric_label(value));
                    }
                });
            if metric == Metric::ActualCost {
                let manual = self.session.plan().resources.manual_actual_costs;
                change_cost_mode = ui
                    .add_enabled_ui(resources_writable, |ui| {
                        menu::toggle(ui, "Manual actual costs", manual)
                    })
                    .inner
                    .clicked();
            }
            if matches!(metric, Metric::FixedCost | Metric::ActualFixedCost) {
                ui.label("New task accrual");
                ui.add_enabled_ui(resources_writable, |ui| {
                    menu::combo("default-fixed-cost-accrual")
                        .selected_text(accrual_label(default_accrual))
                        .show_ui(ui, |ui| {
                            for accrual in [Accrual::Start, Accrual::Prorated, Accrual::Finish] {
                                ui.selectable_value(
                                    &mut default_accrual,
                                    accrual,
                                    accrual_label(accrual),
                                );
                            }
                        });
                });
            }
            if metric.baseline().is_some() {
                baseline_usage::slot_picker(
                    ui,
                    self.session.plan(),
                    &mut slot,
                    "task-usage-baseline",
                    |saved| {
                        !saved.tasks.is_empty()
                            || !saved.assignments.is_empty()
                            || !saved.usage.periods.is_empty()
                    },
                );
            }
            if metric.baseline().is_none()
                && !matches!(metric, Metric::FixedCost | Metric::ActualFixedCost)
            {
                menu::dropdown(ui, "Columns", 156.0, true, |ui| {
                    summary_column_picker(ui, &mut summary_columns);
                });
                details = menu::command(ui, "Usage details…", details_target.is_some()).clicked();
            }
            status = menu::command(ui, "Status date…", resources_writable).clicked();
        });
        if (range.layout_changed(&self.usage_range)
            || metric != self.task_usage.metric
            || summary_columns != self.task_usage.summary_columns
            || slot != self.baseline_slot
            || status
            || details
            || earned_value
            || default_accrual != self.session.plan().resources.default_fixed_cost_accrual
            || change_cost_mode)
            && self.finish_table_edit()
        {
            self.usage_range = range.clone();
            self.task_usage.metric = metric;
            self.task_usage.summary_columns = summary_columns;
            self.baseline_slot = slot;
            self.resource_view.table.reset_selection();
            if details {
                self.task_usage.details = details_target;
            } else if metric.baseline().is_some()
                || matches!(metric, Metric::FixedCost | Metric::ActualFixedCost)
            {
                self.task_usage.details = None;
            }
            if change_cost_mode {
                let manual = self.session.plan().resources.manual_actual_costs;
                self.command(jacaplan_core::Command::SetManualActualCosts(!manual));
            }
            if default_accrual != self.session.plan().resources.default_fixed_cost_accrual {
                self.command(Command::SetDefaultFixedCostAccrual(default_accrual));
            }
            if earned_value {
                self.open_earned_value();
            }
            if status {
                self.resource_view.dialog = Some(crate::resources::ResourceDialog::Status(
                    crate::planning::StatusDraft::new(self.session.plan()),
                ));
            }
        }
        if !range.layout_changed(&self.usage_range) {
            self.usage_range = range;
        }
        let plan = self.session.plan();
        let schedule = self.session.schedule();
        let usage = &self.task_usage;
        let periods = self.usage_range.periods(plan.start);
        if self.usage_range.scale == Scale::Months && usage.metric == Metric::Planned {
            ui.weak("Monthly planned work is read-only. Switch to days or full weeks to edit.");
        }
        if let Some(metric) = usage.metric.baseline() {
            let modal = self.plan_modal_open();
            self.resource_view.table.begin_frame(modal);
            if let Some(saved) = plan.baseline_at(self.baseline_slot) {
                crate::table::sheet_scroll(
                    ui,
                    egui::ScrollArea::both().id_salt("task-usage-baseline-scroll"),
                    |ui| {
                        Comparison {
                            plan,
                            schedule,
                            saved,
                            periods: &periods,
                            metric,
                        }
                        .tasks(
                            ui,
                            &mut self.resource_view.table,
                            linked_task.or(self.selected),
                            linked_task,
                        );
                    },
                );
            } else {
                ui.label("Save a baseline to compare task and assignment work and costs.");
            }
            return;
        }
        if matches!(self.usage_range.scale, Scale::Weeks | Scale::Months)
            && matches!(usage.metric, Metric::Actual | Metric::ActualOvertime)
        {
            ui.label(RichText::new("Switch to Hours or Days to enter actual work.").weak());
        }
        if self.workspace.is_some()
            && self.usage_range.scale == Scale::Hours
            && matches!(usage.metric, Metric::Actual | Metric::ActualOvertime)
        {
            ui.weak("Hourly actual entries require a native project file.");
        }
        if self.usage_range.scale != Scale::Days
            && usage.metric == Metric::ActualCost
            && plan.resources.manual_actual_costs
        {
            ui.label(RichText::new("Switch to Days to enter dated costs.").weak());
        }
        let mut selected = None;
        let can_reorder = tasks_writable && linked_task.is_none() && !self.plan_modal_open();
        let gutter = if linked_task.is_none() {
            crate::table::reorder::OUTLINE_WIDTH
        } else {
            crate::table::reorder::TOGGLE_WIDTH
        };
        let table = &mut self.resource_view.table;

        let mut drop = None;
        let mut insert = None;
        let mut expand_after_drop = None;
        table.set_peers(
            self.workspace
                .as_ref()
                .map_or_else(Vec::new, |workspace| workspace.participants.clone()),
        );
        table.set_permissions(
            resources_writable,
            crate::workspace::can_edit_analysis(access),
            tasks_writable,
        );
        table.begin_frame(
            self.error.is_some()
                || self.finish_forecast.is_some()
                || self.pending.is_some()
                || self.resource_view.dialog.is_some()
                || self.earned_value.is_some(),
        );
        let visible_tasks = linked_task
            .and_then(|id| plan.index(id))
            .map_or(0..plan.tasks.len(), |index| index..plan.subtree_end(index));
        if matches!(usage.metric, Metric::FixedCost | Metric::ActualFixedCost) {
            insert = fixed_cost_rows(
                ui,
                table,
                &self.session,
                &periods,
                usage.metric == Metric::ActualFixedCost,
                visible_tasks,
                can_reorder,
            );
            self.finish_usage_clipboard(ui.ctx());
            self.apply_table_actions();
            self.start_usage_task(ui, insert);
            return;
        }
        let by_task = schedule.resources.assignments_by_task();
        let date_labels: Vec<_> = periods.iter().map(|period| period.label()).collect();
        let summary_columns = usage.summary_columns;
        let mut next_summary_columns = summary_columns;
        let first_date = 2 + summary_columns.iter().filter(|&&visible| visible).count();
        let columns =
            [("ID", 45.0), ("Task / Resource", 214.0)]
                .into_iter()
                .chain(SUMMARY_COLUMNS)
                .enumerate()
                .filter(|(index, _)| *index < 2 || summary_columns[*index - 2])
                .map(|(index, (label, width))| {
                    let heading = if label == "% Complete" {
                        "%\nComplete"
                    } else {
                        label
                    };
                    (egui::Id::new(index), heading, width)
                })
                .chain(date_labels.iter().enumerate().map(|(index, date)| {
                    (egui::Id::new(("date-slot", index)), date.as_str(), 72.0)
                }));
        let cutoff = plan
            .resources
            .status_date
            .and_then(|date| periods.iter().position(|period| period.contains(date)))
            .map(|index| first_date + index);
        crate::table::sheet_scroll(
            ui,
            egui::ScrollArea::horizontal()
                .id_salt("task-usage-horizontal")
                .auto_shrink([false, false]),
            |ui| {
                let (columns, header) = crate::table::resizable_header_with_gutter(
                    ui,
                    "task-usage-columns",
                    columns,
                    cutoff,
                    gutter,
                );
                menu::context_with(&header, 156.0, true, |ui| {
                    summary_column_picker(ui, &mut next_summary_columns);
                });
                let width = columns.iter().map(|(_, width)| width).sum::<f32>() + gutter;
                ui.set_min_width(width);
                egui::ScrollArea::vertical()
                    .id_salt("task-usage-scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let mut reorder = crate::table::reorder::Drag::new(ui, "usage-task-reorder");
                        let left = ui.next_widget_position().x;
                        let bounds = egui::Rect::from_x_y_ranges(left..=left + width, ui.clip_rect().y_range());
                        let mut task_ends = Vec::new();
                        let mut display = usage_rows(
                            ui,
                            &self.session,
                            &by_task,
                            visible_tasks,
                            self.selected,
                            linked_task.is_some(),
                            usage.metric == Metric::Planned,
                        );
                        if let Some(gap) = table.task_entry() {
                            let at = gap.position(plan).and_then(|target| display.iter().position(
                                |row| matches!(row, UsageRow::Task { index, .. } if *index >= target)
                            )).unwrap_or(display.len());
                            display.insert(at, UsageRow::New(gap));
                            table.reveal_entry(at);
                        }
                        let selected_tasks: Vec<_> = table
                            .selection()
                            .into_iter()
                            .flat_map(|range| range.first.0..=range.last.0)
                            .filter_map(|row| match display.get(row)? {
                                UsageRow::Task { index, .. } => Some(plan.tasks[*index].id),
                                _ => None,
                            })
                            .collect();
                        let top = ui.next_widget_position().y;
                        let section = ui.id();
                        table.windowed_sheet(
                            ui,
                            "task-usage-grid",
                            &columns,
                            gutter,
                            display.len(),
                            |table, ui, row| match display[row] {
                                UsageRow::New(gap) => task_entry(ui, table, gap, columns.len(), true),
                                UsageRow::Task {
                                    index,
                                    mut expanded,
                                    end,
                                } => {
                                    let task = &plan.tasks[index];
                                    let timing = &schedule.rows[index];
                                    let summary = plan.is_summary(index);
                                    let milestone = timing.milestone;
                                    let id = section.with(("task-usage-expanded", task.id));
                                    let label = task.name.clone();
                                    table.begin_summary(summary);
                                    let (gutter, controls) = table.outline_gutter(ui);
                                    if can_reorder {
                                        reorder.handle(
                                            &controls,
                                            crate::table::reorder::handle_rect(gutter),
                                            task.id,
                                            format!("Move task {label}"),
                                            true,
                                            || selected_tasks.clone(),
                                        );
                                    }
                                    let id_cell = table.row_label(ui, Cell::TaskIdLabel(task.id), task.id.to_string());
                                    let response = table.indented_row_label(
                                        ui,
                                        Cell::TaskRow(task.id),
                                        label,
                                        (task.depth.min(6) + 1) as f32 * 12.0,
                                    );
                                    let center = egui::pos2(response.rect.left() - 5.0, response.rect.center().y);
                                    let palette = crate::theme::Palette::ui(ui);
                                    let marker_clicked = if milestone {
                                        paint_milestone(ui.painter(), center, palette.accent);
                                        ui.ctx().accesskit_node_builder(response.id, |node| {
                                            node.set_description("Milestone");
                                        });
                                        false
                                    } else {
                                        let area = if linked_task.is_none() {
                                            crate::table::reorder::toggle_rect(gutter)
                                        } else { gutter };
                                        let arrow = crate::table::summary_toggle(
                                            &controls, controls.painter(), area, id.with("chevron"), !expanded,
                                        );
                                        ui.ctx().accesskit_node_builder(arrow.id, |node| {
                                            let action = if expanded { "Collapse" } else { "Expand" };
                                            node.set_label(format!("{action} task #{}", task.id));
                                            node.set_expanded(expanded);
                                        });
                                        if arrow.clicked() {
                                            expanded = !expanded;
                                            ui.data_mut(|data| data.insert_temp(id, expanded));
                                        }
                                        arrow.clicked()
                                    };
                                    if id_cell.clicked() || response.clicked() || marker_clicked {
                                        selected = Some(task.id);
                                    }
                                    task_usage_totals(ui, table, plan, schedule, index, summary, summary_columns);
                                    let milestone_column = if milestone && timing.scheduled {
                                        periods
                                            .iter()
                                            .position(|period| period.contains_at(timing.finish.datetime()))
                                    } else {
                                        None
                                    };
                                    for column in 0..periods.len() {
                                        if milestone_column == Some(column) {
                                            let cell = table.row_label(
                                                ui,
                                                Cell::Display(ui.make_persistent_id(("milestone", task.id))),
                                                "",
                                            );
                                            let date = crate::locale::get().date(timing.finish.date);
                                            let label = format!("Milestone · {date}");
                                            ui.ctx().accesskit_node_builder(cell.id, |node| {
                                                node.set_label(label.as_str());
                                            });
                                            let painter = ui
                                                .painter()
                                                .with_clip_rect(ui.clip_rect().intersect(cell.rect));
                                            paint_milestone(&painter, cell.rect.center(), palette.accent);
                                            cell.on_hover_text(label);
                                        } else {
                                            table.label(ui, "");
                                        }
                                    }
                                    ui.end_row();
                                    task_ends.push((
                                        task.id,
                                        top + end as f32 * crate::table::ROW_HEIGHT,
                                        id,
                                        summary,
                                    ));
                                }
                                UsageRow::Total(index) => {
                                    let timing = &schedule.rows[index];
                                    planned_task_row(
                                        ui,
                                        plan,
                                        table,
                                        timing,
                                        &by_task[&timing.task],
                                        &periods,
                                        summary_columns,
                                    );
                                }
                                UsageRow::Assignment(index, assignment) => {
                                    assignment_row(
                                        ui,
                                        table,
                                        plan,
                                        assignment,
                                        usage,
                                        &periods,
                                        (plan.tasks[index].depth.min(6) + 1) as f32 * 12.0,
                                    );
                                }
                                UsageRow::Placeholder(index) => {
                                    let task = &plan.tasks[index];
                                    table.begin_placeholder();
                                    table.outline_gutter(ui);
                                    table.label(
                                        ui,
                                        RichText::new("+").color(crate::theme::Palette::ui(ui).accent),
                                    );
                                    table.cell_with_options(
                                        ui,
                                        Cell::AssignResource(task.id),
                                        String::new(),
                                        "Assign Resource",
                                        Some("Type an existing resource name or #ID, then press Enter"),
                                        &[],
                                    );
                                    for _ in 2..columns.len() {
                                        table.label(ui, "");
                                    }
                                    ui.end_row();
                                }
                            },
                        );
                        if can_reorder && let Some(at) = table.insert_button(ui, 0..display.len()) {
                            let task = |row: &UsageRow<'_>| match row {
                                UsageRow::Task { index, .. } => Some(plan.tasks[*index].id),
                                _ => None,
                            };
                            insert = crate::table::TaskGap::at(plan,
                                display[at..].iter().find_map(task),
                                display[..at].iter().rev().find_map(task));
                        }
                        drop = reorder.finish(ui, bounds, can_reorder, true, |rows, anchor, after, y| {
                            if !plan.can_reorder_tasks(rows, anchor, after) {
                                return None;
                            }
                            // Assignment rows belong to the target task. Insert after those
                            // rows, but before any child tasks.
                            let y = if after {
                                let &(_, bottom, id, summary) = task_ends.iter().find(|entry| entry.0 == anchor)?;
                                if summary {
                                    expand_after_drop = Some(id);
                                }
                                bottom
                            } else {
                                y
                            };
                            Some((anchor, after, y))
                        });
                    });
            },
        );
        let mut close_details = false;
        if let Some((task, resource)) = usage.details
            && let Some(index) = plan.index(task)
        {
            let mut open = true;
            egui::Window::new("Usage details")
                .id(egui::Id::new("task-usage-details"))
                .default_pos(
                    ui.ctx().input(|input| input.screen_rect()).right_top()
                        + egui::vec2(-420.0, 175.0),
                )
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(ui.ctx(), |ui| {
                    ui.label(RichText::new(&plan.tasks[index].name).strong());
                    if let Some(resource) = resource {
                        if let Some(row) = by_task
                            .get(&task)
                            .into_iter()
                            .flatten()
                            .find(|row| row.resource == resource)
                        {
                            assignment_details(ui, table, plan, row);
                        }
                    } else {
                        task_fields(ui, table, plan, &schedule.rows[index]);
                    }
                    close_details = ui.button("Close").clicked();
                });
            close_details |= !open;
        }
        self.finish_usage_clipboard(ui.ctx());
        self.apply_table_actions();
        self.start_usage_task(ui, insert);
        if next_summary_columns != summary_columns && self.finish_table_edit() {
            self.task_usage.summary_columns = next_summary_columns;
            self.resource_view.table.reset_selection();
            ui.ctx().request_repaint();
        }
        if close_details && self.finish_table_edit() {
            self.task_usage.details = None;
        }
        if let Some(drop) = drop
            && self.error.is_none()
            && self.finish_table_edit()
        {
            let first = drop.rows.first().copied();
            if self.command(Command::ReorderTasks {
                tasks: drop.rows,
                anchor: drop.anchor,
                after: drop.after,
            }) {
                if let Some(id) = expand_after_drop {
                    ui.data_mut(|data| data.insert_temp(id, true));
                }
                self.resource_view.table.reset_selection();
                selected = first;
            }
        }
        if linked_task.is_none()
            && let Some(id) = selected
        {
            self.select(id, true);
        }
    }

    fn start_usage_task(&mut self, ui: &Ui, insert: Option<crate::table::TaskGap>) {
        if let Some(gap) = insert
            && self.error.is_none()
            && self.finish_table_edit()
        {
            self.resource_view.table.start_task(gap);
            ui.ctx().request_repaint();
        }
    }
}

fn task_entry(
    ui: &mut Ui,
    table: &mut TableEdits,
    gap: crate::table::TaskGap,
    columns: usize,
    id_column: bool,
) {
    table.begin_placeholder();
    table.outline_gutter(ui);
    if id_column {
        table.label(ui, "+");
    }
    table.cell(ui, Cell::NewTask(gap), String::new(), "New task name");
    for _ in 1 + usize::from(id_column)..columns {
        table.label(ui, "");
    }
    ui.end_row();
}

fn summary_column_picker(ui: &mut Ui, columns: &mut [bool; 4]) {
    for ((label, _), visible) in SUMMARY_COLUMNS.into_iter().zip(columns) {
        menu::check(ui, visible, label);
    }
}

fn paint_milestone(painter: &egui::Painter, center: egui::Pos2, color: egui::Color32) {
    let offsets = [(0.0, -4.0), (4.0, 0.0), (0.0, 4.0), (-4.0, 0.0)];
    painter.add(egui::Shape::convex_polygon(
        offsets
            .into_iter()
            .map(|(x, y)| center + egui::vec2(x, y))
            .collect(),
        color,
        egui::Stroke::NONE,
    ));
}

fn metric_label(metric: Metric) -> &'static str {
    match metric {
        Metric::Scheduled => "Scheduled work",
        Metric::Planned => "Planned regular work",
        Metric::Actual => "Actual regular work",
        Metric::ActualOvertime => "Actual overtime",
        Metric::Cost => "Accrued cost",
        Metric::ActualCost => "Actual cost",
        Metric::FixedCost => "Fixed cost",
        Metric::ActualFixedCost => "Actual fixed cost",
        Metric::Remaining => "Remaining work",
        Metric::BaselineWork => "Baseline work",
        Metric::BaselineCost => "Baseline cost",
    }
}

fn accrual_label(accrual: Accrual) -> &'static str {
    match accrual {
        Accrual::Start => "Start",
        Accrual::Prorated => "Prorated",
        Accrual::Finish => "End",
    }
}

fn planned_task_row(
    ui: &mut Ui,
    plan: &Plan,
    table: &mut TableEdits,
    timing: &Timing,
    rows: &[&AssignmentTiming],
    periods: &[Period],
    visible: [bool; 4],
) {
    table.begin_row();
    table.outline_gutter(ui);
    table.label(ui, "");
    table.label(ui, "Task total");
    for (work, show) in [
        rows.iter().map(|row| row.work.minutes()).sum(),
        rows.iter().map(|row| row.actual_work.minutes()).sum(),
        rows.iter().map(|row| row.remaining_work.minutes()).sum(),
    ]
    .into_iter()
    .zip(visible)
    {
        if show {
            table.label(ui, work_label(plan, work));
        }
    }
    if visible[3] {
        table.label(ui, format!("{}%", timing.percent_complete));
    }
    let editable = rows.iter().any(|row| row.units.is_some() && !row.completed);
    for &period in periods {
        let date = period.start;
        let days = period.days();
        let work = rows.iter().map(|row| period.planned(row).minutes()).sum();
        let label = work_label(plan, work);
        if editable && period.planned_editable() {
            table.cell(
                ui,
                Cell::Task(timing.task, TaskField::PlannedWork(date, days as u16)),
                if work == 0 {
                    String::new()
                } else {
                    label.clone()
                },
                label,
            );
        } else {
            table.label(ui, label);
        }
    }
    ui.end_row();
}

fn fixed_cost_rows(
    ui: &mut Ui,
    table: &mut TableEdits,
    session: &jacaplan_core::Session,
    periods: &[Period],
    actual: bool,
    tasks: std::ops::Range<usize>,
    can_insert: bool,
) -> Option<crate::table::TaskGap> {
    let plan = session.plan();
    let schedule = session.schedule();
    let mut insert = None;
    let money = |cents| crate::resources::money(cents, &plan.resources.currency);
    crate::table::sheet_scroll(
        ui,
        egui::ScrollArea::both().id_salt("fixed-cost-scroll"),
        |ui| {
            let date_labels: Vec<_> = periods.iter().map(|period| period.label()).collect();
            let columns: Vec<_> = [
                ("Task", 224.0),
                ("Fixed cost", 112.0),
                ("Accrual", 105.0),
                ("Actual fixed cost", 122.0),
                ("Total cost", 105.0),
                ("Actual cost", 105.0),
            ]
            .into_iter()
            .chain(date_labels.iter().map(|date| (date.as_str(), 81.0)))
            .collect();
            let (columns, _) = crate::table::resizable_header(
                ui,
                "fixed-cost-widths",
                columns
                    .iter()
                    .enumerate()
                    .map(|(index, &(label, width))| (egui::Id::new(index), label, width)),
                None,
            );
            let project = TaskId(0);
            let offset = usize::from(tasks.len() == plan.tasks.len());
            let entry = table
                .task_entry()
                .map(|gap| (offset + gap.position(plan).unwrap_or(tasks.len()), gap));
            if let Some((at, _)) = entry {
                table.reveal_entry(at);
            }
            table.windowed_sheet(
                ui,
                "fixed-cost-grid",
                &columns,
                0.0,
                tasks.len() + offset + usize::from(entry.is_some()),
                |table, ui, row| {
                    if let Some((at, gap)) = entry
                        && row == at
                    {
                        task_entry(ui, table, gap, columns.len(), false);
                        return;
                    }
                    let row = row - usize::from(entry.is_some_and(|(at, _)| row > at));
                    let (task, name, summary) = if row < offset {
                        (project, "Project summary".to_owned(), true)
                    } else {
                        let index = tasks.start + (row - offset);
                        let task = &plan.tasks[index];
                        (
                            task.id,
                            format!("{}{}", "  ".repeat(task.depth), task.name),
                            plan.is_summary(index),
                        )
                    };
                    let input = plan.fixed_cost(task);
                    let timing = schedule.resources.fixed_costs.get(&task);
                    let (total, spent) = if task == project {
                        (schedule.project_cost(), schedule.project_actual_cost())
                    } else {
                        (
                            schedule
                                .resources
                                .task_totals
                                .get(&task)
                                .map_or(0, |&(_, cost)| cost),
                            schedule
                                .resources
                                .task_progress
                                .get(&task)
                                .map_or(0, |row| row.actual_cost),
                        )
                    };
                    table.begin_summary(summary);
                    if task == project {
                        table.label(ui, name);
                    } else {
                        table.row_label(ui, Cell::TaskRow(task), name);
                    }
                    table.cell(
                        ui,
                        Cell::Task(task, TaskField::FixedCost),
                        jacaplan_core::display_minor_units(input.cents.into()).to_string(),
                        money(input.cents.into()),
                    );
                    let accrual = accrual_label(input.accrual);
                    table.cell(
                        ui,
                        Cell::Task(task, TaskField::FixedCostAccrual),
                        accrual.into(),
                        accrual,
                    );
                    table.label(ui, money(timing.map_or(0, |row| u128::from(row.actual))));
                    table.label(ui, money(total));
                    table.label(ui, money(spent));
                    for period in periods {
                        if period.hour.is_some() {
                            table.label(ui, "—");
                            continue;
                        }
                        let cents = timing.map_or(0, |row| {
                            row.daily
                                .range(period.start..=period.end)
                                .map(|(_, day)| if actual { day.actual_cost } else { day.cost })
                                .sum()
                        });
                        table.label(ui, money(cents));
                    }
                    ui.end_row();
                },
            );
            if can_insert && let Some(at) = table.insert_button(ui, offset..offset + tasks.len()) {
                let below = plan.tasks.get(at - offset).map(|task| task.id);
                insert =
                    crate::table::TaskGap::at(plan, below, plan.tasks.last().map(|task| task.id));
            }
        },
    );
    insert
}

fn task_fields(ui: &mut Ui, table: &mut TableEdits, plan: &Plan, timing: &Timing) {
    let (method, physical) = plan.task_earned_value(timing.task);
    let date = |point: Option<jacaplan_core::SchedulePoint>| {
        point.map_or_else(String::new, |point| {
            crate::locale::get().input_date_time(point.datetime())
        })
    };
    let fields = [
        (
            TaskField::ActualStart,
            "Actual start",
            date(timing.actual_start),
        ),
        (
            TaskField::ActualFinish,
            "Actual finish",
            date(timing.actual_finish),
        ),
        (
            TaskField::RemainingDuration,
            "Remaining duration",
            jacaplan_core::TaskDuration {
                estimated: None,
                length: timing.remaining_duration,
                basis: timing.duration_basis,
            }
            .display_with_units(plan.work_time_units)
            .to_string(),
        ),
        (
            TaskField::Progress,
            "% Complete",
            format!("{}%", timing.percent_complete),
        ),
        (
            TaskField::PhysicalProgress,
            "Physical %",
            physical.map_or_else(String::new, |value| format!("{value}%")),
        ),
        (
            TaskField::EarnedValueMethod,
            "Earned value method",
            method.label().to_owned(),
        ),
    ];
    table.grid_body(
        ui,
        "task-progress-details",
        &[("Field", 156.0), ("Value", 180.0)],
        |table, ui| {
            for (field, label, value) in fields {
                table.begin_row();
                table.label(ui, label);
                let display = if value.is_empty() {
                    "—".to_owned()
                } else {
                    value.clone()
                };
                table.cell(ui, Cell::Task(timing.task, field), value, display);
                ui.end_row();
            }
        },
    );
}

fn task_usage_totals(
    ui: &mut Ui,
    table: &mut TableEdits,
    plan: &Plan,
    schedule: &Schedule,
    index: usize,
    summary: bool,
    visible: [bool; 4],
) {
    let task = &plan.tasks[index];
    let work = schedule
        .resources
        .task_totals
        .get(&task.id)
        .map_or(0, |(work, _)| work.minutes());
    let progress = schedule.resources.task_progress.get(&task.id);
    let totals = [
        work,
        progress.map_or(0, |row| row.actual_work.minutes()),
        progress.map_or(0, |row| row.remaining_work.minutes()),
    ];
    for (total, show) in totals.into_iter().zip(visible) {
        if show {
            let label = work_label(plan, total);
            table.label(ui, label);
        }
    }
    if visible[3] {
        let percent = format!("{}%", schedule.rows[index].percent_complete);
        if summary {
            table.label(ui, percent);
        } else {
            table.cell(
                ui,
                Cell::Task(task.id, TaskField::Progress),
                percent.clone(),
                percent,
            );
        }
    }
}

fn assignment_row(
    ui: &mut Ui,
    table: &mut TableEdits,
    plan: &Plan,
    assignment: &AssignmentTiming,
    usage: &TaskUsage,
    periods: &[Period],
    inset: f32,
) {
    let metric = usage.metric;
    let resource = &plan.resources.pool[&assignment.resource];
    let details = plan.resources.tasks[&assignment.task]
        .planning
        .assignments
        .get(&assignment.resource);
    let is_work = assignment.units.is_some();
    table.begin_row();
    table.outline_gutter(ui);
    table.label(ui, "");
    let name = if details.is_some_and(|detail| detail.proposed) {
        format!("{} · Proposed", resource.name)
    } else {
        resource.name.clone()
    };
    table.indented_row_label(
        ui,
        Cell::Booking(assignment.task, assignment.resource),
        name,
        inset,
    );
    let [work, actual, remaining, complete] = usage.summary_columns;
    if work {
        table.label(ui, work_label(plan, assignment.work.minutes()));
    }
    if actual {
        table.label(ui, work_label(plan, assignment.actual_work.minutes()));
    }
    if remaining {
        if is_work {
            let value = assignment
                .remaining_work
                .display_with_units(plan.work_time_units)
                .to_string();
            table.cell(
                ui,
                Cell::Assignment(
                    assignment.task,
                    assignment.resource,
                    AssignmentField::Remaining,
                ),
                value.clone(),
                value,
            );
        } else {
            table.label(ui, "—");
        }
    }
    if complete {
        if is_work && !assignment.work.is_zero() {
            let percent = ((u128::from(assignment.actual_work.minutes()) * 100)
                / u128::from(assignment.work.minutes()))
            .min(100);
            table.label(ui, format!("{percent}%"));
        } else {
            table.label(ui, "—");
        }
    }
    for &period in periods {
        let date = period.start;
        if metric == Metric::Cost {
            let label = if period.hour.is_some() {
                "—".into()
            } else {
                crate::resources::money(period.sum(assignment).cost, &plan.resources.currency)
            };
            table.label(ui, label);
            continue;
        }
        if metric == Metric::ActualCost {
            dated_cost(ui, table, plan, assignment, period);
            continue;
        }
        if metric == Metric::Planned {
            if let Some(hour) = period.hour_start() {
                table.assignment_hour_work(
                    ui,
                    plan,
                    assignment,
                    hour,
                    period.planned(assignment),
                    None,
                );
            } else if period.planned_editable() {
                table.assignment_planned_work(ui, plan, assignment, date, period.days() as u16);
            } else {
                table.label(ui, work_label(plan, period.planned(assignment).minutes()));
            }
            continue;
        }
        let minutes = match metric {
            Metric::Scheduled => period.sum(assignment).work.minutes(),
            Metric::Remaining => period.remaining(assignment).minutes(),
            Metric::Actual | Metric::ActualOvertime => period
                .posted(details, metric == Metric::ActualOvertime)
                .minutes(),
            _ => unreachable!("the selected metric is handled by a different row"),
        };
        let label = work_label(plan, minutes);
        if is_work
            && matches!(metric, Metric::Actual | Metric::ActualOvertime)
            && let Some(hour) = period.hour_start()
        {
            table.assignment_hour_work(
                ui,
                plan,
                assignment,
                hour,
                WorkDuration::from_minutes(minutes),
                Some(metric == Metric::ActualOvertime),
            );
            continue;
        }
        if is_work
            && period.scale == Scale::Days
            && matches!(metric, Metric::Actual | Metric::ActualOvertime)
        {
            let overtime = metric == Metric::ActualOvertime;
            table.cell(
                ui,
                Cell::Assignment(
                    assignment.task,
                    assignment.resource,
                    AssignmentField::Actual(date, overtime),
                ),
                if minutes == 0 {
                    String::new()
                } else {
                    label.clone()
                },
                label,
            );
        } else {
            table.label(ui, label);
        }
    }
    ui.end_row();
}

fn assignment_details(ui: &mut Ui, table: &mut TableEdits, plan: &Plan, row: &AssignmentTiming) {
    let resource = &plan.resources.pool[&row.resource];
    let manual = plan.resources.manual_actual_costs;
    let currency = &plan.resources.currency;
    ui.label(&resource.name);
    if resource.kind == ResourceKind::Work && row.units.is_none() {
        ui.label("Responsible for milestone (no work or labour cost)");
        return;
    }
    table.grid_body(
        ui,
        "assignment-usage-details",
        &[("Field", 156.0), ("Value", 180.0)],
        |table, ui| {
            table.begin_row();
            table.label(ui, "Work contour");
            table.assignment_contour(ui, plan, row);
            ui.end_row();
            for (label, field, cents, editable) in [
                (
                    "Actual cost",
                    AssignmentField::CompletedActualCost(None),
                    row.actual_cost,
                    !manual && row.completed,
                ),
                (
                    "Undated actual cost",
                    AssignmentField::ActualCost(None),
                    u128::from(row.undated_actual_cost),
                    manual,
                ),
                (
                    "Actual overtime cost",
                    AssignmentField::ActualOvertimeCost,
                    row.actual_overtime_cost,
                    manual && resource.kind == ResourceKind::Work,
                ),
            ] {
                table.begin_row();
                table.label(ui, label);
                table.assignment_cost(ui, row, field, cents, currency, editable);
                ui.end_row();
            }
        },
    );
}

fn dated_cost(
    ui: &mut Ui,
    table: &mut TableEdits,
    plan: &Plan,
    row: &AssignmentTiming,
    period: Period,
) {
    if period.hour.is_some()
        || (row.units.is_none() && plan.resources.pool[&row.resource].kind == ResourceKind::Work)
    {
        table.label(ui, "—");
        return;
    }
    let manual = plan.resources.manual_actual_costs;
    let completed = !manual && row.completed;
    let date = period.start;
    let amount = period.sum(row).actual_cost;
    table.assignment_cost(
        ui,
        row,
        if completed {
            AssignmentField::CompletedActualCost(Some(date))
        } else {
            AssignmentField::ActualCost(Some(date))
        },
        amount,
        &plan.resources.currency,
        (manual || completed) && period.scale == Scale::Days,
    );
}

fn work_label(plan: &Plan, minutes: u64) -> String {
    if minutes == 0 {
        "—".into()
    } else {
        WorkDuration::from_minutes(minutes)
            .display_with_units(plan.work_time_units)
            .to_string()
    }
}
