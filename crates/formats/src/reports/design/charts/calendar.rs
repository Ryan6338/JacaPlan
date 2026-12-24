use super::{BoxRect, Point};
use chrono::{Datelike, Days, Months, NaiveDate};
use jacaplan_core::report::{
    ReportAxisCrossing, ReportCategoryAxis, ReportDateAxis, ReportDateUnit,
};
use std::num::NonZeroU16;

#[derive(Clone, Copy)]
pub(super) struct Slot {
    pub start: f32,
    pub width: f32,
    pub visible: bool,
}

impl Slot {
    pub fn center(self) -> f32 {
        self.start + self.width * 0.5
    }
}

#[derive(Clone, Copy)]
pub(super) struct PlotSpan<'a> {
    pub rect: BoxRect,
    pub categories: &'a CategoryGeometry,
}

pub(super) struct CategoryGeometry {
    count: usize,
    dates: Option<DateScale>,
}

impl CategoryGeometry {
    pub fn new(points: &[Point], axis: ReportCategoryAxis) -> Self {
        let dates = if axis
            .axis_type
            .uses_dates(points.iter().all(|point| point.date.is_some()))
        {
            DateScale::new(points, axis)
        } else {
            None
        };
        Self {
            count: points.len(),
            dates,
        }
    }

    pub fn slot(&self, index: usize) -> Slot {
        if let Some(dates) = &self.dates {
            dates.slots[index]
        } else {
            let width = 1.0 / self.count.max(1) as f32;
            Slot {
                start: width * index as f32,
                width,
                visible: true,
            }
        }
    }

    pub fn axis_position(&self, crossing: ReportAxisCrossing<NonZeroU16>, default: f32) -> f32 {
        if let Some(dates) = &self.dates
            && let Some(crossing) = dates.options.value_crossing
        {
            return match crossing {
                ReportAxisCrossing::Automatic => default,
                ReportAxisCrossing::Minimum => f32::from(dates.reverse),
                ReportAxisCrossing::Maximum => f32::from(!dates.reverse),
                ReportAxisCrossing::At(date) => dates.position(date),
            }
            .clamp(0.0, 1.0);
        }
        match crossing {
            ReportAxisCrossing::Automatic => default,
            ReportAxisCrossing::Minimum => 0.0,
            ReportAxisCrossing::Maximum => 1.0,
            ReportAxisCrossing::At(index) => self
                .slot(usize::from(index.get()).min(self.count) - 1)
                .center()
                .clamp(0.0, 1.0),
        }
    }

    pub fn moves_axis(&self, crossing: ReportAxisCrossing<NonZeroU16>) -> bool {
        self.dates
            .as_ref()
            .and_then(|dates| dates.options.value_crossing)
            .map_or_else(
                || !crossing.is_automatic(),
                |crossing| !crossing.is_automatic(),
            )
    }

    pub fn clips(&self) -> bool {
        self.dates
            .as_ref()
            .is_some_and(|dates| dates.options.bounded())
    }

    pub fn clip_extent(&self, extent: [f32; 2], bounds: [f32; 2]) -> Option<[f32; 2]> {
        if !self.clips() {
            return Some(extent);
        }
        let [first, last] = [extent[0].max(bounds[0]), extent[1].min(bounds[1])];
        (first < last).then_some([first, last])
    }

    pub fn clip_rect(
        &self,
        mut rect: BoxRect,
        bounds: [f32; 2],
        horizontal: bool,
    ) -> Option<BoxRect> {
        if !self.clips() {
            return Some(rect);
        }
        if horizontal {
            let [start, end] = self.clip_extent([rect.y, rect.y + rect.height], bounds)?;
            rect.y = start;
            rect.height = end - start;
        } else {
            let [start, end] = self.clip_extent([rect.x, rect.x + rect.width], bounds)?;
            rect.x = start;
            rect.width = end - start;
        }
        Some(rect)
    }

