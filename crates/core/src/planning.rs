use crate::{Plan, PlanError, ResourceId, TaskId, WORK_PERIODS, WorkDuration};
use chrono::{Datelike, Days, Months, NaiveDate, NaiveDateTime, NaiveTime, Timelike, Weekday};
use serde::{Deserialize, Deserializer, Serialize, de::Error as _};
use std::collections::{BTreeMap, BTreeSet};

pub const MINUTES_PER_CALENDAR_DAY: u64 = 1440;
pub const MAX_UNITS: u32 = 10_000_000;
pub const MAX_MONEY: u64 = 1_000_000_000_000;
pub const RATE_PRECISION: u64 = 1_000;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Shift {
    pub start: u16,
    pub finish: u16,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum MonthItem {
    Day = 0,
    Weekday = 1,
    WeekendDay = 2,
    Sunday = 3,
    Monday = 4,
    Tuesday = 5,
    Wednesday = 6,
    Thursday = 7,
    Friday = 8,
    Saturday = 9,
}

impl MonthItem {
    pub const ALL: [Self; 10] = [
        Self::Day,
        Self::Weekday,
        Self::WeekendDay,
        Self::Sunday,
        Self::Monday,
        Self::Tuesday,
        Self::Wednesday,
        Self::Thursday,
        Self::Friday,
        Self::Saturday,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Day => "Day",
            Self::Weekday => "Weekday",
            Self::WeekendDay => "Weekend day",
            Self::Sunday => "Sunday",
            Self::Monday => "Monday",
            Self::Tuesday => "Tuesday",
            Self::Wednesday => "Wednesday",
            Self::Thursday => "Thursday",
            Self::Friday => "Friday",
            Self::Saturday => "Saturday",
        }
    }

    pub fn matches(self, weekday: Weekday) -> bool {
        match self {
            Self::Day => true,
            Self::Weekday => !matches!(weekday, Weekday::Sat | Weekday::Sun),
            Self::WeekendDay => matches!(weekday, Weekday::Sat | Weekday::Sun),
            _ => self as u32 - 3 == weekday.num_days_from_sunday(),
        }
    }

    fn count_before(self, start: NaiveDate, end: NaiveDate) -> i64 {
        let days = (end - start).num_days();
        let in_week = match self {
            Self::Day => 7,
            Self::Weekday => 5,
            Self::WeekendDay => 2,
            _ => 1,
        };
        let tail = start
            .iter_days()
            .take((days % 7) as usize)
            .filter(|day| self.matches(day.weekday()))
            .count() as i64;
        days / 7 * in_week + tail
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
#[repr(u8)]
pub enum MonthPosition {
    First = 0,
    Second = 1,
    Third = 2,
    Fourth = 3,
    Last = 4,
}

impl MonthPosition {
    pub const ALL: [Self; 5] = [
        Self::First,
        Self::Second,
        Self::Third,
        Self::Fourth,
        Self::Last,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::First => "First",
            Self::Second => "Second",
            Self::Third => "Third",
            Self::Fourth => "Fourth",
            Self::Last => "Last",
        }
    }

    pub(crate) fn matches(self, item: MonthItem, date: NaiveDate) -> bool {
        if !item.matches(date.weekday()) {
            return false;
        }
        if self == Self::Last {
            !date
                .iter_days()
                .skip(1)
                .take(7)
                .take_while(|day| day.month() == date.month())
                .any(|day| item.matches(day.weekday()))
        } else {
            item.count_before(date.with_day(1).unwrap(), date) == self as i64
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RepeatUnit {
    #[default]
    Days,
    Weekdays,
    Weeks,
    Months,
    Years,
    MonthlyPosition {
        position: MonthPosition,
        item: MonthItem,
    },
    YearlyPosition {
        month: u8,
        position: MonthPosition,
        item: MonthItem,
    },
}

impl RepeatUnit {
    pub const ALL: [Self; 7] = [
        Self::Days,
        Self::Weekdays,
        Self::Weeks,
        Self::Months,
        Self::Years,
        Self::MonthlyPosition {
            position: MonthPosition::First,
            item: MonthItem::Monday,
        },
        Self::YearlyPosition {
            month: 1,
            position: MonthPosition::First,
            item: MonthItem::Monday,
        },
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Days => "Days",
            Self::Weekdays => "Weekdays",
            Self::Weeks => "Weeks",
            Self::Months => "Months by date",
            Self::Years => "Years by date",
            Self::MonthlyPosition { .. } => "Months by position",
            Self::YearlyPosition { .. } => "Years by position",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Repeat {
    pub every: u16,
    pub unit: RepeatUnit,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrences: Option<u32>,
}

impl Repeat {
    pub fn occurrence_date(self, start: NaiveDate, count: u32) -> Option<NaiveDate> {
        let index = u64::from(count.checked_sub(1)?) * u64::from(self.every);
        if self.every == 0 {
            return None;
        }
        let last = match self.unit {
            RepeatUnit::Days => start.checked_add_days(Days::new(index)),
            RepeatUnit::Weeks => start.checked_add_days(Days::new(index * 7)),
            RepeatUnit::Weekdays => {
                let first = start
                    .iter_days()
                    .find(|day| MonthItem::Weekday.matches(day.weekday()))?;
                let tail = index % 5;
                let weekend =
                    u64::from(u64::from(first.weekday().num_days_from_monday()) + tail >= 5);
                first.checked_add_days(Days::new(index / 5 * 7 + tail + weekend * 2))
            }
            unit => {
                let start_month = match unit {
                    RepeatUnit::YearlyPosition { month, .. } => u32::from(month),
                    _ => start.month(),
                };
                let stride = match unit {
                    RepeatUnit::Years | RepeatUnit::YearlyPosition { .. } => {
                        u32::from(self.every) * 12
                    }
                    _ => u32::from(self.every),
                };
                let anchor = NaiveDate::from_ymd_opt(start.year(), start_month, 1)?;
                std::iter::successors(Some(anchor), |date| {
                    date.checked_add_months(Months::new(stride))
                })
                .take_while(|&date| valid_date(date))
                .filter_map(|date| match unit {
                    RepeatUnit::MonthlyPosition { position, item }
                    | RepeatUnit::YearlyPosition { position, item, .. } => date
                        .iter_days()
                        .take_while(|day| day.month() == date.month())
                        .find(|&day| position.matches(item, day)),
                    _ => date.with_day(start.day()),
                })
                .filter(|&date| date >= start)
                .nth((count - 1) as usize)
            }
        }?;
        valid_date(last).then_some(last)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CalendarException {
    pub name: String,
    pub from: NaiveDate,
    pub through: NaiveDate,
    pub repeat: Option<Repeat>,
    pub shifts: Vec<Shift>,
}

impl CalendarException {
    pub fn applies(&self, date: NaiveDate) -> bool {
        if date < self.from || date > self.through {
            return false;
        }
        let Some(repeat) = self.repeat else {
            return true;
        };
        let every = i64::from(repeat.every);
        if every == 0 {
            return false;
        }
        let days = (date - self.from).num_days();
        let years = i64::from(date.year() - self.from.year());
        let months = years * 12 + i64::from(date.month()) - i64::from(self.from.month());
        match repeat.unit {
            RepeatUnit::Days => days % every == 0,
            RepeatUnit::Weekdays => {
                MonthItem::Weekday.matches(date.weekday())
                    && MonthItem::Weekday.count_before(self.from, date) % every == 0
            }
            RepeatUnit::Weeks => days % (7 * every) == 0,
            RepeatUnit::Months => date.day() == self.from.day() && months % every == 0,
            RepeatUnit::Years => {
                date.day() == self.from.day()
                    && date.month() == self.from.month()
                    && years % every == 0
            }
            RepeatUnit::MonthlyPosition { position, item } => {
                months % every == 0 && position.matches(item, date)
            }
            RepeatUnit::YearlyPosition {
                month,
                position,
                item,
            } => {
                years % every == 0
                    && date.month() == u32::from(month)
                    && position.matches(item, date)
            }
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct WorkingCalendar {
    /// Monday to Sunday. An omitted day inherits its working hours.
    pub week: [Option<Vec<Shift>>; 7],
    pub exceptions: Vec<CalendarException>,
}

impl WorkingCalendar {
    pub fn working_on(&self, date: NaiveDate) -> Option<bool> {
        self.shifts(date).map(|shifts| !shifts.is_empty())
    }
    pub fn shifts(&self, date: NaiveDate) -> Option<&[Shift]> {
        self.exceptions
            .iter()
            .rev()
            .find(|rule| rule.applies(date))
            .map(|rule| rule.shifts.as_slice())
            .or(self.week[date.weekday().num_days_from_monday() as usize].as_deref())
    }

    pub(crate) fn validate(&self) -> Result<(), PlanError> {
        let valid_shifts = |shifts: &[Shift]| {
            shifts.iter().all(|slot| {
                slot.start < slot.finish && u64::from(slot.finish) <= MINUTES_PER_CALENDAR_DAY
            }) && shifts
                .windows(2)
                .all(|pair| pair[0].finish <= pair[1].start)
        };
        ensure(
            self.week
                .iter()
                .flatten()
                .all(|shifts| valid_shifts(shifts))
                && self.exceptions.iter().all(|entry| {
                    valid_date(entry.from)
                        && valid_date(entry.through)
                        && entry.from <= entry.through
                        && entry.repeat.is_none_or(|repeat| {
                            repeat.every > 0
                                && repeat.occurrences.is_none_or(|count| {
                                    repeat.occurrence_date(entry.from, count) == Some(entry.through)
                                })
                                && match repeat.unit {
                                    RepeatUnit::YearlyPosition { month, .. } => {
                                        (1..=12).contains(&month)
                                    }
                                    _ => true,
                                }
                        })
                        && valid_shifts(&entry.shifts)
                }),
            "Calendar shifts must be sorted and non-overlapping, and exceptions need a valid date range and repeat interval",
        )
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CapacityPeriod {
    pub from: NaiveDate,
    pub through: NaiveDate,
    pub units: u32,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum RateTable {
    #[default]
    A,
    B,
    C,
    D,
    E,
}

impl RateTable {
    pub const ALL: [Self; 5] = [Self::A, Self::B, Self::C, Self::D, Self::E];
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RateUnit {
    Minute,
    #[default]
    Hour,
    Day,
    Week,
    Month,
    Year,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct RateDetail {
    /// Thousandths of a cent per hour or per material unit.
    pub fraction: u16,
    pub display_unit: RateUnit,
}

impl RateDetail {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn amount(self, cents: u64) -> u64 {
        cents * RATE_PRECISION + u64::from(self.fraction)
    }

    pub fn set_amount(&mut self, amount: u64, cents: &mut u64) {
        *cents = amount / RATE_PRECISION;
        self.fraction = (amount % RATE_PRECISION) as u16;
    }

    pub(crate) fn valid(self, cents: u64) -> bool {
        u64::from(self.fraction) < RATE_PRECISION
            && cents <= MAX_MONEY
            && (cents < MAX_MONEY || self.fraction == 0)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Rates {
    pub standard: u64,
    pub overtime: u64,
    pub per_use: u64,
    #[serde(skip_serializing_if = "RateDetail::is_default")]
    pub standard_detail: RateDetail,
    #[serde(skip_serializing_if = "RateDetail::is_default")]
    pub overtime_detail: RateDetail,
}

impl Rates {
    fn valid(self) -> bool {
        self.standard_detail.valid(self.standard)
            && self.overtime_detail.valid(self.overtime)
            && self.per_use <= MAX_MONEY
    }

    pub fn standard_amount(self) -> u64 {
        self.standard_detail.amount(self.standard)
    }

    pub fn overtime_amount(self) -> u64 {
        self.overtime_detail.amount(self.overtime)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Accrual {
    Start,
    #[default]
    Prorated,
    Finish,
}

impl Accrual {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ResourcePlanning {
    #[serde(skip_serializing_if = "crate::facilities::CapacityClass::is_default")]
    pub capacity_class: crate::facilities::CapacityClass,
    #[serde(skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub capabilities: std::collections::BTreeSet<String>,
    pub base_calendar: Option<String>,
    pub calendar: WorkingCalendar,
    pub capacity: Vec<CapacityPeriod>,
    pub overtime_rate: u64,
    #[serde(skip_serializing_if = "RateDetail::is_default")]
    pub standard_rate_detail: RateDetail,
    #[serde(skip_serializing_if = "RateDetail::is_default")]
    pub overtime_rate_detail: RateDetail,
    pub accrual: Accrual,
    #[serde(deserialize_with = "read_rate_dates")]
    pub rates: BTreeMap<RateTable, BTreeMap<NaiveDateTime, Rates>>,
}

fn read_rate_dates<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<RateTable, BTreeMap<NaiveDateTime, Rates>>, D::Error> {
    let tables = BTreeMap::<RateTable, BTreeMap<String, Rates>>::deserialize(deserializer)?;
    tables
        .into_iter()
        .map(|(table, rows)| {
            let mut effective = BTreeMap::new();
            for (date, rate) in rows {
                let at = date.parse::<NaiveDateTime>().map_err(D::Error::custom)?;
                if effective.insert(at, rate).is_some() {
                    return Err(D::Error::custom(format!("Two rates take effect at {at}")));
                }
            }
            Ok((table, effective))
        })
        .collect()
}

impl ResourcePlanning {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub(crate) fn validate(&self, plan: &Plan) -> Result<(), PlanError> {
        self.calendar.validate()?;
        ensure(
            self.base_calendar
                .as_ref()
                .is_none_or(|name| plan.resources.calendars.contains_key(name)),
            "The resource base calendar does not exist",
        )?;
        ensure(
            self.capacity.iter().all(|period| {
                valid_date(period.from)
                    && valid_date(period.through)
                    && period.from <= period.through
                    && period.units <= MAX_UNITS
            }) && self
                .capacity
                .windows(2)
                .all(|pair| pair[0].through < pair[1].from),
            "Capacity periods must have valid dates and cannot overlap",
        )?;
        ensure(
            self.overtime_rate_detail.valid(self.overtime_rate)
                && self
                    .rates
                    .values()
                    .flat_map(|entries| entries.iter())
                    .all(|(&at, rate)| {
                        valid_date(at.date())
                            && at.second() == 0
                            && at.nanosecond() == 0
                            && rate.valid()
                    }),
            "Enter valid dates and nonnegative rates within the supported range",
        )
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct AssignmentProgress {
    pub actual: BTreeMap<NaiveDate, ActualWork>,
    /// The precise portion of each day's posted total, by local hour start.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub actual_hours: BTreeMap<NaiveDateTime, ActualWork>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub proposed: bool,
    /// The planner checked this assignment and confirmed that no work was performed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub confirmed_zero_work: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual_costs: Option<AssignmentActualCosts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub completed_actual_cost: Option<CompletedActualCost>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual_start: Option<NaiveDateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual_stop: Option<NaiveDateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual_finish: Option<NaiveDateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume: Option<NaiveDateTime>,
    pub remaining: Option<WorkDuration>,
    pub overtime: WorkDuration,
    pub rate_table: RateTable,
    #[serde(skip_serializing_if = "crate::WorkContour::is_flat")]
    pub contour: crate::WorkContour,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work_profile: Option<crate::PlannedWorkProfile>,
    /// Working minutes from the task's scheduled start to assignment availability.
    #[serde(skip_serializing_if = "work_delay_is_zero")]
    pub start_delay_minutes: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub splits: Vec<TaskSplit>,
    /// Signed working minutes on the assignment calendar.
    #[serde(skip_serializing_if = "assignment_delay_is_zero")]
    pub leveling_delay_minutes: i64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub leveling_splits: Vec<TaskSplit>,
}

fn assignment_delay_is_zero(delay: &i64) -> bool {
    *delay == 0
}

fn work_delay_is_zero(delay: &u64) -> bool {
    *delay == 0
}

impl AssignmentProgress {
    pub fn undated_time_of_day(&self, date: NaiveDate) -> ActualWork {
        let total = self.actual.get(&date).copied().unwrap_or_default();
        let hourly = self.hourly_total(date);
        ActualWork {
            regular: WorkDuration::from_minutes(
                total
                    .regular
                    .minutes()
                    .saturating_sub(hourly.regular.minutes()),
            ),
            overtime: WorkDuration::from_minutes(
                total
                    .overtime
                    .minutes()
                    .saturating_sub(hourly.overtime.minutes()),
            ),
        }
    }

    pub fn hourly_total(&self, date: NaiveDate) -> ActualWork {
        let (regular, overtime) = self
            .actual_hours
            .range(date.and_time(NaiveTime::MIN)..=date.and_hms_opt(23, 59, 59).unwrap())
            .fold((0, 0), |(regular, overtime), (_, row)| {
                (
                    regular + row.regular.minutes(),
                    overtime + row.overtime.minutes(),
                )
            });
        ActualWork {
            regular: WorkDuration::from_minutes(regular),
            overtime: WorkDuration::from_minutes(overtime),
        }
    }

    pub(crate) fn actual_periods(
        &self,
    ) -> impl Iterator<Item = (NaiveDate, Option<NaiveDateTime>, ActualWork)> + '_ {
        self.actual.keys().flat_map(|&date| {
            std::iter::once((date, None, self.undated_time_of_day(date))).chain(
                self.actual_hours
                    .range(date.and_time(NaiveTime::MIN)..=date.and_hms_opt(23, 59, 59).unwrap())
                    .map(move |(&hour, &work)| (date, Some(hour), work)),
            )
        })
    }

    pub(crate) fn has_postings(&self) -> bool {
        !self.actual.is_empty()
            || self.completed_actual_cost.is_some()
            || self
                .actual_costs
                .as_ref()
                .is_some_and(|costs| costs.total().is_some_and(|total| total > 0))
    }

    pub fn has_work_details(&self) -> bool {
        !self.actual.is_empty()
            || !self.overtime.is_zero()
            || self.remaining.is_some()
            || !self.contour.is_flat()
            || self.has_assignment_timing()
            || self.leveling_delay_minutes != 0
            || !self.leveling_splits.is_empty()
            || [
                self.actual_start,
                self.actual_stop,
                self.actual_finish,
                self.resume,
            ]
            .into_iter()
            .any(|at| at.is_some())
    }

    pub(crate) fn actual_regular_minutes(&self) -> u64 {
        self.actual.values().map(|day| day.regular.minutes()).sum()
    }

    pub fn has_assignment_timing(&self) -> bool {
        self.start_delay_minutes != 0 || !self.splits.is_empty()
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct AssignmentActualCosts {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub by_date: BTreeMap<NaiveDate, u64>,
    pub undated: u64,
    pub overtime: u64,
}

impl AssignmentActualCosts {
    /// Total actual cost in minor currency units. Overtime is included in the total.
    pub fn total(&self) -> Option<u64> {
        self.by_date
            .values()
            .try_fold(self.undated, |total, amount| total.checked_add(*amount))
    }

    fn valid(&self) -> bool {
        self.by_date.keys().all(|&date| valid_date(date))
            && self
                .total()
                .is_some_and(|total| total <= MAX_MONEY && self.overtime <= total)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CompletedActualCost {
    Total {
        cents: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        overtime_cents: Option<u64>,
    },
    Timephased(AssignmentActualCosts),
}

impl CompletedActualCost {
    fn valid(&self) -> bool {
        match self {
            Self::Total {
                cents,
                overtime_cents,
            } => *cents <= MAX_MONEY && overtime_cents.is_none_or(|overtime| overtime <= *cents),
            Self::Timephased(costs) => costs.valid(),
        }
    }

    pub(crate) fn has_overtime_cost(&self) -> bool {
        match self {
            Self::Total { overtime_cents, .. } => overtime_cents.is_some_and(|cents| cents != 0),
            Self::Timephased(costs) => costs.overtime != 0,
        }
    }
}

#[derive(Clone, Debug)]
pub enum CompletedActualCostEdit {
    Replace(Option<CompletedActualCost>),
    Day { date: NaiveDate, cents: u64 },
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct ActualWork {
    pub regular: WorkDuration,
    pub overtime: WorkDuration,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct TaskSplit {
    pub pause: NaiveDateTime,
    pub resume: NaiveDateTime,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct TaskPlanning {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub facility_reservations: BTreeMap<ResourceId, crate::facilities::Reservation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capability: Option<crate::facilities::CapabilityDemand>,
    pub calendar: Option<String>,
    pub ignore_resource_calendar: bool,
    pub priority: u16,
    pub manual_start: Option<NaiveDateTime>,
    pub manual_finish: Option<NaiveDateTime>,
    pub splits: Vec<TaskSplit>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub leveling_splits: Vec<TaskSplit>,
    pub actual_start: Option<NaiveDateTime>,
    pub actual_finish: Option<NaiveDateTime>,
    pub remaining_duration: Option<WorkDuration>,
    pub percent_complete: Option<u8>,
    pub assignments: BTreeMap<ResourceId, AssignmentProgress>,
}

#[derive(Clone, Copy, Debug)]
pub enum TaskProgressEdit {
    Percent(Option<u8>),
    ActualStart(Option<NaiveDateTime>),
    ActualFinish(Option<NaiveDateTime>),
    /// Confirm that the task's remaining estimate can be cleared. Omit the date to use the scheduled finish.
    FinishAndClearForecast(Option<NaiveDateTime>),
    RemainingDuration(Option<WorkDuration>),
}

impl TaskProgressEdit {
    pub(crate) fn requests_finish(self) -> bool {
        matches!(self, Self::ActualFinish(Some(_)) | Self::Percent(Some(100)))
    }
}

impl Default for TaskPlanning {
    fn default() -> Self {
        Self {
            facility_reservations: BTreeMap::new(),
            capability: None,
            calendar: None,
            ignore_resource_calendar: false,
            priority: Self::DEFAULT_PRIORITY,
            manual_start: None,
            manual_finish: None,
            splits: Vec::new(),
            leveling_splits: Vec::new(),
            actual_start: None,
            actual_finish: None,
            remaining_duration: None,
            percent_complete: None,
            assignments: BTreeMap::new(),
        }
    }
}

impl TaskPlanning {
    pub const DEFAULT_PRIORITY: u16 = 500;

    pub(crate) fn valid_dated_work(
        &self,
        progress: Option<&AssignmentProgress>,
        date: NaiveDate,
        work: ActualWork,
    ) -> bool {
        let assignment_start = progress.and_then(|progress| progress.actual_start);
        let assignment_end =
            progress.and_then(|progress| progress.actual_finish.or(progress.actual_stop));
        valid_date(date)
            && [self.actual_start, assignment_start]
                .into_iter()
                .flatten()
                .all(|start| date >= start.date())
            && [self.actual_finish, assignment_end]
                .into_iter()
                .flatten()
                .all(|end| date <= end.date())
            && work
                .regular
                .minutes()
                .saturating_add(work.overtime.minutes())
                <= MINUTES_PER_CALENDAR_DAY * 1000
    }

    pub fn check_finish_forecast(&self, task: crate::TaskId) -> Result<(), crate::PlanError> {
        let duration = self.remaining_duration.filter(|work| !work.is_zero());
        let assignments = self
            .assignments
            .values()
            .filter(|assignment| {
                assignment.remaining.is_some_and(|work| !work.is_zero())
                    || !assignment.overtime.is_zero()
            })
            .count();
        if duration.is_some() || assignments != 0 {
            return Err(crate::PlanError::FinishWithRemainingForecast {
                task,
                duration,
                assignments,
            });
        }
        Ok(())
    }

    pub(crate) fn clear_remaining_forecast(&mut self) {
        self.remaining_duration = None;
        for assignment in self.assignments.values_mut() {
            assignment.remaining = None;
            assignment.overtime = WorkDuration::ZERO;
        }
    }

    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub fn dates_pinned(&self) -> bool {
        self.manual_start.is_some() || self.manual_finish.is_some()
    }

    pub fn has_assignment_leveling(&self) -> bool {
        self.assignments
            .values()
            .any(|row| row.leveling_delay_minutes != 0 || !row.leveling_splits.is_empty())
    }

    pub fn has_leveling_splits(&self) -> bool {
        !self.leveling_splits.is_empty()
            || self
                .assignments
                .values()
                .any(|row| !row.leveling_splits.is_empty())
    }

    pub(crate) fn validate(&self, plan: &Plan) -> Result<(), PlanError> {
        let minute = |time: NaiveDateTime| {
            valid_date(time.date())
                && time.and_utc().timestamp().rem_euclid(60) == 0
                && time.and_utc().timestamp_subsec_nanos() == 0
        };
        ensure(
            [self.manual_start, self.manual_finish]
                .into_iter()
                .flatten()
                .all(minute)
                && self
                    .manual_start
                    .zip(self.manual_finish)
                    .is_none_or(|(start, finish)| start <= finish),
            "Enter valid manual dates with Start at or before Finish",
        )?;
        let ordered_splits = |splits: &[TaskSplit]| {
            splits.iter().all(|split| {
                minute(split.pause) && minute(split.resume) && split.pause < split.resume
            }) && splits
                .windows(2)
                .all(|pair| pair[0].resume <= pair[1].pause)
        };
        ensure(
            ordered_splits(&self.splits)
                && ordered_splits(&self.leveling_splits)
                && self
                    .assignments
                    .values()
                    .all(|row| ordered_splits(&row.splits) && ordered_splits(&row.leveling_splits)),
            "Splits must be in order, with a resume time after each pause and no overlapping gaps",
        )?;
        ensure(
            self.assignments
                .values()
                .all(|row| match &row.work_profile {
                    Some(profile) => {
                        row.contour == crate::WorkContour::Contoured && profile.valid()
                    }
                    None => row.contour != crate::WorkContour::Contoured,
                }),
            "An edited work contour needs a valid planned work profile.",
        )?;
        let limit = crate::work::MAX_WORK_DAYS * crate::MINUTES_PER_DAY;
        ensure(
            self.priority <= 1000
                && self
                    .calendar
                    .as_ref()
                    .is_none_or(|name| plan.resources.calendars.contains_key(name)),
            "Choose an existing task calendar and a priority from 0 to 1000",
        )?;
        ensure(
            [self.actual_start, self.actual_finish]
                .into_iter()
                .flatten()
                .all(|date| {
                    valid_date(date.date())
                        && date.and_utc().timestamp().rem_euclid(60) == 0
                        && date.and_utc().timestamp_subsec_nanos() == 0
                })
                && self
                    .actual_finish
                    .is_none_or(|finish| self.actual_start.is_some_and(|start| start <= finish))
                && self
                    .remaining_duration
                    .is_none_or(|duration| duration.minutes() <= limit),
            "Enter valid actual dates and a start at or before the actual finish",
        )?;
        ensure(
            self.percent_complete.is_none_or(|value| {
                value <= 100
                    && (value == 0 || self.actual_start.is_some())
                    && (value < 100 || self.actual_finish.is_some())
                    && (self.actual_finish.is_none() || value == 100)
            }),
            "Enter actual start for progress and actual finish when the task is 100% complete",
        )?;
        for progress in self.assignments.values() {
            ensure(
                progress
                    .actual_costs
                    .as_ref()
                    .is_none_or(AssignmentActualCosts::valid)
                    && progress
                        .completed_actual_cost
                        .as_ref()
                        .is_none_or(CompletedActualCost::valid),
                "Enter valid cost posting dates and supported amounts. Actual overtime cost cannot exceed actual cost.",
            )?;
            let delay = progress.leveling_delay_minutes;
            ensure(
                progress.start_delay_minutes <= limit,
                "Assignment delay exceeds the supported work range",
            )?;
            ensure(
                delay == 0
                    || delay.unsigned_abs() <= limit && (delay < 0) == plan.finish_anchor.is_some(),
                "Assignment leveling delay must follow the project schedule direction and fit the supported work range",
            )?;
            let end = progress.actual_finish.or(progress.actual_stop);
            ensure(
                [
                    progress.actual_start,
                    progress.actual_stop,
                    progress.actual_finish,
                    progress.resume,
                ]
                .into_iter()
                .flatten()
                .all(minute)
                    && progress
                        .actual_start
                        .zip(end)
                        .is_none_or(|(start, end)| start <= end)
                    && progress
                        .actual_stop
                        .zip(progress.actual_finish)
                        .is_none_or(|(stop, finish)| stop <= finish)
                    && end
                        .zip(progress.resume)
                        .is_none_or(|(stop, resume)| stop <= resume)
                    && progress
                        .actual_start
                        .zip(self.actual_start)
                        .is_none_or(|(start, task)| start >= task)
                    && end
                        .zip(self.actual_finish)
                        .is_none_or(|(end, task)| end <= task)
                    && (progress.actual_finish.is_none()
                        || progress.remaining.is_none_or(WorkDuration::is_zero)
                            && progress.overtime.is_zero()),
                "Assignment dates must be ordered, fit the task actual dates, and leave no remaining work after an actual finish",
            )?;
            ensure(
                progress
                    .remaining
                    .is_none_or(|work| work.minutes() <= limit)
                    && progress.overtime.minutes() <= limit
                    && progress
                        .remaining
                        .is_none_or(|work| progress.overtime <= work)
                    && progress
                        .actual
                        .iter()
                        .all(|(&date, &work)| self.valid_dated_work(Some(progress), date, work)),
                "Assignment actuals and remaining work must fit the task dates and supported work range",
            )?;
            for (&hour, work) in &progress.actual_hours {
                let total = progress
                    .actual
                    .get(&hour.date())
                    .copied()
                    .unwrap_or_default();
                let hourly = progress.hourly_total(hour.date());
                ensure(
                    crate::rules::valid_minute(hour)
                        && hour.minute() == 0
                        && work
                            .regular
                            .minutes()
                            .saturating_add(work.overtime.minutes())
                            <= 60
                        && hourly.regular <= total.regular
                        && hourly.overtime <= total.overtime,
                    "Daily actuals cannot be lower than the hours already posted. Edit those hours first.",
                )?;
            }
        }
        if self.actual_finish.is_some() {
            ensure(
                self.remaining_duration.is_none_or(WorkDuration::is_zero)
                    && self.assignments.values().all(|progress| {
                        progress.remaining.is_none_or(WorkDuration::is_zero)
                            && progress.overtime.is_zero()
                    }),
                "A finished task cannot have remaining work or overtime",
            )?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LevelScope {
    #[default]
    All,
    Resources(BTreeSet<ResourceId>),
    Tasks(BTreeSet<TaskId>),
}

impl LevelScope {
    pub(crate) fn includes(&self, task: TaskId, resource: ResourceId) -> bool {
        match self {
            Self::All => true,
            Self::Resources(resources) => resources.contains(&resource),
            Self::Tasks(tasks) => tasks.contains(&task),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictInterval {
    #[default]
    Minute,
    Hour,
    Day,
    Week,
    Month,
}

impl ConflictInterval {
    pub const ALL: [Self; 5] = [Self::Minute, Self::Hour, Self::Day, Self::Week, Self::Month];

    pub fn label(self) -> &'static str {
        match self {
            Self::Minute => "Minute",
            Self::Hour => "Hour",
            Self::Day => "Day",
            Self::Week => "Week",
            Self::Month => "Month",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LevelOrder {
    Id,
    Standard,
    #[default]
    Priority,
}

impl LevelOrder {
    pub const ALL: [Self; 3] = [Self::Id, Self::Standard, Self::Priority];

    pub fn label(self) -> &'static str {
        match self {
            Self::Id => "ID",
            Self::Standard => "Standard",
            Self::Priority => "Priority first",
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct LevelOptions {
    pub scope: LevelScope,
    pub within_slack: bool,
    pub split: bool,
    pub independent: bool,
    pub include_proposed: bool,
    pub interval: ConflictInterval,
    pub order: LevelOrder,
    pub from: Option<NaiveDate>,
    pub through: Option<NaiveDate>,
}

impl LevelOptions {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub fn valid_range(&self) -> bool {
        self.from.is_none_or(valid_date)
            && self.through.is_none_or(valid_date)
            && self
                .from
                .zip(self.through)
                .is_none_or(|(from, through)| from <= through)
    }
}

pub(crate) fn valid_date(date: NaiveDate) -> bool {
    (1..=9999).contains(&date.year())
}

pub(crate) fn ensure(valid: bool, message: &str) -> Result<(), PlanError> {
    if valid {
        Ok(())
    } else {
        Err(PlanError::Invalid(message.into()))
    }
}

pub(crate) fn standard_shifts() -> [Shift; 2] {
    WORK_PERIODS.map(|(start, finish)| Shift {
        start: start as u16,
        finish: finish as u16,
    })
}
