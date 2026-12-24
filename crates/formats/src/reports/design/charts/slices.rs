//! Radial plots are built from one angular partition per measure.
//! Top faces, extruded faces and selectable contours use the same samples.
use super::*;
use jacaplan_core::report::{ReportChartFill, ReportSliceColors};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

type XY = [f32; 2];
type Series<'a> = (ReportSeriesKey, &'a str, usize);

struct Disc {
    center: XY,
    radius: f32,
    tilt: f32,
    thickness: f32,
    angle: f64,
    legend_x: f32,
}

impl Disc {
    fn layout(
        area: BoxRect,
        style: ReportChart,
        options: ReportChartElements,
        outside: bool,
    ) -> Self {
        let depth = options.depth;
        let (tilt, extrusion, rotation) = if style.three_dimensional() {
            (
                0.35 + 0.65 * f32::from(depth.elevation).to_radians().sin(),
                0.0018 * f32::from(depth.depth_percent),
                f64::from(depth.rotation),
            )
        } else {
            (1., 0., 0.)
        };
        let (radius, center, legend_x) = if outside {
            let w = area.width * if options.legend { 0.73 } else { 1. };
            let r = (w * 0.28).min(area.height * 0.43 / (tilt + extrusion * 0.5));
            (
                r,
                [
                    area.x + w * 0.5,
                    area.y + (area.height - r * extrusion) * 0.5,
                ],
                area.x + w + 5.,
            )
        } else {
            let max_width = area.width * if options.legend { 0.5 } else { 0.98 };
            let r = 0.5 * max_width.min(0.98 * area.height / (tilt + extrusion * 0.5));
            (
                r,
                [
                    area.x
                        + if options.legend {
                            r + 1.
                        } else {
                            area.width * 0.5
                        },
                    area.y + 1. + tilt * r,
                ],
                area.x + 2. * r + 10.,
            )
        };
        Self {
            center,
            radius,
            legend_x,
            tilt,
            thickness: radius * extrusion,
            angle: (rotation + f64::from(options.slices.first_angle)).to_radians() - FRAC_PI_2,
        }
    }

    fn point(&self, angle: f64, r: f32) -> XY {
        let (s, c) = angle.sin_cos();
        [
            self.center[0] + r * c as f32,
            self.center[1] + r * self.tilt * s as f32,
        ]
    }

    fn rim(&self, from: f64, to: f64, radii: [f32; 2]) -> Vec<[XY; 2]> {
        let n = ((to - from) / 0.09).ceil().max(1.) as usize;
        (0..=n)
            .map(|i| {
                let angle = if i == n {
                    to
                } else {
                    from + (to - from) * i as f64 / n as f64
                };
                let angle = if (angle - self.angle - TAU).abs() < 1e-9 {
                    self.angle
                } else {
                    angle
                };
                radii.map(|r| self.point(angle, r))
            })
            .collect()
    }

    // Only the front half of the outer circumference has a visible wall.
    // Traverse from left to right to keep every wall's hit path consistent.
    fn walls(&self, from: f64, to: f64) -> Vec<FillPath> {
        let mut result = Vec::new();
        if self.thickness > 0. {
            let first = (from / TAU).floor() as i32;
            for turn in first..=first + 1 {
                let start = f64::from(turn) * TAU;
                let lo = start.max(from);
                let hi = (start + PI).min(to);
                if hi - lo < 1e-9 {
                    continue;
                }
                let mut rim = self.rim(lo, hi, [self.radius; 2]);
                rim.reverse();
                for pair in &mut rim {
                    pair[1][1] += self.thickness;
                }
                result.push(FillPath::Slice(rim));
            }
        }
        result
    }
}

struct Outside {
    label: Label,
    anchor: XY,
    color: Rgb,
}

