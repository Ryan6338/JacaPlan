mod area;
mod calendar;
pub(super) mod combo;
mod crossing;
mod depth;
pub(super) mod labels;
pub(super) mod points;
mod scale;
pub(super) mod slices;
mod stack;
pub(super) mod style;
mod table;
#[cfg(test)]
mod tests;
pub(super) mod titles;

use super::{BoxRect, Drawing, INK, LINE, MUTED, Mark, ReportData, Rgb, WHITE, report_text_width};
use crate::reports::design::FillPath;
use calendar::{CategoryGeometry, PlotSpan};
use chrono::NaiveDate;
use crossing::{CategoryLine, Labels};
use jacaplan_core::report::{
    ReportAggregation, ReportAppearance, ReportAxisTitles, ReportCategoryAxis, ReportChart,
    ReportChartCategoryKey, ReportChartElements, ReportChartFilter, ReportDataLabelFormat,
    ReportDataLabelPosition, ReportField, ReportPointKey, ReportQuery, ReportSeriesFormat,
    ReportSeriesKey, ReportSource, ReportTickMark, ReportUnit, ReportValueAxis,
    ResolvedComboSeries, resolve_combo,
};
use labels::{Direction, Label, PointLabel};
use scale::Scale;
use stack::PlotRow;
use std::{borrow::Cow, collections::HashMap};

#[derive(Clone, Copy)]
pub(super) struct ChartData<'a> {
    pub source: ReportSource,
    pub category: ReportField,
    pub fields: &'a [ReportField],
    pub query: &'a ReportQuery,
    pub style: ReportChart,
    pub aggregation: ReportAggregation,
    pub appearance: &'a ReportAppearance,
}
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Point {
    pub label: String,
    pub values: Vec<Option<f64>>,
    pub date: Option<NaiveDate>,
    pub key: Option<ReportPointKey>,
}

impl Point {
    pub fn named(label: impl Into<String>, values: Vec<Option<f64>>) -> Self {
        Self {
            label: label.into(),
            values,
            date: None,
            key: None,
        }
    }

    pub fn with_key(mut self, key: ReportPointKey) -> Self {
        self.key = Some(key);
        self
    }
}

#[derive(Clone, Copy)]
pub(super) struct CartesianChart<'a> {
    pub points: &'a [Point],
    pub colors: &'a [Rgb],
    pub formats: &'a [ReportSeriesFormat],
    pub names: &'a [&'a str],
    pub keys: &'a [ReportSeriesKey],
    pub percentage_source: bool,
    pub style: ReportChart,
    pub elements: ReportChartElements,
    pub axis_titles: &'a ReportAxisTitles,
    pub combo: Option<&'a [ResolvedComboSeries<'a>]>,
}

impl<'a> CartesianChart<'a> {
    pub(super) fn legend(self, out: &mut Drawing, body: BoxRect, columns: usize, row_height: f32) {
        if !self.elements.legend {
            return;
        }
        let width = body.width / columns as f32;
        for (index, &name) in self.names.iter().enumerate() {
            let x = body.x + (index % columns) as f32 * width;
            let y = body.y + (index / columns) as f32 * row_height;
            let style = self.combo.map_or(self.style, |series| series[index].style);
            style::legend_key(
                out,
                [x, y + 3.0],
                8.0,
                style,
                self.formats[index],
                self.colors[index],
                self.keys[index],
            );
            out.text(
                x + 12.0,
                y,
                width - 14.0,
                9.0,
                INK,
                combo::legend_name(name, self.combo, index),
            );
        }
    }

    fn plotted_series(self) -> PlottedSeries<'a> {
        PlottedSeries {
            colors: self.colors,
            formats: self.formats,
            names: self.names,
            keys: self.keys,
        }
    }
}

#[derive(Clone, Copy)]
struct PlottedSeries<'a> {
    colors: &'a [Rgb],
    formats: &'a [ReportSeriesFormat],
    names: &'a [&'a str],
    keys: &'a [ReportSeriesKey],
}

impl<'a> PlottedSeries<'a> {
    fn shows_labels(self, chart: bool) -> bool {
        self.formats
            .iter()
            .any(|format| format.shows_data_labels(chart))
    }

