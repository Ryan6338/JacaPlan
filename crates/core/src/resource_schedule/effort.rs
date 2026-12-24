use super::Span;
use crate::{FULL_UNITS, PlannedWorkPeriod, WorkContour, contour::apportioned};

#[derive(Clone, Copy)]
pub(super) struct Band {
    pub minutes: u64,
    pub units: u64,
}

pub(super) fn minutes_for_work(contour: WorkContour, work: u64, units: u64) -> u64 {
    let weight: u64 = contour.weights().iter().sum();
    (u128::from(work) * u128::from(FULL_UNITS) * 1000)
        .div_ceil(u128::from(units) * u128::from(weight)) as u64
}

pub(super) fn peak_for_work(contour: WorkContour, work: u64, minutes: u64) -> u64 {
    let weight: u64 = contour.weights().iter().sum();
    (u128::from(work) * u128::from(FULL_UNITS) * 1000)
        .div_ceil(u128::from(minutes) * u128::from(weight)) as u64
}

pub(super) fn bands(contour: WorkContour, minutes: u64, peak: u64) -> Vec<Band> {
    let mut bands = Vec::new();
    if minutes == 0 || peak == 0 {
        return bands;
    }
    if contour.is_flat() {
        bands.push(Band {
            minutes,
            units: peak,
        });
        return bands;
    }

    let weights = contour.weights();
    // Split at the whole minutes on both sides of each boundary. A minute that
    // straddles a boundary receives the weighted average of its two portions.
    let mut cuts: Vec<_> = (0..=10)
        .flat_map(|point| [point * minutes / 10, (point * minutes).div_ceil(10)])
        .collect();
    cuts.sort_unstable();
    cuts.dedup();
    for cut in cuts.windows(2) {
        let start = cut[0] * 10;
        let end = cut[1] * 10;
        let mut weight = 0;
        for (index, &value) in weights.iter().enumerate() {
            let from = index as u64 * minutes;
            let to = from + minutes;
            weight += value * end.min(to).saturating_sub(start.max(from));
        }
        let length = cut[1] - cut[0];
        let units =
            (u128::from(peak) * u128::from(weight)).div_ceil(u128::from(length) * 1000) as u64;
        push_band(&mut bands, length, units);
    }
    bands
}

pub(super) fn from_spans(spans: &[Span]) -> Vec<Band> {
    let mut bands = Vec::new();
    for span in spans {
        push_band(&mut bands, span.range.end - span.range.start, span.units);
    }
    bands
}

fn push_band(bands: &mut Vec<Band>, minutes: u64, units: u64) {
    if let Some(last) = bands.last_mut().filter(|last| last.units == units) {
        last.minutes += minutes;
    } else {
        bands.push(Band { minutes, units });
    }
}

/// Match working-minute bands to the available calendar intervals.
pub(super) fn overlay(spans: Vec<Span>, bands: &[Band]) -> Vec<Span> {
    let mut result = Vec::with_capacity(spans.len() + bands.len());
    let mut calendar = spans.into_iter().map(|span| span.range);
    let Some(mut slot) = calendar.next() else {
        return result;
    };
    for band in bands {
        let mut left = band.minutes;
        while left > 0 {
            let length = left.min(slot.end - slot.start);
            result.push(Span {
                range: slot.start..slot.start + length,
                units: band.units,
            });
            left -= length;
            slot.start += length;
            if slot.is_empty() {
                let Some(next) = calendar.next() else {
                    return result;
                };
                slot = next;
            }
        }
    }
    result
}

pub(super) fn planned(periods: &[PlannedWorkPeriod]) -> Vec<Band> {
    periods
        .iter()
        .map(|row| Band {
            minutes: row.minutes,
            units: (u128::from(row.work.minutes()) * u128::from(FULL_UNITS))
                .div_ceil(u128::from(row.minutes)) as u64,
        })
        .collect()
}

pub(super) struct WorkCursor<'a> {
    periods: &'a [PlannedWorkPeriod],
    elapsed: u64,
}

impl<'a> WorkCursor<'a> {
    pub fn new(periods: &'a [PlannedWorkPeriod]) -> Option<Self> {
        (!periods.is_empty()).then_some(Self {
            periods,
            elapsed: 0,
        })
    }

    pub fn take(&mut self, mut minutes: u64) -> u64 {
        let mut work = 0;
        while minutes > 0 {
            let (period, rest) = self
                .periods
                .split_first()
                .expect("scheduled work fits the profile");
            let length = (period.minutes - self.elapsed).min(minutes);
            let before = apportioned(period.work.minutes(), self.elapsed, period.minutes);
            self.elapsed += length;
            let after = apportioned(period.work.minutes(), self.elapsed, period.minutes);
            work += after - before;
            minutes -= length;
            if self.elapsed == period.minutes {
                self.periods = rest;
                self.elapsed = 0;
            }
        }
        work
    }
}
