mod axis;
mod canvas;
mod chart_fill;
mod chart_filter;
mod chart_gallery;
mod combo;
mod organizer;
mod output;
mod tables;
mod text;

use crate::{App, file_dialog, menu, theme::Palette, with_extension};
use eframe::egui::{self, Id, RichText, Stroke, Ui};
use jacaplan_core::{
    Command, FieldScope, MAX_BASELINE_SLOT, MAX_DEPTH, Plan, baseline_name,
    report::{
        MIN_BLOCK_HEIGHT, MIN_BLOCK_WIDTH, ProjectReportSource, ProjectReportTable, REPORT_COLUMNS,
        REPORT_ROWS, Report, ReportAccent, ReportAggregation, ReportAxisTitle, ReportBlock,
        ReportBounds, ReportChart, ReportChartDepth, ReportComparison, ReportContent,
        ReportDataLabelContent, ReportDataLabelFormat, ReportDataLabelKey, ReportDataLabelOffset,
        ReportDataLabelOverride, ReportDataLabelPosition, ReportField, ReportFilter, ReportFrame,
        ReportLabelSeparator, ReportMatch, ReportMetric, ReportOrder, ReportOrientation,
        ReportOutline, ReportPage, ReportPageSetup, ReportPaper, ReportPeriod, ReportPointKey,
        ReportQuery, ReportRule, ReportSeries, ReportSeriesKey, ReportShape, ReportSource,
        ReportTemplate, ReportTextAlign, ReportTheme, ReportTimeChart, ReportTimeData,
        ReportTimeMeasure, ReportTimeScope, ReportTitleOrientation, ReportTitlePosition,
    },
};
use jacaplan_formats::reports::{
    design::{ChartDataLabelRegion, ChartPointRegion, ReportData, TableCellRegion},
    save_designed_report_pdf,
};

pub(super) fn install_text_fonts(ctx: &egui::Context) {
    text::install_fonts(ctx);
}

#[derive(Default)]
pub(super) struct ReportDesigner {
    report: usize,
    peer_items: Vec<(u32, u32, String)>,
    page: usize,
    selected: Option<usize>,
    selected_label: Option<ReportDataLabelKey>,
    preview: bool,
    actual_size: bool,
    gesture: Option<canvas::Gesture>,
    dialog: Option<Dialog>,
    shared_dialog_conflict: bool,
    organizer: Option<organizer::Organizer>,
    pictures: canvas::Pictures,
}

enum Dialog {
    Name {
        action: NameAction,
        name: String,
        focus: bool,
    },
    Section {
        index: usize,
        title: String,
        body: Option<Box<text::Editor>>,
    },
    DataLabel {
        index: usize,
        key: ReportDataLabelKey,
        caption: String,
        editor: Box<text::Editor>,
        chart_text: String,
        customized: bool,
        offset: Option<ReportDataLabelOffset>,
        hidden: bool,
    },
    TableCell {
        index: usize,
        editor: tables::CellEditor,
    },
    ChartPoint {
        index: usize,
        editor: combo::PointEditor,
    },
    ChartSeriesPaint {
        index: usize,
        editor: combo::SeriesEditor,
    },
    ChartFills {
        index: usize,
        editor: chart_fill::AreaEditor,
    },
    ChartFilters {
        index: usize,
        editor: chart_filter::Editor,
    },
    ChartGallery {
        index: usize,
        editor: chart_gallery::Editor,
    },
    ChartDates {
        index: usize,
        chart: ReportTimeChart,
        from: String,
        through: String,
    },
    ValueAxis {
        index: usize,
        secondary: bool,
        percentage: bool,
        editor: axis::Editor,
    },
    DateAxis {
        index: usize,
        editor: axis::DateEditor,
    },
    Filter {
        index: usize,
        source: ReportSource,
        draft: ReportFilter,
    },
    PageSetup(ReportPageSetup),
    DeleteReport,
    DeletePage,
}

enum NameAction {
    New(ReportTemplate),
    Rename,
    Duplicate,
}

impl ReportDesigner {
    pub(super) fn editing(&self) -> bool {
        self.gesture.is_some() || self.dialog.is_some() && !self.shared_dialog_conflict
    }

    pub(super) fn presence_target(
        &self,
        plan: &Plan,
    ) -> Option<jacaplan_core::server_api::PresenceTarget> {
        if self.shared_dialog_conflict {
            return None;
        }
        let report = plan.reports.get(self.report)?;
        let item = self
            .dialog
            .as_ref()
            .and_then(Dialog::section_index)
            .or(self.selected)
            .filter(|&item| {
                report
                    .pages
                    .get(self.page)
                    .is_some_and(|page| item < page.blocks.len())
            });
        let index = u32::try_from(self.report).ok()?;
        Some(jacaplan_core::server_api::PresenceTarget::Report {
            index,
            page: u32::try_from(self.page).ok(),
            item: item.and_then(|item| u32::try_from(item).ok()),
        })
    }

    pub(super) fn has_dialog(&self) -> bool {
        self.dialog.is_some() || self.organizer.is_some()
    }

    pub(super) fn blocks_shared_refresh(&self) -> bool {
        self.gesture.is_some() || self.organizer.is_some()
    }

    pub(super) fn refresh_shared(&mut self, previous: &Plan, current: &Plan) {
        let previous_report = previous.reports.get(self.report);
        let index = previous_report.and_then(|old| {
            current
                .reports
                .iter()
                .position(|report| report.name == old.name)
        });
        let current_report = index.map(|index| &current.reports[index]);
        if let Some(dialog) = &self.dialog {
            self.shared_dialog_conflict |=
                !dialog.can_refresh(previous_report, current_report, self.page);
        }
        if let Some(index) = index {
            self.report = index;
            if let (Some(previous), Some(current)) = (previous_report, current_report) {
                let previous_page = self.page;
                self.page = self.page.min(current.pages.len().saturating_sub(1));
                let valid_selection = self.page == previous_page
                    && self.selected.is_some_and(|index| {
                        let old = previous
                            .pages
                            .get(self.page)
                            .and_then(|page| page.blocks.get(index));
                        let new = current
                            .pages
                            .get(self.page)
                            .and_then(|page| page.blocks.get(index));
                        old.is_some() && old == new
                    });
                if !valid_selection {
                    self.reset_selection();
                }
            }
        } else {
            self.select_report(self.report.min(current.reports.len().saturating_sub(1)));
        }
    }

    pub(super) fn cancel_gesture(&mut self) -> bool {
        self.gesture.take().is_some()
    }

    pub(super) fn reset_selection(&mut self) {
        self.selected = None;
        self.selected_label = None;
        self.gesture = None;
    }

    fn select_section(&mut self, index: usize) {
        self.selected = Some(index);
        self.selected_label = None;
    }

    fn select_report(&mut self, report: usize) {
        self.report = report;
        self.page = 0;
        self.preview = false;
        self.reset_selection();
    }

    fn select_page(&mut self, page: usize) {
        self.page = page;
        self.reset_selection();
    }
}

impl Dialog {
    fn section_index(&self) -> Option<usize> {
        match self {
            Self::Section { index, .. }
            | Self::DataLabel { index, .. }
            | Self::TableCell { index, .. }
            | Self::ChartPoint { index, .. }
            | Self::ChartSeriesPaint { index, .. }
            | Self::ChartFills { index, .. }
            | Self::ChartFilters { index, .. }
            | Self::ChartGallery { index, .. }
            | Self::ChartDates { index, .. }
            | Self::ValueAxis { index, .. }
            | Self::DateAxis { index, .. }
            | Self::Filter { index, .. } => Some(*index),
            _ => None,
        }
    }

    fn can_refresh(
        &self,
        previous: Option<&Report>,
        current: Option<&Report>,
        page: usize,
    ) -> bool {
        if matches!(
            self,
            Self::Name {
                action: NameAction::New(_),
                ..
            }
        ) {
            return true;
        }
        let (Some(previous), Some(current)) = (previous, current) else {
            return false;
        };
        let old_page = previous.pages.get(page);
        let new_page = current.pages.get(page);
        if let Some(index) = self.section_index() {
            let Some(old) = old_page.and_then(|page| page.blocks.get(index)) else {
                return false;
            };
            let Some(new) = new_page.and_then(|page| page.blocks.get(index)) else {
                return false;
            };
            return if matches!(self, Self::Section { .. }) {
                old.title == new.title
                    && old.content == new.content
                    && old.appearance.text_spans == new.appearance.text_spans
            } else {
                old == new
            };
        }
        match self {
            Self::Name { .. } => true,
            Self::PageSetup(_) => previous.setup == current.setup,
            Self::DeleteReport => previous == current,
            Self::DeletePage => {
                old_page.is_some() && old_page == new_page && current.pages.len() > 1
            }
            _ => false,
        }
    }

    fn draft_text(&self) -> Option<String> {
        match self {
            Self::Name { name, .. } => Some(name.clone()),
            Self::Section { title, body, .. } => Some(body.as_ref().map_or_else(
                || title.clone(),
                |body| format!("{title}\n{}", body.plain_text()),
            )),
            Self::DataLabel { editor, .. } => Some(editor.plain_text().to_owned()),
            _ => None,
        }
    }
}

