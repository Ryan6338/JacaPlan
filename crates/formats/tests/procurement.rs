mod support;

use jacaplan_core::{
    Command, ConstraintKind, DurationBasis, FieldKind, FieldScope, Plan, Schedule, Session, TaskId,
    WorkDuration,
    procurement::{Details, Edit, ItemId},
};
use jacaplan_formats::mspdi::{self, ExportOptions};

const WITHOUT_PURCHASES: ExportOptions = ExportOptions {
    procurement_as_tasks: false,
};

fn part(name: &str, lead: &str, release: &[u32], requires: &[u32]) -> Details {
    Details {
        name: name.into(),
        part_number: "A<12>".into(),
        supplier: "Nuts & Bolts".into(),
        quantity: 2,
        price_cents: 1_250,
        price_estimated: false,
        planned_date: None,
        ordered_date: None,
        received_date: None,
        lead_time: lead.parse().unwrap(),
        predecessors: release.iter().copied().map(TaskId).collect(),
        required_by: requires.iter().copied().map(TaskId).collect(),
    }
}

fn add(s: &mut Session, parent: Option<u32>, details: Details) {
    let edit = match parent {
        Some(parent) => Edit::AddComponent {
            parent: ItemId(parent),
            details,
        },
        None => Edit::Add {
            after: None,
            details,
        },
    };
    s.execute(Command::Procurement(edit)).unwrap();
}

fn projected(plan: &Plan) -> Plan {
    let reviewed = mspdi::review_export(plan).unwrap();
    assert!(
        !reviewed
            .omissions
            .iter()
            .any(|s| s.contains("automatic lead-time links"))
    );
    mspdi::parse(&reviewed.value).unwrap()
}

#[test]
fn default_export_keeps_the_release_wait_and_every_consumer() {
    let mut session = support::sample();
    assert_eq!(
        mspdi::review_export(session.plan()).unwrap().value,
        mspdi::export(session.plan()).unwrap()
    );
    add(
        &mut session,
        None,
        part("Bearing & seal", "1d", &[2], &[3, 5]),
    );
    let original = session.plan().clone();
    let ordinary = mspdi::review_export_with_options(&original, WITHOUT_PURCHASES).unwrap();
    assert!(
        ordinary
            .omissions
            .iter()
            .any(|s| s.contains("automatic lead-time links"))
    );
    assert!(!ordinary.value.contains("Bearing"));
    let reviewed = mspdi::review_export(session.plan()).unwrap();
    assert_eq!(mspdi::export(session.plan()).unwrap(), reviewed.value);
    assert_eq!(session.plan(), &original);
    assert!(reviewed.value.contains("<Name>Bearing &amp; seal</Name>"));
    assert!(reviewed.value.contains("<FixedCost>2500</FixedCost>"));
    let copy = mspdi::parse(&reviewed.value).unwrap();
    assert!(copy.procurement.is_empty());
    assert_eq!(copy.tasks.len(), 9);
    assert!(copy.is_summary(7));
    let purchase = &copy.tasks[8];
    assert_eq!(purchase.predecessors, [TaskId(2)]);
    assert_eq!(purchase.duration, WorkDuration::DAY);
    assert_eq!(purchase.duration_basis, DurationBasis::Working);
    assert_eq!(copy.tasks[2].predecessors, [TaskId(2), purchase.id]);
    assert_eq!(copy.tasks[4].predecessors, [purchase.id]);
    assert_eq!(copy.fixed_cost(purchase.id).cents, 2500);
    let schedule = Schedule::calculate(&copy).unwrap();
    assert_eq!(schedule.rows[2].start.date.to_string(), "2026-01-14");
    assert_eq!(schedule.finish, session.schedule().finish);
    assert_eq!(schedule.resources.total_cost, 2500);
    let mut edited = copy;
    edited.tasks[1].duration = WorkDuration::from_minutes(960);
    assert_eq!(
        Schedule::calculate(&edited).unwrap().rows[2]
            .start
            .date
            .to_string(),
        "2026-01-15"
    );
}

