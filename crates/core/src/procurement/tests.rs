use super::*;
use crate::{Command, Plan, Session, TaskPathOptions, WorkDuration};

fn session() -> Session {
    let mut plan = Plan::new("Workshop", "2026-01-09".parse().unwrap()); // Friday
    plan.calendar
        .holidays
        .insert("2026-01-12".parse().unwrap(), "Holiday".into());
    let mut session = Session::new(plan).unwrap();
    for name in ["Approve", "Assemble", "Inspect"] {
        session
            .execute(Command::Add {
                name: name.into(),
                after: None,
                duration: WorkDuration::DAY,
                predecessors: Vec::new(),
            })
            .unwrap();
    }
    session
}

fn part(name: &str, lead: &str, from: &[u32], to: &[u32]) -> Details {
    Details {
        name: name.into(),
        quantity: 1,
        price_cents: 0,
        price_estimated: false,
        part_number: String::new(),
        supplier: String::new(),
        planned_date: None,
        ordered_date: None,
        received_date: None,
        lead_time: lead.parse().unwrap(),
        predecessors: from.iter().copied().map(TaskId).collect(),
        required_by: to.iter().copied().map(TaskId).collect(),
    }
}

fn edit(s: &mut Session, edit: Edit) {
    s.execute(Command::Procurement(edit)).unwrap();
}

fn add(s: &mut Session, details: Details) {
    edit(
        s,
        Edit::Add {
            after: None,
            details,
        },
    );
}

fn start(s: &Session, id: u32) -> String {
    s.schedule().rows[s.plan().index(TaskId(id)).unwrap()]
        .start
        .datetime()
        .format("%F %R")
        .to_string()
}

#[test]
fn required_bom_numbers_follow_outline_order_and_only_direct_links() {
    let mut s = session();
    add(&mut s, part("Assembly", "0d", &[], &[1]));
    add(&mut s, part("Other", "0d", &[], &[]));
    add(&mut s, part("Last", "0d", &[], &[2]));
    edit(
        &mut s,
        Edit::AddComponent {
            parent: ItemId(1),
            details: part("Component", "0d", &[], &[2]),
        },
    );
    let forecast = &s.schedule().procurement;
    assert_eq!(forecast.bom_numbers, ["1", "1.1", "2", "3"]);
    assert_eq!(
        forecast.required_numbers(TaskId(1)).collect::<Vec<_>>(),
        ["1"]
    );
    assert_eq!(
        forecast.required_numbers(TaskId(2)).collect::<Vec<_>>(),
        ["1.1", "3"]
    );
    assert_eq!(forecast.required_numbers(TaskId(3)).count(), 0);
    edit(&mut s, Edit::Outline(ItemId(4), Outline::Outdent));
    assert_eq!(
        s.schedule()
            .procurement
            .required_numbers(TaskId(2))
            .collect::<Vec<_>>(),
        ["2", "4"]
    );
}

#[test]
fn links_follow_task_changes_and_keep_explicit_predecessors() {
    let mut s = session();
    s.execute(Command::Edit {
        id: TaskId(2),
        name: "Assemble".into(),
        duration: WorkDuration::DAY,
        predecessors: vec![TaskId(1)],
    })
    .unwrap();
    add(&mut s, part("Bearing", "1d", &[1], &[2]));
    assert_eq!(start(&s, 2), "2026-01-14 08:00");
    assert_eq!(s.schedule().procurement.links[&TaskId(2)][0].link.lag, 480);
    assert_eq!(s.plan().link(TaskId(2), TaskId(1)), Link::default());
    s.execute(Command::Edit {
        id: TaskId(1),
        name: "Approve".into(),
        duration: WorkDuration::from_minutes(960),
        predecessors: vec![],
    })
    .unwrap();
    assert_eq!(start(&s, 2), "2026-01-15 08:00");
    edit(
        &mut s,
        Edit::Update {
            id: ItemId(1),
            details: part("Bearing", "2h", &[1], &[2]),
        },
    );
    assert_eq!(start(&s, 2), "2026-01-14 10:00");
    edit(&mut s, Edit::Remove(ItemId(1)));
    assert_eq!(start(&s, 2), "2026-01-14 08:00");
    assert_eq!(s.plan().tasks[1].predecessors, vec![TaskId(1)]);
    s.execute(Command::Undo).unwrap();
    assert_eq!(start(&s, 2), "2026-01-14 10:00");
    s.execute(Command::Redo).unwrap();
    assert!(s.plan().procurement.is_empty());
}

