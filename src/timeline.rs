use crate::{App, menu, theme::Palette};
use chrono::{Days, Local, NaiveDate};
use eframe::egui::{
    self, Align2, FontId, Id, Rect, RichText, Sense, Shape, Stroke, StrokeKind, Ui, pos2, vec2,
};
use jacaplan_core::{
    Command, Plan, Schedule, Task, TaskId, TimelineBar, TimelineColor, TimelineDates,
    TimelineEntry, TimelinePick, TimelineRange, Timing, pack_timeline_rows,
};
use std::{collections::BTreeMap, sync::Arc};

const ROW: f32 = 47.0;

#[derive(Default)]
pub(super) struct TimelineView {
    selected_item: Option<(usize, TaskId)>,
    dialog: Option<Dialog>,
}

impl TimelineView {
    pub(super) fn presence_target(
        &self,
        plan: &Plan,
    ) -> Option<jacaplan_core::server_api::PresenceTarget> {
        let index = match &self.dialog {
            Some(Dialog::Settings(settings)) => {
                timeline_index(plan, &settings.original.as_ref()?.name).ok()?
            }
            Some(Dialog::Tasks { name, .. }) => timeline_index(plan, name).ok()?,
            None => self.selected_item.map_or(0, |(bar, _)| bar),
        };
        plan.timeline.get(index)?;
        let index = u32::try_from(index).ok()?;
        let task = self
            .selected_item
            .map(|(_, task)| task)
            .filter(|_| self.dialog.is_none());
        Some(jacaplan_core::server_api::PresenceTarget::Timeline { index, task })
    }

    pub(super) fn has_dialog(&self) -> bool {
        self.dialog.is_some()
    }

    pub(super) fn refresh_selection(&mut self, previous: &Plan, current: &Plan) {
        self.selected_item = self.selected_item.and_then(|(index, task)| {
            let name = &previous.timeline.get(index)?.name;
            let index = timeline_index(current, name).ok()?;
            current.timeline[index]
                .entries
                .contains_key(&task)
                .then_some((index, task))
        });
    }

    pub(super) fn dragging(ctx: &egui::Context) -> bool {
        egui::DragAndDrop::has_payload_of_type::<Dragged>(ctx)
    }
}

enum Dialog {
    Settings(Settings),
    Tasks {
        name: String,
        filter: String,
        changes: BTreeMap<TaskId, bool>,
        error: Option<String>,
    },
}

struct Settings {
    original: Option<TimelineBar>,
    name: String,
    custom: bool,
    from: String,
    through: String,
    dates: TimelineDates,
    error: Option<String>,
}

impl Settings {
    fn new(plan: &Plan, schedule: &Schedule, index: Option<usize>) -> Self {
        let original = index.and_then(|index| plan.timeline.get(index)).cloned();
        let bar = original.clone().unwrap_or_else(|| new_bar(plan));
        let range = bar.visible_range(plan, schedule);
        Self {
            original,
            name: bar.name,
            custom: bar.range.is_some(),
            from: range.from.to_string(),
            through: range.through.to_string(),
            dates: bar.dates,
            error: None,
        }
    }

    fn apply(&self, plan: &Plan) -> Result<Vec<TimelineBar>, String> {
        let mut bars = plan.timeline.clone();
        let name = self.name.trim();
        let range = self
            .custom
            .then(|| {
                let from: NaiveDate = self
                    .from
                    .trim()
                    .parse()
                    .map_err(|_| "Enter a start date as YYYY-MM-DD.")?;
                let through = self
                    .through
                    .trim()
                    .parse()
                    .map_err(|_| "Enter a finish date as YYYY-MM-DD.")?;
                if from > through {
                    return Err("The finish date must be on or after the start date.");
                }
                Ok(TimelineRange { from, through })
            })
            .transpose()?;
        let index = if let Some(original) = &self.original {
            let index = timeline_index(plan, &original.name)?;
            let bar = &mut bars[index];
            crate::workspace::merge_draft_field(&mut bar.name, &original.name, name.to_owned())?;
            crate::workspace::merge_draft_field(&mut bar.range, &original.range, range)?;
            crate::workspace::merge_draft_field(&mut bar.dates, &original.dates, self.dates)?;
            index
        } else {
            bars.push(TimelineBar {
                range,
                dates: self.dates,
                ..TimelineBar::new(name)
            });
            bars.len() - 1
        };
        let name = &bars[index].name;
        if name.is_empty()
            || bars.iter().enumerate().any(|(other, bar)| {
                other != index && bar.name.to_lowercase() == name.to_lowercase()
            })
        {
            return Err("Enter a distinct name for the timeline bar.".into());
        }
        Ok(bars)
    }

    fn delete(&self, plan: &Plan, original: &TimelineBar) -> Result<Vec<TimelineBar>, String> {
        let index = timeline_index(plan, &original.name)?;
        if &plan.timeline[index] != original {
            return Err(
                "A collaborator changed this timeline. Reopen its settings before deleting it."
                    .into(),
            );
        }
        let mut bars = plan.timeline.clone();
        bars.remove(index);
        Ok(bars)
    }
}