impl App {
    pub(super) fn show_report_designer(&mut self, ui: &mut Ui, frame: Option<&eframe::Frame>) {
        let access = self.project_access();
        let writable = access.reports.edit;
        let peers = self
            .workspace
            .as_ref()
            .map_or(&[][..], |workspace| workspace.participants.as_slice());
        let reports = &self.session.plan().reports;
        let designer = &mut self.report_designer;
        if !reports.is_empty() && designer.report >= reports.len() {
            designer.select_report(0);
        }
        let mut export = false;
        let mut copy = false;
        let mut linked_task = None;
        #[cfg(target_os = "linux")]
        let mut print = false;
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled_ui(writable, |ui| menu::primary(ui, "New report…"))
                .inner
                .clicked()
            {
                designer.dialog = Some(new_dialog(reports, ReportTemplate::Overview));
            }
            if menu::command(ui, "Organizer…", writable).clicked() {
                designer.organizer = Some(organizer::Organizer::open(designer.report));
            }
            if reports.is_empty() {
                return;
            }
            let name = &reports[designer.report].name;
            let mut index = designer.report;
            menu::combo("saved-reports")
                .selected_text(name)
                .truncate()
                .width(178.0)
                .show_ui(ui, |ui| {
                    for (slot, report) in reports.iter().enumerate() {
                        ui.selectable_value(&mut index, slot, &report.name);
                    }
                });
            if index != designer.report {
                designer.select_report(index);
            }
            if access.can_read_schedule()
                && let Some(page) = reports[designer.report].pages.get(designer.page)
            {
                let plan = self.session.plan();
                let mut tasks = std::collections::BTreeSet::new();
                for block in &page.blocks {
                    if let ReportContent::ProjectTable { table } = &block.content {
                        tasks.extend(table.linked_tasks(plan, self.session.schedule()));
                    }
                }
                if !tasks.is_empty() {
                    menu::dropdown(ui, "Linked project tasks", 230.0, false, |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(240.0)
                            .show(ui, |ui| {
                                for id in tasks {
                                    if let Some(index) = plan.index(id)
                                        && menu::item(
                                            ui,
                                            &format!("#{id} · {}", plan.tasks[index].name),
                                        )
                                        .clicked()
                                    {
                                        linked_task = Some(id);
                                        ui.close();
                                    }
                                }
                            });
                    });
                }
            }
            menu::dropdown(ui, "Report options", 170.0, false, |ui| {
                if menu::item_with(ui, "Rename…", writable, None, false).clicked() {
                    designer.dialog = Some(Dialog::Name {
                        action: NameAction::Rename,
                        name: reports[designer.report].name.clone(),
                        focus: true,
                    });
                    ui.close();
                }
                if menu::item_with(ui, "Duplicate…", writable, None, false).clicked() {
                    let base = format!("{} copy", reports[designer.report].name);
                    designer.dialog = Some(Dialog::Name {
                        action: NameAction::Duplicate,
                        name: unique_name(reports, &base),
                        focus: true,
                    });
                    ui.close();
                }
                if menu::item_with(ui, "Delete report…", writable, None, false).clicked() {
                    designer.dialog = Some(Dialog::DeleteReport);
                    ui.close();
                }
                if menu::item_with(ui, "Page setup…", writable, None, false).clicked() {
                    designer.dialog = Some(Dialog::PageSetup(reports[designer.report].setup));
                    ui.close();
                }
                menu::divider(ui);
                if menu::item_with(
                    ui,
                    "Copy page as image",
                    access.can_export_plan(),
                    None,
                    false,
                )
                .clicked()
                {
                    copy = true;
                    ui.close();
                }
                #[cfg(target_os = "linux")]
                if menu::item_with(ui, "Print report…", access.can_export_plan(), None, false)
                    .clicked()
                {
                    print = true;
                    ui.close();
                }
            });
            if ui
                .add_enabled_ui(writable, |ui| menu::toggle(ui, "Preview", designer.preview))
                .inner
                .clicked()
            {
                designer.preview = !designer.preview;
                designer.cancel_gesture();
            }
            export = menu::command(ui, "Export PDF…", access.can_export_plan()).clicked();
        });
        ui.separator();
        if reports.is_empty() {
            template_gallery(ui, writable, |template| {
                designer.dialog = Some(new_dialog(reports, template))
            });
            return;
        }

        let index = designer.report;
        let active_page = designer.page;
        let mut report = reports[index].clone();
        designer.page = designer.page.min(report.pages.len() - 1);
        if page_tools(ui, designer, &mut report, writable)
            && writable
            && let Some(path) = file_dialog(frame)
                .set_title("Insert a report picture")
                .add_filter("PNG or JPEG picture", &["png", "jpg", "jpeg"])
                .pick_file()
        {
            match jacaplan_formats::reports::design::open_report_picture(&path) {
                Ok(picture) => {
                    designer.add_section(&mut report, "", ReportContent::Picture { picture }, 10, 8)
                }
                Err(error) => self.error = Some(format!("{error:#}")),
            }
        }
        ui.add_space(4.0);
        let data = jacaplan_formats::reports::design::ReportData::new(
            self.session.plan(),
            self.session.schedule(),
        );
        designer.peer_items = peers
            .iter()
            .filter_map(|peer| {
                use jacaplan_core::server_api::PresenceTarget;
                let PresenceTarget::Report {
                    index: report_index,
                    page: Some(page),
                    item: Some(item),
                } = peer.activity.target?
                else {
                    return None;
                };
                (report_index as usize == index).then(|| (page, item, peer.display_name.clone()))
            })
            .collect();
        let previous_preview = designer.preview;
        designer.preview |= !writable;
        designer.workspace(
            ui,
            &mut report,
            &data,
            self.session.plan(),
            self.workspace.is_some(),
        );
        designer.preview = previous_preview;
        if writable && report != reports[index] {
            self.command(Command::SaveReport {
                index: Some(index),
                report,
            });
        }
        if export {
            self.export_designed_report(index, frame);
        }
        if copy {
            self.copy_report_page(
                ui.ctx(),
                index,
                active_page.min(self.session.plan().reports[index].pages.len() - 1),
            );
        }
        #[cfg(target_os = "linux")]
        if print {
            self.print_designed_report(index);
        }
        if let Some(task) = linked_task {
            self.view = crate::ScheduleView::Gantt;
            self.select(task, true);
        }
    }

    fn export_designed_report(&mut self, index: usize, frame: Option<&eframe::Frame>) {
        let report = &self.session.plan().reports[index];
        let filename: String = report
            .name
            .chars()
            .map(|ch| {
                if ch.is_control() || "/\\:*?\"<>|".contains(ch) {
                    '_'
                } else {
                    ch
                }
            })
            .collect();
        let Some(path) = file_dialog(frame)
            .set_title("Export designed report")
            .add_filter("PDF document", &["pdf"])
            .set_file_name(format!("{filename}.pdf"))
            .save_file()
            .map(|path| with_extension(path, "pdf"))
        else {
            return;
        };
        match self.check_export(&path).and_then(|_| {
            save_designed_report_pdf(&path, self.session.plan(), self.session.schedule(), report)
        }) {
            Ok(()) => self.status = Some(format!("Exported {}", path.display())),
            Err(error) => self.error = Some(format!("{error:#}")),
        }
    }

    pub(super) fn show_report_designer_dialog(
        &mut self,
        ctx: &egui::Context,
        frame: Option<&eframe::Frame>,
    ) -> bool {
        if self.show_report_organizer(ctx, frame) {
            return true;
        }
        let Some(mut dialog) = self.report_designer.dialog.take() else {
            return false;
        };
        if self.report_designer.shared_dialog_conflict {
            let modal = egui::Modal::new(Id::new("report-designer-dialog")).show(ctx, |ui| {
                ui.set_width(390.0);
                ui.heading("Report changed");
                ui.label("A collaborator changed this report or section. Reopen the editor to work with the current version.");
                ui.horizontal(|ui| {
                    if let Some(draft) = dialog.draft_text()
                        && ui.button("Copy draft text").clicked()
                    {
                        ctx.copy_text(draft);
                    }
                    ui.button("Close").clicked()
                }).inner
            });
            if modal.inner || modal.should_close() {
                self.report_designer.shared_dialog_conflict = false;
            } else {
                self.report_designer.dialog = Some(dialog);
            }
            return true;
        }
        let index = self.report_designer.report;
        let page = self.report_designer.page;
        let reports = &self.session.plan().reports;
        let mut apply = false;
        let mut cancel = false;
        let mut chart_dates = None;
        let mut choose_fill_picture = false;
        let modal = egui::Modal::new(Id::new("report-designer-dialog")).show(ctx, |ui| {
            let rich_text = matches!(
                &dialog,
                Dialog::Section { body: Some(_), .. } | Dialog::DataLabel { .. }
            );
            ui.set_width(if matches!(&dialog, Dialog::ChartGallery { .. }) {
                (ctx.screen_rect().width() - 32.0).clamp(230.0, 590.0)
            } else if matches!(&dialog, Dialog::ChartFilters { .. }) {
                (ctx.screen_rect().width() - 32.0).clamp(220.0, 390.0)
            } else if rich_text {
                530.0
            } else {
                390.0
            });
            let (label, valid) = match &mut dialog {
                Dialog::Name {
                    action,
                    name,
                    focus,
                } => {
                    let (title, save, existing) = match action {
                        NameAction::New(template) => {
                            ui.heading("New report");
                            let previous = *template;
                            ui.label("Template");
                            menu::combo("report-template")
                                .accessible_name("Report template")
                                .selected_text(template.label())
                                .width(220.0)
                                .height(320.0)
                                .show_ui(ui, |ui| {
                                    for &category in ReportTemplate::CATEGORIES {
                                        ui.strong(category);
                                        for choice in templates_in(category) {
                                            ui.selectable_value(template, choice, choice.label());
                                        }
                                    }
                                });
                            if *template != previous
                                && *name == unique_name(reports, previous.label())
                            {
                                *name = unique_name(reports, template.label());
                            }
                            ui.weak(template.description());
                            ("", "Create report", None)
                        }
                        NameAction::Rename => ("Rename report", "Rename", Some(index)),
                        NameAction::Duplicate => ("Duplicate report", "Duplicate", None),
                    };
                    if !title.is_empty() {
                        ui.heading(title);
                    }
                    ui.label("Report name");
                    let edit =
                        ui.add(egui::TextEdit::singleline(name).desired_width(f32::INFINITY));
                    if std::mem::take(focus) {
                        edit.request_focus();
                    }
                    let duplicate = name_in_use(reports, name, existing);
                    if duplicate {
                        ui.colored_label(
                            Palette::ui(ui).critical_text,
                            "A report already uses this name.",
                        );
                    }
                    let valid = !duplicate && !name.trim().is_empty();
                    apply = valid
                        && edit.lost_focus()
                        && ui.input(|input| input.key_pressed(egui::Key::Enter));
                    (save, valid)
                }
                Dialog::Section { title, body, .. } => {
                    ui.heading("Edit section");
                    ui.label("Title");
                    ui.add(egui::TextEdit::singleline(title).desired_width(f32::INFINITY));
                    if let Some(body) = body {
                        body.show(ui);
                    }
                    ("Apply", true)
                }
                Dialog::DataLabel {
                    caption,
                    editor,
                    chart_text,
                    customized,
                    offset,
                    hidden,
                    ..
                } => {
                    ui.heading("Edit data label");
                    ui.label(caption.as_str());
                    editor.show(ui);
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(
                                *customized || editor.differs_from_plain(chart_text),
                                egui::Button::new("Restore chart text"),
                            )
                            .clicked()
                        {
                            editor.restore_plain(chart_text.clone());
                            *customized = false;
                        }
                        if ui
                            .add_enabled(offset.is_some(), egui::Button::new("Reset position"))
                            .clicked()
                        {
                            *offset = None;
                        }
                        ui.checkbox(hidden, "Hide this label");
                    });
                    ("Apply", true)
                }
                Dialog::TableCell { editor, .. } => {
                    ui.heading("Format table cell");
                    editor.show(ui);
                    ("Apply", true)
                }
                Dialog::ChartPoint { editor, .. } => {
                    ui.heading("Format data point");
                    choose_fill_picture = editor.show(ui);
                    ("Apply", true)
                }
                Dialog::ChartSeriesPaint { editor, .. } => {
                    ui.heading("Series fill and outline");
                    choose_fill_picture = editor.show(ui);
                    ("Apply", true)
                }
                Dialog::ChartFills { editor, .. } => {
                    ui.heading("Chart fills");
                    choose_fill_picture = editor.show(ui);
                    ("Apply", true)
                }
                Dialog::ChartFilters {
                    index: section,
                    editor,
                } => {
                    let report = &reports[index];
                    let block = &report.pages[page].blocks[*section];
                    editor.show(
                        ui,
                        block.content.chart_style().is_some_and(ReportChart::pie),
                        || {
                            ReportData::new(self.session.plan(), self.session.schedule())
                                .chart_filter_options(block, report.setup)
                        },
                    );
                    ("Apply", true)
                }
                Dialog::ChartGallery {
                    index: section,
                    editor,
                } => {
                    let report = &reports[index];
                    let block = &report.pages[page].blocks[*section];
                    let data = ReportData::new(self.session.plan(), self.session.schedule());
                    ("Apply", editor.show(ui, &data, block, report.setup))
                }
                Dialog::ChartDates {
                    chart,
                    from,
                    through,
                    ..
                } => {
                    ui.heading("Chart date range");
                    for (label, value) in [("From", &mut *from), ("Through", &mut *through)] {
                        ui.label(label);
                        ui.add(
                            egui::TextEdit::singleline(value).hint_text("Automatic · YYYY-MM-DD"),
                        );
                    }
                    chart_dates = checked_chart_dates(chart, from, through);
                    if chart_dates.is_none() {
                        ui.colored_label(
                            Palette::ui(ui).critical_text,
                            "Enter valid dates in order, or leave them blank.",
                        );
                    }
                    ("Apply", chart_dates.is_some())
                }
                Dialog::ValueAxis {
                    secondary,
                    percentage,
                    editor,
                    ..
                } => ("Apply", editor.show(ui, *secondary, *percentage)),
                Dialog::DateAxis { editor, .. } => ("Apply", editor.show(ui)),
                Dialog::Filter { source, draft, .. } => {
                    ui.heading("Filter rules");
                    filter_editor(ui, *source, draft, self.session.plan());
                    ("Apply", draft.valid(*source))
                }
                Dialog::PageSetup(setup) => {
                    ui.heading("Page setup");
                    draw_page_setup(ui, setup);
                    let valid = setup.valid();
                    if !valid {
                        ui.colored_label(
                            Palette::ui(ui).critical_text,
                            "The margins leave too little room for the report.",
                        );
                    }
                    ("Apply", valid)
                }
                Dialog::DeleteReport => {
                    ui.heading("Delete report?");
                    ui.label(&reports[index].name);
                    ("Delete report", true)
                }
                Dialog::DeletePage => {
                    ui.heading(format!("Delete page {}?", page + 1));
                    ui.label("This removes the sections on this page.");
                    ("Delete page", true)
                }
            };
            ui.horizontal(|ui| {
                apply |= ui
                    .add_enabled_ui(valid, |ui| menu::primary(ui, label))
                    .inner
                    .clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if cancel || modal.should_close() {
            return true;
        }
        if choose_fill_picture
            && let Some(path) = file_dialog(frame)
                .set_title("Choose a chart fill picture")
                .add_filter("PNG or JPEG picture", &["png", "jpg", "jpeg"])
                .pick_file()
        {
            match jacaplan_formats::reports::design::open_report_picture(&path) {
                Ok(picture) => match &mut dialog {
                    Dialog::ChartPoint { editor, .. } => editor.set_picture(picture),
                    Dialog::ChartFills { editor, .. } => editor.set_picture(picture),
                    Dialog::ChartSeriesPaint { editor, .. } => editor.set_picture(picture),
                    _ => {}
                },
                Err(error) => self.error = Some(format!("{error:#}")),
            }
        }
        if !apply {
            self.report_designer.dialog = Some(dialog);
            return true;
        }

        match dialog {
            Dialog::Name { action, name, .. } => {
                let name = name.trim().to_owned();
                let (target, report) = match action {
                    NameAction::New(template) => (None, template.create(name)),
                    NameAction::Rename | NameAction::Duplicate => {
                        let mut report = reports[index].clone();
                        report.name = name;
                        let target = matches!(action, NameAction::Rename).then_some(index);
                        (target, report)
                    }
                };
                let destination = target.unwrap_or(reports.len());
                if self.command(Command::SaveReport {
                    index: target,
                    report,
                }) && target.is_none()
                {
                    self.report_designer.select_report(destination);
                }
            }
            Dialog::Section {
                index: section,
                title,
                body,
            } => {
                let mut report = reports[index].clone();
                let block = &mut report.pages[page].blocks[section];
                block.title = title.trim().to_owned();
                if let ReportContent::Text { body: text } = &mut block.content
                    && let Some(editor) = body
                {
                    (*text, block.appearance.text_spans) = editor.finish();
                }
                self.command(Command::SaveReport {
                    index: Some(index),
                    report,
                });
            }
            Dialog::DataLabel {
                index: section,
                key,
                editor,
                chart_text,
                customized,
                offset,
                hidden,
                ..
            } => {
                let customized = customized || editor.differs_from_plain(&chart_text);
                let (text, spans) = editor.finish();
                let mut report = reports[index].clone();
                report.pages[page].blocks[section]
                    .appearance
                    .edit_data_label(key, |label| {
                        label.text = customized.then_some(text);
                        label.text_spans = spans;
                        label.offset = offset;
                        label.hidden = hidden;
                    });
                if report != reports[index] {
                    self.command(Command::SaveReport {
                        index: Some(index),
                        report,
                    });
                }
            }
            Dialog::TableCell {
                index: section,
                editor,
            } => {
                let mut report = reports[index].clone();
                editor.apply_to(&mut report.pages[page].blocks[section].appearance.table);
                if report != reports[index] {
                    self.command(Command::SaveReport {
                        index: Some(index),
                        report,
                    });
                }
            }
            Dialog::ChartPoint {
                index: section,
                editor,
            } => {
                let mut report = reports[index].clone();
                editor.apply_to(&mut report.pages[page].blocks[section].appearance);
                if report != reports[index] {
                    self.command(Command::SaveReport {
                        index: Some(index),
                        report,
                    });
                }
            }
            Dialog::ChartSeriesPaint {
                index: section,
                editor,
            } => {
                let mut report = reports[index].clone();
                editor.apply_to(&mut report.pages[page].blocks[section].appearance);
                if report != reports[index] {
                    self.command(Command::SaveReport {
                        index: Some(index),
                        report,
                    });
                }
            }
            Dialog::ChartFills {
                index: section,
                editor,
            } => {
                let mut report = reports[index].clone();
                report.pages[page].blocks[section].appearance.chart_fills = editor.fills;
                if report != reports[index] {
                    self.command(Command::SaveReport {
                        index: Some(index),
                        report,
                    });
                }
            }
            Dialog::ChartFilters {
                index: section,
                editor,
            } => {
                let mut report = reports[index].clone();
                let filter = &mut report.pages[page].blocks[section].appearance.chart_filter;
                if *filter != editor.draft {
                    *filter = editor.draft;
                    self.command(Command::SaveReport {
                        index: Some(index),
                        report,
                    });
                }
            }
            Dialog::ChartGallery {
                index: section,
                editor,
            } => {
                let mut report = reports[index].clone();
                editor.apply(&mut report.pages[page].blocks[section]);
                if report != reports[index] {
                    self.command(Command::SaveReport {
                        index: Some(index),
                        report,
                    });
                }
            }
            Dialog::ChartDates { index: section, .. } => {
                let mut report = reports[index].clone();
                if let Some(chart) = chart_dates {
                    report.pages[page].blocks[section].content = ReportContent::TimeChart { chart };
                    self.command(Command::SaveReport {
                        index: Some(index),
                        report,
                    });
                }
            }
            Dialog::ValueAxis {
                index: section,
                secondary,
                percentage,
                editor,
            } => {
                if let Ok(axis) = editor.value() {
                    let mut report = reports[index].clone();
                    report.pages[page].blocks[section]
                        .appearance
                        .chart
                        .set_axis_at(secondary, percentage, axis);
                    self.command(Command::SaveReport {
                        index: Some(index),
                        report,
                    });
                }
            }
            Dialog::DateAxis {
                index: section,
                editor,
            } => {
                if let Ok(axis) = editor.value() {
                    let mut report = reports[index].clone();
                    report.pages[page].blocks[section]
                        .appearance
                        .chart
                        .category_axis
                        .date_axis = axis;
                    self.command(Command::SaveReport {
                        index: Some(index),
                        report,
                    });
                }
            }
            Dialog::Filter {
                index: section,
                draft,
                ..
            } => {
                let mut report = reports[index].clone();
                match &mut report.pages[page].blocks[section].content {
                    ReportContent::Table { query, skip, .. } => {
                        query.filter = draft;
                        *skip = 0;
                    }
                    ReportContent::DataChart { query, .. } => query.filter = draft,
                    _ => unreachable!("Only data sections have filter rules"),
                }
                self.command(Command::SaveReport {
                    index: Some(index),
                    report,
                });
            }
            Dialog::PageSetup(setup) => {
                let mut report = reports[index].clone();
                report.setup = setup;
                self.command(Command::SaveReport {
                    index: Some(index),
                    report,
                });
            }
            Dialog::DeleteReport => {
                let next = index.min(reports.len().saturating_sub(2));
                if self.command(Command::RemoveReport(index)) {
                    self.report_designer.select_report(next);
                }
            }
            Dialog::DeletePage => {
                let mut report = reports[index].clone();
                report.pages.remove(page);
                let next = page.min(report.pages.len() - 1);
                if self.command(Command::SaveReport {
                    index: Some(index),
                    report,
                }) {
                    self.report_designer.select_page(next);
                }
            }
        }
        true
    }
}

fn name_in_use(reports: &[Report], name: &str, except: Option<usize>) -> bool {
    let normalized = name.trim().to_lowercase();
    reports
        .iter()
        .enumerate()
        .any(|(index, report)| Some(index) != except && report.name.to_lowercase() == normalized)
}

fn unique_name(reports: &[Report], base: &str) -> String {
    if !name_in_use(reports, base, None) {
        return base.to_owned();
    }
    (2..)
        .map(|n| format!("{base} {n}"))
        .find(|name| !name_in_use(reports, name, None))
        .unwrap()
}

fn new_dialog(reports: &[Report], template: ReportTemplate) -> Dialog {
    Dialog::Name {
        action: NameAction::New(template),
        name: unique_name(reports, template.label()),
        focus: true,
    }
}

fn template_gallery(ui: &mut Ui, writable: bool, mut select: impl FnMut(ReportTemplate)) {
    const CONTENT_WIDTH: f32 = 175.0;
    const CARD_GAP: f32 = 8.0;
    let palette = Palette::ui(ui);
    let card = egui::Frame::new()
        .fill(palette.panel)
        .stroke(Stroke::new(1.0_f32, palette.line))
        .corner_radius(7)
        .inner_margin(12);
    let card_width = CONTENT_WIDTH + card.total_margin().sum().x;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let wrap = |ui: &Ui, text: RichText| {
                egui::WidgetText::from(text).into_galley(
                    ui,
                    Some(egui::TextWrapMode::Wrap),
                    CONTENT_WIDTH,
                    egui::FontSelection::Default,
                )
            };
            ui.add_space(9.0);
            ui.heading("Report templates");
            ui.add_space(7.0);
            let columns =
                (((ui.available_width() + CARD_GAP) / (card_width + CARD_GAP)) as usize).max(1);
            for &category in ReportTemplate::CATEGORIES {
                ui.label(RichText::new(category).strong());
                let templates: Vec<_> = templates_in(category).collect();
                for row in templates.chunks(columns) {
                    let tiles: Vec<_> = row
                        .iter()
                        .map(|&template| {
                            let title = wrap(ui, RichText::new(template.label()).strong());
                            let description =
                                wrap(ui, RichText::new(template.description()).weak());
                            let text_height = title.size().y + description.size().y;
                            (template, title, description, text_height)
                        })
                        .collect();
                    let row_text_height = tiles
                        .iter()
                        .map(|(_, _, _, height)| *height)
                        .fold(0.0, f32::max);
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.x = CARD_GAP;
                        for (template, title, description, text_height) in tiles {
                            ui.allocate_ui_with_layout(
                                egui::vec2(card_width, 0.0),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    card.show(ui, |ui| {
                                        ui.set_width(CONTENT_WIDTH);
                                        canvas::thumbnail(ui, template);
                                        ui.label(title);
                                        ui.label(description);
                                        ui.add_space(row_text_height - text_height);
                                        if menu::tinted_command(ui, "Use template", writable)
                                            .clicked()
                                        {
                                            select(template);
                                        }
                                    });
                                },
                            );
                        }
                    });
                }
                ui.add_space(7.0);
            }
        });
}

