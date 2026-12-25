//! Convert only the saved purchase data. The current BOM determines task
//! identities and outline, but its current prices and quantities are not budgets.
use anyhow::{Context, Result, ensure};
use chrono::NaiveTime;
use jacaplan_core::{
    BaselineAmount, BaselineFixedCost, BaselinePeriod, BaselineTask, BaselineUsage, DurationBasis,
    MAX_MONEY, Plan, TaskId, WorkDuration, baseline_name, report::ReportCostScope,
};
use std::collections::{BTreeMap, BTreeSet};

/// When the user leaves the export option off, remove only the purchase
/// share of the project totals. The saved plan remains inclusive.
pub(in crate::mspdi) fn omit(copy: &mut Plan) -> Result<()> {
    for saved in copy
        .baseline
        .iter_mut()
        .chain(copy.numbered_baselines.values_mut())
    {
        if saved.procurement.is_some() {
            saved.usage = saved
                .project_cost_usage(ReportCostScope::ExcludingProcurement)
                .context("Inconsistent purchase costs in project baseline")?;
            saved.procurement = None;
            if saved.tasks.is_empty() {
                saved.finish = None;
            }
        }
    }
    Ok(())
}

pub(in crate::mspdi) fn merge(
    source: &Plan,
    copy: &mut Plan,
    omissions: &mut BTreeSet<String>,
) -> Result<()> {
    let book = &source.procurement;
    let projected = &copy.tasks[source.tasks.len()..];
    for (slot, saved) in source.baselines() {
        let Some(budget) = &saved.procurement else {
            continue;
        };
        let target = if slot == 0 {
            copy.baseline.as_mut()
        } else {
            copy.numbered_baselines.get_mut(&slot)
        }
        .context("Missing task baseline in export copy")?;
        let label = baseline_name(slot);
        // The project already contains the budget. Only materialize its detail.
        target.procurement = None;
        if book.is_empty() {
            omissions.insert(format!("{label} includes historical purchases in the project total only. No purchase tasks remain."));
            continue;
        }
        let (root, tasks) = projected
            .split_first()
            .context("Missing Procurement summary")?;
        let mut total = blank_row();
        total.usage = saved
            .project_cost_usage(ReportCostScope::Procurement)
            .context("Missing procurement budget")?;

        if budget.purchases.is_empty() {
            omissions.insert(format!("{label} has no saved per-item dates. Daily purchase costs are included on the Procurement and project summaries."));
        }
        let costs = budget.project_costs(book);
        let mut parents: Vec<TaskId> = Vec::new();
        let mut summaries = BTreeMap::new();
        let mut assigned = 0u128;
        for (index, (item, task)) in book.items().iter().zip(tasks).enumerate() {
            parents.truncate(item.depth);
            if book.is_summary(index) {
                parents.push(task.id);
                continue;
            }
            let Some(&cost) = costs.get(&item.id) else {
                continue;
            };
            ensure!(
                cost <= u128::from(MAX_MONEY),
                "{label} fixed cost for {} exceeds the supported range",
                item.details.name
            );
            let mut row = blank_row();
            row.usage.cost = cost;
            if let Some(purchase) = budget.purchases.get(&item.id) {
                row.start = Some(purchase.start);
                row.finish = Some(purchase.finish);
                row.duration = purchase.duration.length;
                row.duration_basis = purchase.duration.basis;
                if cost > 0 {
                    let day = purchase.cost_date;
                    row.usage.periods.push(BaselinePeriod {
                        start: day.and_time(NaiveTime::MIN),
                        finish: day
                            .succ_opt()
                            .context("Purchase date is out of range")?
                            .and_time(NaiveTime::MIN),
                        unit: Some(2),
                        amount: BaselineAmount::Cost(cost),
                    });
                }
            } else if cost == 0 {
                continue;
            }
            if cost > 0 {
                target.fixed_costs.insert(
                    task.id,
                    BaselineFixedCost {
                        cents: cost as u64,
                        accrual: None,
                        periods: row.usage.periods.clone(),
                    },
                );
            }
            assigned = assigned
                .checked_add(cost)
                .context("Purchase baseline cost overflow")?;
            include_dates(&mut total, &row);
            for &parent in &parents {
                let summary = summaries.entry(parent).or_insert_with(blank_row);
                include_dates(summary, &row);
                summary.usage.cost += cost;
                summary.usage.periods.extend_from_slice(&row.usage.periods);
            }
            target.tasks.insert(task.id, row);
        }
        for (id, mut row) in summaries {
            combine_periods(&mut row.usage)?;
            target.tasks.insert(id, row);
        }
        if assigned != total.usage.cost {
            omissions.insert(format!("{label} includes historical purchases that could not be matched to current tasks. Their costs remain in the Procurement and project totals."));
        }
        if total.usage.cost > 0 || total.finish.is_some() {
            target.finish = target.finish.max(total.finish);
            target.tasks.insert(root.id, total);
        }
    }
    Ok(())
}

fn blank_row() -> BaselineTask {
    BaselineTask {
        start: None,
        finish: None,
        duration: WorkDuration::ZERO,
        duration_basis: DurationBasis::Working,
        usage: BaselineUsage::default(),
        splits: Vec::new(),
        cost_curve: None,
    }
}

fn include_dates(summary: &mut BaselineTask, row: &BaselineTask) {
    if let (Some(start), Some(finish)) = (row.start, row.finish) {
        let first = summary.start.map_or(start, |at| at.min(start));
        let last = summary.finish.map_or(finish, |at| at.max(finish));
        summary.start = Some(first);
        summary.finish = Some(last);
        summary.duration = WorkDuration::from_minutes((last - first).num_minutes() as u64);
        summary.duration_basis = DurationBasis::Elapsed;
    }
}

// Avoid duplicate timephased entries when several purchases and/or ordinary
// tasks have a cost on the same day. Keep existing work buckets intact.
fn combine_periods(usage: &mut BaselineUsage) -> Result<()> {
    let mut costs = BTreeMap::<_, u128>::new();
    let mut periods = Vec::new();
    for period in usage.periods.drain(..) {
        if let BaselineAmount::Cost(cost) = period.amount {
            let value = costs
                .entry((period.start, period.finish, period.unit))
                .or_default();
            *value = value
                .checked_add(cost)
                .context("Baseline period cost overflow")?;
        } else {
            periods.push(period);
        }
    }
    periods.extend(
        costs
            .into_iter()
            .map(|((start, finish, unit), cost)| BaselinePeriod {
                start,
                finish,
                unit,
                amount: BaselineAmount::Cost(cost),
            }),
    );
    periods.sort_unstable();
    usage.periods = periods;
    Ok(())
}
