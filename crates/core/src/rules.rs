use crate::{
    MINUTES_PER_HOUR, Plan, ResourceId, Task, TaskId, TaskSplit, WorkDuration, planning::valid_date,
};
use chrono::{NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt, str::FromStr};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkType {
    #[default]
    FinishStart,
    StartStart,
    FinishFinish,
    StartFinish,
}

impl LinkType {
    pub fn from_finish(self) -> bool {
        matches!(self, Self::FinishStart | Self::FinishFinish)
    }

    pub fn to_finish(self) -> bool {
        matches!(self, Self::FinishFinish | Self::StartFinish)
    }
}

impl fmt::Display for LinkType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::FinishStart => "FS",
            Self::StartStart => "SS",
            Self::FinishFinish => "FF",
            Self::StartFinish => "SF",
        })
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LagKind {
    #[default]
    Working,
    Elapsed,
    Percent,
    ElapsedPercent,
}

impl LagKind {
    pub fn is_working(&self) -> bool {
        *self == Self::Working
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Link {
    pub kind: LinkType,
    /// Signed minutes or whole percent, depending on the lag kind.
    pub lag: i64,
    #[serde(skip_serializing_if = "LagKind::is_working")]
    pub lag_kind: LagKind,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Dependency {
    pub predecessor: TaskId,
    pub link: Link,
}

impl fmt::Display for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.display_with_units(crate::WorkTimeUnits::default())
            .fmt(f)
    }
}

impl Link {
    pub fn display_with_units(self, units: crate::WorkTimeUnits) -> impl fmt::Display {
        DisplayLink { link: self, units }
    }
}

struct DisplayLink {
    link: Link,
    units: crate::WorkTimeUnits,
}

impl fmt::Display for DisplayLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Link {
            kind,
            lag,
            lag_kind,
        } = self.link;
        write!(f, "{kind}")?;
        if lag != 0 {
            let sign = if lag < 0 { '-' } else { '+' };
            let magnitude = lag.unsigned_abs();
            match lag_kind {
                LagKind::Working => {
                    // Predecessor lists also use spaces to separate links.
                    let day = u64::from(self.units.minutes_per_day).max(1);
                    let (amount, unit) = if magnitude.is_multiple_of(day) {
                        (magnitude / day, 'd')
                    } else if magnitude.is_multiple_of(MINUTES_PER_HOUR) {
                        (magnitude / MINUTES_PER_HOUR, 'h')
                    } else {
                        (magnitude, 'm')
                    };
                    write!(f, "{sign}{amount}{unit}")?;
                }
                LagKind::Elapsed => write!(f, "{sign}{magnitude}em")?,
                LagKind::Percent => write!(f, "{sign}{magnitude}%")?,
                LagKind::ElapsedPercent => write!(f, "{sign}{magnitude}e%")?,
            }
        }
        Ok(())
    }
}

impl fmt::Display for Dependency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.display_with_units(crate::WorkTimeUnits::default())
            .fmt(f)
    }
}

impl Dependency {
    pub fn display_with_units(self, units: crate::WorkTimeUnits) -> impl fmt::Display {
        DisplayDependency {
            dependency: self,
            units,
        }
    }
}

struct DisplayDependency {
    dependency: Dependency,
    units: crate::WorkTimeUnits,
}

impl fmt::Display for DisplayDependency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Dependency { predecessor, link } = self.dependency;
        write!(f, "{predecessor}")?;
        if link != Link::default() {
            write!(f, "{}", link.display_with_units(self.units))?;
        }
        Ok(())
    }
}

impl FromStr for Dependency {
    type Err = String;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        Self::parse_with_units(input, crate::WorkTimeUnits::default())
    }
}