fn templates_in(category: &str) -> impl Iterator<Item = ReportTemplate> + '_ {
    ReportTemplate::ALL
        .iter()
        .copied()
        .filter(move |template| template.category() == category)
}

fn page_tools(
    ui: &mut Ui,
    designer: &mut ReportDesigner,
    report: &mut Report,
    writable: bool,
) -> bool {
    let mut picture = false;
    ui.horizontal_wrapped(|ui| {
        let previous = if writable { "‹" } else { "Previous page" };
        let next = if writable { "›" } else { "Next page" };
        if menu::command(ui, previous, designer.page > 0)
            .on_hover_text("Previous page")
            .clicked()
        {
            designer.select_page(designer.page - 1);
        }
        ui.label(format!(
            "Page {} of {}",
            designer.page + 1,
            report.pages.len()
        ));
        if menu::command(ui, next, designer.page + 1 < report.pages.len())
            .on_hover_text("Next page")
            .clicked()
        {
            designer.select_page(designer.page + 1);
        }
        ui.separator();
        if !designer.preview {
            if menu::command(ui, "+ Page", writable).clicked() {
                report.pages.push(ReportPage::default());
                designer.select_page(report.pages.len() - 1);
            }
            if menu::command(ui, "Delete page…", writable && report.pages.len() > 1).clicked() {
                designer.dialog = Some(Dialog::DeletePage);
            }
            ui.add_enabled_ui(writable, |ui| {
                menu::dropdown(ui, "Add section", 202.0, false, |ui| {
                    for (title, content, width, height) in [
                        (
                            "Notes",
                            ReportContent::Text {
                                body: String::new(),
                            },
                            8,
                            5,
                        ),
                        (
                            "Project finish",
                            ReportContent::Metric {
                                metric: ReportMetric::Finish,
                                baseline: 0,
                            },
                            8,
                            3,
                        ),
                        ("Work by phase", ReportContent::work_chart(), 10, 8),
                        (
                            "Shape",
                            ReportContent::Shape {
                                shape: ReportShape::Rectangle,
                                filled: true,
                                stroke: 1,
                            },
                            6,
                            4,
                        ),
                        (
                            "Cash flow",
                            ReportContent::TimeChart {
                                chart: ReportTimeChart::new(ReportTimeData::CashFlow),
                            },
                            13,
                            8,
                        ),
                        (
                            ReportSource::Tasks.label(),
                            ReportContent::table(ReportSource::Tasks),
                            13,
                            9,
                        ),
                    ] {
                        if menu::item(ui, content.label()).clicked() {
                            designer.add_section(report, title, content, width, height);
                            ui.close();
                        }
                    }
                    let capacity = ReportTimeData::ResourceCapacity;
                    for &section in jacaplan_core::report::ScheduleRiskSection::ALL {
                        if menu::item(ui, section.label()).clicked() {
                            designer.add_section(
                                report,
                                section.label(),
                                ReportContent::ScheduleRisk { section },
                                20,
                                9,
                            );
                            ui.close();
                        }
                    }
                    let backlog_capacity = ProjectReportSource::BacklogCapacity;
                    if menu::item(ui, backlog_capacity.label()).clicked() {
                        designer.add_section(
                            report,
                            backlog_capacity.label(),
                            ReportContent::ProjectTable {
                                table: ProjectReportTable::new(backlog_capacity),
                            },
                            20,
                            9,
                        );
                        ui.close();
                    }
                    if menu::item(ui, capacity.label()).clicked() {
                        designer.add_section(
                            report,
                            capacity.label(),
                            ReportContent::TimeChart {
                                chart: ReportTimeChart::new(capacity),
                            },
                            20,
                            9,
                        );
                        ui.close();
                    }
                    if menu::item(ui, "Picture…").clicked() {
                        picture = true;
                        ui.close();
                    }
                })
            });
            ui.separator();
        }
        if menu::toggle(ui, "Actual size", designer.actual_size)
            .on_hover_text("Toggle between fit to view and 100%")
            .clicked()
        {
            designer.actual_size = !designer.actual_size;
            designer.cancel_gesture();
        }
    });
    picture
}

