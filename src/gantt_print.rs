use crate::{App, file_dialog, locale, menu, with_extension};
use chrono::NaiveDate;
use eframe::egui::{
    self, Align2, Color32, Context, FontId, Modal, Pos2, Rect, Sense, Stroke, Ui, Vec2,
};
use jacaplan_core::{
    NetworkPaper,
    report::{ReportOrientation, ReportPageSetup, ReportPaper},
};
use jacaplan_formats::reports::{
    GanttPrintColumn, GanttPrintDocument, GanttPrintOptions, GanttPrintRow, PrintMark,
    gantt_print_document,
};

pub(super) struct Draft {
    revision: u64,
    columns: Vec<GanttPrintColumn>,
    rows: Vec<GanttPrintRow>,
    from: String,
    through: String,
    paper: NetworkPaper,
    fit_wide: u8,
    heading: bool,
    footer: bool,
    legend: bool,
    range: String,
    page: usize,
    preview: Option<GanttPrintDocument>,
    error: Option<String>,
}

impl Draft {
    pub(super) fn new(
        revision: u64,
        columns: Vec<GanttPrintColumn>,
        rows: Vec<GanttPrintRow>,
        from: NaiveDate,
        through: NaiveDate,
    ) -> Self {
        Self {
            revision,
            columns,
            rows,
            from: locale::get().input_date(from),
            through: locale::get().input_date(through),
            paper: NetworkPaper::A4Landscape,
            fit_wide: 1,
            heading: true,
            footer: true,
            legend: true,
            range: String::new(),
            page: 0,
            preview: None,
            error: None,
        }
    }

    fn setup(&self) -> ReportPageSetup {
        let (paper, orientation) = match self.paper {
            NetworkPaper::A4Landscape => (ReportPaper::A4, ReportOrientation::Landscape),
            NetworkPaper::A4Portrait => (ReportPaper::A4, ReportOrientation::Portrait),
            NetworkPaper::LetterLandscape => (ReportPaper::Letter, ReportOrientation::Landscape),
            NetworkPaper::LetterPortrait => (ReportPaper::Letter, ReportOrientation::Portrait),
        };
        ReportPageSetup {
            paper,
            orientation,
            heading: self.heading,
            page_numbers: self.footer,
            ..Default::default()
        }
    }

    fn options(&self, app: &App) -> Result<GanttPrintOptions, String> {
        let date = |text| {
            locale::DateInput::project(app.session.plan())
                .date(text)
                .ok_or_else(|| "Enter valid print dates.".to_owned())
        };
        let number = |text: &str| {
            text.trim()
                .parse::<usize>()
                .map_err(|_| "Enter a page number or range such as 2–4.".to_owned())
        };
        let pages = if self.range.trim().is_empty() {
            None
        } else if let Some((first, last)) = self.range.split_once(['-', '–']) {
            Some((number(first)?, number(last)?))
        } else {
            let page = number(&self.range)?;
            Some((page, page))
        };
        Ok(GanttPrintOptions {
            from: date(&self.from)?,
            through: date(&self.through)?,
            setup: self.setup(),
            fit_wide: self.fit_wide,
            pages,
            legend: self.legend,
            baselines: app.displayed_baselines().map(|(slot, _)| slot).collect(),
            interim: app.displayed_interim().map(|(slot, _)| slot),
        })
    }

    fn render(&mut self, app: &App) {
        self.preview = None;
        self.page = 0;
        self.error = None;
        match self.options(app).and_then(|options| {
            gantt_print_document(
                app.session.plan(),
                app.session.schedule(),
                &self.columns,
                &self.rows,
                &options,
            )
            .map_err(|error| error.to_string())
        }) {
            Ok(document) => self.preview = Some(document),
            Err(error) => self.error = Some(error),
        }
    }
}

