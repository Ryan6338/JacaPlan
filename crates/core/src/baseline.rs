use crate::{
    AssignmentTiming, Baseline, BaselineAmount, BaselineAssignment, BaselineFixedCost,
    BaselinePeriod, BaselineTask, BaselineUsage, MAX_BASELINE_SLOT, Plan, PlanError, ResourceId,
    Schedule, TaskId, TaskSplit, Timing, WorkDuration, timetable::Timetable,
};
use chrono::{Days, NaiveDate, NaiveDateTime, NaiveTime};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct BaselineRollup {
    /// Refresh parents of all captured tasks and the project total.
    pub to_all_summaries: bool,
    /// Rebuild selected summaries using the saved values of their subtasks.
    pub from_subtasks: bool,
}

impl BaselineTask {
    fn capture(schedule: &Schedule, timing: &Timing) -> Self {
        let (work, cost) = schedule
            .resources
            .task_totals
            .get(&timing.task)
            .copied()
            .unwrap_or_default();
        Self {
            start: Some(timing.start.datetime()),
            finish: Some(timing.finish.datetime()),
            duration: timing.duration,
            duration_basis: timing.duration_basis,
            usage: BaselineUsage {
                work,
                cost,
                periods: Vec::new(),
            },
            splits: timing
                .split_gaps
                .iter()
                .map(|&(pause, resume)| TaskSplit {
                    pause: pause.datetime(),
                    resume: resume.datetime(),
                })
                .collect(),
            cost_curve: None,
        }
    }
}

impl Baseline {
    pub(crate) fn capture(
        plan: &Plan,
        schedule: &Schedule,
        saved_on: NaiveDate,
    ) -> Result<Self, PlanError> {
        let mut tasks = schedule
            .rows
            .iter()
            .filter(|timing| timing.scheduled)
            .map(|timing| (timing.task, BaselineTask::capture(schedule, timing)))
            .collect();
        let periods = capture_task_periods(plan, schedule, &mut tasks, true);
        let mut resources = BTreeMap::new();
        let mut assignments = BTreeMap::<_, BTreeMap<_, _>>::new();
        for (&id, rows) in &schedule.resources.assignments {
            let mut dates = BTreeMap::<NaiveDate, (u64, u128)>::new();
            let mut cost = 0;
            let mut work = 0;
            for row in rows {
                for (&date, value) in &row.daily {
                    let total = dates.entry(date).or_default();
                    total.0 += value.work.minutes();
                    total.1 += value.cost;
                }
                work += row.work.minutes();
                cost += row.cost;
                assignments
                    .entry(row.task)
                    .or_default()
                    .insert(id, capture_assignment(row));
            }
            if work != 0 || cost != 0 {
                resources.insert(
                    id,
                    BaselineUsage {
                        work: WorkDuration::from_minutes(work),
                        cost,
                        periods: daily_periods(dates.into_iter().map(|(date, (work, cost))| {
                            (date, WorkDuration::from_minutes(work), cost)
                        })),
                    },
                );
            }
        }
        let mut saved = Self {
            saved_on: Some(saved_on),
            finish: schedule.finish.map(|point| point.datetime()),
            currency: plan.resources.currency.clone(),
            usage: BaselineUsage {
                work: WorkDuration::from_minutes(
                    schedule
                        .resources
                        .assignments
                        .values()
                        .flatten()
                        .map(|row| row.work.minutes())
                        .sum(),
                ),
                cost: schedule.resources.total_cost,
                periods,
            },
            tasks,
            resources,
            assignments,
            procurement: (!plan.procurement.is_empty())
                .then(|| crate::procurement::Budget::capture(plan, &schedule.procurement))
                .transpose()?,
            report_budget: (!plan.report_budget.is_empty()).then(|| plan.report_budget.clone()),
            fixed_costs: schedule
                .resources
                .fixed_costs
                .iter()
                .map(|(&task, row)| (task, capture_fixed_cost(plan, task, row)))
                .collect(),
        };
        saved.include_purchases()?;
        Ok(saved)
    }

