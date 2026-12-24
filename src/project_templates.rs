use crate::{App, Switch, file_dialog, menu};
use chrono::NaiveDate;
use eframe::egui::{Context, Id, Modal, Ui};
use jacaplan_core::{Command, Plan, Schedule, Session};
use jacaplan_formats::template::{self, Conflict, Options, Selection};

pub(super) enum TemplateDialog {
    Copy(Box<CopyDraft>),
    Organizer(Box<OrganizerDraft>),
}

pub(super) struct CopyDraft {
    source: Plan,
    save: bool,
    name: String,
    start: String,
    options: Options,
    preview: Option<(Plan, Schedule)>,
    error: Option<String>,
}

pub(super) struct OrganizerDraft {
    source: Plan,
    selection: Selection,
    preview: Option<(u64, Command, Vec<String>)>,
    error: Option<String>,
}

impl TemplateDialog {
    pub fn copy(source: Plan, save: bool, today: NaiveDate) -> Self {
        Self::Copy(Box::new(CopyDraft {
            name: source.name.clone(),
            start: if save { source.start } else { today }.to_string(),
            source,
            save,
            options: Options::default(),
            preview: None,
            error: None,
        }))
    }

    pub fn organize(source: Plan) -> Self {
        Self::Organizer(Box::new(OrganizerDraft {
            source,
            selection: Selection::default(),
            preview: None,
            error: None,
        }))
    }
}

