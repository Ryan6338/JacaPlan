use crate::{
    App, ScheduleView, parse_predecessors, parse_task_duration, predecessor_text, theme::Palette,
    workspace::DialogHighlights,
};
use anyhow::{Context, Result, ensure};
use chrono::{NaiveDate, NaiveDateTime, Weekday};
use eframe::egui::{self, Id, Key, Modifiers, RichText, TextEdit};
use jacaplan_core::{
    Calendar, Command, ConstraintKind, DateConstraint, DateFormat, GanttField, Localisation,
    MINUTES_PER_DAY, MINUTES_PER_HOUR, ManualSchedule, NetworkLayout, NetworkPosition, Plan,
    PlanError, Schedule, SchedulePlacement, Session, Task, TaskDates, TaskDuration, TaskId,
    TimeFormat, Timing, WorkDuration,
    server_api::{PresenceTarget, PresenceTaskColumn},
};
use std::collections::{BTreeMap, BTreeSet};

mod task_information;
pub(super) use task_information::TaskInformation;

pub(super) struct FinishForecastDraft {
    pub command: Command,
    pub task: TaskId,
    duration: Option<WorkDuration>,
    assignments: usize,
    review: FinishReview,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FinishReview {
    Current,
    Changed,
    Reopen,
}

impl FinishForecastDraft {
    pub(super) fn new(
        command: Command,
        task: TaskId,
        duration: Option<WorkDuration>,
        assignments: usize,
    ) -> Self {
        Self {
            command,
            task,
            duration,
            assignments,
            review: FinishReview::Current,
        }
    }