fn timeline_index(plan: &Plan, name: &str) -> Result<usize, String> {
    plan.timeline
        .iter()
        .position(|bar| bar.name == name)
        .ok_or_else(|| {
            "This timeline was renamed or removed. Reopen the timeline to edit it.".into()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_keep_teammates_changes_and_protect_a_changed_timeline() {
        let mut plan = Plan::new("Shared", NaiveDate::default());
        plan.timeline = vec![TimelineBar::new("Earlier"), TimelineBar::new("Delivery")];
        let session = jacaplan_core::Session::new(plan.clone()).unwrap();
        let mut draft = Settings::new(&plan, session.schedule(), Some(1));
        draft.name = "Field delivery".into();
        plan.timeline.remove(0);
        plan.timeline[0].dates = TimelineDates::Iso;

        let merged = draft.apply(&plan).unwrap();
        assert_eq!(merged[0].name, draft.name);
        assert_eq!(merged[0].dates, TimelineDates::Iso);
        assert!(
            draft
                .delete(&plan, draft.original.as_ref().unwrap())
                .is_err()
        );

        draft.dates = TimelineDates::Hidden;
        assert!(draft.apply(&plan).is_err());
        plan.timeline[0].name = "Replacement".into();
        assert!(draft.apply(&plan).is_err());
    }
}

fn new_bar(plan: &Plan) -> TimelineBar {
    let name = (1..)
        .map(|number| {
            if number == 1 {
                "Project timeline".to_owned()
            } else {
                format!("Timeline {number}")
            }
        })
        .find(|name| {
            !plan
                .timeline
                .iter()
                .any(|bar| bar.name.eq_ignore_ascii_case(name))
        })
        .expect("there is always a unique timeline name");
    TimelineBar::new(name)
}

#[derive(Clone, Copy)]
struct Dragged {
    bar: usize,
    task: TaskId,
}

enum Action {
    Select(usize, TaskId),
    Inspect(TaskId),
    Gantt(TaskId),
    Settings(usize),
    Tasks(usize),
    Format(usize, TaskId, Option<TimelineEntry>),
    Move(Dragged, usize, u16),
    Fill(usize, Vec<TaskId>),
}

/// Menu entries that each add a group of tasks. Categories go in a submenu.
/// Returns the chosen group and its tasks.
fn pick_menu(
    ui: &mut Ui,
    plan: &Plan,
    schedule: &Schedule,
    present: &dyn Fn(TaskId) -> bool,
) -> Option<(TimelinePick, Vec<TaskId>)> {
    let mut chosen = None;
    let mut entry = |ui: &mut Ui, pick: TimelinePick| {
        let tasks = plan.timeline_pick(schedule, pick);
        let new = tasks.iter().filter(|&&task| !present(task)).count();
        let label = format!("{} ({new})", pick.label(plan));
        if menu::item_with(ui, &label, new > 0, None, false).clicked() {
            chosen = Some((pick, tasks));
        }
    };
    for pick in TimelinePick::FIXED {
        entry(ui, pick);
    }
    if plan.categories.list.is_empty() {
        menu::item_with(ui, "Tasks in a category (none set up)", false, None, false);
    } else {
        menu::submenu(ui, "Tasks in category", |ui| {
            for category in &plan.categories.list {
                entry(ui, TimelinePick::Category(category.id));
            }
        });
    }
    chosen
}

impl App {
    pub(super) fn timeline_tools(&mut self, ui: &mut Ui) {
        #[cfg(not(target_arch = "wasm32"))]
        if menu::command(
            ui,
            "Export timeline PDF…",
            !self.session.plan().timeline.is_empty() && self.project_access().can_export_plan(),
        )
        .clicked()
            && let Some(path) = crate::file_dialog(None)
                .add_filter("PDF", &["pdf"])
                .save_file()
        {
            let path = crate::with_extension(path, "pdf");
            match self.check_export(&path).and_then(|_| {
                jacaplan_formats::reports::save_timeline_pdf(
                    &path,
                    self.session.plan(),
                    self.session.schedule(),
                )
            }) {
                Ok(()) => self.status = Some(format!("Exported {}", path.display())),
                Err(error) => self.error = Some(format!("{error:#}")),
            }
        }
        if menu::command(ui, "New timeline…", true).clicked() {
            self.timeline_view.dialog = Some(Dialog::Settings(Settings::new(
                self.session.plan(),
                self.session.schedule(),
                None,
            )));
        }
        let mut quick = None;
        menu::dropdown(ui, "Quick timeline", 250.0, false, |ui| {
            let plan = self.session.plan();
            ui.label(RichText::new("Create a timeline from").size(12.0).weak());
            if let Some((pick, tasks)) = pick_menu(ui, plan, self.session.schedule(), &|_| false) {
                quick = Some((pick.label(plan), tasks));
                ui.close();
            }
        });
        if let Some((name, tasks)) = quick {
            self.fill_timeline(None, tasks, &name);
        }
    }

    /// Add tasks to a timeline, or to a new one named `name`, in one undo step.
    pub(super) fn fill_timeline(&mut self, bar: Option<usize>, tasks: Vec<TaskId>, name: &str) {
        if !self.finish_edit() {
            return;
        }
        let plan = self.session.plan();
        let mut bars = plan.timeline.clone();
        let index = match bar.filter(|&index| index < bars.len()) {
            Some(index) => index,
            None => {
                let unique = (1..)
                    .map(|number| {
                        if number == 1 {
                            name.to_owned()
                        } else {
                            format!("{name} {number}")
                        }
                    })
                    .find(|candidate| {
                        !bars
                            .iter()
                            .any(|bar| bar.name.eq_ignore_ascii_case(candidate))
                    })
                    .expect("there is always a unique timeline name");
                bars.push(TimelineBar::new(unique));
                bars.len() - 1
            }
        };
        let added = bars[index].add_tasks(tasks);
        let name = bars[index].name.clone();
        if added == 0 && bar.is_some() {
            self.status = Some(format!("Every matching task is already in {name}"));
            return;
        }
        if self.command(Command::SetTimeline(bars)) {
            self.status = Some(match added {
                1 => format!("Added 1 task to {name}"),
                count => format!("Added {count} tasks to {name}"),
            });
        }
    }

    pub(super) fn add_task_to_timeline(&mut self, task: TaskId, bar: usize) {
        if !self.finish_edit() {
            return;
        }
        let plan = self.session.plan();
        let mut bars = plan.timeline.clone();
        if bars.is_empty() {
            bars.push(new_bar(plan));
        }
        let Some(target) = bars.get_mut(bar) else {
            return;
        };
        target.entries.entry(task).or_default();
        let name = target.name.clone();
        if self.command(Command::SetTimeline(bars)) {
            self.status = Some(format!("Added task to {name}"));
        }
    }

    pub(super) fn show_timeline(&mut self, ui: &mut Ui) {
        let access = self.project_access();
        let chart_visible = access.can_read_schedule();
        let editable = access.timelines.edit && access.timelines.read && access.tasks.read;
        let peers = self
            .workspace
            .as_ref()
            .map_or(&[][..], |workspace| workspace.participants.as_slice());
        let plan = self.session.plan();
        let schedule = self.session.schedule();
        let palette = Palette::ui(ui);
        let mut action = None;
        let scroll = egui::ScrollArea::vertical().id_salt(("timeline", false));
        scroll.show(ui, |ui| {
            if plan.timeline.is_empty() {
                ui.add_space(8.0);
                ui.label("Add tasks or milestones from Gantt, or create a timeline.");
            }
            for (index, bar) in plan.timeline.iter().enumerate() {
                egui::Frame::new()
                    .fill(palette.panel)
                    .stroke(Stroke::new(1.0_f32, palette.line))
                    .corner_radius(9)
                    .inner_margin(egui::Margin::same(12))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let title = ui.label(RichText::new(&bar.name).strong().size(17.0));
                            let target = jacaplan_core::server_api::PresenceTarget::Timeline {
                                index: index as u32,
                                task: None,
                            };
                            crate::workspace::paint_presence(
                                ui.painter(),
                                &title,
                                peers
                                    .iter()
                                    .filter(|peer| peer.activity.target == Some(target)),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if menu::command(ui, "Settings…", editable).clicked() {
                                        action = Some(Action::Settings(index));
                                    }
                                    if menu::command(ui, "Choose tasks…", editable).clicked() {
                                        action = Some(Action::Tasks(index));
                                    }
                                    menu::dropdown(ui, "Add tasks", 250.0, false, |ui| {
                                        let present = |task| bar.entries.contains_key(&task);
                                        if let Some(task) = self.selected {
                                            let name = plan
                                                .index(task)
                                                .map_or("", |row| plan.tasks[row].name.as_str());
                                            if menu::item_with(
                                                ui,
                                                &format!("Selected task · {name}"),
                                                !present(task),
                                                None,
                                                false,
                                            )
                                            .clicked()
                                            {
                                                action = Some(Action::Fill(index, vec![task]));
                                                ui.close();
                                            }
                                            menu::divider(ui);
                                        }
                                        if let Some((_, tasks)) =
                                            pick_menu(ui, plan, schedule, &present)
                                        {
                                            action = Some(Action::Fill(index, tasks));
                                            ui.close();
                                        }
                                    });
                                },
                            );
                        });
                        if !chart_visible {
                            if access.tasks.read {
                                for task in plan
                                    .tasks
                                    .iter()
                                    .filter(|task| bar.entries.contains_key(&task.id))
                                {
                                    if ui
                                        .selectable_label(
                                            self.selected == Some(task.id),
                                            &task.name,
                                        )
                                        .clicked()
                                    {
                                        action = Some(Action::Select(index, task.id));
                                    }
                                }
                            }
                            ui.weak("Schedule dates require additional project access.");
                            return;
                        }
                        let chart = Chart {
                            editable,
                            peers,
                            plan,
                            schedule,
                            palette,
                            selected: self.selected,
                            index,
                            bar,
                        };
                        chart.show(ui, &mut action);
                    });
                ui.add_space(7.0);
            }
        });
        let plan = self.session.plan();
        let schedule = self.session.schedule();
        match action {
            Some(Action::Select(bar, task)) => {
                self.timeline_view.selected_item = Some((bar, task));
                self.select(task, false);
            }
            Some(Action::Inspect(task)) => self.open_task_information(task, ui.ctx()),
            Some(Action::Gantt(task)) => {
                self.view = crate::ScheduleView::Gantt;
                self.select(task, true);
            }
            Some(Action::Settings(index)) => {
                let index = (index < plan.timeline.len()).then_some(index);
                self.timeline_view.dialog =
                    Some(Dialog::Settings(Settings::new(plan, schedule, index)));
            }
            Some(Action::Tasks(index)) => {
                self.timeline_view.dialog = Some(Dialog::Tasks {
                    name: plan.timeline[index].name.clone(),
                    filter: String::new(),
                    changes: BTreeMap::new(),
                    error: None,
                });
            }
            Some(Action::Format(index, task, entry)) => {
                let mut bars = plan.timeline.clone();
                if let Some(entry) = entry {
                    bars[index].entries.insert(task, entry);
                } else {
                    bars[index].entries.remove(&task);
                }
                self.command(Command::SetTimeline(bars));
            }
            Some(Action::Fill(index, tasks)) => self.fill_timeline(Some(index), tasks, ""),
            Some(Action::Move(source, target, row)) => {
                if target != source.bar && plan.timeline[target].entries.contains_key(&source.task)
                {
                    self.status = Some(format!(
                        "Task already appears in {}",
                        plan.timeline[target].name
                    ));
                    return;
                }
                let mut bars = plan.timeline.clone();
                if let Some(entry) = bars
                    .get_mut(source.bar)
                    .and_then(|bar| bar.entries.remove(&source.task))
                {
                    bars[target].entries.insert(
                        source.task,
                        TimelineEntry {
                            row: Some(row),
                            ..entry
                        },
                    );
                    self.command(Command::SetTimeline(bars));
                }
            }
            None => {}
        }
    }

    pub(super) fn timeline_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.timeline_view.dialog.take() else {
            return;
        };
        let plan = self.session.plan();
        let mut save = None;
        let mut cancel = false;
        let title = match &dialog {
            Dialog::Settings(draft) if draft.original.is_some() => "Timeline settings",
            Dialog::Settings(_) => "New timeline",
            Dialog::Tasks { .. } => "Choose timeline tasks",
        };
        let modal = egui::Modal::new(Id::new("timeline-edit")).show(ctx, |ui| {
            ui.set_min_width(390.0);
            ui.heading(title);
            match &mut dialog {
                Dialog::Settings(draft) => {
                    ui.horizontal(|ui| {
                        ui.label("Name");
                        ui.text_edit_singleline(&mut draft.name);
                    });
                    ui.checkbox(&mut draft.custom, "Custom date range");
                    if draft.custom {
                        ui.horizontal(|ui| {
                            ui.label("Start");
                            ui.add(
                                egui::TextEdit::singleline(&mut draft.from)
                                    .desired_width(100.0)
                                    .hint_text("YYYY-MM-DD"),
                            );
                            ui.label("Finish");
                            ui.add(
                                egui::TextEdit::singleline(&mut draft.through)
                                    .desired_width(100.0)
                                    .hint_text("YYYY-MM-DD"),
                            );
                        });
                    }
                    ui.horizontal(|ui| {
                        ui.label("Date format");
                        let selected = TimelineDates::OPTIONS
                            .iter()
                            .find(|(format, _)| *format == draft.dates)
                            .unwrap()
                            .1;
                        menu::combo("timeline-date-format")
                            .selected_text(selected)
                            .show_ui(ui, |ui| {
                                for (format, label) in TimelineDates::OPTIONS {
                                    ui.selectable_value(&mut draft.dates, format, label);
                                }
                            });
                    });
                    if let Some(error) = &draft.error {
                        ui.colored_label(Palette::ui(ui).critical_text, error);
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        if menu::primary(ui, "Save timeline").clicked() {
                            match draft.apply(plan) {
                                Ok(bars) => save = Some(bars),
                                Err(error) => draft.error = Some(error),
                            }
                        }
                        if menu::command(ui, "Cancel", true).clicked() {
                            cancel = true;
                        }
                        if let Some(original) = &draft.original
                            && menu::command(ui, "Delete timeline", true).clicked()
                        {
                            match draft.delete(plan, original) {
                                Ok(bars) => save = Some(bars),
                                Err(error) => draft.error = Some(error),
                            }
                        }
                    });
                }
                Dialog::Tasks {
                    name,
                    filter,
                    changes,
                    error,
                } => {
                    let index = match timeline_index(plan, name) {
                        Ok(index) => index,
                        Err(error) => {
                            ui.colored_label(Palette::ui(ui).critical_text, error);
                            cancel = menu::command(ui, "Cancel", true).clicked();
                            return;
                        }
                    };
                    let current = &plan.timeline[index].entries;
                    ui.add(
                        egui::TextEdit::singleline(filter).hint_text("Find a task or milestone"),
                    );
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("Tick").size(12.0).weak());
                        let schedule = self.session.schedule();
                        let mut include_group = |pick| {
                            for task in plan.timeline_pick(schedule, pick) {
                                if current.contains_key(&task) {
                                    changes.remove(&task);
                                } else {
                                    changes.insert(task, true);
                                }
                            }
                        };
                        for pick in TimelinePick::FIXED {
                            if ui.small_button(pick.label(plan)).clicked() {
                                include_group(pick);
                            }
                        }
                        if !plan.categories.list.is_empty() {
                            menu::submenu(ui, "Category", |ui| {
                                for category in &plan.categories.list {
                                    let pick = TimelinePick::Category(category.id);
                                    if menu::item(ui, &pick.label(plan)).clicked() {
                                        include_group(pick);
                                        ui.close();
                                    }
                                }
                            });
                        }
                        if ui.small_button("Clear").clicked() {
                            changes.clear();
                            changes.extend(current.keys().map(|&task| (task, false)));
                        }
                    });
                    let query = filter.trim().to_lowercase();
                    egui::ScrollArea::vertical()
                        .max_height(320.0)
                        .show(ui, |ui| {
                            for (task, timing) in
                                plan.tasks.iter().zip(&self.session.schedule().rows).filter(
                                    |(task, _)| {
                                        task.name.to_lowercase().contains(&query)
                                            || task.id.to_string() == query
                                    },
                                )
                            {
                                let included = current.contains_key(&task.id);
                                let mut include = changes.get(&task.id).copied().unwrap_or(included);
                                let suffix = if timing.scheduled {
                                    ""
                                } else {
                                    " (unscheduled)"
                                };
                                if ui
                                    .checkbox(
                                        &mut include,
                                        format!("#{}  {}{suffix}", task.id, task.name),
                                    )
                                    .changed()
                                {
                                    if include == included {
                                        changes.remove(&task.id);
                                    } else {
                                        changes.insert(task.id, include);
                                    }
                                }
                            }
                        });
                    if let Some(error) = error.as_deref() {
                        ui.colored_label(Palette::ui(ui).critical_text, error);
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        if menu::primary(ui, "Apply tasks").clicked() {
                            let mut bars = plan.timeline.clone();
                            if changes.iter().any(|(&task, &include)| include && plan.index(task).is_none()) {
                                *error = Some("A task you selected was removed. Reopen the task picker to update the timeline.".into());
                            } else {
                                let entries = &mut bars[index].entries;
                                for (&task, &include) in changes.iter() {
                                    if include {
                                        entries.entry(task).or_default();
                                    } else {
                                        entries.remove(&task);
                                    }
                                }
                                save = Some(bars);
                            }
                        }
                        if menu::command(ui, "Cancel", true).clicked() {
                            cancel = true;
                        }
                    });
                }
            }
        });
        if let Some(bars) = save {
            self.command(Command::SetTimeline(bars));
        } else if !cancel && !modal.should_close() {
            self.timeline_view.dialog = Some(dialog);
        }
    }
}

