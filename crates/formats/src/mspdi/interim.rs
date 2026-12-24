use super::{Element, children, element, parse_datetime, planning, value};
use anyhow::{Context, Result, ensure};
use chrono::NaiveDate;
use jacaplan_core::{InterimDates, InterimPlan, MAX_INTERIM_SLOT, Plan, TaskId, interim_name};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

const CAPTURE_DATE: &str = "jacaplan-interim-date";
// PjField IDs for task Start1 through Start10. Each paired Finish field has the next ID.
const START_FIELDS: [u32; MAX_INTERIM_SLOT as usize] = [
    188743732, 188743735, 188743738, 188743741, 188743744, 188743962, 188743964, 188743966,
    188743968, 188743970,
];

fn valid_slot(number: &str) -> Result<u8> {
    let slot: u8 = number.parse().context("Invalid interim plan number")?;
    ensure!(
        (1..=MAX_INTERIM_SLOT).contains(&slot),
        "Expected an interim plan number from 1 to {MAX_INTERIM_SLOT}"
    );
    Ok(slot)
}

fn task_dates(plan: &Plan, node: Element<'_, '_>) -> Result<BTreeMap<u8, InterimDates>> {
    let mut rows = BTreeMap::<u8, InterimDates>::new();
    let mut fields = BTreeSet::new();
    for record in children(node, "ExtendedAttribute") {
        let Some(id) = value(record, "FieldID").and_then(|id| id.parse::<u32>().ok()) else {
            continue;
        };
        if plan
            .custom_fields
            .contains_key(&jacaplan_core::CustomFieldId(id))
        {
            continue;
        }
        let Some(index) = START_FIELDS
            .iter()
            .position(|&start| id == start || id == start + 1)
        else {
            continue;
        };
        let slot = index as u8 + 1;
        let Some(date) = value(record, "Value").filter(|s| !s.eq_ignore_ascii_case("NA")) else {
            continue;
        };
        let date = parse_datetime(date)
            .filter(|&date| planning::in_range(date))
            .with_context(|| format!("Invalid interim date {date} for {}", interim_name(slot)))?;
        ensure!(
            fields.insert(id),
            "Duplicate date field in {}",
            interim_name(slot)
        );
        let pair = rows.entry(slot).or_default();
        let field = if id == START_FIELDS[index] {
            &mut pair.start
        } else {
            &mut pair.finish
        };
        *field = Some(date);
    }
    Ok(rows)
}

pub(super) fn read(
    root: Element<'_, '_>,
    plan: &Plan,
    summary: Option<Element<'_, '_>>,
    task_nodes: &[Element<'_, '_>],
) -> Result<BTreeMap<u8, InterimPlan>> {
    let mut plans = BTreeMap::<u8, InterimPlan>::new();
    for pi in super::instructions(root, CAPTURE_DATE) {
        let text = pi.value.context("Missing interim plan capture date")?;
        let mut parts = text.split_whitespace();
        let slot = valid_slot(parts.next().context("Missing interim plan number")?)?;
        let date: NaiveDate = parts
            .next()
            .context("Missing interim plan capture date")?
            .parse()
            .context("Invalid interim plan capture date")?;
        ensure!(parts.next().is_none(), "Invalid interim plan capture date");
        ensure!(
            plans
                .entry(slot)
                .or_default()
                .saved_on
                .replace(date)
                .is_none(),
            "Duplicate interim plan capture date"
        );
    }
    if let Some(summary) = summary {
        for (slot, dates) in task_dates(plan, summary).context("Project summary")? {
            plans.entry(slot).or_default().project = dates;
        }
    }
    for (task, &node) in plan.tasks.iter().zip(task_nodes) {
        for (slot, dates) in task_dates(plan, node).with_context(|| format!("Task #{}", task.id))? {
            plans.entry(slot).or_default().tasks.insert(task.id, dates);
        }
    }
    Ok(plans)
}

pub(super) fn check_export(plan: &Plan, issues: &mut BTreeSet<String>) {
    let ids: BTreeSet<_> = plan.tasks.iter().map(|task| task.id).collect();
    for (&slot, interim) in &plan.interim_plans {
        let dates = interim.tasks.values().chain([&interim.project]);
        if interim.tasks.keys().any(|id| !ids.contains(id))
            || dates
                .flat_map(|dates| [dates.start, dates.finish])
                .flatten()
                .any(|date| !planning::in_range(date))
        {
            issues.insert(format!(
                "{} contains historical tasks or dates outside the Schedule XML range",
                interim_name(slot)
            ));
        }
    }
}

pub(super) fn write_capture_dates(xml: &mut String, plan: &Plan) {
    for (&slot, interim) in &plan.interim_plans {
        if let Some(date) = interim.saved_on {
            writeln!(xml, "<?{CAPTURE_DATE} {slot} {date}?>").unwrap();
        }
    }
}

pub(super) fn fields(plan: &Plan) -> impl Iterator<Item = (u32, String)> + '_ {
    plan.interim_plans.iter().flat_map(|(&slot, interim)| {
        let dates = interim.tasks.values().chain([&interim.project]);
        let start = dates.clone().any(|dates| dates.start.is_some());
        let finish = dates.clone().any(|dates| dates.finish.is_some());
        let id = START_FIELDS[usize::from(slot - 1)];
        [(start, id, "Start"), (finish, id + 1, "Finish")]
            .into_iter()
            .filter_map(move |(used, id, name)| used.then_some((id, format!("{name}{slot}"))))
    })
}

pub(super) fn write_task(xml: &mut String, plan: &Plan, task: TaskId) {
    for (&slot, interim) in &plan.interim_plans {
        let dates = if task.0 == 0 {
            Some(&interim.project)
        } else {
            interim.tasks.get(&task)
        };
        if let Some(dates) = dates {
            let id = START_FIELDS[usize::from(slot - 1)];
            for (id, at) in [(id, dates.start), (id + 1, dates.finish)] {
                if let Some(at) = at {
                    xml.push_str("      <ExtendedAttribute>\n");
                    element(xml, 8, "FieldID", id);
                    element(xml, 8, "Value", at.format("%Y-%m-%dT%H:%M:%S"));
                    xml.push_str("      </ExtendedAttribute>\n");
                }
            }
        }
    }
}
