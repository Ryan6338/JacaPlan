//! Project a bill of materials onto ordinary tasks only in the exchange copy.
//! Reuse the scheduler and the normal MSPDI writer so dates, costs, calendars
//! and task IDs are handled exactly as for a hand-entered schedule.
pub(super) mod baselines;

use anyhow::{Context, Result, ensure};
use chrono::NaiveTime;
use jacaplan_core::{
    Accrual, ConstraintKind, CustomField, CustomValue, DateConstraint, DurationBasis, FieldKind,
    FieldScope, FixedCost, MAX_DEPTH, MAX_MONEY, MAX_TASKS, Plan, Schedule, SchedulePlacement,
    Task, TaskComment, TaskDuration, TaskId, TaskRules, WorkDuration,
    procurement::{Details, Item},
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn project(source: &Plan, schedule: &Schedule) -> Result<Plan> {
    let book = &source.procurement;
    ensure!(
        source.tasks.len() + book.items().len() < MAX_TASKS,
        "Adding the Procurement summary and purchases would exceed the limit of {MAX_TASKS} tasks"
    );
    let mut copy = source.clone();
    copy.procurement = Default::default();

    let mut costs = BTreeMap::new();
    book.visit_project_costs(|item, price| {
        costs.insert(item.id, price.cents);
        Ok(())
    })?;
    let indices: BTreeMap<_, _> = source
        .tasks
        .iter()
        .enumerate()
        .map(|(row, task)| (task.id, row))
        .collect();
    let external: BTreeSet<_> = source
        .external_links
        .entries
        .iter()
        .map(|row| row.link.predecessor.task)
        .collect();
    let mut next_id = || -> Result<TaskId> {
        while copy.next_id < i32::MAX as u32 {
            let id = TaskId(copy.next_id);
            copy.next_id += 1;
            if !external.contains(&id) {
                return Ok(id);
            }
        }
        anyhow::bail!("No available Project task UID for procurement")
    };
    copy.tasks.push(Task {
        id: next_id()?,
        name: "Procurement".into(),
        depth: 0,
        duration: WorkDuration::DAY,
        duration_basis: DurationBasis::Working,
        predecessors: Vec::new(),
    });
    let mut ancestors: Vec<&Item> = Vec::new();
    let mut link_count = 0;
    let mut deliveries = vec![None; source.tasks.len()];
    for (row, item) in book.items().iter().enumerate() {
        ancestors.truncate(item.depth);
        ancestors.push(item);
        let details = &item.details;
        let id = next_id()?;
        let summary = book.is_summary(row);
        ensure!(
            item.depth < MAX_DEPTH,
            "BOM item {} is too deeply nested for the Procurement summary",
            details.name
        );
        let mut task = Task {
            id,
            name: details.name.clone(),
            depth: item.depth + 1,
            duration: WorkDuration::DAY,
            duration_basis: DurationBasis::Working,
            predecessors: Vec::new(),
        };
        let notes = notes(details, &schedule.procurement.bom_numbers[row], summary);
        ensure!(
            super::xml_text(&notes),
            "BOM item {} contains text XML cannot represent",
            details.name
        );
        copy.comments.insert(
            id,
            TaskComment {
                text: notes,
                ..Default::default()
            },
        );
        if !summary {
            // Links on an assembly apply to every leaf. A shared part still
            // has just one task, even if several consumers require it.
            let releases: BTreeSet<_> = ancestors
                .iter()
                .flat_map(|a| &a.details.predecessors)
                .copied()
                .collect();
            let consumers: BTreeSet<_> = ancestors
                .iter()
                .flat_map(|a| &a.details.required_by)
                .copied()
                .collect();
            link_count += releases.len() + consumers.len();
            ensure!(
                link_count <= 100_000,
                "Too many procurement links for Schedule XML"
            );
            let released = releases
                .iter()
                .any(|id| schedule.rows[indices[id]].scheduled);
            task.predecessors.extend(releases);
            for consumer in consumers {
                let index = indices[&consumer];
                copy.tasks[index].predecessors.push(id);
                deliveries[index] =
                    deliveries[index].max(Some(schedule.procurement.available[&item.id]));
            }

            let cost = costs[&item.id];
            ensure!(
                cost <= u128::from(MAX_MONEY),
                "Total price for {} exceeds the supported task fixed cost",
                details.name
            );
            let mut rules = TaskRules {
                fixed_cost: FixedCost {
                    cents: cost as u64,
                    accrual: Accrual::Finish,
                },
                ..Default::default()
            };
            if let Some(date) = details.received_date {
                // An actual receipt supersedes the estimated duration. With
                // no order date, represent only the known receipt milestone.
                let finish = date.and_time(NaiveTime::MIN);
                let start = details
                    .ordered_date
                    .unwrap_or(date)
                    .and_time(NaiveTime::MIN);
                task.duration = WorkDuration::from_minutes((finish - start).num_minutes() as u64);
                task.duration_basis = DurationBasis::Elapsed;
                let planning = &mut copy.resources.tasks.entry(id).or_default().planning;
                planning.actual_start = Some(start);
                planning.actual_finish = Some(finish);
                planning.percent_complete = Some(100);
            } else {
                task.duration = details.lead_time.length;
                task.duration_basis = details.lead_time.basis;
                rules.estimated = details.lead_time.estimated == Some(true);
                rules.constraint = order_start(source, details, released)?;
                if source.finish_anchor.is_some() && rules.constraint.is_none() {
                    // Even on backward schedules, the lead clock starts on release.
                    rules.placement = SchedulePlacement::AsSoonAsPossible;
                }
            }
            copy.task_rules.insert(id, rules);
        }
        copy.tasks.push(task);
    }

    // A first explicit FS link can otherwise pull a task before the
    // project start, or move a milestone outside its original working shift.
    for (index, delivery) in deliveries.into_iter().enumerate() {
        let Some(delivery) = delivery else { continue };
        let task = &source.tasks[index];
        let timing = &schedule.rows[index];
        if task.predecessors.is_empty()
            && timing.scheduled
            && delivery < timing.start
            && (delivery.date < source.start
                || task.duration.is_zero()
                || !task.duration_basis.is_working())
            && source.finish_anchor.is_none()
            && source.manual_schedule(task.id).is_none()
            && source.constraint(task.id).is_none()
            && source.placement(task.id) == SchedulePlacement::ProjectDefault
        {
            copy.task_rules.entry(task.id).or_default().constraint = Some(DateConstraint {
                kind: ConstraintKind::StartNoEarlier,
                at: timing.start.datetime(),
            });
        }
    }

    let first = source.tasks.len() + 1;
    add_field(&mut copy, first, book, "Supplier", FieldKind::Text, |d| {
        CustomValue::Text(d.supplier.clone())
    });
    add_field(
        &mut copy,
        first,
        book,
        "Part number",
        FieldKind::Text,
        |d| CustomValue::Text(d.part_number.clone()),
    );
    add_field(
        &mut copy,
        first,
        book,
        "Lead time",
        FieldKind::Duration,
        |d| {
            CustomValue::Duration(TaskDuration {
                estimated: None,
                ..d.lead_time
            })
        },
    );
    Ok(copy)
}

// A dated purchase overrides the release forecast. An elapsed wait without
// a release begins at midnight. Positive working durations start on shift.
fn order_start(plan: &Plan, d: &Details, released: bool) -> Result<Option<DateConstraint>> {
    let working = d.lead_time.basis.is_working() && !d.lead_time.length.is_zero();
    let Some(mut date) = d.ordered_date.or(d.planned_date).or_else(|| {
        (!released && (!working || plan.finish_anchor.is_some())).then_some(plan.start)
    }) else {
        return Ok(None);
    };
    let mut at = date.and_time(NaiveTime::MIN);
    if working {
        loop {
            if let Some(shift) = plan.project_shifts(date).first() {
                at = date.and_time(NaiveTime::MIN) + chrono::Duration::minutes(shift.start.into());
                break;
            }
            date = date.succ_opt().context("No working day for purchase")?;
        }
    }
    Ok(Some(DateConstraint {
        kind: ConstraintKind::MustStart,
        at,
    }))
}

// Do not repurpose user fields. Notes also carry the values when slots run
// out or text exceeds Project's limit for a custom field.
fn add_field(
    copy: &mut Plan,
    first: usize,
    book: &jacaplan_core::procurement::Book,
    name: &str,
    kind: FieldKind,
    value: impl Fn(&Details) -> CustomValue,
) {
    let Some(slot) = copy.available_custom_field(FieldScope::Task, kind) else {
        return;
    };
    if copy
        .custom_fields_for(FieldScope::Task)
        .any(|(_, field)| field.definition.name.eq_ignore_ascii_case(name))
    {
        return;
    }
    let mut field = CustomField::default();
    field.definition.name = name.into();
    for (index, (item, task)) in book.items().iter().zip(&copy.tasks[first..]).enumerate() {
        if kind == FieldKind::Duration && book.is_summary(index) {
            continue;
        }
        let value = value(&item.details);
        if value.valid_for(kind) {
            field.values.insert(task.id.0, value);
        }
    }
    if !field.values.is_empty() {
        copy.custom_fields.insert(slot, field);
    }
}

fn notes(d: &Details, number: &str, summary: bool) -> String {
    let mut lines = vec![format!("BOM {number} · Quantity {}", d.quantity)];
    for (label, value) in [("Supplier", &d.supplier), ("Part number", &d.part_number)] {
        if !value.trim().is_empty() {
            lines.push(format!("{label} {value}"));
        }
    }
    if !summary {
        lines.push(format!("Lead time {}", d.lead_time));
        let estimate = if d.price_estimated { "?" } else { "" };
        lines.push(format!(
            "Unit price {}{estimate}",
            jacaplan_core::display_minor_units(d.price_cents.into())
        ));
        for (label, date) in [
            ("Planned", d.planned_date),
            ("Ordered", d.ordered_date),
            ("Received", d.received_date),
        ] {
            if let Some(date) = date {
                lines.push(format!("{label} {date}"));
            }
        }
    }
    lines.join("\n")
}

pub(super) fn verify(source: &Plan, before: &Schedule, after: &Schedule) -> Result<()> {
    for (old, new) in before.rows.iter().zip(&after.rows) {
        ensure!(
            old.scheduled == new.scheduled
                && (!old.scheduled || (old.start, old.finish) == (new.start, new.finish)),
            "Exporting procurement as tasks would change the dates of task #{}",
            old.task
        );
    }
    for (item, row) in source
        .procurement
        .items()
        .iter()
        .zip(&after.rows[source.tasks.len() + 1..])
    {
        ensure!(
            row.finish == before.procurement.available[&item.id],
            "Exporting procurement as tasks would change the availability of {}",
            item.details.name
        );
    }
    ensure!(
        after.resources.total_cost == before.project_cost(),
        "Exporting procurement as tasks would change the total project cost"
    );
    Ok(())
}
