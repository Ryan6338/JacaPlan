use super::canvas;
use crate::theme::Palette;
use eframe::egui::{
    Align2, CursorIcon, FontId, ScrollArea, Sense, Stroke, StrokeKind, Ui, WidgetInfo, WidgetType,
    vec2,
};
use jacaplan_core::report::{
    ReportBlock, ReportChartQuickLayout, ReportChartStylePreset, ReportPageSetup,
};
use jacaplan_formats::reports::design::{PageGeometry, ReportData};

#[derive(Clone, Copy, PartialEq)]
enum Choice {
    Style(ReportChartStylePreset),
    Layout(ReportChartQuickLayout),
}

impl Choice {
    fn label(self) -> &'static str {
        match self {
            Self::Style(style) => style.label(),
            Self::Layout(layout) => layout.label(),
        }
    }

    fn apply(self, block: &mut ReportBlock) {
        match self {
            Self::Style(style) => style.apply(&mut block.appearance),
            Self::Layout(layout) => {
                if let Some(chart) = block.content.chart_style() {
                    layout.apply(&mut block.appearance, chart);
                }
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Editor {
    layouts: bool,
    style_choice: Option<Choice>,
    layout_choice: Option<Choice>,
    pictures: canvas::Pictures,
}

impl Editor {
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        data: &ReportData<'_>,
        block: &ReportBlock,
        setup: ReportPageSetup,
    ) -> bool {
        let Some(chart) = block.content.chart_style() else {
            return false;
        };
        ui.heading("Chart gallery");
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.layouts, false, "Styles");
            ui.selectable_value(&mut self.layouts, true, "Quick layouts");
        });
        let (choices, selected) = if self.layouts {
            (
                ReportChartQuickLayout::ALL
                    .iter()
                    .copied()
                    .filter(|layout| layout.supports(chart))
                    .map(Choice::Layout)
                    .collect::<Vec<_>>(),
                &mut self.layout_choice,
            )
        } else {
            (
                ReportChartStylePreset::ALL
                    .iter()
                    .copied()
                    .map(Choice::Style)
                    .collect(),
                &mut self.style_choice,
            )
        };
        let geometry = PageGeometry::new(setup);
        let height = (ui.ctx().screen_rect().height() - 155.0).clamp(140.0, 460.0);
        ScrollArea::vertical().max_height(height).show(ui, |ui| {
            let width = ui.available_width();
            let columns = if width >= 480.0 {
                3
            } else if width >= 305.0 {
                2
            } else {
                1
            };
            let card_width =
                (width - (columns - 1) as f32 * ui.spacing().item_spacing.x) / columns as f32;
            for row in choices.chunks(columns) {
                ui.horizontal(|ui| {
                    for &choice in row {
                        let mut preview = block.clone();
                        choice.apply(&mut preview);
                        let inside = *selected == Some(choice);
                        let (response, painter) =
                            ui.allocate_painter(vec2(card_width, 100.0), Sense::click());
                        let response = response.on_hover_cursor(CursorIcon::PointingHand);
                        response.widget_info(|| {
                            WidgetInfo::selected(
                                WidgetType::SelectableLabel,
                                ui.is_enabled(),
                                inside,
                                choice.label(),
                            )
                        });
                        let palette = Palette::ui(ui);
                        let rect = response.rect;
                        let background = if inside {
                            palette.selected
                        } else if response.hovered() {
                            palette.hover
                        } else {
                            palette.surface
                        };
                        painter.rect_filled(rect, 4, background);
                        painter.rect_stroke(
                            rect,
                            4,
                            Stroke::new(
                                1.0_f32,
                                if inside { palette.accent } else { palette.line },
                            ),
                            StrokeKind::Inside,
                        );
                        let area = eframe::egui::Rect::from_min_max(
                            rect.min + vec2(8.0, 7.0),
                            rect.max - vec2(8.0, 25.0),
                        );
                        canvas::chart_preview(
                            &painter,
                            area,
                            data,
                            &preview,
                            geometry,
                            &mut self.pictures,
                        );
                        painter.text(
                            rect.center_bottom() - vec2(0.0, 12.0),
                            Align2::CENTER_CENTER,
                            choice.label(),
                            FontId::proportional(12.0),
                            palette.ink,
                        );
                        if response.clicked() {
                            *selected = Some(choice);
                        }
                    }
                });
            }
            ui.separator();
            let mut preview = block.clone();
            if let Some(choice) = selected {
                choice.apply(&mut preview);
            }
            let (response, painter) = ui.allocate_painter(vec2(width, 190.0), Sense::hover());
            canvas::chart_preview(
                &painter,
                response.rect.shrink(6.0),
                data,
                &preview,
                geometry,
                &mut self.pictures,
            );
        });
        selected.is_some()
    }

    pub(super) fn apply(self, block: &mut ReportBlock) {
        let selection = if self.layouts {
            self.layout_choice
        } else {
            self.style_choice
        };
        if let Some(choice) = selection {
            choice.apply(block);
        }
    }
}
