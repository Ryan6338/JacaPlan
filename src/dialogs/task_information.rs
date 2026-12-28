use super::*;
use crate::{Column, gantt_fields, menu, popup::TASK_INFORMATION, task_cell_command, workspace};
use jacaplan_core::procurement::{Edit as PurchaseEdit, ItemId};
use jacaplan_core::{FieldScope, TaskProgressEdit};
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Tab {
    #[default]
    General,
    Schedule,
    Resources,
    Tracking,
    Costs,
    Risk,
    Custom,
}

impl Tab {
    const ALL: [(Self, &'static str); 7] = [
        (Self::General, "General"),
        (Self::Schedule, "Scheduling"),
        (Self::Resources, "Assignments"),
        (Self::Tracking, "Tracking"),
        (Self::Costs, "Costs"),
        (Self::Risk, "Risk"),
        (Self::Custom, "Custom fields"),
    ];

    fn columns(self, plan: &Plan) -> Vec<Column> {
        use Column::{Field, Finish, Progress, Resources, Start};
        use GanttField::*;
        match self {
            Self::General => Vec::new(),
            Self::Schedule => vec![
                Start,
                Finish,
                Field(Active),
                Field(Successors),
                Field(Priority),
                Field(Calendar),
                Field(IgnoreResourceCalendar),
            ],
            Self::Resources => vec![
                Resources,
                Field(TaskType),
                Field(EffortDriven),
                Field(Work),
                Field(RemainingWork),
            ],
            Self::Tracking => vec![
                Progress,
                Field(ActualStart),
                Field(ActualFinish),
                Field(RemainingDuration),
                Field(PhysicalProgress),
                Field(EarnedValueMethod),
            ],
            Self::Costs => vec![Field(FixedCost), Field(FixedCostAccrual)],
            Self::Risk => vec![Field(RiskClass), Field(RiskRange)],
            Self::Custom => std::iter::once(Field(Categories))
                .chain(
                    plan.custom_fields_for(FieldScope::Task)
                        .map(|(id, _)| Column::Custom(id)),
                )
                .collect(),
        }
    }
}

struct CellDraft {
    original: String,
    value: String,
}

impl CellDraft {
    fn new(original: String) -> Self {
        Self {
            value: original.clone(),
            original,
        }
    }

    fn from_comment(plan: &Plan, id: TaskId) -> Self {
        let text = plan
            .comments
            .get(&id)
            .map(|comment| comment.text.clone())
            .unwrap_or_default();
        Self::new(text)
    }

    fn dirty(&self) -> bool {
        self.value != self.original
    }
}

#[derive(Default)]
struct Action {
    save: bool,
    close: bool,
    assign: bool,
    risk: bool,
}

#[derive(Clone, Copy)]
enum ConfirmClose {
    Close,
    Quit,
}

pub(crate) struct TaskInformation {
    pub(crate) id: TaskId,
    return_focus: Option<Id>,
    draft: TaskDraft,
    original: TaskDraft,
    preview: Option<(Plan, Schedule)>,
    required_items: BTreeSet<ItemId>,
    original_items: BTreeSet<ItemId>,
    comment: CellDraft,
    comment_height: f32,
    comment_resize: Option<(f32, f32)>,
    comment_preview: crate::comments::CommentPreview,
    refresh_preview: bool,
    source_revision: Option<u64>,
    tab: Tab,
    cells: HashMap<Column, CellDraft>,
    confirm_close: Option<ConfirmClose>,
    focus_window: bool,
    awaiting_finish: bool,
}

impl TaskInformation {
    pub(crate) fn new(
        plan: &Plan,
        task: &Task,
        timing: &Timing,
        summary: bool,
        return_focus: Option<Id>,
    ) -> Self {
        let draft = TaskDraft::edit(plan, task, timing, summary);
        Self {
            id: task.id,
            return_focus,
            original: draft.clone(),
            draft,
            preview: None,
            required_items: plan.procurement.required_for(task.id),
            original_items: plan.procurement.required_for(task.id),
            comment: CellDraft::from_comment(plan, task.id),
            comment_height: 78.0,
            comment_resize: None,
            comment_preview: Default::default(),
            refresh_preview: false,
            source_revision: None,
            tab: Tab::default(),
            cells: HashMap::new(),
            confirm_close: None,
            focus_window: true,
            awaiting_finish: false,
        }
    }

    pub(crate) fn invalidate_preview(&mut self) {
        self.preview = None;
        self.comment_preview = Default::default();
        self.refresh_preview = true;
    }

    pub(crate) fn focused_column(&self) -> Option<PresenceTaskColumn> {
        self.draft.focused_column
    }