    pub(super) fn refresh(&mut self, previous: &Plan, session: &Session) {
        if !matches!(self.command, Command::SetTaskProgress { .. }) {
            self.review = FinishReview::Reopen;
            return;
        }
        let current = session.plan();
        let previous_task = previous
            .index(self.task)
            .map(|index| &previous.tasks[index]);
        let current_task = current.index(self.task).map(|index| &current.tasks[index]);
        if previous_task == current_task
            && previous.assignment_settings(self.task) == current.assignment_settings(self.task)
        {
            return;
        }
        match session.preview(self.command.clone()) {
            Err(PlanError::FinishWithRemainingForecast {
                duration,
                assignments,
                ..
            }) => {
                self.duration = duration;
                self.assignments = assignments;
                self.review = FinishReview::Changed;
            }
            Ok(_) => {
                self.duration = None;
                self.assignments = 0;
                self.review = FinishReview::Changed;
            }
            Err(_) => self.review = FinishReview::Reopen,
        }
    }
}

pub(super) struct TaskDeletion {
    selected: BTreeSet<TaskId>,
    reviewed: BTreeSet<TaskId>,
}

impl TaskDeletion {
    pub(super) fn first_selected(&self) -> Option<TaskId> {
        self.selected.first().copied()
    }
}

fn task_deletion_scope(plan: &Plan, selected: &BTreeSet<TaskId>) -> (Vec<usize>, BTreeSet<TaskId>) {
    let mut roots = Vec::new();
    let mut affected = BTreeSet::new();
    let mut index = 0;
    while index < plan.tasks.len() {
        if selected.contains(&plan.tasks[index].id) {
            roots.push(index);
            let end = plan.subtree_end(index);
            affected.extend(plan.tasks[index..end].iter().map(|task| task.id));
            index = end;
        } else {
            index += 1;
        }
    }
    (roots, affected)
}

pub(super) struct Settings {
    editor: crate::menu::Editor,
    original: CalendarValues,
    currency: String,
    status_date: String,
    reschedule: jacaplan_core::StatusReschedule,
    critical_path: jacaplan_core::CriticalPathOptions,
    name: String,
    start: String,
    finish: String,
    from_finish: bool,
    week: [bool; 7],
    report_week_start: Weekday,
    work_time_units: jacaplan_core::WorkTimeUnits,
    holidays: Vec<(String, String)>,
    localisation: Localisation,
    error: Option<String>,
}

struct CalendarValues {
    name: String,
    currency: String,
    status: (Option<NaiveDate>, jacaplan_core::StatusReschedule),
    dates: (NaiveDate, Option<NaiveDateTime>),
    calendar: Calendar,
    critical_path: jacaplan_core::CriticalPathOptions,
    report_week_start: Weekday,
    work_time_units: jacaplan_core::WorkTimeUnits,
    localisation: Localisation,
}

impl From<&Plan> for CalendarValues {
    fn from(plan: &Plan) -> Self {
        Self {
            name: plan.name.clone(),
            dates: (plan.start, plan.finish_anchor),
            currency: plan.resources.currency.clone(),
            status: (
                plan.resources.status_date,
                plan.resources.status_reschedule(),
            ),
            calendar: plan.calendar.clone(),
            critical_path: plan.critical_path,
            report_week_start: plan.report_week_start,
            work_time_units: plan.work_time_units,
            localisation: plan.localisation,
        }
    }
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
enum TaskDraftTarget {
    Add(Option<TaskId>),
    Edit(TaskId),
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(super) struct TaskDraft {
    target: TaskDraftTarget,
    calendar_start: Option<NaiveDateTime>,
    network_position: Option<NetworkPosition>,
    block_start: Option<String>,
    name: String,
    duration: Option<String>,
    starting_duration: Option<TaskDuration>,
    #[serde(default)]
    milestone: Option<bool>,
    #[serde(default)]
    starting_milestone: Option<bool>,
    predecessors: Option<String>,
    dates: Option<DateDraft>,
    manual: Option<ManualSchedule>,
    starting_manual: Option<ManualSchedule>,
    manual_seed: Option<ManualSchedule>,
    error: Option<String>,
    #[serde(skip)]
    focus_name: bool,
    #[serde(skip)]
    defer_name_focus: bool,
    #[serde(skip)]
    focused_column: Option<PresenceTaskColumn>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
struct DateDraft {
    summary: bool,
    choice: ConstraintChoice,
    original_placement: SchedulePlacement,
    at: String,
    deadline: String,
    #[serde(default)]
    protect_leveling: bool,
    #[serde(default)]
    starting_protection: bool,
    #[serde(default)]
    rollup_milestone: bool,
    #[serde(default)]
    starting_rollup: bool,
    #[serde(default)]
    show_rollup: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
enum ConstraintChoice {
    Flexible(SchedulePlacement),
    Dated(ConstraintKind),
}

impl ConstraintChoice {
    fn label(self) -> String {
        match self {
            Self::Flexible(SchedulePlacement::ProjectDefault) => "Project default".into(),
            Self::Flexible(SchedulePlacement::AsSoonAsPossible) => "As soon as possible".into(),
            Self::Flexible(SchedulePlacement::AsLateAsPossible) => "As late as possible".into(),
            Self::Dated(kind) => kind.to_string(),
        }
    }
}

fn date_with_default_time(
    input: crate::locale::DateInput<'_>,
    text: &str,
    finish: bool,
) -> Result<NaiveDateTime> {
    let time = chrono::NaiveTime::from_hms_opt(if finish { 17 } else { 8 }, 0, 0).unwrap();
    input.at(text, time).context("Invalid date")
}

impl DateDraft {
    fn new(plan: &Plan, task: TaskId, summary: bool, milestone: bool) -> Self {
        let constraint = plan.constraint(task);
        let placement = plan.placement(task);
        let protect_leveling = plan
            .task_rules
            .get(&task)
            .is_some_and(|rules| rules.prevent_leveling_split);
        let rollup_milestone = plan
            .task_rules
            .get(&task)
            .is_some_and(|rules| rules.rollup_milestone);
        let format = |at: chrono::NaiveDateTime| crate::locale::get().input_date_time(at);
        Self {
            summary,
            choice: constraint.map_or(ConstraintChoice::Flexible(placement), |rule| {
                ConstraintChoice::Dated(rule.kind)
            }),
            original_placement: placement,
            at: constraint.map(|rule| format(rule.at)).unwrap_or_default(),
            deadline: plan.deadline(task).map(format).unwrap_or_default(),
            protect_leveling,
            starting_protection: protect_leveling,
            rollup_milestone,
            starting_rollup: rollup_milestone,
            show_rollup: milestone || rollup_milestone,
        }
    }

    fn value(&self, input: crate::locale::DateInput<'_>) -> std::result::Result<TaskDates, String> {
        let constraint = match self.choice {
            ConstraintChoice::Dated(kind) => Some(
                date_with_default_time(input, &self.at, kind.on_finish())
                    .map(|at| DateConstraint { kind, at })
                    .map_err(|_| {
                        let locale = crate::locale::get();
                        format!(
                            "Enter a constraint date as {} or {}.",
                            locale.date_hint(),
                            locale.date_time_hint()
                        )
                    })?,
            ),
            ConstraintChoice::Flexible(_) => None,
        };
        let deadline = (!self.deadline.trim().is_empty())
            .then(|| {
                date_with_default_time(input, &self.deadline, true).map_err(|_| {
                    let locale = crate::locale::get();
                    format!(
                        "Enter a deadline as {} or {}.",
                        locale.date_hint(),
                        locale.date_time_hint()
                    )
                })
            })
            .transpose()?;
        Ok(TaskDates {
            constraint,
            deadline,
        })
    }

    fn fields(
        &mut self,
        ui: &mut egui::Ui,
        highlights: &mut DialogHighlights<'_, PresenceTaskColumn>,
    ) -> (bool, bool) {
        let mut focused = false;
        let mut changed = false;
        egui::CollapsingHeader::new("Scheduling rules")
            .default_open(
                self.choice != ConstraintChoice::Flexible(SchedulePlacement::ProjectDefault)
                    || !self.deadline.is_empty()
                    || self.protect_leveling
                    || self.rollup_milestone,
            )
            .show(ui, |ui| {
                egui::Grid::new("task-date-rules")
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .show(ui, |ui| {
                        let before = self.choice;
                        ui.label("Constraint");
                        let constraint = crate::menu::combo("constraint-kind")
                            .selected_text(self.choice.label())
                            .show_ui(ui, |ui| {
                                let flexible = [
                                    SchedulePlacement::ProjectDefault,
                                    SchedulePlacement::AsSoonAsPossible,
                                    SchedulePlacement::AsLateAsPossible,
                                ];
                                let choices =
                                    flexible.into_iter().map(ConstraintChoice::Flexible).chain(
                                        ConstraintKind::ALL
                                            .into_iter()
                                            .map(ConstraintChoice::Dated),
                                    );
                                for choice in choices.filter(|choice| {
                                    !self.summary
                                        || matches!(
                                            choice,
                                            ConstraintChoice::Flexible(
                                                SchedulePlacement::ProjectDefault
                                            ) | ConstraintChoice::Dated(
                                                ConstraintKind::StartNoEarlier
                                            )
                                        )
                                }) {
                                    ui.selectable_value(&mut self.choice, choice, choice.label());
                                }
                            })
                            .response;
                        highlights.field(
                            PresenceTaskColumn::Field(GanttField::ConstraintType),
                            constraint,
                        );
                        ui.end_row();
                        changed |= before != self.choice;
                        if matches!(self.choice, ConstraintChoice::Dated(_)) {
                            let input = highlights.field(
                                PresenceTaskColumn::Field(GanttField::ConstraintDate),
                                task_field(
                                    ui,
                                    "Constraint date",
                                    &mut self.at,
                                    &crate::locale::get().date_time_hint(),
                                ),
                            );
                            changed |= input.changed();
                            focused |= input.has_focus();
                        }
                        let input = highlights.field(
                            PresenceTaskColumn::Field(GanttField::Deadline),
                            task_field(
                                ui,
                                "Deadline",
                                &mut self.deadline,
                                &format!("Optional · {}", crate::locale::get().date_time_hint()),
                            ),
                        );
                        changed |= input.changed();
                        focused |= input.has_focus();
                        ui.end_row();
                        if !self.summary {
                            ui.label("Leveling");
                            changed |= ui
                                .checkbox(&mut self.protect_leveling, "Keep work together")
                                .changed();
                            ui.end_row();
                            if self.show_rollup {
                                ui.label("Milestone");
                                changed |= ui
                                    .checkbox(
                                        &mut self.rollup_milestone,
                                        "Show on collapsed summary bars",
                                    )
                                    .changed();
                                ui.end_row();
                            }
                        }
                    });
            });
        (focused, changed)
    }
}

pub(super) struct SplitDraft {
    pub(super) id: TaskId,
    inserted: Option<usize>,
    focus: bool,
    original: Vec<jacaplan_core::TaskSplit>,
    rows: Vec<(String, String)>,
    suggested: (String, String),
}

fn task_splits(plan: &Plan, task: TaskId) -> &[jacaplan_core::TaskSplit] {
    plan.resources
        .tasks
        .get(&task)
        .map_or(&[], |task| &task.planning.splits)
}

fn split_rows(splits: &[jacaplan_core::TaskSplit]) -> Vec<(String, String)> {
    splits
        .iter()
        .map(|split| {
            (
                split.pause.format("%Y-%m-%d %H:%M").to_string(),
                split.resume.format("%Y-%m-%d %H:%M").to_string(),
            )
        })
        .collect()
}

impl TaskDraft {
    pub(super) fn new(after: Option<TaskId>, milestone: bool) -> Self {
        Self {
            target: TaskDraftTarget::Add(after),
            calendar_start: None,
            network_position: None,
            block_start: None,
            name: String::new(),
            duration: (!milestone).then(|| "1d".into()),
            starting_duration: None,
            milestone: None,
            starting_milestone: None,
            predecessors: Some(String::new()),
            dates: None,
            manual: None,
            starting_manual: None,
            manual_seed: None,
            error: None,
            focus_name: true,
            defer_name_focus: false,
            focused_column: None,
        }
    }

    pub(super) fn on_network(position: Option<NetworkPosition>, milestone: bool) -> Self {
        Self {
            network_position: position,
            defer_name_focus: true,
            ..Self::new(None, milestone)
        }
    }

    pub(super) fn on_calendar(start: NaiveDateTime, milestone: bool) -> Self {
        Self {
            calendar_start: Some(start),
            ..Self::new(None, milestone)
        }
    }

    pub(super) fn time_block(after: Option<TaskId>) -> Self {
        Self {
            block_start: Some(String::new()),
            ..Self::new(after, false)
        }
    }

    fn edit(plan: &Plan, task: &Task, timing: &Timing, summary: bool) -> Self {
        let mut duration = if timing.scheduled {
            timing.duration_input()
        } else {
            task.duration_input()
        };
        duration.estimated = Some(timing.estimated);
        let milestone = (!summary && !timing.duration.is_zero()).then_some(timing.milestone);
        let starting_manual = plan.manual_schedule(task.id).cloned();
        Self {
            target: TaskDraftTarget::Edit(task.id),
            calendar_start: None,
            network_position: None,
            block_start: None,
            name: task.name.clone(),
            duration: (!summary).then(|| {
                duration
                    .display_with_units(plan.work_time_units)
                    .to_string()
            }),
            starting_duration: Some(duration),
            milestone,
            starting_milestone: milestone,
            predecessors: Some(predecessor_text(plan, task)),
            dates: Some(DateDraft::new(plan, task.id, summary, timing.milestone)),
            manual: starting_manual.clone(),
            starting_manual,
            manual_seed: Some(ManualSchedule::from_timing(timing)),
            error: None,
            focus_name: true,
            defer_name_focus: false,
            focused_column: None,
        }
    }

    fn command(&self, session: &Session) -> std::result::Result<Command, String> {
        let next_task = session.next_task_id();
        let plan = session.plan();
        let units = plan.work_time_units;
        let row = match self.target {
            TaskDraftTarget::Edit(id) => plan.index(id),
            TaskDraftTarget::Add(after) => after
                .and_then(|id| plan.index(id))
                .map(|i| plan.subtree_end(i)),
        }
        .unwrap_or(plan.tasks.len());
        let rows = &session.schedule().rows;
        let input = match self.target {
            TaskDraftTarget::Edit(_) => crate::locale::DateInput::near(plan, rows, row),
            TaskDraftTarget::Add(_) => crate::locale::DateInput::insertion(plan, rows, row),
        };
        let name = self.name.trim();
        if name.is_empty() {
            return Err("Enter a task name.".into());
        }
        let name = name.to_owned();
        let duration = if self.manual.is_none() {
            self.duration
                .as_deref()
                .map(|text| parse_task_duration(text, units))
                .transpose()?
        } else {
            None
        };
        let predecessors = self
            .predecessors
            .as_deref()
            .map(|text| parse_predecessors(text, units))
            .transpose()?
            .unwrap_or_default();
        Ok(match self.target {
            TaskDraftTarget::Add(after) => {
                if let Some(start) = &self.block_start {
                    let start = (!start.trim().is_empty())
                        .then(|| date_with_default_time(input, start, false))
                        .transpose()
                        .map_err(|_| {
                            let locale = crate::locale::get();
                            format!(
                                "Enter the start as {} or {}.",
                                locale.date_hint(),
                                locale.date_time_hint()
                            )
                        })?;
                    return Ok(Command::AddTimeBlock {
                        after,
                        name,
                        duration: duration.unwrap_or_default(),
                        predecessors,
                        start,
                    });
                }
                let add = Command::AddLinked {
                    after,
                    name,
                    duration: duration.unwrap_or_default(),
                    predecessors,
                };
                if let Some(at) = self.calendar_start {
                    Command::Batch(vec![
                        add,
                        Command::SetTaskRules {
                            id: next_task,
                            constraint: Some(DateConstraint {
                                kind: ConstraintKind::StartNoEarlier,
                                at,
                            }),
                            deadline: None,
                        },
                    ])
                } else {
                    add
                }
            }
            TaskDraftTarget::Edit(id) => {
                let fields = Command::EditLinked {
                    id,
                    name,
                    duration: duration.filter(|&value| Some(value) != self.starting_duration),
                    predecessors,
                    dates: self
                        .dates
                        .as_ref()
                        .map(|dates| dates.value(input))
                        .transpose()?,
                };
                let mut commands = Vec::new();
                if self.manual != self.starting_manual {
                    let mut schedule = self.manual.clone();
                    if let Some(manual) = &mut schedule {
                        manual.start = input.manual_text(&manual.start);
                        manual.finish = input.manual_text(&manual.finish);
                    }
                    if let Some(manual) = &mut schedule
                        && self
                            .starting_manual
                            .as_ref()
                            .or(self.manual_seed.as_ref())
                            .is_none_or(|previous| previous.duration != manual.duration)
                    {
                        manual.duration = crate::manual_duration_input(&manual.duration, units);
                    }
                    commands.push(Command::SetManualSchedule { id, schedule });
                }
                commands.push(fields);
                if self.milestone != self.starting_milestone
                    && let Some(marked) = self.milestone
                {
                    commands.push(Command::SetTaskMilestone { id, marked });
                }
                if let Some(dates) = &self.dates
                    && let ConstraintChoice::Flexible(placement) = dates.choice
                    && placement != dates.original_placement
                {
                    commands.push(Command::SetTaskPlacement { id, placement });
                }
                if let Some(dates) = &self.dates
                    && dates.protect_leveling != dates.starting_protection
                {
                    commands.push(Command::SetTaskLevelingProtection {
                        id,
                        protect: dates.protect_leveling,
                    });
                }
                if let Some(dates) = &self.dates
                    && dates.rollup_milestone != dates.starting_rollup
                {
                    commands.push(Command::SetMilestoneRollup {
                        id,
                        show: dates.rollup_milestone,
                    });
                }
                if commands.len() == 1 {
                    commands.pop().unwrap()
                } else {
                    Command::Batch(commands)
                }
            }
        })
    }

    fn fields(
        &mut self,
        ui: &mut egui::Ui,
        highlights: &mut DialogHighlights<'_, PresenceTaskColumn>,
    ) -> (bool, bool) {
        self.form_fields(ui, highlights, true, true, "")
    }

    fn form_fields(
        &mut self,
        ui: &mut egui::Ui,
        highlights: &mut DialogHighlights<'_, PresenceTaskColumn>,
        include_rules: bool,
        show_mode: bool,
        bom: &str,
    ) -> (bool, bool) {
        use PresenceTaskColumn as Column;
        let (mut focused, mut changed) = egui::Grid::new("task-draft-fields")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                let mut changed = false;
                if show_mode && let Some(seed) = &self.manual_seed {
                    let mut enabled = self.manual.is_some();
                    ui.label("Schedule mode");
                    let mode = ui.checkbox(&mut enabled, "Manual");
                    if highlights
                        .field(Column::Field(GanttField::Mode), mode)
                        .changed()
                    {
                        self.manual = enabled
                            .then(|| self.starting_manual.clone().unwrap_or_else(|| seed.clone()));
                        changed = true;
                    }
                    ui.end_row();
                }
                let name = task_field(ui, "Task name", &mut self.name, "");
                if std::mem::take(&mut self.defer_name_focus) {
                    // The gesture opening the modal can still own focus in this frame.
                    ui.ctx().request_repaint();
                } else if std::mem::take(&mut self.focus_name) {
                    name.request_focus();
                }
                let name = highlights.field(Column::Name, name);
                let mut field_focused = name.has_focus();
                changed |= name.changed();
                if let Some(manual) = &mut self.manual {
                    for (column, label, field, hint) in [
                        (
                            Column::Start,
                            "Start",
                            &mut manual.start,
                            "YYYY-MM-DD or text",
                        ),
                        (
                            Column::Finish,
                            "Finish",
                            &mut manual.finish,
                            "YYYY-MM-DD or text",
                        ),
                        (
                            Column::Duration,
                            "Duration",
                            &mut manual.duration,
                            "e.g. 2h or TBD",
                        ),
                    ] {
                        let field = highlights.field(column, task_field(ui, label, field, hint));
                        field_focused |= field.has_focus();
                        changed |= field.changed();
                    }
                } else if let Some(duration) = &mut self.duration {
                    let field = highlights.field(
                        Column::Duration,
                        task_field(ui, "Duration", duration, "e.g. 1d 3h 30m or 3d?"),
                    );
                    field_focused |= field.has_focus();
                    changed |= field.changed();
                }
                if let Some(predecessors) = &mut self.predecessors {
                    let field = if bom.is_empty() {
                        task_field(ui, "Predecessors", predecessors, "e.g. 2, 5SS+2h, 8FF-1d")
                    } else {
                        let label = ui.label("Predecessors");
                        let field = ui
                            .horizontal(|ui| {
                                let width = (ui.available_width() * 0.55).max(90.0);
                                let response = ui
                                    .add(
                                        TextEdit::singleline(predecessors)
                                            .desired_width(width)
                                            .return_key(None),
                                    )
                                    .labelled_by(label.id);
                                let separator = if predecessors.trim().is_empty() {
                                    ""
                                } else {
                                    "; "
                                };
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(format!("{separator}{bom}"))
                                            .color(Palette::ui(ui).muted),
                                    )
                                    .wrap(),
                                );
                                response
                            })
                            .inner;
                        ui.end_row();
                        field
                    };
                    let field = highlights.field(Column::Predecessors, field);
                    field_focused |= field.has_focus();
                    changed |= field.changed();
                }
                if let Some(milestone) = &mut self.milestone {
                    ui.label("Milestone");
                    changed |= ui.checkbox(milestone, "Mark as a milestone").changed();
                    ui.end_row();
                }
                if let Some(start) = &mut self.block_start {
                    let field = task_field(
                        ui,
                        "Start no earlier than",
                        start,
                        &format!("{} · optional", crate::locale::get().date_hint()),
                    );
                    field_focused |= field.has_focus();
                    changed |= field.changed();
                }
                (field_focused, changed)
            })
            .inner;
        if include_rules && let Some(dates) = &mut self.dates {
            let (date_focused, date_changed) = dates.fields(ui, highlights);
            focused |= date_focused;
            changed |= date_changed;
        }
        let enter = focused && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter));
        self.focused_column = highlights.focused;
        (enter, changed)
    }
}