struct Chart<'a> {
    plan: &'a Plan,
    editable: bool,
    peers: &'a [jacaplan_core::server_api::CollaboratorPresence],
    schedule: &'a Schedule,
    palette: &'a Palette,
    selected: Option<TaskId>,
    index: usize,
    bar: &'a TimelineBar,
}

struct Item<'a> {
    task: &'a Task,
    timing: &'a Timing,
    entry: TimelineEntry,
    name: Arc<egui::Galley>,
    dates: Arc<egui::Galley>,
    start: f32,
    finish: f32,
    completed: Option<f32>,
    label: f32,
    label_width: f32,
    row: usize,
    bounds: (i32, i32),
}

impl Chart<'_> {
    fn items(&self, ui: &Ui, range: TimelineRange, width: f32) -> Vec<Item<'_>> {
        let mut items = Vec::new();
        let pad = 7.0;
        let span = (width - pad * 2.0).max(1.0);
        for (task, timing, entry) in self.bar.tasks(self.plan, self.schedule) {
            if !range.includes(timing) {
                continue;
            }
            let x = |at| pad + span * range.fraction(at).clamp(0.0, 1.0);
            let start = x(timing.start.datetime());
            let finish = x(timing.finish.datetime());
            let (name, dates) = ui.fonts(|fonts| {
                let mut name = egui::text::LayoutJob::simple_singleline(
                    task.name.clone(),
                    FontId::proportional(12.0),
                    self.palette.ink,
                );
                name.wrap.max_width = (span * 0.42).clamp(50.0, 265.0);
                name.wrap.max_rows = 1;
                name.wrap.break_anywhere = true;
                (
                    fonts.layout_job(name),
                    fonts.layout_no_wrap(
                        self.bar.dates.task_label(timing),
                        FontId::proportional(10.0),
                        self.palette.muted,
                    ),
                )
            });
            let label_width = (name.size().x.max(dates.size().x) + 14.0).min(span);
            let label = if entry.callout {
                (start + finish - label_width) * 0.5
            } else {
                start
            };
            let label = label.clamp(0.0, width - label_width);
            let bounds = (
                start.min(label).floor() as i32 - 7,
                finish.max(label + label_width).ceil() as i32 + 7,
            );
            items.push(Item {
                task,
                timing,
                entry,
                name,
                dates,
                start,
                finish,
                completed: timing
                    .progress_edge()
                    .map(x)
                    .filter(|&complete| complete > start),
                label,
                label_width,
                row: 0,
                bounds,
            });
        }
        items
    }

    fn show(&self, ui: &mut Ui, action: &mut Option<Action>) {
        let range = self.bar.visible_range(self.plan, self.schedule);
        let width = ui.available_width().max(160.0);
        let mut items = self.items(ui, range, width);
        let entries = items.len();
        let spans = items
            .iter()
            .map(|item| (item.bounds.0, item.bounds.1, item.entry.row))
            .collect::<Vec<_>>();
        let (assigned, rows) = pack_timeline_rows(&spans);
        for (item, row) in items.iter_mut().zip(assigned) {
            item.row = row;
        }

        let p = self.palette;
        let dragging = egui::DragAndDrop::has_payload_of_type::<Dragged>(ui.ctx());
        let height = 29.0 + ROW * rows.max(1) as f32 + if dragging { ROW } else { 0.0 };
        let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        let content = Rect::from_min_max(pos2(rect.left(), rect.top() + 29.0), rect.max);
        painter.rect_filled(content, 4, p.stripe);
        let axis = |fraction| rect.left() + 7.0 + fraction * (width - 14.0);
        let tick_count = (width as i64 / 130).clamp(1, range.days().clamp(1, 8));
        let last = range.days() - 1;
        for tick in 0..=tick_count {
            if last == 0 && tick != 0 {
                break;
            }
            let offset = (last * tick + tick_count / 2) / tick_count;
            let date = range
                .from
                .checked_add_days(Days::new(offset as u64))
                .unwrap_or(range.through);
            let frac = if tick == tick_count {
                1.0
            } else {
                offset as f32 / range.days() as f32
            };
            let x = axis(frac);
            let align = if tick == 0 {
                Align2::LEFT_TOP
            } else if tick == tick_count {
                Align2::RIGHT_TOP
            } else {
                Align2::CENTER_TOP
            };
            let label = if tick == 0 || tick == tick_count {
                date.to_string()
            } else {
                self.bar.dates.label(date)
            };
            painter.text(
                pos2(x, rect.top() + 5.0),
                align,
                label,
                FontId::proportional(11.0),
                p.muted,
            );
            painter.vline(x, content.y_range(), Stroke::new(1.0_f32, p.line));
        }
        let today = Local::now().date_naive();
        if (range.from..=range.through).contains(&today) {
            let x = axis(range.fraction(today.and_time(chrono::NaiveTime::MIN)));
            painter.vline(x, content.y_range(), Stroke::new(1.0_f32, p.status_date));
        }
        if entries == 0 {
            let label = if self.bar.entries.is_empty() {
                "Choose tasks to add to this timeline."
            } else {
                "No scheduled tasks in this date range."
            };
            painter.text(
                pos2(content.center().x, content.top() + ROW * 0.5),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(12.0),
                p.muted,
            );
        }
        for item in items {
            let y = content.top() + ROW * item.row as f32;
            if y + ROW >= painter.clip_rect().top() && y <= painter.clip_rect().bottom() {
                self.paint_item(ui, &painter, rect.left(), y, &item, action);
            }
        }
        if let Some(pos) = ui.input(|input| input.pointer.interact_pos())
            && content.intersect(ui.clip_rect()).contains(pos)
            && let Some(payload) = egui::DragAndDrop::payload::<Dragged>(ui.ctx())
        {
            let row = ((pos.y - content.top()) / ROW) as u16;
            let band = Rect::from_min_size(
                pos2(rect.left(), content.top() + ROW * f32::from(row)),
                vec2(width, ROW),
            );
            painter.rect_stroke(band, 4, Stroke::new(2.0_f32, p.accent), StrokeKind::Inside);
            if ui.input(|input| input.pointer.any_released()) {
                *action = Some(Action::Move(*payload, self.index, row));
                egui::DragAndDrop::clear_payload(ui.ctx());
            }
        }
        let hidden = self.bar.entries.len().saturating_sub(entries);
        if hidden > 0 && entries > 0 {
            ui.label(
                RichText::new(format!("{hidden} outside the date range or unscheduled"))
                    .size(11.0)
                    .weak(),
            );
        }
    }

    fn paint_item(
        &self,
        ui: &mut Ui,
        painter: &egui::Painter,
        left: f32,
        y: f32,
        item: &Item<'_>,
        action: &mut Option<Action>,
    ) {
        let p = self.palette;
        let color = match item.entry.color {
            TimelineColor::Automatic if item.timing.critical() => p.critical,
            TimelineColor::Automatic => p.task_bar,
            TimelineColor::Green => p.saved,
            TimelineColor::Blue => p.in_progress,
            TimelineColor::Violet => p.path_driving,
            TimelineColor::Orange => p.unsaved,
            TimelineColor::Gray => p.muted,
        };
        let start = left + item.start;
        let finish = (left + item.finish).max(start + 2.0);
        let label = left + item.label;
        let milestone = item.timing.milestone;
        let label_top = if item.entry.callout {
            y + 3.0
        } else {
            y + 13.0
        };
        let label_rect = Rect::from_min_size(pos2(label, label_top), vec2(item.label_width, 28.0));
        let center = if milestone {
            left + item.finish
        } else {
            (start + finish) * 0.5
        };
        let date_y = if item.entry.callout {
            y + 39.0
        } else {
            y + 8.0
        };
        let date_rect = Rect::from_min_max(
            pos2(start - 4.0, date_y - 5.0),
            pos2(finish + 4.0, date_y + 5.0),
        );
        let id = ui.make_persistent_id(("timeline-task", self.index, item.task.id));
        let response = ui
            .interact(
                label_rect,
                id.with("label"),
                if self.editable {
                    Sense::click_and_drag()
                } else {
                    Sense::click()
                },
            )
            .union(ui.interact(
                date_rect,
                id.with("date"),
                if self.editable {
                    Sense::click_and_drag()
                } else {
                    Sense::click()
                },
            ));
        response.dnd_set_drag_payload(Dragged {
            bar: self.index,
            task: item.task.id,
        });
        if response.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if response.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        let selected = self.selected == Some(item.task.id);
        let hover = response.hovered() && !response.dragged();
        if item.entry.callout || selected || hover {
            painter.rect(
                label_rect,
                5,
                if selected || hover {
                    p.selected
                } else {
                    p.panel
                },
                Stroke::new(
                    1.0_f32,
                    if selected || item.entry.callout {
                        color
                    } else {
                        p.line
                    },
                ),
                StrokeKind::Inside,
            );
        }
        if item.entry.callout {
            let anchor = label_rect.center().x;
            painter.line_segment(
                [pos2(anchor, label_rect.bottom()), pos2(center, date_y)],
                Stroke::new(1.0_f32, color),
            );
        }
        if milestone {
            let center = pos2(start, date_y);
            let points = [
                vec2(0.0, -5.0),
                vec2(5.0, 0.0),
                vec2(0.0, 5.0),
                vec2(-5.0, 0.0),
            ];
            painter.add(Shape::convex_polygon(
                points.map(|displacement| center + displacement).to_vec(),
                color,
                Stroke::NONE,
            ));
        } else {
            painter.rect_filled(
                Rect::from_min_max(pos2(start, date_y - 3.0), pos2(finish, date_y + 3.0)),
                3,
                color,
            );
            if let Some(complete) = item.completed {
                painter.line_segment(
                    [pos2(start, date_y), pos2(left + complete, date_y)],
                    Stroke::new(2.0_f32, p.progress),
                );
            }
        }
        painter.galley(label_rect.min + vec2(7.0, 0.0), item.name.clone(), p.ink);
        painter.galley(
            label_rect.min + vec2(7.0, 14.0),
            item.dates.clone(),
            p.muted,
        );
        if let Some(peer) = self.peers.iter().find(|peer| {
            matches!(peer.activity.target, Some(jacaplan_core::server_api::PresenceTarget::Timeline { index, task: Some(task) }) if index as usize == self.index && task == item.task.id)
        }) {
            painter.rect_stroke(label_rect.expand(1.0), 4.0, Stroke::new(1.5_f32, p.accent), StrokeKind::Inside);
            response.clone().on_hover_text(&peer.display_name);
        }
        if response.double_clicked() {
            *action = Some(Action::Inspect(item.task.id));
        } else if response.clicked() {
            *action = Some(Action::Select(self.index, item.task.id));
        }
        self.item_menu(response, item, action);
    }

    fn item_menu(&self, response: egui::Response, item: &Item<'_>, action: &mut Option<Action>) {
        let id = item.task.id;
        response.clone().on_hover_text(format!(
            "{}\n{} – {}",
            item.task.name, item.timing.start.date, item.timing.finish.date
        ));
        menu::context(&response, |ui| {
            let mut entry = item.entry;
            if menu::item(ui, "Task information").clicked() {
                *action = Some(Action::Inspect(id));
            }
            if menu::item(ui, "Show in Gantt").clicked() {
                *action = Some(Action::Gantt(id));
            }
            if !self.editable {
                return;
            }
            menu::divider(ui);
            let display = if entry.callout {
                "Display as bar"
            } else {
                "Display as callout"
            };
            if menu::item(ui, display).clicked() {
                entry.callout = !entry.callout;
            }
            let row = item.row as u16;
            if row > 0 && menu::item(ui, "Move up a row").clicked() {
                entry.row = Some(row - 1);
            }
            if menu::item(ui, "Move down a row").clicked() {
                entry.row = Some(row.saturating_add(1));
            }
            if entry.row.is_some() && menu::item(ui, "Arrange row automatically").clicked() {
                entry.row = None;
            }
            menu::submenu(ui, "Color", |ui| {
                for (color, label) in TimelineColor::OPTIONS {
                    if ui.selectable_label(color == entry.color, label).clicked() {
                        entry.color = color;
                    }
                }
            });
            if self.plan.timeline.len() > 1 {
                menu::submenu(ui, "Move to timeline", |ui| {
                    for (index, bar) in self
                        .plan
                        .timeline
                        .iter()
                        .enumerate()
                        .filter(|(index, _)| *index != self.index)
                    {
                        if menu::item(ui, &bar.name).clicked() {
                            *action = Some(Action::Move(
                                Dragged {
                                    bar: self.index,
                                    task: id,
                                },
                                index,
                                0,
                            ));
                        }
                    }
                });
            }
            if menu::item(ui, "Remove from timeline").clicked() {
                *action = Some(Action::Format(self.index, id, None));
            } else if entry != item.entry {
                *action = Some(Action::Format(self.index, id, Some(entry)));
            }
            if action.is_some() {
                ui.close();
            }
        });
    }
}

