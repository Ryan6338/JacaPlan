use super::{BoxRect, Mark, Rgb};
use jacaplan_core::report::{ReportChartFill, ReportGradient, ReportGradientStop, ReportPicture};
use std::borrow::Cow;

#[derive(Clone)]
pub enum FillPath {
    Rect(BoxRect),
    Polygon(Vec<[f32; 2]>),
    Slice(Vec<[[f32; 2]; 2]>),
}

impl FillPath {
    pub fn bounds(&self) -> BoxRect {
        match self {
            Self::Rect(rect) => *rect,
            Self::Polygon(points) => bounds(points.iter().copied()),
            Self::Slice(rim) => bounds(rim.iter().flatten().copied()),
        }
    }

    pub fn contour(&self) -> Cow<'_, [[f32; 2]]> {
        match self {
            Self::Rect(rect) => Cow::Owned(corners(*rect).into()),
            Self::Polygon(points) => Cow::Borrowed(points),
            Self::Slice(rim) => Cow::Owned(
                rim.iter()
                    .map(|pair| pair[0])
                    .chain(rim.iter().rev().map(|pair| pair[1]))
                    .collect(),
            ),
        }
    }

    /// Convex pieces for tessellation. A doughnut segment is a strip of quads.
    pub fn for_each_polygon(&self, mut draw: impl FnMut(&[[f32; 2]])) {
        match self {
            Self::Rect(rect) => draw(&corners(*rect)),
            Self::Polygon(points) => draw(points),
            Self::Slice(rim) => {
                for pair in rim.windows(2) {
                    draw(&[pair[0][0], pair[1][0], pair[1][1], pair[0][1]]);
                }
            }
        }
    }

    pub(super) fn solid(self, color: Rgb) -> Mark {
        match self {
            Self::Rect(rect) => Mark::Fill(rect, color),
            Self::Polygon(points) => Mark::Polygon {
                points,
                fill: Some(color),
                stroke: color,
                width: 0.0,
            },
            Self::Slice(rim) => Mark::Slice { rim, color },
        }
    }

    pub(super) fn offset(&self, amount: f32) -> Self {
        let shift = |[x, y]: [f32; 2]| [x + amount, y + amount];
        match self {
            Self::Rect(rect) => Self::Rect(BoxRect {
                x: rect.x + amount,
                y: rect.y + amount,
                ..*rect
            }),
            Self::Polygon(points) => Self::Polygon(points.iter().copied().map(shift).collect()),
            Self::Slice(rim) => Self::Slice(rim.iter().map(|pair| pair.map(shift)).collect()),
        }
    }
}

pub(super) fn corners(rect: BoxRect) -> [[f32; 2]; 4] {
    let BoxRect {
        x,
        y,
        width,
        height,
    } = rect;
    [
        [x, y],
        [x + width, y],
        [x + width, y + height],
        [x, y + height],
    ]
}

pub(super) fn bounds(points: impl Iterator<Item = [f32; 2]>) -> BoxRect {
    let [left, top, right, bottom] = points.fold(
        [
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        ],
        |[left, top, right, bottom], [x, y]| [left.min(x), top.min(y), right.max(x), bottom.max(y)],
    );
    BoxRect {
        x: left,
        y: top,
        width: (right - left).max(0.0),
        height: (bottom - top).max(0.0),
    }
}

#[derive(PartialEq)]
pub struct AxialGradient {
    pub ends: [[f32; 2]; 2],
    pub gradient: ReportGradient,
}

impl AxialGradient {
    fn new(bounds: BoxRect, gradient: ReportGradient) -> Self {
        let (dy, dx) = f32::from(gradient.angle).to_radians().sin_cos();
        let half_length = (dx.abs() * bounds.width + dy.abs() * bounds.height).max(0.001) * 0.5;
        let center = [
            bounds.x + bounds.width * 0.5,
            bounds.y + bounds.height * 0.5,
        ];
        let ends = [-half_length, half_length]
            .map(|length| [center[0] + dx * length, center[1] + dy * length]);
        Self { ends, gradient }
    }

    pub fn fraction(&self, [x, y]: [f32; 2]) -> f32 {
        let [[from_x, from_y], [to_x, to_y]] = self.ends;
        let dx = to_x - from_x;
        let dy = to_y - from_y;
        ((x - from_x) * dx + (y - from_y) * dy) / (dx * dx + dy * dy)
    }

    pub fn stops(&self) -> Vec<ReportGradientStop> {
        let mut stops = self.gradient.stops.clone();
        if let Some(&first) = stops.first()
            && first.position > 0
        {
            stops.insert(
                0,
                ReportGradientStop {
                    position: 0,
                    ..first
                },
            );
        }
        if let Some(&last) = stops.last()
            && last.position < 100
        {
            stops.push(ReportGradientStop {
                position: 100,
                ..last
            });
        }
        stops
    }
}

pub enum ReportPaint {
    Gradient(AxialGradient),
    Picture {
        rect: BoxRect,
        source: BoxRect,
        picture: ReportPicture,
    },
}

pub(super) fn fill(path: FillPath, paint: &ReportChartFill, fallback: Option<Rgb>) -> Option<Mark> {
    let bounds = path.bounds();
    fill_at(path, paint, fallback, bounds)
}

pub(super) fn fill_at(
    path: FillPath,
    paint: &ReportChartFill,
    fallback: Option<Rgb>,
    bounds: BoxRect,
) -> Option<Mark> {
    if bounds.width <= 0.0 || bounds.height <= 0.0 {
        return None;
    }
    let paint = match paint {
        ReportChartFill::Inherit => return fallback.map(|color| path.solid(color)),
        ReportChartFill::Solid(color) => return Some(path.solid(*color)),
        ReportChartFill::None => return None,
        ReportChartFill::Gradient(gradient) => {
            ReportPaint::Gradient(AxialGradient::new(bounds, gradient.clone()))
        }
        ReportChartFill::Picture { picture, format } => {
            let (rect, source) = super::picture_rects(bounds, picture, *format);
            ReportPaint::Picture {
                rect,
                source,
                picture: picture.clone(),
            }
        }
    };
    Some(Mark::Painted { path, paint })
}

/// Clip a convex polygon against one half-plane. The scalar coordinate is linear
/// within the polygon, so the same routine clips gradient bands and picture edges.
pub fn clip_fill_polygon(
    points: &[[f32; 2]],
    edge: f32,
    keep_above: bool,
    coordinate: impl Fn([f32; 2]) -> f32,
) -> Vec<[f32; 2]> {
    let Some(&last) = points.last() else {
        return Vec::new();
    };
    let inside = |value: f32| {
        if keep_above {
            value >= edge
        } else {
            value <= edge
        }
    };
    let mut result = Vec::new();
    let mut from = last;
    let mut start = coordinate(from);
    for &to in points {
        let end = coordinate(to);
        if inside(start) != inside(end) {
            let t = (edge - start) / (end - start);
            result.push([
                from[0] + (to[0] - from[0]) * t,
                from[1] + (to[1] - from[1]) * t,
            ]);
        }
        if inside(end) {
            result.push(to);
        }
        from = to;
        start = end;
    }
    result
}
