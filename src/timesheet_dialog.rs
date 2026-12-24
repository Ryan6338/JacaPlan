use crate::{App, file_dialog, menu};
use eframe::egui::{self, Context, Id};
use jacaplan_formats::timesheet::{RowStatus, TimesheetPreview, open_timesheet};

pub(super) struct TimesheetDraft {
    pub file_name: String,
    pub preview: TimesheetPreview,
    review_required: bool,
}

impl TimesheetDraft {
    pub(super) fn new(file_name: String, preview: TimesheetPreview) -> Self {
        Self {
            file_name,
            preview,
            review_required: false,
        }
    }

    pub(super) fn refresh(&mut self, session: &jacaplan_core::Session) {
        match self.preview.refresh(session) {
            Ok(changed) => self.review_required |= changed,
            Err(error) => self.preview.schedule_error = Some(format!("{error:#}")),
        }
    }
}

impl App {
    pub(super) fn open_timesheet(&mut self, frame: Option<&eframe::Frame>) {
        let Some(path) = file_dialog(frame)
            .set_title("Import timesheet")
            .add_filter("Timesheets", &["csv", "tsv"])
            .pick_file()
        else {
            return;
        };
        match open_timesheet(&path, &self.session) {
            Ok(preview) => {
                self.timesheet = Some(TimesheetDraft::new(
                    path.file_name()
                        .unwrap_or(path.as_os_str())
                        .to_string_lossy()
                        .into_owned(),
                    preview,
                ));
            }
            Err(error) => self.error = Some(format!("{error:#}")),
        }
    }

    pub(super) fn show_timesheet(&mut self, ctx: &Context) -> bool {
        let Some(mut draft) = self.timesheet.take() else {
            return false;
        };
        let preview = &draft.preview;
        let ready = preview.ready_count();
        let duplicates = preview
            .rows
            .iter()
            .filter(|row| matches!(row.status, RowStatus::Duplicate(_)))
            .count();
        let invalid = preview.rows.len() - ready - duplicates;
        let can_apply = preview.schedule_error.is_none() && ready > 0 && !draft.review_required;
        let row_label = if ready == 1 { "row" } else { "rows" };
        let modal = egui::Modal::new(Id::new("timesheet-preview")).show(ctx, |ui| {
            ui.set_width(742.0);
            ui.heading("Review timesheet");
            ui.label(&draft.file_name);
            ui.label(format!(
                "{ready} ready · {duplicates} duplicate · {invalid} invalid"
            ));
            if draft.review_required {
                ui.label("Shared project changes affected these rows. Review the updated results before importing.");
            }
            if let Some(error) = &preview.schedule_error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            const COLUMNS: [(&str, f32); 7] = [
                ("Line", 43.0),
                ("Task", 137.0),
                ("Resource", 118.0),
                ("Date", 94.0),
                ("Reg (min)", 76.0),
                ("OT (min)", 72.0),
                ("Result", 198.0),
            ];
            ui.separator();
            if draft.review_required && ui.button("Review complete").clicked() {
                draft.review_required = false;
            }
            crate::table::show(ui, "timesheet-rows", &COLUMNS, &preview.rows, |row| row.line, 330.0, |cells, row| {
                let status = match &row.status {
                    RowStatus::Ready => "Ready",
                    RowStatus::Duplicate(reason) => reason,
                    RowStatus::Invalid(reason) => reason,
                };
                cells.text(row.line.to_string());
                for value in [&row.task, &row.resource, &row.date, &row.regular, &row.overtime] {
                    cells.text(value);
                }
                cells.text(status);
            });
            ui.separator();
            ui.horizontal(|ui| {
                let apply = ui
                    .add_enabled_ui(can_apply, |ui| {
                        menu::primary(ui, &format!("Import {ready} ready {row_label}")).clicked()
                    })
                    .inner;
                (apply, ui.button("Cancel").clicked())
            })
            .inner
        });
        if modal.inner.0 {
            if let Some(command) = preview.command()
                && self.command(command)
            {
                self.status = Some(format!("Imported {ready} timesheet {row_label}"));
            }
        } else if !modal.inner.1 && !modal.should_close() {
            self.timesheet = Some(draft);
        }
        true
    }
}