fn annotations(
    out: &mut Drawing,
    items: &mut [Outside],
    disc: &Disc,
    bounds: BoxRect,
    format: ReportDataLabelFormat,
) {
    // Place leaders down each side in vertical order. Pack towards the
    // centre if the last item would run over the bottom edge.
    for right in [false, true] {
        let mut list: Vec<_> = items
            .iter()
            .filter(|a| (a.anchor[0] >= disc.center[0]) == right)
            .collect();
        list.sort_by(|a, b| a.anchor[1].total_cmp(&b.anchor[1]));
        let edge = disc.center[0]
            + if right {
                disc.radius + 8.
            } else {
                -disc.radius - 8.
            };
        let mut bottom = bounds.y + 1.;
        let mut needed = 1.;
        let mut boxes = Vec::new();
        for item in &list {
            let l = &item.label;
            needed += l.height + 4.;
            if needed > bounds.height {
                break;
            }
            let room = if right {
                disc.legend_x.min(bounds.x + bounds.width) - edge
            } else {
                edge - bounds.x
            };
            let width = l.width.min((room - 2.).max(0.));
            let x = if right { edge } else { edge - width };
            let y = bottom.max(item.anchor[1] - l.height * 0.5);
            boxes.push(l.rect(x, y, width));
            bottom = y + l.height + 4.;
        }
        bottom = bounds.y + bounds.height - 4.;
        for rect in boxes.iter_mut().rev() {
            rect.y = rect.y.min(bottom - rect.height).max(bounds.y);
            bottom = rect.y - 4.;
        }
        let mut boxes = boxes.into_iter();
        for a in list {
            // An explicit position or custom text can still be placed when
            // the automatic callout column has run out of vertical space.
            let Some(rect) = boxes.next() else {
                out.2.place(&a.label, a.anchor, None, format, None, None);
                continue;
            };
            let elbow = [
                edge + if right { -4. } else { 4. },
                rect.y + rect.height * 0.5,
            ];
            out.2.place(
                &a.label,
                a.anchor,
                Some((rect, INK)),
                format,
                (format.position == ReportDataLabelPosition::Callout).then_some(WHITE),
                Some(labels::Leader {
                    elbow: Some(elbow),
                    color: a.color,
                }),
            );
        }
    }
}

fn sector(
    out: &mut Drawing,
    disc: &Disc,
    point: PointLabel<'_>,
    angles: [f64; 2],
    radii: [f32; 2],
    color: Rgb,
) -> Rgb {
    let [start, end] = angles;
    let cap = FillPath::Slice(disc.rim(start, end, radii));
    let format = out.4.format(point);
    let visible = format.fill_color(color).unwrap_or(color);
    let outline = out.4.outline(visible, format.outline, format.hide_outline);
    let mut contours = vec![cap.contour().into_owned()];
    let first = out.0.len();
    for side in disc.walls(start, end) {
        contours.push(side.contour().into_owned());
        let fill = depth::shaded_fill(&format.fill, depth::darken);
        points::paint_point(out, side, &fill, color.map(depth::darken), outline);
    }
    points::paint_point(out, cap, &format.fill, color, outline);
    out.4.shadow(first, &out.0);
    out.4.register(point, color, false, contours);
    format.fill.representative_color(visible).unwrap_or(visible)
}

struct Category<'a> {
    title: &'a str,
    key: Option<&'a ReportPointKey>,
    values: Vec<f64>,
    color: Rgb,
}