#[test]
fn nested_assemblies_roll_up_quantities_and_inherit_links_once() {
    let mut s = support::sample();
    add(&mut s, None, part("Chassis", "0d", &[2], &[3]));
    add(&mut s, Some(1), part("Axle", "0d", &[], &[3]));
    let mut bearing = part("Bearing", "2ed", &[2], &[3, 5]);
    bearing.quantity = 3;
    bearing.lead_time.estimated = Some(true);
    add(&mut s, Some(2), bearing);
    add(&mut s, Some(1), part("Wheel", "3d", &[], &[]));
    s.execute(Command::CaptureBaseline(s.plan().start)).unwrap();
    let review = mspdi::review_export(s.plan()).unwrap();
    assert!(
        !review
            .omissions
            .iter()
            .any(|s| s.contains("Procurement baselines"))
    );
    let copy = mspdi::parse(&review.value).unwrap();
    let schedule = Schedule::calculate(&copy).unwrap();
    let baseline = copy.baseline_at(0).unwrap();
    assert!(baseline.procurement.is_none());
    assert_eq!(baseline.usage.cost, 20_000);
    assert_eq!(baseline.tasks[&copy.tasks[10].id].usage.cost, 15_000);
    assert_eq!(baseline.tasks[&copy.tasks[11].id].usage.cost, 5_000);
    assert!(s.plan().baseline.as_ref().unwrap().procurement.is_some());
    for index in 7..=9 {
        assert!(copy.is_summary(index));
        assert_eq!(copy.fixed_cost(copy.tasks[index].id).cents, 0);
    }
    let bearing = &copy.tasks[10];
    let wheel = &copy.tasks[11];
    assert_eq!(bearing.depth, 3);
    assert_eq!(bearing.duration_basis, DurationBasis::Elapsed);
    assert_eq!(bearing.duration.minutes(), 2880);
    assert!(schedule.rows[10].estimated);
    assert_eq!(bearing.predecessors, [TaskId(2)]);
    assert_eq!(wheel.predecessors, [TaskId(2)]);
    assert_eq!(
        copy.tasks[2].predecessors,
        [TaskId(2), bearing.id, wheel.id]
    );
    assert_eq!(copy.tasks[4].predecessors, [bearing.id]);
    assert_eq!(copy.fixed_cost(bearing.id).cents, 15_000);
    assert_eq!(copy.fixed_cost(wheel.id).cents, 5_000);
    assert_eq!(schedule.resources.total_cost, 20_000);
    assert_eq!(schedule.rows[10].finish.date.to_string(), "2026-01-11");
    assert_eq!(schedule.rows[2].start, s.schedule().rows[2].start);
}

#[test]
fn dated_purchases_respect_order_receipt_and_planned_dates() {
    let mut s = support::sample();
    let mut item = part("Motor", "2d", &[2], &[3]);
    item.planned_date = Some("2026-01-14".parse().unwrap());
    add(&mut s, None, item.clone());
    item.name = "Bracket".into();
    item.ordered_date = Some("2026-01-13".parse().unwrap());
    add(&mut s, None, item.clone());
    item.name = "Gear".into();
    item.received_date = Some("2026-01-16".parse().unwrap());
    add(&mut s, None, item);
    let copy = projected(s.plan());
    let after = Schedule::calculate(&copy).unwrap();
    for (index, item) in s.plan().procurement.items().iter().enumerate() {
        let row = &after.rows[8 + index];
        assert_eq!(row.finish, s.schedule().procurement.available[&item.id]);
        assert_eq!(copy.tasks[8 + index].predecessors, [TaskId(2)]);
    }
    assert_eq!(
        copy.constraint(copy.tasks[8].id).unwrap().kind,
        ConstraintKind::MustStart
    );
    assert_eq!(after.rows[9].start.date.to_string(), "2026-01-13");
    assert_eq!(after.rows[10].percent_complete, 100);
    assert_eq!(after.rows[10].actual_finish, Some(after.rows[10].finish));
    assert!(
        copy.comments[&copy.tasks[10].id]
            .text
            .contains("Lead time 2d")
    );
    assert_eq!(after.resources.actual_cost, 2500);
    assert_eq!(after.resources.total_cost, 7500);

    s.execute(Command::CaptureBaseline(s.plan().start)).unwrap();
    let review = mspdi::review_export(s.plan()).unwrap();
    let merged = mspdi::parse(&review.value).unwrap();
    let baseline = merged.baseline_at(0).unwrap();
    for index in 8..=10 {
        let saved = &baseline.tasks[&merged.tasks[index].id];
        assert_eq!(saved.start, Some(after.rows[index].start.datetime()));
        assert_eq!(saved.finish, Some(after.rows[index].finish.datetime()));
        assert_eq!(saved.duration, copy.tasks[index].duration);
        assert_eq!(saved.duration_basis, copy.tasks[index].duration_basis);
    }
    assert_eq!(baseline.usage.cost, 7500);
}

