mod trend;

use super::{
    BoxRect, CartesianChart, CategoryGeometry, CategoryLine, Drawing, INK, LINE, Labels, MUTED,
    PlotRow, PlotSpan, Rgb, Scale, TICK_INK, WHITE, labels, points, report_text_width, table,
    tick_mark,
};
use crate::reports::design::FillPath;
use jacaplan_core::report::{
    ReportChart, ReportChartDepth, ReportChartFill, ReportDataLabelPosition, ReportTickMark,
};
use labels::{Direction, PointLabel};

const TICK_SIZE: f32 = 8.0;
const BACK: Rgb = [246, 249, 251];
const FLOOR: Rgb = [232, 239, 243];

struct View {
    size: [f32; 3],
    yaw: (f32, f32),
    elevation: (f32, f32),
    origin: [f32; 2],
    scale: [f32; 2],
}

impl View {
    fn new(rect: BoxRect, format: ReportChartDepth, depth_axis: bool) -> Self {
        let depth = rect.width.min(rect.height)
            * if depth_axis { 0.52 } else { 0.19 }
            * f32::from(format.depth_percent)
            / 100.0;
        let yaw = f32::from(format.rotation).to_radians().sin_cos();
        let elevation = f32::from(format.elevation).to_radians().sin_cos();
        let x_depth = depth * yaw.0;
        let y_depth = depth * elevation.0;
        // Keep the value and category axes square in the chart's front plane.
        let scale = [
            rect.width / (rect.width * yaw.1 + x_depth.abs()),
            rect.height / (rect.height * elevation.1 + y_depth),
        ];
        Self {
            size: [rect.width, rect.height, depth],
            yaw,
            elevation,
            origin: [
                rect.x - x_depth.min(0.0) * scale[0],
                rect.y + y_depth * scale[1],
            ],
            scale,
        }
    }

    fn point(&self, [x, y, z]: [f32; 3]) -> [f32; 2] {
        let (sin_yaw, cos_yaw) = self.yaw;
        let (sin_elevation, cos_elevation) = self.elevation;
        [
            self.origin[0] + (x * cos_yaw + z * sin_yaw) * self.scale[0],
            self.origin[1] + (y * cos_elevation - z * sin_elevation) * self.scale[1],
        ]
    }

    fn line(&self, out: &mut Drawing, from: [f32; 3], to: [f32; 3], width: f32) {
        out.line(self.point(from), self.point(to), width, LINE);
    }

