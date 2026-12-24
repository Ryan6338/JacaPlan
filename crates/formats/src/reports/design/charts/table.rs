//! A compact data grid under the plot uses original values, even for
//! normalized or logarithmic displays. All coordinates are report points.
use super::{
    BoxRect, CartesianChart, Drawing, INK, LINE, MUTED, Point, axis_value, report_text_width, style,
};
use jacaplan_core::report::ReportChartTableFormat;
const ROW: f32 = 14.;
const SIZE: f32 = 8.;

pub(super) struct Layout {
    pub height: f32,
    pub stub: f32,
    format: ReportChartTableFormat,
}

impl Layout {
    pub fn for_chart(
        chart: BoxRect,
        points: &[Point],
        names: &[&str],
        format: ReportChartTableFormat,
    ) -> Option<Self> {
        let height = (names.len() + 1) as f32 * ROW;
        let margin = if format.legend_keys { 19. } else { 10. };
        let desired = names
            .iter()
            .map(|s| report_text_width(s, SIZE) + margin)
            .fold(45_f32, f32::max);
        let stub = desired.min(chart.width * 0.32);
        (height + 45. <= chart.height
            && height <= chart.height * 0.5
            && Self::fits_cells(chart.width * 0.68 - 6., points))
        .then_some(Self {
            height,
            stub,
            format,
        })
    }
    pub fn fits_cells(width: f32, points: &[Point]) -> bool {
        width >= 24. * points.len() as f32
    }
    pub fn draw(&self, out: &mut Drawing, x: f32, plot: BoxRect, chart: CartesianChart<'_>) {
        let top = plot.y + plot.height + 3.;
        let end = plot.x + plot.width;
        let bottom = top + self.height;
        let col_width = plot.width / chart.points.len().max(1) as f32;
        let column = |i: usize| plot.x + col_width * i as f32;
        let row = |i: usize| top + ROW * i as f32;
        let h = |out: &mut Drawing, y| out.line([x, y], [end, y], 0.5, LINE);
        let v = |out: &mut Drawing, x| out.line([x, top], [x, bottom], 0.5, LINE);
        if self.format.horizontal_borders {
            for i in 1..=chart.names.len() {
                h(out, row(i));
            }
        }
        if self.format.vertical_borders {
            for i in 0..chart.points.len() {
                v(out, column(i));
            }
        }
        if self.format.outline {
            h(out, top);
            h(out, bottom);
            v(out, x);
            v(out, end);
        }
        for (i, &name) in chart.names.iter().enumerate() {
            let y = row(i + 1);
            let mut start = x + 4.;
            if self.format.legend_keys {
                style::legend_key(
                    out,
                    [start, y + 5.],
                    6.,
                    chart.combo.map_or(chart.style, |c| c[i].style),
                    chart.formats[i],
                    chart.colors[i],
                    chart.keys[i],
                );
                start += 9.;
            }
            out.text(start, y + 3., plot.x - start - 3., SIZE, INK, name);
        }
        for (i, point) in chart.points.iter().enumerate() {
            let mut cell = |line: usize, text: &str| {
                let inset = ((col_width - report_text_width(text, SIZE)) * 0.5).max(3.);
                out.text(
                    column(i) + inset,
                    row(line) + 3.,
                    col_width - inset - 3.,
                    SIZE,
                    INK,
                    text,
                );
            };
            cell(0, &point.label);
            for (j, value) in point.values.iter().enumerate() {
                if let Some(n) = value {
                    cell(j + 1, &axis_value(*n));
                }
            }
        }
    }
}

pub(super) fn fit_notice(out: &mut Drawing, plot: BoxRect) {
    out.text(
        plot.x,
        plot.y + plot.height + 1.,
        plot.width,
        9.,
        MUTED,
        "Enlarge the chart or show fewer values to fit its data table",
    );
}
