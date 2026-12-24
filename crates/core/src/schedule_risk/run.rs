use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDateTime, Utc};

use super::{
    Bin, Criticality, Distribution, Driver, Forecast, MAX_ITERATIONS, MAX_MINUTES, Options,
    Percentiles, Simulation, bounds, fingerprint, invalid, task_profile_eligible, validate,
};
use crate::{Plan, PlanError, Schedule, TaskId, WorkDuration, procurement::ItemId};

// A BOM without scheduled tasks still has a meaningful last delivery.
fn finish_date(schedule: &Schedule) -> Option<NaiveDateTime> {
    schedule.finish.map(|at| at.datetime()).or_else(|| {
        schedule
            .procurement
            .available
            .values()
            .map(|at| at.datetime())
            .max()
    })
}

/// Use the production scheduler on a copy. The callback receives completed iterations
/// and returns false to cancel before the next sample.
pub fn simulate(
    plan: &Plan,
    options: Options,
    mut progress: impl FnMut(u32) -> bool,
) -> Result<Simulation, PlanError> {
    if !(1..=MAX_ITERATIONS).contains(&options.iterations) {
        return Err(invalid("Choose a simulation count from 1 to 20,000."));
    }
    validate(plan)?;
    let deterministic = Schedule::calculate(plan)?;
    let finish = finish_date(&deterministic)
        .ok_or_else(|| invalid("Schedule a task or a purchase first."))?;
    let fingerprint = fingerprint(plan)?;
    let mut samples = Samples::new(plan, &deterministic, finish, options.iterations);
    let tasks = prepare(plan, &deterministic, &mut samples);
    let purchases = prepare_purchases(plan, &deterministic, &mut samples, options.iterations)?;
    let prices = PriceModel::prepare(plan, deterministic.procurement.total_price.cents)?;
    // Changing price assumptions must not disturb the seeded schedule draws.
    let mut price_rng = Rng(options.seed ^ 0x00c0_57ed_5eed_1001);
    let mut rng = Rng(options.seed);
    let mut lead_rng = Rng(options.seed ^ 0xb06d_d06b_2ad1_b3f1);
    let mut copy = plan.clone();
    copy.schedule_risk = Default::default();
    let mut minutes = vec![0; tasks.len()];
    for iteration in 0..options.iterations {
        if !progress(iteration) {
            return Err(invalid("Schedule risk simulation canceled."));
        }
        for (minutes, task) in minutes.iter_mut().zip(&tasks) {
            *minutes = task.range.draw(&mut rng);
        }
        if minutes.iter().any(|&duration| duration > MAX_MINUTES) {
            samples.failed += 1;
            continue;
        }
        for (task, &duration) in tasks.iter().zip(&minutes) {
            task.apply(&mut copy, duration);
        }
        for (index, range) in &purchases {
            copy.procurement
                .sample_lead(*index, range.draw(&mut lead_rng));
        }
        let recalculated;
        let schedule = if tasks.is_empty() && purchases.is_empty() {
            Some(&deterministic)
        } else {
            recalculated = Schedule::calculate(&copy).ok();
            recalculated.as_ref()
        };
        if let Some((schedule, finish)) =
            schedule.and_then(|schedule| finish_date(schedule).map(|finish| (schedule, finish)))
        {
            if !prices.lines.is_empty() {
                samples.price_totals.push(prices.draw(&mut price_rng)?);
            }
            samples.record(schedule, finish, &tasks, &minutes);
        } else {
            samples.failed += 1;
        }
    }
    if !progress(options.iterations) {
        return Err(invalid("Schedule risk simulation canceled."));
    }
    samples.finish(fingerprint, options)
}

struct Range {
    optimistic: u64,
    likely: u64,
    pessimistic: u64,
    distribution: Distribution,
}