    /// Return the part of a line or area strip inside the category-axis frame.
    pub fn segment_window(&self, ends: [f32; 2], bounds: [f32; 2]) -> Option<[f64; 2]> {
        if !self.clips() {
            return Some([0.0, 1.0]);
        }
        let [first, last] = ends.map(f64::from);
        let bounds = bounds.map(f64::from);
        if first == last {
            return (bounds[0]..=bounds[1])
                .contains(&first)
                .then_some([0.0, 1.0]);
        }
        let range = bounds.map(|edge| (edge - first) / (last - first));
        let lo = range[0].min(range[1]).max(0.0);
        let hi = range[0].max(range[1]).min(1.0);
        (lo <= hi).then_some([lo, hi])
    }

    pub fn dated(&self) -> bool {
        self.dates.is_some()
    }

    pub fn ticks(&self, interval: NonZeroU16, limit: usize) -> Vec<(f32, String)> {
        self.dates
            .as_ref()
            .map_or_else(Vec::new, |dates| dates.ticks(interval, limit))
    }
}

struct DateScale {
    unit: ReportDateUnit,
    from: NaiveDate,
    through: NaiveDate,
    whole_start: f64,
    span: f64,
    reverse: bool,
    options: ReportDateAxis,
    slots: Vec<Slot>,
}

impl DateScale {
    fn new(points: &[Point], axis: ReportCategoryAxis) -> Option<Self> {
        let mut dates: Vec<_> = points
            .iter()
            .map(|point| point.date)
            .collect::<Option<_>>()?;
        dates.sort_unstable();
        dates.dedup();
        let first_date = *dates.first()?;
        let last_date = *dates.last()?;
        let unit = if axis.date_unit == ReportDateUnit::Automatic {
            let smallest = dates
                .windows(2)
                .map(|pair| (pair[1] - pair[0]).num_days())
                .min()
                .unwrap_or(1);
            if smallest >= 365 {
                ReportDateUnit::Years
            } else if smallest >= 28 {
                ReportDateUnit::Months
            } else {
                ReportDateUnit::Days
            }
        } else {
            axis.date_unit
        };
        let sign = if axis.reverse { -1.0 } else { 1.0 };
        let mut positions = Vec::new();
        let mut groups = Vec::new();
        let mut first = 0;
        while first < points.len() {
            let date = points[first].date?;
            let last = first + points[first..].partition_point(|point| point.date == Some(date));
            positions.push(sign * coordinate(date, unit));
            groups.push(first..last);
            first = last;
        }
        // A long gap leaves space for elapsed time without making the next bar wider.
        let width = positions
            .windows(2)
            .map(|pair| pair[1] - pair[0])
            .min_by(f64::total_cmp)
            .unwrap_or(1.0);
        let options = axis.date_axis;
        let mut from = options.minimum.unwrap_or(first_date);
        let mut through = options.maximum.unwrap_or(last_date);
        if from > through {
            // An automatic end follows a fixed bound that excludes all source dates.
            if options.minimum.is_some() {
                through = from;
            } else {
                from = through;
            }
        }
        let minimum = coordinate(from, unit);
        let maximum = coordinate(through, unit);
        let [min, max] = if from == through && options.bounded() {
            let previous = from.pred_opt().map(|date| coordinate(date, unit));
            let next = from.succ_opt().map(|date| coordinate(date, unit));
            let left_day = previous.map(|day| minimum - day);
            let right_day = next.map(|day| day - maximum);
            [
                minimum - left_day.or(right_day).unwrap_or(1.0) * 0.5,
                maximum + right_day.or(left_day).unwrap_or(1.0) * 0.5,
            ]
        } else {
            [
                minimum
                    - if options.minimum.is_some() {
                        0.0
                    } else {
                        width * 0.5
                    },
                maximum
                    + if options.maximum.is_some() {
                        0.0
                    } else {
                        width * 0.5
                    },
            ]
        };
        let [whole_start, whole_end] = if axis.reverse {
            [-max, -min]
        } else {
            [min, max]
        };
        let span = whole_end - whole_start;
        let slots = groups
            .into_iter()
            .zip(positions)
            .flat_map(|(group, position)| {
                let visible = !options.bounded() || (whole_start..=whole_end).contains(&position);
                let (left, width) = if options.bounded() && group.len() > 1 {
                    if visible {
                        let width = width.min(span);
                        let left = (position - width * 0.5)
                            .max(whole_start)
                            .min(whole_end - width);
                        (left, width)
                    } else {
                        let distance = (position - position.clamp(whole_start, whole_end)).abs();
                        let width = width.min(distance * 2.0);
                        (position - width * 0.5, width)
                    }
                } else {
                    (position - width * 0.5, width)
                };
                let step = width / group.len() as f64;
                (0..group.len()).map(move |index| Slot {
                    start: ((left + index as f64 * step - whole_start) / span) as f32,
                    width: (step / span) as f32,
                    visible,
                })
            })
            .collect();
        Some(Self {
            unit,
            from,
            through,
            whole_start,
            span,
            reverse: axis.reverse,
            options,
            slots,
        })
    }