    fn point(self, index: usize, row: &PlotRow<'a>) -> PointLabel<'a> {
        PointLabel {
            key: row.key,
            series: self.keys[index],
            category: row.name,
            name: self.names[index],
        }
    }
}

pub(super) fn visible_indices(
    keys: impl Iterator<Item = ReportSeriesKey>,
    filter: &ReportChartFilter,
) -> Vec<usize> {
    keys.enumerate()
        .filter_map(|(index, key)| (!filter.hidden_series.contains(&key)).then_some(index))
        .collect()
}

pub(super) fn visible_combo<'a>(
    sources: &[(ReportSeriesKey, &'a str)],
    appearance: &ReportAppearance,
    visible: &[usize],
) -> Vec<ResolvedComboSeries<'a>> {
    let resolved = resolve_combo(sources, &appearance.combo_series);
    visible.iter().map(|&index| resolved[index]).collect()
}

const TICK_INK: Rgb = [125, 141, 163];

impl ReportData<'_> {
    pub(super) fn data_chart(
        &self,
        out: &mut Drawing,
        body: BoxRect,
        accent: Rgb,
        data: ChartData<'_>,
    ) {
        let ChartData {
            style,
            aggregation,
            appearance,
            ..
        } = data;
        let elements = appearance.chart;
        let filter = &appearance.chart_filter;
        let mut visible = visible_indices(
            data.fields.iter().copied().map(ReportSeriesKey::Field),
            filter,
        );
        if visible.is_empty() {
            if !data.fields.is_empty() {
                out.text(
                    body.x,
                    body.y,
                    body.width,
                    11.0,
                    MUTED,
                    "All chart series are hidden",
                );
            }
            return;
        }
        if style.pie() {
            visible.truncate(1);
        }
        let fields: Vec<_> = visible.iter().map(|&index| data.fields[index]).collect();
        let Some(unit) = fields[0].unit() else {
            return;
        };
        let legend_columns = ((body.width / 111.0) as usize).max(1);
        let legend_height = if elements.legend {
            fields.len().div_ceil(legend_columns) as f32 * 15.0
        } else {
            0.0
        };
        let height = body.height - legend_height - 32.0;
        if !style.circular() && height < 32.0 {
            out.text(
                body.x,
                body.y,
                body.width,
                11.0,
                MUTED,
                "Chart needs more height",
            );
            return;
        }
        let chart = BoxRect {
            y: body.y + legend_height + 17.0,
            height,
            ..body
        };
        let limit = if style.horizontal() {
            chart.height / (10.0 + 4.5 * fields.len() as f32)
        } else {
            chart.width / (42.0_f32.max(5.0 * fields.len() as f32))
        }
        .floor()
        .max(1.0) as usize;
        let sample_limit = if style.circular() || !filter.hidden_categories.is_empty() {
            usize::MAX
        } else {
            limit
        };
        let (mut points, mut count, undated) = self.data_points(data, &fields, sample_limit);
        if !style.circular() && !filter.hidden_categories.is_empty() {
            points.retain(|point| {
                point.key.as_ref().is_none_or(|key| {
                    !filter
                        .hidden_categories
                        .contains(&ReportChartCategoryKey::Point(key.clone()))
                })
            });
            if count > 0 && points.is_empty() {
                out.text(
                    body.x,
                    body.y,
                    body.width,
                    11.0,
                    MUTED,
                    "All chart categories are hidden",
                );
                return;
            }
            count = points.len();
        }
        if style.circular() {
            let series: Vec<_> = fields
                .iter()
                .zip(&visible)
                .map(|(&field, &index)| {
                    (ReportSeriesKey::Field(field), field.name(self.plan), index)
                })
                .collect();
            let caption = if let [(_, name, _)] = series.as_slice() {
                (*name).into()
            } else {
                let names: Vec<_> = series.iter().map(|&(_, name, _)| name).collect();
                format!("Rings from the center · {}", names.join(" · "))
            };
            out.text(body.x, body.y, body.width, 10.0, INK, caption);
            slices::draw(
                out,
                BoxRect {
                    y: body.y + 16.0,
                    height: body.height - 16.0,
                    ..body
                },
                &points,
                &series,
                accent,
                style,
                appearance,
            );
            return;
        }
        points.truncate(limit);
        let keys: Vec<_> = fields.iter().copied().map(ReportSeriesKey::Field).collect();
        let formats: Vec<_> = keys
            .iter()
            .map(|&key| appearance.series_format(key))
            .collect();
        let colors = style::series_colors(accent, elements.palette, &formats, &visible);
        let combination = (style == ReportChart::Combination).then(|| {
            let sources: Vec<_> = data
                .fields
                .iter()
                .map(|&field| {
                    (
                        ReportSeriesKey::Field(field),
                        field
                            .unit()
                            .map_or("", |unit| unit.label(data.currency(self, field))),
                    )
                })
                .collect();
            visible_combo(&sources, appearance, &visible)
        });
        let names: Vec<_> = fields.iter().map(|field| field.name(self.plan)).collect();
        let plotted = CartesianChart {
            points: &points,
            colors: &colors,
            formats: &formats,
            names: &names,
            keys: &keys,
            percentage_source: unit == ReportUnit::Percent,
            style,
            elements,
            axis_titles: &appearance.axis_titles,
            combo: combination.as_deref(),
        };
        plotted.legend(out, body, legend_columns, 15.0);
        let mut numbers = points
            .iter()
            .flat_map(|point| point.values.iter().flatten())
            .peekable();
        if numbers.peek().is_none() {
            out.text(
                chart.x,
                chart.y,
                chart.width,
                11.0,
                MUTED,
                if data.uses_dates() && points.is_empty() {
                    "No matching rows have a category date"
                } else {
                    "No matching chart data"
                },
            );
            return;
        }
        let label = combination.as_deref().map_or_else(
            || {
                unit_caption(
                    unit.label(data.currency(self, fields[0])),
                    style,
                    elements.data_table,
                )
            },
            |series| Cow::Owned(combo::axis_caption(series)),
        );
        if elements.axes && !label.is_empty() {
            out.text(chart.x, chart.y - 15.0, chart.width, 9.0, MUTED, label);
        }
        cartesian_chart(out, chart, plotted);
        let mut notes = Vec::new();
        if count > points.len() {
            let noun = if aggregation == ReportAggregation::Rows {
                "rows"
            } else {
                "categories"
            };
            notes.push(format!("Showing {} of {count} {noun}", points.len()));
        }
        if undated > 0 {
            let noun = if undated == 1 { "row" } else { "rows" };
            notes.push(format!("Omitted {undated} undated {noun}"));
        }
        if !notes.is_empty() {
            out.text(
                body.x,
                body.y + body.height - 11.0,
                body.width,
                9.0,
                MUTED,
                notes.join("  ·  "),
            );
        }
    }
    pub(super) fn data_points(
        &self,
        data: ChartData<'_>,
        fields: &[ReportField],
        limit: usize,
    ) -> (Vec<Point>, usize, usize) {
        let ChartData {
            source,
            category,
            query,
            aggregation,
            ..
        } = data;
        let rows = self.rows(source, query);
        let sample = rows.iter().map(|&row| {
            let cell = self.cell(row, category, query.baseline);
            let date = cell.date();
            let name = cell.text();
            let name = if name.is_empty() {
                "Unspecified".into()
            } else {
                name
            };
            let values = fields
                .iter()
                .map(|&field| {
                    self.cell(row, field, query.baseline)
                        .measure(data.currency(self, field))
                })
                .collect();
            Point {
                label: name,
                values,
                date,
                key: Some(match row {
                    super::rows::Row::Task(index, _) => {
                        ReportPointKey::Task(self.plan.tasks[index].id)
                    }
                    super::rows::Row::Resource(resource) => ReportPointKey::Resource(resource.id),
                }),
            }
        });
        if data.uses_dates() {
            let mut points: Vec<_> = sample.filter(|point| point.date.is_some()).collect();
            let undated = rows.len() - points.len();
            points.sort_by_key(|point| point.date);
            if aggregation != ReportAggregation::Rows {
                points = aggregate(
                    points.into_iter().map(|mut point| {
                        point.label = point.date.expect("dated category").to_string();
                        point
                    }),
                    aggregation,
                    category,
                );
            }
            let count = points.len();
            (points, count, undated)
        } else if aggregation == ReportAggregation::Rows {
            (sample.take(limit).collect(), rows.len(), 0)
        } else {
            let groups = aggregate(sample, aggregation, category);
            let count = groups.len();
            (groups, count, 0)
        }
    }
}

