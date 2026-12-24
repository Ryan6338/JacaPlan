use super::{chart_fill, color_option, option_picker};
use eframe::egui::{DragValue, Label, Ui};
use jacaplan_core::{
    Plan,
    report::{
        ReportAppearance, ReportBlock, ReportChart, ReportChartMarkEffect, ReportChartPalette,
        ReportChartPointKey, ReportComboAxis, ReportComboSeries, ReportContent, ReportLinePattern,
        ReportMarker, ReportPicture, ReportPointFormat, ReportPointOutline, ReportSeriesFormat,
        ReportSeriesKey, ReportSeriesPaint, ReportSliceColors, ReportSliceFormat, ReportTimeScope,
        resolve_combo,
    },
};
use jacaplan_formats::reports::design::{ChartPointRegion, report_series_color};

pub(super) struct PointEditor {
    key: ReportChartPointKey,
    caption: String,
    color: [u8; 3],
    marker: bool,
    format: ReportPointFormat,
}

impl PointEditor {
    pub(super) fn new(region: &ChartPointRegion, appearance: &ReportAppearance) -> Self {
        Self {
            key: region.key.clone(),
            caption: region.caption.clone(),
            color: region.color,
            marker: region.marker,
            format: appearance.point_format(&region.key),
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui) -> bool {
        ui.label(&self.caption);
        let choose_picture =
            chart_fill::show(ui, &mut self.format.fill, self.color, "Inherited color");
        outline_editor(
            ui,
            "Custom outline",
            &mut self.format.outline,
            &mut self.format.hide_outline,
        );
        if self.marker {
            let choices: Vec<_> = std::iter::once(None)
                .chain(ReportMarker::ALL.iter().copied().map(Some))
                .collect();
            option_picker(
                ui,
                "Marker shape",
                &mut self.format.marker,
                &choices,
                |choice| choice.map_or("Use series marker", ReportMarker::label),
            );
            let mut custom = self.format.marker_size.is_some();
            if ui.checkbox(&mut custom, "Custom marker size").changed() {
                self.format.marker_size =
                    custom.then_some(ReportSeriesFormat::default().marker_size);
            }
            if let Some(size) = &mut self.format.marker_size {
                point_size(ui, "Marker size", size, ReportSeriesFormat::MARKER_SIZES);
            }
        }
        if ui.button("Reset point formatting").clicked() {
            self.format = ReportPointFormat::default();
        }
        choose_picture
    }

    pub(super) fn set_picture(&mut self, picture: ReportPicture) {
        chart_fill::replace_picture(&mut self.format.fill, picture);
    }

    pub(super) fn apply_to(self, appearance: &mut ReportAppearance) {
        appearance.set_point_format(self.key, self.format);
    }
}

pub(super) struct SeriesEditor {
    key: ReportSeriesKey,
    caption: String,
    chart: ReportChart,
    color: [u8; 3],
    paint: ReportSeriesPaint,
}

impl SeriesEditor {
    pub(super) fn new(
        key: ReportSeriesKey,
        caption: &str,
        chart: ReportChart,
        color: [u8; 3],
        appearance: &ReportAppearance,
    ) -> Self {
        Self {
            key,
            caption: caption.into(),
            chart,
            color,
            paint: appearance.series_paint(key).cloned().unwrap_or_default(),
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui) -> bool {
        ui.label(&self.caption);
        if self.chart.trend() && !self.chart.area() {
            ui.weak("Fill and outline apply to all markers in this series.");
        }
        let choose_picture =
            chart_fill::show(ui, &mut self.paint.fill, self.color, "Inherited color");
        outline_editor(
            ui,
            if self.chart.trend() {
                "Marker outline"
            } else {
                "Custom outline"
            },
            &mut self.paint.outline,
            &mut self.paint.hide_outline,
        );
        if ui
            .add_enabled(
                !self.paint.is_default(),
                eframe::egui::Button::new("Reset series fill and outline"),
            )
            .clicked()
        {
            self.paint = ReportSeriesPaint::default();
        }
        choose_picture
    }

    pub(super) fn set_picture(&mut self, picture: ReportPicture) {
        chart_fill::replace_picture(&mut self.paint.fill, picture);
    }

    pub(super) fn apply_to(self, appearance: &mut ReportAppearance) {
        appearance.set_series_paint(self.key, self.paint);
    }
}

fn outline_editor(
    ui: &mut Ui,
    label: &str,
    outline: &mut Option<ReportPointOutline>,
    hidden: &mut bool,
) {
    ui.horizontal(|ui| {
        let mut enabled = outline.is_some();
        if ui.checkbox(&mut enabled, label).changed() {
            *hidden = false;
            *outline = enabled.then_some(ReportPointOutline {
                color: [45, 59, 78],
                width: 10,
            });
        }
        if let Some(outline) = outline.as_mut() {
            ui.color_edit_button_srgb(&mut outline.color)
                .on_hover_text("Outline color");
        }
    });
    if let Some(outline) = outline {
        point_size(
            ui,
            "Outline width",
            &mut outline.width,
            ReportSeriesFormat::LINE_WIDTHS,
        );
    } else {
        ui.checkbox(hidden, "Hide outline");
    }
}

fn series<'a>(content: &ReportContent, plan: &'a Plan) -> Vec<(ReportSeriesKey, &'a str)> {
    let currency = plan.resources.currency.as_str();
    match content {
        ReportContent::Chart { series, .. } => vec![(ReportSeriesKey::Summary(*series), "")],
        ReportContent::DataChart { fields, query, .. } => fields
            .iter()
            .filter_map(|&field| {
                Some((
                    ReportSeriesKey::Field(field),
                    field
                        .unit()?
                        .label(field.chart_currency(plan, query.baseline)),
                ))
            })
            .collect(),
        ReportContent::TimeChart { chart } => {
            let keys: Vec<_> = match &chart.scope {
                ReportTimeScope::TopLevelTasks => plan
                    .tasks
                    .iter()
                    .filter(|task| {
                        task.depth == 0
                            && plan
                                .task_rules
                                .get(&task.id)
                                .is_none_or(|rules| !rules.inactive)
                    })
                    .map(|task| ReportSeriesKey::Task(task.id))
                    .collect(),
                ReportTimeScope::CompareTasks(ids) => ids
                    .iter()
                    .copied()
                    .filter(|&id| plan.index(id).is_some())
                    .map(ReportSeriesKey::Task)
                    .collect(),
                ReportTimeScope::CompareResources(ids) => ids
                    .iter()
                    .copied()
                    .filter(|id| plan.resources.pool.contains_key(id))
                    .map(ReportSeriesKey::Resource)
                    .collect(),
                _ => chart
                    .measures()
                    .iter()
                    .copied()
                    .map(ReportSeriesKey::Measure)
                    .collect(),
            };
            keys.into_iter()
                .map(|key| (key, key.time_unit(chart.data.unit_label(currency))))
                .collect()
        }
        _ => Vec::new(),
    }
}

pub(super) fn show(ui: &mut Ui, block: &mut ReportBlock, plan: &Plan) -> [Option<bool>; 2] {
    if block.content.chart_style() != Some(ReportChart::Combination)
        || matches!(block.content, ReportContent::Chart { .. })
    {
        return [None, None];
    };
    let series = series(&block.content, plan);
    let overrides = &mut block.appearance.combo_series;
    ui.collapsing("Combination series", |ui| {
        for (index, &(key, _)) in series.iter().enumerate() {
            ui.push_id(index, |ui| {
                ui.add(Label::new(key.name(plan)).truncate());
                let saved = overrides.iter().position(|entry| entry.series == key);
                let before = saved.map_or_else(
                    || ReportComboSeries::default_for(key, index),
                    |slot| overrides[slot],
                );
                let mut draft = before;
                option_picker(
                    ui,
                    "Series style",
                    &mut draft.style,
                    ReportChart::COMBINATION_STYLES,
                    ReportChart::label,
                );
                option_picker(
                    ui,
                    "Axis",
                    &mut draft.axis,
                    ReportComboAxis::ALL,
                    ReportComboAxis::label,
                );
                if draft != before {
                    if let Some(slot) = saved {
                        overrides[slot] = draft;
                    } else {
                        overrides.push(draft);
                    }
                }
                ui.separator();
            });
        }
    });
    let resolved = resolve_combo(&series, overrides);
    [false, true].map(|secondary| {
        let mut members = resolved
            .iter()
            .filter(|entry| entry.secondary == secondary)
            .peekable();
        members.peek()?;
        Some(members.all(|entry| entry.unit == "%"))
    })
}

pub(super) enum StyleAction {
    Gallery,
    Fills,
    Series {
        key: ReportSeriesKey,
        chart: ReportChart,
        color: [u8; 3],
    },
}

pub(super) fn show_styles(
    ui: &mut Ui,
    block: &mut ReportBlock,
    plan: &Plan,
) -> Option<StyleAction> {
    let chart_style = block.content.chart_style()?;
    ui.collapsing("Chart styles", |ui| {
        let mut action = ui
            .horizontal_wrapped(|ui| {
                let gallery = ui.button("Chart gallery…").clicked();
                let fills = ui.button("Fills…").clicked();
                if gallery {
                    Some(StyleAction::Gallery)
                } else if fills {
                    Some(StyleAction::Fills)
                } else {
                    None
                }
            })
            .inner;
        ui.weak("Double-click a bar, column, slice, or marker to format that point.");
        if !block.appearance.point_styles.is_empty()
            && ui.button("Reset all point formatting").clicked()
        {
            block.appearance.point_styles.clear();
        }
        let palette = &mut block.appearance.chart.palette;
        option_picker(
            ui,
            "Color scheme",
            palette,
            ReportChartPalette::ALL,
            ReportChartPalette::label,
        );
        option_picker(
            ui,
            "Data mark effect",
            &mut block.appearance.chart.mark_effect,
            ReportChartMarkEffect::ALL,
            ReportChartMarkEffect::label,
        );
        if chart_style.circular() {
            let slices = &mut block.appearance.chart.slices;
            option_picker(
                ui,
                "Slice colors",
                &mut slices.colors,
                ReportSliceColors::ALL,
                ReportSliceColors::label,
            );
            ui.horizontal(|ui| {
                let label = ui.label("First slice angle");
                ui.add(
                    DragValue::new(&mut slices.first_angle)
                        .range(ReportSliceFormat::ANGLES)
                        .suffix("°"),
                )
                .labelled_by(label.id);
            });
            if chart_style == ReportChart::Doughnut {
                ui.horizontal(|ui| {
                    let label = ui.label("Doughnut hole");
                    ui.add(
                        DragValue::new(&mut slices.hole_percent)
                            .range(ReportSliceFormat::HOLE_SIZES)
                            .suffix("%"),
                    )
                    .labelled_by(label.id);
                });
            }
        }
        let palette = *palette;
        let series = series(&block.content, plan);
        let pie_series = series
            .iter()
            .position(|(key, _)| !block.appearance.chart_filter.hidden_series.contains(key));
        let combination = (chart_style == ReportChart::Combination)
            .then(|| resolve_combo(&series, &block.appearance.combo_series));
        for (index, (key, _)) in series.into_iter().enumerate() {
            if chart_style.pie() && pie_series != Some(index) {
                continue;
            }
            let style = combination
                .as_ref()
                .map_or(chart_style, |series| series[index].style);
            let default_color = report_series_color(block.accent, palette, index);
            ui.push_id(index, |ui| {
                ui.collapsing(key.name(plan), |ui| {
                    let before = block.appearance.series_format(key);
                    let mut format = before;
                    if ui.button("Series fill…").clicked() {
                        action = Some(StyleAction::Series {
                            key,
                            chart: style,
                            color: format.color.unwrap_or(default_color),
                        });
                    }
                    if !chart_style.circular()
                        || block.appearance.chart.slices.colors == ReportSliceColors::Series
                    {
                        color_option(ui, "Custom color", &mut format.color, default_color);
                    }
                    option_picker(
                        ui,
                        "Series data labels",
                        &mut format.data_labels,
                        &[None, Some(true), Some(false)],
                        |choice| match choice {
                            None => "Use chart setting",
                            Some(true) => "Show",
                            Some(false) => "Hide",
                        },
                    );
                    if style.trend() {
                        option_picker(
                            ui,
                            "Line pattern",
                            &mut format.line_pattern,
                            ReportLinePattern::ALL,
                            ReportLinePattern::label,
                        );
                        point_size(
                            ui,
                            "Line width",
                            &mut format.line_width,
                            ReportSeriesFormat::LINE_WIDTHS,
                        );
                        option_picker(
                            ui,
                            "Marker",
                            &mut format.marker,
                            ReportMarker::ALL,
                            ReportMarker::label,
                        );
                        if format.marker != ReportMarker::None {
                            point_size(
                                ui,
                                "Marker size",
                                &mut format.marker_size,
                                ReportSeriesFormat::MARKER_SIZES,
                            );
                        }
                    }
                    let styled = format != ReportSeriesFormat::default()
                        || block
                            .appearance
                            .series_paint(key)
                            .is_some_and(|paint| !paint.is_default());
                    if styled && ui.button("Reset series style").clicked() {
                        block.appearance.reset_series_style(key);
                    } else if format != before {
                        block.appearance.set_series_format(key, format);
                    }
                });
            });
        }
        action
    })
    .body_returned
    .flatten()
}

fn point_size(ui: &mut Ui, label: &str, tenths: &mut u8, range: std::ops::RangeInclusive<u8>) {
    ui.horizontal(|ui| {
        let label = ui.label(label);
        let mut points = f32::from(*tenths) / 10.0;
        if ui
            .add(
                DragValue::new(&mut points)
                    .range(f32::from(*range.start()) / 10.0..=f32::from(*range.end()) / 10.0)
                    .speed(0.1)
                    .fixed_decimals(1)
                    .suffix(" pt"),
            )
            .labelled_by(label.id)
            .changed()
        {
            *tenths = (points * 10.0).round() as u8;
        }
    });
}
