use crate::{
    Calendar, LevelOptions, LevelScope, Plan, PlanError, ResourcePlanning, SchedulePoint, TaskId,
    TaskPlanning, WorkDuration, WorkingCalendar,
    planning::{MAX_MONEY, MAX_UNITS, ensure, valid_date},
};
use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt,
};

/// Work capacity in hundredths of a percent. Material amounts use thousandths of a unit.
pub const FULL_UNITS: u32 = 10_000;
pub const MATERIAL_UNIT: u32 = 1_000;

/// Unsigned amount with two fractional digits. The caller supplies any
/// currency and sign. Integer arithmetic preserves even the largest totals.
pub fn display_minor_units(cents: u128) -> impl fmt::Display {
    fmt::from_fn(move |f| write!(f, "{}.{:02}", cents / 100, cents % 100))
}

#[test]
fn minor_units_keep_exact_fractional_digits() {
    for (amount, expected) in [
        (0, "0.00"),
        (1, "0.01"),
        (99, "0.99"),
        (100, "1.00"),
        (u128::MAX, "3402823669209384634633746074317682114.55"),
    ] {
        assert_eq!(display_minor_units(amount).to_string(), expected);
    }
}

/// Combine parsed decimal parts into an exact fixed-point resource amount.
/// `fraction_digits` includes leading zeroes in the fractional part.
pub fn scale_decimal_parts(
    whole: u128,
    fraction: u128,
    fraction_digits: u32,
    places: u32,
) -> Option<u128> {
    let fraction_scale = 10u128.checked_pow(places.checked_sub(fraction_digits)?)?;
    whole
        .checked_mul(10u128.checked_pow(places)?)?
        .checked_add(fraction.checked_mul(fraction_scale)?)
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct ResourceId(pub u32);

impl fmt::Display for ResourceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResourceKind {
    #[default]
    Work,
    Material,
    Cost,
}

impl ResourceKind {
    pub const ALL: [Self; 3] = [Self::Work, Self::Material, Self::Cost];
}

impl fmt::Display for ResourceKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Work => "Work",
            Self::Material => "Material",
            Self::Cost => "Cost",
        })
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Resource {
    pub id: ResourceId,
    pub name: String,
    pub kind: ResourceKind,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub budget: bool,
    pub group: String,
    pub material_label: String,
    pub max_units: u32,
    /// Cents per hour for work resources, cents per unit for materials.
    pub standard_rate: u64,
    pub cost_per_use: u64,
    /// Work resource availability within the project calendar.
    pub calendar: Option<Calendar>,
    #[serde(default, skip_serializing_if = "ResourcePlanning::is_default")]
    pub planning: Box<ResourcePlanning>,
}