#[test]
fn procurement_only_plan_reserves_free_text_fields_and_preserves_zero_waits() {
    let mut plan = Plan::new("Parts", "2026-01-09".parse().unwrap());
    let field = plan
        .available_custom_field(FieldScope::Task, FieldKind::Text)
        .unwrap();
    plan.custom_fields.entry(field).or_default().definition.name = "Owner".into();
    let mut s = Session::new(plan).unwrap();
    add(&mut s, None, part("Connector", "0d", &[], &[]));
    add(&mut s, None, part("Board", "1ed", &[], &[]));
    let copy = projected(s.plan());
    assert_eq!(copy.custom_fields[&field], s.plan().custom_fields[&field]);
    for (name, value) in [("Supplier", "Nuts & Bolts"), ("Part number", "A<12>")] {
        let (_, f) = copy
            .custom_fields_for(FieldScope::Task)
            .find(|(_, f)| f.definition.name == name)
            .unwrap();
        assert_eq!(f.value(copy.tasks[1].id.0).unwrap().to_string(), value);
    }
    let after = Schedule::calculate(&copy).unwrap();
    assert!(after.rows[1].milestone);
    assert_eq!(
        after.rows[2].finish,
        s.schedule().procurement.available[&ItemId(2)]
    );
}

#[test]
fn excessive_line_cost_cannot_wrap_or_disappear() {
    let mut s = support::sample();
    let mut item = part("Large order", "1d", &[], &[]);
    item.price_cents = jacaplan_core::MAX_MONEY;
    add(&mut s, None, item);
    let error = mspdi::review_export(s.plan()).err().unwrap();
    assert!(error.to_string().contains("Large order"));
    assert!(mspdi::review_export_with_options(s.plan(), WITHOUT_PURCHASES).is_ok());
}

#[test]
fn pre_project_receipts_and_milestones_keep_consumer_dates() {
    let mut plan = support::sample().into_plan();
    plan.tasks[4].duration = WorkDuration::ZERO;
    for date in ["2026-01-05", "2026-01-14"] {
        let mut s = Session::new(plan.clone()).unwrap();
        let mut item = part("Connector", "3ed", &[], &[5]);
        item.received_date = Some(date.parse().unwrap());
        add(&mut s, None, item);
        let copy = projected(s.plan());
        let after = Schedule::calculate(&copy).unwrap();
        assert_eq!(after.rows[4].start, s.schedule().rows[4].start);
        assert!(after.rows[8].milestone);
        assert_eq!(after.rows[8].percent_complete, 100);
        let (_, lead) = copy
            .custom_fields_for(FieldScope::Task)
            .find(|(_, field)| field.definition.name == "Lead time")
            .unwrap();
        assert_eq!(lead.value(copy.tasks[8].id.0).unwrap().to_string(), "3ed");
    }
}

#[test]
fn backward_schedule_starts_the_lead_time_when_released() {
    let mut plan = support::sample().into_plan();
    plan.finish_anchor = Some("2026-02-06T17:00:00".parse().unwrap());
    let mut s = Session::new(plan).unwrap();
    add(&mut s, None, part("Board", "4eh", &[2], &[3]));
    let copy = projected(s.plan());
    let after = Schedule::calculate(&copy).unwrap();
    assert_eq!(after.rows[8].start, after.rows[1].finish);
    assert_eq!(
        after.rows[8].finish,
        s.schedule().procurement.available[&ItemId(1)]
    );
    assert_eq!(after.rows[2].start, s.schedule().rows[2].start);
}

