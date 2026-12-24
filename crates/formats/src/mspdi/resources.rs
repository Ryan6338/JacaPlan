use super::{
    Element, assignment_progress, baseline_usage, calendar, child, children, duration_minutes,
    duration_seconds, element, flag, has_nonzero, is_project_date, matches_timestamp, name,
    parse_datetime, rates, timephased, timestamp, value, xml_text,
};
use anyhow::{Context, Result, ensure};
use chrono::{NaiveDate, NaiveTime};
use jacaplan_core::{
    Accrual, AssignmentAmount, AssignmentProgress, AssignmentTiming, CapacityPeriod, FULL_UNITS,
    MATERIAL_UNIT, MINUTES_PER_HOUR, Plan, RateTable, Resource, ResourceId, ResourceKind, Schedule,
    SchedulePoint, Session, TaskId, TaskType, WorkContour, WorkDuration,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) type AssignmentNodes<'a, 'input> = BTreeMap<(ResourceId, TaskId), Element<'a, 'input>>;

pub(super) struct Assignments<'a, 'input> {
    pub nodes: AssignmentNodes<'a, 'input>,
    pub profiles: timephased::Profiles,
}

pub(super) fn has_stop_resume_gap(node: Element<'_, '_>) -> bool {
    let at = |field| value(node, field).filter(|date| !date.eq_ignore_ascii_case("NA"));
    at("Stop") != at("Resume")
}

fn integer(node: Element<'_, '_>, field: &'static str) -> Result<u32> {
    value(node, field)
        .with_context(|| format!("Missing {field}"))?
        .parse()
        .with_context(|| format!("Invalid {field}"))
}

pub(super) fn scaled(text: &str, places: u32) -> Option<u128> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    let fraction = fraction.trim_end_matches('0');
    let digits = u32::try_from(fraction.len()).ok()?;
    if digits > places || !fraction.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let whole = if whole.is_empty() && !fraction.is_empty() {
        0
    } else {
        whole.parse::<u128>().ok()?
    };
    let tail = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<u128>().ok()?
    };
    jacaplan_core::scale_decimal_parts(whole, tail, digits, places)
}

fn optional_decimal(
    node: Element<'_, '_>,
    field: &'static str,
    places: u32,
    default: u64,
) -> Result<u64> {
    value(node, field).map_or(Ok(default), |text| {
        scaled(text, places)
            .and_then(|number| number.try_into().ok())
            .with_context(|| format!("Unsupported {field} value {text}"))
    })
}

fn nonzero_duration(node: Element<'_, '_>, field: &'static str) -> bool {
    value(node, field).is_some_and(|text| duration_seconds(text) != Some(0))
}

fn nonzero_cost(node: Element<'_, '_>, field: &'static str) -> bool {
    value(node, field).is_some_and(|text| rates::cents(text) != Some(0))
}

fn read_resource(
    node: Element<'_, '_>,
    id: ResourceId,
    calendars: &calendar::Imported,
    issues: &mut BTreeSet<String>,
) -> Result<Resource> {
    let kind = match (flag(node, "IsCostResource"), value(node, "Type")) {
        (true, _) => ResourceKind::Cost,
        (false, Some("0")) => ResourceKind::Material,
        (false, None | Some("1")) => ResourceKind::Work,
        _ => anyhow::bail!("Unsupported type for resource #{id}"),
    };
    let mut resource = Resource::new(
        id,
        name(node, "Name").context("A resource has no name")?,
        kind,
    );
    resource.budget = flag(node, "IsBudget");
    resource.group = name(node, "Group").unwrap_or_default().to_owned();
    resource.material_label = name(node, "MaterialLabel").unwrap_or_default().to_owned();
    rates::read(node, &mut resource)
        .with_context(|| format!("Rates for {} (#{id})", resource.name))?;
    resource.planning.accrual = match value(node, "AccrueAt") {
        None | Some("3") => Accrual::Prorated,
        Some("1") => Accrual::Start,
        Some("2") => Accrual::Finish,
        _ => anyhow::bail!("Invalid AccrueAt for resource #{id}"),
    };
    for (blocked, field) in [
        (flag(node, "IsInactive"), "IsInactive"),
        (flag(node, "IsEnterprise"), "IsEnterprise"),
        (has_nonzero(node, "BookingType"), "BookingType"),
    ] {
        if blocked {
            issues.insert(format!("Resource #{id}: cannot preserve {field}"));
        }
    }
    if kind == ResourceKind::Work {
        resource.max_units =
            optional_decimal(node, "MaxUnits", 4, FULL_UNITS.into())?.try_into()?;
        calendars.set_resource_calendar(node, &mut resource)?;
        resource.planning.capacity = read_availability(node, resource.max_units)
            .with_context(|| format!("Availability for {} (#{id})", resource.name))?;
    } else if child(node, "AvailabilityPeriods")
        .and_then(|list| child(list, "AvailabilityPeriod"))
        .is_some()
    {
        issues.insert(format!(
            "Resource #{id} has availability periods but is not a work resource"
        ));
    }
    Ok(resource)
}

const DEFAULT_CAPACITY: &str = "jacaplan-default-capacity";

fn first_capacity_date() -> NaiveDate {
    NaiveDate::from_ymd_opt(1, 1, 1).unwrap()
}

fn last_capacity_date() -> NaiveDate {
    NaiveDate::from_ymd_opt(9999, 12, 31).unwrap()
}

