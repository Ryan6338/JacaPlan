use super::{Element, flag};
use anyhow::{Context, Result};
use jacaplan_core::{Plan, RecurringTask, TaskId};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

const METADATA: &str = "jacaplan-recurring-tasks";

pub(super) fn read(
    root: Element<'_, '_>,
    plan: &mut Plan,
    task_nodes: &[Element<'_, '_>],
) -> Result<()> {
    if let Some(entry) =
        super::singleton_instruction(root, METADATA, "Duplicate JacaPlan recurring task metadata")?
    {
        plan.recurring_tasks = serde_json::from_str::<BTreeMap<TaskId, RecurringTask>>(
            entry.value.context("Missing recurring task data")?,
        )
        .context("Invalid JacaPlan recurring task data")?;
    }
    let members = plan.recurring_members();
    for (task, &node) in plan.tasks.iter().zip(task_nodes) {
        if flag(node, "Recurring") && !members.contains(&task.id) {
            plan.task_rules.entry(task.id).or_default().recurring = true;
        }
    }
    Ok(())
}

pub(super) fn write(xml: &mut String, plan: &Plan) -> Result<BTreeSet<TaskId>> {
    if !plan.recurring_tasks.is_empty() {
        let json = serde_json::to_string(&plan.recurring_tasks)?.replace("?>", "?\\u003e");
        writeln!(xml, "<?{METADATA} {json}?>").unwrap();
    }
    let mut members = plan.recurring_members();
    members.extend(
        plan.task_rules
            .iter()
            .filter_map(|(&task, rules)| rules.recurring.then_some(task)),
    );
    Ok(members)
}