impl Settings {
    pub(super) fn new(plan: &Plan, schedule: &Schedule) -> Self {
        let finish = plan
            .finish_anchor
            .or_else(|| schedule.finish.map(|at| at.datetime()))
            .unwrap_or_else(|| plan.start.and_hms_opt(17, 0, 0).unwrap());
        let start = if plan.finish_anchor.is_some() {
            schedule.start.map_or(plan.start, |at| at.date)
        } else {
            plan.start
        };
        let locale = plan.localisation;
        Self {
            original: plan.into(),
            editor: crate::menu::Editor::default(),
            name: plan.name.clone(),
            currency: plan.resources.currency.clone(),
            status_date: plan
                .resources
                .status_date
                .map_or_else(String::new, |day| locale.input_date(day)),
            reschedule: plan.resources.status_reschedule(),
            critical_path: plan.critical_path,
            start: locale.input_date(start),
            finish: locale.input_date_time(finish),
            from_finish: plan.finish_anchor.is_some(),
            week: plan.calendar.working_week,
            report_week_start: plan.report_week_start,
            work_time_units: plan.work_time_units,
            holidays: plan
                .calendar
                .holidays
                .iter()
                .map(|(date, name)| (locale.input_date(*date), name.clone()))
                .collect(),
            localisation: locale,
            error: None,
        }
    }

