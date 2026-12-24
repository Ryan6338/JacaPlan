use anyhow::{Context, Result};
use jacaplan_core::{NetworkLayout, Plan};
use roxmltree::Node;
use std::{collections::BTreeSet, fmt::Write};

const METADATA: &str = "jacaplan-network-layout";

pub(super) fn read(root: Node<'_, '_>, plan: &mut Plan) -> Result<()> {
    let Some(entry) =
        super::singleton_instruction(root, METADATA, "Duplicate JacaPlan Network layout")?
    else {
        return Ok(());
    };
    let mut layout: NetworkLayout =
        serde_json::from_str(entry.value.context("Missing JacaPlan Network layout")?)
            .context("Invalid JacaPlan Network layout")?;
    let tasks: BTreeSet<_> = plan.tasks.iter().map(|task| task.id).collect();
    layout.positions.retain(|task, _| tasks.contains(task));
    layout
        .routes
        .retain(|route| tasks.contains(&route.source) && tasks.contains(&route.target));
    layout
        .collapsed_summaries
        .retain(|task| tasks.contains(task));
    layout
        .card_templates
        .overrides
        .retain(|task, _| tasks.contains(task));
    plan.network_layout = layout;
    Ok(())
}

pub(super) fn write(xml: &mut String, layout: &NetworkLayout) -> Result<()> {
    if !layout.is_default() {
        let data = serde_json::to_string(layout)?.replace("?>", r"\u003f>");
        writeln!(xml, "<?{METADATA} {data}?>")?;
    }
    Ok(())
}
