use super::{BoxRect, Drawing, Rgb, labels::PointLabel, points};
use crate::reports::design::FillPath;
use jacaplan_core::report::{
    ReportAccent, ReportChart, ReportChartPalette, ReportLinePattern, ReportMarker,
    ReportPointFill, ReportPointFormat, ReportSeriesFormat, ReportSeriesKey,
};

const ACCENT_COLORS: [Rgb; 10] = [
    [8, 119, 122],
    [103, 70, 164],
    [156, 92, 28],
    [172, 65, 32],
    [37, 98, 155],
    [116, 124, 40],
    [158, 65, 109],
    [68, 117, 67],
    [116, 80, 63],
    [65, 69, 125],
];
const COOL: [Rgb; 6] = [
    [32, 87, 163],
    [0, 129, 123],
    [110, 72, 157],
    [56, 144, 180],
    [55, 113, 67],
    [84, 112, 139],
];
const WARM: [Rgb; 6] = [
    [171, 63, 46],
    [177, 115, 23],
    [146, 57, 108],
    [118, 82, 61],
    [219, 134, 80],
    [167, 147, 54],
];
const MONOCHROME: [Rgb; 6] = [[38; 3], [99; 3], [150; 3], [71; 3], [181; 3], [121; 3]];

pub fn report_series_color(accent: ReportAccent, palette: ReportChartPalette, index: usize) -> Rgb {
    series_color(super::super::accent(accent), palette, index)
}

pub(in crate::reports::design) fn series_color(
    accent: Rgb,
    palette: ReportChartPalette,
    index: usize,
) -> Rgb {
    let colors: &[_] = match palette {
        ReportChartPalette::ReportAccent if index == 0 => return accent,
        ReportChartPalette::ReportAccent => {
            let duplicate = ACCENT_COLORS.iter().position(|&color| color == accent);
            let mut position =
                (index - 1) % (ACCENT_COLORS.len() - usize::from(duplicate.is_some()));
            if duplicate.is_some_and(|duplicate| position >= duplicate) {
                position += 1;
            }
            return ACCENT_COLORS[position];
        }
        ReportChartPalette::Cool => &COOL,
        ReportChartPalette::Warm => &WARM,
        ReportChartPalette::Monochrome => &MONOCHROME,
    };
    colors[index % colors.len()]
}

pub(in crate::reports::design) fn series_colors(
    accent: Rgb,
    palette: ReportChartPalette,
    formats: &[ReportSeriesFormat],
    positions: &[usize],
) -> Vec<Rgb> {
    formats
        .iter()
        .zip(positions)
        .map(|(format, &index)| {
            format
                .color
                .unwrap_or_else(|| series_color(accent, palette, index))
        })
        .collect()
}

pub(super) fn line(
    out: &mut Drawing,
    from: [f32; 2],
    to: [f32; 2],
    color: Rgb,
    format: ReportSeriesFormat,
    phase: &mut f32,
) {
    let width = (f32::from(format.line_width) / 10.0).max(0.5);
    let [dash, gap] = match format.line_pattern {
        ReportLinePattern::Solid => {
            out.line(from, to, width, color);
            return;
        }
        ReportLinePattern::Dashed => [4.0 * width, 2.6 * width],
        ReportLinePattern::Dotted => [0.8 * width, 2.1 * width],
    };
    let [dx, dy] = [to[0] - from[0], to[1] - from[1]];
    let distance = dx.hypot(dy);
    if distance <= 0.0 || !distance.is_finite() {
        return;
    }
    let point = |offset: f32| {
        [
            from[0] + dx * (offset / distance),
            from[1] + dy * (offset / distance),
        ]
    };
    let period = dash + gap;
    let mut start = -*phase;
    while start < distance {
        let end = (start + dash).min(distance);
        if end > start.max(0.0) {
            out.line(point(start.max(0.0)), point(end), width, color);
        }
        start += period;
    }
    *phase = (*phase + distance) % period;
}

pub(super) fn point_marker(
    out: &mut Drawing,
    point: PointLabel<'_>,
    center: [f32; 2],
    color: Rgb,
    series: ReportSeriesFormat,
    bounds: Option<[f32; 2]>,
) {
    let format = out.4.format(point);
    let inherited_marker = if series.marker == ReportMarker::None
        && out.4.overrides(point).is_some_and(|point| {
            point.fill != ReportPointFill::Inherit
                || point.outline.is_some()
                || point.marker_size.is_some()
        }) {
        ReportMarker::Circle
    } else {
        series.marker
    };
    let marker = format.marker.unwrap_or(inherited_marker);
    let radius = f32::from(format.marker_size.unwrap_or(series.marker_size)) / 20.0;
    let fill = format.fill_color(color);
    let decorated = ReportPointFormat {
        outline: out
            .4
            .outline(fill.unwrap_or(color), format.outline, format.hide_outline),
        ..format
    };
    let start = out.0.len();
    draw_marker(out, center, color, marker, radius, bounds, decorated);
    out.4.shadow(start, &out.0);
    let hit = marker_path(
        center,
        if marker == ReportMarker::None {
            ReportMarker::Circle
        } else {
            marker
        },
        radius.max(4.0),
        bounds,
    );
    if hit.len() >= 3 {
        out.4.register(point, color, true, vec![hit]);
    }
}