    fn resource_fields(
        &mut self,
        ui: &mut egui::Ui,
        currency_writable: bool,
        status_writable: bool,
    ) {
        use jacaplan_core::StatusReschedule::*;
        let currency = ui.label("Project currency");
        ui.add_enabled(
            currency_writable,
            TextEdit::singleline(&mut self.currency).desired_width(80.0),
        )
        .labelled_by(currency.id)
        .on_hover_text("Enter a three-letter code such as AUD. Amounts keep their numeric values.");
        ui.end_row();
        let date = ui.label("Status date");
        ui.add_enabled(
            status_writable,
            TextEdit::singleline(&mut self.status_date).hint_text(self.localisation.date_hint()),
        )
        .labelled_by(date.id)
        .on_hover_text("Reporting cutoff. Clear the date to remove it.");
        ui.end_row();
        let caption = ui.label("Unfinished work");
        let label = |mode| match mode {
            KeepSchedule => "Keep current schedule",
            FromStatusDate => "Move from status date",
            AfterStatusDate => "Move after status date",
        };
        ui.add_enabled_ui(status_writable, |ui| {
            crate::menu::combo("project-status-reschedule")
                .selected_text(label(self.reschedule))
                .show_ui(ui, |ui| {
                    for mode in [KeepSchedule, FromStatusDate, AfterStatusDate] {
                        ui.selectable_value(&mut self.reschedule, mode, label(mode));
                    }
                })
                .response
                .labelled_by(caption.id);
        });
        ui.end_row();
    }

    /// Switch formats, rewriting typed dates so they keep their meaning.
    fn set_localisation(&mut self, localisation: Localisation) {
        let old = self.localisation;
        if old == localisation {
            return;
        }
        let rewrite = |text: &mut String| {
            if let Some(date) = old.parse_date(text) {
                *text = localisation.input_date(date);
            }
        };
        rewrite(&mut self.start);
        rewrite(&mut self.status_date);
        for (date, _) in &mut self.holidays {
            rewrite(date);
        }
        if let Some(at) = old.parse_date_time(&self.finish) {
            self.finish = localisation.input_date_time(at);
        } else if let Some(date) = old.parse_date(&self.finish) {
            self.finish = localisation.input_date(date);
        }
        self.localisation = localisation;
    }

    fn command(&self, plan: &Plan) -> Result<Option<Command>> {
        let locale = self.localisation;
        let reference = crate::locale::DateInput::project(plan).reference();
        let parse = |text: &str| {
            locale.parse_date_near(text, reference).with_context(|| {
                format!("Use {} for the date '{}'", locale.date_hint(), text.trim())
            })
        };
        let finish = if self.from_finish {
            if let Some(original) = self.original.dates.1
                && self.finish.trim() == locale.input_date_time(original)
            {
                Some(original)
            } else {
                Some(
                    locale
                        .parse_date_near(&self.finish, reference)
                        .and_then(|date| date.and_hms_opt(17, 0, 0))
                        .or_else(|| locale.parse_date_time_near(&self.finish, reference))
                        .with_context(|| {
                            format!(
                                "Use {} or {} for project finish",
                                locale.date_hint(),
                                locale.date_time_hint(),
                            )
                        })?,
                )
            }
        } else {
            None
        };
        let start = if self.from_finish {
            self.original.dates.0
        } else {
            parse(&self.start)?
        };
        let mut holidays = BTreeMap::new();
        for (date, name) in &self.holidays {
            let date = parse(date)?;
            let name = name.trim();
            ensure!(
                holidays
                    .insert(
                        date,
                        if name.is_empty() {
                            "Holiday".into()
                        } else {
                            name.into()
                        }
                    )
                    .is_none(),
                "Holiday {date} appears more than once"
            );
        }
        use crate::workspace::merge_draft_field;
        let mut current = CalendarValues::from(plan);
        let conflict = |field| {
            anyhow::anyhow!(
                "A collaborator changed {field}. Reload the shared calendar to review that change."
            )
        };
        let original = &self.original;
        let name = if self.name == original.name {
            self.name.clone()
        } else {
            self.name.trim().to_owned()
        };
        merge_draft_field(&mut current.name, &original.name, name)
            .map_err(|_| conflict("the project name"))?;
        merge_draft_field(&mut current.dates, &original.dates, (start, finish))
            .map_err(|_| conflict("the scheduling dates"))?;
        for (day, (original, draft)) in current
            .calendar
            .working_week
            .iter_mut()
            .zip(original.calendar.working_week.into_iter().zip(self.week))
        {
            merge_draft_field(day, &original, draft).map_err(|_| conflict("the working week"))?;
        }
        let holidays_unchanged = self
            .holidays
            .iter()
            .map(|(date, name)| (date.clone(), name.clone()))
            .eq(original
                .calendar
                .holidays
                .iter()
                .map(|(date, name)| (locale.input_date(*date), name.clone())));
        if !holidays_unchanged {
            merge_draft_field(
                &mut current.calendar.holidays,
                &original.calendar.holidays,
                holidays,
            )
            .map_err(|_| conflict("the holidays"))?;
        }
        merge_draft_field(
            &mut current.critical_path.slack_days,
            &original.critical_path.slack_days,
            self.critical_path.slack_days,
        )
        .map_err(|_| conflict("the critical slack limit"))?;
        merge_draft_field(
            &mut current.critical_path.multiple,
            &original.critical_path.multiple,
            self.critical_path.multiple,
        )
        .map_err(|_| conflict("the critical path setting"))?;
        merge_draft_field(
            &mut current.report_week_start,
            &original.report_week_start,
            self.report_week_start,
        )
        .map_err(|_| conflict("the reporting week start"))?;
        merge_draft_field(
            &mut current.work_time_units,
            &original.work_time_units,
            self.work_time_units,
        )
        .map_err(|_| conflict("the work time conversions"))?;
        merge_draft_field(
            &mut current.localisation,
            &original.localisation,
            self.localisation,
        )
        .map_err(|_| conflict("the project date and time formats"))?;
        let currency = self.currency.trim().to_ascii_uppercase();
        ensure!(
            currency.len() == 3 && currency.bytes().all(|ch| ch.is_ascii_uppercase()),
            "Use a three-letter currency code such as AUD."
        );
        let status_date = if self.status_date.trim().is_empty() {
            None
        } else {
            Some(parse(self.status_date.trim()).context("Invalid status date")?)
        };
        merge_draft_field(&mut current.currency, &original.currency, currency)
            .map_err(|_| conflict("the project currency"))?;
        merge_draft_field(
            &mut current.status,
            &original.status,
            (status_date, self.reschedule),
        )
        .map_err(|_| conflict("the status date or scheduling option"))?;
        let mut commands = Vec::new();
        if current.currency != plan.resources.currency {
            commands.push(Command::SetCurrency(current.currency));
        }
        if current.status
            != (
                plan.resources.status_date,
                plan.resources.status_reschedule(),
            )
        {
            commands.push(Command::SetStatus {
                date: current.status.0,
                reschedule: current.status.1,
            });
        }
        if current.localisation != plan.localisation {
            commands.push(Command::SetLocalisation(current.localisation));
        }
        if current.dates.1 != plan.finish_anchor {
            commands.push(Command::SetProjectAnchor {
                finish: current.dates.1,
            });
        }
        if current.report_week_start != plan.report_week_start {
            commands.push(Command::SetReportWeekStart(current.report_week_start));
        }
        if current.work_time_units != plan.work_time_units {
            commands.push(Command::SetWorkTimeUnits(current.work_time_units));
        }
        if current.name != plan.name
            || current.dates.0 != plan.start
            || current.calendar != plan.calendar
            || current.critical_path != plan.critical_path
        {
            commands.push(Command::Settings {
                name: current.name,
                start: current.dates.0,
                calendar: current.calendar,
                critical_path: current.critical_path,
            });
        }
        Ok((!commands.is_empty()).then_some(Command::Batch(commands)))
    }
}

