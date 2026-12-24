use super::{BoxRect, CartesianChart, Drawing, INK, Mark, Rgb, report_text_width};
use crate::reports::design::{ReportTextFace, TextRotation, wrap_report_text};
use jacaplan_core::report::{
    ReportAxisTitle, ReportChartHeading, ReportChartTitleKind, ReportTextAlign,
    ReportTitleOrientation, ReportTitlePosition,
};

const GAP: f32 = 5.0;
const LINE_GAP: f32 = 2.0;

#[derive(Clone, Copy)]
pub struct ChartTitleRegion {
    pub kind: ReportChartTitleKind,
    pub bounds: BoxRect,
    pub frame: BoxRect,
}

struct PendingTitle {
    kind: ReportChartTitleKind,
    bounds: BoxRect,
    position: Option<ReportTitlePosition>,
    lines: Vec<Mark>,
}

#[derive(Default)]
pub(in crate::reports::design) struct TitleLayer {
    pending: Vec<PendingTitle>,
    regions: Vec<ChartTitleRegion>,
}

impl TitleLayer {
    pub fn finish(&mut self, marks: &mut Vec<Mark>, frame: BoxRect) {
        self.pending.sort_by_key(|title| title.position.is_some());
        for mut title in self.pending.drain(..) {
            let bounds = if let Some(position) = title.position {
                let [x, y] = position.fractions();
                BoxRect {
                    x: frame.x + x * (frame.width - title.bounds.width).max(0.0),
                    y: frame.y + y * (frame.height - title.bounds.height).max(0.0),
                    ..title.bounds
                }
            } else {
                title.bounds
            };
            let dx = bounds.x - title.bounds.x;
            let dy = bounds.y - title.bounds.y;
            for mark in &mut title.lines {
                if let Mark::Text { x, top, .. } = mark {
                    *x += dx;
                    *top += dy;
                }
            }
            self.regions.push(ChartTitleRegion {
                kind: title.kind,
                bounds,
                frame,
            });
            marks.extend(title.lines);
        }
    }

    pub fn regions(&self) -> &[ChartTitleRegion] {
        &self.regions
    }
}

pub(in crate::reports::design) fn heading(
    out: &mut Drawing,
    frame: BoxRect,
    text: &str,
    format: ReportChartHeading,
    color: Rgb,
) -> f32 {
    if !format.visible || text.is_empty() {
        return 0.0;
    }
    let size = f32::from(format.size);
    let width = (report_text_width(text, size) + 0.5).min(frame.width);
    let x = frame.x
        + match format.align {
            ReportTextAlign::Left => 0.0,
            ReportTextAlign::Center => (frame.width - width) * 0.5,
            ReportTextAlign::Right => frame.width - width,
        };
    let bounds = BoxRect {
        x,
        y: frame.y,
        width,
        height: size,
    };
    out.1.pending.push(PendingTitle {
        kind: ReportChartTitleKind::Heading,
        bounds,
        position: format.position,
        lines: vec![title_text(
            [x, frame.y],
            width,
            size,
            color,
            TextRotation::None,
            text,
        )],
    });
    heading_space(text, format)
}

pub(in crate::reports::design) fn heading_space(text: &str, format: ReportChartHeading) -> f32 {
    if format.visible && !text.is_empty() && format.position.is_none() {
        f32::from(format.size) + 8.0
    } else {
        0.0
    }
}

#[derive(Clone, Copy)]
enum Dock {
    Left,
    Right,
    Bottom,
}

struct AxisTitle<'a> {
    kind: ReportChartTitleKind,
    format: &'a ReportAxisTitle,
    rotation: TextRotation,
    lines: Vec<String>,
    text_width: f32,
}

impl<'a> AxisTitle<'a> {
    fn new(
        kind: ReportChartTitleKind,
        format: &'a ReportAxisTitle,
        dock: Dock,
        outer: BoxRect,
    ) -> Self {
        let rotation = match format.orientation {
            ReportTitleOrientation::Horizontal => TextRotation::None,
            ReportTitleOrientation::Up => TextRotation::Counterclockwise,
            ReportTitleOrientation::Down => TextRotation::Clockwise,
            ReportTitleOrientation::Automatic => match dock {
                Dock::Left => TextRotation::Counterclockwise,
                Dock::Right => TextRotation::Clockwise,
                Dock::Bottom => TextRotation::None,
            },
        };
        let text = format.text.trim();
        let size = f32::from(format.size);
        let (limit, max_lines) = match (dock, rotation) {
            (Dock::Bottom, TextRotation::None) => (outer.width, 1),
            (Dock::Bottom, _) => (outer.height * 0.30, 2),
            (_, TextRotation::None) => (outer.width * 0.29, 2),
            (_, _) => (outer.height - 5.0, 2),
        };
        let limit = limit.max(1.0);
        let lines = if max_lines == 1 {
            vec![text.to_owned()]
        } else {
            wrap_report_text(text, limit, size, max_lines)
        };
        let text_width = lines
            .iter()
            .map(|line| report_text_width(line, size) + 0.4)
            .fold(0.0, f32::max)
            .min(limit);
        Self {
            kind,
            format,
            rotation,
            lines,
            text_width,
        }
    }

