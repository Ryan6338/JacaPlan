use super::{BoxRect, Drawing, Mark, Rgb, labels::PointLabel};
use crate::reports::design::{FillPath, paint};
use jacaplan_core::report::{
    ReportChartFill, ReportChartMarkEffect, ReportChartPointKey, ReportPointFormat,
    ReportPointOutline, ReportPointStyle, ReportSeriesFormat, ReportSeriesKey, ReportSeriesPaint,
    ReportSeriesStyle,
};

pub struct ChartPointRegion {
    pub key: ReportChartPointKey,
    pub caption: String,
    pub color: Rgb,
    pub marker: bool,
    pub paths: Vec<Vec<[f32; 2]>>,
}

impl ChartPointRegion {
    pub fn contains(&self, [x, y]: [f32; 2]) -> bool {
        self.paths.iter().any(|path| {
            let mut inside = false;
            for (&[ax, ay], &[bx, by]) in path.iter().zip(path.iter().cycle().skip(1)) {
                if (ay > y) != (by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax {
                    inside = !inside;
                }
            }
            inside
        })
    }
}

#[derive(Default)]
pub(in crate::reports::design) struct Layer {
    pub styles: Vec<ReportPointStyle>,
    pub series_styles: Vec<ReportSeriesStyle>,
    pub regions: Vec<ChartPointRegion>,
    pub effect: ReportChartMarkEffect,
    pub plot_fill: ReportChartFill,
    shadows: Vec<Mark>,
    shadow_start: Option<usize>,
}

impl Layer {
    fn series_style(&self, series: ReportSeriesKey) -> Option<&ReportSeriesStyle> {
        self.series_styles
            .iter()
            .find(|style| style.series == series)
    }

    pub(super) fn series_paint(&self, series: ReportSeriesKey) -> ReportSeriesPaint {
        self.series_style(series)
            .map_or_else(ReportSeriesPaint::default, |style| style.paint.clone())
    }

    pub(super) fn series_format(&self, series: ReportSeriesKey) -> ReportSeriesFormat {
        self.series_style(series)
            .map_or_else(ReportSeriesFormat::default, |style| style.format)
    }

    pub(super) fn overrides(&self, point: PointLabel<'_>) -> Option<&ReportPointFormat> {
        self.styles
            .iter()
            .find(|style| style.key.series == point.series && Some(&style.key.point) == point.key)
            .map(|style| &style.format)
    }

    pub(super) fn format(&self, point: PointLabel<'_>) -> ReportPointFormat {
        let mut format = self.overrides(point).cloned().unwrap_or_default();
        if let Some(series) = self.series_style(point.series) {
            if format.fill.is_inherited() {
                format.fill = series.paint.fill.clone();
            }
            if !format.hide_outline && format.outline.is_none() {
                format.outline = series.paint.outline;
                format.hide_outline = series.paint.hide_outline;
            }
        }
        format
    }

    pub(super) fn outline(
        &self,
        color: Rgb,
        override_line: Option<ReportPointOutline>,
        hidden: bool,
    ) -> Option<ReportPointOutline> {
        if hidden {
            return None;
        }
        override_line.or_else(|| {
            (self.effect == ReportChartMarkEffect::Outline).then_some(ReportPointOutline {
                color: color.map(|channel| (u16::from(channel) * 2 / 3) as u8),
                width: 8,
            })
        })
    }

    pub(super) fn shadow(&mut self, start: usize, marks: &[Mark]) {
        if self.effect != ReportChartMarkEffect::Shadow {
            return;
        }
        const SHADOW: Rgb = [205, 214, 224];
        const OFFSET: f32 = 2.8;
        let shift = |[x, y]: [f32; 2]| [x + OFFSET, y + OFFSET];
        self.shadows
            .extend(marks[start..].iter().filter_map(|mark| match mark {
                Mark::Fill(rect, _) => Some(Mark::Fill(
                    BoxRect {
                        x: rect.x + OFFSET,
                        y: rect.y + OFFSET,
                        ..*rect
                    },
                    SHADOW,
                )),
                Mark::Polygon {
                    points,
                    fill: Some(_),
                    ..
                } => Some(Mark::Polygon {
                    points: points.iter().copied().map(shift).collect(),
                    fill: Some(SHADOW),
                    stroke: SHADOW,
                    width: 0.0,
                }),
                Mark::Slice { rim, .. } => Some(Mark::Slice {
                    rim: rim.iter().map(|pair| pair.map(shift)).collect(),
                    color: SHADOW,
                }),
                Mark::Painted { path, .. } => Some(path.offset(OFFSET).solid(SHADOW)),
                Mark::Line {
                    from, to, width, ..
                } => Some(Mark::Line {
                    from: shift(*from),
                    to: shift(*to),
                    width: *width,
                    color: SHADOW,
                }),
                _ => None,
            }));
        if !self.shadows.is_empty() {
            self.shadow_start.get_or_insert(start);
        }
    }