#[test]
fn exporting_as_tasks_includes_each_purchase_once_in_its_own_baseline_slot() {
    use jacaplan_core::{Accrual, FixedCost};
    let mut s = support::sample();
    let start = s.plan().start;
    s.execute(Command::SetFixedCost {
        task: TaskId(2),
        cost: FixedCost {
            cents: 5000,
            accrual: Accrual::Start,
        },
    })
    .unwrap();
    let mut assembly = part("Assembly", "0d", &[2], &[3, 5]);
    add(&mut s, None, assembly.clone());
    let mut motor = part("Motor", "1d", &[], &[]);
    add(&mut s, Some(1), motor.clone());
    let saved_finish = s.schedule().procurement.available[&ItemId(2)].datetime();
    s.execute(Command::CaptureBaseline(start)).unwrap();
    assembly.quantity = 3;
    s.execute(Command::Procurement(Edit::Update {
        id: ItemId(1),
        details: assembly,
    }))
    .unwrap();
    motor.price_cents = 2000;
    motor.lead_time = "2ed".parse().unwrap();
    s.execute(Command::Procurement(Edit::Update {
        id: ItemId(2),
        details: motor.clone(),
    }))
    .unwrap();
    s.execute(Command::CaptureBaselineSlot {
        slot: 10,
        saved_on: start.succ_opt().unwrap(),
    })
    .unwrap();
    motor.price_cents = 2500;
    s.execute(Command::Procurement(Edit::Update {
        id: ItemId(2),
        details: motor,
    }))
    .unwrap();
    add(&mut s, Some(1), part("New part", "1d", &[], &[]));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("saved.jplan");
    jacaplan_formats::save_native(&path, s.plan()).unwrap();
    let source = jacaplan_formats::open_native(&path).unwrap();
    let review = mspdi::review_export(&source).unwrap();
    assert!(
        !review
            .omissions
            .iter()
            .any(|text| text.contains("Procurement baselines"))
    );
    let copy = mspdi::parse(&review.value).unwrap();
    let motor_id = copy.tasks[9].id;
    assert_eq!(copy.fixed_cost(motor_id).cents, 15000);
    for (number, amount) in [(0, 5000), (10, 12000)] {
        let base = copy.baseline_at(number).unwrap();
        let original = source.baseline_at(number).unwrap();
        assert_eq!(base.saved_on, original.saved_on);
        assert_eq!(base.tasks[&TaskId(2)], original.tasks[&TaskId(2)]);
        assert_eq!(
            base.fixed_costs[&TaskId(2)],
            original.fixed_costs[&TaskId(2)]
        );
        assert_eq!(base.usage.cost, amount + 5000);
        assert_eq!(base.usage.totals_for(start, 1).1, Some(amount + 5000));
        assert_eq!(base.fixed_costs[&motor_id].cents as u128, amount);
        assert_eq!(base.tasks[&motor_id].usage.cost, amount);
        assert_eq!(base.tasks[&copy.tasks[7].id].usage.cost, amount);
        assert_eq!(base.tasks[&copy.tasks[8].id].usage.cost, amount);
        assert!(!base.tasks.contains_key(&copy.tasks[10].id));
    }
    let first = &copy.baseline_at(0).unwrap().tasks[&motor_id];
    assert_eq!(first.finish, Some(saved_finish));
    assert_eq!(first.duration, WorkDuration::DAY);
    assert_eq!(first.start.unwrap().to_string(), "2026-01-13 08:00:00");
    assert_eq!(
        copy.baseline_at(10).unwrap().tasks[&motor_id].duration_basis,
        DurationBasis::Elapsed
    );
    assert_eq!(source, s.plan().clone());
}

#[test]
fn leaving_procurement_off_excludes_its_share_of_every_saved_slot() {
    use jacaplan_core::{Accrual, FixedCost};
    let mut s = support::sample();
    s.execute(Command::SetFixedCost {
        task: TaskId(2),
        cost: FixedCost {
            cents: 5000,
            accrual: Accrual::Start,
        },
    })
    .unwrap();
    add(&mut s, None, part("Linked order", "1d", &[2], &[3, 5]));
    for slot in [0, 10] {
        s.execute(Command::CaptureBaselineSlot {
            slot,
            saved_on: s.plan().start,
        })
        .unwrap();
    }
    let review = mspdi::review_export_with_options(s.plan(), WITHOUT_PURCHASES).unwrap();
    assert!(
        review
            .omissions
            .iter()
            .any(|s| s.contains("Procurement baselines"))
    );
    let copy = mspdi::parse(&review.value).unwrap();
    assert_eq!(copy.tasks, s.plan().tasks);
    let task_only = Schedule::calculate(&copy).unwrap();
    assert!(task_only.rows[2].start < s.schedule().rows[2].start);
    for slot in [0, 10] {
        let saved = copy.baseline_at(slot).unwrap();
        assert_eq!(saved.usage.cost, 5000);
        assert_eq!(saved.usage.totals_for(s.plan().start, 1).1, Some(5000));
        assert_eq!(s.plan().baseline_at(slot).unwrap().usage.cost, 7500);
    }
}

