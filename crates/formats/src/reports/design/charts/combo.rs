//! Plan the two numeric axes independently, then paint by geometry. Group
//! membership must not change series keys or source columns in the data grid.
use super::*;
pub(in crate::reports::design) fn legend_name<'a>(
    name: &'a str,
    formats: Option<&[ResolvedComboSeries<'_>]>,
    index: usize,
) -> Cow<'a, str> {
    if formats.is_some_and(|s| s[index].secondary) {
        format!("{name} (right axis)").into()
    } else {
        name.into()
    }
}

pub(in crate::reports::design) fn axis_caption(formats: &[ResolvedComboSeries<'_>]) -> String {
    let mut units = [Vec::new(), Vec::new()];
    for item in formats {
        let list = &mut units[usize::from(item.secondary)];
        if !item.unit.is_empty() && !list.contains(&item.unit) {
            list.push(item.unit);
        }
    }
    ["Left", "Right"]
        .into_iter()
        .zip(units)
        .filter(|(_, u)| !u.is_empty())
        .map(|(side, u)| format!("{side}: {}", u.join(", ")))
        .collect::<Vec<_>>()
        .join("  ·  ")
}

struct Batch<'a> {
    percent: bool,
    side: usize,
    kind: ReportChart,
    rows: Vec<PlotRow<'a>>,
    colors: Vec<Rgb>,
    names: Vec<&'a str>,
    formats: Vec<ReportSeriesFormat>,
    keys: Vec<ReportSeriesKey>,
}
impl<'a> Batch<'a> {
    fn collect(data: CartesianChart<'a>, specs: &[ResolvedComboSeries<'_>]) -> Vec<Self> {
        let mut batches = Vec::new();
        for (i, spec) in specs.iter().enumerate() {
            if specs[..i]
                .iter()
                .any(|s| s.secondary == spec.secondary && s.style == spec.style)
            {
                continue;
            }
            let indices: Vec<_> = specs
                .iter()
                .enumerate()
                .filter_map(|(j, s)| {
                    (s.secondary == spec.secondary && s.style == spec.style).then_some(j)
                })
                .collect();
            let rows = data
                .points
                .iter()
                .map(|p| {
                    let values: Vec<_> = indices.iter().map(|&j| p.values[j]).collect();
                    PlotRow {
                        name: &p.label,
                        key: p.key.as_ref(),
                        bands: stack::bands(&values, spec.style),
                    }
                })
                .collect();
            batches.push(Self {
                percent: spec.unit == "%",
                side: usize::from(spec.secondary),
                kind: spec.style,
                rows,
                colors: indices.iter().map(|&j| data.colors[j]).collect(),
                names: indices.iter().map(|&j| data.names[j]).collect(),
                formats: indices.iter().map(|&j| data.formats[j]).collect(),
                keys: indices.iter().map(|&j| data.keys[j]).collect(),
            });
        }
        batches
    }
    fn series(&self) -> PlottedSeries<'_> {
        PlottedSeries {
            colors: &self.colors,
            formats: &self.formats,
            names: &self.names,
            keys: &self.keys,
        }
    }
    fn slots(&self) -> usize {
        if self.kind.trend() {
            0
        } else if self.kind.stacked() {
            1
        } else {
            self.keys.len()
        }
    }
}

pub(super) fn draw(
    out: &mut Drawing,
    span: PlotSpan<'_>,
    data: CartesianChart<'_>,
    formats: &[ResolvedComboSeries<'_>],
    mut table: Option<table::Layout>,
) {
    let groups = Batch::collect(data, formats);
    let elements = data.elements;
    let mut frame = span.rect;
    let mut notices = Vec::new();
    let axes = [0, 1].map(|side| {
        let entries = || formats.iter().filter(|f| usize::from(f.secondary) == side);
        entries().next()?;
        let percent = entries().all(|f| f.unit == "%");
        let axis = elements.axis_at(side == 1, percent);
        let mut log = stack::LogData::default();
        let mut range = [0_f64; 2];
        for batch in groups.iter().filter(|g| g.side == side) {
            let (lo, hi) = stack::range(&batch.rows, batch.kind, batch.percent);
            range = [range[0].min(lo), range[1].max(hi)];
            log.add(&batch.rows);
        }
        if let Some(base) = axis.log_base {
            notices.push(format!(
                "{}: {}",
                ["Left", "Right"][side],
                log.caption(base.get())
            ));
        }
        let scale = Scale::for_plot(
            range[0],
            range[1],
            if frame.height >= 85. { 5 } else { 3 },
            axis,
            log.positive,
        )
        .with_percentage(percent);
        Some((scale, axis))
    });
    if groups.is_empty() {
        return;
    }
    log_notice(out, &mut frame, notices.join("  ·  "));
    let count = groups.iter().map(Batch::slots).sum();
    let render_axes = |frame: BoxRect, stub: f32| {
        let mut grid = Drawing::default();
        grid.4.plot_fill = out.4.plot_fill.clone();
        let plot = label_headroom(frame, elements, data.plotted_series());
        let layout = vertical_plot(
            &mut grid,
            plot,
            axes.each_ref().map(|a| a.as_ref().map(|(s, f)| (s, *f))),
            elements,
            stub,
            span.categories,
        );
        (layout, grid)
    };
    let (mut axes_layout, mut grid) = render_axes(frame, table.as_ref().map_or(0., |t| t.stub));
    if let Some(t) = &table
        && !table::Layout::fits_cells(axes_layout.rect.width, data.points)
    {
        frame.height += t.height + 3. - 13.;
        table = None;
        (axes_layout, grid) = render_axes(frame, 0.);
        table::fit_notice(out, frame);
    }
    out.0.append(&mut grid.0);
    let plot = PlotSpan {
        rect: axes_layout.rect,
        ..span
    };
    if let Some(t) = &table {
        t.draw(out, frame.x, plot.rect, data);
    }
    let scale = |g: &Batch<'_>| axes[g.side].as_ref().unwrap().0.with_percentage(g.percent);
    for g in groups.iter().filter(|g| g.kind.area()) {
        area::fill(out, plot, &g.rows, g.series(), &scale(g));
    }
    let mut first = 0;
    for g in groups.iter().filter(|g| !g.kind.trend()) {
        let slots = ColumnSlots {
            first,
            count,
            stacked: g.kind.stacked(),
            leading_labels: true,
            label_area: frame,
        };
        column_chart(out, plot, &g.rows, g.series(), &scale(g), slots, elements);
        first += g.slots();
    }
    for g in groups.iter().filter(|g| g.kind.trend()) {
        line_chart(out, plot, &g.rows, g.series(), &scale(g), elements, true);
    }
    if elements.axes {
        axes_layout.category_labels(
            data.points,
            span.categories,
            elements.category_axis,
            table.is_some(),
        );
    }
    out.0.extend(axes_layout.overlay.0);
}