    // Keep vertex winding consistent for the GPU canvas and the raster and PDF renderers.
    fn face_points(&self, corners: [[f32; 3]; 4]) -> Option<Vec<[f32; 2]>> {
        let mut points = corners.map(|point| self.point(point));
        let [a, b, c, d] = points;
        let cross = |b: [f32; 2], c: [f32; 2]| {
            (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
        };
        let winding = cross(b, c) + cross(c, d);
        if winding.abs() < 0.001 {
            return None;
        }
        if winding < 0.0 {
            points.reverse();
        }
        let mut points = points.to_vec();
        points.dedup();
        if points.first() == points.last() {
            points.pop();
        }
        Some(points)
    }

    fn face(&self, out: &mut Drawing, corners: [[f32; 3]; 4], color: Rgb) {
        if let Some(path) = self.face_points(corners) {
            points::polygon(out, path, Some(color), None);
        }
    }

    fn floor(&self, out: &mut Drawing, floor: f32) {
        let [w, h, d] = self.size;
        if let Some(back) = self.face_points([[0.0, 0.0, d], [w, 0.0, d], [w, h, d], [0.0, h, d]]) {
            out.plot_fill(FillPath::Polygon(back), Some(BACK));
        }
        let y = h * floor;
        self.face(
            out,
            [[0.0, y, 0.0], [w, y, 0.0], [w, y, d], [0.0, y, d]],
            FLOOR,
        );
        self.line(out, [0.0, y, d], [w, y, d], 0.5);
        self.line(out, [0.0, y, 0.0], [0.0, y, d], 0.5);
        self.line(out, [w, y, 0.0], [w, y, d], 0.5);
    }

    fn category_line(&self, out: &mut Drawing, line: CategoryLine, horizontal: bool, axes: bool) {
        let [w, h, _] = self.size;
        let points = if horizontal {
            let x = w * line.position;
            [[x, 0.0, 0.0], [x, h, 0.0]]
        } else {
            let y = line.vertical_y(0.0, h);
            [[0.0, y, 0.0], [w, y, 0.0]]
        };
        let [from, to] = points.map(|point| self.point(point));
        out.line(
            from,
            to,
            if line.explicit { 1.0 } else { 0.7 },
            if line.explicit && axes {
                TICK_INK
            } else {
                LINE
            },
        );
    }

    fn gridline(&self, out: &mut Drawing, position: f32, horizontal: bool) {
        let [w, h, d] = self.size;
        if horizontal {
            let x = w * position;
            self.line(out, [x, 0.0, d], [x, h, d], 0.5);
            self.line(out, [x, h, d], [x, h, 0.0], 0.5);
        } else {
            let y = h * (1.0 - position);
            self.line(out, [0.0, y, d], [w, y, d], 0.5);
        }
    }

    fn front_width(&self) -> f32 {
        self.size[0] * self.yaw.1 * self.scale[0]
    }
}

struct Prism {
    low: [f32; 3],
    high: [f32; 3],
    series: usize,
    category: usize,
    direction: Direction,
    contribution: f64,
    top: bool,
    side: bool,
}

impl Prism {
    fn draw(&self, out: &mut Drawing, view: &View, point: PointLabel<'_>, color: Rgb) {
        let [x, y, z] = self.low;
        let [right, bottom, back] = self.high;
        let format = out.4.format(point);
        let fill = format.fill_color(color);
        let outline = out
            .4
            .outline(fill.unwrap_or(color), format.outline, format.hide_outline);
        let start = out.0.len();
        let edge = if view.yaw.0 >= 0.0 { right } else { x };
        let faces = [
            (
                self.side,
                [
                    [edge, y, z],
                    [edge, y, back],
                    [edge, bottom, back],
                    [edge, bottom, z],
                ],
                darken as fn(u8) -> u8,
            ),
            (
                self.top,
                [[x, y, z], [right, y, z], [right, y, back], [x, y, back]],
                lighten,
            ),
            (
                true,
                [[x, y, z], [right, y, z], [right, bottom, z], [x, bottom, z]],
                |channel| channel,
            ),
        ];
        let mut paths = Vec::new();
        for (shown, corners, shade) in faces {
            if shown && let Some(path) = view.face_points(corners) {
                let paint = shaded_fill(&format.fill, shade);
                points::paint_point(
                    out,
                    FillPath::Polygon(path.clone()),
                    &paint,
                    color.map(shade),
                    outline,
                );
                paths.push(path);
            }
        }
        out.4.shadow(start, &out.0);
        out.4.register(point, color, false, paths);
    }

    fn front(&self, view: &View) -> BoxRect {
        let [left, top] = view.point(self.low);
        let [right, bottom] = view.point([self.high[0], self.high[1], self.low[2]]);
        BoxRect {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        }
    }