    fn refresh(&mut self, plan: &Plan, task: &Task, timing: &Timing, summary: bool) -> bool {
        use crate::workspace::refresh_draft_field;
        let latest = TaskDraft::edit(plan, task, timing, summary);
        let draft = &mut self.draft;
        let original = &mut self.original;
        let mut conflict = refresh_draft_field(&mut draft.name, &mut original.name, &latest.name);
        conflict |= refresh_draft_field(
            &mut self.required_items,
            &mut self.original_items,
            &plan.procurement.required_for(task.id),
        );
        let empty = String::new();
        let comment = plan
            .comments
            .get(&task.id)
            .map_or(&empty, |comment| &comment.text);
        conflict |=
            refresh_draft_field(&mut self.comment.value, &mut self.comment.original, comment);
        conflict |= refresh_draft_field(
            &mut draft.predecessors,
            &mut original.predecessors,
            &latest.predecessors,
        );
        // Mode, manual values, and duration affect the same scheduling inputs.
        let mut inputs = (draft.manual.take(), draft.duration.take());
        let mut opened = (original.manual.take(), original.duration.take());
        let shared = (latest.manual, latest.duration);
        conflict |= refresh_draft_field(&mut inputs, &mut opened, &shared);
        (draft.manual, draft.duration) = inputs;
        (original.manual, original.duration) = opened;
        conflict |= refresh_draft_field(
            &mut draft.milestone,
            &mut original.milestone,
            &latest.milestone,
        );
        draft.starting_milestone = latest.starting_milestone;
        draft.starting_manual = latest.starting_manual;
        draft.starting_duration = latest.starting_duration;
        draft.manual_seed = latest.manual_seed;

        if let (Some(draft), Some(original), Some(latest)) =
            (draft.dates.as_mut(), original.dates.as_mut(), latest.dates)
        {
            let mut constraint = (draft.choice, std::mem::take(&mut draft.at));
            let mut opened = (original.choice, std::mem::take(&mut original.at));
            let shared = (latest.choice, latest.at);
            conflict |= refresh_draft_field(&mut constraint, &mut opened, &shared);
            (draft.choice, draft.at) = constraint;
            (original.choice, original.at) = opened;
            conflict |= refresh_draft_field(
                &mut draft.deadline,
                &mut original.deadline,
                &latest.deadline,
            );
            draft.summary = latest.summary;
            draft.original_placement = latest.original_placement;
        }
        conflict
    }
}

fn schedule_summary(
    ui: &mut egui::Ui,
    plan: &Plan,
    schedule: &Schedule,
    index: usize,
    preview: bool,
) {
    let task = &plan.tasks[index];
    let timing = &schedule.rows[index];
    let summary = plan.is_summary(index);
    let predecessor_ids: HashSet<_> = task.predecessors.iter().copied().collect();
    ui.separator();
    let heading = if preview {
        "Schedule preview"
    } else {
        "Current schedule"
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new(heading).strong());
        if timing.critical() {
            ui.label(
                RichText::new("Critical")
                    .color(ui.visuals().error_fg_color)
                    .strong(),
            );
        }
    });
    if !timing.scheduled {
        ui.label(plan.explain_start(timing));
        return;
    }
    egui::Grid::new("task-info-dates")
        .spacing([18.0, 6.0])
        .show(ui, |ui| {
            for (label, value) in [
                (
                    "Start",
                    crate::locale::get().weekday_date_time(timing.start.datetime()),
                ),
                (
                    "Finish",
                    crate::locale::get().weekday_date_time(timing.finish.datetime()),
                ),
                (
                    "Duration",
                    if timing.duration_basis.is_working() {
                        working_time(timing.duration)
                    } else {
                        timing
                            .duration_input()
                            .display_with_units(plan.work_time_units)
                            .to_string()
                    },
                ),
                (
                    "Total slack",
                    timing.slack.map_or_else(
                        || "—".into(),
                        |value| {
                            let text = if timing.duration_basis.is_working() {
                                working_time(value)
                            } else {
                                TaskDuration {
                                    estimated: None,
                                    length: value,
                                    basis: timing.duration_basis,
                                }
                                .to_string()
                            };
                            if timing.negative_slack {
                                format!("−{text}")
                            } else {
                                text
                            }
                        },
                    ),
                ),
            ] {
                ui.label(RichText::new(label).weak());
                ui.label(value);
                ui.end_row();
            }
        });
    ui.separator();
    ui.label(RichText::new("Start driver").strong());
    ui.label(plan.explain_start(timing));
    crate::procurement_view::task_summary(ui, plan, schedule, task.id);
    ui.add_space(3.0);
    if summary {
        task_list(
            ui,
            "Child tasks",
            plan.tasks[index + 1..plan.subtree_end(index)]
                .iter()
                .filter(|child| child.depth == task.depth + 1),
        );
    } else {
        task_list(
            ui,
            "Linked predecessors",
            plan.tasks
                .iter()
                .filter(|predecessor| predecessor_ids.contains(&predecessor.id)),
        );
        ui.add_space(3.0);
        task_list(
            ui,
            "Successors",
            plan.tasks
                .iter()
                .filter(|successor| successor.predecessors.contains(&task.id)),
        );
    }
}