fn draw_marker(
    out: &mut Drawing,
    center: [f32; 2],
    color: Rgb,
    marker: ReportMarker,
    radius: f32,
    bounds: Option<[f32; 2]>,
    format: ReportPointFormat,
) {
    if marker == ReportMarker::None {
        return;
    }
    let path = if marker == ReportMarker::Square {
        let Some(rect) = square_marker(center, radius, bounds) else {
            return;
        };
        FillPath::Rect(rect)
    } else {
        FillPath::Polygon(marker_path(center, marker, radius, bounds))
    };
    points::paint_point(out, path, &format.fill, color, format.outline);
}

fn square_marker([x, y]: [f32; 2], radius: f32, bounds: Option<[f32; 2]>) -> Option<BoxRect> {
    let Some([min, max]) = bounds else {
        return Some(BoxRect {
            x: x - radius,
            y: y - radius,
            width: radius * 2.0,
            height: radius * 2.0,
        });
    };
    let left = (x - radius).max(min);
    let right = (x + radius).min(max);
    (right > left).then_some(BoxRect {
        x: left,
        y: y - radius,
        width: right - left,
        height: radius * 2.0,
    })
}

fn marker_path(
    [x, y]: [f32; 2],
    marker: ReportMarker,
    radius: f32,
    bounds: Option<[f32; 2]>,
) -> Vec<[f32; 2]> {
    let mut points = match marker {
        ReportMarker::Diamond => vec![
            [x, y - radius],
            [x + radius, y],
            [x, y + radius],
            [x - radius, y],
        ],
        ReportMarker::Triangle => vec![
            [x, y - radius],
            [x + radius, y + radius],
            [x - radius, y + radius],
        ],
        ReportMarker::Circle => (0..16)
            .map(|index| {
                let angle = index as f32 * std::f32::consts::TAU / 16.0;
                [x + radius * angle.cos(), y + radius * angle.sin()]
            })
            .collect(),
        ReportMarker::None => return Vec::new(),
        ReportMarker::Square => {
            return square_marker([x, y], radius, bounds).map_or_else(Vec::new, points::corners);
        }
    };
    if let Some([left, right]) = bounds {
        points = clip_marker(&points, left, true);
        points = clip_marker(&points, right, false);
    }
    points
}

fn clip_marker(points: &[[f32; 2]], edge: f32, keep_right: bool) -> Vec<[f32; 2]> {
    let inside = |[x, _]: [f32; 2]| if keep_right { x >= edge } else { x <= edge };
    let mut clipped = Vec::new();
    if let Some(&last) = points.last() {
        let mut previous = last;
        for &point in points {
            if inside(previous) != inside(point) {
                let t = (edge - previous[0]) / (point[0] - previous[0]);
                clipped.push([edge, previous[1] + t * (point[1] - previous[1])]);
            }
            if inside(point) {
                clipped.push(point);
            }
            previous = point;
        }
    }
    clipped
}

pub(in crate::reports::design) fn legend_key(
    out: &mut Drawing,
    [x, y]: [f32; 2],
    size: f32,
    style: ReportChart,
    format: ReportSeriesFormat,
    color: Rgb,
    key: ReportSeriesKey,
) {
    let paint = out.4.series_paint(key);
    let line_format = ReportSeriesFormat {
        color: None,
        data_labels: None,
        ..format
    };
    let marker_key = style.trend()
        && if paint.is_default() {
            line_format != ReportSeriesFormat::default()
        } else {
            !style.area()
        };
    if marker_key {
        let middle = y + size * 0.5;
        line(
            out,
            [x, middle],
            [x + size, middle],
            color,
            format,
            &mut 0.0,
        );
        draw_marker(
            out,
            [x + size * 0.5, middle],
            color,
            format.marker,
            (f32::from(format.marker_size) / 20.0).min(size * 0.45),
            None,
            ReportPointFormat {
                fill: paint.fill,
                outline: paint.outline,
                ..Default::default()
            },
        );
    } else {
        points::paint_point(
            out,
            FillPath::Rect(BoxRect {
                x,
                y,
                width: size,
                height: size,
            }),
            &paint.fill,
            color,
            paint.outline,
        );
    }
}