impl Resource {
    pub fn new(id: ResourceId, name: impl Into<String>, kind: ResourceKind) -> Self {
        Self {
            id,
            name: name.into(),
            kind,
            budget: false,
            group: String::new(),
            material_label: String::new(),
            max_units: FULL_UNITS,
            standard_rate: 0,
            cost_per_use: 0,
            calendar: None,
            planning: Box::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AssignmentAmount {
    WorkUnits(u32),
    MaterialQuantity(u32),
    MaterialPerDay(u32),
    Cost(u64),
}

impl AssignmentAmount {
    pub fn kind(self) -> ResourceKind {
        match self {
            Self::WorkUnits(_) => ResourceKind::Work,
            Self::MaterialQuantity(_) | Self::MaterialPerDay(_) => ResourceKind::Material,
            Self::Cost(_) => ResourceKind::Cost,
        }
    }

    pub fn for_resource(resource: &Resource) -> Self {
        match resource.kind {
            ResourceKind::Work => Self::WorkUnits(resource.max_units.clamp(1, FULL_UNITS)),
            ResourceKind::Material => Self::MaterialQuantity(MATERIAL_UNIT),
            ResourceKind::Cost => Self::Cost(0),
        }
    }

    pub(crate) fn valid_for(self, kind: ResourceKind) -> bool {
        self.kind() == kind
            && match self {
                Self::WorkUnits(units) => (1..=MAX_UNITS).contains(&units),
                Self::MaterialQuantity(units) | Self::MaterialPerDay(units) => units > 0,
                Self::Cost(cents) => cents <= MAX_MONEY,
            }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskType {
    #[default]
    FixedUnits,
    FixedDuration,
    FixedWork,
}

impl TaskType {
    pub const ALL: [Self; 3] = [Self::FixedUnits, Self::FixedDuration, Self::FixedWork];
}

impl fmt::Display for TaskType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::FixedUnits => "Fixed units",
            Self::FixedDuration => "Fixed duration",
            Self::FixedWork => "Fixed work",
        })
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct TaskResources {
    pub task_type: TaskType,
    pub effort_driven: bool,
    pub work: Option<WorkDuration>,
    pub assignments: BTreeMap<ResourceId, AssignmentAmount>,
    #[serde(skip_serializing_if = "TaskPlanning::is_default")]
    pub planning: TaskPlanning,
}

impl TaskResources {
    pub fn work_resources(&self) -> impl Iterator<Item = (ResourceId, u32)> + '_ {
        self.assignments.iter().filter_map(|(&id, &amount)| {
            if let AssignmentAmount::WorkUnits(units) = amount {
                Some((id, units))
            } else {
                None
            }
        })
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Resources {
    pub pool: BTreeMap<ResourceId, Resource>,
    pub tasks: BTreeMap<TaskId, TaskResources>,
    pub next_id: u32,
    pub leveled: bool,
    pub currency: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub manual_actual_costs: bool,
    #[serde(skip_serializing_if = "crate::FixedCost::is_default")]
    pub project_fixed_cost: crate::FixedCost,
    #[serde(skip_serializing_if = "crate::Accrual::is_default")]
    pub default_fixed_cost_accrual: crate::Accrual,
    pub calendars: BTreeMap<String, WorkingCalendar>,
    pub project_calendar: Option<String>,
    pub status_date: Option<NaiveDate>,
    pub reschedule_remaining: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub reschedule_after_status_date: bool,
    pub leveling: LevelOptions,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum StatusReschedule {
    #[default]
    KeepSchedule,
    FromStatusDate,
    AfterStatusDate,
}

impl Default for Resources {
    fn default() -> Self {
        Self {
            pool: BTreeMap::new(),
            tasks: BTreeMap::new(),
            next_id: 1,
            leveled: false,
            currency: "USD".into(),
            manual_actual_costs: false,
            project_fixed_cost: crate::FixedCost::default(),
            default_fixed_cost_accrual: crate::Accrual::default(),
            calendars: BTreeMap::new(),
            project_calendar: None,
            status_date: None,
            reschedule_remaining: false,
            reschedule_after_status_date: false,
            leveling: LevelOptions::default(),
        }
    }
}

impl Resources {
    pub fn has_facility_details(&self) -> bool {
        self.pool.values().any(|resource| {
            !resource.planning.capacity_class.is_default()
                || !resource.planning.capabilities.is_empty()
        }) || self.tasks.values().any(|settings| {
            !settings.planning.facility_reservations.is_empty()
                || settings.planning.capability.is_some()
        })
    }

    pub fn status_reschedule(&self) -> StatusReschedule {
        match (self.reschedule_remaining, self.reschedule_after_status_date) {
            (true, true) => StatusReschedule::AfterStatusDate,
            (true, false) => StatusReschedule::FromStatusDate,
            (false, _) => StatusReschedule::KeepSchedule,
        }
    }

    pub(crate) fn reschedule_cutoff(&self) -> Option<NaiveDate> {
        let date = self.status_date?;
        match self.status_reschedule() {
            StatusReschedule::KeepSchedule => None,
            StatusReschedule::FromStatusDate => Some(date),
            StatusReschedule::AfterStatusDate => date.succ_opt().filter(|&date| valid_date(date)),
        }
    }

    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub fn has_manual_scheduling(&self) -> bool {
        self.tasks
            .values()
            .any(|task| task.planning.dates_pinned() || !task.planning.splits.is_empty())
    }

    pub fn has_advanced_planning(&self) -> bool {
        !self.calendars.is_empty()
            || self.project_calendar.is_some()
            || self.status_date.is_some()
            || self.reschedule_remaining
            || self.manual_actual_costs
            || !self.project_fixed_cost.is_default()
            || !self.default_fixed_cost_accrual.is_default()
            || !self.leveling.is_default()
            || self
                .pool
                .values()
                .any(|resource| resource.budget || !resource.planning.is_default())
            || self.tasks.values().any(|task| !task.planning.is_default())
    }

    pub(crate) fn validate(
        &self,
        plan: &Plan,
        indices: &HashMap<TaskId, usize>,
    ) -> Result<(), PlanError> {
        ensure(
            self.project_fixed_cost.cents <= MAX_MONEY,
            "Project fixed cost is out of range",
        )?;
        if self.next_id == 0 || self.pool.len() > 10_000 {
            return Err(PlanError::Invalid(
                "Invalid resource count or ID counter".into(),
            ));
        }
        if self.currency.len() != 3 || !self.currency.bytes().all(|byte| byte.is_ascii_uppercase())
        {
            return Err(PlanError::Invalid(
                "Enter a three-letter currency code, such as USD or AUD".into(),
            ));
        }
        ensure(
            self.project_calendar
                .as_ref()
                .is_none_or(|name| self.calendars.contains_key(name)),
            "The project base calendar does not exist",
        )?;
        for (name, calendar) in &self.calendars {
            ensure(
                !name.trim().is_empty(),
                "Enter a name for each base calendar",
            )?;
            calendar.validate()?;
        }
        ensure(
            self.status_date.is_none_or(|date| {
                valid_date(date) && (plan.finish_anchor.is_some() || date >= plan.start)
            }) && (!self.reschedule_remaining || self.status_date.is_some()),
            "Enter a valid status date. In a start-date schedule it must be on or after the project start.",
        )?;
        if self.reschedule_after_status_date
            && self.status_reschedule() == StatusReschedule::KeepSchedule
        {
            return Err(PlanError::Invalid(
                "Enable rescheduling to move work after the status date.".into(),
            ));
        }
        if self.status_reschedule() == StatusReschedule::AfterStatusDate
            && self.reschedule_cutoff().is_none()
        {
            return Err(PlanError::DateRange);
        }
        ensure(
            self.leveling.valid_range(),
            "Enter a valid leveling date range",
        )?;
        ensure(
            match &self.leveling.scope {
                LevelScope::All => true,
                LevelScope::Resources(ids) => {
                    !ids.is_empty()
                        && ids.iter().all(|id| {
                            self.pool.get(id).is_some_and(|resource| {
                                resource.kind == ResourceKind::Work && !resource.budget
                            })
                        })
                }
                LevelScope::Tasks(ids) => {
                    !ids.is_empty()
                        && ids.iter().all(|id| {
                            indices
                                .get(id)
                                .is_some_and(|&index| !plan.is_summary(index))
                        })
                }
            },
            "The task or work resource selected for leveling no longer exists",
        )?;
        for (&id, resource) in &self.pool {
            resource.planning.validate(plan)?;
            ensure(
                (resource.planning.capacity_class.is_default()
                    && resource.planning.capabilities.is_empty())
                    || resource.kind == ResourceKind::Work,
                "Capacity classification and capabilities apply to calendar-based resources.",
            )?;
            ensure(
                resource
                    .planning
                    .capabilities
                    .iter()
                    .all(|tag| !tag.trim().is_empty()),
                "Enter a name for each capability tag.",
            )?;
            if resource.planning.capacity_class.reservable() {
                ensure(
                    !resource.budget
                        && resource.max_units >= FULL_UNITS
                        && resource.max_units.is_multiple_of(FULL_UNITS)
                        && resource
                            .planning
                            .capacity
                            .iter()
                            .all(|period| period.units.is_multiple_of(FULL_UNITS)),
                    "Use whole facility units, including zero units for calibration or outage windows.",
                )?;
            }
            ensure(
                resource.kind == ResourceKind::Work
                    || (resource.planning.base_calendar.is_none()
                        && resource.planning.calendar == WorkingCalendar::default()
                        && resource.planning.capacity.is_empty()
                        && resource.planning.overtime_rate == 0),
                "Calendars, capacity and overtime apply to work resources",
            )?;
            if id != resource.id
                || id.0 == 0
                || id.0 >= self.next_id
                || resource.name.trim().is_empty()
            {
                return Err(PlanError::Invalid(format!(
                    "Invalid ID or missing name for resource #{id}"
                )));
            }
            if resource.max_units > MAX_UNITS
                || !resource
                    .planning
                    .standard_rate_detail
                    .valid(resource.standard_rate)
                || resource.cost_per_use > MAX_MONEY
            {
                return Err(PlanError::Invalid(format!(
                    "{} has a rate or capacity outside the supported range",
                    resource.name
                )));
            }
            if let Some(calendar) = &resource.calendar {
                if resource.kind != ResourceKind::Work
                    || (self.project_calendar.is_none()
                        && resource.planning.base_calendar.is_none()
                        && resource.planning.calendar == WorkingCalendar::default()
                        && !calendar
                            .working_week
                            .iter()
                            .zip(plan.calendar.working_week)
                            .any(|(&resource, project)| resource && project))
                {
                    return Err(PlanError::Invalid(format!(
                        "{} needs at least one working weekday shared with the project",
                        resource.name
                    )));
                }
                if calendar
                    .holidays
                    .keys()
                    .any(|date| !(1..=9999).contains(&date.year()))
                {
                    return Err(PlanError::DateRange);
                }
            }
        }

        let mut count = 0;
        for (&id, settings) in &self.tasks {
            let &index = indices.get(&id).ok_or(PlanError::MissingTask(id))?;
            let task = &plan.tasks[index];
            if plan.is_summary(index) {
                return Err(PlanError::Invalid(format!(
                    "{} has resource settings. Remove them before making it a summary task.",
                    task.name
                )));
            }
            if settings.work.is_some_and(|work| {
                work.is_zero()
                    || work.minutes() > crate::work::MAX_WORK_DAYS * crate::MINUTES_PER_DAY
            }) || (settings.work.is_some() && settings.work_resources().next().is_none())
            {
                return Err(PlanError::Invalid(format!(
                    "{} needs a positive supported work value and a work assignment",
                    task.name
                )));
            }
            settings.planning.validate(plan)?;
            if task.duration.is_zero() && settings.work_resources().next().is_some() {
                ensure(
                    settings.work.is_none()
                        && settings
                            .planning
                            .remaining_duration
                            .is_none_or(|d| d.is_zero())
                        && settings.work_resources().all(|(id, _)| {
                            settings.planning.assignments.get(&id).is_none_or(|detail| {
                                !detail.has_work_details()
                                    && detail.actual_costs.is_none()
                                    && detail.completed_actual_cost.is_none()
                            })
                        }),
                    "Zero-duration milestones cannot carry labour hours or labour costs.",
                )?;
            }
            ensure(
                settings
                    .planning
                    .facility_reservations
                    .iter()
                    .all(|(&resource, request)| {
                        self.pool
                            .get(&resource)
                            .is_some_and(|asset| asset.planning.capacity_class.reservable())
                            && request.units > 0
                            && request.units <= MAX_UNITS / FULL_UNITS
                            && !request.length.is_zero()
                            && request.length.minutes()
                                <= 366 * crate::planning::MINUTES_PER_CALENDAR_DAY
                    }),
                "Reserve a positive whole number of facility units for up to 366 days.",
            )?;
            ensure(
                settings.assignments.keys().all(|id| {
                    self.pool
                        .get(id)
                        .is_none_or(|asset| !asset.planning.capacity_class.reservable())
                }),
                "Use a facility reservation instead of a labour assignment for equipment and external services.",
            )?;
            if let Some(demand) = &settings.planning.capability {
                ensure(
                    !demand.capability.trim().is_empty()
                        && demand.override_assignment.as_ref().is_none_or(|exception| {
                            !exception.reason.trim().is_empty()
                                && self.pool.get(&exception.person).is_some_and(|person| {
                                    person.kind == ResourceKind::Work
                                        && person.planning.capacity_class
                                            == crate::facilities::CapacityClass::Person
                                        && !person.budget
                                })
                                && settings.assignments.contains_key(&exception.person)
                        }),
                    "Name the required capability and give a reason for an assigned person override.",
                )?;
            }
            ensure(
                settings.planning.assignments.iter().all(|(id, detail)| {
                    settings.assignments.get(id).is_some_and(|amount| {
                        amount.kind() == ResourceKind::Work
                            || (!detail.has_work_details()
                                && !detail.proposed
                                && detail
                                    .actual_costs
                                    .as_ref()
                                    .is_none_or(|costs| costs.overtime == 0)
                                && detail
                                    .completed_actual_cost
                                    .as_ref()
                                    .is_none_or(|cost| !cost.has_overtime_cost()))
                    })
                }),
                "Assignment details must reference an assigned resource. Work and overtime apply to work resources.",
            )?;
            count += settings.assignments.len();
            if count > 50_000 {
                return Err(PlanError::Invalid(
                    "A plan supports up to 50,000 assignments".into(),
                ));
            }
            for (&resource_id, &amount) in &settings.assignments {
                let resource = self.pool.get(&resource_id).ok_or_else(|| {
                    PlanError::Invalid(format!("Resource #{resource_id} does not exist"))
                })?;
                ensure(
                    !resource.budget,
                    "Budget resources can only be assigned to the project summary",
                )?;
                if !amount.valid_for(resource.kind) {
                    return Err(PlanError::Invalid(format!(
                        "Invalid {} assignment for {}",
                        resource.name, task.name
                    )));
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AssignmentTiming {
    pub task: TaskId,
    pub resource: ResourceId,
    pub start: SchedulePoint,
    pub finish: SchedulePoint,
    pub start_delay_minutes: u64,
    pub splits: Vec<crate::TaskSplit>,
    pub leveling_delay_minutes: i64,
    pub leveling_splits: Vec<crate::TaskSplit>,
    pub work: WorkDuration,
    pub cost: u128,
    pub units: Option<u64>,
    pub actual_work: WorkDuration,
    pub remaining_work: WorkDuration,
    pub overtime_work: WorkDuration,
    pub actual_overtime_work: WorkDuration,
    pub overtime_cost: u128,
    pub actual_overtime_cost: u128,
    pub remaining_overtime_cost: u128,
    pub actual_start: Option<SchedulePoint>,
    pub actual_stop: Option<SchedulePoint>,
    pub actual_finish: Option<SchedulePoint>,
    pub completed: bool,
    pub actual_cost: u128,
    pub undated_actual_cost: u64,
    pub daily: BTreeMap<NaiveDate, DailyUsage>,
    pub actual_hours: BTreeMap<NaiveDateTime, crate::ActualWork>,
    pub remaining_work_segments: Vec<(SchedulePoint, SchedulePoint, WorkDuration)>,
    pub(crate) cost_spans: Vec<crate::BaselineCostSpan>,
}

impl AssignmentTiming {
    pub fn planned_regular_between(
        &self,
        from: NaiveDateTime,
        through: NaiveDateTime,
    ) -> WorkDuration {
        let first = self
            .remaining_work_segments
            .partition_point(|(_, finish, _)| finish.datetime() <= from);
        let minutes = self.remaining_work_segments[first..]
            .iter()
            .take_while(|(start, _, _)| start.datetime() < through)
            .map(|(start, finish, work)| {
                let start = start.datetime();
                let finish = finish.datetime();
                let total = (finish - start).num_minutes().max(1) as u64;
                let at = |point: NaiveDateTime| {
                    crate::contour::apportioned(
                        work.minutes(),
                        (point.clamp(start, finish) - start).num_minutes() as u64,
                        total,
                    )
                };
                at(through).saturating_sub(at(from))
            })
            .sum();
        WorkDuration::from_minutes(minutes)
    }

    pub fn planned_regular_work(&self, date: NaiveDate, days: u64) -> WorkDuration {
        let first = self
            .remaining_work_segments
            .partition_point(|(start, _, _)| start.date < date);
        let end = date.checked_add_days(chrono::Days::new(days));
        let work = self.remaining_work_segments[first..]
            .iter()
            .take_while(|(start, _, _)| end.is_none_or(|end| start.date < end))
            .map(|(_, _, work)| work.minutes())
            .sum();
        WorkDuration::from_minutes(work)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Overallocation {
    pub start: SchedulePoint,
    pub finish: SchedulePoint,
    pub peak_units: u64,
    pub tasks: BTreeSet<TaskId>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ResourceSchedule {
    pub assignments: BTreeMap<ResourceId, Vec<AssignmentTiming>>,
    pub overallocations: BTreeMap<ResourceId, Vec<Overallocation>>,
    pub(crate) workload: BTreeMap<ResourceId, Vec<(SchedulePoint, u64)>>,
    pub(crate) allocation_events: BTreeMap<ResourceId, Vec<(SchedulePoint, TaskId, i64)>>,
    pub task_totals: BTreeMap<TaskId, (WorkDuration, u128)>,
    pub total_cost: u128,
    pub actual_cost: u128,
    pub task_progress: BTreeMap<TaskId, ProgressTotals>,
    /// Direct task expenses. ID zero is the project summary's own expense.
    pub fixed_costs: BTreeMap<TaskId, crate::FixedCostTiming>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DailyUsage {
    pub work: WorkDuration,
    pub actual: WorkDuration,
    pub overtime: WorkDuration,
    pub cost: u128,
    pub actual_cost: u128,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ProgressTotals {
    pub actual_work: WorkDuration,
    pub remaining_work: WorkDuration,
    pub actual_overtime_work: WorkDuration,
    pub overtime_work: WorkDuration,
    pub actual_stop: Option<SchedulePoint>,
    pub actual_cost: u128,
}

/// Borrowed assignment rows grouped by task, in resource order.
pub type AssignmentsByTask<'a> = BTreeMap<TaskId, Vec<&'a AssignmentTiming>>;

impl ResourceSchedule {
    pub fn assignments_by_task(&self) -> AssignmentsByTask<'_> {
        let mut by_task = AssignmentsByTask::new();
        for row in self.assignments.values().flatten() {
            by_task.entry(row.task).or_default().push(row);
        }
        by_task
    }

    pub fn daily_work(&self, assignment: &AssignmentTiming, date: NaiveDate) -> WorkDuration {
        assignment
            .daily
            .get(&date)
            .map_or(WorkDuration::ZERO, |day| day.work)
    }
}

impl Resource {
    pub fn capacity_on(&self, date: NaiveDate) -> u32 {
        if self.budget {
            return 0;
        }
        let index = self
            .planning
            .capacity
            .partition_point(|period| period.through < date);
        self.planning
            .capacity
            .get(index)
            .filter(|period| period.from <= date)
            .map_or(self.max_units, |period| period.units)
    }
    pub fn rates_on(&self, table: crate::RateTable, date: NaiveDate) -> crate::Rates {
        self.rates_at(table, date.and_time(NaiveTime::MIN))
    }

    pub fn base_rates(&self) -> crate::Rates {
        crate::Rates {
            standard: self.standard_rate,
            overtime: self.planning.overtime_rate,
            per_use: self.cost_per_use,
            standard_detail: self.planning.standard_rate_detail,
            overtime_detail: self.planning.overtime_rate_detail,
        }
    }

    pub fn rates_at(&self, table: crate::RateTable, at: NaiveDateTime) -> crate::Rates {
        let rate = |table| {
            self.planning
                .rates
                .get(&table)
                .and_then(|rows| rows.range(..=at).next_back().map(|(_, rate)| *rate))
        };
        rate(table)
            .or_else(|| rate(crate::RateTable::A))
            .unwrap_or_else(|| self.base_rates())
    }

    pub fn rate_changes(
        &self,
        table: crate::RateTable,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> impl Iterator<Item = NaiveDateTime> + '_ {
        use std::ops::Bound::Excluded;
        // A supplies the rate before the selected table has its first entry.
        let selected_starts = self
            .planning
            .rates
            .get(&table)
            .and_then(|rows| rows.keys().next())
            .copied();
        let base_until = if table == crate::RateTable::A {
            from
        } else {
            selected_starts.map_or(to, |first| first.min(to))
        };
        let keys = move |table, end| {
            self.planning
                .rates
                .get(&table)
                .into_iter()
                .filter(move |_| from < end)
                .flat_map(move |rows| {
                    rows.range((Excluded(from), Excluded(end)))
                        .map(|(&date, _)| date)
                })
        };
        keys(crate::RateTable::A, base_until).chain(keys(table, to))
    }
}
