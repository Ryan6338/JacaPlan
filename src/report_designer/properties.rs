use super::{Dialog, ReportDesigner, bounds_editor, combo, section_controls, tables, text};
use crate::{menu, popup::REPORT_PROPERTIES};
use eframe::egui::{self, Ui};
use jacaplan_core::{
    Plan,
    report::{
        Report, ReportBlock, ReportChartTitleKind, ReportContent, ReportDataLabelKey, ReportPicture,
    },
};
use jacaplan_formats::reports::design::ChartDataLabelRegion;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Tab {
    Content,
    Appearance,
    Layout,
    Detail,
}

pub(super) enum Detail {
    Axis(ReportChartTitleKind),
    Cell(tables::CellEditor),
    Point(combo::PointEditor),
    Label {
        key: ReportDataLabelKey,
        caption: String,
        editor: Box<text::Editor>,
        chart_text: String,
    },
}

impl Detail {
    pub(super) fn label(block: &ReportBlock, region: &ChartDataLabelRegion) -> Self {
        let saved = block.appearance.data_label_override(&region.key);
        Self::Label {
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
        }
    }

    fn title(&self) -> &'static str {
        match self {
            Self::Axis(_) => "Axis title",
            Self::Cell(_) => "Table cell",
            Self::Point(_) => "Data point",
            Self::Label { .. } => "Data label",
        }
    }

    fn show(&mut self, ui: &mut Ui, block: &mut ReportBlock) -> bool {
        match self {
            Self::Axis(kind) => {
                let titles = &mut block.appearance.axis_titles;
                let (name, title) = match kind {
                    ReportChartTitleKind::CategoryAxis => ("Category axis", &mut titles.category),
                    ReportChartTitleKind::ValueAxis => ("Value axis", &mut titles.value),
                    ReportChartTitleKind::SecondaryValueAxis => {
                        ("Right value axis", &mut titles.secondary_value)
                    }
                    ReportChartTitleKind::DepthAxis => ("Series depth axis", &mut titles.depth),
                    ReportChartTitleKind::Heading => {
                        unreachable!("Chart headings use the section title")
                    }
                };
                super::axis_title(ui, name, title);
            }
            Self::Cell(editor) => editor.show(ui, &mut block.appearance.table),
            Self::Point(editor) => return editor.show(ui, &mut block.appearance),
            Self::Label {
                key,
                caption,
                editor,
                chart_text,
            } => {
                ui.label(caption.as_str());
                editor.show(ui);
                block.appearance.edit_data_label(key.clone(), |label| {
                    let mut customized =
                        label.text.is_some() || editor.differs_from_plain(chart_text);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .add_enabled(customized, egui::Button::new("Restore chart text"))
                            .clicked()
                        {
                            editor.restore_plain(chart_text.clone());
                            customized = false;
                        }
                        if ui
                            .add_enabled(
                                label.offset.is_some(),
                                egui::Button::new("Reset position"),
                            )
                            .clicked()
                        {
                            label.offset = None;
                        }
                        ui.checkbox(&mut label.hidden, "Hide this label");
                    });
                    label.text = customized.then(|| editor.plain_text().to_owned());
                    label.text_spans = editor.spans().to_vec();
                });
            }
        }
        false
    }
}

pub(super) struct Editor {
    pub(super) block: ReportBlock,
    pub(super) child: Option<Dialog>,
    pub(super) layer: usize,
    pub(super) window: menu::Editor,
    focus_window: bool,
    tab: Tab,
    body: Option<text::Editor>,
    detail: Option<Detail>,
}

impl ReportDesigner {
    pub(crate) fn properties_open(&self) -> bool {
        matches!(self.dialog, Some(Dialog::Properties { .. }))
    }

    pub(super) fn properties(
        &mut self,
        index: usize,
        block: &ReportBlock,
        tab: Tab,
        detail: Option<Detail>,
    ) {
        let body = match &block.content {
            ReportContent::Text { body } => {
                Some(text::Editor::new(body.clone(), &block.appearance))
            }
            _ => None,
        };
        self.dialog = Some(Dialog::Properties {
            index,
            editor: Box::new(Editor {
                block: block.clone(),
                layer: index,
                window: menu::Editor::default(),
                focus_window: true,
                tab,
                body,
                detail,
                child: None,
            }),
        });
    }
}

