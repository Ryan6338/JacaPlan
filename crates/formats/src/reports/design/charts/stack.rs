//! Translate categories into plot coordinates. A row always keeps its series
//! indices, including gaps, so label and point overrides remain attached.
use super::{Point, ReportChart, ReportPointKey, axis_value};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Band {
    pub base: f64,
    pub tip: f64,
    pub contribution: f64,
}
pub(super) struct PlotRow<'a> {
    pub name: &'a str,
    pub key: Option<&'a ReportPointKey>,
    pub bands: Vec<Option<Band>>,
}

pub(super) fn rows(points: &[Point], style: ReportChart) -> Vec<PlotRow<'_>> {
    points
        .iter()
        .map(|p| PlotRow {
            name: &p.label,
            key: p.key.as_ref(),
            bands: bands(&p.values, style),
        })
        .collect()
}

pub(super) fn bands(values: &[Option<f64>], style: ReportChart) -> Vec<Option<Band>> {
    // Share calculations can overflow even though each input is finite.
    // Divide by the largest magnitude first, so every summand is at most 1.
    let magnitude = values
        .iter()
        .flatten()
        .filter(|n| n.is_finite())
        .map(|n| n.abs())
        .fold(0., f64::max);
    let normalize = style.normalized() && magnitude != 0.;
    let divisor = if normalize {
        values
            .iter()
            .flatten()
            .filter(|n| n.is_finite())
            .map(|n| n.abs() / magnitude)
            .sum::<f64>()
    } else {
        1.
    };
    let mut totals = [0.; 2];
    values
        .iter()
        .map(|&value| {
            let value = value.filter(|n| n.is_finite())?;
            let contribution = if normalize {
                (value / magnitude) / divisor * 100.
            } else {
                value
            };
            // Bars diverge from zero. Lines and areas have a single running sum.
            let lane = usize::from(!style.trend() && value < 0.);
            let base = totals[lane];
            let tip = (base + contribution).clamp(f64::MIN, f64::MAX);
            if style.stacked() {
                totals[lane] = tip;
            }
            Some(Band {
                base,
                tip,
                contribution,
            })
        })
        .collect()
}

fn tips<'a>(rows: &'a [PlotRow<'_>]) -> impl Iterator<Item = f64> + 'a {
    rows.iter()
        .flat_map(|r| r.bands.iter().flatten().map(|b| b.tip))
}

pub(super) fn range(
    rows: &[PlotRow<'_>],
    style: ReportChart,
    percentage_source: bool,
) -> (f64, f64) {
    let (min, max) = tips(rows).fold((0_f64, 0_f64), |(l, h), v| (l.min(v), h.max(v)));
    if style.normalized() {
        return (
            if min < 0. { -100. } else { 0. },
            if max > 0. || min == 0. { 100. } else { 0. },
        );
    }
    (
        min,
        if percentage_source {
            max.max(100.)
        } else {
            max
        },
    )
}

#[derive(Default)]
pub(super) struct LogData {
    pub positive: Option<[f64; 2]>,
    omitted: bool,
}
impl LogData {
    pub fn add(&mut self, rows: &[PlotRow<'_>]) {
        for value in tips(rows) {
            if value > 0. {
                let [lo, hi] = self.positive.unwrap_or([value; 2]);
                self.positive = Some([lo.min(value), hi.max(value)]);
            } else {
                self.omitted = true;
            }
        }
    }
    pub fn caption(&self, base: f64) -> String {
        let note = match (self.positive, self.omitted) {
            (None, _) => " · No positive values",
            (_, true) => " · Nonpositive values omitted",
            _ => "",
        };
        format!("Log base {}{note}", axis_value(base))
    }
}