    /// Called on task-only totals at capture, selected-task rollup, or legacy file load.
    pub(crate) fn include_purchases(&mut self) -> Result<(), PlanError> {
        let Some(budget) = &self.procurement else {
            return Ok(());
        };
        let mut project = Totals {
            cost: self.usage.cost,
            work: self.usage.work.minutes(),
            periods: std::mem::take(&mut self.usage.periods),
            ..Default::default()
        };
        project.add(Totals {
            cost: budget.total.cents,
            periods: budget.periods(),
            ..Default::default()
        })?;
        self.usage = project.usage()?;
        // A procurement-only project has no task finish. Match the scheduler's
        // risk forecast by using the last saved delivery in that case.
        if self.finish.is_none() {
            self.finish = budget.purchases.values().map(|row| row.finish).max();
        }
        Ok(())
    }

    /// Project usage is inclusive. Derive narrower report scopes from its
    /// saved breakdown, never from today's prices or task links.
    pub fn project_cost_usage(
        &self,
        scope: crate::report::ReportCostScope,
    ) -> Option<BaselineUsage> {
        use crate::report::ReportCostScope::*;
        match scope {
            Combined => Some(self.usage.clone()),
            Procurement => {
                let Some(budget) = &self.procurement else {
                    // Purchases added after the baseline have a zero budget.
                    return Some(BaselineUsage::default());
                };
                Some(BaselineUsage {
                    cost: budget.total.cents,
                    periods: budget.periods(),
                    ..Default::default()
                })
            }
            ExcludingProcurement => {
                let mut usage = self.usage.clone();
                if let Some(budget) = &self.procurement {
                    usage.cost = usage.cost.checked_sub(budget.total.cents)?;
                    let mut purchases = budget.periods().into_iter().peekable();
                    for period in &mut usage.periods {
                        if let BaselineAmount::Cost(cost) = &mut period.amount
                            && let Some(purchase) = purchases.peek()
                            && (period.start, period.finish, period.unit)
                                == (purchase.start, purchase.finish, purchase.unit)
                            && let BaselineAmount::Cost(amount) = purchase.amount
                        {
                            *cost = cost.checked_sub(amount)?;
                            purchases.next();
                        }
                    }
                    if purchases.next().is_some() {
                        return None;
                    }
                    usage
                        .periods
                        .retain(|p| p.amount != BaselineAmount::Cost(0));
                }
                Some(usage)
            }
        }
    }

    pub fn assignment(&self, task: TaskId, resource: ResourceId) -> Option<&BaselineAssignment> {
        self.assignments.get(&task)?.get(&resource)
    }

    fn has_data(&self) -> bool {
        !self.tasks.is_empty()
            || !self.assignments.is_empty()
            || !self.resources.is_empty()
            || !self.fixed_costs.is_empty()
            || self
                .procurement
                .as_ref()
                .is_some_and(|budget| !budget.lines.is_empty())
            || self.report_budget.is_some()
    }
}

fn capture_task_periods(
    plan: &Plan,
    schedule: &Schedule,
    tasks: &mut BTreeMap<TaskId, BaselineTask>,
    include_project: bool,
) -> Vec<BaselinePeriod> {
    let parents = parents(plan);
    let project = TaskId(0);
    let targets: BTreeMap<_, _> = plan
        .tasks
        .iter()
        .enumerate()
        .filter_map(|(index, task)| {
            let branches = std::iter::successors(Some(index), |&index| parents.get(index).copied())
                .map(|index| plan.tasks.get(index).map_or(project, |task| task.id))
                .filter(|id| tasks.contains_key(id) || (*id == project && include_project))
                .collect::<Vec<_>>();
            (!branches.is_empty()).then_some((task.id, branches))
        })
        .collect();
    let mut buckets = BTreeMap::<TaskId, BTreeMap<NaiveDate, (u64, u128)>>::new();
    let mut assignments = BTreeMap::<TaskId, Vec<&AssignmentTiming>>::new();
    for assignment in schedule.resources.assignments.values().flatten() {
        if tasks
            .get(&assignment.task)
            .is_some_and(|task| task.usage.cost > 0)
        {
            assignments
                .entry(assignment.task)
                .or_default()
                .push(assignment);
        }
        for &task in targets.get(&assignment.task).into_iter().flatten() {
            let days = buckets.entry(task).or_default();
            for (&date, value) in &assignment.daily {
                let total = days.entry(date).or_default();
                total.0 += value.work.minutes();
                total.1 += value.cost;
            }
        }
    }
    for (&task, row) in &schedule.resources.fixed_costs {
        let branches = targets.get(&task).map(Vec::as_slice).unwrap_or_default();
        let branches = if task == project && include_project {
            std::slice::from_ref(&project)
        } else {
            branches
        };
        for &parent in branches {
            let days = buckets.entry(parent).or_default();
            for (&date, value) in &row.daily {
                days.entry(date).or_default().1 += value.cost;
            }
        }
    }
    for (index, timing) in schedule.rows.iter().enumerate() {
        if !plan.is_summary(index)
            && let Some(task) = tasks.get_mut(&timing.task)
        {
            let rows = assignments
                .get(&timing.task)
                .map(Vec::as_slice)
                .unwrap_or_default();
            task.cost_curve = crate::earned_curve::capture(plan, timing, rows);
        }
    }
    let mut project_periods = Vec::new();
    for (id, days) in buckets {
        let periods = daily_periods(
            days.into_iter()
                .map(|(date, (work, cost))| (date, WorkDuration::from_minutes(work), cost)),
        );
        if id == project {
            project_periods = periods;
        } else if let Some(task) = tasks.get_mut(&id) {
            task.usage.periods = periods;
        }
    }
    project_periods
}