#[test]
fn assembly_waits_for_last_component_and_releases_on_receipt() {
    let mut s = session();
    add(&mut s, part("Motor", "0d", &[], &[2]));
    add(&mut s, part("Shaft assembly", "0d", &[1], &[]));
    add(&mut s, part("Bearing", "3d", &[1], &[]));
    add(&mut s, part("Shaft", "4ed", &[], &[]));
    for row in [2, 3, 3, 4, 4] {
        edit(&mut s, Edit::Outline(ItemId(row), Outline::Indent));
    }
    assert_eq!(start(&s, 2), "2026-01-16 08:00");
    let dates = &s.schedule().procurement.available;
    assert_eq!(dates[&ItemId(1)], dates[&ItemId(3)]);
    assert_eq!(s.schedule().rows.len(), 3);
    assert!(s.plan().tasks[1].predecessors.is_empty());
    let path = s
        .schedule()
        .task_paths(s.plan(), TaskId(2), TaskPathOptions::ALL);
    assert!(path.predecessors.tasks.contains(&TaskId(1)));
    let mut bearing = s.plan().procurement.items()[2].details.clone();
    bearing.received_date = Some("2026-01-09".parse().unwrap());
    edit(
        &mut s,
        Edit::Update {
            id: ItemId(3),
            details: bearing,
        },
    );
    assert_eq!(start(&s, 2), "2026-01-14 08:00");
    edit(&mut s, Edit::Outline(ItemId(2), Outline::Outdent));
    assert_eq!(start(&s, 2), "2026-01-09 08:00");
    assert_eq!(s.plan().procurement.items()[2].depth, 1);
}

#[test]
fn dated_orders_and_receipts_override_forecasts() {
    let mut s = session();
    let mut item = part("Motor", "1d", &[], &[2]);
    add(&mut s, item.clone());
    assert_eq!(start(&s, 2), "2026-01-13 08:00");
    item.predecessors.insert(TaskId(1));
    item.ordered_date = Some("2026-01-14".parse().unwrap());
    edit(
        &mut s,
        Edit::Update {
            id: ItemId(1),
            details: item.clone(),
        },
    );
    assert_eq!(start(&s, 2), "2026-01-15 08:00");
    item.received_date = item.ordered_date;
    edit(
        &mut s,
        Edit::Update {
            id: ItemId(1),
            details: item.clone(),
        },
    );
    assert_eq!(start(&s, 2), "2026-01-14 08:00");
    item.ordered_date = None;
    item.received_date = Some("2026-01-09".parse().unwrap());
    edit(
        &mut s,
        Edit::Update {
            id: ItemId(1),
            details: item,
        },
    );
    assert_eq!(start(&s, 2), "2026-01-09 08:00");
}

#[test]
fn task_side_links_reject_cycles_and_remove_stale_references() {
    let mut s = session();
    add(&mut s, part("Shaft", "2d", &[1], &[]));
    add(&mut s, part("Coupling", "1d", &[2], &[3]));
    edit(
        &mut s,
        Edit::Require {
            task: TaskId(2),
            items: [ItemId(1)].into(),
        },
    );
    assert_eq!(start(&s, 3), "2026-01-19 08:00");
    let before = s.plan().clone();
    assert!(matches!(
        s.execute(Command::Procurement(Edit::Require {
            task: TaskId(1),
            items: [ItemId(2)].into()
        })),
        Err(PlanError::Cycle(_))
    ));
    assert_eq!(s.plan(), &before);
    s.execute(Command::Remove(TaskId(2))).unwrap();
    assert!(
        s.plan().procurement.items()[0]
            .details
            .required_by
            .is_empty()
    );
    assert!(
        s.plan().procurement.items()[1]
            .details
            .predecessors
            .is_empty()
    );
    s.execute(Command::Undo).unwrap();
    assert_eq!(s.plan(), &before);
}

#[test]
fn a_dragged_automatic_task_waits_for_procurement_and_keeps_its_earliest_start() {
    let mut s = session();
    let earliest = "2026-01-13T10:00:00".parse().unwrap();
    s.execute(Command::MoveTaskBar {
        id: TaskId(2),
        start: earliest,
    })
    .unwrap();
    let mut cable = part("Cable", "3d", &[], &[2]);
    add(&mut s, cable.clone());
    assert_eq!(start(&s, 2), "2026-01-15 08:00");
    assert!(!s.schedule().rows[1].dependency_conflict);

    cable.received_date = Some("2026-01-09".parse().unwrap());
    edit(
        &mut s,
        Edit::Update {
            id: ItemId(1),
            details: cable,
        },
    );
    assert_eq!(s.schedule().rows[1].start.datetime(), earliest);
}

#[test]
fn manual_dates_are_preserved_and_conflicts_clear_on_receipt() {
    let mut s = session();
    s.execute(Command::SetManualSchedule {
        id: TaskId(2),
        schedule: Some(crate::ManualSchedule {
            start: "2026-01-09".into(),
            duration: "1d".into(),
            ..Default::default()
        }),
    })
    .unwrap();
    let mut component = part("Cable", "3d", &[], &[2]);
    add(&mut s, component.clone());
    assert_eq!(start(&s, 2), "2026-01-09 08:00");
    assert!(s.schedule().rows[1].dependency_conflict);
    assert!(!s.schedule().rows[1].constraint_conflict);
    component.received_date = Some("2026-01-09".parse().unwrap());
    edit(
        &mut s,
        Edit::Update {
            id: ItemId(1),
            details: component,
        },
    );
    assert!(!s.schedule().rows[1].dependency_conflict);
    assert_eq!(start(&s, 2), "2026-01-09 08:00");
}