#[cfg(test)]
mod quick_fill_tests {
    use crate::{App, ScheduleView, configure, tests::frame};
    use eframe::egui::{Context, Event, Modifiers, PointerButton, Pos2, Shape};
    use jacaplan_core::{Category, Command, TaskId};
    use std::collections::BTreeSet;

    fn click(app: &mut App, ctx: &Context, text: &str) {
        let output = frame(app, ctx, vec![]);
        // Popups paint last, so the last match is the topmost one.
        let pos: Pos2 = output
            .shapes
            .iter()
            .rev()
            .find_map(|item| match &item.shape {
                Shape::Text(shape) if shape.galley.job.text == text => {
                    Some(shape.pos + shape.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| {
                let shown: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|item| match &item.shape {
                        Shape::Text(shape) => Some(shape.galley.job.text.clone()),
                        _ => None,
                    })
                    .collect();
                panic!("{text} is visible: {shown:?}")
            });
        let press = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(app, ctx, vec![Event::PointerMoved(pos), press(true)]);
        frame(app, ctx, vec![press(false)]);
        for _ in 0..6 {
            frame(app, ctx, vec![]);
        }
    }

    fn entries(app: &App, bar: usize) -> Vec<TaskId> {
        app.session.plan().timeline[bar]
            .entries
            .keys()
            .copied()
            .collect()
    }

    #[test]
    fn quick_timelines_fill_from_milestones_summaries_selection_and_categories() {
        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        app.command(Command::SaveCategories(vec![Category::new(
            "Client visible",
        )]));
        let category = app.session.plan().categories.list[0].id;
        app.command(Command::SetTaskCategories {
            tasks: vec![TaskId(3), TaskId(6)],
            categories: BTreeSet::from([category]),
        });
        app.view = ScheduleView::Timeline;
        assert!(app.session.plan().timeline.is_empty());

        // A new timeline straight from a group.
        click(&mut app, &ctx, "Quick timeline");
        click(&mut app, &ctx, "Milestones (1)");
        assert_eq!(app.session.plan().timeline[0].name, "Milestones");
        assert_eq!(entries(&app, 0), vec![TaskId(7)]);

        // Add more groups to that timeline. Counts show only new tasks.
        click(&mut app, &ctx, "Add tasks");
        click(&mut app, &ctx, "Summary tasks (2)");
        assert_eq!(entries(&app, 0), vec![TaskId(1), TaskId(4), TaskId(7)]);
        click(&mut app, &ctx, "Add tasks");
        click(&mut app, &ctx, "Tasks in category");
        click(&mut app, &ctx, "Client visible (2)");
        assert_eq!(
            entries(&app, 0),
            vec![TaskId(1), TaskId(3), TaskId(4), TaskId(6), TaskId(7)]
        );
        assert_eq!(app.status.as_deref(), Some("Added 2 tasks to Milestones"));

        // The Gantt selection can be added too.
        app.select(TaskId(5), false);
        click(&mut app, &ctx, "Add tasks");
        click(&mut app, &ctx, "Selected task · Draft field guide");
        assert!(
            app.session.plan().timeline[0]
                .entries
                .contains_key(&TaskId(5))
        );

        // Choose tasks… offers the same groups as quick ticks.
        click(&mut app, &ctx, "Choose tasks…");
        click(&mut app, &ctx, "Clear");
        click(&mut app, &ctx, "Category");
        click(&mut app, &ctx, "Client visible");
        click(&mut app, &ctx, "Apply tasks");
        assert_eq!(entries(&app, 0), vec![TaskId(3), TaskId(6)]);

        // A quick timeline from a category is named after it.
        click(&mut app, &ctx, "Quick timeline");
        click(&mut app, &ctx, "Tasks in category");
        click(&mut app, &ctx, "Client visible (2)");
        assert_eq!(app.session.plan().timeline[1].name, "Client visible");

        // Each fill is one undo step.
        app.command(Command::Undo);
        assert_eq!(app.session.plan().timeline.len(), 1);
    }
}
