use crate::{App, menu};
use chrono::{Datelike, NaiveDate};
use eframe::egui::{self, Id, Ui};
use jacaplan_core::{
    Command, MAX_TASKS, MonthItem, MonthOccurrence, MonthPosition, NonworkingOccurrence,
    Recurrence, RecurrenceEnd, RecurrencePattern, TaskId,
};

pub(super) struct RecurrenceDraft {
    pub(super) existing: Option<TaskId>,
    original: Option<(String, Recurrence)>,
    conflict: Option<(String, Recurrence)>,
    after: Option<TaskId>,
    name: String,
    duration: String,
    start: String,
    through: String,
    count: u32,
    end_by: bool,
    recurrence: Recurrence,
}

impl App {
    pub(super) fn open_recurring_task(&mut self, existing: Option<TaskId>) {
        let access = self.project_access();
        if !access.tasks.read || !access.tasks.edit {
            return;
        }
        let plan = self.session.plan();
        let recurrence = existing
            .and_then(|id| plan.recurring_tasks.get(&id))
            .map(|series| series.recurrence.clone())
            .unwrap_or_else(|| {
                let start = self
                    .selected
                    .and_then(|id| plan.index(id))
                    .map(|index| &self.session.schedule().rows[index])
                    .filter(|row| row.scheduled)
                    .map_or(plan.start, |row| row.start.date);
                Recurrence {
                    start,
                    every: 1,
                    duration: "1h".parse().unwrap(),
                    pattern: RecurrencePattern::Daily { working_days: true },
                    end: RecurrenceEnd::Count { count: 5 },
                    nonworking: NonworkingOccurrence::default(),
                    calendar: None,
                    ignore_resource_calendars: false,
                }
            });
        let name = existing
            .and_then(|id| plan.index(id))
            .map(|index| plan.tasks[index].name.clone())
            .unwrap_or_default();
        let original = existing.map(|_| (name.clone(), recurrence.clone()));
        let (end_by, count, through) = match recurrence.end {
            RecurrenceEnd::Count { count } => (false, count, recurrence.start),
            RecurrenceEnd::Date { through } => (true, 5, through),
        };
        self.recurring_task = Some(RecurrenceDraft {
            existing,
            original,
            conflict: None,
            after: self.selected,
            name,
            duration: recurrence
                .duration
                .display_with_units(plan.work_time_units)
                .to_string(),
            start: recurrence.start.to_string(),
            through: through.to_string(),
            count,
            end_by,
            recurrence,
        });
    }