    fn position(&self, date: NaiveDate) -> f32 {
        let coordinate = coordinate(date, self.unit);
        let coordinate = if self.reverse {
            -coordinate
        } else {
            coordinate
        };
        ((coordinate - self.whole_start) / self.span) as f32
    }

    fn ticks(&self, interval: NonZeroU16, limit: usize) -> Vec<(f32, String)> {
        let duration = unit_index(self.through, self.unit) - unit_index(self.from, self.unit);
        if duration == 0 || limit <= 1 {
            return vec![(self.position(self.from), self.label(self.from))];
        }
        let interval = usize::from(interval.get());
        let step = (duration as usize)
            .div_ceil(limit)
            .div_ceil(interval)
            .max(1)
            * interval;
        (0..=duration as u32)
            .step_by(step)
            .filter_map(|units| advance(self.from, units, self.unit))
            .map(|date| date.min(self.through))
            .map(|date| (self.position(date), self.label(date)))
            .collect()
    }

    fn label(&self, date: NaiveDate) -> String {
        let format = match self.unit {
            ReportDateUnit::Automatic | ReportDateUnit::Days => "%d %b '%y",
            ReportDateUnit::Months => "%b '%y",
            ReportDateUnit::Years => "%Y",
        };
        date.format(format).to_string()
    }
}

fn coordinate(date: NaiveDate, unit: ReportDateUnit) -> f64 {
    let base = f64::from(unit_index(date, unit));
    match unit {
        ReportDateUnit::Automatic | ReportDateUnit::Days => base,
        ReportDateUnit::Months => {
            let days = match date.month() {
                2 => 28 + u32::from(date.leap_year()),
                4 | 6 | 9 | 11 => 30,
                _ => 31,
            };
            base + f64::from(date.day0()) / f64::from(days)
        }
        ReportDateUnit::Years => {
            base + f64::from(date.ordinal0()) / f64::from(365 + u32::from(date.leap_year()))
        }
    }
}

fn unit_index(date: NaiveDate, unit: ReportDateUnit) -> i32 {
    match unit {
        ReportDateUnit::Automatic | ReportDateUnit::Days => date.num_days_from_ce(),
        ReportDateUnit::Months => date.year() * 12 + date.month0() as i32,
        ReportDateUnit::Years => date.year(),
    }
}

