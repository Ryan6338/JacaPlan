use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
    time::Duration,
};

use chrono::Utc;
use eframe::egui::{self, Ui};
use jacaplan_core::{
    Command, Plan, Session, TaskDuration, TaskId, WorkDuration,
    procurement::ItemId,
    schedule_risk::{
        self, Class, ClassRanges, Distribution, Edit, Forecast, Options, Profile, Range, SavedRun,
        Simulation,
    },
};

use crate::{
    App,
    menu::{self, optional_picker as picker, text_field as field},
    task_name,
    theme::Palette,
};

#[derive(Default)]
pub(super) struct Panel {
    options: Options,
    pending: Option<Pending>,
    result: Option<SavedRun>,
    tab: Tab,
    profile: ProfileForm,
    purchase: Option<ItemId>,
    lead: ProfileForm,
    delivery: Option<ItemId>,
    ranges: Option<ClassRanges>,
    milestone: Option<TaskId>,
    message: Option<String>,
}

#[derive(Default, Clone, Copy, Eq, PartialEq)]
enum Tab {
    #[default]
    Forecast,
    Task,
    Purchase,
    Classes,
}

struct Pending {
    progress: Arc<AtomicU32>,
    canceled: Arc<AtomicBool>,
    output: mpsc::Receiver<Result<Simulation, String>>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.canceled.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct ProfileForm {
    task: Option<TaskId>,
    class: Option<Class>,
    distribution: Distribution,
    optimistic: String,
    pessimistic: String,
}

impl App {
    pub(super) fn show_schedule_risk(&mut self, ctx: &egui::Context, mut panel: Panel) {
        let access = self.project_access();
        if !access.can_read_schedule_risk() {
            return;
        }
        let writable = access.can_edit_schedule_risk() && self.supports_schedule_risk();
        panel.receive();
        let modal = egui::Modal::new(egui::Id::new("schedule-risk")).show(ctx, |ui| {
            ui.set_width(550.0);
            ui.heading("Schedule risk");
            ui.horizontal_wrapped(|ui| {
                for (tab, text) in [
                    (Tab::Forecast, "Forecast"),
                    (Tab::Task, "Task uncertainty"),
                    (Tab::Purchase, "Lead time uncertainty"),
                    (Tab::Classes, "Class ranges"),
                ] {
                    ui.selectable_value(&mut panel.tab, tab, text);
                }
            });
            let edit = egui::ScrollArea::vertical()
                .max_height((ctx.screen_rect().height() - 190.0).max(200.0))
                .show(ui, |ui| panel.show(ui, &self.session, writable))
                .inner;
            (edit, ui.button("Close").clicked())
        });
        let close = modal.inner.1 || modal.should_close();
        if let Some(edit) = modal.inner.0 {
            if self.command(Command::ScheduleRisk(edit)) {
                panel.message = Some("Saved in the current plan.".into());
            } else {
                panel.message = self.error.take().or_else(|| self.status.clone());
            }
        }
        if !close {
            self.schedule_risk = Some(panel);
        }
    }
}

impl Panel {
    pub(super) fn for_purchase(plan: &Plan, item: Option<ItemId>) -> Self {
        Self {
            tab: Tab::Purchase,
            purchase: item,
            lead: ProfileForm::load_purchase(plan, item),
            ..Default::default()
        }
    }

    pub(super) fn for_task(plan: &Plan, task: TaskId) -> Self {
        Self {
            tab: Tab::Task,
            profile: ProfileForm::load(plan, Some(task)),
            ..Default::default()
        }
    }

    fn show(&mut self, ui: &mut Ui, session: &Session, writable: bool) -> Option<Edit> {
        if let Some(message) = &self.message {
            let label = ui.label(message);
            ui.ctx().accesskit_node_builder(label.id, |node| {
                node.set_live(egui::accesskit::Live::Polite)
            });
        }
        let edit = match self.tab {
            Tab::Forecast => self.forecast(ui, session, writable),
            Tab::Task => self.profile.show(ui, session, writable),
            Tab::Purchase => self.purchase_profile(ui, session, writable),
            Tab::Classes => Ok(self.classes(ui, session.plan(), writable)),
        };
        match edit {
            Ok(edit) => edit,
            Err(error) => {
                self.message = Some(error);
                None
            }
        }
    }

