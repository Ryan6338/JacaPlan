use super::{Element, children, duration_seconds, element, rates, resources, value};
use anyhow::{Context, Result, ensure};
use jacaplan_core::{
    Plan, ResourceKind, WorkDuration,
    report::{BudgetAssignment, ReportBudget},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt::Write as _};

const METADATA: &str = "jacaplan-report-budget";

#[derive(Deserialize, Serialize)]
struct Metadata {
    current: ReportBudget,
    baselines: BTreeMap<u8, ReportBudget>,
}

pub(super) fn read_assignment(
    node: Element<'_, '_>,
    kind: ResourceKind,
) -> Result<BudgetAssignment> {
    ensure!(
        children(node, "TimephasedData").all(|row| {
            value(row, "Value").is_none_or(|amount| {
                amount.is_empty()
                    || duration_seconds(amount) == Some(0)
                    || rates::cents(amount) == Some(0)
            })
        }),
        "Unsupported native Schedule XML timephased budget entries"
    );
    let work = value(node, "BudgetWork");
    let cost = rates::cost(node, "BudgetCost")?.unwrap_or(0);
    let total = match kind {
        ResourceKind::Cost => {
            ensure!(
                work.is_none_or(|text| duration_seconds(text) == Some(0)),
                "Cost budget resource has a work amount"
            );
            cost.try_into()?
        }
        ResourceKind::Work => {
            ensure!(cost == 0, "Work budget resource has a cost amount");
            let seconds = work
                .map_or(Some(0), duration_seconds)
                .context("Unsupported budget work duration")?;
            super::whole_minutes(seconds).context("Budget work exceeds minute precision")?
        }
        ResourceKind::Material => {
            ensure!(cost == 0, "Material budget resource has a cost amount");
            let milliseconds = work
                .map_or(Some(0), duration_milliseconds)
                .context("Unsupported material budget amount")?;
            ensure!(
                milliseconds % 3600 == 0,
                "Material budget exceeds thousandth-unit precision"
            );
            milliseconds / 3600
        }
    };
    let assignment = BudgetAssignment {
        kind,
        total,
        dated: BTreeMap::new(),
    };
    ensure!(assignment.valid(), "Budget assignment is out of range");
    Ok(assignment)
}

fn duration_milliseconds(text: &str) -> Option<u64> {
    match text.split_once('.') {
        Some((whole, tail)) => {
            let fraction = tail.strip_suffix('S')?;
            let millis: u64 = resources::scaled(&format!("0.{fraction}"), 3)?
                .try_into()
                .ok()?;
            duration_seconds(&format!("{whole}S"))?
                .checked_mul(1000)?
                .checked_add(millis)
        }
        None => duration_seconds(text)?.checked_mul(1000),
    }
}

pub(super) fn write_assignment(xml: &mut String, assignment: &BudgetAssignment) {
    match assignment.kind {
        ResourceKind::Cost => element(xml, 6, "BudgetCost", assignment.total),
        ResourceKind::Work => element(
            xml,
            6,
            "BudgetWork",
            resources::xml_duration(WorkDuration::from_minutes(assignment.total)),
        ),
        ResourceKind::Material => {
            // Project represents one material unit as one hour in the duration field.
            let milliseconds = assignment.total * 3600;
            element(
                xml,
                6,
                "BudgetWork",
                format!("PT{}.{:03}S", milliseconds / 1000, milliseconds % 1000),
            );
        }
    }
}

pub(super) fn write_metadata(xml: &mut String, plan: &Plan) -> Result<()> {
    let baselines = plan
        .baselines()
        .filter_map(|(slot, baseline)| baseline.report_budget.clone().map(|budget| (slot, budget)))
        .collect::<BTreeMap<_, _>>();
    if plan.report_budget.cost.is_some()
        || plan.report_budget.work.is_some()
        || plan
            .report_budget
            .assignments
            .values()
            .any(|assignment| !assignment.dated.is_empty())
        || !baselines.is_empty()
    {
        let metadata = Metadata {
            current: plan.report_budget.clone(),
            baselines,
        };
        writeln!(xml, "<?{METADATA} {}?>", serde_json::to_string(&metadata)?)?;
    }
    Ok(())
}

pub(super) fn read_metadata(root: Element<'_, '_>, plan: &mut Plan) -> Result<()> {
    let Some(entry) =
        super::singleton_instruction(root, METADATA, "Duplicate JacaPlan report budget metadata")?
    else {
        return Ok(());
    };
    let metadata: Metadata =
        serde_json::from_str(entry.value.context("Missing report budget metadata")?)
            .context("Invalid report budget metadata")?;
    plan.report_budget.cost = metadata.current.cost;
    plan.report_budget.work = metadata.current.work;
    for (resource, assignment) in metadata.current.assignments {
        if let Some(current) = plan.report_budget.assignments.get_mut(&resource)
            && current.total == assignment.total
            && current.kind == assignment.kind
        {
            current.dated = assignment.dated;
        }
    }
    for (slot, budget) in metadata.baselines {
        let baseline = if slot == 0 {
            plan.baseline.as_mut()
        } else {
            plan.numbered_baselines.get_mut(&slot)
        };
        if let Some(baseline) = baseline {
            baseline.report_budget = Some(budget);
        }
    }
    Ok(())
}