impl ReportDesigner {
    fn add_section(
        &mut self,
        report: &mut Report,
        title: &str,
        content: ReportContent,
        width: u8,
        height: u8,
    ) {
        let blocks = &report.pages[self.page].blocks;
        let position = (0..=REPORT_ROWS - height)
            .flat_map(|y| {
                (0..=REPORT_COLUMNS - width).map(move |x| ReportBounds::new(x, y, width, height))
            })
            .find(|bounds| blocks.iter().all(|block| !bounds.overlaps(block.bounds)));
        let bounds = position.unwrap_or_else(|| {
            report.pages.push(ReportPage::default());
            self.select_page(report.pages.len() - 1);
            ReportBounds::new(0, 0, width, height)
        });
        let blocks = &mut report.pages[self.page].blocks;
        self.select_section(blocks.len());
        blocks.push(ReportBlock {
            title: title.into(),
            bounds,
            accent: ReportAccent::Blue,
            content,
            appearance: Default::default(),
        });
    }

    fn inspector(&mut self, ui: &mut Ui, page: &mut ReportPage, plan: &Plan) {
        let palette = Palette::ui(ui);
        ui.heading("Sections");
        if page.blocks.is_empty() {
            ui.weak("Add a section to start this page.");
            return;
        }
        ui.vertical(|ui| {
            for (index, block) in page.blocks.iter().enumerate().rev() {
                let title = if block.title.is_empty() {
                    block.content.label()
                } else {
                    &block.title
                };
                let button =
                    egui::Button::selectable(self.selected == Some(index), title).truncate();
                if ui.add_sized([ui.available_width(), 0.0], button).clicked() {
                    self.select_section(index);
                }
            }
        });
        let Some(index) = self.selected.filter(|&index| index < page.blocks.len()) else {
            ui.weak("Select a section to edit it.");
            return;
        };
        let block = &mut page.blocks[index];
        ui.separator();
        ui.label(RichText::new(block.content.label()).strong());
        let text = matches!(block.content, ReportContent::Text { .. });
        if menu::command(
            ui,
            if text {
                "Edit title and text…"
            } else {
                "Edit title…"
            },
            true,
        )
        .clicked()
        {
            self.edit_section(index, block);
        }
        option_picker(
            ui,
            "Accent",
            &mut block.accent,
            ReportAccent::ALL,
            ReportAccent::label,
        );
        if let ReportContent::Table { fields, .. } = &block.content {
            tables::format(ui, plan, fields, &mut block.appearance.table);
        }
        let combination_axes = combo::show(ui, block, plan);
        if let Some(action) = combo::show_styles(ui, block, plan) {
            self.dialog = Some(match action {
                combo::StyleAction::Gallery => Dialog::ChartGallery {
                    index,
                    editor: chart_gallery::Editor::default(),
                },
                combo::StyleAction::Fills => Dialog::ChartFills {
                    index,
                    editor: chart_fill::AreaEditor::new(&block.appearance),
                },
                combo::StyleAction::Series { key, chart, color } => Dialog::ChartSeriesPaint {
                    index,
                    editor: combo::SeriesEditor::new(
                        key,
                        key.name(plan),
                        chart,
                        color,
                        &block.appearance,
                    ),
                },
            });
        }
        ui.push_id((self.page, index), |ui| section_fields(ui, block, plan));
        if block.content.chart_style().is_some() {
            let filter = &block.appearance.chart_filter;
            let label = if filter.is_empty() {
                "Chart filters…"
            } else {
                "Chart filters (active)…"
            };
            if menu::command(ui, label, true).clicked() {
                self.dialog = Some(Dialog::ChartFilters {
                    index,
                    editor: chart_filter::Editor::new(filter.clone()),
                });
            }
        }
        if let ReportContent::Table { source, query, .. }
        | ReportContent::DataChart { source, query, .. } = &block.content
        {
            let label = if query.filter.rules.is_empty() {
                "Filter rules…".into()
            } else {
                format!("Filter rules ({})…", query.filter.rules.len())
            };
            if menu::command(ui, &label, true).clicked() {
                self.dialog = Some(Dialog::Filter {
                    index,
                    source: *source,
                    draft: query.filter.clone(),
                });
            }
        }
        format_section(ui, block, plan);
        if let Some(style) = block.content.chart_style()
            && !style.circular()
        {
            let axes = if style == ReportChart::Combination {
                combination_axes
            } else {
                [Some(style.normalized()), None]
            };
            for (slot, mode) in axes.into_iter().enumerate() {
                let secondary = slot == 1;
                if let Some(percentage) = mode
                    && menu::command(
                        ui,
                        if secondary {
                            "Right value axis…"
                        } else {
                            "Value axis…"
                        },
                        true,
                    )
                    .clicked()
                {
                    self.dialog = Some(Dialog::ValueAxis {
                        index,
                        secondary,
                        percentage,
                        editor: axis::Editor::from(
                            block.appearance.chart.axis_at(secondary, percentage),
                        ),
                    });
                }
            }
        }
        if let ReportContent::TimeChart { chart } = &block.content
            && menu::command(ui, "Date range…", true).clicked()
        {
            self.dialog = Some(Dialog::ChartDates {
                index,
                chart: chart.clone(),
                from: chart.from.map_or_else(String::new, |date| date.to_string()),
                through: chart
                    .through
                    .map_or_else(String::new, |date| date.to_string()),
            });
        }
        let category_axis = block.appearance.chart.category_axis;
        if let Some(style) = block.content.chart_style()
            && !style.circular()
            && category_axis
                .axis_type
                .uses_dates(date_category_source(&block.content))
            && menu::command(ui, "Date axis bounds…", true).clicked()
        {
            self.dialog = Some(Dialog::DateAxis {
                index,
                editor: axis::DateEditor::new(category_axis.date_axis, !style.three_dimensional()),
            });
        }
        ui.separator();
        ui.weak("Layout grid");
        bounds_editor(ui, &mut block.bounds);
        ui.separator();
        let last = page.blocks.len() - 1;
        if menu::command(ui, "Bring to front", index < last).clicked() {
            let block = page.blocks.remove(index);
            page.blocks.push(block);
            self.selected = Some(last);
        }
        if menu::command(ui, "Send to back", index > 0).clicked() {
            let block = page.blocks.remove(index);
            page.blocks.insert(0, block);
            self.selected = Some(0);
        }
        if ui
            .button(RichText::new("Remove section").color(palette.critical_text))
            .clicked()
        {
            page.blocks.remove(index);
            self.reset_selection();
        }
    }