impl Dependency {
    pub fn parse_with_units(input: &str, units: crate::WorkTimeUnits) -> Result<Self, String> {
        let input = input.trim();
        let invalid = || {
            format!(
                "Invalid predecessor '{input}'. Use a task ID or a link such as 3SS+2h, 4FF-1ed, or 5FS-50%."
            )
        };
        let end = input.bytes().take_while(u8::is_ascii_digit).count();
        let (id, tail) = input.split_at(end);
        let predecessor = TaskId(id.parse().map_err(|_| invalid())?);
        let tail = tail.trim();
        let (kind, lag) = if tail.is_empty() || tail.starts_with(['+', '-']) {
            (LinkType::FinishStart, tail)
        } else {
            let code = tail.get(..2).ok_or_else(invalid)?;
            let kind = match code.to_ascii_uppercase().as_str() {
                "FS" => LinkType::FinishStart,
                "SS" => LinkType::StartStart,
                "FF" => LinkType::FinishFinish,
                "SF" => LinkType::StartFinish,
                _ => return Err(invalid()),
            };
            (kind, tail[2..].trim_start())
        };
        let (lag, lag_kind) = if lag.is_empty() {
            (0, LagKind::Working)
        } else {
            let sign = match lag.as_bytes()[0] {
                b'+' => 1,
                b'-' => -1,
                _ => return Err(invalid()),
            };
            let magnitude = lag[1..].trim().to_ascii_lowercase();
            let (value, kind) = parse_lag(&magnitude, units).ok_or_else(invalid)?;
            (
                i64::try_from(value).map_err(|_| invalid())? * sign,
                if value == 0 { LagKind::Working } else { kind },
            )
        };
        Ok(Self {
            predecessor,
            link: Link {
                kind,
                lag,
                lag_kind,
            },
        })
    }
}