#[test]
fn latest_release_drives_all_consumers_and_parallel_orders_do_not_stack() {
    let mut s = session();
    s.execute(Command::Add {
        name: "Sign off".into(),
        after: None,
        duration: WorkDuration::DAY,
        predecessors: vec![TaskId(1)],
    })
    .unwrap();
    add(&mut s, part("Cable", "1d", &[1, 4], &[2, 3]));
    add(&mut s, part("Plug", "2d", &[4], &[2]));
    assert_eq!(start(&s, 2), "2026-01-16 08:00");
    assert_eq!(start(&s, 3), "2026-01-15 08:00");
    let available = &s.schedule().procurement.available;
    assert_eq!(available[&ItemId(1)].date.to_string(), "2026-01-14");
    assert_eq!(available[&ItemId(2)].date.to_string(), "2026-01-15");
}

#[test]
fn summaries_use_only_components_and_multiply_quantities_at_each_level() {
    let mut s = session();
    let mut parent = part("Pack", "90d", &[1], &[2]);
    parent.quantity = 3;
    parent.price_cents = 999;
    add(&mut s, parent);
    let mut pair = part("Pair", "10d", &[], &[]);
    pair.quantity = 2;
    edit(
        &mut s,
        Edit::AddComponent {
            parent: ItemId(1),
            details: pair,
        },
    );
    let mut screw = part("Screw", "1d", &[], &[]);
    screw.price_cents = 125;
    screw.quantity = 4;
    edit(
        &mut s,
        Edit::AddComponent {
            parent: ItemId(2),
            details: screw.clone(),
        },
    );
    let mut plate = part("Plate", "2d", &[], &[]);
    plate.price_cents = 200;
    plate.ordered_date = Some("2026-01-13".parse().unwrap());
    edit(
        &mut s,
        Edit::AddComponent {
            parent: ItemId(1),
            details: plate.clone(),
        },
    );
    let check = |s: &Session, status, date: Option<&str>| {
        let rows = s.plan().procurement.items();
        let forecast = &s.schedule().procurement;
        assert_eq!(forecast.price(&rows[1]).cents, 500);
        assert_eq!(forecast.price(&rows[0]).cents, 1200);
        assert_eq!(forecast.total(&rows[0]).cents, 3600);
        assert_eq!(forecast.total_price.cents, 3600);
        assert_eq!(forecast.status(&rows[0]), status);
        assert_eq!(
            forecast
                .available
                .get(&ItemId(1))
                .map(|at| at.date.to_string())
                .as_deref(),
            date
        );
    };
    check(&s, Status::ToOrder, Some("2026-01-14"));
    assert_eq!(start(&s, 2), "2026-01-15 08:00");
    screw.ordered_date = Some("2026-01-09".parse().unwrap());
    screw.received_date = screw.ordered_date;
    edit(
        &mut s,
        Edit::Update {
            id: ItemId(3),
            details: screw,
        },
    );
    check(&s, Status::Ordered, Some("2026-01-14"));
    plate.received_date = plate.ordered_date;
    edit(
        &mut s,
        Edit::Update {
            id: ItemId(4),
            details: plate,
        },
    );
    check(&s, Status::Received, Some("2026-01-13"));
    assert_eq!(start(&s, 2), "2026-01-13 08:00");
}

