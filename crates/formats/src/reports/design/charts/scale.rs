//! Value scales shared by the flat and projected renderers.
mod log;
use super::{ReportValueAxis, axis_value};
use jacaplan_core::report::{ReportAxisUnits, ReportTickMark};

#[derive(Clone, Copy, Debug)]
pub(super) struct Scale {
    domain: [f64; 2],
    spacing: f64,
    reverse: bool,
    percent: bool,
    base: Option<f64>,
}

// Decimal ticks follow a 1, 2, 2.5, 5 progression. Only expand the
// domain when choosing automatic bounds, never when placing fixed ticks.
fn step(span: f64, limit: u8) -> f64 {
    let raw = span / f64::from(limit.max(1));
    let unit = 10_f64.powf(raw.log10().floor()).max(f64::from_bits(1));
    [1., 2., 2.5, 5., 10.]
        .into_iter()
        .map(|m| m * unit)
        .find(|&x| x >= raw * (1. - 1e-12))
        .unwrap_or(span)
        .min(f64::MAX)
}

impl Scale {
    pub fn for_plot(
        low: f64,
        high: f64,
        intervals: u8,
        axis: ReportValueAxis,
        positive: Option<[f64; 2]>,
    ) -> Self {
        if let Some(base) = axis.log_base {
            let base = base.get();
            let (lo, hi) = log::limits(base, positive, axis);
            return Self {
                domain: [lo, hi],
                spacing: 1.,
                reverse: axis.reverse,
                percent: false,
                base: Some(base),
            };
        }
        Self::for_axis(low, high, intervals, axis)
    }
    pub fn for_axis(low: f64, high: f64, intervals: u8, axis: ReportValueAxis) -> Self {
        let mut scale = Self::cover(low, high, intervals);
        let [lo, hi] = &mut scale.domain;
        if let Some(x) = axis.minimum {
            *lo = x.get();
        }
        if let Some(x) = axis.maximum {
            *hi = x.get();
        }
        if *lo >= *hi {
            let pad = scale.spacing.max(
                (if axis.minimum.is_some() {
                    lo.abs()
                } else {
                    hi.abs()
                }) * 0.25,
            );
            if axis.maximum.is_some() {
                *lo = *hi - pad;
            } else {
                *hi = *lo + pad;
            }
        }
        if axis.minimum.is_some() || axis.maximum.is_some() {
            scale.spacing = Self::cover(*lo, *hi, intervals).spacing;
        }
        if let Some(unit) = axis.major_unit {
            scale.spacing = unit.get();
        }
        scale.reverse = axis.reverse;
        scale
    }

    pub fn cover(low: f64, high: f64, intervals: u8) -> Self {
        let (domain, spacing) = if low < high {
            let mut spacing = step((high - low).min(f64::MAX), intervals);
            let mut domain = [low, high];
            for _ in 0..4 {
                let start = (low / spacing).floor();
                let end = (high / spacing).ceil();
                domain = [
                    (start * spacing).min(low).max(f64::MIN),
                    (end * spacing).max(high).min(f64::MAX),
                ];
                if end - start <= f64::from(intervals.max(2)) {
                    break;
                }
                spacing = step((end - start) * spacing, intervals.max(2));
            }
            (domain, spacing)
        } else if low == 0. {
            ([0., 1.], 0.25)
        } else {
            return Self::cover(low.min(0.), high.max(0.), intervals);
        };
        Self {
            domain,
            spacing,
            base: None,
            percent: false,
            reverse: false,
        }
    }
    pub fn with_percentage(mut self, percentage: bool) -> Self {
        self.percent = percentage;
        self
    }
    fn stride(&self, unit: f64, limit: u8) -> f64 {
        let [lo, hi] = self.domain;
        let skip = (((hi - lo) / unit) / f64::from(limit.max(1)) - 1e-12)
            .ceil()
            .max(1.);
        if skip.is_finite() {
            unit * skip
        } else {
            step(hi - lo, limit)
        }
    }
    pub fn ticks(&self, limit: u8) -> std::vec::IntoIter<f64> {
        let [lo, hi] = self.domain;
        if let Some(base) = self.base {
            return log::ticks(base, lo, hi, limit.max(1)).into_iter();
        }
        let stride = self.stride(self.spacing, limit);
        let mut result = Vec::new();
        for i in 0..=limit {
            let v = lo + stride * f64::from(i);
            if v > hi + stride * 1e-10 {
                break;
            }
            result.push(v.clamp(lo, hi));
        }
        result.into_iter()
    }

