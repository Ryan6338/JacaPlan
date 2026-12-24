use crate::MINUTES_PER_CALENDAR_DAY;
use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};
use thiserror::Error;

pub const MINUTES_PER_HOUR: u64 = 60;
pub const WORK_PERIODS: [(u32, u32); 2] = [(8 * 60, 12 * 60), (13 * 60, 17 * 60)];
pub(crate) const MINUTES_PER_PERIOD: u64 = (WORK_PERIODS[0].1 - WORK_PERIODS[0].0) as u64;
pub const MINUTES_PER_DAY: u64 = MINUTES_PER_PERIOD * 2;
pub(crate) const MAX_WORK_DAYS: u64 = 100_000;

/// Duration conversions used for input and display, independent of working shifts.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct WorkTimeUnits {
    pub minutes_per_day: u32,
    pub minutes_per_week: u32,
    pub days_per_month: u16,
}

impl Default for WorkTimeUnits {
    fn default() -> Self {
        Self {
            minutes_per_day: MINUTES_PER_DAY as u32,
            minutes_per_week: (5 * MINUTES_PER_DAY) as u32,
            days_per_month: 20,
        }
    }
}

impl WorkTimeUnits {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn valid(&self) -> bool {
        (1..=1_440).contains(&self.minutes_per_day)
            && (1..=10_080).contains(&self.minutes_per_week)
            && (1..=31).contains(&self.days_per_month)
    }

    pub fn parse_work(self, text: &str) -> Result<WorkDuration, InvalidWorkDuration> {
        let duration =
            TaskDuration::parse_with_units(text, self).map_err(|_| InvalidWorkDuration)?;
        if duration.basis.is_working() {
            Ok(duration.length)
        } else {
            Err(InvalidWorkDuration)
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct WorkDuration(u64);

impl WorkDuration {
    pub const ZERO: Self = Self(0);
    pub const DAY: Self = Self(MINUTES_PER_DAY);

    pub const fn from_minutes(minutes: u64) -> Self {
        Self(minutes)
    }

    pub const fn minutes(self) -> u64 {
        self.0
    }

    pub const fn is_zero(self) -> bool {
        self.0 == 0
    }

    pub fn display_with_units(self, units: WorkTimeUnits) -> impl fmt::Display {
        TaskDuration::from(self).display_with_units(units)
    }
}

impl fmt::Display for WorkDuration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        TaskDuration::from(*self).fmt(f)
    }
}

#[derive(Clone, Copy, Debug, Error)]
#[error(
    "Enter work time to a whole minute, such as 1d 3h 30m, 1.5h, or 1w. Use 0 for a milestone."
)]
pub struct InvalidWorkDuration;

impl FromStr for WorkDuration {
    type Err = InvalidWorkDuration;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        WorkTimeUnits::default().parse_work(text)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DurationBasis {
    #[default]
    Working,
    Elapsed,
}

impl DurationBasis {
    pub fn is_working(&self) -> bool {
        *self == Self::Working
    }

    pub fn minutes_per_day(self) -> u64 {
        match self {
            Self::Working => MINUTES_PER_DAY,
            Self::Elapsed => MINUTES_PER_CALENDAR_DAY,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct TaskDuration {
    pub length: WorkDuration,
    pub basis: DurationBasis,
    /// An explicit update from a task duration editor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimated: Option<bool>,
}

impl From<WorkDuration> for TaskDuration {
    fn from(length: WorkDuration) -> Self {
        Self {
            length,
            basis: DurationBasis::Working,
            estimated: None,
        }
    }
}

impl fmt::Display for TaskDuration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.display_with_units(WorkTimeUnits::default()).fmt(f)
    }
}

impl TaskDuration {
    pub fn display_with_units(self, units: WorkTimeUnits) -> impl fmt::Display {
        DisplayDuration {
            duration: self,
            units,
        }
    }
}

struct DisplayDuration {
    duration: TaskDuration,
    units: WorkTimeUnits,
}

impl fmt::Display for DisplayDuration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let TaskDuration {
            length,
            basis,
            estimated,
        } = self.duration;
        let day = if basis.is_working() {
            u64::from(self.units.minutes_per_day).max(1)
        } else {
            MINUTES_PER_CALENDAR_DAY
        };
        let prefix = if basis.is_working() { "" } else { "e" };
        let minutes = length.minutes();
        if minutes == 0 {
            write!(f, "0{prefix}d")?;
        }
        let parts = [
            (minutes / day, 'd'),
            (minutes % day / MINUTES_PER_HOUR, 'h'),
            (minutes % day % MINUTES_PER_HOUR, 'm'),
        ];
        let mut separator = "";
        for (amount, unit) in parts {
            if amount != 0 {
                write!(f, "{separator}{amount}{prefix}{unit}")?;
                separator = " ";
            }
        }
        if estimated == Some(true) {
            f.write_str("?")?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Error)]
#[error("Enter a duration to a whole minute, such as 1d 3h 30m or 1ed 2eh. Use 0 for a milestone.")]
pub struct InvalidTaskDuration;

impl FromStr for TaskDuration {
    type Err = InvalidTaskDuration;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::parse_with_units(text, WorkTimeUnits::default())
    }
}