impl Editor {
    pub(super) fn dirty(&self, original: &ReportBlock, index: usize) -> bool {
        self.layer != index
            || self.block != *original
            || matches!((&self.body, &original.content),
                (Some(editor), ReportContent::Text { body })
                    if editor.plain_text() != body || editor.spans() != original.appearance.text_spans)
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        index: usize,
        plan: &Plan,
        report: &Report,
        page: usize,
    ) -> bool {
        let native = ui.ctx().viewport_id() == REPORT_PROPERTIES.id();
        if native && std::mem::take(&mut self.focus_window) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        ui.heading(format!("{} properties", self.block.content.label()));
        let previous_tab = self.tab;
        ui.horizontal_wrapped(|ui| {
            if let Some(detail) = &self.detail {
                ui.selectable_value(&mut self.tab, Tab::Detail, detail.title());
            }
            ui.selectable_value(&mut self.tab, Tab::Content, "Content");
            ui.selectable_value(&mut self.tab, Tab::Appearance, "Appearance");
            ui.selectable_value(&mut self.tab, Tab::Layout, "Layout");
        });
        // Reset individual labels on the Appearance tab also clears this editor.
        if previous_tab != Tab::Detail
            && self.tab == Tab::Detail
            && let Some(Detail::Label {
                key,
                editor,
                chart_text,
                ..
            }) = &mut self.detail
            && self
                .block
                .appearance
                .data_label_override(key)
                .is_none_or(|label| label.text.is_none())
        {
            editor.restore_plain(chart_text.clone());
        }
        ui.separator();
        let height = if native {
            ui.available_height()
        } else {
            (ui.ctx().screen_rect().height() - 170.0).clamp(100.0, 420.0)
        };
        let mut choose_picture = false;
        ui.push_id((index, self.tab), |ui| {
            egui::ScrollArea::vertical()
                .max_height(height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    match self.tab {
                        Tab::Content => {
                            let title = ui.label("Title");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.block.title)
                                    .desired_width(f32::INFINITY),
                            )
                            .labelled_by(title.id);
                            if let Some(body) = &mut self.body {
                                body.show_body(ui, &self.block.appearance);
                            }
                        }
                        Tab::Appearance => {}
                        Tab::Layout => {
                            ui.weak("Size and position in grid cells");
                            bounds_editor(ui, &mut self.block.bounds);
                            let blocks = &report.pages[page].blocks;
                            if blocks.len() > 1 {
                                let last = blocks.len() - 1;
                                self.layer = self.layer.min(last);
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(format!(
                                        "Layer {} of {}",
                                        self.layer + 1,
                                        blocks.len()
                                    ));
                                    if ui
                                        .add_enabled(
                                            self.layer < last,
                                            egui::Button::new("Bring to front"),
                                        )
                                        .clicked()
                                    {
                                        self.layer = last;
                                    }
                                    if ui
                                        .add_enabled(
                                            self.layer > 0,
                                            egui::Button::new("Send to back"),
                                        )
                                        .clicked()
                                    {
                                        self.layer = 0;
                                    }
                                });
                            }
                            super::canvas::layout_preview(
                                ui,
                                report,
                                page,
                                index,
                                self.layer,
                                self.block.bounds,
                            );
                            return;
                        }
                        Tab::Detail => {
                            if let Some(detail) = &mut self.detail {
                                choose_picture = detail.show(ui, &mut self.block);
                            }
                            return;
                        }
                    }
                    section_controls(
                        ui,
                        &mut self.block,
                        plan,
                        index,
                        Some(self.tab),
                        &mut self.child,
                    );
                });
        });
        if !native {
            ui.separator();
        }
        choose_picture
    }

    pub(super) fn set_picture(&mut self, picture: ReportPicture) {
        if let Some(Detail::Point(editor)) = &mut self.detail {
            editor.set_picture(&mut self.block.appearance, picture);
        }
    }

    pub(super) fn draft_text(&self) -> String {
        if let Some(Detail::Label { editor, .. }) = &self.detail {
            return editor.plain_text().to_owned();
        }
        self.body.as_ref().map_or_else(
            || self.block.title.clone(),
            |body| format!("{}\n{}", self.block.title, body.plain_text()),
        )
    }

    pub(super) fn updated_report(
        &self,
        original: &Report,
        page: usize,
        index: usize,
    ) -> (Report, usize) {
        let mut report = original.clone();
        let blocks = &mut report.pages[page].blocks;
        let mut block = self.block.clone();
        block.title = block.title.trim().to_owned();
        if let Some(editor) = &self.body
            && let ReportContent::Text { body } = &mut block.content
        {
            *body = editor.plain_text().to_owned();
            block.appearance.text_spans = editor.spans().to_vec();
        }
        blocks[index] = block;
        let layer = self.layer.min(blocks.len() - 1);
        super::actions::move_layer(blocks, index, layer);
        (report, layer)
    }
}

// A section and its advanced editors share one native window. Hosts without
// child windows, and the other report dialogs, use the existing modal surface.
pub(super) fn surface(
    ctx: &egui::Context,
    title: Option<String>,
    mut content: impl FnMut(&mut Ui, bool) -> bool,
) -> bool {
    let mut show = |window: &egui::Context, class: egui::ViewportClass| {
        if class == egui::ViewportClass::Embedded {
            let modal = egui::Modal::new(egui::Id::new("report-designer-dialog"))
                .show(window, |ui| content(ui, false));
            return modal.inner || modal.should_close();
        }
        let close = window.input(|input| input.viewport().close_requested());
        if close {
            // Let the editor resolve any draft before dropping the viewport.
            window.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let escape = !egui::Popup::is_any_open(window)
            && window
                .input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        egui::CentralPanel::default()
            .show(window, |ui| content(ui, close || escape))
            .inner
    };
    if let Some(title) = title {
        ctx.show_viewport_immediate(
            REPORT_PROPERTIES.id(),
            REPORT_PROPERTIES.builder(title),
            show,
        )
    } else {
        show(ctx, egui::ViewportClass::Embedded)
    }
}
