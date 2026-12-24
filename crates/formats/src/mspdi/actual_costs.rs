use super::{Element, children, element, rates, resources::AssignmentNodes, timephased, value};
use anyhow::{Context, Result, ensure};
use chrono::NaiveTime;
use jacaplan_core::{
    AssignmentActualCosts, AssignmentAmount, AssignmentTiming, CompletedActualCost, Plan,
    ResourceId, Schedule, Session, TaskId, WorkingTime,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

const METADATA: &str = "jacaplan-actual-cost-inputs";

#[derive(Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct CostInputs {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    dormant: BTreeMap<TaskId, BTreeMap<ResourceId, AssignmentActualCosts>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    undated: BTreeMap<TaskId, BTreeMap<ResourceId, u64>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    estimates: BTreeMap<TaskId, BTreeMap<ResourceId, u64>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    completed: BTreeMap<TaskId, BTreeMap<ResourceId, CompletedActualCost>>,
}

pub(super) fn remaining_estimate(node: Element<'_, '_>) -> Result<u64> {
    let remaining = if let Some(remaining) = rates::cost(node, "RemainingCost")? {
        remaining
    } else {
        rates::cost(node, "Cost")?
            .unwrap_or_default()
            .checked_sub(rates::cost(node, "ActualCost")?.unwrap_or_default())
            .context("Assignment actual cost exceeds its total cost")?
    };
    remaining
        .try_into()
        .context("Assignment remaining cost exceeds the supported amount")
}

pub(super) fn apply(
    root: Element<'_, '_>,
    plan: &mut Plan,
    nodes: &AssignmentNodes<'_, '_>,
) -> Result<()> {
    let inputs = if let Some(pi) =
        super::singleton_instruction(root, METADATA, "Duplicate JacaPlan actual cost inputs")?
    {
        serde_json::from_str::<CostInputs>(pi.value.context("Missing actual cost input data")?)
            .context("Invalid JacaPlan actual cost inputs")?
    } else {
        CostInputs::default()
    };
    for (task, estimates) in inputs.estimates {
        for (resource, amount) in estimates {
            ensure!(
                plan.resources.manual_actual_costs
                    || inputs
                        .completed
                        .get(&task)
                        .is_some_and(|rows| rows.contains_key(&resource)),
                "Stored estimates require manually entered actual costs"
            );
            let row = plan
                .resources
                .tasks
                .get_mut(&task)
                .and_then(|settings| settings.assignments.get_mut(&resource))
                .context("A stored cost estimate has no assignment")?;
            ensure!(
                matches!(row, AssignmentAmount::Cost(_)),
                "Stored estimate requires a cost resource"
            );
            *row = AssignmentAmount::Cost(amount);
        }
    }
    for (task, overrides) in inputs.completed {
        for (resource, cost) in overrides {
            ensure!(
                nodes.contains_key(&(resource, task)),
                "Stored actual cost overrides have no assignment"
            );
            plan.resources
                .tasks
                .get_mut(&task)
                .unwrap()
                .planning
                .assignments
                .entry(resource)
                .or_default()
                .completed_actual_cost = Some(cost);
        }
    }
    for (task, costs) in inputs.dormant {
        ensure!(
            !plan.resources.manual_actual_costs,
            "Dormant costs require automatic actual costs"
        );
        for (resource, amounts) in costs {
            ensure!(
                nodes.contains_key(&(resource, task)),
                "Stored actual costs have no assignment"
            );
            plan.resources
                .tasks
                .get_mut(&task)
                .unwrap()
                .planning
                .assignments
                .entry(resource)
                .or_default()
                .actual_costs = Some(amounts);
        }
    }
    if !plan.resources.manual_actual_costs {
        ensure!(
            inputs.undated.is_empty(),
            "Undated entries require manual actual costs"
        );
        return Ok(());
    }
    ensure!(
        inputs.undated.iter().all(|(&task, rows)| {
            rows.keys()
                .all(|&resource| nodes.contains_key(&(resource, task)))
        }),
        "An undated actual cost has no assignment"
    );

    let calendar = WorkingTime::new(plan)?;
    let mut updates = Vec::new();
    for (&(resource, task), &node) in nodes {
        let parse = || -> Result<AssignmentActualCosts> {
            let total = rates::cost(node, "ActualCost")?
                .map(u64::try_from)
                .transpose()?;
            let overtime = rates::cost(node, "ActualOvertimeCost")?
                .map(u64::try_from)
                .transpose()?
                .unwrap_or_default();
            let undated = inputs
                .undated
                .get(&task)
                .and_then(|rows| rows.get(&resource))
                .copied();
            if has_cost_periods(node) {
                let dated_total = if let (Some(total), Some(undated)) = (total, undated) {
                    Some(
                        total
                            .checked_sub(undated)
                            .context("Undated cost exceeds assignment ActualCost")?,
                    )
                } else {
                    total
                };
                let by_date =
                    timephased::dated_actual_costs(node, &calendar, task, resource, dated_total)?;
                Ok(AssignmentActualCosts {
                    by_date,
                    undated: undated.unwrap_or_default(),
                    overtime,
                })
            } else {
                Ok(AssignmentActualCosts {
                    undated: total.or(undated).unwrap_or_default(),
                    overtime,
                    ..Default::default()
                })
            }
        };
        let amounts = parse()
            .with_context(|| format!("Actual costs for task #{task}, resource #{resource}"))?;
        if amounts != AssignmentActualCosts::default() {
            updates.push((task, resource, amounts));
        }
    }
    for (task, resource, costs) in updates {
        plan.resources
            .tasks
            .get_mut(&task)
            .unwrap()
            .planning
            .assignments
            .entry(resource)
            .or_default()
            .actual_costs = Some(costs);
    }
    Ok(())
}