    pub(super) fn show_recurring_task(&mut self, ctx: &egui::Context, mut draft: RecurrenceDraft) {
        let plan = self.session.plan();
        let current = draft.existing.and_then(|id| {
            let row = plan.index(id)?;
            let series = plan.recurring_tasks.get(&id)?;
            Some((plan.tasks[row].name.clone(), series.recurrence.clone()))
        });
        let missing = draft.existing.is_some() && current.is_none();
        let modal = egui::Modal::new(Id::new("recurring-task")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.heading(if draft.existing.is_some() {
                "Edit recurring task"
            } else {
                "New recurring task"
            });
            egui::Grid::new("recurring-inputs")
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    for (label, field, example) in [
                        ("Task name", &mut draft.name, "Weekly coordination"),
                        ("Occurrence duration", &mut draft.duration, "1h"),
                        ("First date", &mut draft.start, "YYYY-MM-DD"),
                    ] {
                        ui.label(label);
                        ui.add(
                            egui::TextEdit::singleline(field)
                                .hint_text(example)
                                .desired_width(205.0),
                        );
                        ui.end_row();
                    }
                    ui.label("Recurrence");
                    let date =
                        crate::locale::project_date(&draft.start).unwrap_or(draft.recurrence.start);
                    let mut weekdays = [false; 7];
                    weekdays[date.weekday().num_days_from_monday() as usize] = true;
                    let default = MonthOccurrence::Day {
                        day: date.day() as u8,
                    };
                    menu::combo("recurrence-pattern")
                        .selected_text(pattern_name(draft.recurrence.pattern))
                        .show_ui(ui, |ui| {
                            for candidate in [
                                RecurrencePattern::Daily { working_days: true },
                                RecurrencePattern::Weekly { weekdays },
                                RecurrencePattern::Monthly { on: default },
                                RecurrencePattern::Yearly {
                                    month: date.month() as u8,
                                    on: default,
                                },
                            ] {
                                let label = pattern_name(candidate);
                                if ui
                                    .selectable_label(
                                        pattern_name(draft.recurrence.pattern) == label,
                                        label,
                                    )
                                    .clicked()
                                    && pattern_name(draft.recurrence.pattern) != label
                                {
                                    draft.recurrence.pattern = candidate;
                                }
                            }
                        });
                    ui.end_row();
                    ui.label("Repeat every");
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::DragValue::new(&mut draft.recurrence.every).range(1..=u16::MAX),
                        );
                        ui.label(match draft.recurrence.pattern {
                            RecurrencePattern::Daily { working_days: true } => "working days",
                            RecurrencePattern::Daily {
                                working_days: false,
                            } => "days",
                            RecurrencePattern::Weekly { .. } => "weeks",
                            RecurrencePattern::Monthly { .. } => "months",
                            RecurrencePattern::Yearly { .. } => "years",
                        });
                    });
                    ui.end_row();
                });
            match &mut draft.recurrence.pattern {
                RecurrencePattern::Daily { working_days } => {
                    ui.checkbox(working_days, "Working days only");
                }
                RecurrencePattern::Weekly { weekdays } => {
                    ui.horizontal_wrapped(|ui| {
                        for (selected, day) in weekdays
                            .iter_mut()
                            .zip(["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"])
                        {
                            ui.checkbox(selected, day);
                        }
                    });
                }
                RecurrencePattern::Monthly { on } => month_rule(ui, on),
                RecurrencePattern::Yearly { month, on } => {
                    ui.horizontal(|ui| {
                        ui.label("Month");
                        menu::combo("recurrence-month")
                            .selected_text(month_name(*month))
                            .show_ui(ui, |ui| {
                                for value in 1..=12 {
                                    ui.selectable_value(month, value, month_name(value));
                                }
                            });
                    });
                    month_rule(ui, on);
                }
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.radio_value(&mut draft.end_by, false, "End after");
                ui.radio_value(&mut draft.end_by, true, "End by");
                if draft.end_by {
                    ui.add(
                        egui::TextEdit::singleline(&mut draft.through)
                            .hint_text("YYYY-MM-DD")
                            .desired_width(108.0),
                    );
                } else {
                    ui.add(egui::DragValue::new(&mut draft.count).range(1..=MAX_TASKS as u32));
                    ui.label("occurrences");
                }
            });
            ui.horizontal(|ui| {
                ui.label("Nonworking dates");
                let label = |mode| match mode {
                    NonworkingOccurrence::NextWorkingDay => "Move to next working time",
                    NonworkingOccurrence::Skip => "Skip the date",
                };
                menu::combo("recurrence-nonworking")
                    .selected_text(label(draft.recurrence.nonworking))
                    .show_ui(ui, |ui| {
                        for value in [
                            NonworkingOccurrence::NextWorkingDay,
                            NonworkingOccurrence::Skip,
                        ] {
                            ui.selectable_value(
                                &mut draft.recurrence.nonworking,
                                value,
                                label(value),
                            );
                        }
                    });
            });
            ui.horizontal(|ui| {
                ui.label("Task calendar");
                menu::combo("recurrence-calendar")
                    .selected_text(
                        draft
                            .recurrence
                            .calendar
                            .as_deref()
                            .unwrap_or("Project calendar"),
                    )
                    .show_ui(ui, |ui| {
                        ui.selectable_value(
                            &mut draft.recurrence.calendar,
                            None,
                            "Project calendar",
                        );
                        for name in plan.resources.calendars.keys() {
                            ui.selectable_value(
                                &mut draft.recurrence.calendar,
                                Some(name.clone()),
                                name,
                            );
                        }
                    });
            });
            ui.checkbox(
                &mut draft.recurrence.ignore_resource_calendars,
                "Ignore resource calendars",
            );
            ui.separator();
            let mut keep = false;
            let mut reload = false;
            if missing {
                ui.label("This recurring task is no longer available.");
            } else if draft.conflict.is_some() {
                ui.label("A collaborator changed the same recurring task fields.");
                ui.horizontal(|ui| {
                    reload = ui.button("Use shared recurrence").clicked();
                    keep = ui.button("Keep my changes").clicked();
                });
            }
            ui.horizontal(|ui| {
                (
                    ui.add_enabled_ui(!missing && draft.conflict.is_none(), |ui| {
                        menu::primary(ui, "Save recurring task").clicked()
                    })
                    .inner,
                    ui.button("Cancel").clicked(),
                    reload,
                    keep,
                )
            })
            .inner
        });
        let (save, cancel, reload, keep) = modal.inner;
        if cancel || modal.should_close() {
            return;
        }
        if reload {
            self.open_recurring_task(draft.existing);
            return;
        }
        if save || keep {
            match draft.command(self.session.plan().work_time_units) {
                Ok(mut command) => {
                    let overwrite = keep && current == draft.conflict;
                    if let Command::UpdateRecurring {
                        name, recurrence, ..
                    } = &mut command
                        && let (Some(original), Some(shared)) = (&draft.original, &current)
                    {
                        let mut merged = shared.clone();
                        if merge_recurrence(
                            &mut merged,
                            original,
                            (name.clone(), recurrence.clone()),
                            overwrite,
                        )
                        .is_err()
                        {
                            draft.conflict = current;
                            self.recurring_task = Some(draft);
                            return;
                        }
                        (*name, *recurrence) = merged;
                    }
                    if self.command(command) {
                        return;
                    }
                }
                Err(error) => self.error = Some(error),
            }
        }
        self.recurring_task = Some(draft);
    }
}

