use crate::{App, file_dialog, theme::Palette, with_extension};
use eframe::egui::{self, RichText};
use jacaplan_core::{Plan, Schedule};
use jacaplan_formats::reports::{self, CsvReport, GanttPdf};

#[derive(Clone, Copy, Eq, PartialEq)]
enum Report {
    Pdf,
    Tasks,
    Milestones,
    ResourceUsage,
    Html,
}

pub(super) struct ReportDraft {
    report: Report,
    from: String,
    through: String,
    baseline: bool,
    baseline_slots: Vec<u8>,
    baseline_label: Option<String>,
    interim: Option<u8>,
    include_interim: bool,
    error: Option<String>,
}

impl ReportDraft {
    pub(super) fn new(
        plan: &Plan,
        schedule: &Schedule,
        baseline: bool,
        baseline_slots: Vec<u8>,
        interim: Option<u8>,
    ) -> Self {
        let mut from = schedule
            .rows
            .iter()
            .filter(|row| row.scheduled)
            .map(|row| row.start.date)
            .min()
            .unwrap_or(plan.start);
        let mut through = schedule.finish.map_or(plan.start, |finish| finish.date);
        let mut names = Vec::new();
        for &slot in &baseline_slots {
            if let Some(saved) = plan.baseline_at(slot) {
                names.push(jacaplan_core::baseline_name(slot));
                if baseline {
                    for (start, finish) in saved
                        .tasks
                        .values()
                        .filter_map(jacaplan_core::BaselineTask::dates)
                    {
                        from = from.min(start.date());
                        through = through.max(finish.date());
                    }
                }
            }
        }
        if let Some(saved) = interim.and_then(|slot| plan.interim_plans.get(&slot)) {
            for date in saved
                .tasks
                .values()
                .flat_map(|dates| [dates.start, dates.finish])
                .flatten()
            {
                from = from.min(date.date());
                through = through.max(date.date());
            }
        }
        Self {
            report: Report::Pdf,
            from: from.to_string(),
            through: through.to_string(),
            baseline,
            baseline_label: (!names.is_empty()).then(|| names.join(", ")),
            baseline_slots,
            interim,
            include_interim: interim.is_some(),
            error: None,
        }
    }

    fn pdf(&self) -> Result<GanttPdf, String> {
        let date = |value: &str| {
            crate::locale::project_date(value)
                .ok_or_else(|| "Enter PDF dates such as 25 Jan or YYYY-MM-DD.".to_owned())
        };
        let from = date(&self.from)?;
        let through = date(&self.through)?;
        if from > through {
            return Err("Choose an end date on or after the start date.".into());
        }
        Ok(GanttPdf {
            from,
            through,
            baseline: self.baseline,
        })
    }
}

impl App {
    pub(super) fn show_report(
        &mut self,
        ctx: &egui::Context,
        frame: Option<&eframe::Frame>,
        mut draft: ReportDraft,
    ) {
        let modal = egui::Modal::new(egui::Id::new("export-report")).show(ctx, |ui| {
            let palette = Palette::ui(ui);
            ui.set_width(405.0);
            ui.heading("Export report");
            ui.radio_value(&mut draft.report, Report::Pdf, "Gantt chart (PDF)");
            ui.radio_value(
                &mut draft.report,
                Report::Tasks,
                "Tasks (CSV)",
            );
            ui.radio_value(
                &mut draft.report,
                Report::Milestones,
                "Milestones (CSV)",
            );
            ui.radio_value(
                &mut draft.report,
                Report::ResourceUsage,
                "Resource usage (CSV)",
            );
            ui.radio_value(
                &mut draft.report,
                Report::Html,
                "Interactive read-only view (HTML)",
            )
            .on_hover_text("One portable file with the task table and Gantt chart. Viewers can search, filter, and zoom but cannot change the plan.");
            if draft.report == Report::Pdf {
                ui.separator();
                egui::Grid::new("report-dates").show(ui, |ui| {
                    for (label, text) in
                        [("From", &mut draft.from), ("Through", &mut draft.through)]
                    {
                        ui.label(label);
                        ui.add(
                            egui::TextEdit::singleline(text)
                                .hint_text("YYYY-MM-DD")
                                .desired_width(133.0),
                        );
                        ui.end_row();
                    }
                });
                if let Some(names) = &draft.baseline_label {
                    ui.checkbox(
                        &mut draft.baseline,
                        if draft.baseline_slots.len() == 1 {
                            format!("Include {names}")
                        } else {
                            "Include comparison baselines".into()
                        },
                    )
                    .on_hover_text(names);
                }
                if let Some(slot) = draft.interim {
                    ui.checkbox(
                        &mut draft.include_interim,
                        format!("Include {}", jacaplan_core::interim_name(slot)),
                    );
                }
            }
            if let Some(error) = &draft.error {
                ui.label(RichText::new(error).color(palette.critical_text));
            }
            ui.separator();
            ui.horizontal(|ui| {
                (
                    ui.add(
                        egui::Button::new(RichText::new("Export…").color(palette.on_primary))
                            .fill(palette.primary),
                    )
                    .clicked(),
                    ui.button("Cancel").clicked(),
                )
            })
            .inner
        });
        let (export, cancel) = modal.inner;
        if cancel || modal.should_close() {
            return;
        }
        if export {
            let plan = self.session.plan();
            let schedule = self.session.schedule();
            let pdf = if draft.report == Report::Pdf {
                match draft.pdf() {
                    Ok(pdf) => Some(pdf),
                    Err(error) => {
                        draft.error = Some(error);
                        self.report = Some(draft);
                        return;
                    }
                }
            } else {
                None
            };
            let (label, extension, filename) = match draft.report {
                Report::Pdf => ("PDF", "pdf", "Gantt.pdf"),
                Report::Tasks => ("CSV", "csv", "Tasks.csv"),
                Report::Milestones => ("CSV", "csv", "Milestones.csv"),
                Report::ResourceUsage => ("CSV", "csv", "Resource usage.csv"),
                Report::Html => ("HTML", "html", "Read-only plan.html"),
            };
            if let Some(path) = file_dialog(frame)
                .set_title("Export report")
                .add_filter(label, &[extension])
                .set_file_name(filename)
                .save_file()
                .map(|path| with_extension(path, extension))
            {
                let result = self.check_export(&path).and_then(|_| match draft.report {
                    Report::Pdf => reports::save_pdf_for_comparisons(
                        &path,
                        plan,
                        schedule,
                        pdf.unwrap(),
                        &draft.baseline_slots,
                        draft.interim.filter(|_| draft.include_interim),
                    ),
                    Report::Tasks => reports::save_csv(&path, plan, schedule, CsvReport::Tasks),
                    Report::Milestones => {
                        reports::save_csv(&path, plan, schedule, CsvReport::Milestones)
                    }
                    Report::ResourceUsage => {
                        reports::save_csv(&path, plan, schedule, CsvReport::ResourceUsage)
                    }
                    Report::Html => jacaplan_formats::html::save_html(
                        &path,
                        plan,
                        schedule,
                        chrono::Local::now().naive_local(),
                    ),
                });
                match result {
                    Ok(()) => {
                        self.status = Some(format!("Exported {}", path.display()));
                        return;
                    }
                    Err(error) => draft.error = Some(format!("{error:#}")),
                }
            }
        }
        self.report = Some(draft);
    }
}