    pub fn finish(&mut self, marks: &mut Vec<Mark>) {
        if let Some(start) = self.shadow_start.take() {
            marks.splice(start..start, self.shadows.drain(..));
        }
    }

    pub(super) fn register(
        &mut self,
        point: PointLabel<'_>,
        color: Rgb,
        marker: bool,
        paths: Vec<Vec<[f32; 2]>>,
    ) {
        if let Some(key) = point.identity() {
            let color = self
                .series_style(point.series)
                .and_then(|style| style.paint.fill.representative_color(color))
                .unwrap_or(color);
            self.regions.push(ChartPointRegion {
                key,
                caption: point.caption(),
                color,
                marker,
                paths,
            });
        }
    }
}

pub(super) fn corners(rect: BoxRect) -> Vec<[f32; 2]> {
    paint::corners(rect).into()
}

pub(super) fn polygon(
    out: &mut Drawing,
    points: Vec<[f32; 2]>,
    fill: Option<Rgb>,
    outline: Option<ReportPointOutline>,
) {
    if points.len() >= 3 && (fill.is_some() || outline.is_some()) {
        let (stroke, width) = outline.map_or((fill.unwrap_or_default(), 0.0), |outline| {
            (outline.color, f32::from(outline.width) / 10.0)
        });
        out.0.push(Mark::Polygon {
            points,
            fill,
            stroke,
            width,
        });
    }
}

pub(in crate::reports::design) fn bar(
    out: &mut Drawing,
    point: PointLabel<'_>,
    rect: BoxRect,
    color: Rgb,
) {
    let format = out.4.format(point);
    let outline = out.4.outline(
        format.fill_color(color).unwrap_or(color),
        format.outline,
        format.hide_outline,
    );
    let start = out.0.len();
    paint_point(out, FillPath::Rect(rect), &format.fill, color, outline);
    out.4.shadow(start, &out.0);
    out.4.register(point, color, false, vec![corners(rect)]);
}

pub(super) fn rectangle(
    out: &mut Drawing,
    rect: BoxRect,
    fill: Option<Rgb>,
    outline: Option<ReportPointOutline>,
) {
    if outline.is_some() {
        polygon(out, corners(rect), fill, outline);
    } else if let Some(color) = fill {
        out.0.push(Mark::Fill(rect, color));
    }
}

pub(super) fn paint_point(
    out: &mut Drawing,
    path: FillPath,
    fill: &ReportChartFill,
    inherited: Rgb,
    outline: Option<ReportPointOutline>,
) {
    let solid = match fill {
        ReportChartFill::Inherit => Some(inherited),
        ReportChartFill::Solid(color) => Some(*color),
        _ => None,
    };
    match path {
        FillPath::Rect(rect)
            if !matches!(
                fill,
                ReportChartFill::Gradient(_) | ReportChartFill::Picture { .. }
            ) =>
        {
            rectangle(out, rect, solid, outline);
        }
        FillPath::Polygon(points)
            if !matches!(
                fill,
                ReportChartFill::Gradient(_) | ReportChartFill::Picture { .. }
            ) =>
        {
            polygon(out, points, solid, outline);
        }
        path => {
            let outlines = outline.map_or_else(Vec::new, |_| outline_paths(&path));
            out.paint(path, fill, Some(inherited));
            for contour in outlines {
                polygon(out, contour, None, outline);
            }
        }
    }
}

fn outline_paths(path: &FillPath) -> Vec<Vec<[f32; 2]>> {
    if let FillPath::Slice(rim) = path
        && rim.first() == rim.last()
    {
        let mut paths = vec![rim.iter().map(|pair| pair[0]).collect()];
        if rim.windows(2).any(|pair| pair[0][1] != pair[1][1]) {
            paths.push(rim.iter().map(|pair| pair[1]).collect());
        }
        paths
    } else {
        vec![path.contour().into_owned()]
    }
}