fn merge_recurrence(
    current: &mut (String, Recurrence),
    original: &(String, Recurrence),
    draft: (String, Recurrence),
    overwrite: bool,
) -> Result<(), &'static str> {
    fn field<T: Eq>(
        current: &mut T,
        original: &T,
        draft: T,
        overwrite: bool,
    ) -> Result<(), &'static str> {
        if overwrite && &draft != original {
            *current = draft;
            return Ok(());
        }
        crate::workspace::merge_draft_field(current, original, draft)
    }

    let (current_name, current) = current;
    let (original_name, original) = original;
    let (draft_name, draft) = draft;
    field(current_name, original_name, draft_name, overwrite)?;
    field(&mut current.start, &original.start, draft.start, overwrite)?;
    field(&mut current.every, &original.every, draft.every, overwrite)?;
    field(
        &mut current.pattern,
        &original.pattern,
        draft.pattern,
        overwrite,
    )?;
    field(&mut current.end, &original.end, draft.end, overwrite)?;
    field(
        &mut current.duration,
        &original.duration,
        draft.duration,
        overwrite,
    )?;
    field(
        &mut current.nonworking,
        &original.nonworking,
        draft.nonworking,
        overwrite,
    )?;
    field(
        &mut current.calendar,
        &original.calendar,
        draft.calendar,
        overwrite,
    )?;
    field(
        &mut current.ignore_resource_calendars,
        &original.ignore_resource_calendars,
        draft.ignore_resource_calendars,
        overwrite,
    )
}

impl RecurrenceDraft {
    fn command(&self, units: jacaplan_core::WorkTimeUnits) -> Result<Command, String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("Enter a name for the recurring task.".into());
        }
        let date = |value: &str| {
            crate::locale::project_date(value)
                .ok_or_else(|| "Enter recurrence dates such as 25 Jan or YYYY-MM-DD.".to_owned())
        };
        let mut recurrence = self.recurrence.clone();
        recurrence.start = date(&self.start)?;
        recurrence.duration = crate::parse_task_duration(&self.duration, units)?;
        recurrence.end = if self.end_by {
            RecurrenceEnd::Date {
                through: date(&self.through)?,
            }
        } else {
            RecurrenceEnd::Count { count: self.count }
        };
        Ok(if let Some(id) = self.existing {
            Command::UpdateRecurring {
                id,
                name: name.into(),
                recurrence,
            }
        } else {
            Command::AddRecurring {
                after: self.after,
                name: name.into(),
                recurrence,
            }
        })
    }
}

fn pattern_name(pattern: RecurrencePattern) -> &'static str {
    match pattern {
        RecurrencePattern::Daily { .. } => "Daily",
        RecurrencePattern::Weekly { .. } => "Weekly",
        RecurrencePattern::Monthly { .. } => "Monthly",
        RecurrencePattern::Yearly { .. } => "Yearly",
    }
}

fn month_name(month: u8) -> String {
    NaiveDate::from_ymd_opt(2000, month.into(), 1)
        .map_or_else(|| month.to_string(), |date| date.format("%B").to_string())
}

fn month_rule(ui: &mut Ui, on: &mut MonthOccurrence) {
    ui.horizontal(|ui| {
        let by_day = matches!(on, MonthOccurrence::Day { .. });
        if menu::toggle(ui, "Day of month", by_day).clicked() && !by_day {
            *on = MonthOccurrence::Day { day: 1 };
        }
        if menu::toggle(ui, "Relative day", !by_day).clicked() && by_day {
            *on = MonthOccurrence::Position {
                position: MonthPosition::First,
                item: MonthItem::Monday,
            };
        }
        match on {
            MonthOccurrence::Day { day } => {
                ui.add(egui::DragValue::new(day).range(1..=31));
            }
            MonthOccurrence::Position { position, item } => {
                menu::combo("recurrence-order")
                    .selected_text(position.label())
                    .show_ui(ui, |ui| {
                        for value in MonthPosition::ALL {
                            ui.selectable_value(position, value, value.label());
                        }
                    });
                menu::combo("recurrence-day")
                    .selected_text(item.label())
                    .show_ui(ui, |ui| {
                        for value in MonthItem::ALL {
                            ui.selectable_value(item, value, value.label());
                        }
                    });
            }
        }
    });
}