/// Complete an availability table using the format's capacity outside its dated rows.
fn fill_availability(
    rows: impl IntoIterator<Item = (CapacityPeriod, bool)>,
    fallback: u32,
) -> Vec<(CapacityPeriod, bool)> {
    let mut filled = Vec::new();
    let mut next = first_capacity_date();
    for (row, default) in rows {
        if next < row.from {
            filled.push((
                CapacityPeriod {
                    from: next,
                    through: row.from.pred_opt().unwrap(),
                    units: fallback,
                },
                true,
            ));
        }
        next = row.through.succ_opt().unwrap();
        filled.push((row, default));
    }
    if next <= last_capacity_date() {
        filled.push((
            CapacityPeriod {
                from: next,
                through: last_capacity_date(),
                units: fallback,
            },
            true,
        ));
    }
    filled
}

fn read_availability(node: Element<'_, '_>, maximum: u32) -> Result<Vec<CapacityPeriod>> {
    let Some(list) = child(node, "AvailabilityPeriods") else {
        return Ok(Vec::new());
    };
    let endpoint = |item, field, start| -> Result<NaiveDate> {
        let default = if start {
            first_capacity_date()
        } else {
            last_capacity_date()
        };
        let Some(text) = value(item, field).filter(|value| !value.eq_ignore_ascii_case("NA"))
        else {
            return Ok(default);
        };
        let at = parse_datetime(text)
            .with_context(|| format!("Invalid {field} in availability period"))?;
        let end_of_day = at.time() >= NaiveTime::from_hms_opt(23, 59, 0).unwrap();
        ensure!(
            at.time() == NaiveTime::MIN || (!start && end_of_day),
            "Availability period boundaries must cover whole days"
        );
        ensure!(
            (first_capacity_date()..=last_capacity_date()).contains(&at.date()),
            "Availability period date is out of range"
        );
        Ok(at.date())
    };
    let mut rows = Vec::new();
    for item in children(list, "AvailabilityPeriod") {
        let row = CapacityPeriod {
            from: endpoint(item, "AvailableFrom", true)?,
            through: endpoint(item, "AvailableTo", false)?,
            units: optional_decimal(item, "AvailableUnits", 4, maximum.into())?.try_into()?,
        };
        ensure!(row.from <= row.through, "Availability dates are reversed");
        let default = item
            .children()
            .any(|node| node.pi().is_some_and(|pi| pi.target == DEFAULT_CAPACITY));
        rows.push((row, default));
    }
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    rows.sort_by_key(|(row, _)| row.from);
    ensure!(
        rows.windows(2)
            .all(|rows| rows[0].0.through < rows[1].0.from),
        "Availability periods overlap"
    );
    Ok(fill_availability(rows, 0)
        .into_iter()
        .filter_map(|(row, default)| (!default || row.units != maximum).then_some(row))
        .collect())
}

fn write_availability(xml: &mut String, resource: &Resource) {
    if resource.planning.capacity.is_empty() {
        return;
    }
    xml.push_str("      <AvailabilityPeriods>\n");
    let rows = resource
        .planning
        .capacity
        .iter()
        .cloned()
        .map(|row| (row, false));
    for (row, default) in fill_availability(rows, resource.max_units) {
        xml.push_str("        <AvailabilityPeriod>\n");
        if default {
            xml.push_str("          <?jacaplan-default-capacity?>\n");
        }
        if row.from != first_capacity_date() {
            element(xml, 10, "AvailableFrom", format!("{}T00:00:00", row.from));
        }
        if row.through != last_capacity_date() {
            element(xml, 10, "AvailableTo", format!("{}T23:59:00", row.through));
        }
        element(xml, 10, "AvailableUnits", decimal(row.units.into(), 4));
        xml.push_str("        </AvailabilityPeriod>\n");
    }
    xml.push_str("      </AvailabilityPeriods>\n");
}

