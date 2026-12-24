use jacaplan_core::report::{ReportAxisNumber, ReportValueAxis};

const SMALLEST: f64 = f64::from_bits(1);

fn power(base: f64, exponent: f64) -> f64 {
    base.powf(exponent).clamp(SMALLEST, f64::MAX)
}

pub(super) fn limits(base: f64, positive: Option<[f64; 2]>, axis: ReportValueAxis) -> (f64, f64) {
    let [low, high] = positive.unwrap_or([base.recip(), 1.0]);
    let exponent = (low.ln() / base.ln()).floor();
    let automatic_min = power(base, exponent);
    // Leave room for a bar or an area whose smallest value lands exactly on a power.
    let automatic_min = if automatic_min >= low * (1.0 - 1e-12) {
        power(base, exponent - 1.0)
    } else {
        automatic_min
    };
    let automatic_max = power(base, (high.ln() / base.ln() - 1e-12).ceil()).max(high);
    let mut min = axis.minimum.map_or(automatic_min, ReportAxisNumber::get);
    let mut max = axis.maximum.map_or(automatic_max, ReportAxisNumber::get);
    if min >= max {
        if axis.maximum.is_some() {
            min = (max / base).max(SMALLEST);
        } else {
            max = (min * base).min(f64::MAX);
        }
    }
    if min == max {
        // These cases are only reached at a floating-point endpoint.
        if max == SMALLEST {
            max = f64::from_bits(2);
        } else {
            min *= 0.5;
        }
    }
    (min, max)
}

pub(super) fn coordinate(min: f64, value: f64) -> f64 {
    if value <= 0.0 {
        return 0.0;
    }
    let rise = (value - min) / min;
    if rise.abs() < 0.5 {
        rise.ln_1p()
    } else {
        value.ln() - min.ln()
    }
}

struct Powers {
    first: i32,
    last: i32,
    stride: usize,
}

impl Powers {
    fn new(base: f64, min: f64, max: f64, limit: u8) -> Self {
        let first = (min.ln() / base.ln() - 1e-12).ceil() as i32;
        let last = (max.ln() / base.ln() + 1e-12).floor() as i32;
        Self {
            first,
            last,
            stride: (last - first)
                .max(0)
                .cast_unsigned()
                .div_ceil(u32::from(limit))
                .max(1) as usize,
        }
    }

    fn exponents(&self) -> Vec<i32> {
        let mut exponents: Vec<_> = (self.first..=self.last).step_by(self.stride).collect();
        if let Some(&last) = exponents.last() {
            let gap = (self.last - last) as usize;
            if gap > 0 {
                if gap * 2 < self.stride && exponents.len() > 1 {
                    exponents.pop();
                }
                exponents.push(self.last);
            }
        }
        exponents
    }
}

pub(super) fn ticks(base: f64, min: f64, max: f64, limit: u8) -> Vec<f64> {
    let powers = Powers::new(base, min, max, limit);
    if powers.first > powers.last {
        return vec![min, max];
    }
    let mut values: Vec<_> = powers
        .exponents()
        .into_iter()
        .map(|exponent| power(base, f64::from(exponent)).clamp(min, max))
        .collect();
    values.dedup();
    values
}

pub(super) fn minor_ticks(base: f64, min: f64, max: f64, major_limit: u8, limit: u8) -> Vec<f64> {
    let powers = Powers::new(base, min, max, major_limit);
    let first = powers.first - 1;
    let mut values = Vec::new();
    if powers.stride > 1 {
        let majors = powers.exponents();
        values.extend(
            (powers.first..=powers.last)
                .filter(|exponent| majors.binary_search(exponent).is_err())
                .map(|exponent| power(base, f64::from(exponent)))
                .filter(|&value| value > min && value < max),
        );
    } else {
        // Decimal axes use the familiar 2–9 marks. Use intermediate factors for other bases.
        let divisions = ((base - 1.0).ceil() as u8).clamp(2, 9);
        for exponent in first..=powers.last {
            for index in 1..divisions {
                let fraction = f64::from(index) / f64::from(divisions);
                let factor = if base <= 10.0 {
                    1.0 + (base - 1.0) * fraction
                } else {
                    base.powf(fraction)
                };
                let anchor = power(base, f64::from(exponent));
                let value = if anchor == SMALLEST {
                    (f64::from(exponent) * base.ln() + factor.ln()).exp()
                } else {
                    anchor * factor
                };
                if value > min && value < max {
                    values.push(value);
                }
            }
        }
    }
    values.dedup();
    let stride = values.len().div_ceil(usize::from(limit)).max(1);
    values.into_iter().step_by(stride).collect()
}