fn working_time(duration: WorkDuration) -> String {
    let minutes = duration.minutes();
    let (amount, unit) = if minutes.is_multiple_of(MINUTES_PER_DAY) {
        (minutes / MINUTES_PER_DAY, "day")
    } else if minutes.is_multiple_of(MINUTES_PER_HOUR) {
        (minutes / MINUTES_PER_HOUR, "hour")
    } else {
        (minutes, "minute")
    };
    let plural = if amount == 1 { "" } else { "s" };
    format!("{amount} working {unit}{plural}")
}

fn task_list<'a>(ui: &mut egui::Ui, heading: &str, tasks: impl Iterator<Item = &'a Task>) {
    ui.label(RichText::new(heading).strong());
    let mut tasks = tasks.peekable();
    if tasks.peek().is_none() {
        ui.label(RichText::new("None").weak());
    }
    for task in tasks {
        ui.label(format!("#{}  {}", task.id, task.name));
    }
}

impl TaskInformation {
    fn basic_dirty(&self) -> bool {
        let constraint = |draft: &TaskDraft| {
            draft
                .dates
                .as_ref()
                .map(|dates| (dates.choice, dates.at.clone(), dates.deadline.clone()))
        };
        self.draft.name != self.original.name
            || self.draft.duration != self.original.duration
            || self.draft.milestone != self.original.milestone
            || self.draft.predecessors != self.original.predecessors
            || self.draft.manual != self.original.manual
            || constraint(&self.draft) != constraint(&self.original)
    }

    pub(crate) fn dirty(&self) -> bool {
        self.basic_dirty()
            || self.required_items != self.original_items
            || self.comment.dirty()
            || self.cells.values().any(CellDraft::dirty)
    }

    pub(crate) fn focus_window(&mut self) {
        self.focus_window = true;
    }

    pub(crate) fn confirm_quit(&mut self) {
        self.confirm_close = Some(ConfirmClose::Quit);
        self.focus_window();
    }

    pub(super) fn finish_confirmation(&mut self, session: &Session, applied: bool) {
        if std::mem::take(&mut self.awaiting_finish) {
            if applied {
                self.reset_draft(session);
            } else {
                self.confirm_close = None;
            }
        }
    }

    fn reset_draft(&mut self, session: &Session) {
        let plan = session.plan();
        if let Some(row) = plan.index(self.id) {
            let draft = TaskDraft::edit(
                plan,
                &plan.tasks[row],
                &session.schedule().rows[row],
                plan.is_summary(row),
            );
            self.draft = draft;
            self.draft.focus_name = false;
            self.original = self.draft.clone();
            self.required_items = plan.procurement.required_for(self.id);
            self.original_items.clone_from(&self.required_items);
            self.comment = CellDraft::from_comment(plan, self.id);
            self.cells.clear();
            self.preview = None;
        }
    }

    fn refresh_cells(&mut self, app: &App, row: usize) -> bool {
        let plan = app.session.plan();
        self.cells
            .iter_mut()
            .fold(false, |conflict, (&column, field)| {
                if matches!(column, Column::Custom(id) if !plan.custom_fields.contains_key(&id))
                    || !app.gantt_cell_editable(row, column)
                {
                    return conflict || field.original != field.value;
                }
                let current = app.cell_text(self.id, column);
                workspace::refresh_draft_field(&mut field.value, &mut field.original, &current)
                    || conflict
            })
    }

