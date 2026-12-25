use crate::{
    menu,
    resource_cells::{Cell, TableEdits},
    resources::money,
    table, variance_sign,
};
use chrono::NaiveDateTime;
use eframe::egui::{self, RichText, Ui};
use jacaplan_core::{
    AssignmentTiming, Baseline, BaselineAssignment, BaselineUsage, Plan, ResourceId,
    ResourceSchedule, Schedule, TaskId, WorkDuration, baseline_name, report::ReportCostScope,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum SavedMetric {
    Work,
    Cost,
}

pub(super) fn slot_picker(
    ui: &mut Ui,
    plan: &Plan,
    slot: &mut u8,
    id: &'static str,
    shows_usage: impl Fn(&Baseline) -> bool,
) {
    let available = || plan.baselines().filter(|(_, saved)| shows_usage(saved));
    if !available().any(|(saved, _)| saved == *slot) {
        if let Some((first, _)) = available().next() {
            *slot = first;
        } else {
            return;
        }
    }
    menu::combo(id)
        .selected_text(baseline_name(*slot))
        .show_ui(ui, |ui| {
            for (saved, _) in available() {
                ui.selectable_value(slot, saved, baseline_name(saved));
            }
        });
}

#[derive(Clone, Copy, Default)]
struct AssignmentRow<'a> {
    current: Option<&'a AssignmentTiming>,
    saved: Option<&'a BaselineAssignment>,
}

fn grouped<'a, K: Ord, R: Ord>(
    schedule: &'a ResourceSchedule,
    baseline: &'a Baseline,
    key: impl Fn(TaskId, ResourceId) -> (K, R),
) -> BTreeMap<K, BTreeMap<R, AssignmentRow<'a>>> {
    let mut groups = BTreeMap::<K, BTreeMap<R, AssignmentRow<'_>>>::new();
    for current in schedule.assignments.values().flatten() {
        let (group, row) = key(current.task, current.resource);
        groups
            .entry(group)
            .or_default()
            .entry(row)
            .or_default()
            .current = Some(current);
    }
    for (&task, rows) in &baseline.assignments {
        for (&resource, saved) in rows {
            let (group, row) = key(task, resource);
            groups
                .entry(group)
                .or_default()
                .entry(row)
                .or_default()
                .saved = Some(saved);
        }
    }
    groups
}

pub(super) struct Comparison<'a> {
    pub plan: &'a Plan,
    pub schedule: &'a Schedule,
    pub saved: &'a Baseline,
    pub periods: &'a [crate::usage_range::Period],
    pub metric: SavedMetric,
}

