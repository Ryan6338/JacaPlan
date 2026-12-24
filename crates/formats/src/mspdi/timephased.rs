use super::{
    Element, children, duration_minutes, element, is_project_date, parse_datetime, resources, value,
};
use anyhow::{Context, Result, ensure};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Timelike};
use jacaplan_core::{
    ActualWork, Plan, ResourceId, Schedule, SchedulePoint, TaskId, TaskSplit, Timing, WorkDuration,
    WorkingTime,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

type Window = Range<NaiveDateTime>;
type Slice = (SchedulePoint, SchedulePoint, WorkDuration);
pub(super) const UNASSIGNED: i32 = -65_535;
mod posted;
pub(super) use posted::{PostedWork, dated_actual_costs};

struct Period {
    window: Window,
    amount: u64,
    exact_pause: bool,
    rounded_work: bool,
    unit: Option<PeriodUnit>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum PeriodUnit {
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Year,
}

impl PeriodUnit {
    fn from_xml(value: &str) -> Option<Self> {
        match value {
            "0" => Some(Self::Minute),
            "1" => Some(Self::Hour),
            "2" => Some(Self::Day),
            "3" => Some(Self::Week),
            "5" => Some(Self::Month),
            "8" => Some(Self::Year),
            _ => None,
        }
    }
}

pub(super) struct WorkProfile {
    periods: Vec<Period>,
    worked: Vec<Window>,
}

impl WorkProfile {
    pub(super) fn has_work(&self) -> bool {
        self.periods.iter().any(|period| period.amount > 0)
    }

    pub(super) fn edited_periods(
        &self,
        calendar: &WorkingTime<'_>,
        task: TaskId,
        resource: ResourceId,
    ) -> Result<Option<(Vec<jacaplan_core::PlannedWorkPeriod>, NaiveDateTime)>> {
        let mut periods = Vec::new();
        let mut start = None;
        for period in self
            .periods
            .iter()
            .filter(|period| period.amount > 0 || period.rounded_work)
        {
            let ranges =
                calendar.ranges(task, Some(resource), period.window.start, period.window.end)?;
            let length: u64 = ranges.iter().map(minutes).sum();
            if length > 0 {
                start = start.or_else(|| ranges.first().map(|range| range.start));
                periods.push(jacaplan_core::PlannedWorkPeriod {
                    minutes: length,
                    work: WorkDuration::from_minutes(period.amount),
                });
            }
        }
        let Some(start) = start else { return Ok(None) };
        let length: u128 = periods.iter().map(|row| u128::from(row.minutes)).sum();
        let work: u128 = periods
            .iter()
            .map(|row| u128::from(row.work.minutes()))
            .sum();
        // Project also writes the edited contour code for ordinary splits.
        // Only retain a hand-shaped profile when the work varies beyond the
        // rounding of a constant rate across the source periods.
        let has_pause = self.periods.iter().any(|period| period.exact_pause);
        let varied = periods.iter().any(|row| {
            let difference =
                (work * u128::from(row.minutes)).abs_diff(u128::from(row.work.minutes()) * length);
            difference > length || difference == length && !has_pause
        });
        Ok(varied.then_some((periods, start)))
    }

    pub(super) fn remaining_work(&self) -> Result<WorkDuration> {
        let minutes = self
            .periods
            .iter()
            .try_fold(0u64, |total, period| total.checked_add(period.amount))
            .context("Timephased remaining work exceeds the supported range")?;
        Ok(WorkDuration::from_minutes(minutes))
    }
}

pub(super) type Profiles = BTreeMap<(TaskId, Option<ResourceId>), WorkProfile>;

fn minute_date(node: Element<'_, '_>, field: &'static str) -> Result<NaiveDateTime> {
    value(node, field)
        .and_then(parse_datetime)
        .filter(|at| is_project_date(at.date()) && at.second() == 0 && at.nanosecond() == 0)
        .with_context(|| format!("Invalid or sub-minute timephased {field}"))
}

pub(super) fn read(node: Element<'_, '_>, kind: &str) -> Result<Option<WorkProfile>> {
    read_amounts(node, kind, |row| {
        value(row, "Value")
            .map_or(Some(0), duration_minutes)
            .context("Timephased work is invalid or below minute precision")
    })
}

fn read_amounts(
    node: Element<'_, '_>,
    kind: &str,
    amount: impl Fn(Element<'_, '_>) -> Result<u64>,
) -> Result<Option<WorkProfile>> {
    let mut periods = Vec::new();
    for row in children(node, "TimephasedData").filter(|&row| value(row, "Type") == Some(kind)) {
        let start = minute_date(row, "Start")?;
        let finish = minute_date(row, "Finish")?;
        let amount = amount(row)?;
        if start == finish && amount == 0 {
            continue;
        }
        ensure!(
            start < finish || kind == "6" && start == finish,
            "A timephased period ends before it starts or is empty"
        );
        let unit = value(row, "Unit").and_then(PeriodUnit::from_xml);
        periods.push(Period {
            window: start..finish,
            amount,
            exact_pause: unit == Some(PeriodUnit::Minute)
                && value(row, "Value").is_some()
                && amount == 0,
            rounded_work: kind == "1"
                && unit == Some(PeriodUnit::Minute)
                && value(row, "Value").is_none(),
            unit,
        });
    }
    periods.sort_unstable_by_key(|period| period.window.start);
    ensure!(
        periods
            .windows(2)
            .all(|pair| pair[0].window.end <= pair[1].window.start),
        "Overlapping timephased periods"
    );
    Ok((!periods.is_empty()).then_some(WorkProfile {
        periods,
        worked: Vec::new(),
    }))
}

pub(super) fn verify_task_progress(
    node: Element<'_, '_>,
    timing: &Timing,
    calendar: &WorkingTime<'_>,
) -> Result<()> {
    let mut periods = children(node, "TimephasedData")
        .filter(|&period| value(period, "Type") == Some("11"))
        .map(|period| {
            let start = minute_date(period, "Start")?;
            let finish = minute_date(period, "Finish")?;
            let percent = value(period, "Value").unwrap_or("0").parse::<u64>()?;
            ensure!(
                start <= finish && percent <= 100,
                "Invalid timephased task progress period"
            );
            Ok((start..finish, percent))
        })
        .collect::<Result<Vec<_>>>()?;
    if periods.is_empty() {
        return Ok(());
    }
    periods.sort_unstable_by_key(|(window, _)| window.start);
    if timing.percent_complete == 0 && periods.iter().all(|&(_, percent)| percent == 0) {
        return Ok(());
    }
    let first = timing
        .actual_start
        .context("Timephased task progress has no actual start")?
        .datetime();
    let stop = super::planning::date(node, "Stop")?
        .or(timing.actual_finish.map(|at| at.datetime()))
        .or(timing.remaining_start.map(|at| at.datetime()))
        .context("Timephased task progress has no actual stop or finish")?;
    let mut covered = Vec::new();
    let mut previous_end = first;
    let mut elapsed = 0;
    let mut posted = 0;
    let duration = timing.duration.minutes();
    ensure!(
        duration > 0,
        "Timephased task progress requires a nonzero duration"
    );
    for (window, percent) in periods {
        ensure!(
            previous_end <= window.start && window.end <= stop,
            "Timephased task progress is outside its actual dates or overlaps"
        );
        previous_end = window.end;
        let ranges = if timing.duration_basis.is_working() {
            calendar.ranges(timing.task, None, window.start, window.end)?
        } else {
            vec![window]
        };
        elapsed += ranges.iter().map(minutes).sum::<u64>();
        posted += percent;
        ensure!(
            posted == (elapsed * 100 + duration / 2) / duration,
            "Timephased task progress differs from its calculated daily progress"
        );
        covered.extend(ranges);
    }
    let expected = if timing.duration_basis.is_working() {
        calendar.ranges(timing.task, None, first, stop)?
    } else {
        vec![first..stop]
    };
    ensure!(
        union(covered) == union(expected) && posted == u64::from(timing.percent_complete),
        "Timephased task progress differs from actual duration or percent complete"
    );
    Ok(())
}

fn union(mut ranges: Vec<Window>) -> Vec<Window> {
    ranges.sort_unstable_by_key(|range| (range.start, range.end));
    let mut merged: Vec<Window> = Vec::new();
    for range in ranges {
        if let Some(previous) = merged
            .last_mut()
            .filter(|previous| range.start <= previous.end)
        {
            previous.end = previous.end.max(range.end);
        } else {
            merged.push(range);
        }
    }
    merged
}

pub(super) fn apply_splits(
    plan: &mut Plan,
    profiles: &mut Profiles,
    restored: &BTreeSet<TaskId>,
    pinned: &BTreeSet<TaskId>,
) -> Result<()> {
    if profiles.is_empty() {
        return Ok(());
    }
    let calendar = WorkingTime::new(plan)?;
    let mut by_task = BTreeMap::<TaskId, Vec<Option<ResourceId>>>::new();
    for (&(task, resource), profile) in profiles.iter_mut() {
        by_task.entry(task).or_default().push(resource);
        let mut worked = Vec::new();
        for period in profile
            .periods
            .iter()
            .filter(|period| period.amount > 0 || period.rounded_work)
        {
            let window = &period.window;
            let ranges = calendar.ranges(task, resource, window.start, window.end)?;
            ensure!(
                !ranges.is_empty(),
                "Task #{task} contains remaining work outside its calendar"
            );
            worked.extend(ranges);
        }
        profile.worked = union(worked);
    }
    let mut task_splits = Vec::new();
    let mut assignment_splits = Vec::new();
    for (task, resources) in by_task {
        if restored.contains(&task) {
            continue;
        }
        let complete = plan.resources.tasks.get(&task).is_none_or(|settings| {
            settings.work_resources().all(|(resource, _)| {
                profiles.contains_key(&(task, Some(resource)))
                    || settings
                        .planning
                        .assignments
                        .get(&resource)
                        .is_some_and(|detail| detail.remaining.is_some_and(WorkDuration::is_zero))
            })
        });
        let preserve_pins = pinned.contains(&task);
        let shared = if preserve_pins {
            plan.resources.tasks[&task].planning.splits.clone()
        } else if complete {
            let worked = union(
                resources
                    .iter()
                    .flat_map(|&resource| profiles[&(task, resource)].worked.iter().cloned())
                    .collect(),
            );
            let pauses = union(
                resources
                    .iter()
                    .flat_map(|&resource| exact_pauses(&profiles[&(task, resource)]))
                    .collect(),
            );
            inferred_pauses(&calendar, task, &resources, &worked, &pauses)?
        } else {
            Vec::new()
        };
        for resource in resources.into_iter().flatten() {
            let profile = &profiles[&(task, Some(resource))];
            let pauses: Vec<_> = exact_pauses(profile).collect();
            let splits =
                inferred_pauses(&calendar, task, &[Some(resource)], &profile.worked, &pauses)?;
            let individual = subtract_pauses(splits, &shared);
            if !individual.is_empty() {
                assignment_splits.push((task, resource, individual));
            }
        }
        if !preserve_pins && !shared.is_empty() {
            task_splits.push((task, shared));
        }
    }
    drop(calendar);
    for (task, splits) in task_splits {
        plan.resources
            .tasks
            .entry(task)
            .or_default()
            .planning
            .splits = splits;
    }
    for (task, resource, splits) in assignment_splits {
        plan.resources
            .tasks
            .get_mut(&task)
            .context("Assignment pause references missing task")?
            .planning
            .assignments
            .entry(resource)
            .or_default()
            .splits = splits;
    }
    Ok(())
}

fn exact_pauses(profile: &WorkProfile) -> impl Iterator<Item = Window> + '_ {
    profile
        .periods
        .iter()
        .filter(|period| period.exact_pause)
        .map(|period| period.window.clone())
}

fn inferred_pauses(
    calendar: &WorkingTime<'_>,
    task: TaskId,
    resources: &[Option<ResourceId>],
    worked: &[Window],
    pauses: &[Window],
) -> Result<Vec<TaskSplit>> {
    let mut splits = Vec::new();
    for pair in worked.windows(2) {
        let gap = pair[0].end..pair[1].start;
        let mut available = Vec::new();
        for &resource in resources {
            available.extend(calendar.ranges(task, resource, gap.start, gap.end)?);
        }
        let first = pauses.partition_point(|pause| pause.end <= gap.start);
        let exact: Vec<_> = pauses[first..]
            .iter()
            .take_while(|pause| pause.start < gap.end)
            .filter(|pause| gap.start <= pause.start && pause.end <= gap.end)
            .collect();
        if !exact.is_empty()
            && available.iter().all(|window| {
                exact
                    .iter()
                    .any(|pause| pause.start <= window.start && window.end <= pause.end)
            })
        {
            splits.extend(exact.into_iter().map(|pause| TaskSplit {
                pause: pause.start,
                resume: pause.end,
            }));
        } else if !available.is_empty() {
            splits.push(TaskSplit {
                pause: gap.start,
                resume: gap.end,
            });
        }
    }
    Ok(splits)
}

fn subtract_pauses(splits: Vec<TaskSplit>, shared: &[TaskSplit]) -> Vec<TaskSplit> {
    let mut remaining = Vec::new();
    for split in splits {
        let mut start = split.pause;
        let first = shared.partition_point(|pause| pause.resume <= start);
        for pause in shared[first..]
            .iter()
            .take_while(|pause| pause.pause < split.resume)
        {
            if start < pause.pause {
                remaining.push(TaskSplit {
                    pause: start,
                    resume: pause.pause,
                });
            }
            start = start.max(pause.resume);
        }
        if start < split.resume {
            remaining.push(TaskSplit {
                pause: start,
                resume: split.resume,
            });
        }
    }
    remaining
}

fn minutes(window: &Window) -> u64 {
    (window.end - window.start).num_minutes() as u64
}

pub(super) fn verify(
    plan: &Plan,
    schedule: &Schedule,
    profiles: &Profiles,
    issues: &mut BTreeSet<String>,
) -> Result<()> {
    if profiles.is_empty() {
        return Ok(());
    }
    let calendar = WorkingTime::new(plan)?;
    let rows: BTreeMap<_, _> = schedule.rows.iter().map(|row| (row.task, row)).collect();
    let assignments: BTreeMap<_, _> = schedule
        .resources
        .assignments
        .values()
        .flatten()
        .map(|row| ((row.task, row.resource), row))
        .collect();
    for (&(task, resource), profile) in profiles {
        let timing = rows
            .get(&task)
            .with_context(|| format!("Timephased work references missing task #{task}"))?;
        let mut expected = Vec::new();
        if let Some(resource) = resource {
            if let Some(assignment) = assignments.get(&(task, resource)) {
                expected.extend(assignment.remaining_work_segments.iter().map(
                    |&(start, finish, work)| (start.datetime()..finish.datetime(), work.minutes()),
                ));
            }
        } else if timing.scheduled {
            let windows = if timing.work_segments.is_empty() {
                calendar.ranges(
                    task,
                    None,
                    timing.start.datetime(),
                    timing.finish.datetime(),
                )?
            } else {
                timing
                    .work_segments
                    .iter()
                    .map(|&(start, finish)| start.datetime()..finish.datetime())
                    .collect()
            };
            expected.extend(windows.into_iter().map(|window| {
                let work = minutes(&window);
                (window, work)
            }));
        }
        if profile.worked != union(expected.iter().map(|(window, _)| window.clone()).collect())
            || profile.periods.iter().any(|period| {
                let range = &period.window;
                let first = expected.partition_point(|(window, _)| window.end <= range.start);
                let work: u128 = expected[first..]
                    .iter()
                    .take_while(|(window, _)| window.start < range.end)
                    .map(|(window, work)| {
                        let len = u128::from(minutes(window));
                        let amount_at = |at: NaiveDateTime| {
                            let offset = (at.clamp(window.start, window.end) - window.start)
                                .num_minutes() as u128;
                            (u128::from(*work) * offset + len / 2) / len
                        };
                        amount_at(range.end) - amount_at(range.start)
                    })
                    .sum();
                work != u128::from(period.amount)
            })
        {
            let label = resource.map_or_else(
                || format!("Task #{task}"),
                |id| format!("Assignment of resource #{id} to task #{task}"),
            );
            issues.insert(format!(
                "{label}: timephased work or a split differs from the recalculated schedule"
            ));
        }
    }
    Ok(())
}

pub(super) fn write(
    xml: &mut String,
    uid: usize,
    slices: &[Slice],
    gaps: &[(SchedulePoint, SchedulePoint)],
) {
    let mut periods: Vec<_> = slices
        .iter()
        // A short working slice can round down to zero whole minutes. Omit
        // its value so an explicit zero remains available to mark a pause.
        .map(|&(from, to, work)| {
            (
                from.datetime()..to.datetime(),
                (!work.is_zero()).then_some(work),
            )
        })
        .collect();
    if let (Some(first), Some(last)) = (slices.first(), slices.last()) {
        let paused = union(
            gaps.iter()
                .filter(|&&(pause, resume)| first.0 < pause && resume < last.1)
                .map(|&(pause, resume)| pause.datetime()..resume.datetime())
                .collect(),
        );
        periods.extend(
            paused
                .into_iter()
                .map(|pause| (pause, Some(WorkDuration::ZERO))),
        );
    }
    periods.sort_unstable_by_key(|period| period.0.start);
    for (window, work) in periods {
        write_period(xml, uid, 1, 0, window, work);
    }
}

pub(super) fn write_actual(
    xml: &mut String,
    uid: usize,
    actual: &BTreeMap<NaiveDate, ActualWork>,
    actual_start: Option<SchedulePoint>,
    actual_stop: Option<SchedulePoint>,
) {
    for (kind, overtime) in [(2, false), (3, true)] {
        for (&date, work) in actual {
            let work = if overtime {
                work.overtime
            } else {
                work.regular
            };
            if !work.is_zero() {
                let day = date.and_time(NaiveTime::MIN);
                let midnight = day + TimeDelta::days(1);
                let start = actual_start
                    .filter(|point| point.date == date)
                    .map_or(day, SchedulePoint::datetime);
                let finish = actual_stop
                    .filter(|point| point.date == date)
                    .map_or(midnight, SchedulePoint::datetime);
                let window = if start < finish {
                    start..finish
                } else {
                    day..midnight
                };
                write_period(xml, uid, kind, 2, window, Some(work));
            }
        }
    }
}

fn write_period(
    xml: &mut String,
    uid: usize,
    kind: u8,
    unit: u8,
    window: Window,
    work: Option<WorkDuration>,
) {
    xml.push_str("      <TimephasedData>\n");
    element(xml, 8, "Type", kind);
    element(xml, 8, "UID", uid);
    element(xml, 8, "Start", window.start.format("%Y-%m-%dT%H:%M:%S"));
    element(xml, 8, "Finish", window.end.format("%Y-%m-%dT%H:%M:%S"));
    element(xml, 8, "Unit", unit);
    if let Some(work) = work {
        element(xml, 8, "Value", resources::xml_duration(work));
    }
    xml.push_str("      </TimephasedData>\n");
}