pub(super) fn read<'a, 'input>(
    root: Element<'a, 'input>,
    calendars: &calendar::Imported,
    plan: &mut Plan,
    task_nodes: &[Element<'a, 'input>],
    issues: &mut BTreeSet<String>,
) -> Result<Assignments<'a, 'input>> {
    if let Some(currency) = value(root, "CurrencyCode") {
        plan.resources.currency = currency.to_owned();
    }
    if let Some(resources) = child(root, "Resources") {
        for node in children(resources, "Resource").filter(|&node| !flag(node, "IsNull")) {
            let id = ResourceId(integer(node, "UID")?);
            if id == ResourceId(0) {
                continue;
            }
            let resource = read_resource(node, id, calendars, issues)?;
            ensure!(
                plan.resources.pool.insert(id, resource).is_none(),
                "Duplicate resource #{id}"
            );
            plan.resources.next_id = plan
                .resources
                .next_id
                .max(id.0.checked_add(1).context("Resource UID is too large")?);
        }
    }
    let mut nodes = BTreeMap::new();
    let mut profiles = BTreeMap::new();
    if let Some(assignments) = child(root, "Assignments") {
        for node in children(assignments, "Assignment") {
            let task = TaskId(integer(node, "TaskUID")?);
            let read_profile = || {
                timephased::read(node, "1")
                    .with_context(|| format!("Timephased assignment for task #{task}"))
            };
            if value(node, "ResourceUID").is_some_and(|uid| matches!(uid, "-65535" | "-1" | "0")) {
                // A default assignment may duplicate task-level actual duration. The task's
                // progress and dates are imported and verified through its own fields.
                if task != TaskId(0)
                    && children(node, "TimephasedData").all(|row| value(row, "Type") == Some("1"))
                    && let Some(profile) = read_profile()?.filter(timephased::WorkProfile::has_work)
                {
                    ensure!(
                        profiles.insert((task, None), profile).is_none(),
                        "Multiple unassigned work profiles for task #{task}"
                    );
                }
                continue;
            }
            let resource_id = ResourceId(integer(node, "ResourceUID")?);
            let resource = plan.resources.pool.get(&resource_id).with_context(|| {
                format!("Assignment references missing resource #{resource_id}")
            })?;
            let label = format!(
                "Assignment of {} (resource #{resource_id}) to task #{task}",
                resource.name
            );
            if resource.budget {
                ensure!(
                    task == TaskId(0),
                    "{label}: budget resources belong to the project summary"
                );
                let allocation = super::budget::read_assignment(node, resource.kind)
                    .with_context(|| label.clone())?;
                ensure!(
                    plan.report_budget
                        .assignments
                        .insert(resource_id, allocation)
                        .is_none(),
                    "{label}: duplicate budget assignment"
                );
                continue;
            }
            let profile = read_profile()?;
            let tracked = assignment_progress::tracked(node);
            let start_delay = value(node, "Delay")
                .map_or(Ok(0), str::parse::<u64>)
                .with_context(|| format!("{label}: invalid assignment Delay"))?;
            ensure!(
                start_delay % 10 == 0,
                "{label}: assignment Delay exceeds minute precision"
            );
            let start_delay = start_delay / 10;
            let leveling_delay = super::leveling::read_delay(node, plan.finish_anchor.is_some())
                .with_context(|| label.clone())?;
            let contour_code = value(node, "WorkContour")
                .map_or(Ok(0), str::parse::<usize>)
                .with_context(|| format!("{label}: invalid WorkContour"))?;
            let contour = WorkContour::ALL.get(contour_code).copied();
            let mut unhandled_periods = BTreeSet::new();
            for row in children(node, "TimephasedData") {
                let kind = value(row, "Type");
                if !matches!(kind, Some("1" | "2" | "3" | "6"))
                    && !baseline_usage::is_assignment_period(row)
                    && unhandled_periods.insert(kind)
                {
                    issues.insert(format!(
                        "{label}: unsupported timephased data Type {} from {} through {}",
                        kind.unwrap_or("(missing)"),
                        value(row, "Start").unwrap_or("(missing start)"),
                        value(row, "Finish").unwrap_or("(missing finish)"),
                    ));
                }
            }
            for (blocked, field) in [
                (has_nonzero(node, "BookingType"), "BookingType"),
                (nonzero_duration(node, "BudgetWork"), "BudgetWork"),
                (nonzero_cost(node, "BudgetCost"), "BudgetCost"),
                (
                    has_stop_resume_gap(node)
                        && !tracked
                        && assignment_progress::planned_resume(node)?.is_none(),
                    "the Stop/Resume gap",
                ),
                (
                    contour.is_none()
                        && !(contour_code == 8
                            && (profile.is_some() || value(node, "Start").is_none()))
                        || contour_code != 0 && resource.kind != ResourceKind::Work,
                    "WorkContour",
                ),
                (
                    (profile.is_some() || assignment_progress::tracked_work(node))
                        && resource.kind != ResourceKind::Work,
                    "work periods on a non-work resource",
                ),
                (
                    (start_delay != 0 || leveling_delay != 0)
                        && resource.kind != ResourceKind::Work,
                    "Delay or LevelingDelay on a non-work resource",
                ),
            ] {
                if blocked {
                    issues.insert(format!("{label}: cannot preserve {field}"));
                }
            }
            let amount = match resource.kind {
                ResourceKind::Work => AssignmentAmount::WorkUnits(
                    optional_decimal(node, "Units", 4, FULL_UNITS.into())?.try_into()?,
                ),
                ResourceKind::Material => {
                    if matches!(value(node, "FixedMaterial"), Some("0" | "false")) {
                        issues.insert(format!("{label}: variable material consumption"));
                    }
                    AssignmentAmount::MaterialQuantity(
                        optional_decimal(node, "Units", 3, MATERIAL_UNIT.into())?.try_into()?,
                    )
                }
                ResourceKind::Cost => {
                    AssignmentAmount::Cost(if plan.resources.manual_actual_costs {
                        super::actual_costs::remaining_estimate(node)?
                    } else {
                        rates::cost(node, "Cost")?.unwrap_or(0).try_into()?
                    })
                }
            };
            let rate_table = rates::table(node, "CostRateTable")?;
            ensure!(
                rate_table == RateTable::A || resource.kind != ResourceKind::Cost,
                "{label}: cost resources use assignment amounts instead of rate tables"
            );
            let settings = plan.resources.tasks.entry(task).or_default();
            ensure!(
                settings.assignments.insert(resource_id, amount).is_none(),
                "{label} occurs more than once"
            );
            let contour = contour.unwrap_or_default();
            if rate_table != RateTable::A
                || leveling_delay != 0
                || start_delay != 0
                || !contour.is_flat()
            {
                let progress = settings
                    .planning
                    .assignments
                    .entry(resource_id)
                    .or_default();
                progress.rate_table = rate_table;
                progress.contour = contour;
                progress.start_delay_minutes = start_delay;
                progress.leveling_delay_minutes = leveling_delay;
            }
            if rate_table != RateTable::A {
                rates::blank_alternate(
                    plan.resources.pool.get_mut(&resource_id).unwrap(),
                    rate_table,
                );
            }
            nodes.insert((resource_id, task), node);
            if let Some(profile) = profile {
                profiles.insert((task, Some(resource_id)), profile);
            }
        }
    }
    for (index, (&node, task)) in task_nodes.iter().zip(&plan.tasks).enumerate() {
        let calendar = calendars.task_calendar(node)?;
        let ignore_resource_calendar = flag(node, "IgnoreResourceCalendar");
        if plan.is_summary(index) {
            if ignore_resource_calendar
                || calendar.is_some() && calendar != plan.resources.project_calendar
            {
                issues.insert(format!("{}: summary task calendar override", task.name));
            }
            continue;
        }
        let priority = value(node, "Priority")
            .map_or(Ok(500), str::parse::<u16>)
            .with_context(|| format!("Invalid priority for task #{}", task.id))?;
        if plan.resources.tasks.contains_key(&task.id)
            || calendar.is_some()
            || ignore_resource_calendar
            || flag(node, "EffortDriven")
            || value(node, "Type") == Some("2")
            || priority != 500
        {
            let settings = plan.resources.tasks.entry(task.id).or_default();
            settings.task_type = match value(node, "Type") {
                None | Some("0") => TaskType::FixedUnits,
                Some("1") => TaskType::FixedDuration,
                Some("2") => TaskType::FixedWork,
                _ => anyhow::bail!("Invalid task type for task #{}", task.id),
            };
            settings.effort_driven =
                flag(node, "EffortDriven") || settings.task_type == TaskType::FixedWork;
            settings.planning.calendar = calendar;
            settings.planning.ignore_resource_calendar = ignore_resource_calendar;
            settings.planning.priority = priority;
        }
    }
    Ok(Assignments { nodes, profiles })
}