fn parse_lag(value: &str, units: crate::WorkTimeUnits) -> Option<(u64, LagKind)> {
    if let Some(number) = value.strip_suffix("e%") {
        return Some((number.trim().parse().ok()?, LagKind::ElapsedPercent));
    }
    if let Some(number) = value.strip_suffix('%') {
        return Some((number.trim().parse().ok()?, LagKind::Percent));
    }
    for (unit, multiplier) in [("em", 1), ("eh", 60), ("ed", 1440), ("ew", 10080)] {
        if let Some(number) = value.strip_suffix(unit) {
            return Some((
                crate::work::parse_minutes(number.trim(), multiplier)?,
                LagKind::Elapsed,
            ));
        }
    }
    Some((units.parse_work(value).ok()?.minutes(), LagKind::Working))
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConstraintKind {
    StartNoEarlier,
    StartNoLater,
    FinishNoEarlier,
    FinishNoLater,
    MustStart,
    MustFinish,
}

impl ConstraintKind {
    pub const ALL: [Self; 6] = [
        Self::StartNoEarlier,
        Self::StartNoLater,
        Self::FinishNoEarlier,
        Self::FinishNoLater,
        Self::MustStart,
        Self::MustFinish,
    ];

    pub fn fixed(self) -> bool {
        matches!(self, Self::MustStart | Self::MustFinish)
    }

    pub fn on_finish(self) -> bool {
        matches!(
            self,
            Self::FinishNoEarlier | Self::FinishNoLater | Self::MustFinish
        )
    }

    pub(crate) fn respects(self, at: u64, start: u64, finish: u64) -> bool {
        let edge = if self.on_finish() { finish } else { start };
        match self {
            Self::StartNoEarlier | Self::FinishNoEarlier => edge >= at,
            Self::StartNoLater | Self::FinishNoLater => edge <= at,
            Self::MustStart | Self::MustFinish => edge == at,
        }
    }
}

impl fmt::Display for ConstraintKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::StartNoEarlier => "Start no earlier than",
            Self::StartNoLater => "Start no later than",
            Self::FinishNoEarlier => "Finish no earlier than",
            Self::FinishNoLater => "Finish no later than",
            Self::MustStart => "Must start on",
            Self::MustFinish => "Must finish on",
        })
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct DateConstraint {
    pub kind: ConstraintKind,
    pub at: NaiveDateTime,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct TaskDates {
    pub constraint: Option<DateConstraint>,
    pub deadline: Option<NaiveDateTime>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SchedulePlacement {
    #[default]
    ProjectDefault,
    AsSoonAsPossible,
    AsLateAsPossible,
}

impl SchedulePlacement {
    fn is_default(&self) -> bool {
        *self == Self::ProjectDefault
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct TaskHyperlink {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub address: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub subaddress: String,
}

impl TaskHyperlink {
    pub fn is_empty(&self) -> bool {
        self.title.is_empty() && self.address.is_empty() && self.subaddress.is_empty()
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct TaskRules {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub milestone: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub estimated: bool,
    #[serde(skip_serializing_if = "crate::FixedCost::is_default")]
    pub fixed_cost: crate::FixedCost,
    #[serde(skip_serializing_if = "crate::EarnedValueMethod::is_default")]
    pub earned_value_method: crate::EarnedValueMethod,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub physical_percent_complete: Option<u8>,
    /// A recurring marker imported without the series definition.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub recurring: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub manual: Option<crate::ManualSchedule>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub inactive: bool,
    #[serde(skip_serializing_if = "SchedulePlacement::is_default")]
    pub placement: SchedulePlacement,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub links: BTreeMap<TaskId, Link>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub constraint: Option<DateConstraint>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deadline: Option<NaiveDateTime>,
    /// Elapsed minutes applied to a task's early start or late finish, depending on the anchor.
    #[serde(skip_serializing_if = "is_zero")]
    pub leveling_delay_minutes: i64,
    /// The earliest date for remaining work after a reporting cutoff.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remaining_not_before: Option<chrono::NaiveDate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wbs_code: Option<String>,
    #[serde(skip_serializing_if = "TaskHyperlink::is_empty")]
    pub hyperlink: TaskHyperlink,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub prevent_leveling_split: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub rollup_milestone: bool,
}

fn is_zero(minutes: &i64) -> bool {
    *minutes == 0
}

pub(crate) fn valid_minute(at: NaiveDateTime) -> bool {
    valid_date(at.date())
        && at.and_utc().timestamp().rem_euclid(60) == 0
        && at.and_utc().timestamp_subsec_nanos() == 0
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(remote = "Self")]
pub struct Baseline {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_on: Option<NaiveDate>,
    pub finish: Option<NaiveDateTime>,
    pub currency: String,
    /// The whole project, including each purchase once in the cost and dated totals.
    #[serde(flatten)]
    pub usage: BaselineUsage,
    pub tasks: BTreeMap<TaskId, BaselineTask>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub resources: BTreeMap<ResourceId, BaselineUsage>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub assignments: BTreeMap<TaskId, BTreeMap<ResourceId, BaselineAssignment>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fixed_costs: BTreeMap<TaskId, BaselineFixedCost>,
    /// Breakdown of the purchases already included in project usage.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub procurement: Option<crate::procurement::Budget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report_budget: Option<crate::report::ReportBudget>,
}

// Version 1 stores the task subtotal and the purchase breakdown in the same
// slot. Preserve that representation for older readers and for saved risk
// and scenario fingerprints. Everywhere in the app, usage is the full total.
impl Serialize for Baseline {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.procurement.is_none() {
            return Self::serialize(self, serializer);
        }
        let mut stored = self.clone();
        stored.usage = self
            .project_cost_usage(crate::report::ReportCostScope::ExcludingProcurement)
            .ok_or_else(|| serde::ser::Error::custom("Inconsistent project baseline costs"))?;
        Self::serialize(&stored, serializer)
    }
}

impl<'de> Deserialize<'de> for Baseline {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut saved = Self::deserialize(deserializer)?;
        saved
            .include_purchases()
            .map_err(serde::de::Error::custom)?;
        Ok(saved)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BaselineFixedCost {
    pub cents: u64,
    /// Absent when an interchange file only supplies the saved amount.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accrual: Option<crate::Accrual>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub periods: Vec<BaselinePeriod>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct BaselineUsage {
    #[serde(default)]
    pub work: WorkDuration,
    #[serde(with = "decimal")]
    pub cost: u128,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub periods: Vec<BaselinePeriod>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct BaselineAssignment {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<NaiveDateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish: Option<NaiveDateTime>,
    pub usage: BaselineUsage,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct BaselinePeriod {
    pub start: NaiveDateTime,
    pub finish: NaiveDateTime,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<u8>,
    pub amount: BaselineAmount,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BaselineAmount {
    Work(WorkDuration),
    Cost(#[serde(with = "decimal")] u128),
}

pub const MAX_BASELINE_SLOT: u8 = 10;

pub fn baseline_name(slot: u8) -> String {
    if slot == 0 {
        "Baseline".into()
    } else {
        format!("Baseline {slot}")
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BaselineTask {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<NaiveDateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish: Option<NaiveDateTime>,
    pub duration: WorkDuration,
    #[serde(default, skip_serializing_if = "crate::DurationBasis::is_working")]
    pub duration_basis: crate::DurationBasis,
    #[serde(flatten)]
    pub usage: BaselineUsage,
    pub splits: Vec<TaskSplit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_curve: Option<BaselineCostCurve>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BaselineCostCurve {
    pub duration_windows: Vec<BaselineWindow>,
    pub assignments: BTreeMap<ResourceId, Vec<BaselineCostSpan>>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BaselineWindow {
    pub start: NaiveDateTime,
    pub finish: NaiveDateTime,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BaselineCostSpan {
    pub window: BaselineWindow,
    #[serde(with = "decimal")]
    pub scaled_cost: u128,
}

impl BaselineTask {
    pub fn dates(&self) -> Option<(NaiveDateTime, NaiveDateTime)> {
        self.start
            .zip(self.finish)
            .filter(|(start, finish)| start <= finish)
    }
}

pub(crate) mod decimal {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(amount: &u128, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(amount)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u128, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(D::Error::custom)
    }
}

impl Plan {
    pub fn baseline_at(&self, slot: u8) -> Option<&Baseline> {
        if slot == 0 {
            self.baseline.as_ref()
        } else {
            self.numbered_baselines.get(&slot)
        }
    }

    pub fn baselines(&self) -> impl Iterator<Item = (u8, &Baseline)> {
        self.baseline.iter().map(|baseline| (0, baseline)).chain(
            self.numbered_baselines
                .iter()
                .map(|(&slot, baseline)| (slot, baseline)),
        )
    }

    pub(crate) fn set_baseline_at(
        &mut self,
        slot: u8,
        baseline: Option<Baseline>,
    ) -> Result<(), crate::PlanError> {
        match (slot, baseline) {
            (0, baseline) => self.baseline = baseline,
            (1..=MAX_BASELINE_SLOT, Some(baseline)) => {
                self.numbered_baselines.insert(slot, baseline);
            }
            (1..=MAX_BASELINE_SLOT, None) => {
                self.numbered_baselines.remove(&slot);
            }
            _ => {
                return Err(crate::PlanError::Invalid(format!(
                    "Choose a baseline slot from 0 to {MAX_BASELINE_SLOT}"
                )));
            }
        }
        Ok(())
    }

    pub fn placement(&self, id: TaskId) -> SchedulePlacement {
        self.task_rules
            .get(&id)
            .map_or(SchedulePlacement::ProjectDefault, |rules| rules.placement)
    }

    pub fn manual_schedule(&self, id: TaskId) -> Option<&crate::ManualSchedule> {
        self.task_rules.get(&id)?.manual.as_ref()
    }

    pub fn explicitly_inactive(&self, id: TaskId) -> bool {
        self.task_rules.get(&id).is_some_and(|rules| rules.inactive)
    }

    pub fn link(&self, successor: TaskId, predecessor: TaskId) -> Link {
        self.task_rules
            .get(&successor)
            .and_then(|rules| rules.links.get(&predecessor))
            .copied()
            .unwrap_or_default()
    }

    pub fn dependencies<'a>(&'a self, task: &'a Task) -> impl Iterator<Item = Dependency> + 'a {
        task.predecessors.iter().map(|&predecessor| Dependency {
            predecessor,
            link: self.link(task.id, predecessor),
        })
    }

    pub fn constraint(&self, task: TaskId) -> Option<DateConstraint> {
        self.task_rules.get(&task)?.constraint
    }

    pub fn deadline(&self, task: TaskId) -> Option<NaiveDateTime> {
        self.task_rules.get(&task)?.deadline
    }
}