    pub(crate) fn command(
        &self,
        app: &App,
        row: usize,
        include_comment: bool,
    ) -> Result<Option<Command>, String> {
        let plan = app.session.plan();
        let schedule = app.session.schedule();
        let timing = &schedule.rows[row];
        let date_input = crate::locale::DateInput::near(plan, &schedule.rows, row);
        let mut draft = self.draft.clone();
        let mut changes = gantt_fields::TaskEdits::new(plan, schedule, row);
        let mut other = Vec::new();
        let mut manual_dates_changed = false;
        for (tab, _) in Tab::ALL {
            for column in tab.columns(plan) {
                let Some(field) = self
                    .cells
                    .get(&column)
                    .filter(|field| field.value != field.original)
                else {
                    continue;
                };
                if !app.gantt_cell_editable(row, column) {
                    return Err(format!(
                        "{} is no longer editable for this task.",
                        column_label(plan, column)
                    ));
                }
                let value = field.value.trim();
                let annotate = |error| format!("{}. {error}", column_label(plan, column));
                match column {
                    Column::Resources => changes.resources(value).map_err(annotate)?,
                    Column::Field(field) => changes.edit(field, value).map_err(annotate)?,
                    Column::Start | Column::Finish => {
                        if let Some(manual) = &mut draft.manual {
                            crate::edit_manual_cell(
                                manual,
                                column,
                                value,
                                plan.work_time_units,
                                date_input,
                            );
                            manual_dates_changed = true;
                        } else {
                            let finish = column == Column::Finish;
                            let time = if finish {
                                timing.finish.time
                            } else {
                                timing.start.time
                            };
                            let at = date_input.gantt(value, time).map_err(annotate)?;
                            other.push(Command::SetTaskDate {
                                id: self.id,
                                finish,
                                at,
                            });
                        }
                    }
                    _ => {
                        if let Some(command) = task_cell_command(
                            plan,
                            &schedule.rows,
                            row,
                            column,
                            &field.value,
                            &field.original,
                        )
                        .map_err(annotate)?
                        {
                            other.push(command);
                        }
                    }
                }
            }
        }
        let mut commands = Vec::new();
        if self.basic_dirty() || manual_dates_changed {
            match draft.command(&app.session)? {
                Command::Batch(basic) => commands.extend(basic),
                basic => commands.push(basic),
            }
        }
        for command in changes.finish() {
            match command {
                Command::SetTaskResources { .. }
                | Command::SetTaskProgress {
                    edit: TaskProgressEdit::ActualFinish(None),
                    ..
                } => {
                    commands.push(command);
                }
                _ => other.push(command),
            }
        }
        commands.extend(other);
        if self.required_items != self.original_items {
            if !app.view_editable(ScheduleView::Procurement) {
                return Err("Required items are no longer editable.".into());
            }
            commands.push(Command::Procurement(PurchaseEdit::Require {
                task: self.id,
                items: self.required_items.clone(),
            }));
        }
        if include_comment && self.comment.dirty() {
            if !app.can_edit_task_details() {
                return Err("The task comment is no longer editable.".into());
            }
            let mut comment = plan.comments.get(&self.id).cloned().unwrap_or_default();
            comment.text.clone_from(&self.comment.value);
            commands.push(Command::SetTaskComment {
                id: self.id,
                comment: Some(comment),
            });
        }
        Ok(match commands.len() {
            0 => None,
            1 => commands.pop(),
            _ => Some(Command::Batch(commands)),
        })
    }

    fn field_grid(
        &mut self,
        app: &App,
        ui: &mut egui::Ui,
        row: usize,
        highlights: &mut DialogHighlights<'_, PresenceTaskColumn>,
    ) -> bool {
        let plan = app.session.plan();
        let timing = &app.session.schedule().rows[row];
        let access = app.project_access();
        let mut changed = false;
        let mut shown = false;
        egui::Grid::new(("task-information-fields", self.tab as u8))
            .num_columns(2)
            .spacing([14.0, 8.0])
            .show(ui, |ui| {
                for column in self.tab.columns(plan) {
                    if !workspace::can_read_column(access, column)
                        || !crate::task_cell_editable(plan, row, column)
                        || matches!(column, Column::Start | Column::Finish)
                            && self.draft.manual.is_some()
                        || gantt_fields::risk_input(column)
                            && !jacaplan_core::schedule_risk::task_profile_eligible(timing)
                    {
                        continue;
                    }
                    shown = true;
                    let original = app.cell_text(self.id, column);
                    let has_class = self
                        .cells
                        .get(&Column::Field(GanttField::RiskClass))
                        .is_some_and(|draft| !draft.value.is_empty() && draft.value != "None");
                    let field = self
                        .cells
                        .entry(column)
                        .or_insert_with(|| CellDraft::new(original));
                    let label = column_label(plan, column);
                    let old = field.value.clone();
                    let enabled = app.gantt_cell_editable(row, column);
                    let choices = gantt_fields::choices(plan, timing, column);
                    let presence = workspace::presence_column(column);
                    let caption = ui.label(&label);
                    if column == Column::Resources {
                        let response = ui
                            .add_enabled_ui(enabled, |ui| {
                                crate::table::resource_picker::task_field(
                                    ui,
                                    Id::new(("task-resources", self.id)),
                                    &mut field.value,
                                    plan,
                                )
                            })
                            .inner
                            .labelled_by(caption.id);
                        highlights.field(presence, response);
                    } else if choices.is_empty() {
                        let hint = match column {
                            Column::Start | Column::Finish => "Use Auto to clear the date",
                            Column::Field(GanttField::Successors) => "Task IDs, e.g. 4FS",
                            _ => "",
                        };
                        let response = ui
                            .add_enabled(
                                enabled,
                                TextEdit::singleline(&mut field.value)
                                    .hint_text(hint)
                                    .desired_width(f32::INFINITY)
                                    .return_key(None),
                            )
                            .labelled_by(caption.id);
                        highlights.field(presence, response);
                    } else if column == Column::Field(GanttField::RiskRange) {
                        if !has_class {
                            field.value.clear();
                        }
                        ui.add_enabled_ui(enabled && has_class, |ui| {
                            ui.horizontal(|ui| {
                                let input = ui
                                    .add(
                                        TextEdit::singleline(&mut field.value)
                                            .desired_width(184.0)
                                            .hint_text("2d to 4d")
                                            .return_key(None),
                                    )
                                    .labelled_by(caption.id);
                                highlights.field(presence, input);
                                menu::combo(("range-choices", self.id))
                                    .selected_text("Presets")
                                    .show_ui(ui, |ui| {
                                        for choice in &choices {
                                            ui.selectable_value(
                                                &mut field.value,
                                                choice.clone(),
                                                choice,
                                            );
                                        }
                                    });
                            });
                        });
                    } else {
                        ui.add_enabled_ui(enabled, |ui| {
                            let display = if field.value.is_empty()
                                && column == Column::Field(GanttField::RiskClass)
                            {
                                "None"
                            } else if field.value.is_empty() {
                                "Choose a value"
                            } else {
                                &field.value
                            };
                            let combo = menu::combo(("task-field", column))
                                .selected_text(display)
                                .show_ui(ui, |ui| {
                                    if matches!(column, Column::Custom(_)) {
                                        ui.selectable_value(
                                            &mut field.value,
                                            String::new(),
                                            "Clear",
                                        );
                                    }
                                    for choice in &choices {
                                        ui.selectable_value(
                                            &mut field.value,
                                            choice.clone(),
                                            choice,
                                        );
                                    }
                                });
                            highlights.field(presence, combo.response.labelled_by(caption.id));
                        });
                    }
                    ui.end_row();
                    changed |= old != field.value;
                }
            });
        if !shown && self.tab == Tab::Custom {
            ui.weak("This project has no editable task custom fields here.");
        }
        changed
    }

