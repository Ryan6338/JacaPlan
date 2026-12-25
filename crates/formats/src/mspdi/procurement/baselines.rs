use anyhow::{Context, Result};
use jacaplan_core::{Plan, report::ReportCostScope};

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