fn capture_fixed_cost(
    plan: &Plan,
    task: TaskId,
    row: &crate::FixedCostTiming,
) -> BaselineFixedCost {
    BaselineFixedCost {
        cents: row.total,
        accrual: Some(plan.fixed_cost(task).accrual),
        periods: daily_periods(
            row.daily
                .iter()
                .map(|(&date, value)| (date, WorkDuration::ZERO, value.cost)),
        ),
    }
}

fn capture_assignment(row: &AssignmentTiming) -> BaselineAssignment {
    BaselineAssignment {
        start: Some(row.start.datetime()),
        finish: Some(row.finish.datetime()),
        usage: BaselineUsage {
            work: row.work,
            cost: row.cost,
            periods: daily_periods(
                row.daily
                    .iter()
                    .map(|(&date, value)| (date, value.work, value.cost)),
            ),
        },
    }
}

impl crate::procurement::Budget {
    fn periods(&self) -> Vec<BaselinePeriod> {
        daily_periods(
            self.daily
                .iter()
                .map(|(&day, price)| (day, WorkDuration::ZERO, price.cents)),
        )
    }
}

fn daily_periods(
    days: impl IntoIterator<Item = (NaiveDate, WorkDuration, u128)>,
) -> Vec<BaselinePeriod> {
    days.into_iter()
        .flat_map(|(date, work, cost)| {
            let start = date.and_time(NaiveTime::MIN);
            let finish = date
                .succ_opt()
                .filter(|&day| crate::planning::valid_date(day))
                .map_or_else(
                    || date.and_hms_opt(23, 59, 0).unwrap(),
                    |day| day.and_time(NaiveTime::MIN),
                );
            [
                (!work.is_zero()).then_some(BaselineAmount::Work(work)),
                (cost != 0).then_some(BaselineAmount::Cost(cost)),
            ]
            .into_iter()
            .flatten()
            .map(move |amount| BaselinePeriod {
                start,
                finish,
                unit: Some(2),
                amount,
            })
        })
        .collect()
}

impl BaselineUsage {
    pub(crate) fn period_sums(&self) -> (Option<u64>, Option<u128>) {
        let mut work = Some(0u64);
        let mut cost = Some(0u128);
        for period in &self.periods {
            match period.amount {
                BaselineAmount::Work(value) => {
                    work = work.and_then(|sum| sum.checked_add(value.minutes()))
                }
                BaselineAmount::Cost(value) => cost = cost.and_then(|sum| sum.checked_add(value)),
            }
        }
        (work, cost)
    }