#[test]
fn estimated_prices_count_toward_every_total_and_mark_only_their_ancestors() {
    let mut s = session();
    assert_eq!(s.schedule().procurement.total_price, Price::default());
    for (name, cents, estimated) in [
        ("Drive", 100, false),
        ("Motor", 200, false),
        ("Shaft", 25, true),
        ("Rotor", 15, true),
        ("Cable kit", 40, true),
        ("Cable", 50, false),
    ] {
        let mut item = part(name, "1d", &[], &[]);
        item.price_cents = cents;
        item.price_estimated = estimated;
        item.quantity = 2;
        add(&mut s, item);
    }
    for row in [2, 3, 3, 4, 4, 6] {
        edit(&mut s, Edit::Outline(ItemId(row), Outline::Indent));
    }
    let forecast = &s.schedule().procurement;
    let items = s.plan().procurement.items();
    let prices = items
        .iter()
        .map(|item| {
            let price = forecast.price(item);
            (price.cents, price.estimated)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        prices,
        [
            (160, true),
            (80, true),
            (25, true),
            (15, true),
            (100, false),
            (50, false)
        ]
    );
    assert_eq!(
        forecast.total_price,
        Price {
            cents: 520,
            estimated: true
        }
    );
    let available = forecast.available.clone();
    for id in [3, 4] {
        let mut details = s.plan().procurement.items()[id - 1].details.clone();
        details.price_estimated = false;
        edit(
            &mut s,
            Edit::Update {
                id: ItemId(id as u32),
                details,
            },
        );
        assert_eq!(
            s.schedule().procurement.total_price,
            Price {
                cents: 520,
                estimated: id == 3
            }
        );
    }
    assert_eq!(s.schedule().procurement.available, available);
    s.execute(Command::Undo).unwrap();
    assert!(s.schedule().procurement.total_price.estimated);
}

#[test]
fn reordering_keeps_selected_branches_intact() {
    let mut s = session();
    for name in ["A", "Part", "B", "C"] {
        add(&mut s, part(name, "0d", &[], &[]));
    }
    edit(&mut s, Edit::Outline(ItemId(2), Outline::Indent));
    edit(
        &mut s,
        Edit::Reorder {
            items: vec![ItemId(1), ItemId(3)],
            anchor: ItemId(4),
            after: true,
        },
    );
    assert_eq!(
        s.plan()
            .procurement
            .items()
            .iter()
            .map(|i| i.id.0)
            .collect::<Vec<_>>(),
        [4, 1, 2, 3]
    );
    let book = &s.plan().procurement;
    assert!(book.can_reorder(&[ItemId(2)], ItemId(4), true));
    assert!(!book.can_reorder(&[ItemId(1)], ItemId(2), true));
    assert!(!book.can_reorder(&[ItemId(1)], ItemId(2), false));
}

#[test]
fn outline_moves_branches_and_preserves_sibling_parentage() {
    let mut s = session();
    for name in ["Motor", "Drive", "Shaft", "Cable"] {
        add(&mut s, part(name, "0d", &[], &[]));
    }
    for row in [2, 3, 3, 4] {
        edit(&mut s, Edit::Outline(ItemId(row), Outline::Indent));
    }
    let outline = |s: &Session| {
        s.plan()
            .procurement
            .items()
            .iter()
            .map(|i| (i.id.0, i.depth))
            .collect::<Vec<_>>()
    };
    edit(&mut s, Edit::Outline(ItemId(2), Outline::Outdent));
    assert_eq!(outline(&s), [(1, 0), (4, 1), (2, 0), (3, 1)]);
    edit(&mut s, Edit::Outline(ItemId(2), Outline::Up));
    assert_eq!(outline(&s), [(2, 0), (3, 1), (1, 0), (4, 1)]);
    edit(&mut s, Edit::Remove(ItemId(2)));
    assert_eq!(outline(&s), [(3, 0), (1, 0), (4, 1)]);
}

#[test]
fn dated_purchases_round_trip_both_dates() {
    let mut d = part("Pump", "2d", &[], &[]);
    d.ordered_date = Some("2026-01-12".parse().unwrap());
    d.received_date = Some("2026-01-15".parse().unwrap());
    let saved = serde_json::to_value(&d).unwrap();
    assert!(saved.get("status").is_none());
    assert_eq!(serde_json::from_value::<Details>(saved).unwrap(), d);
}

#[test]
fn assembly_is_received_when_every_leaf_has_a_receipt_date() {
    use Status::{Ordered, Received, ToOrder};
    let mut s = session();
    let mut dated = part("Assembly", "1d", &[], &[]);
    dated.ordered_date = Some("2026-01-12".parse().unwrap());
    dated.received_date = Some("2026-01-13".parse().unwrap());
    add(&mut s, dated.clone());
    edit(
        &mut s,
        Edit::AddComponent {
            parent: ItemId(1),
            details: part("Module", "1d", &[], &[]),
        },
    );
    let mut bearing = part("Bearing", "1d", &[], &[]);
    edit(
        &mut s,
        Edit::AddComponent {
            parent: ItemId(2),
            details: bearing.clone(),
        },
    );
    edit(
        &mut s,
        Edit::AddComponent {
            parent: ItemId(1),
            details: dated,
        },
    );
    let flags = |s: &Session| {
        s.plan()
            .procurement
            .items()
            .iter()
            .map(|item| s.schedule().procurement.status(item))
            .collect::<Vec<_>>()
    };
    assert_eq!(flags(&s), [ToOrder, ToOrder, ToOrder, Received]);
    let update = |s: &mut Session, details| {
        edit(
            s,
            Edit::Update {
                id: ItemId(3),
                details,
            },
        );
    };
    bearing.received_date = Some("2026-01-14".parse().unwrap());
    update(&mut s, bearing.clone());
    assert_eq!(flags(&s), [Received; 4]);
    bearing.ordered_date = Some("2026-01-12".parse().unwrap());
    bearing.received_date = None;
    update(&mut s, bearing.clone());
    assert_eq!(flags(&s), [Ordered, Ordered, Ordered, Received]);
    bearing.received_date = Some("2026-01-14".parse().unwrap());
    update(&mut s, bearing);
    assert_eq!(flags(&s), [Received; 4]);
    s.execute(Command::Undo).unwrap();
    assert_eq!(flags(&s), [Ordered, Ordered, Ordered, Received]);
}

#[test]
fn actual_lead_time_counts_calendar_days_only_when_both_dates_exist() {
    let mut item = part("Part", "9d", &[], &[]);
    assert_eq!(item.actual_lead_days(), None);
    item.received_date = Some("2026-01-19".parse().unwrap());
    assert_eq!(item.actual_lead_days(), None);
    item.ordered_date = Some("2026-01-16".parse().unwrap());
    assert_eq!(item.actual_lead_days(), Some(3));
    item.ordered_date = item.received_date;
    assert_eq!(item.actual_lead_days(), Some(0));
    item.received_date = None;
    assert_eq!(item.actual_lead_days(), None);
}

#[test]
fn procurement_stages_and_progress_roll_up_once_and_survive_rebaselining() {
    let mut s = session();
    let date = |day| NaiveDate::from_ymd_opt(2026, 1, day).unwrap();
    let mut root = part("Pack", "0d", &[], &[1, 2]);
    root.quantity = 2;
    root.price_cents = 99999;
    add(&mut s, root);
    let mut pair = part("Modules", "0d", &[], &[]);
    pair.quantity = 3;
    edit(
        &mut s,
        Edit::AddComponent {
            parent: ItemId(1),
            details: pair,
        },
    );
    let mut motor = part("Motor", "0d", &[], &[1, 2]);
    motor.price_cents = 2000;
    motor.received_date = Some(date(14));
    edit(
        &mut s,
        Edit::AddComponent {
            parent: ItemId(2),
            details: motor,
        },
    );
    let mut wheel = part("Wheel", "1d", &[], &[]);
    wheel.price_cents = 1250;
    wheel.quantity = 2;
    wheel.ordered_date = Some(date(12));
    edit(
        &mut s,
        Edit::AddComponent {
            parent: ItemId(1),
            details: wheel,
        },
    );
    let mut frame = part("Frame", "1d", &[], &[]);
    frame.price_cents = 1500;
    frame.price_estimated = true;
    frame.planned_date = Some(date(13));
    edit(
        &mut s,
        Edit::AddComponent {
            parent: ItemId(1),
            details: frame.clone(),
        },
    );
    let f = &s.schedule().procurement;
    let costs = f.total_costs;
    assert_eq!(costs, f.costs[&ItemId(1)]);
    assert_eq!(costs.scheduled.cents, 3000);
    assert_eq!(costs.committed.cents, 5000);
    assert_eq!(costs.actual.cents, 12000);
    assert_eq!(costs.forecast().cents, 20000);
    assert!(costs.scheduled.estimated && !costs.actual.estimated);
    assert_eq!(costs.progress(false), "85%");
    assert_eq!(costs.progress(true), "60%");
    assert_eq!(Costs::default().progress(false), "—");
    assert_eq!(f.costs[&ItemId(2)].progress(true), "100%");
    assert_eq!(f.daily[&date(14)].actual.cents, 12000);
    assert_eq!(f.daily[&date(13)].scheduled.cents, 3000);
    assert_eq!(f.daily[&date(12)].committed.cents, 5000);
    s.execute(Command::CaptureBaselineSlot {
        slot: 3,
        saved_on: date(11),
    })
    .unwrap();
    frame.price_cents = 1800;
    frame.ordered_date = Some(date(16));
    edit(
        &mut s,
        Edit::Update {
            id: ItemId(5),
            details: frame.clone(),
        },
    );
    assert_eq!(s.schedule().procurement.total_costs.committed.cents, 8600);
    assert_eq!(s.schedule().procurement.total_costs.progress(false), "100%");
    s.execute(Command::CaptureBaseline(date(16))).unwrap();
    edit(&mut s, Edit::Remove(ItemId(5)));
    let reopened: Plan = serde_json::from_slice(&serde_json::to_vec(s.plan()).unwrap()).unwrap();
    let mut s = Session::new(reopened).unwrap();
    let original = s
        .plan()
        .baseline_at(3)
        .unwrap()
        .procurement
        .as_ref()
        .unwrap();
    assert_eq!(original.lines[&ItemId(5)].cents, 1500);
    assert_eq!(original.total.cents, 20000);
    assert_eq!(original.daily[&date(13)].cents, 3000);
    assert_eq!(
        s.plan()
            .baseline_at(0)
            .unwrap()
            .procurement
            .as_ref()
            .unwrap()
            .total
            .cents,
        20600
    );
    s.execute(Command::ClearBaselineSlot(3)).unwrap();
    assert!(s.plan().baseline_at(3).is_none());
    s.execute(Command::Undo).unwrap();
    assert!(s.plan().baseline_at(3).unwrap().procurement.is_some());
}

#[test]
fn planned_dates_yield_to_orders_and_receipts_and_uncertainty_rolls_up() {
    let mut s = session();
    let date = |day| NaiveDate::from_ymd_opt(2026, 1, day).unwrap();
    add(&mut s, part("Assembly", "0d", &[], &[2]));
    let mut item = part("Cable", "1ed", &[1], &[]);
    item.planned_date = Some(date(14));
    edit(
        &mut s,
        Edit::AddComponent {
            parent: ItemId(1),
            details: item.clone(),
        },
    );
    let check = |s: &Session, start_day, uncertain: bool| {
        let f = &s.schedule().procurement;
        assert_eq!(f.available[&ItemId(1)].date, date(start_day));
        assert_eq!(f.estimated_availability.contains(&ItemId(1)), uncertain);
        assert_eq!(f.estimated_availability.contains(&ItemId(2)), uncertain);
        assert_eq!(
            s.schedule().rows[s.plan().index(TaskId(2)).unwrap()]
                .start
                .date,
            date(start_day)
        );
    };
    check(&s, 15, true);
    let update = |s: &mut Session, d: &Details| {
        edit(
            s,
            Edit::Update {
                id: ItemId(2),
                details: d.clone(),
            },
        )
    };
    item.ordered_date = Some(date(15));
    update(&mut s, &item);
    check(&s, 16, false);
    item.lead_time.estimated = Some(true);
    update(&mut s, &item);
    check(&s, 16, true);
    item.received_date = Some(date(19));
    update(&mut s, &item);
    check(&s, 19, false);
    item.received_date = None;
    item.ordered_date = None;
    update(&mut s, &item);
    check(&s, 15, true);
    item.planned_date = None;
    update(&mut s, &item);
    assert_eq!(s.schedule().procurement.cost_dates[&ItemId(2)], date(9));
    assert_eq!(s.schedule().procurement.dependencies(TaskId(2)).count(), 1);
}

#[test]
fn empty_bom_never_reuses_baselined_ids_after_reopening() {
    let mut s = session();
    add(&mut s, part("One", "1d", &[], &[]));
    s.execute(Command::CaptureBaseline(s.plan().start)).unwrap();
    edit(&mut s, Edit::Remove(ItemId(1)));
    let plan: Plan = serde_json::from_slice(&serde_json::to_vec(s.plan()).unwrap()).unwrap();
    let mut s = Session::new(plan).unwrap();
    add(&mut s, part("Two", "1d", &[], &[]));
    assert_eq!(s.plan().procurement.items()[0].id, ItemId(2));
}

#[test]
fn optional_lead_risk_samples_components_once_and_affects_dependent_work() {
    use crate::schedule_risk::{self as risk, Class, Distribution, Options, Profile, SavedRun};
    let mut s = session();
    add(&mut s, part("Assembly", "0d", &[], &[2, 3]));
    for name in ["Pump", "Motor"] {
        let mut d = part(name, "8d", &[], &[]);
        d.planned_date = Some("2026-01-12".parse().unwrap());
        edit(
            &mut s,
            Edit::AddComponent {
                parent: ItemId(1),
                details: d,
            },
        );
    }
    let configure = |id, distribution| {
        Command::ScheduleRisk(risk::Edit::Purchase {
            item: ItemId(id),
            profile: Some(Profile {
                class: Class::High,
                distribution,
                range: None,
            }),
        })
    };
    assert!(s.execute(configure(1, Distribution::Triangular)).is_err());
    s.execute(configure(2, Distribution::Triangular)).unwrap();
    s.execute(configure(3, Distribution::Pert)).unwrap();
    let options = Options {
        iterations: 180,
        seed: 91,
    };
    let before = s.plan().clone();
    let run = risk::simulate(s.plan(), options, |_| true).unwrap();
    assert_eq!(s.plan(), &before);
    assert_eq!(risk::simulate(s.plan(), options, |_| true).unwrap(), run);
    let assembly = run.purchases[&ItemId(1)].percentiles;
    assert!(assembly.p90 > assembly.p50);
    for id in [ItemId(2), ItemId(3)] {
        assert!(assembly.p80 >= run.purchases[&id].percentiles.p80);
    }
    assert!(
        run.finish.percentiles.p90 > run.finish.percentiles.p50,
        "{:?} {assembly:?}",
        run.finish.percentiles
    );
    s.execute(Command::ScheduleRisk(risk::Edit::Save(Box::new(
        SavedRun {
            recorded: chrono::Utc::now(),
            simulation: run,
        },
    ))))
    .unwrap();
    let serialized = serde_json::to_vec(s.plan()).unwrap();
    let mut s = Session::new(serde_json::from_slice(&serialized).unwrap()).unwrap();
    assert!(s.plan().schedule_risk.current(s.plan()).is_some());
    let mut motor = s.plan().procurement.items()[2].details.clone();
    motor.received_date = Some("2026-01-13".parse().unwrap());
    edit(
        &mut s,
        Edit::Update {
            id: ItemId(3),
            details: motor,
        },
    );
    assert!(s.plan().schedule_risk.current(s.plan()).is_none());
    let after = risk::simulate(s.plan(), options, |_| true).unwrap();
    assert_eq!(after.skipped_purchases, [ItemId(3)]);
    assert!(!after.purchases.contains_key(&ItemId(3)));
    edit(&mut s, Edit::Remove(ItemId(3)));
    assert!(!s.plan().schedule_risk.purchases.contains_key(&ItemId(3)));
}

#[test]
fn procurement_can_be_simulated_and_baselined_without_tasks() {
    use crate::schedule_risk as risk;
    let mut s = Session::new(Plan::new("BOM", "2026-01-05".parse().unwrap())).unwrap();
    add(&mut s, part("Component", "3d", &[], &[]));
    s.execute(Command::CaptureBaseline(s.plan().start)).unwrap();
    s.execute(Command::ScheduleRisk(risk::Edit::Purchase {
        item: ItemId(1),
        profile: Some(risk::Profile::default()),
    }))
    .unwrap();
    let result = risk::simulate(
        s.plan(),
        risk::Options {
            iterations: 40,
            seed: 7,
        },
        |_| true,
    )
    .unwrap();
    assert_eq!(
        result.finish.percentiles,
        result.purchases[&ItemId(1)].percentiles
    );
    assert!(result.finish.percentiles.p50 < result.finish.percentiles.p90);
}

#[test]
fn price_risk_uses_nested_quantities_freezes_receipts_and_keeps_schedule_draws() {
    use crate::schedule_risk as risk;
    let mut s = session();
    let mut kit = part("Kit", "1d", &[], &[2, 3]);
    kit.quantity = 4;
    add(&mut s, kit);
    let mut motor = part("Motor", "4d", &[], &[2]);
    motor.price_cents = 10000;
    motor.quantity = 2;
    edit(
        &mut s,
        Edit::AddComponent {
            parent: ItemId(1),
            details: motor.clone(),
        },
    );
    let mut cable = part("Cable", "1d", &[], &[]);
    cable.price_cents = 5000;
    add(&mut s, cable);
    let class = |id, class| {
        Command::ScheduleRisk(risk::Edit::PriceClass {
            item: ItemId(id),
            class,
        })
    };
    let options = risk::Options {
        iterations: 120,
        seed: 71,
    };
    s.execute(Command::ScheduleRisk(risk::Edit::Purchase {
        item: ItemId(2),
        profile: Some(risk::Profile::default()),
    }))
    .unwrap();
    let schedule = risk::simulate(s.plan(), options, |_| true).unwrap();
    assert!(schedule.procurement_cost.is_none());
    assert!(s.execute(class(1, Some(risk::Class::High))).is_err());
    s.execute(class(2, Some(risk::Class::High))).unwrap();
    assert_eq!(
        s.plan().schedule_risk.purchases[&ItemId(2)].class,
        risk::Class::Low
    );
    let run = risk::simulate(s.plan(), options, |_| true).unwrap();
    assert_eq!(schedule.finish, run.finish);
    assert_eq!(schedule.purchases, run.purchases);
    assert_eq!(run, risk::simulate(s.plan(), options, |_| true).unwrap());
    let cost = run.procurement_cost.as_ref().unwrap();
    assert!(cost.p50 >= 69000 && cost.p90 <= 165000);
    assert!(cost.p50 < cost.p80 && cost.p80 < cost.p90);
    assert_eq!((cost.p80 - 5000) % 8, 0);
    assert_eq!(s.schedule().procurement.total_price.cents, 85000);
    s.execute(Command::ScheduleRisk(risk::Edit::Save(Box::new(
        risk::SavedRun {
            recorded: chrono::Utc::now(),
            simulation: run,
        },
    ))))
    .unwrap();
    let reopened: Plan = serde_json::from_slice(&serde_json::to_vec(s.plan()).unwrap()).unwrap();
    assert_eq!(s.plan(), &reopened);
    assert!(reopened.schedule_risk.current(&reopened).is_some());
    s.execute(class(2, None)).unwrap();
    assert!(s.plan().schedule_risk.current(s.plan()).is_none());
    s.execute(Command::Undo).unwrap();
    motor.received_date = Some("2026-01-14".parse().unwrap());
    edit(
        &mut s,
        Edit::Update {
            id: ItemId(2),
            details: motor,
        },
    );
    assert!(
        risk::simulate(s.plan(), options, |_| true)
            .unwrap()
            .procurement_cost
            .is_none()
    );
    edit(&mut s, Edit::Remove(ItemId(2)));
    assert!(s.plan().schedule_risk.prices.is_empty());
}

#[test]
fn one_project_baseline_includes_purchases_once_through_rollup_and_reload() {
    use crate::{Accrual, BaselineAmount, BaselineRollup, FixedCost, report::ReportCostScope};
    let mut s = session();
    let start = s.plan().start;
    let fixed = |cents| Command::SetFixedCost {
        task: TaskId(1),
        cost: FixedCost {
            cents,
            accrual: Accrual::Start,
        },
    };
    s.execute(fixed(5000)).unwrap();
    let mut item = part("Shared bearing", "1d", &[], &[2, 3]);
    item.quantity = 2;
    item.price_cents = 600;
    add(&mut s, item.clone());
    s.execute(Command::CaptureBaseline(start)).unwrap();
    s.execute(Command::CaptureBaselineSlot {
        slot: 7,
        saved_on: start,
    })
    .unwrap();
    let saved = s.plan().baseline_at(7).unwrap();
    assert_eq!(saved.usage.cost, 6200);
    assert_eq!(saved.usage.periods.len(), 1);
    assert_eq!(saved.usage.periods[0].amount, BaselineAmount::Cost(6200));
    assert_eq!(saved.tasks[&TaskId(1)].usage.cost, 5000);
    assert_eq!(saved.tasks[&TaskId(2)].usage.cost, 0);
    assert_eq!(saved.tasks[&TaskId(3)].usage.cost, 0);
    for (scope, cents) in [
        (ReportCostScope::Combined, 6200),
        (ReportCostScope::Procurement, 1200),
        (ReportCostScope::ExcludingProcurement, 5000),
    ] {
        let usage = saved.project_cost_usage(scope).unwrap();
        assert_eq!(usage.cost, cents);
        assert_eq!(usage.totals_for(start, 1).1, Some(cents));
    }
    item.price_cents = 800;
    item.ordered_date = Some(start.succ_opt().unwrap());
    edit(
        &mut s,
        Edit::Update {
            id: ItemId(1),
            details: item,
        },
    );
    s.execute(fixed(7000)).unwrap();
    assert_eq!(s.schedule().project_cost(), 8600);
    for _ in 0..2 {
        s.execute(Command::CaptureTaskBaselines {
            slot: 7,
            saved_on: start.succ_opt().unwrap(),
            tasks: [TaskId(1)].into(),
            rollup: BaselineRollup {
                to_all_summaries: true,
                from_subtasks: false,
            },
        })
        .unwrap();
        let saved = s.plan().baseline_at(7).unwrap();
        assert_eq!(saved.usage.cost, 8200);
        assert_eq!(saved.usage.totals_for(start, 1).1, Some(8200));
        assert_eq!(
            saved.usage.totals_for(start.succ_opt().unwrap(), 1).1,
            Some(0)
        );
        let data = serde_json::to_vec(s.plan()).unwrap();
        let reopened: Plan = serde_json::from_slice(&data).unwrap();
        assert_eq!(&reopened, s.plan());
        s = Session::new(reopened).unwrap();
    }
    s.execute(Command::ClearBaselineSlot(7)).unwrap();
    assert!(s.plan().baseline_at(7).is_none());
    assert_eq!(s.plan().baseline_at(0).unwrap().usage.cost, 6200);
    s.execute(Command::Undo).unwrap();
    assert_eq!(s.plan().baseline_at(7).unwrap().usage.cost, 8200);
}

#[test]
fn project_earns_the_original_purchase_price_once_on_receipt() {
    let mut s = session();
    let date = |day| NaiveDate::from_ymd_opt(2026, 1, day).unwrap();
    let mut item = part("Shared component", "1d", &[], &[2, 3]);
    item.price_cents = 900;
    item.quantity = 2;
    add(&mut s, item.clone());
    s.execute(Command::CaptureBaseline(date(9))).unwrap();
    item.price_cents = 1200;
    item.received_date = Some(date(14));
    edit(
        &mut s,
        Edit::Update {
            id: ItemId(1),
            details: item,
        },
    );
    let report = |day| crate::EarnedValueReport::calculate(s.plan(), s.schedule(), date(day), 0);
    let before = report(13);
    assert_eq!(before.project.budget, Some(1800));
    assert_eq!(before.project.planned, Some(1800));
    assert_eq!(before.project.actual, Some(0));
    assert_eq!(before.project.earned, Some(0));
    let after = report(14);
    assert_eq!(after.project.budget, Some(1800));
    assert_eq!(after.project.earned, Some(1800));
    assert_eq!(after.project.actual, Some(2400));
    assert_eq!(after.project.cost_variance, Some(-600));
    assert!(after.tasks.iter().all(|task| task.values.budget == Some(0)));
}
