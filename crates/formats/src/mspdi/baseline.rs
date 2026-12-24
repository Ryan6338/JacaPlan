use super::{
    Element, baseline_usage, children, duration_minutes, element, fixed_cost, planning, rates,
    resources, value,
};
use anyhow::{Context, Result, ensure};
use chrono::NaiveDate;
use jacaplan_core::{
    Baseline, BaselineAmount, BaselineCostCurve, BaselineFixedCost, BaselineTask, BaselineUsage,
    MAX_BASELINE_SLOT, Plan, Schedule, TaskId, WorkDuration, baseline_name,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

const CAPTURE_DATE: &str = "jacaplan-baseline-date";
const COST_CURVES: &str = "jacaplan-baseline-cost-curves";
const FIXED_COSTS: &str = "jacaplan-baseline-fixed-costs";
type SavedFixedCosts = BTreeMap<u8, BTreeMap<TaskId, BaselineFixedCost>>;

pub(super) fn slot(text: &str) -> Result<u8> {
    let number = text.parse::<u8>().context("Invalid baseline number")?;
    ensure!(
        number <= MAX_BASELINE_SLOT,
        "Expected a baseline number from 0 to {MAX_BASELINE_SLOT}"
    );
    Ok(number)
}

fn records<'a, 'input>(node: Element<'a, 'input>) -> Result<BTreeMap<u8, Element<'a, 'input>>> {
    let direct_slots: BTreeSet<_> = children(node, "TimephasedData")
        .filter_map(baseline_usage::task_period_slot)
        .collect();
    let mut entries = BTreeMap::new();
    for record in children(node, "Baseline") {
        ensure!(
            !super::flag(record, "Interim"),
            "Use Start1–Start10 and Finish1–Finish10 fields for interim dates"
        );
        let empty = planning::date(record, "Start")?.is_none()
            && planning::date(record, "Finish")?.is_none()
            && duration(record, "Duration")?.is_zero()
            && duration(record, "Work")?.is_zero()
            && rates::cost(record, "Cost")?.unwrap_or_default() == 0
            && fixed_cost::amount(record)? == 0
            && children(record, "TimephasedData").next().is_none();
        let number = value(record, "Number").map(slot).transpose()?;
        if empty && number.is_none_or(|number| !direct_slots.contains(&number)) {
            continue;
        }
        let number = number.context("Baseline has no number")?;
        ensure!(
            entries.insert(number, record).is_none(),
            "Duplicate {} record",
            baseline_name(number)
        );
    }
    Ok(entries)
}

pub(super) fn duration(node: Element<'_, '_>, name: &'static str) -> Result<WorkDuration> {
    value(node, name)
        .map(|text| {
            duration_minutes(text)
                .map(WorkDuration::from_minutes)
                .with_context(|| format!("Invalid baseline {name}"))
        })
        .transpose()
        .map(Option::unwrap_or_default)
}

fn capture_dates(root: Element<'_, '_>) -> Result<BTreeMap<u8, NaiveDate>> {
    let mut dates = BTreeMap::new();
    for pi in super::instructions(root, CAPTURE_DATE) {
        let text = pi.value.context("Missing JacaPlan baseline date")?;
        let fields: Vec<_> = text.split_whitespace().collect();
        let (number, date) = match fields.as_slice() {
            [date] => (0, *date),
            [number, date] => (slot(number)?, *date),
            _ => anyhow::bail!("Invalid JacaPlan baseline date"),
        };
        let date = date
            .parse::<NaiveDate>()
            .context("Invalid JacaPlan baseline date")?;
        ensure!(
            dates.insert(number, date).is_none(),
            "Duplicate capture date for {}",
            baseline_name(number)
        );
    }
    Ok(dates)
}

pub(super) fn empty(plan: &Plan) -> Baseline {
    Baseline {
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
    }
}

pub(super) fn read(
    root: Element<'_, '_>,
    plan: &Plan,
    summary: Option<Element<'_, '_>>,
    task_nodes: &[Element<'_, '_>],
    assignments: &resources::AssignmentNodes<'_, '_>,
) -> Result<BTreeMap<u8, Baseline>> {
    let mut baselines = BTreeMap::new();
    for (number, date) in capture_dates(root)? {
        baselines
            .entry(number)
            .or_insert_with(|| empty(plan))
            .saved_on = Some(date);
    }
    for (task, &node) in plan.tasks.iter().zip(task_nodes) {
        let rows = task_records(node).with_context(|| format!("{} baseline", task.name))?;
        for (number, (row, _, fixed)) in rows {
            let saved = baselines.entry(number).or_insert_with(|| empty(plan));
            saved.finish = saved.finish.max(row.finish);
            if task.depth == 0 {
                saved.usage.cost = saved
                    .usage
                    .cost
                    .checked_add(row.usage.cost)
                    .context("Baseline cost is too large")?;
            }
            saved.tasks.insert(task.id, row);
            if let Some(fixed) = fixed {
                saved.fixed_costs.insert(task.id, fixed);
            }
        }
    }
    if let Some(summary) = summary {
        for (number, (row, cost, fixed)) in
            task_records(summary).context("Project summary baseline")?
        {
            let saved = baselines.entry(number).or_insert_with(|| empty(plan));
            saved.finish = row.finish.or(saved.finish);
            if let Some(cost) = cost {
                saved.usage.cost = cost;
            } else if let Some(fixed) = &fixed {
                saved.usage.cost = saved
                    .usage
                    .cost
                    .checked_add(u128::from(fixed.cents))
                    .context("Project baseline cost is too large")?;
            }
            saved.usage.work = row.usage.work;
            saved.usage.periods = row.usage.periods;
            if let Some(fixed) = fixed {
                saved.fixed_costs.insert(TaskId(0), fixed);
            }
        }
    }
    baseline_usage::read(root, plan, assignments, &mut baselines)?;
    read_cost_curves(root, &mut baselines)?;
    if let Some(entry) =
        super::singleton_instruction(root, FIXED_COSTS, "Duplicate baseline fixed cost details")?
    {
        let details: SavedFixedCosts =
            serde_json::from_str(entry.value.context("Missing baseline fixed cost details")?)?;
        for (slot, expenses) in details {
            let saved = baselines
                .get_mut(&slot)
                .context("Fixed cost details require a saved baseline")?;
            for (task, expense) in expenses {
                let existing = saved
                    .fixed_costs
                    .get_mut(&task)
                    .context("Fixed cost details require a saved task fixed cost")?;
                ensure!(
                    existing.cents == expense.cents,
                    "Baseline fixed cost differs from saved details"
                );
                *existing = expense;
            }
        }
    }
    Ok(baselines)
}

type TaskRecords = BTreeMap<u8, (BaselineTask, Option<u128>, Option<BaselineFixedCost>)>;

fn task_records(node: Element<'_, '_>) -> Result<TaskRecords> {
    let records = records(node)?;
    let mut periods = baseline_usage::read_task_periods(node, &records)?;
    let slots: BTreeSet<_> = records.keys().chain(periods.keys()).copied().collect();
    let mut rows = BTreeMap::new();
    for slot in slots {
        let record = records.get(&slot).copied();
        let periods = periods.remove(&slot).unwrap_or_default();
        let start = record
            .map(|node| planning::date(node, "Start"))
            .transpose()?
            .flatten();
        let finish = record
            .map(|node| planning::date(node, "Finish"))
            .transpose()?
            .flatten();
        let cost = record
            .map(|node| rates::cost(node, "Cost"))
            .transpose()?
            .flatten();
        let mut phased_work = 0u64;
        let mut phased_cost = None::<u128>;
        for period in &periods {
            match period.amount {
                BaselineAmount::Work(work) => {
                    phased_work = phased_work
                        .checked_add(work.minutes())
                        .context("Timephased baseline work is too large")?;
                }
                BaselineAmount::Cost(cost) => {
                    phased_cost = Some(
                        phased_cost
                            .unwrap_or_default()
                            .checked_add(cost)
                            .context("Timephased baseline cost is too large")?,
                    );
                }
            }
        }
        let work = if let Some(record) = record.filter(|&node| value(node, "Work").is_some()) {
            duration(record, "Work")?
        } else {
            WorkDuration::from_minutes(phased_work)
        };
        let cost = cost.or(phased_cost);
        let fixed = record
            .map(fixed_cost::amount)
            .transpose()?
            .unwrap_or_default();
        rows.insert(
            slot,
            (
                BaselineTask {
                    start,
                    finish,
                    duration: record
                        .map(|node| duration(node, "Duration"))
                        .transpose()?
                        .unwrap_or_default(),
                    duration_basis: if record
                        .and_then(|node| value(node, "DurationFormat"))
                        .is_some_and(|format| {
                            matches!(
                                format,
                                "4" | "6" | "8" | "10" | "12" | "36" | "38" | "40" | "42" | "44"
                            )
                        }) {
                        jacaplan_core::DurationBasis::Elapsed
                    } else {
                        jacaplan_core::DurationBasis::Working
                    },
                    usage: BaselineUsage {
                        work,
                        cost: cost.unwrap_or(u128::from(fixed)),
                        periods,
                    },
                    splits: Vec::new(),
                    cost_curve: None,
                },
                cost,
                (fixed != 0).then_some(BaselineFixedCost {
                    cents: fixed,
                    accrual: None,
                    periods: Vec::new(),
                }),
            ),
        );
    }
    Ok(rows)
}

pub(super) fn check_export(plan: &Plan, issues: &mut BTreeSet<String>) {
    let tasks: BTreeSet<_> = plan.tasks.iter().map(|task| task.id).collect();
    for (number, baseline) in plan.baselines() {
        let label = baseline_name(number);
        if baseline.currency != plan.resources.currency {
            issues.insert(format!("{label} and the plan use different currencies"));
        }
        if baseline.finish.is_some_and(|at| !planning::in_range(at))
            || !baseline_usage::valid_dates(&baseline.usage)
        {
            issues.insert(format!(
                "{label} finish is outside the Schedule XML date range"
            ));
        }
        for (&id, row) in &baseline.tasks {
            if !tasks.contains(&id)
                || !row.splits.is_empty()
                || !baseline_usage::valid_dates(&row.usage)
                || row.start.is_some_and(|at| !planning::in_range(at))
                || row.finish.is_some_and(|at| !planning::in_range(at))
            {
                issues.insert(format!("Task #{id}: baseline has historical tasks, splits or dates outside the XML range ({label})"));
            }
        }
    }
    baseline_usage::check_export(plan, &tasks, issues);
}

fn read_cost_curves(root: Element<'_, '_>, baselines: &mut BTreeMap<u8, Baseline>) -> Result<()> {
    if let Some(entry) =
        super::singleton_instruction(root, COST_CURVES, "Duplicate JacaPlan baseline cost curves")?
    {
        let curves: BTreeMap<u8, BTreeMap<TaskId, BaselineCostCurve>> = serde_json::from_str(
            entry
                .value
                .context("Missing JacaPlan baseline cost curves")?,
        )
        .context("Invalid JacaPlan baseline cost curves")?;
        for (number, curves) in curves {
            let saved = baselines.get_mut(&number).with_context(|| {
                format!(
                    "Baseline cost curves refer to a missing {}",
                    baseline_name(number)
                )
            })?;
            for (task, curve) in curves {
                let row = saved.tasks.get_mut(&task).with_context(|| {
                    format!(
                        "{} has no saved row for cost curve task #{task}",
                        baseline_name(number)
                    )
                })?;
                row.cost_curve = Some(curve);
            }
        }
    }
    Ok(())
}

pub(super) fn write_cost_curves(xml: &mut String, plan: &Plan) -> Result<()> {
    let curves: BTreeMap<_, BTreeMap<_, _>> = plan
        .baselines()
        .filter_map(|(slot, saved)| {
            let tasks: BTreeMap<_, _> = saved
                .tasks
                .iter()
                .filter_map(|(&id, row)| row.cost_curve.as_ref().map(|curve| (id, curve)))
                .collect();
            (!tasks.is_empty()).then_some((slot, tasks))
        })
        .collect();
    if !curves.is_empty() {
        let data = serde_json::to_string(&curves)?;
        writeln!(xml, "<?{COST_CURVES} {data}?>").unwrap();
    }
    let fixed: BTreeMap<_, _> = plan
        .baselines()
        .filter(|(_, saved)| !saved.fixed_costs.is_empty())
        .map(|(slot, saved)| (slot, &saved.fixed_costs))
        .collect();
    if !fixed.is_empty() {
        let data = serde_json::to_string(&fixed)?;
        writeln!(xml, "<?{FIXED_COSTS} {data}?>").unwrap();
    }
    Ok(())
}

pub(super) fn write_capture_dates(xml: &mut String, plan: &Plan) {
    for (number, baseline) in plan.baselines() {
        if let Some(date) = baseline.saved_on {
            if number == 0 {
                writeln!(xml, "<?{CAPTURE_DATE} {date}?>").unwrap();
            } else {
                writeln!(xml, "<?{CAPTURE_DATE} {number} {date}?>").unwrap();
            }
        }
    }
}

pub(super) fn write_summary(xml: &mut String, plan: &Plan, schedule: &Schedule) {
    let project = TaskId(0);
    if plan.baselines().next().is_none()
        && plan.fixed_cost(project).is_default()
        && plan.report_budget.assignments.is_empty()
        && !plan
            .custom_fields_for(jacaplan_core::FieldScope::Task)
            .any(|(id, field)| {
                field.values.contains_key(&0)
                    || schedule.custom_value(plan, id, 0).is_some()
                        && !field.definition.rollup.is_none()
            })
        && plan
            .interim_plans
            .values()
            .all(|plan| plan.project.is_empty())
    {
        return;
    }
    xml.push_str("    <Task>\n");
    element(xml, 6, "UID", 0);
    element(xml, 6, "ID", 0);
    element(xml, 6, "OutlineLevel", 0);
    element(xml, 6, "Summary", 1);
    fixed_cost::write(xml, plan.fixed_cost(project), Default::default());
    if !schedule.resources.fixed_costs.is_empty() {
        element(xml, 6, "Cost", schedule.resources.total_cost);
        element(xml, 6, "ActualCost", schedule.resources.actual_cost);
        element(
            xml,
            6,
            "RemainingCost",
            schedule.resources.total_cost - schedule.resources.actual_cost,
        );
    }
    super::interim::write_task(xml, plan, project);
    super::custom_fields::write_values(xml, plan, schedule, jacaplan_core::FieldScope::Task, 0);
    for (number, baseline) in plan.baselines() {
        xml.push_str("      <Baseline>\n");
        element(xml, 8, "Number", number);
        if let Some(finish) = baseline.finish {
            element(xml, 8, "Finish", finish.format("%Y-%m-%dT%H:%M:%S"));
        }
        element(xml, 8, "Work", resources::xml_duration(baseline.usage.work));
        element(xml, 8, "Cost", baseline.usage.cost);
        if let Some(fixed) = baseline.fixed_costs.get(&project) {
            element(xml, 8, "FixedCost", fixed.cents);
        }
        xml.push_str("      </Baseline>\n");
    }
    for (number, baseline) in plan.baselines() {
        baseline_usage::write_task_periods(xml, jacaplan_core::TaskId(0), number, &baseline.usage);
    }
    xml.push_str("    </Task>\n");
}

pub(super) fn write_task(
    xml: &mut String,
    number: u8,
    task: &BaselineTask,
    fixed: Option<&BaselineFixedCost>,
) {
    xml.push_str("      <Baseline>\n");
    element(xml, 8, "Number", number);
    if let Some(start) = task.start {
        element(xml, 8, "Start", start.format("%Y-%m-%dT%H:%M:%S"));
    }
    if let Some(finish) = task.finish {
        element(xml, 8, "Finish", finish.format("%Y-%m-%dT%H:%M:%S"));
    }
    element(xml, 8, "Duration", resources::xml_duration(task.duration));
    element(
        xml,
        8,
        "DurationFormat",
        if task.duration_basis.is_working() {
            3
        } else {
            4
        },
    );
    element(xml, 8, "Work", resources::xml_duration(task.usage.work));
    element(xml, 8, "Cost", task.usage.cost);
    if let Some(fixed) = fixed {
        element(xml, 8, "FixedCost", fixed.cents);
    }
    xml.push_str("      </Baseline>\n");
}