impl App {
    pub(super) fn show_project_templates(&mut self, ctx: &Context, frame: Option<&eframe::Frame>) {
        let Some(dialog) = self.template_dialog.take() else {
            return;
        };
        match dialog {
            TemplateDialog::Copy(mut draft) => {
                let response = Modal::new(Id::new("project-template-copy")).show(ctx, |ui| {
                    ui.set_width(470.0);
                    ui.heading(if draft.save { "Save project template" } else { "New project from template" });
                    ui.label(format!("Source · {}", draft.source.name));
                    let mut changed = ui.horizontal(|ui| {
                        ui.label("Project name");
                        ui.text_edit_singleline(&mut draft.name).changed()
                    }).inner;
                    changed |= ui.horizontal(|ui| {
                        ui.label("Start date");
                        ui.text_edit_singleline(&mut draft.start).changed()
                    }).inner;
                    changed |= ui.checkbox(&mut draft.options.assignments, "Keep assignments").changed();
                    if !draft.options.assignments {
                        draft.options.actuals = false;
                    }
                    if !draft.options.rates {
                        draft.options.actuals = false;
                    }
                    changed |= ui.add_enabled_ui(draft.options.assignments && draft.options.rates, |ui| {
                        ui.checkbox(&mut draft.options.actuals, "Keep posted actuals and progress").changed()
                    }).inner;
                    changed |= ui.checkbox(&mut draft.options.baselines, "Keep baselines and interim plans").changed();
                    changed |= ui.checkbox(&mut draft.options.rates, "Keep resource rates").changed();
                    ui.weak("Keeping posted actuals and their costs requires keeping assignments and rates. Saved baseline values are independent.");
                    if changed {
                        draft.preview = None;
                        draft.error = None;
                    }
                    if menu::command(ui, "Preview project copy", true).clicked() {
                        let result = crate::locale::DateInput::project(&draft.source).date(&draft.start)
                            .ok_or_else(|| anyhow::anyhow!("Enter a start date such as 25 Jan or YYYY-MM-DD."))
                            .and_then(|start| template::make_plan(&draft.source, &draft.name, start, draft.options))
                            .and_then(|plan| {
                                let schedule = Schedule::calculate(&plan)?;
                                Ok((plan, schedule))
                            });
                        match result {
                            Ok(preview) => { draft.preview = Some(preview); draft.error = None; }
                            Err(error) => { draft.preview = None; draft.error = Some(format!("{error:#}")); }
                        }
                    }
                    if let Some(error) = &draft.error {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                    if let Some((plan, schedule)) = &draft.preview {
                        let finish = schedule.finish.map_or("—".into(), |finish| finish.date.to_string());
                        ui.label(format!("{} · {} tasks · {} resources · {} assignments",
                            plan.name, plan.tasks.len(), plan.resources.pool.len(),
                            plan.resources.tasks.values().map(|task| task.assignments.len()).sum::<usize>()));
                        ui.label(format!("Start {} · Finish {finish}", plan.start));
                    }
                    ui.horizontal(|ui| {
                        let apply = menu::command(ui, if draft.save { "Save template…" } else { "Create project" }, draft.preview.is_some()).clicked();
                        let cancel = menu::command(ui, "Cancel", true).clicked();
                        (apply, cancel)
                    }).inner
                });
                let (apply, cancel) = response.inner;
                if apply && let Some((plan, _)) = &draft.preview {
                    if draft.save {
                        if let Some(path) = file_dialog(frame)
                            .add_filter("JacaPlan template", &[template::EXTENSION])
                            .set_file_name(format!("Template.{}", template::EXTENSION))
                            .save_file()
                        {
                            let path = crate::with_extension(path, template::EXTENSION);
                            match self
                                .check_export(&path)
                                .and_then(|_| template::save(&path, plan))
                            {
                                Ok(()) => {
                                    self.status = Some(format!("Saved {}", path.display()));
                                    return;
                                }
                                Err(error) => draft.error = Some(format!("{error:#}")),
                            }
                        }
                    } else {
                        match Session::new(plan.clone()) {
                            Ok(session) => {
                                self.prepared_plan = Some(session);
                                self.switch(Switch::OpenPreparedPlan, ctx, frame);
                                return;
                            }
                            Err(error) => draft.error = Some(error.to_string()),
                        }
                    }
                }
                if !cancel && !response.should_close() {
                    self.template_dialog = Some(TemplateDialog::Copy(draft));
                }
            }
            TemplateDialog::Organizer(mut draft) => {
                let response = Modal::new(Id::new("project-template-organizer")).show(ctx, |ui| {
                    ui.set_width(480.0);
                    ui.heading("Copy project settings");
                    ui.label(format!(
                        "{} → {}",
                        draft.source.name,
                        self.session.plan().name
                    ));
                    let previous = draft.selection.clone();
                    choice(
                        ui,
                        "Calendar",
                        &mut draft.selection.calendar,
                        draft.source.resources.calendars.keys(),
                    );
                    choice(
                        ui,
                        "Saved Gantt view",
                        &mut draft.selection.view,
                        draft.source.gantt_views.keys(),
                    );
                    choice(
                        ui,
                        "Table layout",
                        &mut draft.selection.columns,
                        draft
                            .source
                            .gantt_column_presets
                            .iter()
                            .flat_map(|presets| presets.keys()),
                    );
                    ui.horizontal(|ui| {
                        ui.label("Custom field");
                        let name = draft
                            .selection
                            .field
                            .and_then(|id| draft.source.custom_fields.get(&id))
                            .map_or("None", |field| &field.definition.name);
                        menu::combo("organizer-field")
                            .selected_text(name)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut draft.selection.field, None, "None");
                                for (&id, field) in &draft.source.custom_fields {
                                    ui.selectable_value(
                                        &mut draft.selection.field,
                                        Some(id),
                                        &field.definition.name,
                                    );
                                }
                            });
                    });
                    ui.horizontal(|ui| {
                        ui.label("If the name already exists");
                        menu::combo("organizer-conflict")
                            .selected_text(draft.selection.conflict.label())
                            .show_ui(ui, |ui| {
                                for option in Conflict::ALL {
                                    ui.selectable_value(
                                        &mut draft.selection.conflict,
                                        option,
                                        option.label(),
                                    );
                                }
                            });
                    });
                    if draft.selection != previous
                        || draft
                            .preview
                            .as_ref()
                            .is_some_and(|(revision, _, _)| *revision != self.session.revision())
                    {
                        draft.preview = None;
                    }
                    if menu::command(ui, "Preview settings copy", true).clicked() {
                        let result = template::organize(
                            &draft.source,
                            self.session.plan(),
                            &draft.selection,
                        )
                        .and_then(|(command, messages)| {
                            self.session.preview(command.clone())?;
                            Ok((self.session.revision(), command, messages))
                        });
                        match result {
                            Ok(preview) => {
                                draft.preview = Some(preview);
                                draft.error = None;
                            }
                            Err(error) => {
                                draft.preview = None;
                                draft.error = Some(format!("{error:#}"));
                            }
                        }
                    }
                    if let Some(error) = &draft.error {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                    if let Some((_, _, messages)) = &draft.preview {
                        if messages.is_empty() {
                            ui.label("No settings to copy.");
                        }
                        for message in messages {
                            ui.label(message);
                        }
                    }
                    ui.horizontal(|ui| {
                        let enabled = draft
                            .preview
                            .as_ref()
                            .is_some_and(|(_, _, messages)| !messages.is_empty());
                        let apply = menu::command(ui, "Copy settings", enabled).clicked();
                        let cancel = menu::command(ui, "Cancel", true).clicked();
                        (apply, cancel)
                    })
                    .inner
                });
                let (apply, cancel) = response.inner;
                if apply
                    && let Some((revision, command, _)) = draft.preview.take()
                    && revision == self.session.revision()
                    && self.command(command)
                {
                    return;
                }
                if !cancel && !response.should_close() {
                    self.template_dialog = Some(TemplateDialog::Organizer(draft));
                }
            }
        }
    }
}

fn choice<'a>(
    ui: &mut Ui,
    label: &str,
    chosen: &mut Option<String>,
    options: impl Iterator<Item = &'a String>,
) {
    ui.horizontal(|ui| {
        ui.label(label);
        menu::combo(("organizer-item", label))
            .selected_text(chosen.as_deref().unwrap_or("None"))
            .show_ui(ui, |ui| {
                ui.selectable_value(chosen, None, "None");
                for option in options {
                    ui.selectable_value(chosen, Some(option.clone()), option);
                }
            });
    });
}