    fn edit_section(&mut self, index: usize, block: &ReportBlock) {
        let body = match &block.content {
            ReportContent::Text { body } => {
                Some(Box::new(text::Editor::new(body.clone(), &block.appearance)))
            }
            _ => None,
        };
        self.dialog = Some(Dialog::Section {
            index,
            title: block.title.clone(),
            body,
        });
    }

    fn edit_data_label(
        &mut self,
        index: usize,
        block: &ReportBlock,
        region: &ChartDataLabelRegion,
    ) {
        let saved = block.appearance.data_label_override(&region.key);
        self.dialog = Some(Dialog::DataLabel {
            index,
            key: region.key.clone(),
            caption: region.caption.clone(),
            editor: Box::new(text::Editor::label(
                region.text.clone(),
                saved.map_or_else(Vec::new, |entry| entry.text_spans.clone()),
                region.font_size,
                block
                    .appearance
                    .chart
                    .data_label_format
                    .color
                    .unwrap_or([30, 40, 60]),
            )),
            chart_text: region.chart_text.clone(),
            customized: saved.is_some_and(|entry| entry.text.is_some()),
            offset: saved.and_then(|entry| entry.offset),
            hidden: false,
        });
    }

    fn edit_table_cell(
        &mut self,
        index: usize,
        block: &ReportBlock,
        cell: &TableCellRegion,
        plan: &Plan,
    ) {
        self.dialog = Some(Dialog::TableCell {
            index,
            editor: tables::CellEditor::new(cell, plan, &block.appearance.table),
        });
    }

    fn edit_chart_point(&mut self, index: usize, block: &ReportBlock, point: &ChartPointRegion) {
        self.dialog = Some(Dialog::ChartPoint {
            index,
            editor: combo::PointEditor::new(point, &block.appearance),
        });
    }
}

fn option_picker<T: Copy + PartialEq>(
    ui: &mut Ui,
    name: &str,
    value: &mut T,
    values: &[T],
    label: impl Fn(T) -> &'static str,
) {
    ui.label(name);
    menu::combo(name)
        .accessible_name(name)
        .selected_text(label(*value))
        .width(164.0)
        .show_ui(ui, |ui| {
            for &item in values {
                ui.selectable_value(value, item, label(item));
            }
        });
}

fn section_fields(ui: &mut Ui, block: &mut ReportBlock, plan: &Plan) {
    let title = &mut block.title;
    match &mut block.content {
        ReportContent::Text { .. } | ReportContent::Picture { .. } => {}
        ReportContent::ScheduleRisk { section } => {
            use jacaplan_core::report::ScheduleRiskSection;
            let previous = section.label();
            option_picker(
                ui,
                "Risk report section",
                section,
                ScheduleRiskSection::ALL,
                ScheduleRiskSection::label,
            );
            update_default_title(title, previous, section.label());
        }
        ReportContent::ProjectTable { table } => {
            ui.checkbox(&mut table.open_only, "Open items only");
            let date = table.as_of.map(|date| date.to_string()).unwrap_or_default();
            let id = ui.make_persistent_id("project-table-as-of");
            let mut input = ui.data(|data| data.get_temp::<String>(id)).unwrap_or(date);
            let label = ui.label("As-of date");
            if ui
                .add(
                    egui::TextEdit::singleline(&mut input)
                        .id(id)
                        .hint_text("YYYY-MM-DD"),
                )
                .labelled_by(label.id)
                .changed()
            {
                ui.data_mut(|data| data.insert_temp(id, input.clone()));
                if input.trim().is_empty() {
                    table.as_of = None;
                } else if let Ok(date) = input.trim().parse::<chrono::NaiveDate>()
                    && (1..=9999).contains(&chrono::Datelike::year(&date))
                {
                    table.as_of = Some(date);
                }
            }
            if !input.trim().is_empty()
                && input.trim().parse::<chrono::NaiveDate>().ok() != table.as_of
            {
                ui.weak("Enter a valid as-of date as YYYY-MM-DD.");
            }
            ui.weak("Dated entries use the cutoff. Undated entries show their current values.");
            ui.collapsing("Project table columns", |ui| {
                for &column in table.source.columns() {
                    let mut shown = table.columns.contains(&column);
                    if ui
                        .add_enabled(
                            !shown || table.columns.len() > 1,
                            egui::Checkbox::new(&mut shown, column.label()),
                        )
                        .changed()
                    {
                        if shown {
                            table.columns.push(column);
                        } else {
                            table.columns.retain(|&item| item != column);
                        }
                    }
                }
                ui.horizontal(|ui| {
                    ui.label("Rows to skip");
                    ui.add(egui::DragValue::new(&mut table.skip));
                });
            });
        }
        ReportContent::Metric { metric, baseline } => {
            let previous = metric.label();
            option_picker(
                ui,
                "Measure",
                metric,
                ReportMetric::ALL,
                ReportMetric::label,
            );
            update_default_title(title, previous, metric.label());
            if matches!(
                metric,
                ReportMetric::ProcurementBaseline
                    | ReportMetric::ProcurementVariance
                    | ReportMetric::ProjectBudget
                    | ReportMetric::ProjectVariance
            ) {
                baseline_picker(ui, baseline, plan);
            }
        }
        ReportContent::Chart { series, style } => {
            let previous = series.label();
            option_picker(ui, "Data", series, ReportSeries::ALL, ReportSeries::label);
            update_default_title(title, previous, series.label());
            option_picker(
                ui,
                "Chart style",
                style,
                ReportChart::ALL,
                ReportChart::label,
            );
            if menu::command(ui, "Choose chart fields…", true).clicked() {
                update_default_title(title, series.label(), "Work by phase");
                let mut content = ReportContent::work_chart();
                if let ReportContent::DataChart {
                    style: chart_style, ..
                } = &mut content
                {
                    *chart_style = *style;
                }
                block.content = content;
            }
        }
        ReportContent::DataChart {
            source,
            category,
            fields,
            query,
            style,
            aggregation,
        } => {
            let scope = source.scope();
            report_source_picker(ui, source);
            if source.scope() != scope {
                *category = ReportField::Name;
                fields.retain(|field| source.supports(*field));
                if fields.is_empty() {
                    fields.push(ReportField::Work);
                }
                query.outline = ReportOutline::Detail;
                query.sort = None;
                query.group = None;
                query.filter = ReportFilter::default();
            }
            let available = available_fields(*source, plan);
            field_picker(ui, "Category labels", category, &available, plan);
            option_picker(
                ui,
                "Aggregation",
                aggregation,
                ReportAggregation::ALL,
                ReportAggregation::label,
            );
            option_picker(
                ui,
                "Chart style",
                style,
                ReportChart::ALL,
                ReportChart::label,
            );
            let mixed = *style == ReportChart::Combination;
            if !mixed {
                let unit = fields[0].unit();
                fields.retain(|field| field.unit() == unit);
            }
            let measures: Vec<_> = available
                .iter()
                .copied()
                .filter(|field| field.unit().is_some())
                .collect();
            let previous = fields[0];
            let mut primary = previous;
            let doughnut = *style == ReportChart::Doughnut;
            let measure_label = if doughnut {
                "Innermost ring"
            } else {
                "Primary measure"
            };
            field_picker(ui, measure_label, &mut primary, &measures, plan);
            if primary != previous {
                fields
                    .retain(|field| *field != primary && (mixed || field.unit() == primary.unit()));
                if fields.first() == Some(&previous) {
                    fields.remove(0);
                }
                fields.insert(0, primary);
            }
            ui.collapsing(
                if doughnut {
                    "Additional rings"
                } else {
                    "Additional measures"
                },
                |ui| {
                    if doughnut {
                        ui.weak("Rings are drawn from the center in the order you add them.");
                    }
                    for field in measures.into_iter().filter(|field| {
                        *field != primary && (mixed || field.unit() == primary.unit())
                    }) {
                        let index = fields.iter().position(|&current| current == field);
                        let mut visible = index.is_some();
                        if ui.checkbox(&mut visible, field.name(plan)).changed() {
                            if let Some(index) = index {
                                fields.remove(index);
                            } else {
                                fields.push(field);
                            }
                        }
                    }
                },
            );
            query_editor(ui, *source, query, &available, plan);
            if menu::command(ui, "Use a preset series…", true).clicked() {
                let series = ReportSeries::ProjectWork;
                update_default_title(title, "Work by phase", series.label());
                block.content = ReportContent::Chart {
                    series,
                    style: *style,
                };
            }
        }
        ReportContent::TimeChart { chart } => {
            let previous = chart.data;
            option_picker(
                ui,
                "Data",
                &mut chart.data,
                ReportTimeData::ALL,
                ReportTimeData::label,
            );
            update_default_title(title, previous.label(), chart.data.label());
            if chart.data != previous {
                chart.measures.clear();
                if !chart.data.supports_scope(&chart.scope) {
                    chart.scope = ReportTimeScope::Project;
                }
                if !chart.styles().contains(&chart.style) {
                    chart.style = ReportTimeChart::new(chart.data).style;
                }
            }
            option_picker(
                ui,
                "Period",
                &mut chart.period,
                ReportPeriod::ALL,
                ReportPeriod::label,
            );
            if chart.data == ReportTimeData::ResourceCapacity {
                capacity_scope_editor(ui, chart, plan);
            } else {
                let styles = chart.styles();
                option_picker(
                    ui,
                    "Chart style",
                    &mut chart.style,
                    styles,
                    ReportChart::label,
                );
                time_scope_editor(ui, chart, plan);
            }
            if chart.data == ReportTimeData::CashFlow && chart.scope == ReportTimeScope::Project {
                use jacaplan_core::report::ReportCostScope;
                option_picker(
                    ui,
                    "Costs",
                    &mut chart.costs,
                    ReportCostScope::ALL,
                    ReportCostScope::label,
                );
            }
            time_measure_editor(ui, chart);
            if chart.data != ReportTimeData::ResourceCapacity
                && (chart.data != ReportTimeData::CashFlow
                    || chart.measures().iter().any(|measure| {
                        matches!(
                            measure,
                            ReportTimeMeasure::BaselineCost
                                | ReportTimeMeasure::CumulativeBaselineCost
                        )
                    }))
            {
                baseline_picker(ui, &mut chart.baseline, plan);
            }
        }
        ReportContent::Shape {
            shape,
            filled,
            stroke,
        } => {
            option_picker(ui, "Shape", shape, ReportShape::ALL, ReportShape::label);
            if !matches!(shape, ReportShape::Line) {
                ui.checkbox(filled, "Filled");
            }
            ui.horizontal(|ui| {
                ui.label("Stroke width");
                ui.add(egui::DragValue::new(stroke).range(1..=8));
            });
        }
        ReportContent::Table {
            source,
            fields,
            skip,
            query,
        } => {
            let old_source = *source;
            report_source_picker(ui, source);
            if *source != old_source {
                update_default_title(title, old_source.label(), source.label());
                if source.scope() != old_source.scope() {
                    *fields = source.default_fields().to_vec();
                    query.outline = ReportOutline::Detail;
                    query.sort = None;
                    query.group = None;
                    query.filter = ReportFilter::default();
                }
                *skip = 0;
            }
            let mut available = available_fields(*source, plan);
            available.extend(
                fields
                    .iter()
                    .copied()
                    .filter(|field| field.pinned_baseline().is_some()),
            );
            query_editor(ui, *source, query, &available, plan);
            ui.label("Group by");
            menu::combo("report-table-group")
                .selected_text(query.group.map_or("None", |field| field.name(plan)))
                .truncate()
                .width(164.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut query.group, None, "None");
                    for &field in &available {
                        ui.selectable_value(&mut query.group, Some(field), field.name(plan));
                    }
                });
            table_columns(
                ui,
                fields,
                &available,
                plan,
                source.scope() == FieldScope::Task,
            );
            block
                .appearance
                .table
                .column_widths
                .retain(|width| fields.contains(&width.field));
            ui.horizontal(|ui| {
                ui.label("Rows to skip");
                ui.add(egui::DragValue::new(skip).speed(1));
            })
            .response
            .on_hover_text("Continue a long table on another page by skipping rows shown earlier");
        }
    }
}