    pub fn minor_ticks(
        &self,
        axis: ReportValueAxis,
        major_limit: u8,
        limit: u8,
    ) -> std::vec::IntoIter<f64> {
        if axis.minor_ticks == ReportTickMark::None || limit == 0 {
            return Vec::new().into_iter();
        }
        let [lo, hi] = self.domain;
        if let Some(base) = self.base {
            return log::minor_ticks(base, lo, hi, major_limit.max(1), limit).into_iter();
        }
        let major = self.stride(self.spacing, major_limit);
        let unit = axis.minor_unit.map_or(major / 4., |n| n.get());
        let space = self.stride(unit, limit);
        (1..=limit)
            .filter_map(|i| {
                let delta = space * f64::from(i);
                let q = delta / major;
                let value = lo + delta;
                (value < hi && (q - q.round()).abs() > 1e-9).then_some(value)
            })
            .collect::<Vec<_>>()
            .into_iter()
    }
    pub fn label(&self, value: f64, axis: ReportValueAxis) -> String {
        let (divisor, suffix) = match axis.display_units {
            ReportAxisUnits::AsMeasured => (1., ""),
            ReportAxisUnits::Thousands => (1e3, "k"),
            ReportAxisUnits::Millions => (1e6, "M"),
            ReportAxisUnits::Billions => (1e9, "B"),
        };
        let v = value / divisor;
        let digits = axis.decimals.map_or_else(
            || (-((self.spacing / divisor).log10()).floor()).clamp(2., 12.) as usize,
            usize::from,
        );
        let mut text = if axis.decimals.is_some() {
            if v.abs() >= 1e9 {
                format!("{v:.digits$e}")
            } else {
                format!("{v:.digits$}")
            }
        } else if self.base.is_some()
            || axis_value(v) != axis_value(v + self.spacing / divisor)
            || v.abs() >= 1e15
            || (v.abs() >= 1e5 && digits >= 10)
        {
            axis_value(v)
        } else {
            format!("{v:.digits$}")
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_owned()
        };
        if text.starts_with('-') && text[1..].chars().all(|c| c == '0' || c == '.') {
            text.remove(0);
        }
        text.push_str(suffix);
        if self.percent {
            text.push('%');
        }
        text
    }

    pub fn contribution(&self, value: f64) -> String {
        let mut s = axis_value(value);
        if self.percent {
            s.push('%');
        }
        s
    }
    pub fn bounds(&self) -> [f64; 2] {
        self.domain
    }
    pub fn contains(&self, x: f64) -> bool {
        self.domain[0] <= x && x <= self.domain[1]
    }
    pub fn plottable(&self, x: f64) -> bool {
        x.is_finite() && (self.base.is_none() || x > 0.)
    }
    pub fn coordinate(&self, x: f64) -> f64 {
        if self.base.is_some() {
            log::coordinate(self.domain[0], x)
        } else {
            x
        }
    }
    pub fn coordinate_bounds(&self) -> [f64; 2] {
        self.domain.map(|v| self.coordinate(v))
    }
    pub fn position_coordinate(&self, x: f64) -> f32 {
        let [lo, hi] = self.coordinate_bounds();
        let unit = ((x.clamp(lo, hi) - lo) / (hi - lo)) as f32;
        if self.reverse { 1. - unit } else { unit }
    }
    pub fn position(&self, x: f64) -> f32 {
        self.position_coordinate(self.coordinate(x))
    }
    pub fn clip_segment(&self, first: f64, second: f64) -> Option<[(f32, f64); 2]> {
        if !self.plottable(first) || !self.plottable(second) {
            return None;
        }
        let [lo, hi] = self.domain;
        if first.min(second) > hi || first.max(second) < lo {
            return None;
        }
        let start = self.coordinate(first);
        let delta = self.coordinate(second) - start;
        Some([(0., first), (1., second)].map(|(t, v)| {
            let y = v.clamp(lo, hi);
            if y == v {
                (t, v)
            } else {
                (((self.coordinate(y) - start) / delta) as f32, y)
            }
        }))
    }
}