    /// Totals for complete buckets within the displayed dates. A measure with a wider or
    /// straddling source period is unavailable at this resolution.
    pub fn totals_for(&self, date: NaiveDate, days: u64) -> (Option<WorkDuration>, Option<u128>) {
        let Some(through) = date.checked_add_days(Days::new(days)) else {
            return (None, None);
        };
        let from = date.and_time(NaiveTime::MIN);
        let end = through.and_time(NaiveTime::MIN);
        let mut work = (self.work.is_zero()
            || self
                .periods
                .iter()
                .any(|period| matches!(period.amount, BaselineAmount::Work(_))))
        .then_some(0u64);
        let mut cost = (self.cost == 0
            || self
                .periods
                .iter()
                .any(|period| matches!(period.amount, BaselineAmount::Cost(_))))
        .then_some(0u128);
        for period in self
            .periods
            .iter()
            .filter(|period| period.start < end && period.finish > from)
        {
            let single_unit = match period.unit.unwrap_or(2) {
                0 => 1,
                1 => 60,
                2 => 1440,
                3 => 7 * 1440,
                5 => 31 * 1440,
                8 => 366 * 1440,
                _ => 0,
            };
            let complete = period.start >= from
                && period.finish <= end
                && (period.finish - period.start).num_minutes() <= single_unit;
            match period.amount {
                BaselineAmount::Work(value) => {
                    work = work
                        .filter(|_| complete)
                        .and_then(|sum| sum.checked_add(value.minutes()));
                }
                BaselineAmount::Cost(value) => {
                    cost = cost
                        .filter(|_| complete)
                        .and_then(|sum| sum.checked_add(value));
                }
            }
        }
        (work.map(WorkDuration::from_minutes), cost)
    }
}