    fn comment_max_height(ui: &egui::Ui) -> f32 {
        (ui.ctx().screen_rect().height() - 310.0).max(90.0)
    }

    fn comment_editor(&mut self, ui: &mut egui::Ui, editable: bool) {
        let label = ui.strong("Comment");
        let min_height = 52.0;
        let max_height = Self::comment_max_height(ui);
        let height = self.comment_height.clamp(min_height, max_height);
        let mut read_only;
        let text: &mut dyn egui::TextBuffer = if editable {
            &mut self.comment.value
        } else {
            read_only = self.comment.value.as_str();
            &mut read_only
        };
        let changed = egui::ScrollArea::vertical()
            .id_salt("task-information-comment-scroll")
            .max_height(height)
            .min_scrolled_height(0.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add(
                    TextEdit::multiline(text)
                        .id(Id::new(("task-information-comment", self.id)))
                        .hint_text(if editable {
                            "Type a comment"
                        } else {
                            "No comment"
                        })
                        .desired_rows(1)
                        .desired_width(f32::INFINITY)
                        .min_size(egui::vec2(0.0, height)),
                )
                .labelled_by(label.id)
                .changed()
            })
            .inner;
        if changed {
            self.draft.error = None;
        }

        let (_, grip_rect) = ui.allocate_space(egui::vec2(ui.available_width(), 12.0));
        let grip = ui
            .interact(
                grip_rect,
                Id::new(("task-information-comment-resize", self.id)),
                egui::Sense::click_and_drag(),
            )
            .on_hover_cursor(egui::CursorIcon::ResizeVertical)
            .on_hover_text("Drag to resize the comment box");
        ui.ctx()
            .accesskit_node_builder(grip.id, |node| node.set_label("Resize comment box"));
        let center = grip_rect.center();
        let stroke = egui::Stroke::new(1.0_f32, ui.style().interact(&grip).fg_stroke.color);
        for offset in [-2.0, 2.0] {
            ui.painter()
                .hline(center.x - 8.0..=center.x + 8.0, center.y + offset, stroke);
        }
        if grip.is_pointer_button_down_on()
            && let Some(pointer) = grip.interact_pointer_pos()
        {
            let (start_y, start_height) = *self.comment_resize.get_or_insert((pointer.y, height));
            let resized_height = (start_height + pointer.y - start_y).clamp(min_height, max_height);
            if resized_height != height {
                self.comment_height = resized_height;
                ui.ctx().request_repaint();
            }
        } else {
            self.comment_resize = None;
        }
    }

    fn content(&mut self, app: &App, ui: &mut egui::Ui, row: usize, mut conflict: bool) -> Action {
        let plan = app.session.plan();
        let task = &plan.tasks[row];
        let access = app.project_access();
        let summary = plan.is_summary(row);
        let mut highlights = DialogHighlights::new(app.workspace.as_ref(), |target| match target {
            PresenceTarget::Task { task, column } if task == self.id => column,
            _ => None,
        });
        ui.heading("Task information");
        ui.label(RichText::new(format!("#{} · {}", task.id, task.name)).weak());
        ui.horizontal_wrapped(|ui| {
            for (tab, label) in Tab::ALL {
                let visible = match tab {
                    Tab::General => access.tasks.read,
                    Tab::Schedule | Tab::Costs | Tab::Custom => access.can_read_schedule(),
                    Tab::Tracking => access.resources.read,
                    Tab::Resources => access.resources.read,
                    Tab::Risk => access.can_read_schedule_risk(),
                };
                if visible {
                    ui.selectable_value(&mut self.tab, tab, label);
                }
            }
        });
        ui.separator();
        let comment_height = self.comment_height.min(Self::comment_max_height(ui));
        // Wrapped tabs, fonts and validation messages change how much of a
        // native window is available for the scrolling task details.
        let native = ui.ctx().viewport_id() != egui::ViewportId::ROOT;
        let footer_id = ui.make_persistent_id("task-information-footer");
        let footer = ui
            .data(|data| data.get_temp::<f32>(footer_id))
            .unwrap_or(120.0);
        let details_height = if native {
            ui.available_height() - comment_height - footer
        } else {
            ui.ctx().screen_rect().height() - comment_height - 200.0
        };
        let mut action = Action::default();
        let mut enter = false;
        let details = egui::ScrollArea::vertical()
            .id_salt(("task-information", self.tab as u8))
            .min_scrolled_height(32.0)
            .max_height(details_height.max(32.0))
            .show(ui, |ui| {
                let mut changed = if self.tab == Tab::General {
                    let bom = if access.can_read_schedule() && !self.required_items.is_empty() {
                        let numbers = &app.session.schedule().procurement.bom_numbers;
                        crate::procurement_view::bom_label(
                            plan.procurement
                                .items()
                                .iter()
                                .zip(numbers)
                                .filter(|(item, _)| self.required_items.contains(&item.id))
                                .map(|(_, number)| number.as_str()),
                        )
                    } else {
                        String::new()
                    };
                    let (submit, changed) = ui
                        .add_enabled_ui(access.tasks.edit, |ui| {
                            self.draft.form_fields(
                                ui,
                                &mut highlights,
                                false,
                                access.can_read_schedule(),
                                &bom,
                            )
                        })
                        .inner;
                    enter = submit;
                    changed
                } else {
                    self.field_grid(app, ui, row, &mut highlights)
                };
                if self.tab == Tab::General
                    && access.can_read_schedule()
                    && !plan.procurement.is_empty()
                {
                    changed |= ui
                        .add_enabled_ui(app.view_editable(ScheduleView::Procurement), |ui| {
                            crate::procurement_view::required_items(
                                ui,
                                &app.session,
                                self.id,
                                &mut self.required_items,
                            )
                        })
                        .inner;
                }
                if self.tab == Tab::Schedule
                    && let Some(dates) = &mut self.draft.dates
                {
                    let (focused, edited) = ui
                        .add_enabled_ui(access.tasks.edit, |ui| dates.fields(ui, &mut highlights))
                        .inner;
                    enter |= focused
                        && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter));
                    changed |= edited;
                }
                self.draft.focused_column = highlights.focused;
                if changed {
                    self.draft.error = None;
                    let timing = &app.session.schedule().rows[row];
                    conflict =
                        self.refresh(plan, task, timing, summary) || self.refresh_cells(app, row);
                }
                if changed || std::mem::take(&mut self.refresh_preview) {
                    self.preview = (!conflict)
                        .then(|| self.command(app, row, false).ok().flatten())
                        .flatten()
                        .and_then(|command| app.session.preview(command).ok())
                        .filter(|(preview, _)| preview != plan);
                }
                if self.tab == Tab::General
                    && let Some(comment) = plan.comments.get(&task.id)
                {
                    self.comment_preview.show_images(ui, task.id, comment);
                }
                if matches!(self.tab, Tab::General | Tab::Schedule) && access.can_read_schedule() {
                    let (plan, schedule) = self
                        .preview
                        .as_ref()
                        .map_or((plan, app.session.schedule()), |(plan, schedule)| {
                            (plan, schedule)
                        });
                    app.task_schedule_details(ui, plan, schedule, row);
                    schedule_summary(ui, plan, schedule, row, self.preview.is_some());
                }
                if self.tab == Tab::Resources
                    && (!summary || plan.recurring_tasks.contains_key(&task.id))
                {
                    action.assign = ui
                        .add_enabled(
                            access.resources.read && access.resources.edit && !self.dirty(),
                            egui::Button::new("Assign resources"),
                        )
                        .on_disabled_hover_text(
                            "Apply your task changes before opening the assignment editor.",
                        )
                        .clicked();
                }
                if self.tab == Tab::Risk && !summary {
                    action.risk = ui
                        .add_enabled(
                            !self.dirty() && access.can_read_schedule_risk(),
                            egui::Button::new("Task uncertainty"),
                        )
                        .on_disabled_hover_text(
                            "Apply your task changes before opening the uncertainty editor.",
                        )
                        .clicked();
                }
            });
        ui.separator();
        self.comment_editor(ui, app.can_edit_task_details());
        if conflict {
            ui.colored_label(Palette::ui(ui).critical_text, "A collaborator changed a field you edited. Copy your draft before reopening this task.");
        }
        if let Some(error) = &self.draft.error {
            ui.colored_label(ui.visuals().error_fg_color, error);
        }
        ui.separator();
        ui.horizontal(|ui| {
            let dirty = self.dirty();
            let can_save = !conflict && dirty;
            let shortcut = menu::save_shortcut(ui);
            action.save = ui
                .add_enabled(can_save, egui::Button::new("Save changes"))
                .on_hover_text(menu::shortcut(ui.ctx(), Modifiers::COMMAND, Key::S))
                .clicked()
                || can_save && (enter || shortcut);
            action.close = ui.button("Close").clicked();
            menu::editor_status(ui, dirty, "Saved to plan");
        });
        if native {
            let measured = ui.min_rect().bottom() - details.inner_rect.bottom() - comment_height;
            if (measured - footer).abs() > 0.5 {
                ui.data_mut(|data| data.insert_temp(footer_id, measured));
                ui.ctx().request_discard("Measured Task information footer");
            }
        }
        action
    }
}