    fn purchase_profile(
        &mut self,
        ui: &mut Ui,
        session: &Session,
        writable: bool,
    ) -> Result<Option<Edit>, String> {
        let plan = session.plan();
        let book = &plan.procurement;
        let previous = self.purchase;
        picker(
            ui,
            "Procurement item",
            &mut self.purchase,
            book.items()
                .iter()
                .enumerate()
                .filter(|(row, item)| {
                    !book.is_summary(*row) || plan.schedule_risk.purchases.contains_key(&item.id)
                })
                .map(|(row, item)| {
                    (
                        item.id,
                        format!(
                            "{} · {}",
                            session.schedule().procurement.bom_numbers[row],
                            item.details.name
                        ),
                    )
                }),
        );
        if previous != self.purchase {
            self.lead = ProfileForm::load_purchase(plan, self.purchase);
            self.message = None;
        }
        ui.weak("Choose a class or enter both limits. A ? marks an estimate without enabling simulation.");
        let Some((item, index)) = self
            .purchase
            .and_then(|id| book.index(id).map(|row| (id, row)))
        else {
            return Ok(None);
        };
        let d = &book.items()[index].details;
        let likely = d.lead_time;
        let eligible =
            !book.is_summary(index) && d.received_date.is_none() && !likely.length.is_zero();
        if eligible {
            ui.label(format!(
                "Most likely lead time · {}",
                likely.display_with_units(plan.work_time_units)
            ));
        } else {
            ui.label("Only unreceived components with a positive lead time can be sampled.");
        }
        let mut edit = None;
        ui.add_enabled_ui(writable, |ui| {
            if eligible {
                self.lead.inputs(ui, &plan.schedule_risk.ranges);
                if menu::primary(ui, "Save lead time uncertainty").clicked() {
                    edit = Some(
                        self.lead
                            .read(plan, likely)
                            .map(|profile| Edit::Purchase { item, profile }),
                    );
                }
            }
            if plan.schedule_risk.purchases.contains_key(&item)
                && ui.button("Remove lead time uncertainty").clicked()
            {
                self.lead = Default::default();
                edit = Some(Ok(Edit::Purchase {
                    item,
                    profile: None,
                }));
            }
        });
        edit.transpose()
    }