pub(crate) fn validate_usage(plan: &Plan) -> Result<(), PlanError> {
    let valid_periods = |periods: &[BaselinePeriod]| {
        periods.iter().all(|period| {
            period.start < period.finish
                && crate::rules::valid_minute(period.start)
                && crate::rules::valid_minute(period.finish)
                && period
                    .unit
                    .is_none_or(|unit| matches!(unit, 0 | 1 | 2 | 3 | 5 | 8))
        })
    };
    let valid_resource = |id: ResourceId| (1..plan.resources.next_id).contains(&id.0);
    for (_, saved) in plan.baselines() {
        if saved
            .procurement
            .as_ref()
            .is_some_and(|budget| !budget.valid(&plan.procurement, saved.usage.cost))
        {
            return Err(PlanError::Invalid("Invalid procurement baseline".into()));
        }
        if saved.report_budget.as_ref().is_some_and(|budget| {
            !budget.valid() || budget.assignments.keys().any(|&id| !valid_resource(id))
        }) {
            return Err(PlanError::Invalid(
                "Invalid baseline budget allocation".into(),
            ));
        }
        if !valid_periods(&saved.usage.periods) {
            return Err(PlanError::Invalid(
                "Invalid project baseline periods".into(),
            ));
        }
        for (&id, row) in &saved.tasks {
            if !valid_periods(&row.usage.periods)
                || !crate::earned_curve::valid_curve(
                    row,
                    plan.resources.next_id,
                    saved
                        .fixed_costs
                        .get(&id)
                        .map_or(0, |fixed| u128::from(fixed.cents)),
                )
            {
                return Err(PlanError::Invalid(format!(
                    "Invalid baseline periods for task #{id}"
                )));
            }
        }
        for (&task, fixed) in &saved.fixed_costs {
            let usage = if task == TaskId(0) {
                Some(&saved.usage)
            } else {
                saved.tasks.get(&task).map(|row| &row.usage)
            };
            let cost = u128::from(fixed.cents);
            let period_cost =
                fixed
                    .periods
                    .iter()
                    .try_fold(0u128, |sum, period| match period.amount {
                        BaselineAmount::Cost(cost) => sum.checked_add(cost),
                        BaselineAmount::Work(_) => None,
                    });
            if fixed.cents == 0
                || fixed.cents > crate::MAX_MONEY
                || usage.is_none_or(|usage| usage.cost < cost)
                || !valid_periods(&fixed.periods)
                || (!fixed.periods.is_empty() && period_cost != Some(cost))
            {
                return Err(PlanError::Invalid(format!(
                    "Invalid saved fixed cost for task #{task}"
                )));
            }
        }
        for (&id, usage) in &saved.resources {
            if !valid_resource(id) || !valid_periods(&usage.periods) {
                return Err(PlanError::Invalid(format!(
                    "Invalid baseline usage for resource #{id}"
                )));
            }
        }
        for (&task, rows) in &saved.assignments {
            for (&resource, row) in rows {
                if !(1..plan.next_id).contains(&task.0)
                    || !valid_resource(resource)
                    || !valid_periods(&row.usage.periods)
                    || [row.start, row.finish]
                        .into_iter()
                        .flatten()
                        .any(|at| !crate::rules::valid_minute(at))
                {
                    return Err(PlanError::Invalid(format!(
                        "Invalid baseline usage for task #{task}, resource #{resource}"
                    )));
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn capture_selected(
    plan: &mut Plan,
    schedule: &Schedule,
    slot: u8,
    saved_on: NaiveDate,
    tasks: &BTreeSet<TaskId>,
    rollup: BaselineRollup,
) -> Result<(), PlanError> {
    validate_slot(slot)?;
    if !crate::planning::valid_date(saved_on) {
        return Err(PlanError::DateRange);
    }
    let selected = selected_indices(plan, tasks)?;
    let existing = plan.baseline_at(slot);
    let first_capture = existing.is_none();
    let mut saved = existing.cloned().unwrap_or_else(|| Baseline {
        saved_on: None,
        finish: None,
        currency: plan.resources.currency.clone(),
        usage: BaselineUsage::default(),
        tasks: BTreeMap::new(),
        resources: BTreeMap::new(),
        assignments: BTreeMap::new(),
        fixed_costs: BTreeMap::new(),
        procurement: None,
        report_budget: None,
    });
    let mut captured = BTreeSet::new();
    let mut summaries = BTreeSet::new();
    let mut direct_summaries = BTreeSet::new();
    let mut tasks_to_save = BTreeMap::new();
    for index in selected {
        let row = &schedule.rows[index];
        if rollup.from_subtasks && plan.is_summary(index) {
            summaries.insert(index);
            if row.scheduled {
                direct_summaries.insert(index);
            }
        } else if row.scheduled {
            if saved.currency != plan.resources.currency {
                return Err(PlanError::Invalid("Choose a baseline with the current project currency before updating selected tasks".into()));
            }
            tasks_to_save.insert(row.task, BaselineTask::capture(schedule, row));
            captured.insert(index);
        }
    }
    if captured.is_empty() && summaries.is_empty() {
        return Err(PlanError::Invalid(
            "The selected tasks have no scheduled data to save".into(),
        ));
    }
    capture_task_periods(plan, schedule, &mut tasks_to_save, false);
    saved.tasks.extend(tasks_to_save);
    let refreshed: BTreeSet<_> = captured.iter().map(|&index| plan.tasks[index].id).collect();
    for &task in &refreshed {
        if let Some(row) = schedule.resources.fixed_costs.get(&task) {
            saved
                .fixed_costs
                .insert(task, capture_fixed_cost(plan, task, row));
        } else {
            saved.fixed_costs.remove(&task);
        }
    }
    for index in direct_summaries {
        let timing = &schedule.rows[index];
        if let Some(row) = schedule.resources.fixed_costs.get(&timing.task) {
            if saved.currency != plan.resources.currency {
                return Err(PlanError::Invalid("Choose a baseline with the current project currency before updating selected tasks".into()));
            }
            saved
                .fixed_costs
                .insert(timing.task, capture_fixed_cost(plan, timing.task, row));
            saved
                .tasks
                .entry(timing.task)
                .or_insert_with(|| BaselineTask::capture(schedule, timing));
        } else {
            saved.fixed_costs.remove(&timing.task);
        }
    }
    saved
        .assignments
        .retain(|task, _| !refreshed.contains(task));
    for row in schedule
        .resources
        .assignments
        .values()
        .flatten()
        .filter(|row| refreshed.contains(&row.task))
    {
        saved
            .assignments
            .entry(row.task)
            .or_default()
            .insert(row.resource, capture_assignment(row));
    }

    if !summaries.is_empty() || first_capture || rollup.to_all_summaries {
        let parents = parents(plan);
        if rollup.to_all_summaries {
            let selection: Vec<_> = captured.iter().chain(&summaries).copied().collect();
            include_ancestors(&parents, selection, &mut summaries);
        }
        let project = roll_up(plan, &mut saved, &parents, &captured, &summaries)?;
        if first_capture || rollup.to_all_summaries {
            saved.finish = project.finish;
            saved.usage = project.usage()?;
            saved.include_purchases()?;
        }
    }
    saved.saved_on = Some(saved_on);
    let has_data = saved.has_data();
    if first_capture && !has_data {
        return Err(PlanError::Invalid(
            "The selected summaries have no saved subtasks to roll up".into(),
        ));
    }
    plan.set_baseline_at(slot, has_data.then_some(saved))
}

pub(crate) fn clear_selected(
    plan: &mut Plan,
    slot: u8,
    tasks: &BTreeSet<TaskId>,
) -> Result<(), PlanError> {
    validate_slot(slot)?;
    selected_indices(plan, tasks)?;
    let Some(mut saved) = plan.baseline_at(slot).cloned() else {
        return Ok(());
    };
    let mut changed = false;
    for task in tasks {
        changed |= saved.tasks.remove(task).is_some();
        changed |= saved.assignments.remove(task).is_some();
        changed |= saved.fixed_costs.remove(task).is_some();
    }
    if !changed {
        return Ok(());
    }
    plan.set_baseline_at(slot, saved.has_data().then_some(saved))
}

fn validate_slot(slot: u8) -> Result<(), PlanError> {
    if slot > MAX_BASELINE_SLOT {
        return Err(PlanError::Invalid(format!(
            "Choose a baseline slot from 0 to {MAX_BASELINE_SLOT}"
        )));
    }
    Ok(())
}

pub(crate) fn selected_indices(
    plan: &Plan,
    tasks: &BTreeSet<TaskId>,
) -> Result<Vec<usize>, PlanError> {
    if tasks.is_empty() {
        return Err(PlanError::Invalid("Select at least one task".into()));
    }
    let selected: Vec<_> = plan
        .tasks
        .iter()
        .enumerate()
        .filter_map(|(index, task)| tasks.contains(&task.id).then_some(index))
        .collect();
    if selected.len() != tasks.len() {
        let missing = tasks
            .iter()
            .find(|&&task| plan.index(task).is_none())
            .unwrap();
        return Err(PlanError::MissingTask(*missing));
    }
    Ok(selected)
}

pub(crate) fn parents(plan: &Plan) -> Vec<usize> {
    let root = plan.tasks.len();
    plan.outline_parents()
        .map(|parent| parent.unwrap_or(root))
        .collect()
}

pub(crate) fn include_ancestors(
    parents: &[usize],
    selection: impl IntoIterator<Item = usize>,
    summaries: &mut BTreeSet<usize>,
) {
    for index in selection {
        let mut parent = parents[index];
        while parent < parents.len() && summaries.insert(parent) {
            parent = parents[parent];
        }
    }
}

#[derive(Default)]
struct Totals {
    start: Option<NaiveDateTime>,
    finish: Option<NaiveDateTime>,
    work: u64,
    cost: u128,
    periods: Vec<BaselinePeriod>,
    incomplete_work: bool,
    incomplete_cost: bool,
}

impl Totals {
    fn from_fixed_cost(fixed: &BaselineFixedCost) -> Self {
        Self {
            cost: u128::from(fixed.cents),
            periods: fixed.periods.clone(),
            incomplete_cost: fixed.periods.is_empty() && fixed.cents != 0,
            ..Default::default()
        }
    }

    fn from_task(task: &BaselineTask) -> Self {
        let usage = &task.usage;
        let (work, cost) = usage.period_sums();
        Self {
            start: task.start,
            finish: task.finish,
            work: usage.work.minutes(),
            cost: usage.cost,
            periods: usage.periods.clone(),
            incomplete_work: work != Some(usage.work.minutes()),
            incomplete_cost: cost != Some(usage.cost),
        }
    }

    fn add(&mut self, mut other: Self) -> Result<(), PlanError> {
        self.start = self
            .start
            .zip(other.start)
            .map(|(left, right)| left.min(right))
            .or(self.start)
            .or(other.start);
        self.finish = self.finish.max(other.finish);
        self.work = self
            .work
            .checked_add(other.work)
            .ok_or_else(|| PlanError::Invalid("Baseline summary work is out of range".into()))?;
        self.cost = self
            .cost
            .checked_add(other.cost)
            .ok_or_else(|| PlanError::Invalid("Baseline summary cost is out of range".into()))?;
        self.incomplete_work |= other.incomplete_work;
        self.incomplete_cost |= other.incomplete_cost;
        self.periods.append(&mut other.periods);
        Ok(())
    }

    fn usage(&self) -> Result<BaselineUsage, PlanError> {
        let mut amounts = BTreeMap::<_, u128>::new();
        for period in &self.periods {
            let (work, amount) = match period.amount {
                BaselineAmount::Work(value) if !self.incomplete_work => {
                    (true, u128::from(value.minutes()))
                }
                BaselineAmount::Cost(value) if !self.incomplete_cost => (false, value),
                _ => continue,
            };
            let sum = amounts
                .entry((period.start, period.finish, period.unit, !work))
                .or_default();
            *sum = sum.checked_add(amount).ok_or_else(|| {
                PlanError::Invalid("Baseline period total is out of range".into())
            })?;
        }
        Ok(BaselineUsage {
            work: WorkDuration::from_minutes(self.work),
            cost: self.cost,
            periods: amounts
                .into_iter()
                .map(|((start, finish, unit, cost), amount)| BaselinePeriod {
                    start,
                    finish,
                    unit,
                    amount: if cost {
                        BaselineAmount::Cost(amount)
                    } else {
                        BaselineAmount::Work(WorkDuration::from_minutes(amount as u64))
                    },
                })
                .collect(),
        })
    }

    fn summary(&self, calendar: &Timetable<'_>, task: TaskId) -> Result<BaselineTask, PlanError> {
        let duration = if let Some((start, finish)) = self
            .start
            .zip(self.finish)
            .filter(|(start, finish)| start <= finish)
        {
            if !crate::rules::valid_minute(start) || !crate::rules::valid_minute(finish) {
                return Err(PlanError::DateRange);
            }
            calendar.work_between(
                calendar.minute(start),
                calendar.minute(finish),
                calendar.plan.resources.tasks.get(&task),
            )?
        } else {
            0
        };
        Ok(BaselineTask {
            start: self.start,
            finish: self.finish,
            duration: WorkDuration::from_minutes(duration),
            duration_basis: crate::DurationBasis::Working,
            usage: self.usage()?,
            splits: Vec::new(),
            cost_curve: None,
        })
    }
}

fn roll_up(
    plan: &Plan,
    saved: &mut Baseline,
    parents: &[usize],
    captured: &BTreeSet<usize>,
    summaries: &BTreeSet<usize>,
) -> Result<Totals, PlanError> {
    let date = saved
        .tasks
        .values()
        .filter_map(|row| row.start)
        .filter(|&at| crate::rules::valid_minute(at))
        .map(|at| at.date())
        .min()
        .unwrap_or(plan.start);
    let calendar = Timetable::including(plan, date);
    let root = plan.tasks.len();
    let mut descendants: Vec<Option<Totals>> = (0..=root).map(|_| None).collect();
    for index in (0..root).rev() {
        let task = plan.tasks[index].id;
        let mut children = descendants[index].take();
        let rolling = summaries.contains(&index);
        if let Some(fixed) = saved.fixed_costs.get(&task) {
            if let Some(child_totals) = &mut children {
                child_totals.add(Totals::from_fixed_cost(fixed))?;
            } else if rolling {
                let mut total = Totals::from_fixed_cost(fixed);
                if let Some(row) = saved.tasks.get(&task) {
                    total.start = row.start;
                    total.finish = row.finish;
                }
                children = Some(total);
            }
        }
        if rolling {
            if let Some(totals) = &children {
                saved.tasks.insert(task, totals.summary(&calendar, task)?);
            } else {
                saved.tasks.remove(&task);
            }
        }
        let row = || saved.tasks.get(&task).map(Totals::from_task);
        // A summary captured directly can stand for its branch. Otherwise use saved descendants
        // in the current outline, falling back to a summary-only record when necessary.
        let contribution = if captured.contains(&index) && !rolling {
            row().or(children)
        } else {
            children.or_else(row)
        };
        if let Some(totals) = contribution {
            descendants[parents[index]]
                .get_or_insert_with(Totals::default)
                .add(totals)?;
        }
    }
    let mut total = descendants[root].take().unwrap_or_default();
    if let Some(fixed) = saved.fixed_costs.get(&TaskId(0)) {
        total.add(Totals::from_fixed_cost(fixed))?;
    }
    Ok(total)
}