impl App {
    pub(super) fn confirm_task_deletion(&mut self, id: TaskId) {
        self.confirm_task_deletions([id].into());
    }

    pub(super) fn confirm_task_deletions(&mut self, selected: BTreeSet<TaskId>) {
        let (_, reviewed) = task_deletion_scope(self.session.plan(), &selected);
        if let Some(&id) = selected.first()
            && !reviewed.is_empty()
            && crate::workspace::can_execute(self.project_access(), &Command::Remove(id))
        {
            self.deletion = Some(TaskDeletion { selected, reviewed });
        }
    }

    pub(super) fn open_task_splits(&mut self, id: TaskId) {
        let access = self.project_access();
        if !access.tasks.read || !access.tasks.edit || !self.finish_edit() {
            return;
        }
        let plan = self.session.plan();
        let Some(index) = plan.index(id) else {
            return;
        };
        if plan.is_summary(index) || plan.tasks[index].duration.is_zero() {
            return;
        }
        let timing = &self.session.schedule().rows[index];
        let start = timing.remaining_start.unwrap_or(timing.start).datetime();
        let finish = timing.finish.datetime();
        let minutes = (finish - start).num_minutes();
        let pause = start + chrono::Duration::minutes((minutes / 3).clamp(1, 60));
        let resume = pause + chrono::Duration::minutes(60);
        let format = |date: chrono::NaiveDateTime| date.format("%Y-%m-%d %H:%M").to_string();
        let suggested = (format(pause), format(resume));
        let original = task_splits(plan, id).to_vec();
        let rows = split_rows(&original);
        let rows = if rows.is_empty() {
            vec![suggested.clone()]
        } else {
            rows
        };
        self.select(id, true);
        self.task_splits = Some(SplitDraft {
            id,
            inserted: None,
            focus: false,
            original,
            rows,
            suggested,
        });
    }

