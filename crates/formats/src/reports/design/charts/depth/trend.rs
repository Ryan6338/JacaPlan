use super::super::{area, style, trend_labels, trend_segment};
use super::{
    BoxRect, CartesianChart, CategoryGeometry, Drawing, PlotRow, PlotSpan, Rgb, Scale, View,
    darken, lighten, shaded_fill,
};
use crate::reports::design::{FillPath, paint};
use jacaplan_core::report::ReportChartFill;

type Segment = [[f32; 2]; 2];
type Faces = Vec<FillPath>;

struct Layer<'a> {
    view: &'a View,
    front: f32,
    back: f32,
}

impl Layer<'_> {
    fn project(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        self.view.point([x, y, self.front])
    }

    fn ribbon(&self, [[x, y], [right, next_y]]: Segment) -> Option<FillPath> {
        self.view
            .face_points([
                [x, y, self.front],
                [right, next_y, self.front],
                [right, next_y, self.back],
                [x, y, self.back],
            ])
            .map(FillPath::Polygon)
    }
}

pub(super) fn draw(
    out: &mut Drawing,
    view: &View,
    span: PlotSpan<'_>,
    series: CartesianChart<'_>,
    rows: &[PlotRow<'_>],
    scale: &Scale,
) {
    let count = series.colors.len();
    let [width, height, depth] = view.size;
    let step = depth / count.max(1) as f32;
    let projected_layers = series.style.has_depth_axis();
    for draw_index in 0..count {
        let farthest_first = projected_layers && !series.elements.depth.reverse_series;
        let index = super::depth_slot(draw_index, count, farthest_first);
        let slot = (count - draw_index - 1) as f32;
        let (front, back) = if projected_layers {
            (step * (slot + 0.10), step * (slot + 0.82))
        } else {
            (0.0, depth)
        };
        let layer = Layer { view, front, back };
        let fill = out.4.series_paint(series.keys[index]).fill;
        let color = series.colors[index];
        let format = series.formats[index];
        let segments = rows
            .windows(2)
            .enumerate()
            .map(|(i, pair)| {
                let values = [pair[0].bands[index]?.tip, pair[1].bands[index]?.tip];
                let x = [i, i + 1].map(|row| span.categories.slot(row).center() * width);
                trend_segment(
                    scale,
                    span.categories,
                    x,
                    values,
                    [0.0, width],
                    height,
                    height,
                )
            })
            .collect::<Vec<_>>();

        let start = out.0.len();
        if series.style.area() {
            let surfaces = area_faces(&layer, span.categories, rows, index, scale);
            draw_faces(out, surfaces.ends, &fill, color, darken);
            draw_faces(out, surfaces.roof, &fill, color, lighten);
            draw_faces(out, surfaces.front, &fill, color, |channel| channel);
        } else {
            let ribbons = segments
                .iter()
                .flatten()
                .filter_map(|&segment| layer.ribbon(segment))
                .collect();
            draw_faces(out, ribbons, &fill, color, lighten);
        }
        let mut phase = 0.0;
        for segment in segments {
            if let Some(segment) = segment {
                let [from, to] = segment.map(|point| layer.project(point));
                style::line(out, from, to, color, format, &mut phase);
            } else {
                phase = 0.0;
            }
        }
        out.4.shadow(start, &out.0);
        draw_points(out, &layer, span, series, rows, index, scale);
    }
}

fn draw_points(
    out: &mut Drawing,
    layer: &Layer<'_>,
    span: PlotSpan<'_>,
    series: CartesianChart<'_>,
    rows: &[PlotRow<'_>],
    index: usize,
    scale: &Scale,
) {
    let [width, height, _] = layer.view.size;
    let format = series.formats[index];
    let color = series.colors[index];
    let label_format = series.elements.data_label_format;
    for (i, row) in rows.iter().enumerate() {
        let slot = span.categories.slot(i);
        let Some(band) = row.bands[index].filter(|band| slot.visible && scale.contains(band.tip))
        else {
            continue;
        };
        let point = series.plotted_series().point(index, row);
        let [x, y] = layer.project([
            slot.center() * width,
            height * (1.0 - scale.position(band.tip)),
        ]);
        let clip = span
            .categories
            .clips()
            .then(|| [0.0, width].map(|x| layer.project([x, 0.0])[0]));
        style::point_marker(out, point, [x, y], color, format, clip);
        if format.shows_data_labels(series.elements.data_labels)
            && let Some(label) = out.2.label(
                label_format,
                series.style,
                point,
                || scale.contribution(band.contribution),
                None,
            )
        {
            let half = slot.width * layer.view.front_width() * 0.5;
            let left = (x - half).max(span.rect.x);
            let right = (x + half).min(span.rect.x + span.rect.width);
            trend_labels(
                &mut out.2,
                BoxRect {
                    x: left,
                    width: right - left,
                    ..span.rect
                },
                x,
                vec![(y, label, color)],
                label_format,
                true,
            );
        }
    }
}

#[derive(Default)]
struct AreaFaces {
    front: Faces,
    roof: Faces,
    ends: Faces,
}

fn area_faces(
    layer: &Layer<'_>,
    categories: &CategoryGeometry,
    rows: &[PlotRow<'_>],
    index: usize,
    scale: &Scale,
) -> AreaFaces {
    let [width, height, _] = layer.view.size;
    let y = |value| height * (1.0 - scale.position_coordinate(value));
    let mut sections = Vec::new();
    area::band_sections(
        rows,
        index,
        categories,
        scale,
        0.0,
        width,
        |[left, right], [first, next]| {
            let [base, tip] = first.map(y);
            let [next_base, next_tip] = next.map(y);
            if right > left && (base != tip || next_base != next_tip) {
                sections.push(([[left, base], [right, next_base]], [tip, next_tip]));
            }
        },
    );
    let mut faces = AreaFaces::default();
    let mut front_strip = Vec::<Segment>::new();
    for (i, &([[left, base], [right, next_base]], [tip, next_tip])) in sections.iter().enumerate() {
        let Layer { view, front, back } = *layer;
        let [start, end] =
            [[left, base, tip], [right, next_base, next_tip]].map(|[x, base, tip]| {
                [base.min(tip), base.max(tip)].map(|y| view.point([x, y, front]))
            });
        if front_strip.last().is_some_and(|previous| {
            previous
                .iter()
                .flatten()
                .zip(start.iter().flatten())
                .any(|(a, b)| (a - b).abs() > 0.001)
        }) {
            faces
                .front
                .push(FillPath::Slice(std::mem::take(&mut front_strip)));
        }
        if front_strip.is_empty() {
            front_strip.push(start);
        }
        front_strip.push(end);
        faces
            .roof
            .extend(layer.ribbon([[left, base.min(tip)], [right, next_base.min(next_tip)]]));
        // Only cap the exposed end of each uninterrupted band.
        let end = if view.yaw.0 >= 0.0 {
            sections
                .get(i + 1)
                .is_none_or(|(next, _)| (next[0][0] - right).abs() > 0.001)
                .then_some([right, next_base, next_tip])
        } else {
            (i.checked_sub(1)
                .and_then(|before| sections.get(before))
                .is_none_or(|(prev, _)| (prev[1][0] - left).abs() > 0.001))
            .then_some([left, base, tip])
        };
        if let Some([x, base, tip]) = end {
            faces.ends.extend(
                view.face_points([
                    [x, base, front],
                    [x, tip, front],
                    [x, tip, back],
                    [x, base, back],
                ])
                .map(FillPath::Polygon),
            );
        }
    }
    if !front_strip.is_empty() {
        faces.front.push(FillPath::Slice(front_strip));
    }
    faces
}

fn draw_faces(
    out: &mut Drawing,
    faces: Faces,
    fill: &ReportChartFill,
    color: Rgb,
    shade: fn(u8) -> u8,
) {
    let bounds = paint::bounds(faces.iter().map(FillPath::bounds).flat_map(|face| {
        [
            [face.x, face.y],
            [face.x + face.width, face.y + face.height],
        ]
    }));
    let fill = shaded_fill(fill, shade);
    let color = color.map(shade);
    out.0.extend(
        faces
            .into_iter()
            .filter_map(|face| paint::fill_at(face, &fill, Some(color), bounds)),
    );
}