#[test]
fn earlier_budgets_use_saved_assembly_multipliers_without_inventing_dates() {
    let mut s = support::sample();
    let mut assembly = part("Frame", "0d", &[], &[]);
    add(&mut s, None, assembly.clone());
    add(&mut s, Some(1), part("Wheel", "1d", &[], &[]));
    add(&mut s, Some(1), part("Hub", "1d", &[], &[]));
    s.execute(Command::CaptureBaseline(s.plan().start)).unwrap();
    assembly.quantity = 5;
    s.execute(Command::Procurement(Edit::Update {
        id: ItemId(1),
        details: assembly,
    }))
    .unwrap();
    let mut json = serde_json::to_value(s.plan()).unwrap();
    json["baseline"]["procurement"]
        .as_object_mut()
        .unwrap()
        .remove("purchases");
    let old: Plan = serde_json::from_value(json).unwrap();
    let review = mspdi::review_export(&old).unwrap();
    assert!(
        review
            .omissions
            .iter()
            .any(|s| s.contains("no saved per-item dates"))
    );
    let copy = mspdi::parse(&review.value).unwrap();
    let saved = copy.baseline_at(0).unwrap();
    assert_eq!(saved.usage.cost, 10000);
    for index in [9, 10] {
        let row = &saved.tasks[&copy.tasks[index].id];
        assert_eq!(row.usage.cost, 5000);
        assert_eq!((row.start, row.finish), (None, None));
    }
}

#[test]
fn deleted_purchases_stay_in_totals_and_new_items_do_not_inherit_their_baselines() {
    let mut s = support::sample();
    add(&mut s, None, part("Removed", "1d", &[], &[]));
    add(&mut s, None, part("Kept", "2d", &[], &[]));
    s.execute(Command::CaptureBaseline(s.plan().start)).unwrap();
    s.execute(Command::Procurement(Edit::Remove(ItemId(1))))
        .unwrap();
    add(&mut s, None, part("New", "1d", &[], &[]));
    let review = mspdi::review_export(s.plan()).unwrap();
    assert!(
        review
            .omissions
            .iter()
            .any(|s| s.contains("historical purchases"))
    );
    let copy = mspdi::parse(&review.value).unwrap();
    let saved = copy.baseline_at(0).unwrap();
    assert_eq!(saved.usage.cost, 5000);
    assert_eq!(saved.tasks[&copy.tasks[7].id].usage.cost, 5000);
    assert_eq!(saved.tasks[&copy.tasks[8].id].usage.cost, 2500);
    assert!(!saved.tasks.contains_key(&copy.tasks[9].id));

    for id in [ItemId(2), ItemId(3)] {
        s.execute(Command::Procurement(Edit::Remove(id))).unwrap();
    }
    let review = mspdi::review_export(s.plan()).unwrap();
    let copy = mspdi::parse(&review.value).unwrap();
    assert_eq!(copy.tasks, s.plan().tasks);
    let saved = copy.baseline_at(0).unwrap();
    assert_eq!(saved.usage.cost, 5000);
    assert_eq!(saved.usage.totals_for(s.plan().start, 1).1, Some(5000));
    assert_eq!(Schedule::calculate(&copy).unwrap().resources.total_cost, 0);
}

#[test]
fn usage_export_dates_procurement_and_balances_the_shared_project_budget() {
    use calamine::{DataType, Reader};
    use jacaplan_core::{Accrual, FixedCost};
    let mut s = support::sample();
    let start = s.plan().start;
    s.execute(Command::SetFixedCost {
        task: TaskId(2),
        cost: FixedCost {
            cents: 5000,
            accrual: Accrual::Start,
        },
    })
    .unwrap();
    let mut bearing = part("Shared bearing", "1d", &[], &[3, 5]);
    add(&mut s, None, bearing.clone());
    s.execute(Command::CaptureBaseline(start)).unwrap();
    bearing.price_cents = 1500;
    bearing.received_date = Some(start.succ_opt().unwrap());
    s.execute(Command::Procurement(Edit::Update {
        id: ItemId(1),
        details: bearing,
    }))
    .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("usage.xlsx");
    jacaplan_formats::usage_workbook::save(&path, s.plan(), s.schedule()).unwrap();
    let mut file = calamine::open_workbook_auto(&path).unwrap();
    let sheet = file.worksheet_range("Usage").unwrap();
    let rows: Vec<_> = sheet.rows().skip(1).collect();
    let total = |index: usize| {
        rows.iter()
            .filter_map(|row| row[index].as_f64())
            .sum::<f64>()
    };
    assert_eq!(total(16), 8000.);
    assert_eq!(total(17), 3000.);
    assert_eq!(total(18), 7500.);
    let row = rows
        .iter()
        .find(|row| row[0].get_string() == Some("Baseline procurement"))
        .unwrap();
    assert_eq!(row[8].as_date(), Some(start));
    assert_eq!(row[18].as_f64(), Some(2500.));
}