impl Range {
    fn draw(&self, rng: &mut Rng) -> u64 {
        let span = (self.pessimistic - self.optimistic) as f64;
        if span == 0.0 {
            return self.likely;
        }
        let peak = (self.likely - self.optimistic) as f64 / span;
        let value = match self.distribution {
            Distribution::Triangular => {
                let draw = rng.unit();
                if draw < peak {
                    (draw * peak).sqrt()
                } else {
                    1.0 - ((1.0 - draw) * (1.0 - peak)).sqrt()
                }
            }
            Distribution::Pert => {
                let left = rng.gamma(1.0 + 4.0 * peak);
                let right = rng.gamma(1.0 + 4.0 * (1.0 - peak));
                left / (left + right)
            }
        };
        self.optimistic + (value * span).round() as u64
    }
}

struct Rng(u64);

impl Rng {
    fn unit(&mut self) -> f64 {
        // SplitMix64 constants and a midpoint in each of the top 52-bit intervals.
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut bits = self.0;
        bits = (bits ^ (bits >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        bits = (bits ^ (bits >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((bits ^ (bits >> 31)) >> 12) as f64 * (1.0 / (1u64 << 52) as f64)
            + (1.0 / (1u64 << 53) as f64)
    }

    fn gamma(&mut self, shape: f64) -> f64 {
        if shape == 1.0 {
            return -self.unit().ln();
        }
        // Marsaglia and Tsang's gamma sampler for shape greater than one.
        let center = shape - 1.0 / 3.0;
        let scale = 1.0 / (9.0 * center).sqrt();
        loop {
            let normal =
                (-2.0 * self.unit().ln()).sqrt() * (std::f64::consts::TAU * self.unit()).cos();
            let root = 1.0 + scale * normal;
            if root <= 0.0 {
                continue;
            }
            let volume = root * root * root;
            let draw = self.unit();
            if draw.ln() < 0.5 * normal * normal + center * (1.0 - volume + volume.ln()) {
                return center * volume;
            }
        }
    }
}

struct TaskModel {
    task: TaskId,
    index: usize,
    duration: WorkDuration,
    remaining: Option<WorkDuration>,
    likely: u64,
    has_progress: bool,
    range: Range,
}

impl TaskModel {
    fn apply(&self, plan: &mut Plan, minutes: u64) {
        let task = &mut plan.tasks[self.index];
        if minutes == self.likely {
            task.duration = self.duration;
            if self.has_progress {
                plan.resources
                    .tasks
                    .entry(self.task)
                    .or_default()
                    .planning
                    .remaining_duration = self.remaining;
            }
        } else if self.has_progress {
            let completed = self.duration.minutes().saturating_sub(self.likely);
            task.duration = WorkDuration::from_minutes(completed.saturating_add(minutes));
            plan.resources
                .tasks
                .entry(self.task)
                .or_default()
                .planning
                .remaining_duration = Some(WorkDuration::from_minutes(minutes));
        } else {
            task.duration = WorkDuration::from_minutes(minutes);
        }
    }
}

fn prepare(plan: &Plan, schedule: &Schedule, samples: &mut Samples) -> Vec<TaskModel> {
    let configured = &plan.schedule_risk;
    let mut tasks = Vec::new();
    let indexes: BTreeMap<_, _> = plan
        .tasks
        .iter()
        .enumerate()
        .map(|(index, task)| (task.id, index))
        .collect();
    for (&task, &profile) in &configured.profiles {
        let Some(&index) = indexes.get(&task) else {
            continue;
        };
        let row = &schedule.rows[index];
        let likely = row.remaining_duration.minutes();
        if !plan.is_summary(index)
            && task_profile_eligible(row)
            && let Ok((optimistic, pessimistic)) = bounds(profile, &configured.ranges, likely)
        {
            let remaining = plan
                .resources
                .tasks
                .get(&task)
                .and_then(|settings| settings.planning.remaining_duration);
            tasks.push(TaskModel {
                task,
                index,
                duration: plan.tasks[index].duration,
                remaining,
                likely,
                has_progress: remaining.is_some()
                    || row.actual_start.is_some()
                    || row.percent_complete > 0,
                range: Range {
                    optimistic,
                    likely,
                    pessimistic,
                    distribution: profile.distribution,
                },
            });
        } else {
            samples.skipped_profiles.push(task);
        }
    }
    tasks
}

fn prepare_purchases(
    plan: &Plan,
    schedule: &Schedule,
    samples: &mut Samples,
    count: u32,
) -> Result<Vec<(usize, Range)>, PlanError> {
    let profiles = &plan.schedule_risk.purchases;
    let mut purchases = Vec::new();
    if profiles.is_empty() {
        return Ok(purchases);
    }
    let mut branch = Vec::new();
    for (index, item) in plan.procurement.items().iter().enumerate() {
        branch.truncate(item.depth);
        branch.push(item.id);
        let Some(&profile) = profiles.get(&item.id) else {
            continue;
        };
        let likely = item.details.lead_time.length.minutes();
        if !plan.procurement.is_summary(index)
            && item.details.received_date.is_none()
            && let Ok((optimistic, pessimistic)) =
                bounds(profile, &plan.schedule_risk.ranges, likely)
        {
            purchases.push((
                index,
                Range {
                    optimistic,
                    likely,
                    pessimistic,
                    distribution: profile.distribution,
                },
            ));
            // Record the actual maximum component arrival in every sample.
            // Taking the maximum of separate percentiles is not equivalent.
            for &id in &branch {
                if !samples.purchases.contains_key(&id)
                    && (samples.purchases.len() + 1) * count as usize > 10_000_000
                {
                    return Err(invalid(
                        "Reduce iterations or lead time profiles to fit the simulation in memory.",
                    ));
                }
                samples.purchases.entry(id).or_insert_with(|| {
                    Dates::new(
                        schedule.procurement.available[&id].datetime(),
                        None,
                        None,
                        count,
                    )
                });
            }
        } else {
            samples.skipped_purchases.push(item.id);
        }
    }
    Ok(purchases)
}

struct PriceModel {
    fixed: u128,
    lines: Vec<(u128, Range)>,
}

impl PriceModel {
    fn prepare(plan: &Plan, total: u128) -> Result<Self, PlanError> {
        let risk = &plan.schedule_risk;
        let mut model = Self {
            fixed: total,
            lines: Vec::new(),
        };
        if !risk.prices.is_empty() {
            plan.procurement.visit_project_costs(|item, price| {
                if let Some(&class) = risk.prices.get(&item.id)
                    && item.details.received_date.is_none()
                    && price.cents > 0
                {
                    let factors = risk.ranges.get(class);
                    let likely = item.details.price_cents;
                    let quantity = price.cents / u128::from(likely);
                    model.fixed -= price.cents;
                    model.lines.push((
                        quantity,
                        Range {
                            optimistic: likely * u64::from(factors.optimistic_percent) / 100,
                            likely,
                            pessimistic: (likely * u64::from(factors.pessimistic_percent))
                                .div_ceil(100),
                            distribution: Distribution::Triangular,
                        },
                    ));
                }
                Ok(())
            })?;
        }
        Ok(model)
    }

    fn draw(&self, rng: &mut Rng) -> Result<u128, PlanError> {
        self.lines
            .iter()
            .try_fold(self.fixed, |total, (quantity, range)| {
                quantity
                    .checked_mul(u128::from(range.draw(rng)))
                    .and_then(|cost| total.checked_add(cost))
                    .ok_or_else(|| {
                        invalid("The simulated procurement cost exceeds the supported range.")
                    })
            })
    }
}

fn finish_percentiles(sorted: &[NaiveDateTime]) -> Percentiles {
    let p = |percent: usize| sorted[(sorted.len() * percent).div_ceil(100) - 1];
    Percentiles {
        p50: p(50),
        p80: p(80),
        p90: p(90),
    }
}

/// A fixed finish needs only one date, even for a long simulation.
#[derive(Default)]
struct TaskFinishes {
    count: usize,
    dates: Vec<NaiveDateTime>,
}

impl TaskFinishes {
    fn record(&mut self, finish: NaiveDateTime) {
        if self.dates.len() != 1 || self.dates[0] != finish {
            if self.dates.len() == 1 {
                self.dates.resize(self.count, self.dates[0]);
            }
            self.dates.push(finish);
        }
        self.count += 1;
    }

    fn summarize(mut self) -> Option<Percentiles> {
        self.dates.first()?;
        self.dates.sort_unstable();
        Some(finish_percentiles(&self.dates))
    }
}

struct Samples {
    task_finishes: Vec<(TaskId, TaskFinishes)>,
    price_totals: Vec<u128>,
    purchases: BTreeMap<ItemId, Dates>,
    skipped_purchases: Vec<ItemId>,
    finish: Dates,
    milestones: BTreeMap<TaskId, Dates>,
    criticality: BTreeMap<TaskId, Criticality>,
    drivers: BTreeMap<TaskId, Correlation>,
    failed: u32,
    constraint_conflicts: u32,
    skipped_profiles: Vec<TaskId>,
}

impl Samples {
    fn new(plan: &Plan, schedule: &Schedule, finish: NaiveDateTime, count: u32) -> Self {
        let mut milestones = BTreeMap::new();
        let mut criticality = BTreeMap::new();
        for (index, row) in schedule.rows.iter().enumerate() {
            if !row.active || !row.scheduled || plan.is_summary(index) {
                continue;
            }
            criticality.insert(
                row.task,
                Criticality {
                    critical: 0,
                    scheduled: 0,
                },
            );
            if row.milestone {
                let baseline = plan
                    .baseline
                    .as_ref()
                    .and_then(|baseline| baseline.tasks.get(&row.task))
                    .and_then(|task| task.finish);
                milestones.insert(
                    row.task,
                    Dates::new(row.finish.datetime(), baseline, row.deadline, count),
                );
            }
        }
        Self {
            task_finishes: schedule
                .rows
                .iter()
                .map(|row| (row.task, TaskFinishes::default()))
                .collect(),
            finish: Dates::new(
                finish,
                plan.baseline.as_ref().and_then(|baseline| baseline.finish),
                plan.finish_anchor,
                count,
            ),
            milestones,
            criticality,
            drivers: BTreeMap::new(),
            failed: 0,
            constraint_conflicts: 0,
            skipped_profiles: Vec::new(),
            price_totals: Vec::new(),
            purchases: BTreeMap::new(),
            skipped_purchases: Vec::new(),
        }
    }

    fn record(
        &mut self,
        schedule: &Schedule,
        finish: NaiveDateTime,
        tasks: &[TaskModel],
        estimates: &[u64],
    ) {
        self.finish.actual.push(finish);
        for (id, dates) in &mut self.purchases {
            dates
                .actual
                .push(schedule.procurement.available[id].datetime());
        }
        if schedule
            .rows
            .iter()
            .any(|row| row.constraint_conflict || row.dependency_conflict)
        {
            self.constraint_conflicts += 1;
        }
        // Rescheduling preserves task order. Sample the summary finish in each
        // run, since taking the maximum of child percentiles gives a different result.
        for (row, (id, finishes)) in schedule.rows.iter().zip(&mut self.task_finishes) {
            debug_assert_eq!(row.task, *id);
            if !row.scheduled || !row.active {
                continue;
            }
            finishes.record(row.finish.datetime());
            if let Some(dates) = self.milestones.get_mut(&row.task) {
                dates.actual.push(row.finish.datetime());
            }
            if let Some(count) = self.criticality.get_mut(&row.task) {
                count.scheduled += 1;
                count.critical += u32::from(row.critical());
            }
        }
        let y = finish
            .signed_duration_since(self.finish.deterministic)
            .num_minutes() as f64;
        for (task, &estimate) in tasks.iter().zip(estimates) {
            self.drivers
                .entry(task.task)
                .or_default()
                .add(estimate as f64, y);
        }
    }

    fn finish(self, fingerprint: String, options: Options) -> Result<Simulation, PlanError> {
        let finish = self.finish.summarize().ok_or_else(|| {
            invalid("No sampled schedule could finish. Review task ranges and constraints.")
        })?;
        let milestones = self
            .milestones
            .into_iter()
            .filter_map(|(task, dates)| Some((task, dates.summarize()?)))
            .collect();
        let mut drivers: Vec<_> = self
            .drivers
            .into_iter()
            .filter_map(|(task, values)| {
                Some(Driver {
                    task,
                    correlation: values.coefficient()?,
                })
            })
            .collect();
        drivers.sort_by_key(|driver| {
            (
                std::cmp::Reverse(driver.correlation.unsigned_abs()),
                driver.task,
            )
        });
        let mut prices = self.price_totals;
        let procurement_cost = (!prices.is_empty()).then(|| {
            prices.sort_unstable();
            let percentile = |p: usize| prices[(prices.len() * p).div_ceil(100) - 1];
            super::CostPercentiles {
                p50: percentile(50),
                p80: percentile(80),
                p90: percentile(90),
            }
        });
        Ok(Simulation {
            procurement_cost,
            fingerprint,
            options,
            finish,
            milestones,
            task_finishes: self
                .task_finishes
                .into_iter()
                .filter_map(|(task, dates)| Some((task, dates.summarize()?)))
                .collect(),
            criticality: self.criticality,
            drivers,
            failed: self.failed,
            constraint_conflicts: self.constraint_conflicts,
            skipped_profiles: self.skipped_profiles,
            skipped_purchases: self.skipped_purchases,
            purchases: self
                .purchases
                .into_iter()
                .filter_map(|(id, dates)| Some((id, dates.summarize()?)))
                .collect(),
        })
    }
}

struct Dates {
    deterministic: NaiveDateTime,
    baseline: Option<NaiveDateTime>,
    deadline: Option<NaiveDateTime>,
    actual: Vec<NaiveDateTime>,
}

impl Dates {
    fn new(
        deterministic: NaiveDateTime,
        baseline: Option<NaiveDateTime>,
        deadline: Option<NaiveDateTime>,
        count: u32,
    ) -> Self {
        Self {
            deterministic,
            baseline,
            deadline,
            actual: Vec::with_capacity(count as usize),
        }
    }

    fn summarize(mut self) -> Option<Forecast> {
        self.actual.sort_unstable();
        let first = *self.actual.first()?;
        let last = *self.actual.last()?;
        let completed = self.actual.len() as u32;
        let percentiles = finish_percentiles(&self.actual);
        let on_time = self
            .deadline
            .map(|at| self.actual.partition_point(|finish| *finish <= at) as u32);
        let start = first.and_utc().timestamp().div_euclid(60);
        let end = last.and_utc().timestamp().div_euclid(60);
        let width = ((end - start + 24) / 24).max(1);
        let mut counts = BTreeMap::<i64, u32>::new();
        for date in self.actual {
            let bucket = (date.and_utc().timestamp().div_euclid(60) - start) / width;
            *counts.entry(bucket).or_default() += 1;
        }
        let mut cumulative = 0;
        let bins = counts
            .into_iter()
            .filter_map(|(bucket, count)| {
                let from = start + bucket * width;
                let through = (start + (bucket + 1) * width - 1).min(end);
                cumulative += count;
                Some(Bin {
                    from: DateTime::<Utc>::from_timestamp(from * 60, 0)?.naive_utc(),
                    through: DateTime::<Utc>::from_timestamp(through * 60, 0)?.naive_utc(),
                    count,
                    cumulative,
                })
            })
            .collect();
        Some(Forecast {
            deterministic: self.deterministic,
            baseline: self.baseline,
            percentiles,
            completed,
            deadline: self.deadline,
            on_time,
            bins,
        })
    }
}

#[derive(Default)]
struct Correlation {
    count: f64,
    x: f64,
    y: f64,
    xx: f64,
    yy: f64,
    xy: f64,
}

impl Correlation {
    fn add(&mut self, x: f64, y: f64) {
        self.count += 1.0;
        self.x += x;
        self.y += y;
        self.xx += x * x;
        self.yy += y * y;
        self.xy += x * y;
    }

    fn coefficient(self) -> Option<i16> {
        let x = self.count * self.xx - self.x * self.x;
        let y = self.count * self.yy - self.y * self.y;
        if x <= 0.0 || y <= 0.0 {
            return None;
        }
        let covariance = self.count * self.xy - self.x * self.y;
        Some(((covariance / (x * y).sqrt()).clamp(-1.0, 1.0) * 10_000.0).round() as i16)
    }
}
