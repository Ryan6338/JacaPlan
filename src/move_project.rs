use crate::{App, locale};
use eframe::egui::{Context, Modal, ScrollArea};
use jacaplan_core::{
    Command, Session,
    project_move::{MoveProject, fixed_dates},
};

pub(super) struct Draft {
    date: String,
    move_deadlines: bool,
    finish_based: bool,
    preview: Option<Preview>,
    error: Option<String>,
}

struct Preview {
    revision: u64,
    options: MoveProject,
    rows: Vec<String>,
}

impl Draft {
    pub(super) fn new(session: &Session) -> Self {
        let plan = session.plan();
        Self {
            date: locale::get().input_date(plan.finish_anchor.map_or(plan.start, |at| at.date())),
            move_deadlines: true,
            finish_based: plan.finish_anchor.is_some(),
            preview: None,
            error: None,
        }
    }

    fn preview(&self, session: &Session) -> Result<Preview, String> {
        let date = locale::DateInput::project(session.plan())
            .date(&self.date)
            .ok_or("Enter a valid project anchor date.")?;
        let options = MoveProject {
            date,
            move_deadlines: self.move_deadlines,
        };
        let plan = session.plan();
        let (next, schedule) = session
            .preview(Command::MoveProject(options))
            .map_err(|error| error.to_string())?;
        let fixed = fixed_dates(plan, session.schedule());
        let mut rows = Vec::new();
        for ((task, old), new) in plan
            .tasks
            .iter()
            .zip(&session.schedule().rows)
            .zip(&schedule.rows)
        {
            let mut changes = Vec::new();
            if old.scheduled
                && new.scheduled
                && (old.start != new.start || old.finish != new.finish)
            {
                changes.push(format!(
                    "{}–{} → {}–{}",
                    locale::get().date_time(old.start.datetime()),
                    locale::get().date_time(old.finish.datetime()),
                    locale::get().date_time(new.start.datetime()),
                    locale::get().date_time(new.finish.datetime()),
                ));
            }
            let before = plan.task_rules.get(&task.id);
            let after = next.task_rules.get(&task.id);
            for (finish, label) in [(false, "Manual start"), (true, "Manual finish")] {
                let previous = before
                    .and_then(|rule| rule.manual.as_ref())
                    .and_then(|manual| manual.date(finish));
                let current = after
                    .and_then(|rule| rule.manual.as_ref())
                    .and_then(|manual| manual.date(finish));
                if let (Some(previous), Some(current)) = (previous, current)
                    && previous != current
                {
                    changes.push(format!(
                        "{label} {} → {}",
                        locale::get().date_time(previous),
                        locale::get().date_time(current)
                    ));
                }
            }
            if let (Some(previous), Some(current)) =
                (plan.constraint(task.id), next.constraint(task.id))
                && previous != current
            {
                changes.push(format!(
                    "Constraint {} → {}",
                    locale::get().date_time(previous.at),
                    locale::get().date_time(current.at)
                ));
            }
            if let Some(reason) = fixed.get(&task.id) {
                changes.push(format!("{reason} stays fixed"));
            }
            if let Some(deadline) = plan.deadline(task.id) {
                let label = if next.deadline(task.id) == Some(deadline) {
                    "Deadline stays"
                } else {
                    "Deadline moves to"
                };
                changes.push(format!(
                    "{label} {}",
                    locale::get().date_time(next.deadline(task.id).unwrap_or(deadline))
                ));
            }
            if !changes.is_empty() {
                rows.push(format!(
                    "#{} {} · {}",
                    task.id,
                    task.name,
                    changes.join(" · ")
                ));
            }
        }
        Ok(Preview {
            revision: session.revision(),
            options,
            rows,
        })
    }
}

impl App {
    pub(super) fn show_move_project(&mut self, ctx: &Context) {
        let Some(mut draft) = self.move_project.take() else {
            return;
        };
        let response = Modal::new(eframe::egui::Id::new("move-project")).show(ctx, |ui| {
            ui.heading("Move project");
            ui.horizontal(|ui| {
                ui.label(if draft.finish_based {
                    "New finish date"
                } else {
                    "New start date"
                });
                if ui.text_edit_singleline(&mut draft.date).changed() {
                    draft.preview = None;
                }
            });
            if ui
                .checkbox(&mut draft.move_deadlines, "Move deadlines")
                .changed()
            {
                draft.preview = None;
            }
            if let Some(preview) = &draft.preview {
                ui.label(format!(
                    "New project anchor {}",
                    locale::get().date(preview.options.date)
                ));
                ui.weak("Posted actuals, baselines and external predecessor dates stay fixed.");
                ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    for row in &preview.rows {
                        ui.label(row);
                    }
                });
            }
            if let Some(error) = &draft.error {
                ui.label(error);
            }
            ui.horizontal(|ui| {
                let preview = ui.button("Preview project move").clicked();
                let apply = ui
                    .add_enabled(
                        draft.preview.is_some(),
                        eframe::egui::Button::new("Apply move"),
                    )
                    .clicked();
                (preview, apply, ui.button("Cancel").clicked())
            })
            .inner
        });
        let (preview, apply, cancel) = response.inner;
        if cancel || response.should_close() {
            return;
        }
        if preview {
            match draft.preview(&self.session) {
                Ok(next) => {
                    draft.preview = Some(next);
                    draft.error = None;
                }
                Err(error) => draft.error = Some(error),
            }
        }
        if apply && let Some(preview) = draft.preview.take() {
            if preview.revision != self.session.revision() {
                draft.error = Some("The project changed. Preview the move again.".into());
            } else if self.command(Command::MoveProject(preview.options)) {
                return;
            }
        }
        self.move_project = Some(draft);
    }
}