fn filter_editor(ui: &mut Ui, source: ReportSource, draft: &mut ReportFilter, plan: &Plan) {
    option_picker(
        ui,
        "Match",
        &mut draft.mode,
        ReportMatch::ALL,
        ReportMatch::label,
    );
    let fields = available_fields(source, plan);
    let mut remove = None;
    egui::ScrollArea::vertical()
        .max_height(298.0)
        .show(ui, |ui| {
            for (index, rule) in draft.rules.iter_mut().enumerate() {
                ui.push_id(index, |ui| {
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| field_picker(ui, "Field", &mut rule.field, &fields, plan));
                        ui.vertical(|ui| {
                            option_picker(
                                ui,
                                "Comparison",
                                &mut rule.comparison,
                                ReportComparison::ALL,
                                ReportComparison::label,
                            )
                        });
                    });
                    ui.horizontal(|ui| {
                        if rule.comparison.needs_value() {
                            ui.add(
                                egui::TextEdit::singleline(&mut rule.value)
                                    .desired_width(230.0)
                                    .hint_text("Value"),
                            );
                        }
                        if ui.button("Remove rule").clicked() {
                            remove = Some(index);
                        }
                    });
                });
            }
        });
    if let Some(index) = remove {
        draft.rules.remove(index);
    }
    if menu::command(ui, "+ Rule", true).clicked() {
        draft.rules.push(ReportRule {
            field: ReportField::Name,
            comparison: ReportComparison::Contains,
            value: String::new(),
        });
    }
    ui.weak("Use YYYY-MM-DD for dates, hours for work, and numbers for costs and percentages.");
}

fn report_source_picker(ui: &mut Ui, source: &mut ReportSource) {
    ui.label("Data & filter");
    menu::combo("report-data")
        .selected_text(source.label())
        .truncate()
        .width(164.0)
        .show_ui(ui, |ui| {
            for scope in [FieldScope::Task, FieldScope::Resource] {
                ui.strong(scope.label());
                for &item in ReportSource::ALL
                    .iter()
                    .filter(|item| item.scope() == scope)
                {
                    ui.selectable_value(source, item, item.label());
                }
            }
        });
}

fn available_fields(source: ReportSource, plan: &Plan) -> Vec<ReportField> {
    source
        .fields()
        .iter()
        .copied()
        .chain(
            plan.custom_fields_for(source.scope())
                .map(|(id, _)| ReportField::Custom(id)),
        )
        .collect()
}

fn field_picker(
    ui: &mut Ui,
    label: &str,
    selected: &mut ReportField,
    fields: &[ReportField],
    plan: &Plan,
) {
    ui.label(label);
    menu::combo(label)
        .selected_text(selected.name(plan))
        .truncate()
        .width(164.0)
        .show_ui(ui, |ui| {
            for &field in fields {
                ui.selectable_value(selected, field, field.name(plan));
            }
        });
}

fn query_editor(
    ui: &mut Ui,
    source: ReportSource,
    query: &mut ReportQuery,
    fields: &[ReportField],
    plan: &Plan,
) {
    if source.scope() == FieldScope::Task {
        let label = |option| match option {
            ReportOutline::Detail => "Detail tasks",
            ReportOutline::All => "All outline levels",
            ReportOutline::ThroughLevel(_) => "Through outline level",
        };
        ui.label("Outline");
        let level = match query.outline {
            ReportOutline::ThroughLevel(level) => level,
            _ => 1,
        };
        menu::combo("report-outline")
            .selected_text(label(query.outline))
            .width(164.0)
            .show_ui(ui, |ui| {
                for option in [
                    ReportOutline::Detail,
                    ReportOutline::All,
                    ReportOutline::ThroughLevel(level),
                ] {
                    ui.selectable_value(&mut query.outline, option, label(option));
                }
            });
        if let ReportOutline::ThroughLevel(level) = &mut query.outline {
            ui.horizontal(|ui| {
                ui.label("Max level");
                ui.add(egui::DragValue::new(level).range(1..=(MAX_DEPTH + 1) as u8));
            });
        }
    }
    baseline_picker(ui, &mut query.baseline, plan);
    ui.label("Sort by");
    let mut sort_field = query.sort.map(|sort| sort.field);
    menu::combo("report-sort")
        .selected_text(sort_field.map_or("Plan order", |field| field.name(plan)))
        .truncate()
        .width(164.0)
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut sort_field, None, "Plan order");
            for &field in fields {
                ui.selectable_value(&mut sort_field, Some(field), field.name(plan));
            }
        });
    if sort_field != query.sort.map(|sort| sort.field) {
        query.sort = sort_field.map(|field| ReportOrder {
            field,
            descending: false,
        });
    }
    if let Some(sort) = &mut query.sort {
        ui.checkbox(&mut sort.descending, "Descending");
    }
}

fn baseline_picker(ui: &mut Ui, baseline: &mut u8, plan: &Plan) {
    ui.label("Baseline");
    menu::combo("report-baseline")
        .selected_text(baseline_name(*baseline))
        .width(164.0)
        .show_ui(ui, |ui| {
            for slot in 0..=MAX_BASELINE_SLOT {
                let name = baseline_name(slot);
                let label = if plan.baseline_at(slot).is_some() {
                    name
                } else {
                    format!("{name} (empty)")
                };
                ui.selectable_value(baseline, slot, label);
            }
        });
}

fn capacity_scope_editor(ui: &mut Ui, chart: &mut ReportTimeChart, plan: &Plan) {
    ui.label("Scope");
    let caption = match chart.scope {
        ReportTimeScope::Resource(id) => ReportSeriesKey::Resource(id).name(plan),
        _ => "All work resources",
    };
    menu::combo("capacity-chart-resources")
        .selected_text(caption)
        .truncate()
        .width(164.0)
        .height(260.0)
        .show_ui(ui, |ui| {
            ui.selectable_value(
                &mut chart.scope,
                ReportTimeScope::Project,
                "All work resources",
            );
            for resource in plan.resources.pool.values().filter(|resource| {
                resource.kind == jacaplan_core::ResourceKind::Work && !resource.budget
            }) {
                ui.selectable_value(
                    &mut chart.scope,
                    ReportTimeScope::Resource(resource.id),
                    format!("{} · #{}", resource.name, resource.id),
                );
            }
        });
}