impl App {
    pub(super) fn show_gantt_print(&mut self, ctx: &Context, frame: Option<&eframe::Frame>) {
        #[cfg(target_os = "macos")]
        if let Some(dialog) = &mut self.gantt_system_print {
            use crate::system_print::macos::PrintOutcome;
            match dialog.show(ctx) {
                PrintOutcome::Pending => {}
                PrintOutcome::Cancelled => self.gantt_system_print = None,
                PrintOutcome::Submitted => {
                    self.gantt_system_print = None;
                    self.status = Some("Gantt sent to the print service".into());
                }
            }
            return;
        }
        let Some(mut draft) = self.gantt_print.take() else {
            return;
        };
        if draft.revision != self.session.revision() || !self.project_access().can_read_schedule() {
            self.status = Some("The schedule changed. Open the Gantt print preview again.".into());
            return;
        }
        let response = Modal::new(egui::Id::new("gantt-print-setup")).show(ctx, |ui| {
            ui.set_width(590.0_f32.min((ctx.screen_rect().width() - 32.0).max(200.0)));
            ui.heading("Print Gantt view");
            let mut changed = false;
            ui.horizontal_wrapped(|ui| {
                let previous = draft.paper;
                menu::combo("gantt-print-paper")
                    .selected_text(draft.paper.label())
                    .show_ui(ui, |ui| {
                        for paper in NetworkPaper::ALL {
                            ui.selectable_value(&mut draft.paper, paper, paper.label());
                        }
                    });
                changed |= draft.paper != previous;
                ui.label("Pages across");
                changed |= ui
                    .add(egui::DragValue::new(&mut draft.fit_wide).range(1..=8))
                    .changed();
                ui.label("Page range");
                changed |= ui
                    .add(
                        egui::TextEdit::singleline(&mut draft.range)
                            .hint_text("All pages")
                            .desired_width(82.0),
                    )
                    .changed();
            });
            ui.horizontal_wrapped(|ui| {
                for (label, text) in [("From", &mut draft.from), ("Through", &mut draft.through)] {
                    ui.label(label);
                    changed |= ui
                        .add(egui::TextEdit::singleline(text).desired_width(90.0))
                        .changed();
                }
                changed |= ui.checkbox(&mut draft.heading, "Header").changed();
                changed |= ui.checkbox(&mut draft.footer, "Footer").changed();
                changed |= ui.checkbox(&mut draft.legend, "Legend").changed();
            });
            if changed || draft.preview.is_none() && draft.error.is_none() {
                draft.render(self);
            }
            if let Some(document) = &draft.preview {
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(draft.page > 0, egui::Button::new("Previous page"))
                        .clicked()
                    {
                        draft.page -= 1;
                    }
                    let page = &document.pages[draft.page];
                    ui.label(format!("Page {} of {}", page.number, document.total_pages));
                    if ui
                        .add_enabled(
                            draft.page + 1 < document.pages.len(),
                            egui::Button::new("Next page"),
                        )
                        .clicked()
                    {
                        draft.page += 1;
                    }
                });
                paint_page(ui, document, draft.page);
            }
            if let Some(error) = &draft.error {
                ui.label(error);
            }
            ui.horizontal(|ui| {
                let ready = draft.preview.is_some();
                let export = ui
                    .add_enabled(ready, egui::Button::new("Export Gantt PDF…"))
                    .clicked();
                let print = ui
                    .add_enabled(ready, egui::Button::new("Print Gantt…"))
                    .clicked();
                (export, print, ui.button("Close").clicked())
            })
            .inner
        });
        let (export, print, close) = response.inner;
        if close || response.should_close() {
            return;
        }
        if export
            && let Some(document) = &draft.preview
            && let Some(path) = file_dialog(frame)
                .add_filter("PDF", &["pdf"])
                .set_file_name("Gantt view.pdf")
                .save_file()
                .map(|path| with_extension(path, "pdf"))
        {
            match self
                .check_export(&path)
                .and_then(|_| document.save(&path, &self.session.plan().name))
            {
                Ok(()) => self.status = Some(format!("Exported {}", path.display())),
                Err(error) => draft.error = Some(format!("{error:#}")),
            }
        }
        if print && let Some(document) = &draft.preview {
            let name = format!("{} · Gantt", self.session.plan().name);
            let pdf = document.pdf(&name);
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            match crate::system_print::print_pdf(&pdf, &name, draft.setup()) {
                Ok(true) => self.status = Some("Gantt sent to the print service".into()),
                Ok(false) => {}
                Err(error) => draft.error = Some(format!("{error:#}")),
            }
            #[cfg(target_os = "macos")]
            match crate::system_print::macos::PrintDialog::open(
                jacaplan_formats::reports::NetworkPrintDocument {
                    bytes: pdf,
                    pages: document.pages.len(),
                },
                name,
                draft.paper,
            ) {
                Ok(mut dialog) => {
                    dialog.heading = "Print Gantt";
                    self.gantt_system_print = Some(dialog);
                }
                Err(error) => draft.error = Some(format!("{error:#}")),
            }
        }
        self.gantt_print = Some(draft);
    }
}

fn paint_page(ui: &mut Ui, document: &GanttPrintDocument, page: usize) {
    let [width, height] = document.size;
    let zoom =
        (ui.available_width() / width).min((ui.ctx().screen_rect().height() * 0.57) / height);
    let (paper, _) = ui.allocate_exact_size(Vec2::new(width, height) * zoom, Sense::hover());
    let painter = ui.painter_at(paper);
    painter.rect_filled(paper, 0.0, Color32::WHITE);
    let point = |[x, y]: [f32; 2]| paper.min + Vec2::new(x, y) * zoom;
    let color = |(r, g, b): (f32, f32, f32)| {
        Color32::from_rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8)
    };
    for mark in &document.pages[page].marks {
        match mark {
            PrintMark::Text {
                at,
                width,
                size,
                text,
                color: fill,
            } => {
                let start = point(*at);
                let clip = Rect::from_min_size(start, Vec2::new(*width, size * 1.4) * zoom);
                if !crate::gantt_text::paint_shaped(
                    &painter,
                    clip,
                    clip.left_center(),
                    size * zoom,
                    text,
                    color(*fill),
                ) {
                    painter.with_clip_rect(clip).text(
                        start,
                        Align2::LEFT_TOP,
                        text,
                        FontId::proportional(size * zoom),
                        color(*fill),
                    );
                }
            }
            PrintMark::Line {
                from,
                to,
                color: stroke,
            } => {
                painter.line_segment(
                    [point(*from), point(*to)],
                    Stroke::new(0.75 * zoom, color(*stroke)),
                );
            }
            PrintMark::Rect {
                at,
                size: [w, h],
                color: fill,
            } => {
                painter.rect_filled(
                    Rect::from_min_size(point(*at), Vec2::new(*w, *h) * zoom),
                    0.0,
                    color(*fill),
                );
            }
            PrintMark::Diamond {
                at,
                radius,
                color: fill,
            } => {
                let Pos2 { x, y } = point(*at);
                let r = radius * zoom;
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        egui::pos2(x, y - r),
                        egui::pos2(x + r, y),
                        egui::pos2(x, y + r),
                        egui::pos2(x - r, y),
                    ],
                    color(*fill),
                    Stroke::NONE,
                ));
            }
        }
    }
}