fn has_cost_periods(node: Element<'_, '_>) -> bool {
    children(node, "TimephasedData").any(|period| value(period, "Type") == Some("6"))
}

pub(super) fn apply_completed(
    session: Session,
    nodes: &AssignmentNodes<'_, '_>,
) -> Result<Session> {
    let plan = session.plan();
    let schedule = session.schedule();
    if plan.resources.manual_actual_costs {
        return Ok(session);
    }
    let mut periods: BTreeSet<_> = nodes
        .iter()
        .filter_map(|(&key, &node)| has_cost_periods(node).then_some(key))
        .collect();
    let calendar = (!periods.is_empty())
        .then(|| WorkingTime::new(plan))
        .transpose()?;
    let mut inferred = Vec::new();
    for row in schedule
        .resources
        .assignments
        .values()
        .flatten()
        .filter(|row| row.completed)
    {
        let (resource, task) = (row.resource, row.task);
        let node = nodes[&(resource, task)];
        let stored = plan.resources.tasks[&task]
            .planning
            .assignments
            .get(&resource)
            .and_then(|details| details.completed_actual_cost.as_ref());
        let total = rates::cost(node, "ActualCost")?;
        let overtime = rates::cost(node, "ActualOvertimeCost")?;
        if periods.remove(&(resource, task)) {
            let original = match stored {
                Some(CompletedActualCost::Timephased(costs)) => Some(costs),
                Some(CompletedActualCost::Total { .. }) => {
                    anyhow::bail!(
                        "Task #{task}, resource #{resource}: actual cost periods differ from the saved total override"
                    )
                }
                None => None,
            };
            let undated = original.map_or(0, |costs| costs.undated);
            let dated_total = total
                .map(u64::try_from)
                .transpose()?
                .map(|total| {
                    total
                        .checked_sub(undated)
                        .context("Undated cost exceeds assignment ActualCost")
                })
                .transpose()?;
            let by_date = timephased::dated_actual_costs(
                node,
                calendar.as_ref().unwrap(),
                task,
                resource,
                dated_total,
            )
            .with_context(|| {
                format!("Actual cost periods for task #{task}, resource #{resource}")
            })?;
            let mut costs = AssignmentActualCosts {
                by_date,
                undated,
                overtime: 0,
            };
            let cents = costs
                .total()
                .context("Assignment actual cost exceeds the supported amount")?;
            costs.overtime = overtime
                .map(u64::try_from)
                .transpose()?
                .unwrap_or(row.actual_overtime_cost.min(u128::from(cents)) as u64);
            if let Some(original) = original {
                ensure!(
                    *original == costs,
                    "Task #{task}, resource #{resource}: actual cost periods differ from the saved override"
                );
            } else {
                inferred.push((task, resource, CompletedActualCost::Timephased(costs)));
            }
        } else if let Some(CompletedActualCost::Timephased(costs)) = stored {
            ensure!(
                costs.by_date.is_empty(),
                "Task #{task}, resource #{resource}: missing actual cost periods for the saved override"
            );
        } else if stored.is_none()
            && (total.is_some_and(|cents| cents != row.actual_cost)
                || overtime.is_some_and(|cents| cents != row.actual_overtime_cost))
        {
            let cents = total.unwrap_or(row.actual_cost).try_into()?;
            inferred.push((
                task,
                resource,
                CompletedActualCost::Total {
                    cents,
                    overtime_cents: overtime.map(u64::try_from).transpose()?,
                },
            ));
        }
    }
    if let Some(&(resource, task)) = periods.first() {
        anyhow::bail!(
            "Task #{task}, resource #{resource}: actual cost periods on unfinished assignments require manual actual costs"
        );
    }
    if inferred.is_empty() {
        return Ok(session);
    }
    let mut plan = session.into_plan();
    for (task, resource, cost) in inferred {
        plan.resources
            .tasks
            .get_mut(&task)
            .unwrap()
            .planning
            .assignments
            .entry(resource)
            .or_default()
            .completed_actual_cost = Some(cost);
    }
    Ok(Session::new(plan)?)
}

