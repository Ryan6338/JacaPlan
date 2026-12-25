use crate::{App, file_dialog, menu, recovery::local_data_dir, theme::Palette, with_extension};
use eframe::egui::{self, Id, Ui};
use jacaplan_formats::{
    open_native,
    report_layout::{self, ReportLayout},
};
use std::path::PathBuf;

pub(super) struct Organizer {
    path: Option<PathBuf>,
    library: Vec<ReportLayout>,
    library_selected: usize,
    local_selected: usize,
    source: Option<Source>,
    confirm_remove: bool,
    message: Option<String>,
    error: Option<String>,
}

struct Source {
    name: String,
    layouts: Vec<ReportLayout>,
    selected: usize,
}

enum Action {
    AddToLibrary,
    CopyFromLibrary,
    RemoveFromLibrary,
    ExportLayout,
    OpenSource,
    CopyFromSource,
    SaveSourceInLibrary,
}

impl Organizer {
    pub(super) fn open(selected: usize) -> Self {
        let path = local_data_dir().map(|root| root.join("report-library.json"));
        let loaded = path.as_deref().map(report_layout::open_library).transpose();
        let (library, error) = match loaded {
            Ok(library) => (library.unwrap_or_default(), None),
            Err(error) => (Vec::new(), Some(format!("{error:#}"))),
        };
        Self {
            path,
            library,
            library_selected: 0,
            local_selected: selected,
            source: None,
            confirm_remove: false,
            message: None,
            error,
        }
    }
}