fn column_label(plan: &Plan, column: Column) -> String {
    match column {
        Column::Field(field) => gantt_fields::label(field).to_owned(),
        Column::Custom(id) => plan.custom_fields.get(&id).map_or_else(
            || "Custom field".to_owned(),
            |field| field.definition.name.clone(),
        ),
        Column::Start => "Start".to_owned(),
        Column::Finish => "Finish".to_owned(),
        Column::Resources => "Resources".to_owned(),
        Column::Progress => "% Complete".to_owned(),
        _ => unreachable!("only supplemental task columns use this form"),
    }
}

impl App {
    pub(crate) fn show_task_information(&mut self, ctx: &egui::Context) {
        let Some(mut information) = self.task_information.take() else {
            return;
        };
        if !self.project_access().tasks.read {
            return;
        }
        let blocked = self.plan_modal_open();
        if blocked && ctx.embed_viewports() {
            self.task_information = Some(information);
            return;
        }
        let id = information.id;
        let plan = self.session.plan();
        let row = plan.index(id);
        if information.source_revision.replace(self.session.revision())
            != Some(self.session.revision())
        {
            information.invalidate_preview();
        }
        let mut conflict = false;
        if let Some(row) = row {
            conflict = information.refresh(
                plan,
                &plan.tasks[row],
                &self.session.schedule().rows[row],
                plan.is_summary(row),
            );
            conflict |= information.refresh_cells(self, row);
        }
        let title = row.map_or_else(
            || "Task information".to_owned(),
            |row| format!("Task information — {}", plan.tasks[row].name),
        );
        let quitting = matches!(information.confirm_close, Some(ConfirmClose::Quit));
        let mut action = ctx.show_viewport_immediate(
            TASK_INFORMATION.id(),
            TASK_INFORMATION.builder(title),
            |window, class| {
                let native = class != egui::ViewportClass::Embedded;
                if native && std::mem::take(&mut information.focus_window) {
                    if quitting {
                        window.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    }
                    window.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                if native && window.input(|input| input.viewport().close_requested()) {
                    if information.dirty() || blocked {
                        window.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                        if !blocked {
                            information.confirm_close.get_or_insert(ConfirmClose::Close);
                        }
                    } else {
                        return Action {
                            close: true,
                            ..Action::default()
                        };
                    }
                }
                if native
                    && !blocked
                    && !egui::Popup::is_any_open(window)
                    && window.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
                    && information.confirm_close.take().is_none()
                {
                    return Action {
                        close: true,
                        ..Action::default()
                    };
                }
                let mut content = |ui: &mut egui::Ui| {
                    if information.confirm_close.is_some() {
                        // A task finish may have needed a second confirmation in the main window.
                        if !blocked && !information.dirty() {
                            return Action { close: true, ..Action::default() };
                        }
                        let choice = ui.add_enabled_ui(!blocked, |ui| {
                            menu::save_changes(ui, if quitting { "Save task changes" } else { "Save" }, row.is_some() && !conflict)
                        }).inner;
                        if row.is_none() || conflict {
                            ui.label("This task changed or was removed. Choose Keep editing to review or copy your draft.");
                        }
                        if choice == menu::SaveChoice::KeepEditing {
                            information.confirm_close = None;
                        }
                        Action {
                            save: choice == menu::SaveChoice::Save,
                            close: choice == menu::SaveChoice::Discard,
                            ..Action::default()
                        }
                    } else if let Some(row) = row {
                        ui.add_enabled_ui(!blocked, |ui| {
                            information.content(self, ui, row, conflict)
                        })
                        .inner
                    } else {
                        ui.heading("Task information");
                        ui.label("This task was removed. You can copy your draft before closing.");
                        egui::ScrollArea::vertical().show(ui, |ui| {
                            information.comment_editor(ui, false);
                            information
                                .draft
                                .fields(ui, &mut DialogHighlights::default());
                            for (&column, field) in &mut information.cells {
                                if field.value != field.original {
                                    ui.label(column_label(plan, column));
                                    ui.text_edit_singleline(&mut field.value);
                                }
                            }
                        });
                        Action {
                            close: ui.button("Close").clicked(),
                            ..Action::default()
                        }
                    }
                };
                if native {
                    egui::CentralPanel::default().show(window, content).inner
                } else {
                    let modal = egui::Modal::new(Id::new("task-information")).show(window, |ui| {
                        ui.set_width(600.0);
                        content(ui)
                    });
                    let close = modal.should_close() && information.confirm_close.take().is_none();
                    Action {
                        close: modal.inner.close || close,
                        ..modal.inner
                    }
                }
            },
        );
        if action.close && information.confirm_close.is_none() && information.dirty() {
            information.confirm_close = Some(ConfirmClose::Close);
            action.close = false;
            ctx.request_repaint();
        }
        if action.assign {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            self.open_assignments(id);
            return;
        }
        if action.risk {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            self.schedule_risk = Some(crate::schedule_risk_dialog::Panel::for_task(plan, id));
        }
        if !action.close
            && action.save
            && let Some(row) = row
        {
            let after_save = information.confirm_close.take();
            if self.edit.is_some() || self.new_task_row.is_some() {
                information.draft.error =
                    Some("Finish the active table edit before saving task changes.".into());
            } else {
                match information.command(self, row, true) {
                    Ok(Some(command)) => {
                        if self.command(command) {
                            information.reset_draft(&self.session);
                            action.close = after_save.is_some();
                        } else if self.finish_forecast.is_some() {
                            information.awaiting_finish = true;
                            information.confirm_close = after_save;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                        } else {
                            information.draft.error =
                                self.error.take().or_else(|| self.status.clone());
                        }
                    }
                    Ok(None) => {
                        information.reset_draft(&self.session);
                        action.close = after_save.is_some();
                    }
                    Err(error) => information.draft.error = Some(error),
                }
            }
            ctx.request_repaint();
            ctx.request_repaint_of(TASK_INFORMATION.id());
        }
        if action.close {
            if self.view == ScheduleView::Network {
                self.network.focus_selection();
            } else if let Some(id) = information.return_focus {
                ctx.memory_mut(|memory| memory.request_focus(id));
            }
            if quitting {
                self.request_app_quit(ctx);
            }
            ctx.request_repaint();
            return;
        }
        self.task_information = Some(information);
    }
}

#[cfg(test)]
mod shared_task_tests {
    use super::*;