fn time_scope_editor(ui: &mut Ui, chart: &mut ReportTimeChart, plan: &Plan) {
    let kind = match chart.scope {
        ReportTimeScope::Project => 0,
        ReportTimeScope::Task(_) => 1,
        ReportTimeScope::TopLevelTasks => 2,
        ReportTimeScope::CompareTasks(_) => 3,
        ReportTimeScope::Resource(_) => 4,
        ReportTimeScope::CompareResources(_) => 5,
    };
    let labels = [
        "Whole project",
        "One task or phase",
        "Top-level tasks",
        "Compare tasks",
        "One resource",
        "Compare resources",
    ];
    let mut next = kind;
    ui.label("Scope");
    menu::combo("time-scope-kind")
        .selected_text(labels[kind])
        .width(164.0)
        .show_ui(ui, |ui| {
            for (index, label) in labels.iter().enumerate() {
                if index < 4 || chart.data.supports_resources() {
                    let enabled = match index {
                        1 => !plan.tasks.is_empty(),
                        4 => !plan.resources.pool.is_empty(),
                        _ => true,
                    };
                    ui.add_enabled_ui(enabled, |ui| ui.selectable_value(&mut next, index, *label));
                }
            }
        });
    if next != kind {
        chart.scope = match next {
            1 => ReportTimeScope::Task(plan.tasks[0].id),
            2 => ReportTimeScope::TopLevelTasks,
            3 => ReportTimeScope::CompareTasks(Vec::new()),
            4 => ReportTimeScope::Resource(*plan.resources.pool.keys().next().unwrap()),
            5 => ReportTimeScope::CompareResources(Vec::new()),
            _ => ReportTimeScope::Project,
        };
    }
    match &mut chart.scope {
        ReportTimeScope::Task(id) => {
            let label = plan
                .index(*id)
                .map_or("Missing task", |index| plan.tasks[index].name.as_str());
            menu::combo("time-scope-task")
                .selected_text(label)
                .truncate()
                .width(164.0)
                .height(260.0)
                .show_ui(ui, |ui| {
                    for (outline, row) in plan.outline_numbers().into_iter().zip(&plan.tasks) {
                        ui.selectable_value(id, row.id, format!("{outline}  {}", row.name));
                    }
                });
        }
        ReportTimeScope::Resource(id) => {
            let label = plan
                .resources
                .pool
                .get(id)
                .map_or("Missing resource", |resource| resource.name.as_str());
            menu::combo("time-scope-resource")
                .selected_text(label)
                .truncate()
                .width(164.0)
                .height(260.0)
                .show_ui(ui, |ui| {
                    for (&key, resource) in &plan.resources.pool {
                        ui.selectable_value(id, key, &resource.name);
                    }
                });
        }
        ReportTimeScope::CompareTasks(ids) => {
            scope_selection(
                ui,
                "time-tasks",
                ids,
                plan.outline_numbers()
                    .into_iter()
                    .zip(&plan.tasks)
                    .map(|(outline, row)| (row.id, format!("{outline}  {}", row.name))),
            );
        }
        ReportTimeScope::CompareResources(ids) => {
            scope_selection(
                ui,
                "time-resources",
                ids,
                plan.resources
                    .pool
                    .iter()
                    .map(|(&id, resource)| (id, resource.name.clone())),
            );
        }
        _ => {}
    }
}

fn scope_selection<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: &'static str,
    selected: &mut Vec<T>,
    choices: impl Iterator<Item = (T, String)>,
) {
    menu::combo(id)
        .selected_text(format!("{} selected", selected.len()))
        .width(164.0)
        .height(260.0)
        .show_ui(ui, |ui| {
            if !selected.is_empty() && ui.button("Clear selection").clicked() {
                selected.clear();
            }
            for (value, label) in choices {
                let index = selected.iter().position(|item| *item == value);
                let mut enabled = index.is_some();
                if menu::check(ui, &mut enabled, &label).changed() {
                    if let Some(index) = index {
                        selected.remove(index);
                    } else {
                        selected.push(value);
                    }
                }
            }
        });
}

fn time_measure_editor(ui: &mut Ui, chart: &mut ReportTimeChart) {
    let first = chart.measures()[0];
    if chart.scope.compares() {
        let mut measure = first;
        option_picker(
            ui,
            "Measure",
            &mut measure,
            chart.data.available_measures(),
            ReportTimeMeasure::label,
        );
        if measure != first {
            chart.measures = vec![measure];
        }
        return;
    }
    ui.collapsing("Measures", |ui| {
        let mut selected = chart.measures().to_vec();
        let mut changed = false;
        for &measure in chart.data.available_measures() {
            let position = selected.iter().position(|value| *value == measure);
            let mut included = position.is_some();
            if ui
                .add_enabled_ui(position.is_none() || selected.len() > 1, |ui| {
                    ui.checkbox(&mut included, measure.label())
                })
                .inner
                .changed()
            {
                changed = true;
                if let Some(index) = position {
                    selected.remove(index);
                } else {
                    selected.push(measure);
                }
            }
        }
        if changed {
            chart.measures = selected;
        }
    });
}

fn checked_chart_dates(
    chart: &ReportTimeChart,
    from: &str,
    through: &str,
) -> Option<ReportTimeChart> {
    let chart = ReportTimeChart {
        from: axis::optional_date(from)?,
        through: axis::optional_date(through)?,
        ..chart.clone()
    };
    chart.valid().then_some(chart)
}

fn draw_page_setup(ui: &mut Ui, setup: &mut ReportPageSetup) {
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            option_picker(
                ui,
                "Paper",
                &mut setup.paper,
                ReportPaper::ALL,
                ReportPaper::label,
            )
        });
        ui.vertical(|ui| {
            option_picker(
                ui,
                "Orientation",
                &mut setup.orientation,
                ReportOrientation::ALL,
                ReportOrientation::label,
            )
        });
    });
    ui.label("Margins in points");
    egui::Grid::new("report-page-margins")
        .num_columns(2)
        .show(ui, |ui| {
            for (label, value) in [
                ("Top", &mut setup.margins.top),
                ("Right", &mut setup.margins.right),
                ("Bottom", &mut setup.margins.bottom),
                ("Left", &mut setup.margins.left),
            ] {
                ui.label(label);
                ui.add(egui::DragValue::new(value).range(0..=1191));
                ui.end_row();
            }
        });
    ui.checkbox(&mut setup.heading, "Report and project heading");
    ui.checkbox(&mut setup.page_numbers, "Page numbers");
    option_picker(
        ui,
        "Theme",
        &mut setup.theme,
        ReportTheme::ALL,
        ReportTheme::label,
    );
}

fn date_category_source(content: &ReportContent) -> bool {
    match content {
        ReportContent::TimeChart { .. } => true,
        ReportContent::DataChart { category, .. } => category.is_date(),
        _ => false,
    }
}

