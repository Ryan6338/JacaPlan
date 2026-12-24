use super::{
    Element, baseline, child, children, duration_minutes, element, planning, rates, resources,
    value,
};
use anyhow::{Context, Result, ensure};
use jacaplan_core::{
    Baseline, BaselineAmount, BaselineAssignment, BaselinePeriod, BaselineUsage, MAX_BASELINE_SLOT,
    Plan, ResourceId, TaskId, WorkDuration, baseline_name,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy)]
enum Owner {
    Task,
    Assignment,
    Resource,
}

impl Owner {
    fn codes(self, slot: u8) -> (u8, u8) {
        let work = match (self, slot) {
            (Self::Task, 0) => 9,
            (Self::Task, slot) => 18 + (slot - 1) * 6,
            (Self::Assignment, 0) => 4,
            (Self::Resource, 0) => 7,
            (Self::Assignment, slot) => 16 + (slot - 1) * 6,
            (Self::Resource, slot) => 20 + (slot - 1) * 6,
        };
        (work, work + 1)
    }

    fn measure(self, node: Element<'_, '_>) -> Option<(u8, bool)> {
        let kind: u8 = value(node, "Type")?.parse().ok()?;
        (0..=MAX_BASELINE_SLOT).find_map(|slot| {
            let (work, cost) = self.codes(slot);
            (kind == work || kind == cost).then_some((slot, kind == work))
        })
    }
}

pub(super) fn is_assignment_period(node: Element<'_, '_>) -> bool {
    Owner::Assignment.measure(node).is_some()
}

pub(super) fn task_period_slot(node: Element<'_, '_>) -> Option<u8> {
    Owner::Task.measure(node).map(|(slot, _)| slot)
}

fn usage_is_empty(usage: &BaselineUsage) -> bool {
    usage.work.is_zero() && usage.cost == 0 && usage.periods.is_empty()
}

fn read_periods(
    node: Element<'_, '_>,
    owner: Owner,
    number: Option<u8>,
    rows: &mut BTreeMap<u8, Vec<BaselinePeriod>>,
) -> Result<()> {
    for period in children(node, "TimephasedData") {
        let Some(text) = value(period, "Value").filter(|text| !text.eq_ignore_ascii_case("NA"))
        else {
            continue;
        };
        let Some((slot, is_work)) = owner.measure(period) else {
            ensure!(number.is_none(), "Unsupported timephased baseline type");
            continue;
        };
        // Numbered baseline records can carry the corresponding type or the base type.
        let destination = number.unwrap_or(slot);
        ensure!(
            slot == 0 || slot == destination,
            "Timephased data is tagged with the wrong baseline number"
        );
        let amount = if is_work {
            let minutes = duration_minutes(text).context("Invalid or sub-minute baseline work")?;
            if minutes == 0 {
                continue;
            }
            BaselineAmount::Work(WorkDuration::from_minutes(minutes))
        } else {
            let cost = rates::cents(text).context("Invalid timephased baseline cost")?;
            if cost == 0 {
                continue;
            }
            BaselineAmount::Cost(cost)
        };
        let start =
            planning::date(period, "Start")?.context("Timephased baseline has no start date")?;
        let finish =
            planning::date(period, "Finish")?.context("Timephased baseline has no finish date")?;
        ensure!(
            start < finish,
            "Timephased baseline period must have positive length"
        );
        let unit = value(period, "Unit")
            .map(str::parse::<u8>)
            .transpose()
            .context("Invalid baseline period unit")?;
        ensure!(
            unit.is_none_or(|unit| matches!(unit, 0 | 1 | 2 | 3 | 5 | 8)),
            "Invalid baseline period unit"
        );
        rows.entry(destination).or_default().push(BaselinePeriod {
            start,
            finish,
            unit,
            amount,
        });
    }
    Ok(())
}

fn records(node: Element<'_, '_>, owner: Owner) -> Result<BTreeMap<u8, BaselineAssignment>> {
    let mut rows = BTreeMap::new();
    let mut periods = BTreeMap::new();
    for record in children(node, "Baseline") {
        let start = planning::date(record, "Start")?;
        let finish = planning::date(record, "Finish")?;
        let work = baseline::duration(record, "Work")?;
        let cost = rates::cost(record, "Cost")?.unwrap_or_default();
        let has_periods = children(record, "TimephasedData").next().is_some();
        if !has_periods && start.is_none() && finish.is_none() && work.is_zero() && cost == 0 {
            continue;
        }
        let slot = baseline::slot(value(record, "Number").context("Baseline has no number")?)?;
        let row = BaselineAssignment {
            start,
            finish,
            usage: BaselineUsage {
                work,
                cost,
                periods: Vec::new(),
            },
        };
        ensure!(
            rows.insert(slot, row).is_none(),
            "Duplicate {}",
            baseline_name(slot)
        );
        read_periods(record, owner, Some(slot), &mut periods)?;
    }
    read_periods(node, owner, None, &mut periods)?;
    for (slot, mut periods) in periods {
        periods.sort_unstable();
        periods.dedup();
        rows.entry(slot).or_default().usage.periods = periods;
    }
    rows.retain(|_, row| {
        row.start.is_some() || row.finish.is_some() || !usage_is_empty(&row.usage)
    });
    Ok(rows)
}

pub(super) fn read_task_periods<'a, 'input>(
    node: Element<'a, 'input>,
    records: &BTreeMap<u8, Element<'a, 'input>>,
) -> Result<BTreeMap<u8, Vec<BaselinePeriod>>> {
    let mut periods = BTreeMap::new();
    for (&slot, &record) in records {
        read_periods(record, Owner::Task, Some(slot), &mut periods)?;
    }
    read_periods(node, Owner::Task, None, &mut periods)?;
    for periods in periods.values_mut() {
        periods.sort_unstable();
        periods.dedup();
    }
    Ok(periods)
}