impl ChartData<'_> {
    fn uses_dates(self) -> bool {
        !self.style.circular()
            && self
                .appearance
                .chart
                .category_axis
                .axis_type
                .uses_dates(self.category.is_date())
    }

    fn currency<'a>(self, data: &ReportData<'a>, field: ReportField) -> &'a str {
        if self.style == ReportChart::Combination || self.fields == [ReportField::BaselineCost] {
            field.chart_currency(data.plan, self.query.baseline)
        } else {
            data.plan.resources.currency.as_str()
        }
    }
}

pub(super) fn unit_caption(unit: &str, style: ReportChart, data_table: bool) -> Cow<'_, str> {
    if !style.normalized() {
        Cow::Borrowed(unit)
    } else if data_table && !unit.is_empty() {
        Cow::Owned(format!("Source values ({unit})"))
    } else {
        Cow::Borrowed("")
    }
}

fn aggregate(
    points: impl Iterator<Item = Point>,
    aggregation: ReportAggregation,
    field: ReportField,
) -> Vec<Point> {
    let mut positions = HashMap::<String, usize>::new();
    let mut groups = Vec::new();
    for Point {
        label,
        values,
        date,
        ..
    } in points
    {
        let index = *positions.entry(label.clone()).or_insert_with(|| {
            let index = groups.len();
            groups.push((label, vec![(0.0, 0); values.len()], date));
            index
        });
        for ((total, count), value) in groups[index].1.iter_mut().zip(values) {
            if let Some(value) = value {
                *count += 1;
                *total = if aggregation == ReportAggregation::Average {
                    *total * ((*count - 1) as f64 / *count as f64) + value / *count as f64
                } else {
                    *total + value
                };
            }
        }
    }
    groups
        .into_iter()
        .map(|(label, values, date)| Point {
            key: Some(ReportPointKey::Group {
                field,
                label: label.clone(),
            }),
            label,
            values: values
                .into_iter()
                .map(|(value, count)| (count > 0 && value.is_finite()).then_some(value))
                .collect(),
            date,
        })
        .collect()
}