pub(in crate::reports::design) fn draw(
    out: &mut Drawing,
    area: BoxRect,
    points: &[Point],
    series: &[Series<'_>],
    accent: Rgb,
    style: ReportChart,
    appearance: &ReportAppearance,
) {
    let options = appearance.chart;
    let fmt = options.data_label_format;
    let message = |out: &mut Drawing, s: &str| out.text(area.x, area.y, area.width, 10., MUTED, s);
    if area.height < 50. {
        message(out, "Chart needs more height");
        return;
    }
    let series = if style.pie() && !series.is_empty() {
        &series[..1]
    } else {
        series
    };
    let n = series.len();
    let hidden = &appearance.chart_filter.hidden_categories;
    let mut categories = Vec::new();
    let mut visible = false;
    let palette = |i| style::series_color(accent, options.palette, i);
    let mut next_color = 0;
    for p in points {
        let suppressed = p.key.as_ref().is_some_and(|k| {
            let category = match series.first() {
                Some((ReportSeriesKey::Summary(summary), _, _)) => {
                    ReportChartCategoryKey::preset(*summary, k.clone())
                }
                _ => ReportChartCategoryKey::Point(k.clone()),
            };
            hidden.contains(&category)
        });
        visible |= !suppressed;
        let values: Vec<_> = (0..n)
            .map(|col| p.values.get(col).copied().flatten().unwrap_or(0.))
            .collect();
        let i = next_color;
        next_color += usize::from(values.iter().any(|v| *v > 0.));
        if suppressed {
            continue;
        }
        if values.iter().any(|v| *v < 0.) {
            message(out, "Pie and doughnut charts need non-negative values");
            return;
        }
        if values.iter().any(|v| *v > 0.) {
            categories.push(Category {
                title: &p.label,
                key: p.key.as_ref(),
                values,
                color: palette(i),
            });
        }
    }
    if categories.is_empty() {
        message(
            out,
            if !visible && !points.is_empty() {
                "All chart categories are hidden"
            } else {
                "No positive values"
            },
        );
        return;
    }
    let limit = ((area.height - 9.) / 15.).floor().clamp(2., 12.) as usize;
    let other = ReportPointKey::Other;
    if categories.len() > limit {
        let color = categories[limit - 1].color;
        let mut values = vec![0.; n];
        for category in categories.drain(limit - 1..) {
            for (value, add) in values.iter_mut().zip(category.values) {
                *value += add;
            }
        }
        categories.push(Category {
            title: "Other",
            key: Some(&other),
            values,
            color,
        });
    }
    let by_series = options.slices.colors == ReportSliceColors::Series;
    let series_colors: Vec<_> = series
        .iter()
        .map(|s| {
            out.4
                .series_format(s.0)
                .color
                .unwrap_or_else(|| palette(s.2))
        })
        .collect();
    let show = |s: Series<'_>| {
        appearance
            .series_format(s.0)
            .shows_data_labels(options.data_labels)
    };
    let outside = series.iter().copied().any(show)
        && matches!(
            fmt.position.for_style(style),
            ReportDataLabelPosition::OutsideEnd | ReportDataLabelPosition::Callout
        );
    let disc = Disc::layout(area, style, options, outside);
    out.plot_fill(
        FillPath::Rect(BoxRect {
            x: disc.center[0] - disc.radius,
            y: disc.center[1] - disc.radius * disc.tilt,
            width: disc.radius * 2.,
            height: disc.radius * 2. * disc.tilt + disc.thickness,
        }),
        None,
    );
    let hole = if style.pie() {
        0.
    } else {
        disc.radius * f32::from(options.slices.hole_percent) * 0.01
    };
    let band = (disc.radius - hole) / n as f32;
    let mut externals = Vec::new();
    let mut shares = vec![String::new(); categories.len()];
    for (j, &s) in series.iter().enumerate() {
        let (key, name, _) = s;
        let total = categories.iter().map(|c| c.values[j]).sum::<f64>();
        if total <= 0. {
            continue;
        }
        let inner = hole + j as f32 * band;
        let outer = if j + 1 == n {
            disc.radius
        } else {
            inner + band - (band * 0.25).min(1.)
        };
        let mut running = 0.;
        for (i, c) in categories.iter().enumerate() {
            let value = c.values[j];
            if value <= 0. {
                continue;
            }
            let angle = |v: f64| disc.angle + TAU * (v / total);
            let start = angle(running);
            running += value;
            let end = angle(running);
            let point = PointLabel {
                key: c.key,
                series: key,
                category: c.title,
                name,
            };
            let color = if by_series { series_colors[j] } else { c.color };
            let ink = sector(out, &disc, point, [start, end], [outer, inner], color);
            let pct = format!("{:.0}%", value / total * 100.);
            if n == 1 {
                shares[i].clone_from(&pct);
            }
            if show(s)
                && let Some(label) = out
                    .2
                    .label(fmt, style, point, || axis_value(value), Some(pct))
            {
                let mid = (start + end) / 2.;
                let anchor = disc.point(mid, outer);
                if outside {
                    externals.push(Outside {
                        label,
                        anchor,
                        color: ink,
                    });
                } else {
                    let r = if inner > 0. {
                        (outer + inner) * 0.5
                    } else {
                        outer * 0.72
                    };
                    let bounds = label.centered(disc.point(mid, r));
                    let fits = outer - inner >= label.height + 2.
                        && value / total >= 0.06
                        && labels::contains(area, bounds);
                    out.2.place(
                        &label,
                        anchor,
                        fits.then_some((bounds, labels::contrast(ink))),
                        fmt,
                        None,
                        None,
                    );
                }
            }
        }
    }
    if options.legend {
        let use_names = by_series && n > 1;
        let rows = if use_names { n } else { categories.len() };
        let x = disc.legend_x;
        for i in 0..rows {
            let y = area.y + 15. * i as f32;
            if y + 9. > area.y + area.height {
                break;
            }
            let (title, color, fill) = if use_names {
                let s = series[i];
                (s.1, series_colors[i], out.4.series_paint(s.0).fill)
            } else {
                let c = &categories[i];
                (c.title, c.color, ReportChartFill::Inherit)
            };
            out.paint(
                FillPath::Rect(BoxRect {
                    x,
                    y: y + 3.,
                    width: 7.,
                    height: 7.,
                }),
                &fill,
                Some(color),
            );
            let end = area.x + area.width;
            out.text(
                x + 10.,
                y,
                (end - x - 10. - if n == 1 { 24. } else { 0. }).max(0.),
                9.,
                INK,
                title,
            );
            if n == 1 {
                out.text(end - 25., y, 25., 9., MUTED, &shares[i]);
            }
        }
    }
    annotations(out, &mut externals, &disc, area, fmt);
}