pub(super) fn read(
    root: Element<'_, '_>,
    plan: &Plan,
    assignments: &resources::AssignmentNodes<'_, '_>,
    baselines: &mut BTreeMap<u8, Baseline>,
) -> Result<()> {
    if let Some(pool) = child(root, "Resources") {
        for node in children(pool, "Resource") {
            let Some(id) = value(node, "UID")
                .and_then(|uid| uid.parse().ok())
                .map(ResourceId)
                .filter(|id| plan.resources.pool.contains_key(id))
            else {
                continue;
            };
            for (slot, row) in
                records(node, Owner::Resource).with_context(|| format!("Resource #{id}"))?
            {
                baselines
                    .entry(slot)
                    .or_insert_with(|| baseline::empty(plan))
                    .resources
                    .insert(id, row.usage);
            }
        }
    }
    for (&(resource, task), &node) in assignments {
        for (slot, row) in records(node, Owner::Assignment)
            .with_context(|| format!("Task #{task}, resource #{resource}"))?
        {
            baselines
                .entry(slot)
                .or_insert_with(|| baseline::empty(plan))
                .assignments
                .entry(task)
                .or_default()
                .insert(resource, row);
        }
    }
    Ok(())
}

pub(super) fn valid_dates(usage: &BaselineUsage) -> bool {
    usage
        .periods
        .iter()
        .all(|p| planning::in_range(p.start) && planning::in_range(p.finish))
}

pub(super) fn check_export(plan: &Plan, tasks: &BTreeSet<TaskId>, issues: &mut BTreeSet<String>) {
    for (slot, baseline) in plan.baselines() {
        for (&id, usage) in &baseline.resources {
            if !plan.resources.pool.contains_key(&id) || !valid_dates(usage) {
                issues.insert(format!("Resource #{id}: {} has a historical resource or dates outside the Schedule XML range", baseline_name(slot)));
            }
        }
        for (&task, rows) in &baseline.assignments {
            for (&resource, row) in rows {
                if !tasks.contains(&task)
                    || !plan
                        .resources
                        .tasks
                        .get(&task)
                        .is_some_and(|settings| settings.assignments.contains_key(&resource))
                    || !valid_dates(&row.usage)
                    || [row.start, row.finish]
                        .into_iter()
                        .flatten()
                        .any(|date| !planning::in_range(date))
                {
                    issues.insert(format!("Task #{task}, resource #{resource}: {} has a historical assignment or dates outside the Schedule XML range", baseline_name(slot)));
                }
            }
        }
    }
}

fn write_totals(
    xml: &mut String,
    slot: u8,
    usage: &BaselineUsage,
    dates: Option<&BaselineAssignment>,
) {
    xml.push_str("      <Baseline>\n");
    element(xml, 8, "Number", slot);
    if let Some(dates) = dates {
        for (tag, at) in [("Start", dates.start), ("Finish", dates.finish)] {
            if let Some(at) = at {
                element(xml, 8, tag, at.format("%Y-%m-%dT%H:%M:%S"));
            }
        }
    }
    element(xml, 8, "Work", resources::xml_duration(usage.work));
    element(xml, 8, "Cost", usage.cost);
    xml.push_str("      </Baseline>\n");
}

fn write_periods(xml: &mut String, uid: usize, owner: Owner, slot: u8, usage: &BaselineUsage) {
    let (work, cost) = owner.codes(slot);
    for period in &usage.periods {
        let (kind, amount) = match period.amount {
            BaselineAmount::Work(value) => (work, resources::xml_duration(value)),
            BaselineAmount::Cost(value) => (cost, value.to_string()),
        };
        xml.push_str("      <TimephasedData>\n");
        element(xml, 8, "Type", kind);
        element(xml, 8, "UID", uid);
        element(xml, 8, "Start", period.start.format("%Y-%m-%dT%H:%M:%S"));
        element(xml, 8, "Finish", period.finish.format("%Y-%m-%dT%H:%M:%S"));
        if let Some(unit) = period.unit {
            element(xml, 8, "Unit", unit);
        }
        element(xml, 8, "Value", amount);
        xml.push_str("      </TimephasedData>\n");
    }
}

pub(super) fn write_task_periods(xml: &mut String, task: TaskId, slot: u8, usage: &BaselineUsage) {
    write_periods(xml, task.0 as usize, Owner::Task, slot, usage);
}

pub(super) fn write_resource_totals(xml: &mut String, plan: &Plan, id: ResourceId) {
    for (slot, saved) in plan.baselines() {
        if let Some(row) = saved.resources.get(&id) {
            write_totals(xml, slot, row, None);
        }
    }
}

pub(super) fn write_resource_periods(xml: &mut String, plan: &Plan, id: ResourceId) {
    for (slot, saved) in plan.baselines() {
        if let Some(row) = saved.resources.get(&id) {
            write_periods(xml, id.0 as usize, Owner::Resource, slot, row);
        }
    }
}

pub(super) fn write_assignment(
    xml: &mut String,
    plan: &Plan,
    uid: usize,
    task: TaskId,
    resource: ResourceId,
) {
    let rows = || {
        plan.baselines()
            .filter_map(|(slot, saved)| saved.assignment(task, resource).map(|row| (slot, row)))
    };
    for (slot, row) in rows() {
        write_totals(xml, slot, &row.usage, Some(row));
    }
    for (slot, row) in rows() {
        write_periods(xml, uid, Owner::Assignment, slot, &row.usage);
    }
}