impl TaskDuration {
    pub fn parse_task_entry(text: &str, units: WorkTimeUnits) -> Result<Self, InvalidTaskDuration> {
        let text = text.trim();
        let (amount, estimated) = text
            .strip_suffix('?')
            .map_or((text, false), |amount| (amount, true));
        let mut duration = Self::parse_with_units(amount, units)?;
        duration.estimated = Some(estimated);
        Ok(duration)
    }

    pub fn parse_with_units(text: &str, units: WorkTimeUnits) -> Result<Self, InvalidTaskDuration> {
        if !units.valid() {
            return Err(InvalidTaskDuration);
        }
        let text = text.trim().to_ascii_lowercase();
        let mut rest = text.as_str();
        let mut basis = None;
        let mut minutes = 0_u64;
        while !rest.is_empty() {
            let number_end = rest
                .bytes()
                .take_while(|b| b.is_ascii_digit() || *b == b'.')
                .count();
            let (number, unit_and_rest) = rest.split_at(number_end);
            let unit_end = unit_and_rest
                .find(|c: char| c.is_ascii_digit() || c == '.')
                .unwrap_or(unit_and_rest.len());
            let (unit, remaining) = unit_and_rest.split_at(unit_end);
            let unit = unit.trim();
            let (unit, term_basis) = match unit.strip_prefix('e') {
                Some(unit) if !unit.is_empty() => (unit, DurationBasis::Elapsed),
                _ => (unit, DurationBasis::Working),
            };
            if basis.is_some_and(|previous| previous != term_basis) {
                return Err(InvalidTaskDuration);
            }
            let day = if term_basis.is_working() {
                u64::from(units.minutes_per_day)
            } else {
                MINUTES_PER_CALENDAR_DAY
            };
            let scale = match unit {
                "m" | "min" | "mins" | "minute" | "minutes" => 1,
                "h" | "hr" | "hrs" | "hour" | "hours" => MINUTES_PER_HOUR,
                "d" | "day" | "days" => day,
                "w" | "wk" | "wks" | "week" | "weeks" => {
                    if term_basis.is_working() {
                        u64::from(units.minutes_per_week)
                    } else {
                        day * 7
                    }
                }
                "mo" | "mon" | "month" | "months" if term_basis.is_working() => {
                    day * u64::from(units.days_per_month)
                }
                "" if basis.is_none() && remaining.is_empty() => day,
                _ => return Err(InvalidTaskDuration),
            };
            minutes = minutes
                .checked_add(parse_minutes(number, scale).ok_or(InvalidTaskDuration)?)
                .ok_or(InvalidTaskDuration)?;
            basis = Some(term_basis);
            rest = remaining;
        }
        Ok(Self {
            length: WorkDuration::from_minutes(minutes),
            basis: basis.ok_or(InvalidTaskDuration)?,
            estimated: None,
        })
    }
}

pub(crate) fn parse_minutes(number: &str, scale: u64) -> Option<u64> {
    let (whole, fraction) = number.split_once('.').unwrap_or((number, ""));
    if number.is_empty() || number == "." {
        return None;
    }
    let whole = if whole.is_empty() {
        0
    } else {
        whole.parse::<u64>().ok()?
    };
    let mut minutes = whole.checked_mul(scale)?;
    let fraction = fraction.trim_end_matches('0');
    if !fraction.is_empty() {
        let denominator = 10u64.checked_pow(fraction.len().try_into().ok()?)?;
        let numerator = fraction.parse::<u64>().ok()?.checked_mul(scale)?;
        if !numerator.is_multiple_of(denominator) {
            return None;
        }
        minutes = minutes.checked_add(numerator / denominator)?;
    }
    Some(minutes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compound_durations_round_trip_in_their_own_day_units() {
        for (input, expected, minutes) in [
            ("1D 3h 30m", "1d 3h 30m", MINUTES_PER_DAY + 210),
            ("1ED3eh30em", "1ed 3eh 30em", MINUTES_PER_CALENDAR_DAY + 210),
            ("1.5 hours", "1h 30m", 90),
            ("1.5", "1d 4h", MINUTES_PER_DAY + 240),
            ("1w 45min", "5d 45m", 5 * MINUTES_PER_DAY + 45),
            ("0", "0d", 0),
        ] {
            let duration = input.parse::<TaskDuration>().unwrap();
            assert_eq!(duration.length.minutes(), minutes, "{input}");
            assert_eq!(duration.to_string(), expected);
            assert_eq!(
                duration.to_string().parse::<TaskDuration>().unwrap(),
                duration
            );
        }
        assert_eq!(
            "1d 3h 30m".parse::<WorkDuration>().unwrap().minutes(),
            MINUTES_PER_DAY + 210
        );
        assert!("1ed 30em".parse::<WorkDuration>().is_err());
    }

    #[test]
    fn compound_durations_reject_incomplete_mixed_and_overflowing_terms() {
        for input in ["", "1d 3", "1 3h", "1d +3h", "1d 3eh", "1h .5m", "1h lorem"] {
            assert!(input.parse::<TaskDuration>().is_err(), "{input}");
        }
        assert!(format!("{}m 1m", u64::MAX).parse::<TaskDuration>().is_err());
        let largest = WorkDuration::from_minutes(u64::MAX);
        assert_eq!(
            largest.to_string().parse::<WorkDuration>().unwrap(),
            largest
        );
    }
}