    fn show_task_splits(&mut self, ctx: &egui::Context, mut draft: SplitDraft) {
        let plan = self.session.plan();
        let Some(index) = plan.index(draft.id) else {
            self.status = Some("The task is unavailable. Its splits could not be applied.".into());
            return;
        };
        let name = &plan.tasks[index].name;
        let current = task_splits(plan, draft.id);
        if let Some(index) = draft.inserted {
            if !draft.rows[index].0.is_empty() || !draft.rows[index].1.is_empty() {
                draft.inserted = None;
            } else if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
                draft.rows.remove(index);
                draft.inserted = None;
                draft.focus = false;
            }
        }
        let modal = egui::Modal::new(Id::new("task-splits")).show(ctx, |ui| {
            ui.set_width(475.0);
            ui.heading("Split task");
            ui.label(RichText::new(name).strong());
            ui.label("Enter when work pauses and resumes. Use YYYY-MM-DD HH:MM.");
            ui.separator();
            let mut remove = None;
            let columns = [("Pause", 178.0), ("Resume", 178.0), ("", 92.0)];
            let rows: Vec<_> = (0..draft.rows.len()).collect();
            let grid = crate::table::show_grid(
                ui,
                "split-rows",
                &columns,
                &rows,
                |&index| index,
                crate::table::TableLayout {
                    max_height: 240.0,
                    ..Default::default()
                },
                |row, &index| {
                    if draft.inserted.is_none() {
                        row.allow_insertion();
                    }
                    let (pause, resume) = &mut draft.rows[index];
                    row.input_focused(
                        pause,
                        draft.inserted == Some(index) && std::mem::take(&mut draft.focus),
                    );
                    row.input(resume);
                    row.widget(|ui, _| {
                        if ui.button("Remove").clicked() {
                            remove = Some(index);
                        }
                    });
                },
            );
            crate::table::apply_paste(ui, ("split-rows", draft.id), grid.paste, |paste| {
                let mut proposed = draft.rows.clone();
                for (position @ (row, column), text) in paste.cells() {
                    let (pause, resume) = proposed.get_mut(row).ok_or_else(|| {
                        crate::table_keys::location(position, "Add a split row first.")
                    })?;
                    match column {
                        0 => *pause = text.to_owned(),
                        1 => *resume = text.to_owned(),
                        2 if text.is_empty() => {}
                        _ => {
                            return Err(crate::table_keys::location(
                                position,
                                "This cell is read-only.",
                            ));
                        }
                    }
                }
                draft.rows = proposed;
                Ok(())
            });
            if let Some(index) = remove {
                draft.rows.remove(index);
                draft.inserted = draft
                    .inserted
                    .filter(|&at| at != index)
                    .map(|at| at - usize::from(at > index));
            }
            if let Some(at) = grid.insert {
                draft.rows.insert(at, Default::default());
                draft.inserted = Some(at);
                draft.focus = true;
                ctx.request_repaint();
            }
            if ui.button("Add split").clicked() {
                draft.rows.push(draft.suggested.clone());
            }
            if current != draft.original {
                ui.separator();
                ui.label("A collaborator changed the splits for this task.");
                if current.is_empty() {
                    ui.label("There are no shared splits.");
                } else {
                    for (pause, resume) in split_rows(current) {
                        ui.label(format!("{pause} → {resume}"));
                    }
                }
                ui.horizontal(|ui| {
                    if ui.button("Use shared splits").clicked() {
                        draft.original = current.to_vec();
                        draft.rows = split_rows(current);
                        draft.inserted = None;
                    }
                    if ui.button("Keep my splits").clicked() {
                        draft.original = current.to_vec();
                    }
                });
            }
            ui.separator();
            ui.horizontal(|ui| {
                let apply =
                    ui.add_enabled_ui(current == draft.original, |ui| primary(ui, "Apply splits"));
                (apply.inner, ui.button("Cancel").clicked())
            })
            .inner
        });
        let (apply, cancel) = modal.inner;
        if cancel || modal.should_close() {
            return;
        }
        if apply {
            let reference =
                crate::locale::DateInput::near(plan, &self.session.schedule().rows, index)
                    .reference();
            let parse = |text| {
                plan.localisation
                    .parse_date_time_near(text, reference)
                    .ok_or_else(|| format!("Use {}.", plan.localisation.date_time_pattern()))
            };
            let result = draft
                .rows
                .iter()
                .map(|(pause, resume)| {
                    Ok(jacaplan_core::TaskSplit {
                        pause: parse(pause)?,
                        resume: parse(resume)?,
                    })
                })
                .collect::<Result<Vec<_>, String>>();
            match result {
                Ok(splits) => {
                    if self.command(Command::SetTaskSplits {
                        id: draft.id,
                        splits,
                    }) {
                        return;
                    }
                }
                Err(error) => self.error = Some(error),
            }
        }
        self.task_splits = Some(draft);
    }

    pub(super) fn dialogs(&mut self, ctx: &egui::Context, frame: Option<&eframe::Frame>) {
        if let Some(mut draft) = self.finish_forecast.take() {
            let plan = self.session.plan();
            let task = plan
                .index(draft.task)
                .map(|index| plan.tasks[index].name.as_str());
            let modal = egui::Modal::new(Id::new("finish-remaining-forecast")).show(ctx, |ui| {
                ui.set_width(410.0);
                ui.heading("Finish task");
                if let Some(name) = task {
                    ui.strong(name);
                }
                let reviewed = draft.review == FinishReview::Current;
                if draft.review == FinishReview::Changed {
                    ui.label("A collaborator changed this task. Review the current estimates before finishing.");
                } else if draft.review == FinishReview::Reopen {
                    ui.label("The project changed. Cancel and review the latest task details before finishing.");
                }
                let has_estimates = draft.duration.is_some() || draft.assignments > 0;
                if draft.review != FinishReview::Reopen {
                    if let Some(duration) = draft.duration {
                        ui.label(format!("Remaining duration {duration}"));
                    }
                    if draft.assignments > 0 {
                        let unit = if draft.assignments == 1 { "assignment" } else { "assignments" };
                        ui.label(format!("{} {unit} with remaining work or overtime", draft.assignments));
                    }
                    ui.label(if has_estimates {
                        "Clear the remaining estimates and use the posted actuals to finish this task."
                    } else {
                        "There are no remaining estimates to clear."
                    });
                }
                if draft.review == FinishReview::Changed && ui.button("Review complete").clicked() {
                    draft.review = FinishReview::Current;
                }
                ui.horizontal(|ui| {
                    (
                        ui.add_enabled_ui(reviewed, |ui| {
                            primary(ui, if has_estimates { "Clear estimates and finish" } else { "Finish task" })
                        }).inner,
                        ui.button("Cancel").clicked(),
                    )
                })
                .inner
            });
            if modal.inner.0 {
                draft.command.confirm_clear_forecast(draft.task);
                if self.command(draft.command) {
                    if let Some(information) = &mut self.task_information {
                        information.finish_confirmation(&self.session, true);
                    }
                    self.edit = None;
                    self.resource_view.table.cancel();
                    if matches!(
                        self.resource_view.dialog,
                        Some(crate::resources::ResourceDialog::Assign(_))
                    ) {
                        self.resource_view.dialog = None;
                    }
                }
            } else if modal.inner.1 || modal.should_close() {
                if let Some(information) = &mut self.task_information {
                    information.finish_confirmation(&self.session, false);
                }
                self.edit = None;
                self.resource_view.table.cancel();
            } else {
                self.finish_forecast = Some(draft);
            }
            return;
        }

        if let Some(error) = &self.error {
            let mut dismiss = false;
            let modal = egui::Modal::new(Id::new("problem")).show(ctx, |ui| {
                ui.set_width(490.0);
                ui.heading(
                    RichText::new("Couldn’t complete the action")
                        .color(ui.visuals().error_fg_color),
                );
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        ui.add(egui::Label::new(error).wrap());
                    });
                dismiss = ui.button("OK").clicked();
            });
            if dismiss || modal.should_close() {
                self.error = None;
            }
            return;
        }

        #[cfg(target_arch = "wasm32")]
        if let Some(action) = self.pending {
            self.confirm_browser_switch(ctx, action);
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(action) = self.pending {
            let mut save = false;
            let mut discard = false;
            let mut cancel = false;
            let modal = egui::Modal::new(Id::new("unsaved")).show(ctx, |ui| {
                ui.set_width(330.0);
                ui.heading("Save changes to this plan?");
                ui.label("Save the current plan before leaving it.");
                ui.horizontal(|ui| {
                    save = primary(ui, "Save");
                    discard = ui.button("Discard").clicked();
                    cancel = ui.button("Cancel").clicked();
                });
            });
            if cancel || modal.should_close() {
                self.pending = None;
            } else if discard || (save && self.save(false, frame)) {
                self.pending = None;
                self.switch_now(action, ctx, frame);
            }
            return;
        }

        #[cfg(not(target_arch = "wasm32"))]
        if self.show_recovery(ctx) {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.show_timesheet(ctx) {
            return;
        }
        if self.show_backlog_dialog(ctx) || self.show_procurement_dialog(ctx) {
            return;
        }
        if let Some(draft) = self.bar_format.take() {
            self.show_bar_format(ctx, draft);
            return;
        }

        if let Some(draft) = self.colour.take() {
            self.show_colour(ctx, draft);
            return;
        }

        if let Some(draft) = self.categories.take() {
            self.show_categories(ctx, draft);
            return;
        }

        if let Some(draft) = self.column_presets.take() {
            self.show_column_presets(ctx, draft);
            return;
        }
        if let Some(draft) = self.custom_fields.take() {
            self.show_custom_fields(ctx, draft);
            return;
        }
        if let Some(draft) = self.earned_value.take() {
            self.show_earned_value(ctx, draft);
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(draft) = self.report.take() {
            self.show_report(ctx, frame, draft);
            return;
        }
        if self.show_report_designer_dialog(ctx, frame) {
            return;
        }

        if let Some(panel) = self.schedule_risk.take() {
            self.show_schedule_risk(ctx, panel);
            return;
        }

        if let Some(draft) = self.task_splits.take() {
            self.show_task_splits(ctx, draft);
            return;
        }

        if let Some(draft) = self.recurring_task.take() {
            self.show_recurring_task(ctx, draft);
            return;
        }

        if let Some(draft) = self.baseline_tasks.take() {
            self.show_baseline_tasks(ctx, draft);
            return;
        }

        if let Some(draft) = self.baseline_comparison.take() {
            self.show_baseline_comparison(ctx, draft);
            return;
        }

        if let Some(draft) = self.interim_dialog.take() {
            self.show_interim_plans(ctx, draft);
            return;
        }

        if let Some(dialog) = self.resource_view.dialog.take() {
            self.show_resource_dialog(ctx, dialog);
            return;
        }

        if let Some(draft) = self.task_draft.take() {
            self.show_task_draft(ctx, draft);
            return;
        }

        if let Some(draft) = self.comment.take() {
            self.show_comment(ctx, draft);
            return;
        }

        if let Some(mut deletion) = self.deletion.take() {
            let plan = self.session.plan();
            let (roots, affected) = task_deletion_scope(plan, &deletion.selected);
            let Some(&first) = roots.first() else {
                self.status = Some("The selected tasks are already gone from the project.".into());
                return;
            };
            let additions: Vec<_> = plan
                .tasks
                .iter()
                .filter(|task| affected.contains(&task.id) && !deletion.reviewed.contains(&task.id))
                .collect();
            let modal = egui::Modal::new(Id::new("delete")).show(ctx, |ui| {
                ui.set_width(350.0);
                ui.heading(if roots.len() == 1 {
                    format!("Delete {}?", plan.tasks[first].name)
                } else {
                    format!("Delete {} task rows?", roots.len())
                });
                ui.label(if affected.len() > roots.len() {
                    "This deletes the selected tasks, their child tasks, and their links. You can undo it."
                } else {
                    "This removes their dependency links. You can undo it."
                });
                if !additions.is_empty() {
                    ui.label("Review the subtasks added since you opened this dialog.");
                    egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                        for task in &additions {
                            ui.label(&task.name);
                        }
                    });
                    if ui.button("Include these subtasks").clicked() {
                        deletion.reviewed.clone_from(&affected);
                    }
                }
                ui.horizontal(|ui| {
                    let delete = egui::Button::new(RichText::new("Delete").color(ui.visuals().error_fg_color));
                    (ui.add_enabled(additions.is_empty(), delete).clicked(), ui.button("Cancel").clicked())
                }).inner
            });
            let (delete, cancel) = modal.inner;
            if delete {
                let commands = roots
                    .into_iter()
                    .map(|index| Command::Remove(plan.tasks[index].id))
                    .collect();
                if self.command(Command::Batch(commands)) {
                    self.board_layout.select_task();
                    if self.view == crate::ScheduleView::Network {
                        self.network.clear_card_selection();
                        self.network.focus_selection();
                    }
                }
            }
            if !(delete || cancel || modal.should_close()) {
                self.deletion = Some(deletion);
            }
            return;
        }

        if let Some(mut settings) = self.settings.take() {
            let mut apply = false;
            let mut cancel = false;
            let mut reload = false;
            let access = self.project_access();
            let calendar_writable = access.settings.read && access.settings.edit;
            let resources_writable = access.resources.read && access.resources.edit;
            let localisation_writable = calendar_writable && self.supports_project_details();
            let report_writable = access.can_read_reports() && access.reports.edit;
            let modal = egui::Modal::new(Id::new("calendar")).show(ctx, |ui| {
                ui.set_width(440.0);
                ui.heading("Configure Project");
                let max_height = (ctx.screen_rect().height() - 152.0).max(180.0);
                egui::ScrollArea::vertical()
                    .max_height(max_height)
                    .show(ui, |ui| {
                        egui::Grid::new("project-settings")
                            .num_columns(2)
                            .show(ui, |ui| {
                                ui.label("Project name");
                                ui.add_enabled(
                                    calendar_writable,
                                    TextEdit::singleline(&mut settings.name),
                                );
                                ui.end_row();
                                if access.resources.read {
                                    settings.resource_fields(
                                        ui,
                                        resources_writable,
                                        resources_writable && access.tasks.read,
                                    );
                                }
                                ui.label("Schedule from");
                                ui.add_enabled_ui(calendar_writable, |ui| {
                                    crate::menu::combo("project-schedule-direction")
                                        .selected_text(if settings.from_finish {
                                            "Finish date"
                                        } else {
                                            "Start date"
                                        })
                                        .show_ui(ui, |ui| {
                                            ui.selectable_value(
                                                &mut settings.from_finish,
                                                false,
                                                "Start date",
                                            );
                                            ui.selectable_value(
                                                &mut settings.from_finish,
                                                true,
                                                "Finish date",
                                            );
                                        })
                                });
                                ui.end_row();
                                if settings.from_finish {
                                    ui.label("Project finish");
                                    ui.add_enabled(
                                        calendar_writable,
                                        TextEdit::singleline(&mut settings.finish)
                                            .hint_text(settings.localisation.date_time_hint()),
                                    );
                                } else {
                                    ui.label("Project start");
                                    ui.add_enabled(
                                        calendar_writable,
                                        TextEdit::singleline(&mut settings.start)
                                            .hint_text(settings.localisation.date_hint()),
                                    );
                                }
                                ui.end_row();
                                ui.label("Minutes per working day");
                                ui.add_enabled(
                                    calendar_writable,
                                    egui::DragValue::new(
                                        &mut settings.work_time_units.minutes_per_day,
                                    )
                                    .range(1..=1440),
                                );
                                ui.end_row();
                                ui.label("Minutes per working week");
                                ui.add_enabled(
                                    calendar_writable,
                                    egui::DragValue::new(
                                        &mut settings.work_time_units.minutes_per_week,
                                    )
                                    .range(1..=10080),
                                );
                                ui.end_row();
                                ui.label("Working days per month");
                                ui.add_enabled(
                                    calendar_writable,
                                    egui::DragValue::new(
                                        &mut settings.work_time_units.days_per_month,
                                    )
                                    .range(1..=31),
                                );
                                ui.end_row();
                                ui.label("Reporting week starts on");
                                let weekdays = [
                                    "Monday",
                                    "Tuesday",
                                    "Wednesday",
                                    "Thursday",
                                    "Friday",
                                    "Saturday",
                                    "Sunday",
                                ];
                                ui.add_enabled_ui(report_writable, |ui| {
                                    crate::menu::combo("project-report-week-start")
                                        .selected_text(
                                            weekdays[settings
                                                .report_week_start
                                                .num_days_from_monday()
                                                as usize],
                                        )
                                        .show_ui(ui, |ui| {
                                            for day in [
                                                Weekday::Mon,
                                                Weekday::Tue,
                                                Weekday::Wed,
                                                Weekday::Thu,
                                                Weekday::Fri,
                                                Weekday::Sat,
                                                Weekday::Sun,
                                            ] {
                                                ui.selectable_value(
                                                    &mut settings.report_week_start,
                                                    day,
                                                    weekdays[day.num_days_from_monday() as usize],
                                                );
                                            }
                                        })
                                });
                                ui.end_row();
                                let mut localisation = settings.localisation;
                                ui.label("Date format");
                                ui.add_enabled_ui(localisation_writable, |ui| {
                                crate::menu::combo("project-date-format")
                                    .selected_text(localisation.date_format.label())
                                    .width(250.0)
                                    .show_ui(ui, |ui| {
                                        for format in DateFormat::ALL {
                                            ui.selectable_value(
                                                &mut localisation.date_format,
                                                format,
                                                format.label(),
                                            );
                                        }
                                    })
                            })
                            .response
                            .on_disabled_hover_text(
                                "Date formats require settings editing access and server support.",
                            );
                                ui.end_row();
                                ui.label("Short date entry");
                                ui.add_enabled_ui(localisation_writable, |ui| {
                                    use jacaplan_core::ShortDateOrder::{DayMonth, MonthDay};
                                    let options = [
                                        (None, "Follow date format"),
                                        (Some(DayMonth), "DD-MM (25-01)"),
                                        (Some(MonthDay), "MM-DD (01-25)"),
                                    ];
                                    let label = options
                                        .iter()
                                        .find(|(order, _)| *order == localisation.short_date_order)
                                        .unwrap()
                                        .1;
                                    crate::menu::combo("project-short-date-order")
                                        .selected_text(label)
                                        .width(250.0)
                                        .show_ui(ui, |ui| {
                                            for (order, label) in options {
                                                ui.selectable_value(
                                                    &mut localisation.short_date_order,
                                                    order,
                                                    label,
                                                );
                                            }
                                        });
                                });
                                ui.end_row();
                                ui.label("Time format");
                                ui.add_enabled_ui(localisation_writable, |ui| {
                                crate::menu::combo("project-time-format")
                                    .selected_text(localisation.time_format.label())
                                    .width(250.0)
                                    .show_ui(ui, |ui| {
                                        for format in TimeFormat::ALL {
                                            ui.selectable_value(
                                                &mut localisation.time_format,
                                                format,
                                                format.label(),
                                            );
                                        }
                                    })
                            })
                            .response
                            .on_disabled_hover_text(
                                "Time formats require settings editing access and server support.",
                            );
                                ui.end_row();
                                settings.set_localisation(localisation);
                                ui.label("");
                                let sample = settings
                                    .original
                                    .dates
                                    .0
                                    .and_hms_opt(17, 0, 0)
                                    .expect("17:00 is a valid time");
                                ui.label(
                                    RichText::new(format!(
                                        "Dates show as {} · typed as {}",
                                        localisation.weekday_date_time(sample),
                                        localisation.date_time_hint()
                                    ))
                                    .size(12.0)
                                    .weak(),
                                );
                                ui.end_row();
                                ui.label("Critical slack limit");
                                ui.add_enabled(
                                    calendar_writable,
                                    egui::DragValue::new(&mut settings.critical_path.slack_days)
                                        .suffix(" days"),
                                );
                                ui.end_row();
                            });
                        ui.add_enabled(
                            calendar_writable,
                            egui::Checkbox::new(
                                &mut settings.critical_path.multiple,
                                "Calculate multiple critical paths",
                            ),
                        );
                        ui.add_space(6.0);
                        ui.label(RichText::new("Working days").strong());
                        ui.horizontal(|ui| {
                            for (selected, day) in settings
                                .week
                                .iter_mut()
                                .zip(["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"])
                            {
                                ui.add_enabled(
                                    calendar_writable,
                                    egui::Checkbox::new(selected, day),
                                );
                            }
                        });
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Holidays").strong());
                            if ui
                                .add_enabled(calendar_writable, egui::Button::new("+ Holiday"))
                                .clicked()
                            {
                                settings.holidays.push((String::new(), String::new()));
                            }
                        });
                        if settings.holidays.is_empty() {
                            ui.label(RichText::new("No holidays added").weak());
                        }
                        let mut remove = None;
                        egui::ScrollArea::vertical()
                            .max_height(180.0)
                            .show(ui, |ui| {
                                let locale = settings.localisation;
                                for (index, (date, name)) in
                                    settings.holidays.iter_mut().enumerate()
                                {
                                    ui.push_id(index, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.add_enabled(
                                                calendar_writable,
                                                TextEdit::singleline(date)
                                                    .hint_text(locale.date_hint())
                                                    .desired_width(105.0),
                                            );
                                            ui.add_enabled(
                                                calendar_writable,
                                                TextEdit::singleline(name)
                                                    .hint_text("Holiday name")
                                                    .desired_width(205.0),
                                            );
                                            if ui
                                                .add_enabled(
                                                    calendar_writable,
                                                    egui::Button::new("Remove").small(),
                                                )
                                                .clicked()
                                            {
                                                remove = Some(index);
                                            }
                                        })
                                    });
                                }
                            });
                        if let Some(index) = remove {
                            settings.holidays.remove(index);
                        }
                    });
                if let Some(error) = &settings.error {
                    ui.label(RichText::new(error).color(ui.visuals().error_fg_color));
                    if self.workspace.is_some() {
                        reload = ui.button("Reload shared calendar").clicked();
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    apply = ui
                        .add_enabled_ui(
                            calendar_writable || report_writable || resources_writable,
                            |ui| primary(ui, "Apply changes"),
                        )
                        .inner;
                    cancel = ui.button("Cancel").clicked();
                    let dirty = !matches!(settings.command(self.session.plan()), Ok(None));
                    settings.editor.status(
                        ui,
                        dirty,
                        calendar_writable || report_writable || resources_writable,
                        "Saved to plan",
                    );
                });
            });
            if reload {
                self.settings = Some(Settings::new(self.session.plan(), self.session.schedule()));
                return;
            }
            match settings.editor.finish(ctx, modal.should_close()) {
                crate::menu::SaveChoice::Save => apply = true,
                crate::menu::SaveChoice::Discard => cancel = true,
                _ => {}
            }
            if apply {
                match settings.command(self.session.plan()) {
                    Ok(Some(command)) => {
                        if self.command(command) {
                            return;
                        }
                        settings.error = self.error.take();
                    }
                    Ok(None) => return,
                    Err(error) => settings.error = Some(format!("{error:#}")),
                }
            }
            if !cancel {
                self.settings = Some(settings);
            }
        }
    }

    fn show_task_draft(&mut self, ctx: &egui::Context, mut draft: TaskDraft) {
        let title = if draft.block_start.is_some() {
            "Add time block"
        } else if draft.duration.is_some() {
            "Add task"
        } else {
            "Add milestone"
        };
        let modal = egui::Modal::new(Id::new("new-network-task")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading(title);
            if let Some(start) = draft.calendar_start {
                ui.label(format!(
                    "Start no earlier than {}",
                    crate::locale::get().date(start.date())
                ));
            }
            let (enter, _) = draft.fields(ui, &mut DialogHighlights::default());
            if let Some(position) = &mut draft.network_position {
                ui.horizontal(|ui| {
                    let x = ui.label("Horizontal position");
                    ui.add(
                        egui::DragValue::new(&mut position.x)
                            .range(0..=NetworkLayout::MAX_COORDINATE),
                    )
                    .labelled_by(x.id);
                });
                ui.horizontal(|ui| {
                    let y = ui.label("Vertical position");
                    ui.add(
                        egui::DragValue::new(&mut position.y)
                            .range(0..=NetworkLayout::MAX_COORDINATE),
                    )
                    .labelled_by(y.id);
                });
            }
            task_draft_actions(ui, &draft, title, enter)
        });
        let (submit, cancel) = modal.inner;
        if cancel || modal.should_close() || (submit && self.save_task_draft(&mut draft)) {
            self.network.focus_selection();
            ctx.request_repaint();
        } else {
            if submit {
                ctx.request_repaint();
            }
            self.task_draft = Some(draft);
        }
    }

    fn save_task_draft(&mut self, draft: &mut TaskDraft) -> bool {
        let task = self.session.next_task_id();
        match draft.command(&self.session) {
            Ok(mut command) => {
                let position = draft.network_position;
                if let Some(position) = position
                    && self.workspace.is_none()
                {
                    let mut layout = self.session.plan().network_layout.clone();
                    layout.manual = true;
                    layout.positions.insert(task, position);
                    command = Command::Batch(vec![command, Command::SetNetworkLayout(layout)]);
                }
                if self.command(command) {
                    if let Some(position) = position {
                        let saved = self
                            .workspace
                            .is_none()
                            .then(|| &self.session.plan().network_layout);
                        self.network.place_created_card(task, position, saved);
                    }
                    draft.error = None;
                    return true;
                }
                draft.error = self.error.take();
            }
            Err(error) => draft.error = Some(error),
        }
        false
    }
}

fn task_draft_actions(
    ui: &mut egui::Ui,
    draft: &TaskDraft,
    submit_label: &str,
    enter: bool,
) -> (bool, bool) {
    if let Some(error) = &draft.error {
        ui.label(RichText::new(error).color(ui.visuals().error_fg_color));
    }
    ui.separator();
    ui.horizontal(|ui| {
        (
            primary(ui, submit_label) || enter,
            ui.button("Cancel").clicked(),
        )
    })
    .inner
}

fn task_field(ui: &mut egui::Ui, label: &str, text: &mut String, hint: &str) -> egui::Response {
    let label = ui.label(label);
    let field = ui
        .add(
            TextEdit::singleline(text)
                .hint_text(hint)
                .desired_width(f32::INFINITY)
                .return_key(None),
        )
        .labelled_by(label.id);
    ui.end_row();
    field
}

pub(super) fn primary(ui: &mut egui::Ui, label: &str) -> bool {
    let palette = Palette::ui(ui);
    ui.add(
        egui::Button::new(RichText::new(label).strong().color(palette.on_primary))
            .fill(palette.primary),
    )
    .clicked()
}
