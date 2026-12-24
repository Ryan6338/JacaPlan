use super::placement::Diagram;
use crate::{menu, theme::Palette};
use eframe::egui::{Align2, FontId, Pos2, Rect, Stroke, StrokeKind, Ui, Vec2, vec2};
use jacaplan_core::{NetworkLegendLabels, NetworkRect};
use jacaplan_formats::reports::{
    NetworkLegend, NetworkPaper, NetworkPdf, NetworkPdfPreview, network_pdf_preview,
};

pub(crate) enum PrintAction {
    Export(NetworkPdf),
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    Print(NetworkPdf),
}

#[derive(Default)]
pub(super) struct PrintSettings {
    pub show_guides: bool,
    pub options: NetworkPdf,
    pub legend_labels: NetworkLegendLabels,
    cache: Option<PageCache>,
}

struct PageCache {
    cards: Vec<Option<NetworkRect>>,
    options: NetworkPdf,
    preview: NetworkPdfPreview,
}

impl PageCache {
    fn matches(&self, options: NetworkPdf) -> bool {
        self.options.paper == options.paper
            && self.options.keep_cards_together == options.keep_cards_together
    }
}

impl PrintSettings {
    pub fn tools(&mut self, ui: &mut Ui) -> Option<PrintAction> {
        let mut action = None;
        menu::dropdown(ui, "Print setup", 212.0, true, |ui| {
            ui.label("Paper");
            for paper in NetworkPaper::ALL {
                ui.radio_value(&mut self.options.paper, paper, paper.label());
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.label("Legend");
                ui.collapsing("Edit labels…", |ui| {
                    let labels = &mut self.legend_labels;
                    for (label, value) in [
                        ("Critical link", &mut labels.critical),
                        ("Dependency", &mut labels.dependency),
                        (
                            "Matching predecessor borders",
                            &mut labels.predecessor_border,
                        ),
                        ("Cross-page links", &mut labels.continuations),
                    ] {
                        let caption = ui.label(label);
                        ui.add(
                            eframe::egui::TextEdit::singleline(value)
                                .hint_text("Default label")
                                .char_limit(NetworkLegendLabels::MAX_LENGTH),
                        )
                        .labelled_by(caption.id);
                    }
                    if menu::command(ui, "Restore default labels", !labels.is_default()).clicked() {
                        *labels = NetworkLegendLabels::default();
                    }
                });
            });
            for (label, legend) in [
                ("First page", NetworkLegend::FirstPage),
                ("Every page", NetworkLegend::EveryPage),
                ("Separate page", NetworkLegend::SeparatePage),
                ("No legend", NetworkLegend::None),
            ] {
                ui.radio_value(&mut self.options.legend, legend, label);
            }
            ui.separator();
            menu::check(
                ui,
                &mut self.options.keep_cards_together,
                "Keep cards together across pages",
            );
            menu::check(ui, &mut self.show_guides, "Show page guides");
            if self.show_guides
                && let Some(cache) = &self.cache
                && cache.matches(self.options)
                && !cache.preview.pages.is_empty()
            {
                ui.weak(format!(
                    "{} diagram pages · {:.0}% print scale",
                    cache.preview.pages.len(),
                    cache.preview.scale * 100.0,
                ));
            }
            ui.separator();
            #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
            if menu::command(ui, "Print Network…", true).clicked() {
                action = Some(PrintAction::Print(self.options));
                ui.close();
            }
            if menu::command(ui, "Export single-sheet PDF", true).clicked() {
                action = Some(PrintAction::Export(NetworkPdf {
                    single_sheet: true,
                    ..self.options
                }));
                ui.close();
            }
            if menu::command(ui, "Export Network PDF", true).clicked() {
                action = Some(PrintAction::Export(self.options));
                ui.close();
            }
        });
        action
    }

    pub fn prepare(&mut self, diagram: &Diagram<'_>, straight: bool) -> Vec2 {
        if !self.show_guides {
            return Vec2::ZERO;
        }
        let grid = Diagram {
            scale: 1.0,
            ..*diagram
        };
        let mut cards: Vec<_> = (0..diagram.plan.tasks.len())
            .map(|index| {
                grid.rect(index).map(|rect| NetworkRect {
                    x: rect.left(),
                    y: rect.top(),
                    width: rect.width(),
                    height: rect.height(),
                })
            })
            .chain(
                diagram
                    .layout
                    .project_summary
                    .as_ref()
                    .map(|summary| Some(summary.card)),
            )
            .chain(diagram.layout.bands.iter().map(|band| Some(band.header)))
            .collect();
        if self.options.keep_cards_together && diagram.positions.is_none() && !straight {
            diagram.layout.include_link_space(&mut cards);
        }
        let cache = self.cache.get_or_insert_with(|| PageCache {
            preview: network_pdf_preview(&cards, self.options),
            cards: cards.clone(),
            options: self.options,
        });
        if !cache.matches(self.options) || cache.cards != cards {
            *cache = PageCache {
                preview: network_pdf_preview(&cards, self.options),
                cards,
                options: self.options,
            };
        }
        cache.preview.pages.iter().fold(Vec2::ZERO, |size, page| {
            size.max(vec2(page.right(), page.bottom()) * diagram.scale)
        })
    }

    pub fn paint(&self, ui: &mut Ui, origin: Pos2, zoom: f32) {
        if !self.show_guides {
            return;
        }
        if let Some(cache) = &self.cache {
            let palette = Palette::ui(ui);
            let painter = ui.painter();
            for (index, page) in cache.preview.pages.iter().enumerate() {
                let rect = Rect::from_min_size(
                    origin + vec2(page.x, page.y) * zoom,
                    vec2(page.width, page.height) * zoom,
                );
                if !painter.clip_rect().intersects(rect) {
                    continue;
                }
                painter.rect_stroke(
                    rect,
                    2,
                    Stroke::new(1.0_f32, palette.accent),
                    StrokeKind::Inside,
                );
                painter.text(
                    rect.right_top() - vec2(2.0, 1.0),
                    Align2::RIGHT_BOTTOM,
                    format!("Page {}", index + 1),
                    FontId::proportional(10.0),
                    palette.ink,
                );
            }
        }
    }
}