impl App {
    pub(super) fn show_report_organizer(
        &mut self,
        ctx: &egui::Context,
        frame: Option<&eframe::Frame>,
    ) -> bool {
        let Some(mut organizer) = self.report_designer.organizer.take() else {
            return false;
        };
        let plan = self.session.plan();
        let mut close = false;
        let mut action = None;
        let modal = egui::Modal::new(Id::new("report-organizer")).show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width() - 32.0).clamp(320.0, 630.0));
            ui.heading("Report Organizer");
            ui.horizontal(|ui| {
                if menu::command(ui, "Open project or layout…", true).clicked() {
                    action = Some(Action::OpenSource);
                }
                if organizer.source.is_some() && menu::command(ui, "Close source", true).clicked() {
                    organizer.source = None;
                }
            });
            ui.separator();
            ui.columns(2, |columns| {
                let [project, other] = columns else {
                    unreachable!()
                };
                project.strong("Current project");
                let has_current = report_list(
                    project,
                    "organizer-current",
                    &mut organizer.local_selected,
                    plan.reports
                        .iter()
                        .enumerate()
                        .map(|(index, report)| (index, report.name.as_str())),
                );
                if menu::command(
                    project,
                    "Copy to library",
                    has_current && organizer.path.is_some(),
                )
                .clicked()
                {
                    action = Some(Action::AddToLibrary);
                }
                if menu::command(project, "Export layout…", has_current).clicked() {
                    action = Some(Action::ExportLayout);
                }
                if let Some(source) = &mut organizer.source {
                    other.add(
                        egui::Label::new(egui::RichText::new(&source.name).strong()).truncate(),
                    );
                    let has_source = report_list(
                        other,
                        "organizer-source",
                        &mut source.selected,
                        available_layouts(&source.layouts),
                    );
                    if menu::command(other, "Copy to current project", has_source).clicked() {
                        action = Some(Action::CopyFromSource);
                    }
                    if menu::command(
                        other,
                        "Copy to library",
                        has_source && organizer.path.is_some(),
                    )
                    .clicked()
                    {
                        action = Some(Action::SaveSourceInLibrary);
                    }
                } else {
                    other.strong("Report library");
                    let before = organizer.library_selected;
                    let has_library = report_list(
                        other,
                        "organizer-library",
                        &mut organizer.library_selected,
                        available_layouts(&organizer.library),
                    );
                    if before != organizer.library_selected {
                        organizer.confirm_remove = false;
                    }
                    if menu::command(other, "Copy to current project", has_library).clicked() {
                        action = Some(Action::CopyFromLibrary);
                    }
                    if organizer.confirm_remove {
                        other.label("Remove the selected layout from the library?");
                        other.horizontal(|ui| {
                            if ui.button("Remove").clicked() {
                                action = Some(Action::RemoveFromLibrary);
                            }
                            if ui.button("Cancel").clicked() {
                                organizer.confirm_remove = false;
                            }
                        });
                    } else if menu::command(other, "Remove from library…", has_library).clicked()
                    {
                        organizer.confirm_remove = true;
                    }
                }
            });
            if let Some(error) = &organizer.error {
                ui.colored_label(Palette::ui(ui).critical_text, error);
            } else if let Some(message) = &organizer.message {
                ui.label(message);
            }
            ui.separator();
            close = ui.button("Done").clicked();
        });
        if close || modal.should_close() {
            return true;
        }
        if let Some(action) = action {
            organizer.message = None;
            organizer.error = None;
            if let Err(error) = self.organize_report(frame, &mut organizer, action) {
                organizer.error = Some(format!("{error:#}"));
            }
        }
        self.report_designer.organizer = Some(organizer);
        true
    }

    fn organize_report(
        &mut self,
        frame: Option<&eframe::Frame>,
        organizer: &mut Organizer,
        action: Action,
    ) -> anyhow::Result<()> {
        use anyhow::Context;

        let plan = self.session.plan();
        let current_layout = || {
            plan.reports
                .get(organizer.local_selected)
                .map(|report| ReportLayout::from_plan(report, plan))
                .context("Select an available report")
        };
        let source_layout = || -> anyhow::Result<&ReportLayout> {
            let source = organizer
                .source
                .as_ref()
                .context("Open a source project or layout")?;
            source
                .layouts
                .get(source.selected)
                .context("Select a layout to copy")
        };
        let path = || {
            organizer
                .path
                .as_deref()
                .context("The local report library location is unavailable")
        };
        match action {
            Action::OpenSource => {
                let Some(path) = file_dialog(frame)
                    .set_title("Open a JacaPlan project or report layout")
                    .add_filter(
                        "JacaPlan files",
                        &[jacaplan_formats::NATIVE_EXTENSION, "pcreport"],
                    )
                    .pick_file()
                else {
                    return Ok(());
                };
                let source = if path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("pcreport"))
                {
                    let layout = report_layout::open_layout(&path)?;
                    Source {
                        name: layout.report.name.clone(),
                        layouts: vec![layout],
                        selected: 0,
                    }
                } else {
                    let source = open_native(&path)?;
                    Source {
                        name: source.name.clone(),
                        layouts: source
                            .reports
                            .iter()
                            .map(|report| ReportLayout::from_plan(report, &source))
                            .collect(),
                        selected: 0,
                    }
                };
                organizer.source = Some(source);
                organizer.confirm_remove = false;
            }
            Action::AddToLibrary | Action::SaveSourceInLibrary => {
                let layout = if matches!(action, Action::AddToLibrary) {
                    current_layout()?
                } else {
                    source_layout()?.clone()
                };
                organizer.library = report_layout::copy_to_library(path()?, layout)?;
                organizer.library_selected = organizer.library.len() - 1;
                organizer.message = Some("Copied to the report library.".into());
            }
            Action::CopyFromLibrary | Action::CopyFromSource => {
                let layout = if matches!(action, Action::CopyFromLibrary) {
                    organizer
                        .library
                        .get(organizer.library_selected)
                        .context("Select a layout to copy")?
                } else {
                    source_layout()?
                };
                let (report, unresolved) = layout.instantiate(plan);
                let destination = plan.reports.len();
                let name = report.name.clone();
                if self.command(jacaplan_core::Command::SaveReport {
                    index: None,
                    report,
                }) {
                    organizer.local_selected = destination;
                    self.report_designer.select_report(destination);
                    organizer.message = Some(if unresolved == 0 {
                        format!("Copied {name} to this project.")
                    } else {
                        format!(
                            "Copied {name}. Omitted {unresolved} custom field, task, or resource references without a unique match in this project."
                        )
                    });
                }
            }
            Action::RemoveFromLibrary => {
                let selected = organizer
                    .library
                    .get(organizer.library_selected)
                    .context("Select a layout to remove")?;
                organizer.library = report_layout::remove_from_library(path()?, selected)?;
                organizer.confirm_remove = false;
                organizer.message = Some("Removed the layout from the report library.".into());
            }
            Action::ExportLayout => {
                let layout = current_layout()?;
                let Some(path) = file_dialog(frame)
                    .set_title("Export an editable report layout")
                    .add_filter("JacaPlan report layout", &["pcreport"])
                    .set_file_name("Report.pcreport")
                    .save_file()
                    .map(|path| with_extension(path, "pcreport"))
                else {
                    return Ok(());
                };
                self.check_export(&path)?;
                report_layout::save_layout(&path, &layout)?;
                organizer.message = Some(format!("Exported {}", path.display()));
            }
        }
        Ok(())
    }
}

fn available_layouts(layouts: &[ReportLayout]) -> impl Iterator<Item = (usize, &str)> {
    layouts
        .iter()
        .enumerate()
        .map(|(index, layout)| (index, layout.report.name.as_str()))
}

fn report_list<'a>(
    ui: &mut Ui,
    id: &'static str,
    selected: &mut usize,
    reports: impl Iterator<Item = (usize, &'a str)>,
) -> bool {
    egui::ScrollArea::vertical()
        .id_salt(id)
        .max_height(245.0)
        .min_scrolled_height(100.0)
        .show(ui, |ui| {
            let mut reports = reports.peekable();
            let Some(&(first, _)) = reports.peek() else {
                ui.weak("No reports");
                return false;
            };
            let mut selected_is_available = false;
            for (index, name) in reports {
                let button = egui::Button::selectable(*selected == index, name).truncate();
                if ui.add_sized([ui.available_width(), 0.0], button).clicked() {
                    *selected = index;
                }
                selected_is_available |= *selected == index;
            }
            if !selected_is_available {
                *selected = first;
            }
            true
        })
        .inner
}