    fn forecast(
        &mut self,
        ui: &mut Ui,
        session: &Session,
        writable: bool,
    ) -> Result<Option<Edit>, String> {
        let can_run = self.pending.is_none();
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(can_run, |ui| {
                let iterations = ui.label("Iterations");
                ui.add(
                    egui::DragValue::new(&mut self.options.iterations)
                        .range(1..=schedule_risk::MAX_ITERATIONS),
                )
                .labelled_by(iterations.id);
                let seed = ui.label("Seed");
                ui.add(egui::DragValue::new(&mut self.options.seed))
                    .labelled_by(seed.id);
            });
            if menu::command(
                ui,
                "Run simulation",
                can_run
                    && (session.schedule().finish.is_some()
                        || !session.plan().procurement.is_empty()),
            )
            .clicked()
            {
                self.start(session.plan().clone());
            }
        });
        if let Some(pending) = &self.pending {
            let completed = pending.progress.load(Ordering::Relaxed);
            ui.add(
                egui::ProgressBar::new(completed as f32 / self.options.iterations as f32).text(
                    format!("{completed} of {} iterations", self.options.iterations),
                ),
            );
            if ui.button("Cancel simulation").clicked() {
                pending.canceled.store(true, Ordering::Relaxed);
            }
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }
        let plan = session.plan();
        if !plan.schedule_risk.prices.is_empty() {
            ui.weak("Price risk uses the class ranges and a triangular distribution. Only unreceived components with a positive price vary.");
        }
        let Some(run) = self.result.as_ref().or(plan.schedule_risk.saved.as_deref()) else {
            return Ok(None);
        };
        let simulation = &run.simulation;
        let current = simulation.is_current(plan);
        ui.label(if current {
            "Current schedule and risk inputs"
        } else {
            "Stale result · Run again for the current schedule and risk inputs."
        });
        ui.label(format!(
            "{} of {} sampled schedules finished · seed {} · observed {}",
            simulation.finish.completed,
            simulation.options.iterations,
            simulation.options.seed,
            run.recorded
        ));
        if current && let Some(cost) = &simulation.procurement_cost {
            ui.strong("Procurement cost forecast");
            ui.horizontal_wrapped(|ui| {
                for (level, amount) in [("P50", cost.p50), ("P80", cost.p80), ("P90", cost.p90)] {
                    ui.label(format!(
                        "{level} {}",
                        crate::resources::money(amount, &plan.resources.currency)
                    ));
                }
            });
        }
        if simulation.failed > 0 || simulation.constraint_conflicts > 0 {
            ui.label(format!(
                "{} samples could not finish · {} finished with scheduling conflicts",
                simulation.failed, simulation.constraint_conflicts
            ));
        }
        if !simulation.skipped_profiles.is_empty() {
            ui.label("Some assumptions could not be sampled with the current task dates, mode or remaining duration.");
            for &task in &simulation.skipped_profiles {
                ui.label(task_name(plan, task));
            }
        }
        let item_name = |id: ItemId| {
            plan.procurement.index(id).map_or_else(
                || format!("Removed item #{}", id.0),
                |row| {
                    format!(
                        "{} · {}",
                        session.schedule().procurement.bom_numbers[row],
                        plan.procurement.items()[row].details.name
                    )
                },
            )
        };
        if !simulation.skipped_purchases.is_empty() {
            ui.label("Skipped lead times due to receipt, assembly status or an invalid range.");
            for &id in &simulation.skipped_purchases {
                ui.label(item_name(id));
            }
        }
        let old_milestone = self.milestone;
        if session.schedule().finish.is_none() {
            ui.strong("Last component delivery");
        }
        picker(
            ui,
            "Milestone (None shows project finish)",
            &mut self.milestone,
            simulation
                .milestones
                .keys()
                .map(|&task| (task, task_name(plan, task))),
        );
        if old_milestone != self.milestone {
            self.delivery = None;
        }
        if !simulation.purchases.is_empty() {
            let previous = self.delivery;
            picker(
                ui,
                "Availability",
                &mut self.delivery,
                simulation.purchases.keys().map(|&id| (id, item_name(id))),
            );
            if previous != self.delivery {
                self.milestone = None;
            }
        }
        let forecast = self
            .milestone
            .and_then(|task| simulation.milestones.get(&task))
            .or_else(|| self.delivery.and_then(|id| simulation.purchases.get(&id)))
            .unwrap_or(&simulation.finish);
        show_forecast(ui, forecast);
        if !simulation.purchases.is_empty() {
            ui.collapsing("Procurement availability", |ui| {
                for (&id, forecast) in &simulation.purchases {
                    ui.label(format!("{} · {}", item_name(id), forecast_label(forecast)));
                }
            });
        }
        ui.collapsing("Milestone confidence", |ui| {
            for (&task, forecast) in &simulation.milestones {
                ui.label(format!(
                    "{} · {}",
                    task_name(plan, task),
                    forecast_label(forecast)
                ));
            }
        });
        ui.collapsing("Sensitivity to project finish", |ui| {
            let mut drivers = simulation
                .drivers
                .iter()
                .map(|driver| (driver.task, driver.correlation))
                .take(12)
                .peekable();
            if drivers.peek().is_none() {
                ui.label("The simulation found no varying task inputs correlated with finish.");
            }
            for (task, correlation) in drivers {
                let label = task_name(plan, task);
                let correlation = f32::from(correlation) / 10_000.0;
                ui.label(format!("{label} · {correlation:+.2}"));
                let (area, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 8.0),
                    egui::Sense::hover(),
                );
                let middle = area.center();
                let finish = egui::pos2(middle.x + correlation * area.width() / 2.0, middle.y);
                let palette = Palette::ui(ui);
                ui.painter().vline(
                    middle.x,
                    area.y_range(),
                    egui::Stroke::new(1.0_f32, palette.ink),
                );
                ui.painter()
                    .line_segment([middle, finish], egui::Stroke::new(4.0_f32, palette.accent));
                if ui
                    .push_id(task.0, |ui| ui.button("Open task uncertainty"))
                    .inner
                    .clicked()
                {
                    self.profile = ProfileForm::load(plan, Some(task));
                    self.tab = Tab::Task;
                }
            }
        });
        if menu::command(
            ui,
            "Save simulation result",
            writable
                && current
                && self.result.is_some()
                && plan.schedule_risk.saved.as_deref() != Some(run),
        )
        .clicked()
        {
            return Ok(Some(Edit::Save(Box::new(run.clone()))));
        }
        Ok(None)
    }

    fn classes(&mut self, ui: &mut Ui, plan: &Plan, writable: bool) -> Option<Edit> {
        ui.weak("These factors apply to task durations, lead times and prices with a risk class.");
        let ranges = self
            .ranges
            .get_or_insert_with(|| plan.schedule_risk.ranges.clone());
        for class in Class::ALL {
            ui.push_id(class.label(), |ui| {
                ui.horizontal(|ui| {
                    ui.strong(ranges.label(class));
                    let range = ranges.get_mut(class);
                    let optimistic = ui.label("Optimistic %");
                    ui.add_enabled(
                        writable,
                        egui::DragValue::new(&mut range.optimistic_percent).range(1..=100),
                    )
                    .labelled_by(optimistic.id);
                    let pessimistic = ui.label("Pessimistic %");
                    ui.add_enabled(
                        writable,
                        egui::DragValue::new(&mut range.pessimistic_percent).range(100..=1000),
                    )
                    .labelled_by(pessimistic.id);
                });
            });
        }
        menu::command(ui, "Save class ranges", writable)
            .clicked()
            .then(|| Edit::ClassRanges(ranges.clone()))
    }

    fn start(&mut self, plan: Plan) {
        let options = self.options;
        let progress = Arc::new(AtomicU32::new(0));
        let canceled = Arc::new(AtomicBool::new(false));
        let updates = Arc::clone(&progress);
        let stop = Arc::clone(&canceled);
        let (send, output) = mpsc::channel();
        match std::thread::Builder::new()
            .name("schedule-risk".into())
            .spawn(move || {
                let result = schedule_risk::simulate(&plan, options, |iteration| {
                    updates.store(iteration, Ordering::Relaxed);
                    !stop.load(Ordering::Relaxed)
                })
                .map_err(|error| error.to_string());
                let _ = send.send(result);
            }) {
            Ok(_) => {
                self.pending = Some(Pending {
                    progress,
                    canceled,
                    output,
                });
                self.message = None;
            }
            Err(_) => self.message = Some("Could not start schedule risk simulation.".into()),
        }
    }

    fn receive(&mut self) {
        let Some(pending) = &self.pending else {
            return;
        };
        let result = match pending.output.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                Err("The schedule risk simulation stopped before returning a result.".into())
            }
        };
        self.pending = None;
        match result {
            Ok(simulation) => {
                self.result = Some(SavedRun {
                    simulation,
                    recorded: Utc::now(),
                });
                self.message = Some("Simulation finished.".into());
            }
            Err(error) => self.message = Some(error),
        }
    }
}

