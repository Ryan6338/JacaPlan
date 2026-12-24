use eframe::egui::{self, Context, Ui};
use jacaplan_core::server_api::{DeleteProject, ProjectSummary};
use reqwest::Method;

use crate::{server_client::SAVE_CONFLICT, workspace::EditorConnection};

use super::{Event, SharedProjects};

pub(super) struct DeleteConfirmation {
    project: ProjectSummary,
    typed_name: String,
    opener: egui::Id,
    needs_focus: bool,
}

impl DeleteConfirmation {
    pub(super) fn new(project: ProjectSummary, opener: egui::Id) -> Self {
        Self {
            project,
            typed_name: String::new(),
            opener,
            needs_focus: true,
        }
    }
}

impl SharedProjects {
    pub(super) fn confirm_delete(&mut self, ui: &mut Ui) {
        let Some(confirmation) = &mut self.delete_confirmation else {
            return;
        };
        ui.heading("Delete shared project");
        ui.label(egui::RichText::new(&confirmation.project.name).strong());
        ui.label("This permanently deletes the shared project for everyone and removes its links to other projects.");
        let label = ui.label("Type the project name exactly as shown");
        let input = ui
            .add(egui::TextEdit::multiline(&mut confirmation.typed_name).desired_rows(1))
            .labelled_by(label.id);
        if std::mem::take(&mut confirmation.needs_focus) {
            input.request_focus();
        }
        let matches = !confirmation.typed_name.is_empty()
            && confirmation.typed_name == confirmation.project.name;
        let (cancel, delete) = ui
            .horizontal_wrapped(|ui| {
                let cancel = ui.button("Cancel").clicked();
                let delete = ui
                    .add_enabled(matches, egui::Button::new("Delete project permanently"))
                    .clicked();
                (cancel, delete)
            })
            .inner;
        if cancel {
            self.cancel_delete(ui.ctx());
        } else if delete && let Some(server) = self.server.clone() {
            let connection = EditorConnection {
                server,
                project: confirmation.project.id.clone(),
            };
            let request = DeleteProject {
                name: confirmation.typed_name.clone(),
            };
            self.status.clear();
            self.run(ui.ctx(), move || {
                let path = format!("/projects/{}", connection.project);
                connection.server.send_empty(Method::DELETE, &path, &request).map_err(|error| {
                    if error == SAVE_CONFLICT {
                        "The project name changed. Cancel, refresh projects, and confirm the new name.".into()
                    } else {
                        error
                    }
                })?;
                Ok(Event::DeletedProject(connection, request.name))
            });
        }
    }

    pub(super) fn cancel_delete(&mut self, ctx: &Context) {
        if let Some(confirmation) = self.delete_confirmation.take() {
            ctx.memory_mut(|memory| memory.request_focus(confirmation.opener));
            self.status.clear();
        }
    }
}