pub(super) fn read_work(session: Session, nodes: &[Element<'_, '_>]) -> Result<Session> {
    let plan = session.plan();
    let schedule = session.schedule();
    let mut updates = Vec::new();
    for ((task, node), timing) in plan.tasks.iter().zip(nodes).zip(&schedule.rows) {
        let Some(settings) = plan.resources.tasks.get(&task.id) else {
            continue;
        };
        if settings.work_resources().next().is_none() {
            continue;
        }
        if let Some(source) = value(*node, "Work") {
            let minutes = duration_minutes(source).with_context(|| {
                format!(
                    "Task #{}: work exceeds minute precision or is invalid",
                    task.id
                )
            })?;
            let work = WorkDuration::from_minutes(minutes);
            if !timing.scheduled {
                ensure!(
                    work.is_zero(),
                    "Task #{} has work on an unscheduled task that cannot be preserved from XML",
                    task.id
                );
                continue;
            }
            let calculated = schedule
                .resources
                .task_totals
                .get(&task.id)
                .map_or(WorkDuration::ZERO, |&(work, _)| work);
            if settings.planning.dates_pinned() {
                ensure!(
                    work == calculated,
                    "Task #{}: source work differs from the work calculated from its date pins",
                    task.id
                );
            } else if !work.is_zero() && (work != calculated || timing.duration != task.duration) {
                updates.push((task.id, work));
            }
        }
    }
    if updates.is_empty() {
        return Ok(session);
    }
    let mut plan = session.into_plan();
    for (id, work) in updates {
        plan.resources.tasks.get_mut(&id).unwrap().work = Some(work);
    }
    Ok(Session::new(plan)?)
}

