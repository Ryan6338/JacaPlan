use crate::{App, menu};
use chrono::NaiveDate;
use eframe::egui::{Context, Id, Modal, ScrollArea};
use jacaplan_core::{Command, Session, TaskId, TaskMode, TaskProgressEdit, Timing};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Scheduled,
    CompletedOnly,
    Reschedule,
}

impl Mode {
    const ALL: [Self; 3] = [Self::Scheduled, Self::CompletedOnly, Self::Reschedule];

    fn label(self) -> &'static str {
        match self {
            Self::Scheduled => "Update to scheduled completion",
            Self::CompletedOnly => "Mark completed tasks only",
            Self::Reschedule => "Move unfinished work after the cutoff",
        }
    }
}

pub(super) struct ProgressUpdate {
    selected: BTreeSet<TaskId>,
    all: bool,
    date: String,
    mode: Mode,
    preview: Option<Preview>,
    error: Option<String>,
}

struct Preview {
    revision: u64,
    command: Command,
    changes: Vec<String>,
    skipped: Vec<String>,
    downstream: Vec<String>,
}

impl ProgressUpdate {
    pub fn new(session: &Session, selected: BTreeSet<TaskId>, today: NaiveDate) -> Self {
        Self {
            all: selected.is_empty(),
            selected,
            date: session
                .plan()
                .resources
                .status_date
                .unwrap_or(today)
                .to_string(),
            mode: Mode::default(),
            preview: None,
            error: None,
        }
    }

    fn preview(&self, session: &Session) -> Result<Preview, String> {
        let cutoff = crate::locale::DateInput::project(session.plan())
            .date(&self.date)
            .ok_or("Enter a cutoff date such as 25 Jan or YYYY-MM-DD.")?
            .succ_opt()
            .filter(|date| chrono::Datelike::year(date) <= 9999)
            .ok_or("The cutoff is too late.")?;
        let cutoff_at = cutoff.and_hms_opt(0, 0, 0).unwrap();
        let plan = session.plan();
        let schedule = session.schedule();
        let mut commands = Vec::new();
        let mut changes = Vec::new();
        let mut skipped = Vec::new();
        let mut changed = BTreeSet::new();
        for (index, (task, row)) in plan.tasks.iter().zip(&schedule.rows).enumerate() {
            if (!self.all && !self.selected.contains(&task.id)) || plan.is_summary(index) {
                continue;
            }
            let label = format!("#{} {}", task.id, task.name);
            if !row.active || !row.scheduled {
                skipped.push(format!("{label} · Inactive or unscheduled"));
                continue;
            }
            if row.actual_finish.is_some() || row.percent_complete == 100 {
                skipped.push(format!("{label} · Already complete"));
                continue;
            }
            let command = if self.mode == Mode::Reschedule {
                let remaining = row.remaining_start.unwrap_or(row.start).datetime();
                if remaining >= cutoff_at {
                    skipped.push(format!(
                        "{label} · Remaining work is already after the cutoff"
                    ));
                    continue;
                }
                if row.mode == TaskMode::Manual
                    || row.manual_start
                    || row.manual_finish
                    || row
                        .constraint
                        .is_some_and(|constraint| constraint.kind.fixed())
                {
                    skipped.push(format!("{label} · Fixed or manual dates"));
                    continue;
                }
                changes.push(format!("{label} · Move remaining work after {}", self.date));
                Command::SetRemainingNotBefore {
                    id: task.id,
                    date: Some(cutoff),
                }
            } else {
                let expected = scheduled_completion(row, cutoff_at);
                if expected < row.percent_complete {
                    skipped.push(format!(
                        "{label} · Recorded progress is ahead of the cutoff"
                    ));
                    continue;
                }
                if expected == row.percent_complete
                    || self.mode == Mode::CompletedOnly && expected < 100
                {
                    skipped.push(format!("{label} · No progress to post"));
                    continue;
                }
                let planning = plan
                    .resources
                    .tasks
                    .get(&task.id)
                    .map(|settings| &settings.planning);
                if row
                    .actual_start
                    .is_some_and(|actual| actual.datetime() >= cutoff_at)
                    || planning.is_some_and(|planning| {
                        planning.assignments.values().any(|assignment| {
                            assignment
                                .actual
                                .last_key_value()
                                .is_some_and(|(&date, _)| date >= cutoff)
                        })
                    })
                {
                    skipped.push(format!(
                        "{label} · Recorded actuals extend beyond the cutoff"
                    ));
                    continue;
                }
                let command = Command::SetTaskProgress {
                    id: task.id,
                    edit: TaskProgressEdit::Percent(Some(expected)),
                };
                if expected == 100
                    && let Some(planning) = planning
                    && let Err(error) = planning.check_finish_forecast(task.id)
                {
                    skipped.push(format!("{label} · {error}"));
                    continue;
                }
                changes.push(format!(
                    "{label} · {}% to {expected}%",
                    row.percent_complete
                ));
                command
            };
            changed.insert(task.id);
            commands.push(command);
        }
        let command = Command::Batch(commands);
        let (_, forecast) = session
            .preview(command.clone())
            .map_err(|error| error.to_string())?;
        if self.mode == Mode::Reschedule {
            for (index, row) in forecast.rows.iter().enumerate() {
                if changed.contains(&row.task)
                    && row.remaining_start.unwrap_or(row.start).datetime() < cutoff_at
                {
                    return Err(format!(
                        "{} cannot move after this cutoff with the current schedule. Narrow the selection or adjust its scheduling constraints.",
                        plan.tasks[index].name
                    ));
                }
            }
        }
        let downstream = schedule
            .rows
            .iter()
            .zip(&forecast.rows)
            .filter_map(|(before, after)| {
                if changed.contains(&before.task)
                    || before.start == after.start && before.finish == after.finish
                {
                    return None;
                }
                let task = &plan.tasks[plan.index(before.task)?];
                Some(format!(
                    "#{} {} · Finish {} to {}",
                    task.id,
                    task.name,
                    before.finish.datetime(),
                    after.finish.datetime()
                ))
            })
            .collect();
        Ok(Preview {
            revision: session.revision(),
            command,
            changes,
            skipped,
            downstream,
        })
    }
}