    #[test]
    fn a_concurrent_comment_edit_keeps_the_local_text_and_detects_the_conflict() {
        let app = crate::tests::example_app();
        let plan = app.session.plan();
        let task = &plan.tasks[1];
        let timing = &app.session.schedule().rows[1];
        let mut information = TaskInformation::new(plan, task, timing, false, None);
        information.comment.value = "Local draft".into();

        let mut updated = plan.clone();
        updated.comments.insert(
            task.id,
            jacaplan_core::TaskComment {
                text: "Collaborator's comment".into(),
                ..Default::default()
            },
        );
        assert!(information.refresh(&updated, task, timing, false));
        assert_eq!(information.comment.value, "Local draft");
        information.comment.value = "Collaborator's comment".into();
        assert!(!information.refresh(&updated, task, timing, false));
        assert!(!information.dirty());
    }

    #[test]
    fn changing_the_same_task_field_preserves_the_local_draft() {
        let mut session =
            jacaplan_core::Session::new(Plan::new("Shared project", Default::default())).unwrap();
        session
            .execute(Command::Add {
                after: None,
                name: "Original".into(),
                duration: WorkDuration::DAY,
                predecessors: Vec::new(),
            })
            .unwrap();
        let plan = session.plan();
        let timing = &session.schedule().rows[0];
        let task = &plan.tasks[0];
        let mut information = TaskInformation::new(plan, task, timing, false, None);
        information.draft.name = "Local draft".into();
        let mut shared_task = task.clone();
        shared_task.name = "Shared title".into();
        assert!(information.refresh(plan, &shared_task, timing, false));
        assert_eq!(information.draft.name, "Local draft");
        information.draft.name.clone_from(&shared_task.name);
        assert!(!information.refresh(plan, &shared_task, timing, false));
    }
}
