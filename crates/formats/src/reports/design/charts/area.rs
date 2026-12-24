//! Construct narrow trapezoids in axis coordinates before projecting to the page.
//! The same segments also form the front, top and back of projected area charts.
use super::{CategoryGeometry, Drawing, FillPath, PlotRow, PlotSpan, PlottedSeries, Scale};
use crate::reports::design::paint;

pub(super) fn fill(
    out: &mut Drawing,
    span: PlotSpan<'_>,
    points: &[PlotRow<'_>],
    series: PlottedSeries<'_>,
    scale: &Scale,
) {
    let frame = span.rect;
    let height = frame.height - 13.;
    let y = |v| frame.y + height - height * scale.position_coordinate(v);
    for (index, &rgb) in series.colors.iter().enumerate() {
        let mut paths = Vec::new();
        band_sections(
            points,
            index,
            span.categories,
            scale,
            frame.x,
            frame.width,
            |[a, b], [p, q]| {
                let mut loop_points = vec![[a, y(p[0])], [b, y(q[0])], [b, y(q[1])], [a, y(p[1])]];
                loop_points.dedup();
                if loop_points.first() == loop_points.last() {
                    loop_points.pop();
                }
                if loop_points.len() >= 3 {
                    paths.push(loop_points);
                }
            },
        );
        if paths.is_empty() {
            continue;
        }
        // One coordinate frame for all gradient stops and picture fragments.
        let bounds = paint::bounds(paths.iter().flatten().copied());
        let tint = rgb.map(|c| (u16::from(c) / 3 + 170) as u8);
        let fill = out.4.series_paint(series.keys[index]).fill;
        let start = out.0.len();
        out.0.extend(paths.into_iter().filter_map(|polygon| {
            paint::fill_at(FillPath::Polygon(polygon), &fill, Some(tint), bounds)
        }));
        out.4.shadow(start, &out.0);
    }
}

pub(super) fn band_sections(
    points: &[PlotRow<'_>],
    series_index: usize,
    categories: &CategoryGeometry,
    scale: &Scale,
    left: f32,
    width: f32,
    mut emit: impl FnMut([f32; 2], [[f64; 2]; 2]),
) {
    let [floor, ceiling] = scale.coordinate_bounds();
    let sample = |i: usize| {
        let band = points[i].bands.get(series_index).copied().flatten()?;
        scale
            .plottable(band.tip)
            .then(|| [band.base, band.tip].map(|v| scale.coordinate(v)))
    };
    if points.len() == 1
        && let Some(band) = sample(0)
    {
        let lane = categories.slot(0);
        let edges = [-0.3, 0.3].map(|f| left + width * (lane.center() + f * lane.width));
        let edge = band.map(|v| v.clamp(floor, ceiling));
        if edge[0] != edge[1]
            && let Some(span) = categories.clip_extent(edges, [left, left + width])
        {
            emit(span, [edge; 2]);
        }
    }
    for i in 1..points.len() {
        let (Some(p), Some(q)) = (sample(i - 1), sample(i)) else {
            continue;
        };
        let ends = [i - 1, i].map(|k| left + categories.slot(k).center() * width);
        let Some([from, to]) = categories.segment_window(ends, [left, left + width]) else {
            continue;
        };
        if ends[0] >= ends[1] || from >= to {
            continue;
        }
        // The clamped boundaries are piecewise linear. Break where either
        // hits a limit or the two edges meet, avoiding self-intersections.
        let mut cuts = vec![from, to];
        let mut intersect = |a: f64, b: f64| {
            if a != b {
                let t = a / (a - b);
                if t > from && t < to {
                    cuts.push(t);
                }
            }
        };
        for edge in 0..2 {
            for level in [floor, ceiling] {
                intersect(p[edge] - level, q[edge] - level);
            }
        }
        intersect(p[1] - p[0], q[1] - q[0]);
        cuts.sort_by(f64::total_cmp);
        let project = |t: f64| {
            let mut edge = std::array::from_fn::<_, 2, _>(|k| {
                let v = if t == 1. {
                    q[k]
                } else {
                    p[k] + (q[k] - p[k]) * t
                };
                v.clamp(floor, ceiling)
            });
            if (edge[0] - edge[1]).abs() < 1e-13 * (ceiling - floor) {
                edge[1] = edge[0];
            }
            edge
        };
        for part in cuts.windows(2) {
            let parameters = [part[0], part[1]];
            let xs =
                parameters.map(|t| (f64::from(ends[0]) * (1. - t) + f64::from(ends[1]) * t) as f32);
            let edges = parameters.map(project);
            if xs[0] < xs[1] && edges.iter().any(|e| e[0] != e[1]) {
                emit(xs, edges);
            }
        }
    }
}