impl ProfileForm {
    fn inputs(&mut self, ui: &mut Ui, ranges: &ClassRanges) {
        ui.horizontal(|ui| {
            let label = ui.label("Risk class");
            menu::combo("task-risk-class")
                .selected_text(
                    self.class
                        .map_or_else(|| "None".into(), |class| ranges.label(class)),
                )
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.class, None, "None");
                    for class in Class::ALL {
                        ui.selectable_value(&mut self.class, Some(class), ranges.label(class));
                    }
                })
                .response
                .labelled_by(label.id);
        });
        ui.add_enabled_ui(self.class.is_some(), |ui| {
            ui.horizontal(|ui| {
                for distribution in [Distribution::Triangular, Distribution::Pert] {
                    ui.selectable_value(&mut self.distribution, distribution, distribution.label());
                }
            });
            field(ui, "Optimistic duration", &mut self.optimistic);
            field(ui, "Pessimistic duration", &mut self.pessimistic);
        });
    }

    fn read(&self, plan: &Plan, likely: TaskDuration) -> Result<Option<Profile>, String> {
        let Some(class) = self.class else {
            return Ok(None);
        };
        let parse = |text: &str| -> Result<WorkDuration, String> {
            let duration = TaskDuration::parse_with_units(text, plan.work_time_units)
                .map_err(|error| error.to_string())?;
            if duration.basis != likely.basis {
                return Err(
                    "Use the same working or elapsed format as the most likely duration.".into(),
                );
            }
            Ok(duration.length)
        };
        let range = if self.optimistic.trim().is_empty() && self.pessimistic.trim().is_empty() {
            None
        } else {
            Some(Range {
                optimistic: parse(&self.optimistic)?,
                pessimistic: parse(&self.pessimistic)?,
            })
        };
        Ok(Some(Profile {
            class,
            distribution: self.distribution,
            range,
        }))
    }

    fn load_purchase(plan: &Plan, item: Option<ItemId>) -> Self {
        let Some(id) = item else {
            return Self::default();
        };
        let Some(profile) = plan.schedule_risk.purchases.get(&id) else {
            return Self::default();
        };
        let Some(index) = plan.procurement.index(id) else {
            return Self::default();
        };
        let lead = plan.procurement.items()[index].details.lead_time;
        let text = |length| {
            TaskDuration {
                length,
                estimated: None,
                ..lead
            }
            .display_with_units(plan.work_time_units)
            .to_string()
        };
        Self {
            task: None,
            class: Some(profile.class),
            distribution: profile.distribution,
            optimistic: profile
                .range
                .map_or_else(String::new, |range| text(range.optimistic)),
            pessimistic: profile
                .range
                .map_or_else(String::new, |range| text(range.pessimistic)),
        }
    }

    fn load(plan: &Plan, task: Option<TaskId>) -> Self {
        let Some((id, profile)) = task.and_then(|id| {
            plan.schedule_risk
                .profiles
                .get(&id)
                .map(|profile| (id, profile))
        }) else {
            return Self {
                task,
                ..Default::default()
            };
        };
        let basis = plan
            .index(id)
            .map(|index| plan.tasks[index].duration_basis)
            .unwrap_or_default();
        let duration = |length| {
            TaskDuration {
                estimated: None,
                length,
                basis,
            }
            .display_with_units(plan.work_time_units)
            .to_string()
        };
        Self {
            task,
            class: Some(profile.class),
            distribution: profile.distribution,
            optimistic: profile
                .range
                .map_or_else(String::new, |range| duration(range.optimistic)),
            pessimistic: profile
                .range
                .map_or_else(String::new, |range| duration(range.pessimistic)),
        }
    }

    fn show(
        &mut self,
        ui: &mut Ui,
        session: &Session,
        writable: bool,
    ) -> Result<Option<Edit>, String> {
        let plan = session.plan();
        let previous = self.task;
        picker(
            ui,
            "Task",
            &mut self.task,
            plan.tasks
                .iter()
                .enumerate()
                .filter(|(index, task)| {
                    plan.schedule_risk.profiles.contains_key(&task.id)
                        || (!plan.is_summary(*index) && !task.duration.is_zero())
                })
                .map(|(_, task)| (task.id, task.name.clone())),
        );
        if self.task != previous {
            *self = Self::load(plan, self.task);
        }
        let Some((task, index)) = self
            .task
            .and_then(|task| plan.index(task).map(|index| (task, index)))
        else {
            return Ok(None);
        };
        let timing = &session.schedule().rows[index];
        let basis = timing.duration_basis;
        let likely = TaskDuration {
            estimated: None,
            basis,
            length: timing.remaining_duration,
        };
        ui.label(format!(
            "Most likely remaining duration · {}",
            likely.display_with_units(plan.work_time_units)
        ));
        let mut edit = None;
        ui.add_enabled_ui(writable, |ui| {
            self.inputs(ui, &plan.schedule_risk.ranges);
            if menu::primary(ui, "Save task uncertainty").clicked() {
                edit = Some(
                    self.read(plan, likely)
                        .map(|profile| Edit::Profile { task, profile }),
                );
            }
            if plan.schedule_risk.profiles.contains_key(&task)
                && ui.button("Remove task uncertainty").clicked()
            {
                edit = Some(Ok(Edit::Profile {
                    task,
                    profile: None,
                }));
                *self = Self {
                    task: Some(task),
                    ..Default::default()
                };
            }
        });
        edit.transpose()
    }
}