impl Comparison<'_> {
    pub(super) fn tasks(
        &self,
        ui: &mut Ui,
        editor: &mut TableEdits,
        selected: Option<TaskId>,
        scope: Option<TaskId>,
    ) {
        let groups = grouped(&self.schedule.resources, self.saved, |task, resource| {
            (task, resource)
        });
        let names: BTreeMap<_, _> = self
            .plan
            .tasks
            .iter()
            .map(|task| (task.id, &task.name))
            .collect();
        let former: BTreeSet<_> = self
            .saved
            .tasks
            .keys()
            .chain(groups.keys())
            .copied()
            .filter(|id| !names.contains_key(id))
            .collect();
        let rows = scope
            .and_then(|id| self.plan.index(id))
            .map(|index| index..self.plan.subtree_end(index));
        self.grid(
            ui,
            editor,
            "task-baseline-usage",
            "Task / Resource",
            |editor, ui| {
                if scope.is_none() {
                    let work = self
                        .schedule
                        .resources
                        .assignments
                        .values()
                        .flatten()
                        .map(|row| row.work.minutes())
                        .sum();
                    self.total_row(
                        ui,
                        editor,
                        "Project total",
                        (None, self.saved.finish),
                        (work, self.schedule.project_cost()),
                        Some(&self.saved.usage),
                    );
                    if self.saved.procurement.is_some() || !self.plan.procurement.is_empty() {
                        let purchases = self.saved.project_cost_usage(ReportCostScope::Procurement);
                        self.total_row(
                            ui,
                            editor,
                            "    Procurement",
                            (None, None),
                            (0, self.schedule.procurement.total_price.cents),
                            purchases.as_ref(),
                        );
                    }
                }
                for task in self.plan.tasks.iter().map(|task| task.id).chain(former) {
                    if rows.as_ref().is_some_and(|rows| {
                        !self
                            .plan
                            .index(task)
                            .is_some_and(|index| rows.contains(&index))
                    }) {
                        continue;
                    }
                    let assignments = groups.get(&task);
                    let saved = self.saved.tasks.get(&task);
                    if assignments.is_none() && saved.is_none() {
                        continue;
                    }
                    let title = names.get(&task).map_or_else(
                        || format!("Former task #{task}"),
                        |name| format!("#{task}  {name}"),
                    );
                    let group = egui::Id::new(("task-baseline-group", task));
                    if self.group_row(
                        ui,
                        editor,
                        group,
                        title,
                        selected == Some(task) || scope.is_some(),
                    ) {
                        let (work, cost) = self
                            .schedule
                            .resources
                            .task_totals
                            .get(&task)
                            .copied()
                            .unwrap_or_default();
                        self.total_row(
                            ui,
                            editor,
                            "Task total",
                            (
                                saved.and_then(|row| row.start),
                                saved.and_then(|row| row.finish),
                            ),
                            (work.minutes(), cost),
                            saved.map(|row| &row.usage),
                        );
                        for (&resource, &row) in assignments.into_iter().flatten() {
                            let name = self.plan.resources.pool.get(&resource).map_or_else(
                                || format!("Former resource #{resource}"),
                                |resource| resource.name.clone(),
                            );
                            self.assignment(ui, editor, name, row);
                        }
                    }
                }
            },
        );
    }

    pub(super) fn resources(
        &self,
        ui: &mut Ui,
        editor: &mut TableEdits,
        scope: Option<&BTreeSet<ResourceId>>,
    ) {
        let mut groups = grouped(&self.schedule.resources, self.saved, |task, resource| {
            (resource, task)
        });
        for &id in self.saved.resources.keys() {
            groups.entry(id).or_default();
        }
        let names: BTreeMap<_, _> = self
            .plan
            .tasks
            .iter()
            .map(|task| (task.id, &task.name))
            .collect();
        if groups.is_empty() {
            ui.label("This baseline has no resource or assignment snapshots.");
            return;
        }
        self.grid(
            ui,
            editor,
            "resource-baseline-usage",
            "Resource / Task",
            |editor, ui| {
                for (id, rows) in groups {
                    if scope.is_some_and(|resources| !resources.contains(&id)) {
                        continue;
                    }
                    let title = self.plan.resources.pool.get(&id).map_or_else(
                        || format!("Former resource #{id}"),
                        |resource| resource.name.clone(),
                    );
                    let group = egui::Id::new(("resource-baseline-group", id));
                    if self.group_row(ui, editor, group, title, true) {
                        let work = rows
                            .values()
                            .filter_map(|row| row.current)
                            .map(|row| row.work.minutes())
                            .sum();
                        let cost = rows
                            .values()
                            .filter_map(|row| row.current)
                            .map(|row| row.cost)
                            .sum();
                        self.total_row(
                            ui,
                            editor,
                            "Resource total",
                            (None, None),
                            (work, cost),
                            self.saved.resources.get(&id),
                        );
                        for (task, row) in rows {
                            let name = names.get(&task).map_or_else(
                                || format!("Former task #{task}"),
                                |name| name.to_string(),
                            );
                            self.assignment(ui, editor, name, row);
                        }
                    }
                }
            },
        );
    }

    fn grid(
        &self,
        ui: &mut Ui,
        editor: &mut TableEdits,
        id: &str,
        heading: &str,
        draw: impl FnOnce(&mut TableEdits, &mut Ui),
    ) {
        let headers = self.columns(heading);
        let (columns, _) = table::resizable_header(
            ui,
            id,
            headers
                .iter()
                .enumerate()
                .map(|(index, (label, width))| (egui::Id::new(index), label.as_str(), *width)),
            None,
        );
        editor.sheet_body(ui, id, &columns, 0.0, draw);
    }

    fn group_row(
        &self,
        ui: &mut Ui,
        editor: &mut TableEdits,
        id: egui::Id,
        title: String,
        initially_open: bool,
    ) -> bool {
        let key = ui.make_persistent_id(id);
        let mut open = ui
            .data(|data| data.get_temp::<bool>(key))
            .unwrap_or(initially_open);
        editor.begin_summary(true);
        let prefix = if open { "−" } else { "+" };
        let label = RichText::new(format!("{prefix}  {title}")).strong();
        if editor
            .row_label(ui, Cell::Display(key), label)
            .double_clicked()
        {
            open = !open;
            ui.data_mut(|data| data.insert_temp(key, open));
        }
        for _ in 0..8 + self.periods.len() {
            editor.label(ui, "");
        }
        ui.end_row();
        open
    }

    fn total_row(
        &self,
        ui: &mut Ui,
        editor: &mut TableEdits,
        name: &str,
        dates: (Option<NaiveDateTime>, Option<NaiveDateTime>),
        (work, cost): (u64, u128),
        saved: Option<&BaselineUsage>,
    ) {
        editor.begin_summary(true);
        editor.label(ui, RichText::new(name).strong());
        editor.label(ui, saved_date(dates.0));
        editor.label(ui, saved_date(dates.1));
        self.totals(ui, editor, work, cost, saved);
        ui.end_row();
    }

    fn columns(&self, group: &str) -> Vec<(String, f32)> {
        [
            (group, 200.0),
            ("Baseline start", 143.0),
            ("Baseline finish", 143.0),
            ("Current work", 108.0),
            ("Baseline work", 112.0),
            ("Work variance", 110.0),
            ("Current cost", 110.0),
            ("Baseline cost", 110.0),
            ("Cost variance", 110.0),
        ]
        .into_iter()
        .map(|(header, width)| (header.to_owned(), width))
        .chain(self.periods.iter().map(|period| (period.label(), 100.0)))
        .collect()
    }

    fn assignment(
        &self,
        ui: &mut Ui,
        cells: &mut TableEdits,
        name: String,
        row: AssignmentRow<'_>,
    ) {
        cells.begin_row();
        let key = Cell::Display(ui.next_auto_id());
        cells.indented_row_label(ui, key, name, 12.0);
        for (saved, current) in [
            (
                row.saved.and_then(|row| row.start),
                row.current.map(|row| row.start.datetime()),
            ),
            (
                row.saved.and_then(|row| row.finish),
                row.current.map(|row| row.finish.datetime()),
            ),
        ] {
            let key = Cell::Display(ui.next_auto_id());
            cells
                .row_label(ui, key, saved_date(saved))
                .on_hover_text(format!("Current {}", saved_date(current)));
        }
        self.totals(
            ui,
            cells,
            row.current.map_or(0, |row| row.work.minutes()),
            row.current.map_or(0, |row| row.cost),
            row.saved.map(|row| &row.usage),
        );
        ui.end_row();
    }

    fn totals(
        &self,
        ui: &mut Ui,
        cells: &mut TableEdits,
        current_work: u64,
        current_cost: u128,
        saved: Option<&BaselineUsage>,
    ) {
        let current_currency = &self.plan.resources.currency;
        let saved_currency = &self.saved.currency;
        cells.label(
            ui,
            WorkDuration::from_minutes(current_work)
                .display_with_units(self.plan.work_time_units)
                .to_string(),
        );
        cells.label(
            ui,
            saved.map_or_else(
                || "—".into(),
                |row| {
                    row.work
                        .display_with_units(self.plan.work_time_units)
                        .to_string()
                },
            ),
        );
        cells.label(
            ui,
            saved.map_or_else(
                || "—".into(),
                |row| {
                    let planned = row.work.minutes();
                    format!(
                        "{}{}",
                        variance_sign(current_work.cmp(&planned)),
                        WorkDuration::from_minutes(current_work.abs_diff(planned))
                            .display_with_units(self.plan.work_time_units)
                    )
                },
            ),
        );
        cells.label(ui, money(current_cost, current_currency));
        cells.label(
            ui,
            saved.map_or_else(|| "—".into(), |row| money(row.cost, saved_currency)),
        );
        cells.label(
            ui,
            saved
                .filter(|_| current_currency == saved_currency)
                .map_or_else(
                    || "—".into(),
                    |row| {
                        format!(
                            "{}{}",
                            variance_sign(current_cost.cmp(&row.cost)),
                            money(current_cost.abs_diff(row.cost), saved_currency)
                        )
                    },
                ),
        );
        for &period in self.periods {
            if period.hour.is_some() {
                cells.label(ui, "—");
                continue;
            }
            let label = saved
                .and_then(|usage| {
                    let (work, cost) = usage.totals_for(period.start, period.days());
                    match self.metric {
                        SavedMetric::Work => work.map(|work| {
                            work.display_with_units(self.plan.work_time_units)
                                .to_string()
                        }),
                        SavedMetric::Cost => cost.map(|cost| money(cost, saved_currency)),
                    }
                })
                .unwrap_or_else(|| "—".into());
            cells.label(ui, label);
        }
    }
}

fn saved_date(at: Option<NaiveDateTime>) -> String {
    at.map_or_else(|| "—".into(), |at| crate::locale::get().input_date_time(at))
}