    fn screen_bounds(&self, view: &View) -> BoxRect {
        let front = self.front(view);
        let [back_x, back_y] = view.point([self.low[0], self.low[1], self.high[2]]);
        BoxRect {
            x: front.x.min(back_x),
            y: back_y,
            width: front.width + (back_x - front.x).abs(),
            height: front.height + front.y - back_y,
        }
    }
}

pub(super) fn darken(channel: u8) -> u8 {
    (f32::from(channel) * 0.72).round() as u8
}

fn lighten(channel: u8) -> u8 {
    channel + (255 - channel) / 4
}

pub(super) fn shaded_fill(fill: &ReportChartFill, shade: fn(u8) -> u8) -> ReportChartFill {
    match fill {
        ReportChartFill::Solid(color) => ReportChartFill::Solid(color.map(shade)),
        ReportChartFill::Gradient(gradient) => {
            let mut gradient = gradient.clone();
            for stop in &mut gradient.stops {
                stop.color = stop.color.map(shade);
            }
            ReportChartFill::Gradient(gradient)
        }
        fill => fill.clone(),
    }
}

fn overlaps(a: BoxRect, b: BoxRect) -> bool {
    a.x < b.x + b.width && b.x < a.x + a.width && a.y < b.y + b.height && b.y < a.y + a.height
}

fn depth_slot(index: usize, count: usize, reverse: bool) -> usize {
    if reverse { count - index - 1 } else { index }
}

fn prisms(
    view: &View,
    series: CartesianChart<'_>,
    rows: &[PlotRow<'_>],
    scale: &Scale,
    categories: &CategoryGeometry,
) -> Vec<Prism> {
    let [w, h, depth] = view.size;
    let horizontal = series.style.horizontal();
    let stacked = series.style.stacked();
    let depth_axis = series.style == ReportChart::Column3d;
    let span = if horizontal { h } else { w };
    let count = series.colors.len().max(1);
    let lane_count = if stacked || depth_axis { 1 } else { count };
    let layer = depth / count as f32;
    let mut prisms = Vec::new();
    for (category, row) in rows.iter().enumerate() {
        let lane = categories.slot(category);
        if !lane.visible {
            continue;
        }
        let lane_width = span * lane.width;
        let slot = lane_width * 0.77 / lane_count as f32;
        let start = prisms.len();
        for (index, band) in row.bands.iter().enumerate().take(count) {
            let Some(band) = band.filter(|band| scale.plottable(band.tip)) else {
                continue;
            };
            let base = scale.position(band.base);
            let tip = scale.position(band.tip);
            if base == tip {
                continue;
            }
            let position = span * lane.start
                + lane_width * 0.115
                + if lane_count > 1 {
                    index as f32 * slot
                } else {
                    0.0
                };
            let margin = if lane_count > 1 { slot * 0.07 } else { 0.0 };
            let Some([near, far]) =
                categories.clip_extent([position + margin, position + slot - margin], [0.0, span])
            else {
                continue;
            };
            let (front, back) = if depth_axis {
                let index = depth_slot(index, count, series.elements.depth.reverse_series) as f32;
                (layer * (index + 0.06), layer * (index + 0.86))
            } else {
                (0.0, depth)
            };
            let low_value = base.min(tip);
            let high_value = base.max(tip);
            let (low, high) = if horizontal {
                ([w * low_value, near, front], [w * high_value, far, back])
            } else {
                (
                    [near, h * (1.0 - high_value), front],
                    [far, h * (1.0 - low_value), back],
                )
            };
            prisms.push(Prism {
                low,
                high,
                series: index,
                category,
                direction: if horizontal {
                    Direction::bar(base, tip)
                } else {
                    Direction::column(-base, -tip)
                },
                contribution: band.contribution,
                top: true,
                side: true,
            });
        }
        if stacked {
            // Adjacent bands share a face. Omitting it keeps stacked colors continuous.
            let value_axis = usize::from(!horizontal);
            let row = &mut prisms[start..];
            row.sort_by(|a, b| a.low[value_axis].total_cmp(&b.low[value_axis]));
            for index in 1..row.len() {
                if row[index - 1].high[value_axis] == row[index].low[value_axis] {
                    if !horizontal {
                        row[index].top = false;
                    } else if view.yaw.0 >= 0.0 {
                        row[index - 1].side = false;
                    } else {
                        row[index].side = false;
                    }
                }
            }
        }
    }
    // Draw farther depth layers, category lanes, and stacked bands first.
    prisms.sort_by(|a, b| {
        let y = b.low[1].total_cmp(&a.low[1]);
        let x = if view.yaw.0 >= 0.0 {
            a.low[0].total_cmp(&b.low[0])
        } else {
            b.low[0].total_cmp(&a.low[0])
        };
        b.low[2]
            .total_cmp(&a.low[2])
            .then(if horizontal { y.then(x) } else { x.then(y) })
    });
    prisms
}

pub(super) fn draw(
    out: &mut Drawing,
    span: PlotSpan<'_>,
    series: CartesianChart<'_>,
    rows: &[PlotRow<'_>],
    scale: &Scale,
    mut table: Option<table::Layout>,
) {
    let PlotSpan {
        rect: mut plot,
        categories,
    } = span;
    let style = series.style;
    let depth_axis = style.has_depth_axis();
    let horizontal = style.horizontal();
    let data_labels = series
        .plotted_series()
        .shows_labels(series.elements.data_labels);
    let label_format = series.elements.data_label_format;
    let label_position = label_format.position.for_style(style);
    let outside = data_labels && label_position == ReportDataLabelPosition::OutsideEnd;
    let axes = series.elements.axes;
    let limit = if horizontal {
        5
    } else {
        (plot.height / 20.0).clamp(2.0, 10.0) as u8
    };
    let format = series.elements.axis(style);
    let settings = series.elements.category_axis;
    let category = CategoryLine::new(scale, format, settings.labels);
    let ticks: Vec<_> = scale
        .ticks(limit)
        .map(|value| (scale.position(value), scale.label(value, format)))
        .collect();
    let longest_tick = ticks
        .iter()
        .map(|(_, label)| report_text_width(label, TICK_SIZE))
        .fold(0.0, f32::max);
    let category_gutter = 66.0_f32.min(plot.width * 0.25);
    let left_labels = if !axes {
        3.0
    } else if horizontal {
        if matches!(category.labels, Labels::Low | Labels::Near) {
            category_gutter
        } else {
            3.0
        }
    } else {
        (longest_tick + 6.0).min(plot.width * 0.23)
    };
    let series_axis = axes
        && depth_axis
        && (series.names.len() > 1 || !series.axis_titles.depth.text.trim().is_empty());
    let right_labels = if series_axis {
        (plot.width * 0.21).min(95.0)
    } else if axes && horizontal {
        let tick_gutter = ((longest_tick + 3.0) * 0.5).min(plot.width * 0.12);
        if category.labels == Labels::High {
            tick_gutter.max(category_gutter)
        } else {
            tick_gutter
        }
    } else {
        3.0
    };
    let make_view = |plot: BoxRect, stub: f32, has_table: bool| {
        let room = if outside && horizontal {
            plot.width * 0.12
        } else {
            0.0
        };
        let left = if horizontal {
            left_labels
        } else {
            left_labels.max(stub)
        } + room;
        let bottom = if axes && (horizontal || !has_table || categories.dated()) {
            16.0
        } else {
            4.0
        };
        let top = if axes
            && !horizontal
            && (!has_table || categories.dated())
            && category.labels == Labels::High
        {
            16.0
        } else {
            5.0
        } + if outside && !horizontal {
            labels::vertical_inset(label_format, plot)
        } else {
            0.0
        };
        View::new(
            BoxRect {
                x: plot.x + left,
                y: plot.y + top,
                width: (plot.width - left - right_labels - room).max(1.0),
                height: (plot.height - bottom - top).max(1.0),
            },
            series.elements.depth,
            depth_axis,
        )
    };
    let mut view = make_view(
        plot,
        table.as_ref().map_or(0.0, |layout| layout.stub),
        table.is_some(),
    );
    let table_width = |view: &View, stub| {
        if horizontal {
            plot.width - stub
        } else {
            view.front_width()
        }
    };
    if let Some(layout) = &table
        && !table::Layout::fits_cells(table_width(&view, layout.stub), series.points)
    {
        plot.height += layout.height + 3.0 - 13.0;
        table = None;
        table::fit_notice(out, plot);
        view = make_view(plot, 0.0, false);
    }
    let [w, h, d] = view.size;
    let floor = if category.explicit && !horizontal {
        1.0 - category.position
    } else {
        1.0
    };
    view.floor(out, floor);
    if horizontal && category.explicit {
        let x = w * category.position;
        view.face(
            out,
            [[x, 0.0, 0.0], [x, h, 0.0], [x, h, d], [x, 0.0, d]],
            FLOOR,
        );
        view.line(out, [x, 0.0, d], [x, h, d], 0.5);
        view.line(out, [x, h, d], [x, h, 0.0], 0.5);
    }
    if series.elements.gridlines {
        for (position, _) in &ticks {
            view.gridline(out, *position, horizontal);
        }
    }
    if series_axis {
        series_labels(out, plot, &view, series, right_labels, floor);
    }
    if !category.explicit && scale.contains(0.0) {
        view.category_line(out, category, horizontal, axes);
    }
    let label_area = BoxRect {
        x: plot.x + left_labels,
        width: (plot.width - left_labels - right_labels).max(1.0),
        ..plot
    };
    let labels = PlotSpan {
        rect: label_area,
        categories,
    };
    if style.trend() {
        trend::draw(out, &view, labels, series, rows, scale);
    } else {
        draw_prisms(out, &view, labels, series, rows, scale);
    }
    if category.explicit {
        view.category_line(out, category, horizontal, axes);
    }
    if axes {
        let anchor = |position| {
            if horizontal {
                view.point([w * position, h, 0.0])
            } else {
                view.point([0.0, h * (1.0 - position), 0.0])
            }
        };
        let minor_length = if horizontal { [0.0, 1.5] } else { [-1.5, 0.0] };
        let major_length = if horizontal { [0.0, 3.0] } else { [-2.0, 0.0] };
        let room = if horizontal {
            view.front_width() / 7.0
        } else {
            h / 5.0
        };
        for value in scale.minor_ticks(format, limit, room.clamp(1.0, 100.0) as u8) {
            tick_mark(
                out,
                anchor(scale.position(value)),
                minor_length,
                format.minor_ticks,
            );
        }
        let mut value_order: Vec<_> = ticks
            .iter()
            .map(|(position, label)| (anchor(*position), label))
            .collect();
        let axis = usize::from(!horizontal);
        value_order.sort_by(|(a, _), (b, _)| a[axis].total_cmp(&b[axis]));
        let mut next = f32::NEG_INFINITY;
        for ([x, y], label) in value_order {
            let width = report_text_width(label, TICK_SIZE) + 0.25;
            tick_mark(out, [x, y], major_length, format.major_ticks);
            if horizontal {
                let width = width.min(plot.width * 0.19);
                let left = (x - width * 0.5).clamp(plot.x, plot.x + plot.width - width);
                if left >= next {
                    out.text(left, y + 5.0, width, TICK_SIZE, MUTED, label);
                    next = left + width + 3.0;
                }
            } else if y >= next {
                let width = width.min(left_labels - 5.0);
                out.text(x - width - 4.0, y - 4.0, width, TICK_SIZE, MUTED, label);
                next = y + 10.0;
            }
        }
        category_labels(
            out,
            &view,
            rows,
            series,
            category,
            PlotSpan {
                rect: plot,
                categories,
            },
            table.is_some(),
        );
    }
    if let Some(layout) = table {
        let cells = BoxRect {
            x: if horizontal {
                plot.x + layout.stub
            } else {
                view.point([0.0, h, 0.0])[0]
            },
            width: if horizontal {
                plot.width - layout.stub
            } else {
                view.front_width()
            },
            ..plot
        };
        layout.draw(out, plot.x, cells, series);
    }
}

fn draw_prisms(
    out: &mut Drawing,
    view: &View,
    PlotSpan {
        rect: label_area,
        categories,
    }: PlotSpan<'_>,
    series: CartesianChart<'_>,
    rows: &[PlotRow<'_>],
    scale: &Scale,
) {
    let style = series.style;
    let data_labels = series
        .plotted_series()
        .shows_labels(series.elements.data_labels);
    let label_format = series.elements.data_label_format;
    let label_position = label_format.position.for_style(style);
    let outside = data_labels && label_position == ReportDataLabelPosition::OutsideEnd;
    let depth_axis = style.has_depth_axis();
    let prisms = prisms(view, series, rows, scale, categories);
    let foreground: Vec<_> = if data_labels && (depth_axis || outside) {
        prisms
            .iter()
            .map(|prism| prism.screen_bounds(view))
            .collect()
    } else {
        Vec::new()
    };
    for (index, prism) in prisms.iter().enumerate() {
        let point = series
            .plotted_series()
            .point(prism.series, &rows[prism.category]);
        prism.draw(out, view, point, series.colors[prism.series]);
        if series.formats[prism.series].shows_data_labels(series.elements.data_labels)
            && let Some(label) = out.2.label(
                label_format,
                style,
                point,
                || scale.contribution(prism.contribution),
                None,
            )
        {
            let front = prism.front(view);
            let placement = label
                .segment(
                    if outside {
                        prism.screen_bounds(view)
                    } else {
                        front
                    },
                    label_area,
                    prism.direction,
                    label_position,
                    false,
                )
                .filter(|(bounds, _)| {
                    !foreground
                        .iter()
                        .skip(index + 1)
                        .any(|&other| overlaps(*bounds, other))
                });
            out.2.place(
                &label,
                prism.direction.tip(front),
                placement,
                label_format,
                None,
                None,
            );
        }
    }
}

fn category_labels(
    out: &mut Drawing,
    view: &View,
    rows: &[PlotRow<'_>],
    series: CartesianChart<'_>,
    category: CategoryLine,
    span: PlotSpan<'_>,
    table: bool,
) {
    let [w, h, _] = view.size;
    let PlotSpan {
        rect: plot,
        categories,
    } = span;
    let axis = series.elements.category_axis;
    let horizontal = series.style.horizontal();
    let gutter = 66.0_f32.min(plot.width * 0.25);
    let high = category.labels == Labels::High;
    let near = category.labels == Labels::Near;
    let direction = if high { 1.0 } else { -1.0 };
    let axis_x = w * category.position;
    let axis_y = category.vertical_y(0.0, h);
    let mut tick = |position| {
        let (point, outward) = if horizontal {
            ([axis_x, h * position, 0.0], [2.0 * direction, 0.0])
        } else {
            ([w * position, axis_y, 0.0], [0.0, -2.0 * direction])
        };
        tick_mark(out, view.point(point), outward, axis.ticks);
    };
    if axis.ticks != ReportTickMark::None {
        if categories.dated() {
            let limit = if horizontal {
                h / 5.0
            } else {
                view.front_width() / 7.0
            } as usize;
            for (position, _) in categories.ticks(axis.tick_interval, limit) {
                tick(position);
            }
        } else {
            for index in (0..rows.len()).step_by(usize::from(axis.tick_interval.get())) {
                tick(categories.slot(index).center());
            }
        }
    }
    if category.labels == Labels::Hidden || (!horizontal && table && !categories.dated()) {
        return;
    }

    let mut next = f32::NEG_INFINITY;
    let mut label = |position, name: &str, limit: f32| {
        if horizontal {
            let across = if high {
                w
            } else if near {
                axis_x
            } else {
                0.0
            };
            let [x, y] = view.point([across, h * position, 0.0]);
            if y >= next {
                let width = (report_text_width(name, TICK_SIZE) + 0.25).min(gutter - 5.0);
                let x = if high {
                    x + 4.0
                } else {
                    (x - width - 4.0).max(plot.x)
                };
                let top = y - 4.0;
                if near {
                    out.fill(x - 1.0, top, width + 2.0, 9.0, WHITE);
                }
                out.text(x, top, width, TICK_SIZE, INK, name);
                next = y + 10.0;
            }
        } else {
            let anchor = if high {
                0.0
            } else if near {
                axis_y
            } else {
                h
            };
            let [x, y] = view.point([w * position, anchor, 0.0]);
            let top = if high {
                (y - 12.0).max(plot.y)
            } else {
                y + 5.0
            };
            let width = (report_text_width(name, TICK_SIZE) + 0.25).min(limit);
            if width > 0.0 {
                let x = (x - width * 0.5).clamp(plot.x, plot.x + plot.width - width);
                if near {
                    out.fill(x - 1.0, top, width + 2.0, 9.0, WHITE);
                }
                out.text(x, top, width, TICK_SIZE, INK, name);
            }
        }
    };
    if categories.dated() {
        let limit = if horizontal {
            h / 15.0
        } else {
            view.front_width() / 60.0
        } as usize;
        let mut ticks = categories.ticks(axis.label_interval, limit);
        ticks.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (position, name) in ticks {
            label(position, &name, plot.width.min(56.0));
        }
    } else {
        for (index, row) in rows
            .iter()
            .enumerate()
            .step_by(usize::from(axis.label_interval.get()))
        {
            let bin = categories.slot(index);
            label(bin.center(), row.name, view.front_width() * bin.width - 3.0);
        }
    }
}

fn series_labels(
    out: &mut Drawing,
    plot: BoxRect,
    view: &View,
    series: CartesianChart<'_>,
    gutter: f32,
    floor: f32,
) {
    let [w, h, depth] = view.size;
    let count = series.names.len();
    let right = plot.x + plot.width - gutter;
    let max_labels = (plot.height / 11.0).floor().max(1.0) as usize;
    let stride = count.div_ceil(max_labels);
    let slots = count.div_ceil(stride);
    let max_top = (plot.y + plot.height - slots as f32 * 11.0).max(plot.y);
    let floor_y = view.point([w, h * floor, 0.0])[1];
    let top = if floor == 1.0 {
        max_top
    } else {
        (floor_y - slots as f32 * 11.0 + 8.0).clamp(plot.y, max_top)
    };
    for (row, slot) in (0..count).step_by(stride).enumerate() {
        let index = depth_slot(slot, count, series.elements.depth.reverse_series);
        let z = depth * (slot as f32 + 0.46) / count as f32;
        let [x, y] = view.point([w, h * floor, z]);
        let top = top + (slots - row - 1) as f32 * 11.0;
        let default = series.colors[index];
        let color = out
            .4
            .series_paint(series.keys[index])
            .fill
            .representative_color(default)
            .unwrap_or(default);
        out.line([x, y], [right + 3.0, top + 4.0], 0.6, color);
        out.text(
            right + 6.0,
            top,
            gutter - 6.0,
            TICK_SIZE,
            INK,
            series.names[index],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reports::design::charts::stack;
    use jacaplan_core::report::ReportChartElements;

    #[test]
    fn depth_layers_reverse_without_changing_categories_or_signed_values() {
        let rect = BoxRect {
            x: 10.0,
            y: 20.0,
            width: 410.0,
            height: 100.0,
        };
        let points = [super::super::Point::named(
            "Phase",
            vec![Some(9.0), Some(-3.0)],
        )];
        let style = ReportChart::Column3d;
        let rows = stack::rows(&points, style);
        for reverse in [false, true] {
            let format = ReportChartDepth {
                rotation: if reverse { -60 } else { 60 },
                elevation: 60,
                depth_percent: 200,
                reverse_series: reverse,
            };
            let view = View::new(rect, format, true);
            let [w, h, d] = view.size;
            for x in [0.0, w] {
                for y in [0.0, h] {
                    for z in [0.0, d] {
                        let [x, y] = view.point([x, y, z]);
                        assert!((rect.x - 0.001..=rect.x + rect.width + 0.001).contains(&x));
                        assert!((rect.y - 0.001..=rect.y + rect.height + 0.001).contains(&y));
                    }
                }
            }
            let series = CartesianChart {
                points: &points,
                colors: &[[8, 119, 122], [103, 70, 164]],
                formats: &[Default::default(); 2],
                names: &["Work", "Adjustment"],
                keys: &[],
                percentage_source: false,
                style,
                elements: ReportChartElements {
                    depth: format,
                    ..Default::default()
                },
                axis_titles: &Default::default(),
                combo: None,
            };
            let scale = Scale::for_axis(-5.0, 10.0, 3, series.elements.axis(style));
            let plotted = prisms(
                &view,
                series,
                &rows,
                &scale,
                &CategoryGeometry::new(&points, Default::default()),
            );
            assert_eq!(plotted.len(), 2);
            let (positive, negative) = if reverse {
                (&plotted[0], &plotted[1])
            } else {
                (&plotted[1], &plotted[0])
            };
            assert_eq!((positive.series, positive.contribution), (0, 9.0));
            assert_eq!((negative.series, negative.contribution), (1, -3.0));
            assert_eq!(positive.low[0], negative.low[0]);
            assert_eq!(positive.high[1], negative.low[1]);
        }
    }
}