pub(super) fn verify(
    plan: &Plan,
    schedule: &Schedule,
    nodes: &AssignmentNodes<'_, '_>,
    issues: &mut BTreeSet<String>,
) -> Result<()> {
    let timing: BTreeMap<_, _> = schedule.rows.iter().map(|row| (row.task, row)).collect();
    let unscheduled = schedule
        .rows
        .iter()
        .filter(|timing| !timing.scheduled)
        .map(|timing| timing.task)
        .collect::<BTreeSet<_>>();
    for (&(resource, task), &node) in nodes {
        if unscheduled.contains(&task)
            && (nonzero_duration(node, "Work")
                || assignment_progress::tracked(node)
                || (plan.resources.manual_actual_costs
                    && plan.resources.tasks[&task]
                        .planning
                        .assignments
                        .get(&resource)
                        .is_some_and(|details| details.actual_costs.is_some()))
                || plan.resources.pool[&resource].kind != ResourceKind::Cost
                    && nonzero_cost(node, "Cost"))
        {
            issues.insert(format!("Assignment of resource #{resource} to unscheduled task #{task}: source work or cost cannot be preserved"));
        }
    }
    for (&id, rows) in &schedule.resources.assignments {
        for row in rows {
            let node = nodes[&(id, row.task)];
            let label = format!("Assignment of resource #{id} to task #{}", row.task);
            for (field, point) in [("Start", row.start), ("Finish", row.finish)] {
                if value(node, field).is_some_and(|source| !matches_timestamp(source, point)) {
                    issues.insert(format!(
                        "{label}: source {field} differs from recalculated {}",
                        timestamp(point)
                    ));
                }
            }
            if matches!(value(node, "Work"), Some(source) if duration_seconds(source) != Some(row.work.minutes() * 60))
                && plan.resources.pool[&id].kind == ResourceKind::Work
            {
                issues.insert(format!(
                    "{label}: source work differs from recalculated work"
                ));
            }
            if rates::cost(node, "Cost")?.is_some_and(|source| source != row.cost) {
                issues.insert(format!(
                    "{label}: source cost differs from recalculated cost"
                ));
            }
            if plan.resources.pool[&id].kind == ResourceKind::Work {
                assignment_progress::verify(node, row, &label, issues)?;
            } else {
                super::actual_costs::verify(node, row, &label, issues)?;
                for (field, date) in [
                    ("ActualStart", timing[&row.task].actual_start),
                    ("ActualFinish", timing[&row.task].actual_finish),
                ] {
                    if super::planning::date(node, field)?
                        .is_some_and(|source| date.is_none_or(|date| date.datetime() != source))
                    {
                        issues.insert(format!(
                            "{label}: source {field} differs from the task's actual date"
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

pub(super) fn task_type(kind: TaskType) -> u8 {
    match kind {
        TaskType::FixedUnits => 0,
        TaskType::FixedDuration => 1,
        TaskType::FixedWork => 2,
    }
}

pub(super) fn xml_duration(work: WorkDuration) -> String {
    let minutes = work.minutes();
    format!(
        "PT{}H{}M0S",
        minutes / MINUTES_PER_HOUR,
        minutes % MINUTES_PER_HOUR
    )
}

pub(super) fn decimal(value: u128, places: usize) -> String {
    let divisor = 10u128.pow(places as u32);
    format!("{}.{:0places$}", value / divisor, value % divisor)
}

pub(super) fn check_export(
    plan: &Plan,
    schedule: &Schedule,
    split_sources: &super::leveling::SplitSources,
    pins: &super::date_pins::DatePins,
    issues: &mut BTreeSet<String>,
) {
    if plan.resources.reschedule_remaining {
        issues.insert("Automatic rescheduling settings require a native JacaPlan plan".into());
    }
    for resource in plan.resources.pool.values() {
        if resource.planning.capacity.iter().any(|row| {
            (!is_project_date(row.from) && row.from != first_capacity_date())
                || (!is_project_date(row.through) && row.through != last_capacity_date())
        }) {
            issues.insert(format!(
                "Availability dates for resource #{} are outside the Schedule XML date range",
                resource.id
            ));
        }
    }
    if plan
        .resources
        .status_date
        .is_some_and(|date| !is_project_date(date))
    {
        issues.insert("Status date is outside the Schedule XML date range".into());
    }
    for (task, timing) in plan.tasks.iter().zip(&schedule.rows) {
        if let Some(settings) = plan.resources.tasks.get(&task.id) {
            let planning = &settings.planning;
            if [planning.manual_start, planning.manual_finish]
                .into_iter()
                .flatten()
                .any(|at| !super::planning::in_range(at))
            {
                issues.insert(format!(
                    "Task #{}: a pinned date is outside the Schedule XML date range",
                    task.id
                ));
            }
            if planning.assignments.iter().any(|(resource, progress)| {
                (!timing.scheduled || plan.resources.pool[resource].kind != ResourceKind::Work)
                    && progress.has_work_details()
                    || plan.resources.pool[resource].kind == ResourceKind::Cost
                        && progress.rate_table != RateTable::A
                    || progress.actual.keys().any(|date| !is_project_date(*date))
                    || plan.resources.manual_actual_costs
                        && progress.actual_costs.as_ref().is_some_and(|costs| {
                            !timing.active
                                || !timing.scheduled
                                || costs.by_date.keys().any(|date| !is_project_date(*date))
                        })
                    || [
                        progress.actual_start,
                        progress.actual_stop,
                        progress.actual_finish,
                        progress.resume,
                    ]
                    .into_iter()
                    .flatten()
                    .any(|at| !is_project_date(at.date()))
            }) {
                issues.insert(format!(
                    "Task #{}: assignment details require a native JacaPlan plan",
                    task.id
                ));
            }
            let tracked = planning.actual_start.is_some()
                || planning.actual_finish.is_some()
                || planning.percent_complete.is_some()
                || planning.remaining_duration.is_some();
            if tracked && task.duration != timing.duration && !pins.contains_key(&task.id) {
                issues.insert(format!("Task #{}: progress with a changed original duration requires a native JacaPlan plan", task.id));
            }
            if !planning.splits.is_empty()
                && !pins.contains_key(&task.id)
                && (!timing.scheduled
                    || tracked
                    || !split_sources.contains_key(&task.id)
                        && !timing
                            .split_gaps
                            .iter()
                            .map(|&(pause, resume)| (pause.datetime(), resume.datetime()))
                            .eq(planning
                                .splits
                                .iter()
                                .map(|split| (split.pause, split.resume))))
            {
                issues.insert(format!("Task #{}: split pauses on inactive, tracked, or truncated work require a native JacaPlan plan", task.id));
            }
            if pins.contains_key(&task.id)
                && planning.splits.iter().any(|split| {
                    !super::planning::in_range(split.pause)
                        || !super::planning::in_range(split.resume)
                })
            {
                issues.insert(format!(
                    "Task #{}: a split is outside the Schedule XML date range",
                    task.id
                ));
            }
            if !timing.scheduled && split_sources.contains_key(&task.id) {
                issues.insert(format!(
                    "Task #{}: leveling pauses on unscheduled work require a native JacaPlan plan",
                    task.id
                ));
            }
        }
    }
    for row in schedule
        .resources
        .assignments
        .values()
        .flatten()
        .filter(|row| row.units.is_some())
    {
        if (!plan.resources.tasks[&row.task].planning.splits.is_empty()
            || !row.splits.is_empty()
            || split_sources.contains_key(&row.task)
            || pins
                .get(&row.task)
                .is_some_and(super::date_pins::Pins::needs_manual))
            && row
                .remaining_work_segments
                .iter()
                .any(|&(_, _, work)| work.is_zero())
        {
            issues.insert(format!(
                "Task #{}: a split assignment interval rounds below a minute of work",
                row.task
            ));
        }
    }
    if !plan.resources.manual_actual_costs {
        for row in schedule
            .resources
            .assignments
            .values()
            .flatten()
            .filter(|row| row.completed)
        {
            if let Some(jacaplan_core::CompletedActualCost::Timephased(costs)) =
                plan.resources.tasks[&row.task]
                    .planning
                    .assignments
                    .get(&row.resource)
                    .and_then(|details| details.completed_actual_cost.as_ref())
                && costs.by_date.keys().any(|date| !is_project_date(*date))
            {
                issues.insert(format!(
                    "Task #{}: actual cost override dates are outside the Schedule XML date range",
                    row.task
                ));
            }
        }
    }
    if plan
        .resources
        .tasks
        .values()
        .flat_map(|settings| settings.assignments.values())
        .any(|amount| matches!(amount, AssignmentAmount::MaterialPerDay(_)))
    {
        issues.insert("Variable material consumption".into());
    }
    let selected = rates::selections(plan);
    let empty = BTreeSet::new();
    for (&id, resource) in &plan.resources.pool {
        rates::check(resource, selected.get(&id).unwrap_or(&empty), issues);
        if id.0 >= i32::MAX as u32
            || [&resource.name, &resource.group, &resource.material_label]
                .into_iter()
                .any(|text| !xml_text(text) || text.chars().count() > 255)
        {
            issues.insert(format!(
                "Resource #{id} has an unsupported UID, name, group, or label"
            ));
        }
        if let Some(calendar) = &resource.calendar
            && calendar.holidays.iter().any(|(&date, name)| {
                !is_project_date(date) || !xml_text(name) || name.chars().count() > 512
            })
        {
            issues.insert(format!(
                "Resource #{id} has an unsupported calendar exception"
            ));
        }
    }
}

pub(super) fn write(
    xml: &mut String,
    plan: &Plan,
    schedule: &Schedule,
    calendars: &calendar::Exported,
    split_sources: &super::leveling::SplitSources,
    pins: &super::date_pins::DatePins,
) {
    let splits: BTreeMap<_, _> = schedule
        .rows
        .iter()
        .filter(|row| !row.split_gaps.is_empty())
        .map(|row| (row.task, row))
        .collect();
    let unassigned: Vec<_> = splits
        .values()
        .copied()
        .filter(|row| {
            plan.resources
                .tasks
                .get(&row.task)
                .is_none_or(|settings| settings.work_resources().next().is_none())
        })
        .collect();
    if !plan.resources.pool.is_empty() || !unassigned.is_empty() {
        let selected = rates::selections(plan);
        let empty = BTreeSet::new();
        xml.push_str("  <Resources>\n");
        if !unassigned.is_empty() {
            xml.push_str("    <Resource><UID>0</UID><ID>0</ID><Type>1</Type></Resource>\n");
        }
        for (index, (&id, resource)) in plan.resources.pool.iter().enumerate() {
            xml.push_str("    <Resource>\n");
            element(xml, 6, "UID", id);
            element(xml, 6, "ID", index + 1);
            element(xml, 6, "Name", &resource.name);
            element(
                xml,
                6,
                "Type",
                u8::from(
                    resource.kind == ResourceKind::Work
                        || (resource.kind == ResourceKind::Cost && !resource.budget),
                ),
            );
            if !resource.material_label.is_empty() {
                element(xml, 6, "MaterialLabel", &resource.material_label);
            }
            if !resource.group.is_empty() {
                element(xml, 6, "Group", &resource.group);
            }
            if resource.kind == ResourceKind::Work {
                element(xml, 6, "MaxUnits", decimal(resource.max_units.into(), 4));
            }
            match resource.planning.accrual {
                Accrual::Start => element(xml, 6, "AccrueAt", 1),
                Accrual::Finish => element(xml, 6, "AccrueAt", 2),
                Accrual::Prorated => {}
            }
            if resource.kind != ResourceKind::Cost {
                rates::write_fields(xml, 6, resource.kind, resource.base_rates());
            }
            if resource.kind == ResourceKind::Work {
                element(xml, 6, "CalendarUID", calendars.resource_uid(id));
            }
            baseline_usage::write_resource_totals(xml, plan, id);
            super::custom_fields::write_values(
                xml,
                plan,
                schedule,
                jacaplan_core::FieldScope::Resource,
                id.0,
            );
            if resource.kind == ResourceKind::Cost {
                element(xml, 6, "IsCostResource", 1);
            }
            if resource.budget {
                element(xml, 6, "IsBudget", 1);
            }
            if resource.kind != ResourceKind::Cost {
                write_availability(xml, resource);
                rates::write(xml, resource, selected.get(&id).unwrap_or(&empty));
            }
            baseline_usage::write_resource_periods(xml, plan, id);
            xml.push_str("    </Resource>\n");
        }
        xml.push_str("  </Resources>\n");
    }
    if unassigned.is_empty()
        && plan.report_budget.assignments.is_empty()
        && !plan
            .resources
            .tasks
            .values()
            .any(|settings| !settings.assignments.is_empty())
    {
        return;
    }
    xml.push_str("  <Assignments>\n");
    let mut next = 1;
    for (&id, assignment) in &plan.report_budget.assignments {
        xml.push_str("    <Assignment>\n");
        element(xml, 6, "UID", next);
        element(xml, 6, "TaskUID", 0);
        element(xml, 6, "ResourceUID", id);
        super::budget::write_assignment(xml, assignment);
        xml.push_str("    </Assignment>\n");
        next += 1;
    }
    let individually_leveled: BTreeSet<_> = schedule
        .resources
        .assignments
        .values()
        .flatten()
        .filter(|row| row.leveling_delay_minutes != 0)
        .map(|row| row.task)
        .collect();
    let assignment_timing: BTreeSet<_> = plan
        .resources
        .tasks
        .iter()
        .filter_map(|(&task, settings)| {
            settings
                .planning
                .assignments
                .values()
                .any(AssignmentProgress::has_assignment_timing)
                .then_some(task)
        })
        .collect();
    for row in schedule.resources.assignments.values().flatten() {
        let settings = &plan.resources.tasks[&row.task];
        let amount = settings.assignments[&row.resource];
        let gaps = splits
            .get(&row.task)
            .map(|timing| timing.split_gaps.as_slice());
        let progress = settings.planning.assignments.get(&row.resource);
        write_assignment(
            xml,
            next,
            plan,
            (row.task, row.resource),
            amount,
            progress.map_or(RateTable::A, |entry| entry.rate_table),
            Some(ExportAssignment {
                row,
                gaps,
                progress: progress.filter(|entry| entry.has_work_details()),
                preserve_remaining: individually_leveled.contains(&row.task)
                    || split_sources.contains_key(&row.task)
                    || assignment_timing.contains(&row.task),
                write_profile: split_sources.contains_key(&row.task)
                    || assignment_timing.contains(&row.task)
                    || pins
                        .get(&row.task)
                        .is_some_and(super::date_pins::Pins::needs_manual),
            }),
        );
        next += 1;
    }
    for timing in unassigned {
        xml.push_str("    <Assignment>\n");
        element(xml, 6, "UID", next);
        element(xml, 6, "TaskUID", timing.task);
        element(xml, 6, "ResourceUID", timephased::UNASSIGNED);
        element(xml, 6, "Finish", timestamp(timing.finish));
        element(xml, 6, "RemainingWork", xml_duration(WorkDuration::ZERO));
        element(xml, 6, "Start", timestamp(timing.start));
        element(xml, 6, "Units", 1);
        element(xml, 6, "Work", xml_duration(WorkDuration::ZERO));
        element(xml, 6, "WorkContour", 8);
        let slices: Vec<_> = timing
            .work_segments
            .iter()
            .map(|&(from, to)| {
                let work = WorkDuration::from_minutes(
                    (to.datetime() - from.datetime()).num_minutes() as u64,
                );
                (from, to, work)
            })
            .collect();
        timephased::write(xml, next, &slices, &timing.split_gaps);
        xml.push_str("    </Assignment>\n");
        next += 1;
    }
    // Inactive tasks and placeholders retain their entered assignments without
    // any calculated dates, work, or capacity consumption.
    for timing in schedule.rows.iter().filter(|timing| !timing.scheduled) {
        if let Some(settings) = plan.resources.tasks.get(&timing.task) {
            for (&resource, &amount) in &settings.assignments {
                let table = settings
                    .planning
                    .assignments
                    .get(&resource)
                    .map_or(RateTable::A, |entry| entry.rate_table);
                write_assignment(
                    xml,
                    next,
                    plan,
                    (timing.task, resource),
                    amount,
                    table,
                    None,
                );
                next += 1;
            }
        }
    }
    xml.push_str("  </Assignments>\n");
}

struct ExportAssignment<'a> {
    row: &'a AssignmentTiming,
    gaps: Option<&'a [(SchedulePoint, SchedulePoint)]>,
    progress: Option<&'a AssignmentProgress>,
    preserve_remaining: bool,
    write_profile: bool,
}

fn write_assignment(
    xml: &mut String,
    id: usize,
    plan: &Plan,
    (task, resource): (TaskId, ResourceId),
    amount: AssignmentAmount,
    rate_table: RateTable,
    scheduled: Option<ExportAssignment<'_>>,
) {
    xml.push_str("    <Assignment>\n");
    element(xml, 6, "UID", id);
    element(xml, 6, "TaskUID", task);
    element(xml, 6, "ResourceUID", resource);
    let row = scheduled.as_ref().map(|entry| entry.row);
    let record_actual_cost =
        plan.resources.manual_actual_costs || row.is_some_and(|row| row.completed);
    let progress = scheduled.as_ref().and_then(|entry| entry.progress);
    let contour = plan
        .resources
        .tasks
        .get(&task)
        .and_then(|task| task.planning.assignments.get(&resource))
        .map_or(WorkContour::Flat, |entry| entry.contour);
    if let Some(row) = row {
        if row.units.is_some() {
            assignment_progress::write_actual(xml, row, progress);
        }
        if record_actual_cost
            && (row.units.is_none() || !assignment_progress::has_actual_fields(row, progress))
        {
            element(xml, 6, "ActualCost", row.actual_cost);
        }
        element(xml, 6, "Cost", row.cost);
    } else if let AssignmentAmount::Cost(cost) = amount {
        element(xml, 6, "Cost", cost);
    }
    if rate_table != RateTable::A {
        element(xml, 6, "CostRateTable", rates::code(rate_table));
    }
    if let Some(row) = row {
        if row.start_delay_minutes != 0 {
            element(xml, 6, "Delay", row.start_delay_minutes * 10);
        }
        element(xml, 6, "Finish", timestamp(row.finish));
    }
    if matches!(amount, AssignmentAmount::MaterialQuantity(_)) {
        element(xml, 6, "FixedMaterial", 1);
    }
    if let Some(row) = row {
        let delay = progress
            .filter(|progress| progress.leveling_delay_minutes != 0)
            .map_or(row.leveling_delay_minutes, |progress| {
                progress.leveling_delay_minutes
            });
        super::leveling::write_delay(xml, delay, 3);
        if progress.is_some() && row.units.is_some() && !row.overtime_work.is_zero() {
            element(xml, 6, "OvertimeCost", row.overtime_cost);
            element(xml, 6, "OvertimeWork", xml_duration(row.overtime_work));
        }
        if (progress.is_some() && row.units.is_some()) || record_actual_cost {
            element(
                xml,
                6,
                "RemainingCost",
                row.cost.saturating_sub(row.actual_cost),
            );
        }
        if let Some(progress) = progress.filter(|_| row.units.is_some()) {
            if !progress.overtime.is_zero() {
                element(xml, 6, "RemainingOvertimeCost", row.remaining_overtime_cost);
                element(
                    xml,
                    6,
                    "RemainingOvertimeWork",
                    xml_duration(progress.overtime),
                );
            }
            element(xml, 6, "RemainingWork", xml_duration(row.remaining_work));
        }
        if progress.is_none()
            && row.units.is_some()
            && scheduled
                .as_ref()
                .is_some_and(|entry| entry.preserve_remaining)
        {
            element(xml, 6, "RemainingWork", xml_duration(row.remaining_work));
        }
        element(xml, 6, "Start", timestamp(row.start));
        if let Some(stop) = row.actual_stop {
            element(xml, 6, "Stop", timestamp(stop));
        }
        if (row.actual_start.is_some()
            || progress.is_some_and(|progress| progress.resume.is_some()))
            && let Some(resume) = row
                .remaining_work_segments
                .first()
                .map(|&(from, _, _)| from)
                .or(row.actual_finish)
        {
            element(xml, 6, "Resume", timestamp(resume));
        }
    }
    let with_profile = scheduled.as_ref().is_some_and(|entry| {
        (entry.write_profile || entry.gaps.is_some() || entry.progress.is_some())
            && !entry.row.remaining_work_segments.is_empty()
    });
    match amount {
        AssignmentAmount::WorkUnits(units) => {
            let units = if contour.is_flat() {
                row.and_then(|row| row.units).unwrap_or(u64::from(units))
            } else {
                u64::from(units)
            };
            element(xml, 6, "Units", decimal(units.into(), 4));
            if let Some(row) = row {
                element(xml, 6, "Work", xml_duration(row.work));
            }
            if !contour.is_flat() {
                element(xml, 6, "WorkContour", contour.project_code());
            } else if with_profile {
                element(xml, 6, "WorkContour", 8);
            }
        }
        AssignmentAmount::MaterialQuantity(quantity) => {
            element(xml, 6, "Units", decimal(quantity.into(), 3));
        }
        AssignmentAmount::MaterialPerDay(_) => unreachable!("export rejected variable consumption"),
        AssignmentAmount::Cost(_) => {}
    }
    baseline_usage::write_assignment(xml, plan, id, task, resource);
    if matches!(amount, AssignmentAmount::WorkUnits(_))
        && let Some(entry) = scheduled
    {
        let row = entry.row;
        if with_profile {
            let point = |at: chrono::NaiveDateTime| SchedulePoint {
                date: at.date(),
                time: at.time(),
            };
            let mut gaps = entry.gaps.unwrap_or_default().to_vec();
            gaps.extend(
                row.splits
                    .iter()
                    .chain(&row.leveling_splits)
                    .map(|split| (point(split.pause), point(split.resume))),
            );
            timephased::write(xml, id, &row.remaining_work_segments, &gaps);
        }
        if let Some(progress) = entry.progress {
            timephased::write_actual(xml, id, &progress.actual, row.actual_start, row.actual_stop);
        }
    }
    if record_actual_cost
        && row.is_some()
        && let Some(details) = plan.resources.tasks[&task]
            .planning
            .assignments
            .get(&resource)
    {
        let costs = if plan.resources.manual_actual_costs {
            details.actual_costs.as_ref()
        } else if let Some(jacaplan_core::CompletedActualCost::Timephased(costs)) =
            &details.completed_actual_cost
        {
            Some(costs)
        } else {
            None
        };
        if let Some(costs) = costs {
            super::actual_costs::write_periods(xml, id, costs);
        }
    }
    xml.push_str("    </Assignment>\n");
}