    fn dimensions(&self) -> [f32; 2] {
        let size = f32::from(self.format.size);
        let text_height = size + (self.lines.len().saturating_sub(1) as f32) * (size + LINE_GAP);
        if self.rotation == TextRotation::None {
            [self.text_width, text_height]
        } else {
            [text_height, self.text_width]
        }
    }

    fn reserved(&self, axis: usize) -> f32 {
        if self.format.position.is_some() {
            0.0
        } else {
            self.dimensions()[axis] + GAP
        }
    }

    fn draw(&self, out: &mut Drawing, bounds: BoxRect) {
        let size = f32::from(self.format.size);
        let color = self.format.color.unwrap_or(INK);
        let width = if self.rotation == TextRotation::None {
            bounds.width
        } else {
            bounds.height
        };
        let lines = self
            .lines
            .iter()
            .enumerate()
            .map(|(index, line)| {
                let inset = index as f32 * (size + LINE_GAP);
                let origin = match self.rotation {
                    TextRotation::None => [bounds.x, bounds.y + inset],
                    TextRotation::Counterclockwise => [bounds.x + inset, bounds.y + bounds.height],
                    TextRotation::Clockwise => [bounds.x + bounds.width - inset, bounds.y],
                };
                title_text(origin, width, size, color, self.rotation, line)
            })
            .collect();
        out.1.pending.push(PendingTitle {
            kind: self.kind,
            bounds,
            position: self.format.position,
            lines,
        });
    }
}

pub(super) struct Layout<'a> {
    pub outer: BoxRect,
    pub body: BoxRect,
    left: Option<AxisTitle<'a>>,
    right: Option<AxisTitle<'a>>,
    bottom: Option<AxisTitle<'a>>,
}

impl<'a> Layout<'a> {
    pub fn new(outer: BoxRect, series: CartesianChart<'a>) -> Self {
        use ReportChartTitleKind::{CategoryAxis, DepthAxis, SecondaryValueAxis, ValueAxis};

        let titles = series.axis_titles;
        let set = |title: &'a ReportAxisTitle, kind| {
            (!series.elements.hide_axis_titles && !title.text.trim().is_empty())
                .then_some((kind, title))
        };
        let left_value = series
            .combo
            .is_none_or(|formats| formats.iter().any(|series| !series.secondary));
        let right_value = series
            .combo
            .is_some_and(|formats| formats.iter().any(|series| series.secondary));
        let (left, bottom) = if series.style.horizontal() {
            (
                set(&titles.category, CategoryAxis),
                set(&titles.value, ValueAxis),
            )
        } else {
            (
                if left_value {
                    set(&titles.value, ValueAxis)
                } else {
                    None
                },
                set(&titles.category, CategoryAxis),
            )
        };
        let right = if right_value {
            set(&titles.secondary_value, SecondaryValueAxis)
        } else if series.style.has_depth_axis() {
            set(&titles.depth, DepthAxis)
        } else {
            None
        };
        let bottom = bottom.map(|(kind, format)| AxisTitle::new(kind, format, Dock::Bottom, outer));
        let height = outer.height - bottom.as_ref().map_or(0.0, |title| title.reserved(1));
        let sides = BoxRect { height, ..outer };
        let left = left.map(|(kind, format)| AxisTitle::new(kind, format, Dock::Left, sides));
        let right = right.map(|(kind, format)| AxisTitle::new(kind, format, Dock::Right, sides));
        let left_space = left.as_ref().map_or(0.0, |title| title.reserved(0));
        let right_space = right.as_ref().map_or(0.0, |title| title.reserved(0));
        let body = BoxRect {
            x: outer.x + left_space,
            width: outer.width - left_space - right_space,
            height,
            ..outer
        };
        Self {
            outer,
            body,
            left,
            right,
            bottom,
        }
    }

    pub fn draw(&self, out: &mut Drawing, plot_height: f32) {
        if let Some(title) = &self.bottom {
            let [width, height] = title.dimensions();
            let width = width.min(self.body.width);
            title.draw(
                out,
                BoxRect {
                    x: self.body.x + (self.body.width - width) * 0.5,
                    y: self.outer.y + self.outer.height - height - 2.0,
                    width,
                    height,
                },
            );
        }
        for (title, right) in [(self.left.as_ref(), false), (self.right.as_ref(), true)] {
            let Some(title) = title else { continue };
            let [width, height] = title.dimensions();
            let y = (self.body.y + (plot_height - height) * 0.5).clamp(
                self.body.y + 2.0,
                (self.body.y + self.body.height - height - 2.0).max(self.body.y + 2.0),
            );
            title.draw(
                out,
                BoxRect {
                    x: if right {
                        self.outer.x + self.outer.width - width
                    } else {
                        self.outer.x
                    },
                    y,
                    width,
                    height,
                },
            );
        }
    }
}

fn title_text(
    [x, top]: [f32; 2],
    width: f32,
    size: f32,
    color: Rgb,
    rotation: TextRotation,
    text: &str,
) -> Mark {
    Mark::Text {
        x,
        top,
        size,
        width,
        color,
        face: ReportTextFace::Regular,
        rotation,
        text: text.into(),
    }
}