fn scheduled_completion(row: &Timing, cutoff: chrono::NaiveDateTime) -> u8 {
    if row.finish.datetime() < cutoff {
        return 100;
    }
    let (work, elapsed) =
        row.work_segments
            .iter()
            .fold((0, 0), |(work, elapsed), (start, finish)| {
                let start = start.datetime();
                let finish = finish.datetime();
                (
                    work + (finish - start).num_minutes(),
                    elapsed + (finish.min(cutoff) - start).num_minutes().max(0),
                )
            });
    if work <= 0 {
        0
    } else {
        (elapsed * 100 / work).clamp(0, 99) as u8
    }
}

impl App {
    pub(super) fn show_progress_update(&mut self, ctx: &Context) {
        let Some(mut draft) = self.progress_update.take() else {
            return;
        };
        let modal = Modal::new(Id::new("update-project-progress")).show(ctx, |ui| {
            ui.set_width(530.0);
            ui.heading("Update Project Progress");
            let mut changed = ui
                .horizontal(|ui| {
                    ui.label("Through date");
                    ui.text_edit_singleline(&mut draft.date).changed()
                })
                .inner;
            ui.horizontal(|ui| {
                changed |= ui
                    .selectable_value(&mut draft.all, true, "Entire project")
                    .changed();
                let label = format!("Selected tasks ({})", draft.selected.len());
                changed |= ui
                    .add_enabled_ui(!draft.selected.is_empty(), |ui| {
                        ui.selectable_value(&mut draft.all, false, label).changed()
                    })
                    .inner;
            });
            menu::combo("bulk-progress-mode")
                .selected_text(draft.mode.label())
                .show_ui(ui, |ui| {
                    for mode in Mode::ALL {
                        changed |= ui
                            .selectable_value(&mut draft.mode, mode, mode.label())
                            .changed();
                    }
                });
            let stale = draft
                .preview
                .as_ref()
                .is_some_and(|preview| preview.revision != self.session.revision());
            if changed || stale {
                draft.preview = None;
                draft.error = stale.then(|| "The schedule changed. Run the preview again.".into());
            }
            if menu::command(ui, "Preview progress update", true).clicked() {
                match draft.preview(&self.session) {
                    Ok(preview) => {
                        draft.preview = Some(preview);
                        draft.error = None;
                    }
                    Err(error) => {
                        draft.preview = None;
                        draft.error = Some(error);
                    }
                }
            }
            if let Some(error) = &draft.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            if let Some(preview) = &draft.preview {
                ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                    for (heading, rows) in [
                        ("Proposed task updates", &preview.changes),
                        ("Skipped or conflicting tasks", &preview.skipped),
                        ("Other forecast changes", &preview.downstream),
                    ] {
                        ui.strong(format!("{heading} ({})", rows.len()));
                        for row in rows {
                            ui.label(row);
                        }
                    }
                });
            }
            ui.horizontal(|ui| {
                let enabled = draft
                    .preview
                    .as_ref()
                    .is_some_and(|preview| !preview.changes.is_empty());
                let apply = menu::command(ui, "Apply progress update", enabled).clicked();
                let cancel = menu::command(ui, "Cancel", true).clicked();
                (apply, cancel)
            })
            .inner
        });
        let (apply, cancel) = modal.inner;
        if apply && let Some(preview) = draft.preview.take() {
            if preview.revision == self.session.revision() && self.command(preview.command) {
                return;
            }
            draft.error = Some("The update could not be applied. Review a fresh preview.".into());
        }
        if !cancel && !modal.should_close() {
            self.progress_update = Some(draft);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jacaplan_core::{ConstraintKind, DateConstraint, Plan, TaskSplit};

    fn fixture() -> Session {
        let date = |day| NaiveDate::from_ymd_opt(2026, 1, day).unwrap();
        let at = |day, hour| date(day).and_hms_opt(hour, 0, 0).unwrap();
        let mut session = Session::new(Plan::new("Weekly review", date(5))).unwrap();
        for (name, duration) in [
            ("Completed", "1d"),
            ("Started", "2d"),
            ("Milestone", "0d"),
            ("Future", "1d"),
            ("Split", "3d"),
        ] {
            session
                .execute(Command::Add {
                    after: None,
                    name: name.into(),
                    duration: duration.parse().unwrap(),
                    predecessors: vec![],
                })
                .unwrap();
        }
        session
            .execute(Command::SetTaskProgress {
                id: TaskId(1),
                edit: TaskProgressEdit::Percent(Some(100)),
            })
            .unwrap();
        session
            .execute(Command::SetTaskProgress {
                id: TaskId(2),
                edit: TaskProgressEdit::ActualStart(Some(at(5, 8))),
            })
            .unwrap();
        session
            .execute(Command::SetTaskRules {
                id: TaskId(4),
                constraint: Some(DateConstraint {
                    kind: ConstraintKind::StartNoEarlier,
                    at: at(12, 8),
                }),
                deadline: None,
            })
            .unwrap();
        session
            .execute(Command::SetTaskSplits {
                id: TaskId(5),
                splits: vec![TaskSplit {
                    pause: at(6, 8),
                    resume: at(7, 8),
                }],
            })
            .unwrap();
        session
    }

    #[test]
    fn bulk_progress_handles_splits_and_milestones_and_applies_one_undoable_edit() {
        let mut session = fixture();
        let before = session.plan().clone();
        let date = NaiveDate::from_ymd_opt(2026, 1, 6).unwrap();
        let mut draft = ProgressUpdate::new(&session, BTreeSet::new(), date);
        draft.mode = Mode::CompletedOnly;
        let completed = draft.preview(&session).unwrap();
        assert!(
            completed
                .changes
                .iter()
                .any(|row| row.contains("Milestone"))
        );
        assert!(!completed.changes.iter().any(|row| row.contains("Split")));
        draft.mode = Mode::Scheduled;
        let preview = draft.preview(&session).unwrap();
        assert_eq!(session.plan(), &before);
        assert!(
            preview
                .skipped
                .iter()
                .any(|row| row.contains("Already complete"))
        );
        assert!(
            preview
                .changes
                .iter()
                .any(|row| row.contains("Split") && row.ends_with("33%"))
        );
        let recorded_start = session.schedule().rows[1].actual_start;
        session.execute(preview.command).unwrap();
        assert_eq!(session.schedule().rows[1].actual_start, recorded_start);
        assert_eq!(session.schedule().rows[2].percent_complete, 100);
        assert_eq!(session.schedule().rows[3].percent_complete, 0);
        let result = session.plan().clone();
        session.execute(Command::Undo).unwrap();
        assert_eq!(session.plan(), &before);
        session.execute(Command::Redo).unwrap();
        assert_eq!(session.plan(), &result);
        assert_ne!(session.revision(), preview.revision);
    }

    #[test]
    fn bulk_rescheduling_only_sets_forecast_inputs_for_the_selected_tasks() {
        let mut session = fixture();
        let original = session.plan().clone();
        let cutoff = NaiveDate::from_ymd_opt(2026, 1, 10).unwrap();
        let mut draft = ProgressUpdate::new(&session, BTreeSet::from([TaskId(2)]), cutoff);
        draft.mode = Mode::Reschedule;
        let preview = draft.preview(&session).unwrap();
        assert_eq!(preview.changes.len(), 1);
        let started = session.schedule().rows[1].actual_start;
        session.execute(preview.command).unwrap();
        assert_eq!(session.schedule().rows[1].actual_start, started);
        assert_eq!(
            session.schedule().rows[1].remaining_start.unwrap().date,
            NaiveDate::from_ymd_opt(2026, 1, 12).unwrap()
        );
        for id in [TaskId(1), TaskId(3), TaskId(4), TaskId(5)] {
            assert_eq!(
                original.task_rules.get(&id),
                session.plan().task_rules.get(&id)
            );
            assert_eq!(
                original.resources.tasks.get(&id),
                session.plan().resources.tasks.get(&id)
            );
        }
    }
}