pub(super) fn verify(
    node: Element<'_, '_>,
    row: &AssignmentTiming,
    label: &str,
    issues: &mut BTreeSet<String>,
) -> Result<()> {
    for (field, cost) in [
        ("ActualCost", row.actual_cost),
        ("RemainingCost", row.cost.saturating_sub(row.actual_cost)),
        ("ActualOvertimeCost", row.actual_overtime_cost),
    ] {
        if rates::cost(node, field)?.is_some_and(|amount| amount != cost) {
            issues.insert(format!(
                "{label}: source {field} differs from recalculated cost"
            ));
        }
    }
    Ok(())
}

pub(super) fn verify_export(plan: &Plan, imported: &Plan) -> Result<()> {
    fn postings(
        plan: &Plan,
    ) -> impl Iterator<
        Item = (
            TaskId,
            ResourceId,
            Option<&AssignmentActualCosts>,
            Option<&CompletedActualCost>,
        ),
    > {
        plan.resources.tasks.iter().flat_map(|(&task, settings)| {
            settings
                .planning
                .assignments
                .iter()
                .filter_map(move |(&resource, details)| {
                    let actual = details.actual_costs.as_ref();
                    let completed = details.completed_actual_cost.as_ref();
                    (actual.is_some() || completed.is_some())
                        .then_some((task, resource, actual, completed))
                })
        })
    }
    ensure!(
        plan.resources.manual_actual_costs == imported.resources.manual_actual_costs
            && postings(plan).eq(postings(imported)),
        "Schedule XML could not preserve the assignment actual cost inputs"
    );
    Ok(())
}

pub(super) fn write_metadata(xml: &mut String, plan: &Plan, schedule: &Schedule) -> Result<()> {
    let mut inputs = CostInputs::default();
    for (&task, settings) in &plan.resources.tasks {
        for (&resource, details) in &settings.planning.assignments {
            if let Some(cost) = &details.completed_actual_cost {
                inputs
                    .completed
                    .entry(task)
                    .or_default()
                    .insert(resource, cost.clone());
            }
            let Some(costs) = &details.actual_costs else {
                continue;
            };
            if !plan.resources.manual_actual_costs {
                inputs
                    .dormant
                    .entry(task)
                    .or_default()
                    .insert(resource, costs.clone());
            } else if costs.undated != 0 && !costs.by_date.is_empty() {
                inputs
                    .undated
                    .entry(task)
                    .or_default()
                    .insert(resource, costs.undated);
            }
        }
    }
    for row in schedule.resources.assignments.values().flatten() {
        let estimated = if plan.resources.manual_actual_costs {
            Some(row.cost.saturating_sub(row.actual_cost))
        } else if row.completed
            && inputs
                .completed
                .get(&row.task)
                .is_some_and(|rows| rows.contains_key(&row.resource))
        {
            Some(row.cost)
        } else {
            None
        };
        if let AssignmentAmount::Cost(value) =
            plan.resources.tasks[&row.task].assignments[&row.resource]
            && estimated.is_some_and(|estimate| u128::from(value) != estimate)
        {
            inputs
                .estimates
                .entry(row.task)
                .or_default()
                .insert(row.resource, value);
        }
    }
    if inputs != CostInputs::default() {
        let data = serde_json::to_string(&inputs)?;
        writeln!(xml, "<?{METADATA} {data}?>").unwrap();
    }
    Ok(())
}

pub(super) fn write_periods(xml: &mut String, id: usize, costs: &AssignmentActualCosts) {
    for (&date, &amount) in &costs.by_date {
        let start = date.and_time(NaiveTime::MIN);
        let finish = date
            .succ_opt()
            .filter(|day| super::is_project_date(*day))
            .map_or_else(
                || date.and_hms_opt(23, 59, 0).unwrap(),
                |next| next.and_time(NaiveTime::MIN),
            );
        xml.push_str("      <TimephasedData>\n");
        element(xml, 8, "Type", 6);
        element(xml, 8, "UID", id);
        element(xml, 8, "Start", start.format("%Y-%m-%dT%H:%M:%S"));
        element(xml, 8, "Finish", finish.format("%Y-%m-%dT%H:%M:%S"));
        element(xml, 8, "Unit", 2);
        element(xml, 8, "Value", amount);
        xml.push_str("      </TimephasedData>\n");
    }
}