fn advance(from: NaiveDate, units: u32, unit: ReportDateUnit) -> Option<NaiveDate> {
    match unit {
        ReportDateUnit::Automatic | ReportDateUnit::Days => {
            from.checked_add_days(Days::new(u64::from(units)))
        }
        ReportDateUnit::Months => from.checked_add_months(Months::new(units)),
        ReportDateUnit::Years => from.checked_add_months(Months::new(units.checked_mul(12)?)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jacaplan_core::report::ReportCategoryAxisType;

    fn day(month: u32, day: u32) -> Point {
        Point {
            label: String::new(),
            values: Vec::new(),
            date: NaiveDate::from_ymd_opt(2024, month, day),
            key: None,
        }
    }

    #[test]
    fn calendar_geometry_can_use_elapsed_days_or_calendar_months() {
        let points = [day(1, 1), day(2, 1), day(3, 1)];
        let axis = ReportCategoryAxis {
            axis_type: ReportCategoryAxisType::Date,
            date_unit: ReportDateUnit::Days,
            ..Default::default()
        };
        let gap = |layout: &CategoryGeometry, index| {
            layout.slot(index + 1).center() - layout.slot(index).center()
        };
        let daily = CategoryGeometry::new(&points, axis);
        assert!((gap(&daily, 0) / gap(&daily, 1) - 31.0 / 29.0).abs() < 1e-5);
        assert_eq!(daily.slot(0).width, daily.slot(2).width);
        let monthly = CategoryGeometry::new(
            &points,
            ReportCategoryAxis {
                date_unit: ReportDateUnit::Months,
                ..axis
            },
        );
        assert!((gap(&monthly, 0) - gap(&monthly, 1)).abs() < 1e-6);
        assert_eq!(
            monthly
                .ticks(NonZeroU16::MIN, 12)
                .into_iter()
                .map(|(_, label)| label)
                .collect::<Vec<_>>(),
            ["Jan '24", "Feb '24", "Mar '24"]
        );
        let ends = [day(1, 31), day(2, 29), day(3, 30)];
        let monthly = CategoryGeometry::new(
            &ends,
            ReportCategoryAxis {
                date_unit: ReportDateUnit::Months,
                ..axis
            },
        );
        let ticks = monthly.ticks(NonZeroU16::MIN, 12);
        assert_eq!(
            ticks
                .iter()
                .map(|(_, label)| label.as_str())
                .collect::<Vec<_>>(),
            ["Jan '24", "Feb '24", "Mar '24"]
        );
        assert!((ticks[2].0 - monthly.slot(2).center()).abs() < 1e-6);
    }

    #[test]
    fn single_day_and_one_sided_bounds_keep_the_calendar_scale() {
        let points = [day(1, 1), day(1, 2), day(1, 3)];
        let axis = ReportCategoryAxis {
            axis_type: ReportCategoryAxisType::Date,
            date_unit: ReportDateUnit::Days,
            date_axis: ReportDateAxis {
                minimum: points[1].date,
                maximum: points[1].date,
                ..Default::default()
            },
            ..Default::default()
        };
        let single_day = CategoryGeometry::new(&points, axis);
        assert!(!single_day.slot(0).visible);
        assert_eq!(single_day.slot(1).center(), 0.5);
        assert!(!single_day.slot(2).visible);
        assert_eq!(
            single_day.clip_extent([-1.0, 1.5], [0.0, 1.0]),
            Some([0.0, 1.0])
        );
        assert_eq!(
            single_day.ticks(NonZeroU16::MIN, 3),
            [(0.5, "02 Jan '24".into())]
        );

        let outside = CategoryGeometry::new(
            &points,
            ReportCategoryAxis {
                date_axis: ReportDateAxis {
                    minimum: day(2, 1).date,
                    ..Default::default()
                },
                ..axis
            },
        );
        assert!((0..3).all(|index| !outside.slot(index).visible));
        assert_eq!(
            outside.ticks(NonZeroU16::MIN, 3),
            [(0.5, "01 Feb '24".into())]
        );

        let dates = [day(1, 1), day(2, 1), day(2, 1), day(3, 1)];
        let duplicates = CategoryGeometry::new(
            &dates,
            ReportCategoryAxis {
                date_axis: ReportDateAxis {
                    minimum: dates[1].date,
                    maximum: dates[1].date,
                    ..Default::default()
                },
                ..axis
            },
        );
        assert!(duplicates.slot(1).visible && duplicates.slot(2).visible);
        assert!(!duplicates.slot(0).visible && !duplicates.slot(3).visible);
        assert_eq!(
            [duplicates.slot(1).center(), duplicates.slot(2).center()],
            [0.25, 0.75]
        );
    }
}
