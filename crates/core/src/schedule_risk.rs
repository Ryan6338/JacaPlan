use crate::procurement::ItemId;
use std::collections::BTreeMap;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::{DateTime, NaiveDateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    MINUTES_PER_DAY, Plan, PlanError, Schedule, TaskId, TaskMode, Timing, WorkDuration,
    work::MAX_WORK_DAYS,
};

mod run;
#[cfg(test)]
mod tests;
pub use run::simulate;

pub const DEFAULT_ITERATIONS: u32 = 1_000;
pub const MAX_ITERATIONS: u32 = 20_000;
const MAX_MINUTES: u64 = MAX_WORK_DAYS * MINUTES_PER_DAY;

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ScheduleRisk {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub profiles: BTreeMap<TaskId, Profile>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub purchases: BTreeMap<ItemId, Profile>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub prices: BTreeMap<ItemId, Class>,
    #[serde(skip_serializing_if = "ClassRanges::is_default")]
    pub ranges: ClassRanges,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved: Option<Box<SavedRun>>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    #[default]
    Low,
    Medium,
    High,
    VeryHigh,
}

impl Class {
    pub const ALL: [Self; 4] = [Self::Low, Self::Medium, Self::High, Self::VeryHigh];

    pub fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::Medium => "Medium",
            Self::High => "High",
            Self::VeryHigh => "Very high",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Distribution {
    #[default]
    Triangular,
    Pert,
}

impl Distribution {
    pub fn label(self) -> &'static str {
        match self {
            Self::Triangular => "Triangular",
            Self::Pert => "PERT",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Range {
    pub optimistic: WorkDuration,
    pub pessimistic: WorkDuration,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Multipliers {
    pub optimistic_percent: u16,
    pub pessimistic_percent: u16,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ClassRanges {
    pub low: Multipliers,
    pub medium: Multipliers,
    pub high: Multipliers,
    pub very_high: Multipliers,
}

impl Default for ClassRanges {
    fn default() -> Self {
        let range = |optimistic_percent, pessimistic_percent| Multipliers {
            optimistic_percent,
            pessimistic_percent,
        };
        Self {
            low: range(90, 120),
            medium: range(85, 150),
            high: range(80, 200),
            very_high: range(75, 300),
        }
    }
}

impl ClassRanges {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// Show the class factors as changes from the most likely estimate.
    pub fn label(&self, class: Class) -> String {
        let range = self.get(class);
        format!(
            "{} ({:+}%/{:+}%)",
            class.label(),
            i32::from(range.optimistic_percent) - 100,
            i32::from(range.pessimistic_percent) - 100,
        )
    }

    /// Accept plain class names as well as the labels copied from the grid.
    pub fn parse_class(&self, value: &str) -> Option<Class> {
        Class::ALL.into_iter().find(|&class| {
            class.label().eq_ignore_ascii_case(value)
                || self.label(class).eq_ignore_ascii_case(value)
        })
    }

    pub fn get(&self, class: Class) -> Multipliers {
        match class {
            Class::Low => self.low,
            Class::Medium => self.medium,
            Class::High => self.high,
            Class::VeryHigh => self.very_high,
        }
    }

    pub fn get_mut(&mut self, class: Class) -> &mut Multipliers {
        match class {
            Class::Low => &mut self.low,
            Class::Medium => &mut self.medium,
            Class::High => &mut self.high,
            Class::VeryHigh => &mut self.very_high,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Profile {
    pub class: Class,
    pub range: Option<Range>,
    pub distribution: Distribution,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Options {
    pub iterations: u32,
    pub seed: u64,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            iterations: DEFAULT_ITERATIONS,
            seed: 42,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Percentiles {
    pub p50: NaiveDateTime,
    pub p80: NaiveDateTime,
    pub p90: NaiveDateTime,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Bin {
    pub from: NaiveDateTime,
    pub through: NaiveDateTime,
    pub count: u32,
    pub cumulative: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Forecast {
    pub deterministic: NaiveDateTime,
    pub baseline: Option<NaiveDateTime>,
    pub percentiles: Percentiles,
    pub completed: u32,
    pub deadline: Option<NaiveDateTime>,
    pub on_time: Option<u32>,
    pub bins: Vec<Bin>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Driver {
    pub task: TaskId,
    /// Signed Pearson coefficient in hundredths of a percent.
    pub correlation: i16,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Criticality {
    pub critical: u32,
    pub scheduled: u32,
}

impl Criticality {
    pub fn percent(self) -> Option<u32> {
        (self.scheduled > 0).then(|| (100 * self.critical + self.scheduled / 2) / self.scheduled)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CostPercentiles {
    #[serde(with = "crate::rules::decimal")]
    pub p50: u128,
    #[serde(with = "crate::rules::decimal")]
    pub p80: u128,
    #[serde(with = "crate::rules::decimal")]
    pub p90: u128,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Simulation {
    pub fingerprint: String,
    pub options: Options,
    pub finish: Forecast,
    pub milestones: BTreeMap<TaskId, Forecast>,
    /// Finish dates sampled independently for each scheduled row, including summaries.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub task_finishes: BTreeMap<TaskId, Percentiles>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub purchases: BTreeMap<ItemId, Forecast>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped_purchases: Vec<ItemId>,
    /// Total bill of materials in project currency cents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub procurement_cost: Option<CostPercentiles>,
    pub criticality: BTreeMap<TaskId, Criticality>,
    pub drivers: Vec<Driver>,
    pub skipped_profiles: Vec<TaskId>,
    pub failed: u32,
    pub constraint_conflicts: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SavedRun {
    pub recorded: DateTime<Utc>,
    pub simulation: Simulation,
}

#[derive(Clone, Debug)]
pub enum Edit {
    PriceClass {
        item: ItemId,
        class: Option<Class>,
    },
    Purchase {
        item: ItemId,
        profile: Option<Profile>,
    },
    Profile {
        task: TaskId,
        profile: Option<Profile>,
    },
    ClassRanges(ClassRanges),
    Save(Box<SavedRun>),
}

impl ScheduleRisk {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn current(&self, plan: &Plan) -> Option<&SavedRun> {
        self.saved
            .as_deref()
            .filter(|saved| saved.simulation.is_current(plan))
    }

    pub fn task_class(&self, plan: &Plan, index: usize) -> Option<Class> {
        let task = plan.tasks.get(index)?;
        if plan.is_summary(index) {
            plan.tasks[index + 1..]
                .iter()
                .take_while(|child| child.depth > task.depth)
                .filter_map(|child| self.profiles.get(&child.id).map(|p| p.class))
                .max()
        } else {
            self.profiles.get(&task.id).map(|p| p.class)
        }
    }

    pub fn task_range(&self, task: TaskId, remaining: WorkDuration) -> Option<Range> {
        self.resolve_range(*self.profiles.get(&task)?, remaining)
    }

    pub fn class_range(&self, class: Class, remaining: WorkDuration) -> Option<Range> {
        self.resolve_range(
            Profile {
                class,
                ..Profile::default()
            },
            remaining,
        )
    }

    fn resolve_range(&self, profile: Profile, remaining: WorkDuration) -> Option<Range> {
        let (optimistic, pessimistic) = bounds(profile, &self.ranges, remaining.minutes()).ok()?;
        Some(Range {
            optimistic: WorkDuration::from_minutes(optimistic),
            pessimistic: WorkDuration::from_minutes(pessimistic),
        })
    }
}

impl Simulation {
    pub fn is_current(&self, plan: &Plan) -> bool {
        fingerprint(plan).is_ok_and(|current| current == self.fingerprint)
    }
}

impl Plan {
    pub fn has_schedule_risk_details(&self) -> bool {
        use crate::report::ReportContent;

        let risk_columns = |columns: &[crate::TaskColumn]| {
            columns.iter().any(|column| column.field.is_risk_field())
        };
        !self.schedule_risk.is_default()
            || self
                .gantt_views
                .values()
                .any(|view| risk_columns(&view.task_columns))
            || self.gantt_column_presets.as_ref().is_some_and(|presets| {
                presets
                    .values()
                    .any(|view| risk_columns(&view.task_columns))
            })
            || self
                .reports
                .iter()
                .flat_map(|report| &report.pages)
                .flat_map(|page| &page.blocks)
                .any(|block| matches!(block.content, ReportContent::ScheduleRisk { .. }))
    }
}

pub(crate) fn edit(plan: &mut Plan, schedule: &Schedule, edit: Edit) -> Result<(), PlanError> {
    match edit {
        Edit::Profile {
            task,
            profile: Some(profile),
        } => {
            let index = plan.index(task).ok_or(PlanError::MissingTask(task))?;
            let row = &schedule.rows[index];
            if plan.is_summary(index) || !task_profile_eligible(row) {
                return Err(invalid(
                    "Set uncertainty on an active, automatically scheduled leaf with remaining duration.",
                ));
            }
            bounds(
                profile,
                &plan.schedule_risk.ranges,
                row.remaining_duration.minutes(),
            )?;
            plan.schedule_risk.profiles.insert(task, profile);
        }
        Edit::Profile {
            task,
            profile: None,
        } => {
            plan.schedule_risk.profiles.remove(&task);
        }
        Edit::PriceClass { item, class } => {
            if let Some(class) = class {
                let index = plan
                    .procurement
                    .index(item)
                    .ok_or_else(|| invalid("Select an existing purchase."))?;
                if plan.procurement.is_summary(index)
                    || plan.procurement.items()[index]
                        .details
                        .received_date
                        .is_some()
                {
                    return Err(invalid("Set price risk on an unreceived component."));
                }
                plan.schedule_risk.prices.insert(item, class);
            } else {
                plan.schedule_risk.prices.remove(&item);
            }
        }
        Edit::Purchase { item, profile } => {
            if let Some(profile) = profile {
                let index = plan
                    .procurement
                    .index(item)
                    .ok_or_else(|| invalid("Select an existing purchase."))?;
                let details = &plan.procurement.items()[index].details;
                if plan.procurement.is_summary(index) || details.received_date.is_some() {
                    return Err(invalid("Set lead time risk on an unreceived component."));
                }
                // Allow choosing a class before the lead time is entered.
                if !details.lead_time.length.is_zero() || profile.range.is_some() {
                    bounds(profile, &plan.schedule_risk.ranges, details.lead_time.length.minutes())
                        .map_err(|_| invalid("The range must contain the current lead time and stay within the duration limit."))?;
                }
                plan.schedule_risk.purchases.insert(item, profile);
            } else {
                plan.schedule_risk.purchases.remove(&item);
            }
        }
        Edit::ClassRanges(ranges) => plan.schedule_risk.ranges = ranges,
        Edit::Save(run) => {
            if !run.simulation.is_current(plan) {
                return Err(invalid(
                    "The schedule or risk assumptions changed. Run the simulation again before saving.",
                ));
            }
            plan.schedule_risk.saved = Some(run);
        }
    }
    validate(plan)
}

pub(crate) fn validate(plan: &Plan) -> Result<(), PlanError> {
    let risk = &plan.schedule_risk;
    for class in Class::ALL {
        let range = risk.ranges.get(class);
        if range.optimistic_percent == 0
            || range.optimistic_percent > 100
            || !(100..=1000).contains(&range.pessimistic_percent)
        {
            return Err(invalid(
                "Class factors must bracket 100%. Use 1–100% optimistic and 100–1000% pessimistic.",
            ));
        }
    }
    for (&id, profile) in &risk.profiles {
        if plan.index(id).is_none()
            || profile.range.is_some_and(|range| {
                range.optimistic.is_zero()
                    || range.optimistic > range.pessimistic
                    || range.pessimistic.minutes() > MAX_MINUTES
            })
        {
            return Err(invalid(
                "Use a class or a positive, ordered uncertainty range for an existing task.",
            ));
        }
    }
    if !risk.purchases.is_empty() || !risk.prices.is_empty() {
        let mut missing = risk.purchases.len() + risk.prices.len();
        for item in plan.procurement.items() {
            if risk.prices.contains_key(&item.id) {
                missing -= 1;
            }
            if let Some(profile) = risk.purchases.get(&item.id) {
                missing -= 1;
                if profile.range.is_some_and(|range| {
                    range.optimistic.is_zero()
                        || range.optimistic > range.pessimistic
                        || range.pessimistic.minutes() > MAX_MINUTES
                }) {
                    return Err(invalid(
                        "Use a positive, ordered procurement lead time range.",
                    ));
                }
            }
        }
        if missing != 0 {
            return Err(invalid(
                "A risk class references a missing procurement item.",
            ));
        }
    }
    if let Some(saved) = risk.saved.as_deref() {
        let run = &saved.simulation;
        if !(1..=MAX_ITERATIONS).contains(&run.options.iterations)
            || run.finish.completed == 0
            || run.finish.completed.checked_add(run.failed) != Some(run.options.iterations)
            || run.constraint_conflicts > run.finish.completed
            || !URL_SAFE_NO_PAD
                .decode(&run.fingerprint)
                .is_ok_and(|bytes| bytes.len() == 32)
            || run
                .procurement_cost
                .as_ref()
                .is_some_and(|cost| cost.p50 > cost.p80 || cost.p80 > cost.p90)
            || !valid_forecast(&run.finish, run.options.iterations)
            || run
                .milestones
                .values()
                .chain(run.purchases.values())
                .any(|forecast| !valid_forecast(forecast, run.finish.completed))
            || run
                .task_finishes
                .values()
                .any(|p| p.p50 > p.p80 || p.p80 > p.p90)
            || run.criticality.values().any(|count| {
                count.critical > count.scheduled || count.scheduled > run.finish.completed
            })
            || run
                .drivers
                .iter()
                .any(|driver| driver.correlation.unsigned_abs() > 10_000)
        {
            return Err(invalid("The saved schedule risk results are invalid."));
        }
    }
    Ok(())
}

fn valid_forecast(forecast: &Forecast, limit: u32) -> bool {
    forecast.completed > 0
        && forecast.completed <= limit
        && forecast.percentiles.p50 <= forecast.percentiles.p80
        && forecast.percentiles.p80 <= forecast.percentiles.p90
        && forecast.deadline.is_some() == forecast.on_time.is_some()
        && forecast
            .on_time
            .is_none_or(|count| count <= forecast.completed)
        && forecast
            .bins
            .last()
            .is_some_and(|bin| bin.cumulative == forecast.completed)
        && forecast
            .bins
            .iter()
            .all(|bin| bin.from <= bin.through && bin.count > 0)
        && forecast.bins.windows(2).all(|pair| {
            pair[0].through < pair[1].from
                && pair[0].cumulative.checked_add(pair[1].count) == Some(pair[1].cumulative)
        })
        && forecast
            .bins
            .first()
            .is_some_and(|bin| bin.count == bin.cumulative)
}

fn fingerprint(plan: &Plan) -> Result<String, PlanError> {
    let inputs = (
        1u8,
        plan.start,
        plan.finish_anchor,
        &plan.calendar,
        &plan.tasks,
        &plan.resources,
        &plan.task_rules,
        &plan.baseline,
        &plan.critical_path,
        &plan.recurring_tasks,
        &plan.schedule_risk.profiles,
        &plan.schedule_risk.ranges,
        &plan.procurement,
        &plan.schedule_risk.purchases,
        &plan.schedule_risk.prices,
    );
    let bytes = if plan.external_links.entries.is_empty() {
        // Keep existing forecasts valid for plans without external predecessors.
        serde_json::to_vec(&inputs)
    } else {
        let predecessors: Vec<_> = plan
            .external_links
            .entries
            .iter()
            .map(|entry| (&entry.link, entry.window))
            .collect();
        serde_json::to_vec(&(inputs, predecessors))
    }
    .map_err(|_| invalid("Could not identify the schedule risk inputs."))?;
    Ok(URL_SAFE_NO_PAD.encode(Sha256::digest(bytes)))
}

pub fn task_profile_eligible(timing: &Timing) -> bool {
    timing.active
        && timing.scheduled
        && timing.mode == TaskMode::Automatic
        && timing.actual_finish.is_none()
        && !timing.remaining_duration.is_zero()
        && !timing.manual_finish
}

fn bounds(profile: Profile, ranges: &ClassRanges, likely: u64) -> Result<(u64, u64), PlanError> {
    let (optimistic, pessimistic) = if let Some(range) = profile.range {
        (range.optimistic.minutes(), range.pessimistic.minutes())
    } else {
        let range = ranges.get(profile.class);
        (
            (likely * u64::from(range.optimistic_percent) / 100).max(1),
            (likely * u64::from(range.pessimistic_percent)).div_ceil(100),
        )
    };
    if optimistic == 0 || optimistic > likely || likely > pessimistic || pessimistic > MAX_MINUTES {
        return Err(invalid(
            "The uncertainty range must contain the current remaining duration and stay within the schedule duration limit.",
        ));
    }
    Ok((optimistic, pessimistic))
}

fn invalid(message: &str) -> PlanError {
    PlanError::Invalid(message.into())
}
