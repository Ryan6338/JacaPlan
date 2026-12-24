use eframe::egui::{self, Button, ScrollArea, Ui};
use jacaplan_core::report::ReportChartFilter;
use jacaplan_formats::reports::design::ChartFilterOptions;
use std::collections::BTreeSet;

pub(super) struct Editor {
    pub draft: ReportChartFilter,
    options: Option<ChartFilterOptions>,
    categories: bool,
    series_search: String,
    category_search: String,
}

impl Editor {
    pub fn new(draft: ReportChartFilter) -> Self {
        Self {
            draft,
            options: None,
            categories: false,
            series_search: String::new(),
            category_search: String::new(),
        }
    }

    pub fn show(&mut self, ui: &mut Ui, pie: bool, options: impl FnOnce() -> ChartFilterOptions) {
        let options = self.options.get_or_insert_with(options);
        ui.heading("Chart filters");
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.categories, false, "Series");
            ui.selectable_value(&mut self.categories, true, "Categories");
        });
        if self.categories {
            choices(
                ui,
                "categories",
                &options.categories,
                &mut self.category_search,
                &mut self.draft.hidden_categories,
            );
        } else {
            if pie && options.series.len() > 1 {
                ui.weak("The pie shows the first checked series.");
            }
            choices(
                ui,
                "series",
                &options.series,
                &mut self.series_search,
                &mut self.draft.hidden_series,
            );
        }
        if ui
            .add_enabled(!self.draft.is_empty(), Button::new("Reset filters"))
            .clicked()
        {
            self.draft = ReportChartFilter::default();
        }
    }
}

fn choices<K: Clone + Ord>(
    ui: &mut Ui,
    kind: &str,
    entries: &[(K, String)],
    search: &mut String,
    hidden: &mut BTreeSet<K>,
) {
    if entries.is_empty() {
        ui.weak(format!("No {kind} available"));
        return;
    }
    ui.add(egui::TextEdit::singleline(search).hint_text(format!("Search {kind}")));
    let text = search.trim().to_lowercase();
    let matches: Vec<_> = entries
        .iter()
        .enumerate()
        .filter(|(_, (_, label))| text.is_empty() || label.to_lowercase().contains(&text))
        .collect();
    if matches.is_empty() {
        ui.weak("No matches");
        return;
    }
    ui.horizontal(|ui| {
        let (show, hide) = if text.is_empty() {
            ("Show all", "Hide all")
        } else {
            ("Show matches", "Hide matches")
        };
        if ui.button(show).clicked() {
            for (_, (key, _)) in &matches {
                hidden.remove(key);
            }
        }
        if ui.button(hide).clicked() {
            hidden.extend(matches.iter().map(|(_, (key, _))| key.clone()));
        }
    });
    let height = ui.spacing().interact_size.y;
    ScrollArea::vertical()
        .id_salt(kind)
        .max_height((ui.ctx().screen_rect().height() - 240.0).clamp(80.0, 260.0))
        .show_rows(ui, height, matches.len(), |ui, range| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            for &(index, (key, label)) in &matches[range] {
                ui.push_id(index, |ui| {
                    let mut visible = !hidden.contains(key);
                    if ui
                        .add_sized(
                            [ui.available_width(), height],
                            egui::Checkbox::new(&mut visible, label.as_str()),
                        )
                        .on_hover_text(label)
                        .changed()
                    {
                        if visible {
                            hidden.remove(key);
                        } else {
                            hidden.insert(key.clone());
                        }
                    }
                });
            }
        });
}