fn show_forecast(ui: &mut Ui, forecast: &Forecast) {
    ui.strong(forecast_label(forecast));
    ui.label(format!("Deterministic finish · {}", forecast.deterministic));
    if let Some(baseline) = forecast.baseline {
        ui.label(format!("Baseline finish · {baseline}"));
    }
    let (Some(first), Some(last)) = (forecast.bins.first(), forecast.bins.last()) else {
        return;
    };
    let markers = [
        ("P50", Some(forecast.percentiles.p50)),
        ("P80", Some(forecast.percentiles.p80)),
        ("P90", Some(forecast.percentiles.p90)),
        ("Deterministic", Some(forecast.deterministic)),
        ("Baseline", forecast.baseline),
    ];
    let endpoints = markers
        .iter()
        .filter_map(|(_, at)| *at)
        .chain([first.from, last.through]);
    let start = endpoints.clone().min().unwrap_or(first.from);
    let end = endpoints.max().unwrap_or(last.through);
    let span = end.signed_duration_since(start).num_minutes().max(1) as f32;
    for (title, cumulative) in [
        ("Finish-date histogram", false),
        ("Cumulative finish probability", true),
    ] {
        ui.label(title);
        let (area, response) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 78.0), egui::Sense::hover());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, title));
        let palette = Palette::ui(ui);
        let height =
            |amount| area.bottom() - (amount as f32 / forecast.completed as f32) * area.height();
        let x = |at: chrono::NaiveDateTime| {
            if start == end {
                return area.center().x;
            }
            area.left() + at.signed_duration_since(start).num_minutes() as f32 * area.width() / span
        };
        let mut previous = area.left_bottom();
        for bin in &forecast.bins {
            let left = x(bin.from);
            let right = x(bin.through);
            if cumulative {
                let at = egui::pos2(right, height(bin.cumulative));
                let corner = egui::pos2(at.x, previous.y);
                ui.painter()
                    .line_segment([previous, corner], egui::Stroke::new(2.0_f32, palette.ink));
                ui.painter()
                    .line_segment([corner, at], egui::Stroke::new(2.0_f32, palette.ink));
                previous = at;
            } else {
                let bar = egui::Rect::from_min_max(
                    egui::pos2(left, height(bin.count)),
                    egui::pos2(right.max(left + 2.0), area.bottom()),
                );
                ui.painter().rect_filled(bar, 0.0, palette.ink);
            }
        }
        for (index, (marker, when)) in markers.into_iter().enumerate() {
            let Some(when) = when else {
                continue;
            };
            let x = x(when);
            let color = if index == 4 {
                palette.baseline[0]
            } else {
                palette.accent
            };
            ui.painter()
                .vline(x, area.y_range(), egui::Stroke::new(1.0_f32, color));
            if cumulative {
                let y = area.top() + 11.0 * index as f32;
                ui.painter().text(
                    egui::pos2(
                        x.clamp(
                            area.left() + 12.0,
                            (area.right() - 14.0).max(area.left() + 12.0),
                        ),
                        y,
                    ),
                    egui::Align2::CENTER_TOP,
                    marker,
                    egui::FontId::proportional(10.0),
                    palette.ink,
                );
            }
        }
    }
    ui.collapsing("Finish distribution values", |ui| {
        for bin in &forecast.bins {
            ui.label(format!(
                "Through {} · {} samples · {:.1}% cumulative",
                bin.through,
                bin.count,
                100.0 * f64::from(bin.cumulative) / f64::from(forecast.completed)
            ));
        }
    });
}

fn forecast_label(forecast: &Forecast) -> String {
    let values = forecast.percentiles;
    let mut label = format!(
        "P50 {} · P80 {} · P90 {}",
        values.p50, values.p80, values.p90
    );
    if let (Some(deadline), Some(on_time)) = (forecast.deadline, forecast.on_time) {
        label.push_str(&format!(
            " · {:.1}% by {deadline}",
            100.0 * f64::from(on_time) / f64::from(forecast.completed)
        ));
    }
    label
}