pub(super) fn axis_value(value: f64) -> String {
    if value.abs() >= 100_000.0 || (value != 0.0 && value.abs() < 0.01) {
        format!("{value:.2e}")
    } else {
        format!("{value:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_string()
    }
}

fn tick_mark(out: &mut Drawing, [x, y]: [f32; 2], [dx, dy]: [f32; 2], mark: ReportTickMark) {
    let (inside, outside) = match mark {
        ReportTickMark::None => return,
        ReportTickMark::Inside => (1.0, 0.0),
        ReportTickMark::Outside => (0.0, 1.0),
        ReportTickMark::Cross => (1.0, 1.0),
    };
    out.line(
        [x - dx * inside, y - dy * inside],
        [x + dx * outside, y + dy * outside],
        0.5,
        TICK_INK,
    );
}

fn label_clear_of_axes(drawing: &Drawing, label: BoxRect, area: BoxRect) -> BoxRect {
    let blockers = drawing.0.iter().filter_map(|mark| match mark {
        Mark::Text {
            x,
            top,
            width,
            size,
            ..
        } => Some(BoxRect {
            x: *x,
            y: *top,
            width: *width,
            height: *size + 1.0,
        }),
        _ => None,
    });
    let overlaps = |a: BoxRect, b: BoxRect| {
        a.x < b.x + b.width + 1.0
            && b.x < a.x + a.width + 1.0
            && a.y < b.y + b.height
            && b.y < a.y + a.height
    };
    let (left, right) = blockers
        .clone()
        .filter(|&other| overlaps(label, other))
        .fold((label.x, label.x), |(left, right), other| {
            (
                left.min(other.x - label.width - 2.0),
                right.max(other.x + other.width + 2.0),
            )
        });
    if left == right {
        return label;
    }
    let options = [
        BoxRect { x: left, ..label },
        BoxRect { x: right, ..label },
        BoxRect {
            y: label.y + label.height + 1.0,
            ..label
        },
        BoxRect {
            y: label.y - label.height - 1.0,
            ..label
        },
    ];
    options
        .into_iter()
        .filter(|&candidate| {
            candidate.x >= area.x
                && candidate.x + candidate.width <= area.x + area.width
                && candidate.y >= area.y
                && candidate.y + candidate.height <= area.y + area.height
                && blockers.clone().all(|other| !overlaps(candidate, other))
        })
        .min_by(|a, b| {
            let distance =
                |rect: &BoxRect| (rect.x - label.x).abs() + (rect.y - label.y).abs() * 2.0;
            distance(a).total_cmp(&distance(b))
        })
        .unwrap_or(label)
}

fn bar_chart(
    out: &mut Drawing,
    span: PlotSpan<'_>,
    points: &[PlotRow<'_>],
    series: PlottedSeries<'_>,
    scale: &Scale,
    stacked: bool,
    elements: ReportChartElements,
) {
    let PlottedSeries {
        colors,
        formats,
        names,
        ..
    } = series;
    let PlotSpan {
        rect: chart,
        categories,
    } = span;
    let category_axis = elements.category_axis;
    let axis = elements.value_axis;
    let category = CategoryLine::new(scale, axis, category_axis.labels);
    let labels = if category.labels == Labels::Hidden {
        0.0
    } else {
        (chart.width * 0.32).min(112.0)
    };
    let format = elements.data_label_format;
    let position_labels = format.position.for_style(ReportChart::Bar);
    let axis_width = chart.width - labels;
    let axis_start = chart.x
        + if category.labels == Labels::High {
            0.0
        } else {
            labels
        };
    let label_room = if series.shows_labels(elements.data_labels)
        && position_labels == ReportDataLabelPosition::OutsideEnd
    {
        points
            .iter()
            .flat_map(|row| {
                row.bands
                    .iter()
                    .zip(names)
                    .zip(formats)
                    .filter_map(|((band, name), series)| {
                        if !series.shows_data_labels(elements.data_labels) {
                            return None;
                        }
                        let band = band.as_ref()?;
                        Label::new(
                            format,
                            ReportChart::Bar,
                            row.name,
                            name,
                            || scale.contribution(band.contribution),
                            None,
                        )
                        .map(|label| label.width + 3.0)
                    })
            })
            .fold(0.0_f32, f32::max)
            .min(axis_width * 0.19)
    } else {
        0.0
    };
    let plot = axis_width - 2.0 * label_room;
    let start = axis_start + label_room;
    let position = categories.axis_position(category_axis.value_crossing, 1.0);
    let top_values = position <= 0.005;
    let padding = if elements.axes { 13.0 } else { 0.0 };
    let top = chart.y + if top_values { padding } else { 0.0 };
    let plot_height = if categories.dated() {
        chart.height - padding
    } else {
        (chart.height - padding).min(49.0 * points.len() as f32)
    };
    let bottom = top + plot_height;
    out.plot_fill(
        FillPath::Rect(BoxRect {
            x: start,
            y: top,
            width: plot,
            height: plot_height,
        }),
        None,
    );
    let axis_y = top + (bottom - top) * position;
    let tick_direction = if top_values { -1.0 } else { 1.0 };
    let category_x = start + category.position * plot;
    let mut overlay = Drawing::default();
    let category_stroke = category.color(elements.axes);
    if category.explicit {
        overlay.line(
            [category_x, top],
            [category_x, bottom],
            1.0,
            category_stroke,
        );
    } else {
        out.line(
            [category_x, top],
            [category_x, bottom],
            1.0,
            category_stroke,
        );
    }
    if elements.axes && categories.moves_axis(category_axis.value_crossing) {
        overlay.line([start, axis_y], [start + plot, axis_y], 1.0, TICK_INK);
    }
    if elements.axes || elements.gridlines {
        let label_width = scale
            .ticks(10)
            .map(|value| report_text_width(&scale.label(value, elements.value_axis), 8.0))
            .fold(0.0_f32, f32::max);
        let limit = ((plot / (label_width + 10.0)) as u8).clamp(1, 10);
        if elements.axes {
            let minor_limit = (plot / 7.0).clamp(1.0, 100.0) as u8;
            for value in scale.minor_ticks(axis, limit, minor_limit) {
                let x = start + plot * scale.position(value);
                tick_mark(
                    &mut overlay,
                    [x, axis_y],
                    [0.0, 1.5 * tick_direction],
                    axis.minor_ticks,
                );
            }
        }
        for value in scale.ticks(limit) {
            let x = start + plot * scale.position(value);
            if elements.gridlines {
                out.line([x, top], [x, bottom], 0.5, LINE);
            }
            if elements.axes {
                let label = scale.label(value, elements.value_axis);
                let width = (report_text_width(&label, 8.0) + 0.2).min(plot);
                let left = (x - width * 0.5).clamp(chart.x, chart.x + chart.width - width);
                let label_y = if top_values {
                    axis_y - 11.0
                } else {
                    (axis_y + 3.0).min(chart.y + chart.height - 9.0)
                };
                if position > 0.005 && position < 0.995 {
                    overlay.fill(left - 1.0, label_y, width + 2.0, 9.0, WHITE);
                }
                overlay.text(left, label_y, width, 8.0, MUTED, label);
                tick_mark(
                    &mut overlay,
                    [x, axis_y],
                    [0.0, 2.0 * tick_direction],
                    axis.major_ticks,
                );
            }
        }
    }
    let label_area = BoxRect {
        x: axis_start,
        y: top,
        width: axis_width,
        height: plot_height,
    };
    let bands = if stacked { 1.0 } else { colors.len() as f32 };
    for (index, row) in points.iter().enumerate() {
        let slot = categories.slot(index);
        if !slot.visible {
            continue;
        }
        let row_height = plot_height * slot.width;
        let y = top + plot_height * slot.start;
        let padding = if categories.dated() {
            (row_height * 0.08).min(1.0)
        } else {
            1.0
        };
        let band = (row_height - 4.0 * padding) / bands;
        if elements.axes && !categories.dated() {
            let next = category.labels == Labels::Near;
            let direction = if category.labels == Labels::High {
                1.0
            } else {
                -1.0
            };
            if index % usize::from(category_axis.tick_interval.get()) == 0 {
                tick_mark(
                    &mut overlay,
                    [category_x, y + row_height * 0.5],
                    [2.0 * direction, 0.0],
                    category_axis.ticks,
                );
            }
            if category.labels != Labels::Hidden
                && index % usize::from(category_axis.label_interval.get()) == 0
            {
                let width = (report_text_width(row.name, 9.0) + 0.25).min(labels - 5.0);
                let x = match category.labels {
                    Labels::Near => (category_x - width - 4.0).max(chart.x),
                    Labels::High => axis_start + axis_width + 4.0,
                    _ => chart.x,
                };
                let label = BoxRect {
                    x,
                    y: y + 1.0,
                    width,
                    height: 10.0,
                };
                let label = if next {
                    let label = label_clear_of_axes(
                        &overlay,
                        label,
                        BoxRect {
                            y,
                            height: row_height,
                            ..chart
                        },
                    );
                    overlay.fill(
                        label.x - 1.0,
                        label.y,
                        label.width + 2.0,
                        label.height,
                        WHITE,
                    );
                    label
                } else {
                    label
                };
                overlay.text(label.x, label.y, width, 9.0, INK, row.name);
            }
        }
        for (column, values) in row.bands.iter().enumerate() {
            if let Some(values) = values.filter(|values| scale.plottable(values.tip)) {
                let end = start + scale.position(values.tip) * plot;
                let start = start + scale.position(values.base) * plot;
                if start == end {
                    continue;
                }
                let bar_top = y + padding + if stacked { 0.0 } else { band * column as f32 };
                let rect = BoxRect {
                    x: start.min(end),
                    y: bar_top,
                    width: (end - start).abs().max(0.4),
                    height: (band - padding).max(if categories.dated() { 0.3 } else { 1.0 }),
                };
                let Some(rect) = categories.clip_rect(rect, [top, bottom], true) else {
                    continue;
                };
                points::bar(out, series.point(column, row), rect, colors[column]);
                if formats[column].shows_data_labels(elements.data_labels)
                    && let Some(label) = out.2.label(
                        format,
                        ReportChart::Bar,
                        series.point(column, row),
                        || scale.contribution(values.contribution),
                        None,
                    )
                {
                    let direction = Direction::bar(start, end);
                    let placement =
                        label.segment(rect, label_area, direction, position_labels, false);
                    out.2
                        .place(&label, direction.tip(rect), placement, format, None, None);
                }
            }
        }
    }
    if elements.axes && categories.dated() {
        let direction = if category.labels == Labels::High {
            1.0
        } else {
            -1.0
        };
        if category_axis.ticks != ReportTickMark::None {
            for (position, _) in
                categories.ticks(category_axis.tick_interval, (plot_height / 5.0) as usize)
            {
                tick_mark(
                    &mut overlay,
                    [category_x, top + position * plot_height],
                    [2.0 * direction, 0.0],
                    category_axis.ticks,
                );
            }
        }
        if category.labels != Labels::Hidden {
            for (position, name) in
                categories.ticks(category_axis.label_interval, (plot_height / 14.0) as usize)
            {
                let width = (report_text_width(&name, 9.0) + 0.25).min(labels - 5.0);
                let x = match category.labels {
                    Labels::Near => (category_x - width - 4.0).max(chart.x),
                    Labels::High => axis_start + axis_width + 4.0,
                    _ => chart.x,
                };
                let y = top + plot_height * position - 4.0;
                if category.labels == Labels::Near {
                    overlay.fill(x - 1.0, y, width + 2.0, 10.0, WHITE);
                }
                overlay.text(x, y, width, 9.0, INK, name);
            }
        }
    }
    out.0.extend(overlay.0);
}

pub(super) fn cartesian_chart(out: &mut Drawing, chart: BoxRect, series: CartesianChart<'_>) {
    let order = series
        .elements
        .category_axis
        .reverse
        .then(|| series.points.iter().rev().cloned().collect::<Vec<_>>());
    let series = CartesianChart {
        points: order.as_deref().unwrap_or(series.points),
        ..series
    };
    let categories = CategoryGeometry::new(series.points, series.elements.category_axis);
    let titles = titles::Layout::new(chart, series);
    let chart = titles.body;
    if chart.height < 26.0 || chart.width < 24.0 {
        out.text(
            titles.outer.x,
            titles.outer.y,
            titles.outer.width,
            11.0,
            MUTED,
            if chart.height < 26.0 {
                "Chart needs more height"
            } else {
                "Chart needs more width"
            },
        );
        return;
    }
    let CartesianChart {
        points,
        colors,
        names,
        percentage_source,
        style,
        mut elements,
        combo,
        ..
    } = series;
    let mut plot = chart;
    let table = if elements.data_table {
        let layout = table::Layout::for_chart(chart, points, names, elements.table_format);
        if let Some(table) = &layout {
            plot.height -= table.height + 3.0;
        } else {
            plot.height -= 13.0;
            table::fit_notice(out, plot);
            if plot.height < 20.0 {
                return;
            }
        }
        layout
    } else {
        None
    };
    titles.draw(out, plot.height);
    if let Some(formats) = combo {
        combo::draw(
            out,
            PlotSpan {
                rect: plot,
                categories: &categories,
            },
            series,
            formats,
            table,
        );
        return;
    }
    let plotted = stack::rows(points, style);
    let (low, high) = stack::range(&plotted, style, percentage_source);
    elements.value_axis = elements.axis(style);
    let mut log_data = stack::LogData::default();
    if let Some(base) = elements.value_axis.log_base {
        log_data.add(&plotted);
        log_notice(out, &mut plot, log_data.caption(base.get()));
    }
    let scale = Scale::for_plot(
        low,
        high,
        if style.horizontal() || plot.height >= 85.0 {
            5
        } else {
            3
        },
        elements.value_axis,
        log_data.positive,
    )
    .with_percentage(style.normalized());
    if style.three_dimensional() {
        depth::draw(
            out,
            PlotSpan {
                rect: plot,
                categories: &categories,
            },
            series,
            &plotted,
            &scale,
            table,
        );
        return;
    }
    if style.horizontal() {
        bar_chart(
            out,
            PlotSpan {
                rect: plot,
                categories: &categories,
            },
            &plotted,
            series.plotted_series(),
            &scale,
            style.stacked(),
            elements,
        );
        if let Some(table) = table {
            let cells = BoxRect {
                x: plot.x + table.stub,
                width: plot.width - table.stub,
                ..plot
            };
            table.draw(out, chart.x, cells, series);
        }
        return;
    }
    let label_area = plot;
    if !style.trend() {
        plot = label_headroom(plot, elements, series.plotted_series());
    }
    let mut axis_layout = vertical_plot(
        out,
        plot,
        [Some((&scale, elements.value_axis)), None],
        elements,
        table.as_ref().map_or(0.0, |t| t.stub),
        &categories,
    );
    let plot = axis_layout.rect;
    let span = PlotSpan {
        rect: plot,
        categories: &categories,
    };
    if let Some(table) = &table {
        table.draw(out, chart.x, plot, series);
    }
    if style.area() {
        area::fill(out, span, &plotted, series.plotted_series(), &scale);
    }
    if style.trend() {
        line_chart(
            out,
            span,
            &plotted,
            series.plotted_series(),
            &scale,
            elements,
            false,
        );
    } else {
        column_chart(
            out,
            span,
            &plotted,
            series.plotted_series(),
            &scale,
            ColumnSlots {
                first: 0,
                count: if style.stacked() { 1 } else { colors.len() },
                stacked: style.stacked(),
                leading_labels: false,
                label_area,
            },
            elements,
        );
    }
    if elements.axes {
        axis_layout.category_labels(points, &categories, elements.category_axis, table.is_some());
    }
    out.0.extend(axis_layout.overlay.0);
}

fn label_headroom(
    mut plot: BoxRect,
    elements: ReportChartElements,
    series: PlottedSeries<'_>,
) -> BoxRect {
    if series.shows_labels(elements.data_labels)
        && elements.data_label_format.position == ReportDataLabelPosition::OutsideEnd
    {
        let reserve = labels::vertical_inset(elements.data_label_format, plot);
        plot.y += reserve;
        plot.height -= reserve;
    }
    plot
}

fn log_notice(out: &mut Drawing, plot: &mut BoxRect, notice: String) {
    if !notice.is_empty() && plot.height >= 37.0 {
        out.text(plot.x, plot.y, plot.width, 9.0, MUTED, notice);
        plot.y += 12.0;
        plot.height -= 12.0;
    }
}

#[derive(Clone, Copy)]
struct ColumnSlots {
    first: usize,
    count: usize,
    stacked: bool,
    leading_labels: bool,
    label_area: BoxRect,
}

fn column_chart(
    out: &mut Drawing,
    span: PlotSpan<'_>,
    points: &[PlotRow<'_>],
    series: PlottedSeries<'_>,
    scale: &Scale,
    slots: ColumnSlots,
    elements: ReportChartElements,
) {
    let PlottedSeries {
        colors, formats, ..
    } = series;
    let PlotSpan {
        rect: chart,
        categories,
    } = span;
    let height = chart.height - 13.0;
    let bottom = chart.y + height;
    let format = elements.data_label_format;
    let position = format.position.for_style(ReportChart::Column);
    for (index, row) in points.iter().enumerate() {
        let slot = categories.slot(index);
        if !slot.visible {
            continue;
        }
        let x = chart.x + slot.start * chart.width;
        let slot = slot.width * chart.width;
        let inset = if categories.dated() {
            (slot * 0.12).min(3.0)
        } else {
            3.0
        };
        let band = (slot - 2.0 * inset) / slots.count as f32;
        for (column, values) in row.bands.iter().enumerate() {
            if let Some(values) = values.filter(|values| scale.plottable(values.tip)) {
                let start = bottom - scale.position(values.base) * height;
                let y = bottom - scale.position(values.tip) * height;
                if start == y {
                    continue;
                }
                let rect = BoxRect {
                    x: x + inset
                        + (slots.first + if slots.stacked { 0 } else { column }) as f32 * band,
                    y: start.min(y),
                    width: if categories.dated() {
                        (band * 0.9).max(0.3)
                    } else {
                        (band - 1.0).max(1.0)
                    },
                    height: (start - y).abs().max(0.4),
                };
                let Some(rect) =
                    categories.clip_rect(rect, [chart.x, chart.x + chart.width], false)
                else {
                    continue;
                };
                points::bar(out, series.point(column, row), rect, colors[column]);
                if formats[column].shows_data_labels(elements.data_labels)
                    && let Some(label) = out.2.label(
                        format,
                        ReportChart::Column,
                        series.point(column, row),
                        || scale.contribution(values.contribution),
                        None,
                    )
                {
                    let direction = Direction::column(start, y);
                    let placement = label.segment(
                        rect,
                        slots.label_area,
                        direction,
                        position,
                        slots.leading_labels,
                    );
                    out.2
                        .place(&label, direction.tip(rect), placement, format, None, None);
                }
            }
        }
    }
}

fn trend_segment(
    scale: &Scale,
    categories: &CategoryGeometry,
    [first_x, second_x]: [f32; 2],
    [first_y, second_y]: [f64; 2],
    bounds: [f32; 2],
    bottom: f32,
    height: f32,
) -> Option<[[f32; 2]; 2]> {
    let ends = scale.clip_segment(first_y, second_y)?;
    let [from, to] = ends.map(|(t, value)| {
        [
            first_x + (second_x - first_x) * t,
            bottom - scale.position(value) * height,
        ]
    });
    let window = categories.segment_window([from[0], to[0]], bounds)?;
    if window == [0.0, 1.0] {
        return Some([from, to]);
    }
    Some(window.map(|t| {
        let [first, last] = [from[0], to[0]].map(f64::from);
        [
            (first + (last - first) * t).clamp(f64::from(bounds[0]), f64::from(bounds[1])) as f32,
            (f64::from(from[1]) + f64::from(to[1] - from[1]) * t) as f32,
        ]
    }))
}

fn line_chart(
    out: &mut Drawing,
    span: PlotSpan<'_>,
    points: &[PlotRow<'_>],
    series: PlottedSeries<'_>,
    scale: &Scale,
    elements: ReportChartElements,
    label_backdrop: bool,
) {
    let PlottedSeries {
        colors, formats, ..
    } = series;
    let PlotSpan {
        rect: chart,
        categories,
    } = span;
    let height = chart.height - 13.0;
    let bottom = chart.y + height;
    let label_format = elements.data_label_format;
    let mut previous = vec![None; colors.len()];
    let mut phases = vec![0.0; colors.len()];
    let mut previous_x = chart.x;
    let bounds = [chart.x, chart.x + chart.width];
    for (index, row) in points.iter().enumerate() {
        let lane = categories.slot(index);
        let x = chart.x + lane.start * chart.width;
        let slot = lane.width * chart.width;
        let midpoint = chart.x + lane.center() * chart.width;
        let mut labels = Vec::new();
        for (index, (band, previous)) in row.bands.iter().zip(&mut previous).enumerate() {
            let format = formats[index];
            let color = colors[index];
            if let Some(band) = band {
                if let Some(prior) = *previous
                    && let Some([from, to]) = trend_segment(
                        scale,
                        categories,
                        [previous_x, midpoint],
                        [prior, band.tip],
                        bounds,
                        bottom,
                        height,
                    )
                {
                    let start = out.0.len();
                    style::line(out, from, to, color, format, &mut phases[index]);
                    out.4.shadow(start, &out.0);
                }
                if lane.visible && scale.contains(band.tip) {
                    let y = bottom - scale.position(band.tip) * height;
                    style::point_marker(
                        out,
                        series.point(index, row),
                        [midpoint, y],
                        color,
                        format,
                        categories.clips().then_some(bounds),
                    );
                    if format.shows_data_labels(elements.data_labels)
                        && let Some(label) = out.2.label(
                            label_format,
                            ReportChart::Line,
                            series.point(index, row),
                            || scale.contribution(band.contribution),
                            None,
                        )
                    {
                        let anchor = [midpoint, y];
                        if label.is_moved() {
                            out.2.place(
                                &label,
                                anchor,
                                None,
                                label_format,
                                label_backdrop.then_some(WHITE),
                                None,
                            );
                        } else if !labels.iter().any(|&(prior, ref previous, _)| {
                            prior == y && label.same_text(previous)
                        }) {
                            labels.push((y, label, color));
                        }
                    }
                }
            } else {
                phases[index] = 0.0;
            }
            *previous = band.map(|band| band.tip);
        }
        if !labels.is_empty()
            && let Some(rect) = categories.clip_rect(
                BoxRect {
                    x,
                    width: slot,
                    height,
                    ..chart
                },
                bounds,
                false,
            )
        {
            trend_labels(
                &mut out.2,
                rect,
                midpoint,
                labels,
                label_format,
                label_backdrop,
            );
        }
        previous_x = midpoint;
    }
}

fn trend_labels(
    annotations: &mut labels::Layer,
    slot: BoxRect,
    marker_x: f32,
    mut labels: Vec<(f32, Label, Rgb)>,
    format: ReportDataLabelFormat,
    backdrop: bool,
) {
    if slot.width < f32::from(format.font_size(ReportChart::Line)) + 4.0 {
        for (marker, label, _) in labels {
            annotations.place(
                &label,
                [marker_x, marker],
                None,
                format,
                backdrop.then_some(WHITE),
                None,
            );
        }
        return;
    }
    labels.sort_by(|first, second| first.0.total_cmp(&second.0));
    let position = format.position.for_style(ReportChart::Line);
    let mut remaining = 0.0;
    labels.retain(|(_, label, _)| {
        let fits = remaining + label.height + 3.0 <= slot.height;
        if fits {
            remaining += label.height + 3.0;
        }
        fits
    });
    let bottom = slot.y + slot.height;
    let mut next = slot.y;
    for (marker, label, color) in labels {
        let last = (bottom - remaining).max(next);
        let top = match position {
            ReportDataLabelPosition::Below => marker + 4.0,
            ReportDataLabelPosition::Left
            | ReportDataLabelPosition::Right
            | ReportDataLabelPosition::Center => marker - label.height * 0.5,
            _ => marker - label.height - 5.0,
        }
        .clamp(next, last);
        let space = if matches!(
            position,
            ReportDataLabelPosition::Left | ReportDataLabelPosition::Right
        ) {
            slot.width * 0.5 - 5.0
        } else {
            slot.width - 4.0
        };
        let width = label.width.min(space);
        let centered = slot.x + (slot.width - width) * 0.5;
        let x = match position {
            ReportDataLabelPosition::Left => slot.x + slot.width * 0.5 - width - 3.0,
            ReportDataLabelPosition::Right => slot.x + slot.width * 0.5 + 3.0,
            ReportDataLabelPosition::Automatic if backdrop => {
                (slot.x + slot.width * 0.5 + 4.0).min(slot.x + slot.width - width - 2.0)
            }
            _ => centered,
        };
        let advance = label.height + 3.0;
        let candidate = label.rect(x, top, width);
        let placed = [
            [0.0, 0.0],
            [0.0, -advance],
            [0.0, advance],
            [width + 3.0, 0.0],
            [-width - 3.0, 0.0],
        ]
        .into_iter()
        .any(|[dx, dy]| {
            let rect = BoxRect {
                x: candidate.x + dx,
                y: candidate.y + dy,
                ..candidate
            };
            labels::contains(slot, rect)
                && annotations.place(
                    &label,
                    [marker_x, marker],
                    Some((rect, color)),
                    format,
                    backdrop.then_some(WHITE),
                    None,
                )
        });
        if !placed {
            annotations.place(
                &label,
                [marker_x, marker],
                None,
                format,
                backdrop.then_some(WHITE),
                None,
            );
        }
        remaining -= advance;
        next = top + advance;
    }
}

struct VerticalPlot {
    rect: BoxRect,
    overlay: Drawing,
    category: CategoryLine,
    top_labels: bool,
}

impl VerticalPlot {
    fn category_labels(
        &mut self,
        points: &[Point],
        geometry: &CategoryGeometry,
        axis: ReportCategoryAxis,
        table: bool,
    ) {
        let plot = self.rect;
        let height = plot.height - 13.0;
        let crossing_y = self.category.vertical_y(plot.y, height);
        let slot = plot.width / points.len() as f32;
        let top = match self.category.labels {
            Labels::High => plot.y - if self.top_labels { 11.0 } else { 0.0 },
            Labels::Low | Labels::Hidden => plot.y + height + 2.0,
            Labels::Near => (crossing_y + 2.0).min(plot.y + height + 2.0),
        };
        let direction = if self.category.labels == Labels::High {
            -1.0
        } else {
            1.0
        };
        if geometry.dated() {
            if axis.ticks != ReportTickMark::None {
                for (position, _) in geometry.ticks(axis.tick_interval, (plot.width / 7.0) as usize)
                {
                    tick_mark(
                        &mut self.overlay,
                        [plot.x + position * plot.width, crossing_y],
                        [0.0, 2.0 * direction],
                        axis.ticks,
                    );
                }
            }
            if self.category.labels != Labels::Hidden {
                for (position, name) in
                    geometry.ticks(axis.label_interval, (plot.width / 62.0) as usize)
                {
                    let width = (report_text_width(&name, 9.0) + 0.4).min(plot.width);
                    let x = (plot.x + position * plot.width - width * 0.5)
                        .clamp(plot.x, plot.x + plot.width - width);
                    self.draw_category_label(
                        &name,
                        BoxRect {
                            x,
                            y: top,
                            width,
                            height: 10.0,
                        },
                        plot,
                    );
                }
            }
            return;
        }
        for (index, point) in points.iter().enumerate() {
            let name = &point.label;
            let left = plot.x + index as f32 * slot;
            if index % usize::from(axis.tick_interval.get()) == 0 {
                tick_mark(
                    &mut self.overlay,
                    [left + slot * 0.5, crossing_y],
                    [0.0, 2.0 * direction],
                    axis.ticks,
                );
            }
            if table
                || self.category.labels == Labels::Hidden
                || index % usize::from(axis.label_interval.get()) != 0
            {
                continue;
            }
            let width = (report_text_width(name, 9.0) + 0.25).min(slot - 6.0);
            if width <= 0.0 {
                continue;
            }
            let x = left + (slot - width) * 0.5;
            self.draw_category_label(
                name,
                BoxRect {
                    x,
                    y: top,
                    width,
                    height: 10.0,
                },
                BoxRect {
                    x: left + 3.0,
                    width: slot - 6.0,
                    ..plot
                },
            );
        }
    }

    fn draw_category_label(&mut self, name: &str, label: BoxRect, lane: BoxRect) {
        let label = if self.category.labels == Labels::Near {
            let label = label_clear_of_axes(&self.overlay, label, lane);
            self.overlay.fill(
                label.x - 1.0,
                label.y,
                label.width + 2.0,
                label.height,
                WHITE,
            );
            label
        } else {
            label
        };
        self.overlay
            .text(label.x, label.y, label.width, 9.0, INK, name);
    }
}

fn vertical_plot(
    out: &mut Drawing,
    mut chart: BoxRect,
    axes: [Option<(&Scale, ReportValueAxis)>; 2],
    elements: ReportChartElements,
    minimum_gutter: f32,
    categories: &CategoryGeometry,
) -> VerticalPlot {
    let mut overlay = Drawing::default();
    let main = usize::from(axes[0].is_none());
    let (scale, format) = axes[main].expect("Cartesian charts have a value axis");
    let settings = elements.category_axis;
    let category = CategoryLine::new(scale, format, settings.labels);
    let top_labels = elements.axes
        && (minimum_gutter == 0.0 || categories.dated())
        && category.labels == Labels::High
        && chart.height >= 29.0;
    if top_labels {
        chart.y += 13.0;
        chart.height -= 13.0;
    }
    let height = (chart.height - 13.0).max(1.0);
    let limit = ((height / 10.0) as u8).clamp(1, 24);
    let ticks = axes.map(|axis| {
        axis.map(|(scale, format)| {
            scale
                .ticks(limit)
                .map(|value| (scale.position(value), scale.label(value, format)))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
    });
    let widths = ticks.each_ref().map(|ticks| {
        if elements.axes && !ticks.is_empty() {
            ticks
                .iter()
                .map(|(_, label)| report_text_width(label, 8.0) + 0.5)
                .fold(0.0_f32, f32::max)
                .min(chart.width * if axes[1].is_some() { 0.28 } else { 0.3 })
                + 6.0
        } else {
            0.0
        }
    });
    let mut positions = [0.0, 1.0];
    positions[main] = categories.axis_position(settings.value_crossing, positions[main]);
    let directions = if positions[main] >= 0.5
        && !(main == 0 && axes[1].is_some() && positions[main] >= 0.995)
    {
        [1.0, 1.0]
    } else {
        [-1.0, if main == 1 { -1.0 } else { 1.0 }]
    };
    let mut gutters = [minimum_gutter, 0.0_f32];
    for (direction, width) in directions.into_iter().zip(widths) {
        let side = usize::from(direction > 0.0);
        gutters[side] = gutters[side].max(width);
    }
    let [left, right] = gutters;
    let plot = BoxRect {
        x: chart.x + left,
        width: (chart.width - left - right).max(1.0),
        ..chart
    };
    out.plot_fill(FillPath::Rect(BoxRect { height, ..plot }), None);
    let right_edge = plot.x + plot.width;
    let line_y = category.vertical_y(plot.y, height);
    if category.explicit {
        overlay.line(
            [plot.x, line_y],
            [right_edge, line_y],
            1.0,
            category.color(elements.axes),
        );
    } else {
        out.line([plot.x, line_y], [right_edge, line_y], 1.0, LINE);
    }
    for (side, ticks) in ticks.into_iter().enumerate() {
        let Some((scale, format)) = axes[side] else {
            continue;
        };
        if side != main && !format.category_crossing.is_automatic() {
            let secondary = CategoryLine::new(scale, format, settings.labels);
            let y = secondary.vertical_y(plot.y, height);
            if (y - line_y).abs() > 1.0 {
                overlay.line(
                    [plot.x, y],
                    [right_edge, y],
                    0.7,
                    secondary.color(elements.axes),
                );
            }
        }
        let position = positions[side];
        let edge = plot.x + plot.width * position;
        let direction = directions[side];
        let moved = side == main && categories.moves_axis(settings.value_crossing);
        if elements.axes {
            if moved {
                overlay.line([edge, plot.y], [edge, plot.y + height], 1.0, TICK_INK);
            }
            let minor_limit = (height / 5.0).clamp(1.0, 100.0) as u8;
            for value in scale.minor_ticks(format, limit, minor_limit) {
                let y = chart.y + height * (1.0 - scale.position(value));
                tick_mark(
                    &mut overlay,
                    [edge, y],
                    [direction * 1.5, 0.0],
                    format.minor_ticks,
                );
            }
        }
        for (position, label) in ticks {
            let y = chart.y + height * (1.0 - position);
            if elements.axes {
                let width = (widths[side] - 6.0).min(report_text_width(&label, 8.0) + 0.2);
                let x = if direction < 0.0 {
                    edge - width - 5.0
                } else {
                    edge + 5.0
                };
                if moved && positions[side] > 0.005 && positions[side] < 0.995 {
                    overlay.fill(x - 1.0, y - 4.0, width + 2.0, 9.0, WHITE);
                }
                overlay.text(x, y - 4.0, width, 8.0, MUTED, label);
                tick_mark(
                    &mut overlay,
                    [edge, y],
                    [direction * 3.0, 0.0],
                    format.major_ticks,
                );
            }
            if elements.gridlines && side == main {
                out.line([plot.x, y], [right_edge, y], 0.5, LINE);
            }
        }
    }
    VerticalPlot {
        rect: plot,
        overlay,
        category,
        top_labels,
    }
}