fn format_section(ui: &mut Ui, block: &mut ReportBlock, plan: &Plan) {
    let shape = matches!(block.content, ReportContent::Shape { .. });
    ui.collapsing("Formatting", |ui| {
        if !shape {
            option_picker(
                ui,
                "Frame",
                &mut block.appearance.frame,
                ReportFrame::ALL,
                ReportFrame::label,
            );
        }
        if block.content.chart_style().is_none() || block.appearance.chart_fills.area.is_inherited()
        {
            color_option(
                ui,
                "Custom fill",
                &mut block.appearance.fill,
                [255, 255, 255],
            );
        }
        color_option(
            ui,
            if shape {
                "Custom stroke"
            } else {
                "Custom title color"
            },
            &mut block.appearance.ink,
            [30, 40, 60],
        );
        if matches!(block.content, ReportContent::Text { .. }) {
            ui.horizontal(|ui| {
                ui.label("Text size");
                ui.add(egui::DragValue::new(&mut block.appearance.text_size).range(8..=24));
            });
            option_picker(
                ui,
                "Text alignment",
                &mut block.appearance.text_align,
                ReportTextAlign::ALL,
                ReportTextAlign::label,
            );
        }
        if matches!(block.content, ReportContent::Picture { .. }) {
            chart_fill::picture_format(ui, &mut block.appearance.picture);
        }
    });
    if let Some(style) = block.content.chart_style() {
        if style.three_dimensional() {
            ui.collapsing("3-D view", |ui| {
                let depth = &mut block.appearance.chart.depth;
                ui.horizontal(|ui| {
                    ui.label("Rotation");
                    ui.add(
                        egui::DragValue::new(&mut depth.rotation)
                            .range(ReportChartDepth::ROTATIONS)
                            .suffix("°"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("Elevation");
                    ui.add(
                        egui::DragValue::new(&mut depth.elevation)
                            .range(ReportChartDepth::ELEVATIONS)
                            .suffix("°"),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("Depth");
                    ui.add(
                        egui::DragValue::new(&mut depth.depth_percent)
                            .range(ReportChartDepth::DEPTHS)
                            .suffix("%"),
                    );
                });
                if style.has_depth_axis() {
                    ui.checkbox(&mut depth.reverse_series, "Reverse series depth");
                }
                if ui.button("Reset 3-D view").clicked() {
                    *depth = ReportChartDepth::default();
                }
            });
        }
        ui.collapsing("Chart elements", |ui| {
            let chart = &mut block.appearance.chart;
            ui.checkbox(&mut chart.legend, "Legend");
            ui.checkbox(&mut chart.axes, "Axis labels");
            ui.checkbox(&mut chart.gridlines, "Gridlines");
            ui.checkbox(&mut chart.data_labels, "Data labels");
            let has_hidden = block
                .appearance
                .data_label_overrides
                .iter()
                .any(|label| label.hidden);
            if chart.data_labels
                || block
                    .appearance
                    .series_styles
                    .iter()
                    .any(|style| style.format.data_labels == Some(true))
                || has_hidden
            {
                ui.collapsing("Label options", |ui| {
                    data_label_options(ui, style, &mut chart.data_label_format);
                    ui.weak("Drag a label to move it. Double-click to edit it. Select a label and press Delete to hide it.");
                    if has_hidden {
                        hidden_labels(ui, &mut block.appearance.data_label_overrides, plan);
                    }
                    if !block.appearance.data_label_overrides.is_empty()
                        && ui.button("Reset individual labels").clicked()
                    {
                        block.appearance.data_label_overrides.clear();
                    }
                });
            }
            if style.supports_data_table() {
                ui.checkbox(&mut chart.data_table, "Data table");
                if chart.data_table {
                    ui.indent("chart-data-table-format", |ui| {
                        let format = &mut chart.table_format;
                        ui.checkbox(&mut format.legend_keys, "Table legend keys");
                        ui.checkbox(&mut format.horizontal_borders, "Horizontal borders");
                        ui.checkbox(&mut format.vertical_borders, "Vertical borders");
                        ui.checkbox(&mut format.outline, "Table outline");
                    });
                }
            }
            if !style.circular() {
                ui.collapsing("Category axis", |ui| {
                    axis::category(
                        ui,
                        &mut block.appearance.chart.category_axis,
                        style.three_dimensional(),
                        date_category_source(&block.content),
                    );
                });
                ui.collapsing("Axis titles", |ui| {
                    ui.checkbox(
                        &mut block.appearance.chart.hide_axis_titles,
                        "Hide axis titles",
                    );
                    let titles = &mut block.appearance.axis_titles;
                    axis_title(ui, "Category axis", &mut titles.category);
                    axis_title(
                        ui,
                        if style == ReportChart::Combination {
                            "Left value axis"
                        } else {
                            "Value axis"
                        },
                        &mut titles.value,
                    );
                    if style == ReportChart::Combination {
                        axis_title(ui, "Right value axis", &mut titles.secondary_value);
                    }
                    if style.has_depth_axis() {
                        axis_title(ui, "Series depth axis", &mut titles.depth);
                    }
                });
            }
            ui.collapsing("Chart title", |ui| {
                let heading = &mut block.appearance.chart_heading;
                ui.checkbox(&mut heading.visible, "Show title");
                if heading.visible {
                    ui.horizontal(|ui| {
                        ui.label("Size");
                        ui.add(
                            egui::DragValue::new(&mut heading.size).range(ReportAxisTitle::SIZES),
                        );
                    });
                    if heading.position.is_none() {
                        option_picker(
                            ui,
                            "Alignment",
                            &mut heading.align,
                            ReportTextAlign::ALL,
                            ReportTextAlign::label,
                        );
                    }
                    title_position(ui, &mut heading.position);
                }
            });
        });
    }
}

fn hidden_labels(ui: &mut Ui, labels: &mut Vec<ReportDataLabelOverride>, plan: &Plan) {
    ui.collapsing("Hidden labels", |ui| {
        for (index, label) in labels
            .iter_mut()
            .enumerate()
            .filter(|(_, label)| label.hidden)
        {
            ui.push_id(index, |ui| {
                let series = label.key.series;
                let point = match &label.key.point {
                    ReportPointKey::Task(id) => ReportSeriesKey::Task(*id).name(plan).into(),
                    ReportPointKey::Resource(id) => {
                        ReportSeriesKey::Resource(*id).name(plan).into()
                    }
                    ReportPointKey::Group { label, .. } => label.clone(),
                    ReportPointKey::Period { from, through } if from == through => from.to_string(),
                    ReportPointKey::Period { from, through } => format!("{from} to {through}"),
                    ReportPointKey::Other => "Other".into(),
                    ReportPointKey::Summary(index) => {
                        let category = match series {
                            ReportSeriesKey::Summary(series) => series
                                .summary_categories()
                                .get(usize::from(*index))
                                .copied(),
                            _ => None,
                        };
                        category
                            .map_or_else(|| (usize::from(*index) + 1).to_string(), str::to_owned)
                    }
                };
                ui.label(format!("{} · {point}", series.name(plan)));
                if ui.button("Restore label").clicked() {
                    label.hidden = false;
                }
                ui.separator();
            });
        }
        labels.retain(|label| label.hidden || label.text.is_some() || label.offset.is_some());
    });
}

fn data_label_options(ui: &mut Ui, style: ReportChart, format: &mut ReportDataLabelFormat) {
    let current = format.position.for_style(style);
    let mut position = current;
    option_picker(
        ui,
        "Position",
        &mut position,
        ReportDataLabelPosition::choices(style),
        ReportDataLabelPosition::label,
    );
    if position != current {
        format.position = position;
    }
    let before = format.content_for(style);
    let mut content = before;
    ui.checkbox(&mut content.value, "Value");
    ui.checkbox(&mut content.category, "Category name");
    ui.checkbox(&mut content.series, "Series name");
    if style.circular() {
        ui.checkbox(&mut content.percentage, "Percentage");
    }
    if content != before {
        format.content = (content != ReportDataLabelContent::for_style(style)).then_some(content);
    }
    let components = [
        content.value,
        content.category,
        content.series,
        style.circular() && content.percentage,
    ];
    if components.into_iter().filter(|&selected| selected).count() > 1 {
        option_picker(
            ui,
            "Separator",
            &mut format.separator,
            ReportLabelSeparator::ALL,
            ReportLabelSeparator::label,
        );
    }
    ui.horizontal(|ui| {
        let label = ui.label("Text size");
        let mut size = format.font_size(style);
        if ui
            .add(
                egui::DragValue::new(&mut size)
                    .range(ReportDataLabelFormat::SIZES)
                    .suffix(" pt"),
            )
            .labelled_by(label.id)
            .changed()
        {
            format.size =
                (size != ReportDataLabelFormat::default().font_size(style)).then_some(size);
        }
    });
    color_option(ui, "Text color", &mut format.color, [30, 40, 60]);
    color_option(ui, "Background", &mut format.background, [255, 255, 255]);
    if !format.is_default() && ui.button("Reset label options").clicked() {
        *format = ReportDataLabelFormat::default();
    }
}

fn axis_title(ui: &mut Ui, name: &str, title: &mut ReportAxisTitle) {
    ui.push_id(name, |ui| {
        let label = ui.label(name);
        ui.add(egui::TextEdit::singleline(&mut title.text).hint_text("Title"))
            .labelled_by(label.id);
        if !title.text.trim().is_empty() {
            ui.horizontal(|ui| {
                ui.label("Size");
                ui.add(egui::DragValue::new(&mut title.size).range(ReportAxisTitle::SIZES));
                color_option(ui, "Color", &mut title.color, [30, 40, 60]);
            });
            option_picker(
                ui,
                "Orientation",
                &mut title.orientation,
                ReportTitleOrientation::ALL,
                ReportTitleOrientation::label,
            );
            title_position(ui, &mut title.position);
        }
    });
}

fn title_position(ui: &mut Ui, position: &mut Option<ReportTitlePosition>) {
    let mut free = position.is_some();
    if ui.checkbox(&mut free, "Free position").changed() {
        *position = free.then_some(ReportTitlePosition::CENTER);
    }
    if let Some(position) = position {
        let [mut x, mut y] = position.fractions().map(|fraction| fraction * 100.0);
        egui::Grid::new("title-position").show(ui, |ui| {
            for (label, offset) in [("Horizontal", &mut x), ("Vertical", &mut y)] {
                let label = ui.label(label);
                ui.add(
                    egui::DragValue::new(offset)
                        .range(0.0..=100.0)
                        .speed(0.25)
                        .max_decimals(1)
                        .suffix("%"),
                )
                .labelled_by(label.id);
                ui.end_row();
            }
        });
        *position = ReportTitlePosition::from_fractions(x / 100.0, y / 100.0);
    }
}

fn color_option(ui: &mut Ui, label: &str, color: &mut Option<[u8; 3]>, default: [u8; 3]) {
    let mut enabled = color.is_some();
    ui.horizontal(|ui| {
        if ui.checkbox(&mut enabled, label).changed() {
            *color = enabled.then_some(default);
        }
        if let Some(color) = color {
            ui.color_edit_button_srgb(color);
        }
    });
}

fn table_columns(
    ui: &mut Ui,
    fields: &mut Vec<ReportField>,
    available: &[ReportField],
    plan: &Plan,
    task_dates: bool,
) {
    ui.collapsing("Choose columns", |ui| {
        for field in available
            .iter()
            .copied()
            .chain(
                fields
                    .iter()
                    .filter(|field| !available.contains(field))
                    .copied()
                    .collect::<Vec<_>>(),
            )
            .filter(|field| field.pinned_baseline().is_none())
        {
            table_column_checkbox(ui, fields, field, field.name(plan));
        }
    });
    if task_dates {
        ui.collapsing("Baseline date columns", |ui| {
            for slot in 0..=MAX_BASELINE_SLOT {
                for field in [
                    ReportField::BaselineStartAt(slot),
                    ReportField::BaselineFinishAt(slot),
                ] {
                    let label = field.name(plan);
                    if plan.baseline_at(slot).is_some() {
                        table_column_checkbox(ui, fields, field, label);
                    } else {
                        table_column_checkbox(ui, fields, field, &format!("{label} (empty)"));
                    }
                }
            }
        });
    }
    ui.collapsing("Column order", |ui| {
        let mut swap = None;
        for (index, field) in fields.iter().enumerate() {
            ui.horizontal(|ui| {
                if menu::command(ui, "↑", index > 0)
                    .on_hover_text("Move column left")
                    .clicked()
                {
                    swap = Some((index, index - 1));
                }
                if menu::command(ui, "↓", index + 1 < fields.len())
                    .on_hover_text("Move column right")
                    .clicked()
                {
                    swap = Some((index, index + 1));
                }
                ui.add(egui::Label::new(field.name(plan)).truncate());
            });
        }
        if let Some((first, second)) = swap {
            fields.swap(first, second);
        }
    });
}

fn table_column_checkbox(
    ui: &mut Ui,
    fields: &mut Vec<ReportField>,
    field: ReportField,
    label: &str,
) {
    let index = fields.iter().position(|&current| current == field);
    let mut visible = index.is_some();
    if ui
        .add_enabled_ui(!visible || fields.len() > 1, |ui| {
            ui.checkbox(&mut visible, label)
        })
        .inner
        .changed()
    {
        if let Some(index) = index {
            fields.remove(index);
        } else {
            fields.push(field);
        }
    }
}

fn update_default_title(title: &mut String, previous: &str, next: &str) {
    if previous != next && title == previous {
        *title = next.to_owned();
    }
}

fn bounds_editor(ui: &mut Ui, bounds: &mut ReportBounds) {
    egui::Grid::new("report-bounds")
        .num_columns(2)
        .show(ui, |ui| {
            let mut field = |label, value: &mut u8, min, max| {
                ui.label(label);
                ui.add(egui::DragValue::new(value).range(min..=max));
                ui.end_row();
            };
            field("Left", &mut bounds.x, 0, REPORT_COLUMNS - bounds.width);
            field("Top", &mut bounds.y, 0, REPORT_ROWS - bounds.height);
            field(
                "Width",
                &mut bounds.width,
                MIN_BLOCK_WIDTH,
                REPORT_COLUMNS - bounds.x,
            );
            field(
                "Height",
                &mut bounds.height,
                MIN_BLOCK_HEIGHT,
                REPORT_ROWS - bounds.y,
            );
        });
}

#[cfg(test)]
mod shared_dialog_tests {
    use super::*;

    #[test]
    fn shared_section_text_conflict_keeps_the_draft_detached_from_the_report() {
        let mut before = Plan::new("Shared", Default::default());
        let mut report = ReportTemplate::Overview.create("Review".into());
        let block = &mut report.pages[0].blocks[0];
        block.content = ReportContent::Text {
            body: "Original".into(),
        };
        let body = text::Editor::new("My draft".into(), &block.appearance);
        before.reports.push(report);
        let mut designer = ReportDesigner {
            dialog: Some(Dialog::Section {
                index: 0,
                title: "Draft title".into(),
                body: Some(Box::new(body)),
            }),
            ..ReportDesigner::default()
        };
        let mut after = before.clone();
        after.reports[0].pages[0].blocks[0].content = ReportContent::Text {
            body: "Shared text".into(),
        };
        designer.refresh_shared(&before, &after);
        assert!(designer.shared_dialog_conflict);
        assert!(designer.presence_target(&after).is_none());
        assert_eq!(
            designer
                .dialog
                .as_ref()
                .and_then(Dialog::draft_text)
                .as_deref(),
            Some("Draft title\nMy draft"),
        );
    }
}
