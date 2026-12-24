use chrono::NaiveDate;
use jacaplan_core::{
    ActualWork, AssignmentAmount, Command, Dependency, FULL_UNITS, Link, Plan, Resource,
    ResourceId, ResourceKind, Session, TaskId, TaskResources, TimesheetPosting, WorkDuration,
    backlog::{Details, Edit, ItemId, Status},
};
use jacaplan_formats::{open_native, save_native};

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 1, day).unwrap()
}

fn hours(hours: u64) -> WorkDuration {
    WorkDuration::from_minutes(hours * 60)
}

#[test]
fn backlog_ranking_capacity_and_carryover_preserve_schedule_and_actuals() {
    let mut plan = Plan::new("Controls pilot", date(5));
    plan.calendar
        .holidays
        .insert(date(8), "Facility closed".into());
    let mut session = Session::new(plan).unwrap();
    let controls = ResourceId(1);
    let verification = ResourceId(2);
    for label in ["Controls", "Verification"] {
        session
            .execute(Command::SaveResource(Resource::new(
                ResourceId(0),
                label,
                ResourceKind::Work,
            )))
            .unwrap();
    }
    let add_block = |session: &mut Session, name: &str, day, predecessor: Option<TaskId>| {
        session
            .execute(Command::AddTimeBlock {
                after: predecessor,
                name: name.into(),
                duration: "4d".parse().unwrap(),
                predecessors: predecessor
                    .into_iter()
                    .map(|predecessor| Dependency {
                        predecessor,
                        link: Link::default(),
                    })
                    .collect(),
                start: date(day).and_hms_opt(8, 0, 0),
            })
            .unwrap()
            .unwrap()
    };
    let first = add_block(&mut session, "Controls integration", 5, None);
    let second = add_block(&mut session, "Follow-up tuning", 12, Some(first));
    for id in [first, second] {
        let mut settings = TaskResources::default();
        settings
            .assignments
            .insert(controls, AssignmentAmount::WorkUnits(FULL_UNITS));
        session
            .execute(Command::SetTaskResources { id, settings })
            .unwrap();
    }
    assert_eq!(session.schedule().rows[0].finish.date, date(9));
    assert_eq!(session.schedule().rows[1].start.date, date(12));
    session.execute(Command::CaptureBaseline(date(5))).unwrap();
    let scheduled = session.schedule().clone();
    let baseline = session.plan().baseline.clone();

    let details = |title: &str, owner, remaining| Details {
        title: title.into(),
        owner,
        remaining,
        ..Default::default()
    };
    let motor = details("Tune motor drives", Some(controls), Some(hours(24)));
    let navigation = details("Tune aisle navigation", Some(controls), Some(hours(16)));
    let investigation = details("Investigate telemetry gaps", None, None);
    for details in [motor.clone(), navigation.clone(), investigation] {
        session
            .execute(Command::Backlog(Edit::Add {
                details,
                block: None,
            }))
            .unwrap();
    }
    let [motor_id, navigation_id, telemetry_id] = [ItemId(1), ItemId(2), ItemId(3)];
    session
        .execute(Command::Backlog(Edit::Reorder {
            id: navigation_id,
            anchor: motor_id,
            after: false,
        }))
        .unwrap();
    let rank = |session: &Session| {
        session
            .plan()
            .backlog
            .items()
            .iter()
            .map(|item| item.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(rank(&session), [navigation_id, motor_id, telemetry_id]);
    let assign = Command::Backlog(Edit::Assign {
        items: [motor_id, navigation_id, telemetry_id].into(),
        block: Some(first),
    });
    let (preview, timing) = session.preview(assign.clone()).unwrap();
    let capacity = preview.backlog.capacity(&preview, &timing, first).unwrap();
    assert_eq!(capacity.total.reserved_remaining_minutes, 32 * 60);
    assert_eq!(capacity.total.demand_minutes, 40 * 60);
    assert_eq!(capacity.total.shortfall(), 8 * 60);
    assert_eq!(capacity.resources[&controls].shortfall(), 8 * 60);
    assert_eq!((capacity.unassigned, capacity.unestimated), (1, 1));
    assert!(
        session
            .plan()
            .backlog
            .items()
            .iter()
            .all(|item| item.block.is_none())
    );
    session.execute(assign).unwrap();
    assert_eq!(*session.schedule(), scheduled);
    assert_eq!(rank(&session), [navigation_id, motor_id, telemetry_id]);
    session.execute(Command::Undo).unwrap();
    assert!(
        session
            .plan()
            .backlog
            .items()
            .iter()
            .all(|item| item.block.is_none())
    );
    session.execute(Command::Redo).unwrap();

    session
        .execute(Command::Backlog(Edit::Update {
            id: navigation_id,
            details: Details {
                owner: Some(verification),
                ..navigation.clone()
            },
        }))
        .unwrap();
    let capacity = session
        .plan()
        .backlog
        .capacity(session.plan(), session.schedule(), first)
        .unwrap();
    assert_eq!(capacity.resources[&controls].shortfall(), 0);
    assert_eq!(capacity.resources[&verification].shortfall(), 16 * 60);
    session.execute(Command::Undo).unwrap();

    session
        .execute(Command::EditFields {
            id: first,
            name: "Controls integration".into(),
            duration: Some(hours(40)),
            predecessors: Vec::new(),
        })
        .unwrap();
    assert_eq!(
        session
            .plan()
            .backlog
            .capacity(session.plan(), session.schedule(), first)
            .unwrap()
            .total
            .shortfall(),
        0
    );
    session.execute(Command::Undo).unwrap();
    assert_eq!(*session.schedule(), scheduled);

    session
        .execute(Command::PostTimesheet(vec![TimesheetPosting {
            task: first,
            resource: controls,
            date: date(5),
            work: ActualWork {
                regular: hours(3),
                overtime: WorkDuration::ZERO,
            },
        }]))
        .unwrap();
    session
        .execute(Command::Backlog(Edit::Update {
            id: motor_id,
            details: Details {
                status: Status::InProgress,
                remaining: Some(hours(21)),
                completed: hours(3),
                ..motor
            },
        }))
        .unwrap();
    session
        .execute(Command::Backlog(Edit::Update {
            id: navigation_id,
            details: Details {
                status: Status::Done,
                remaining: Some(hours(0)),
                completed: hours(16),
                ..navigation
            },
        }))
        .unwrap();
    let before = session.plan().clone();
    let before_schedule = session.schedule().clone();
    let carry = |items| {
        Command::Backlog(Edit::CarryOver {
            items,
            from: first,
            to: Some(second),
        })
    };
    assert!(
        session
            .execute(carry([motor_id, navigation_id].into()))
            .is_err()
    );
    assert_eq!(*session.plan(), before);
    session.execute(carry([motor_id].into())).unwrap();
    let carried = session.plan().backlog.item(motor_id).unwrap();
    assert_eq!(carried.block, Some(second));
    assert_eq!(carried.details.remaining, Some(hours(21)));
    assert_eq!(carried.details.completed, hours(0));
    assert_eq!(carried.history[0].from.task, first);
    assert_eq!(carried.history[0].completed, hours(3));
    assert_eq!(carried.history[0].source_actual, hours(3));
    assert_eq!(
        session.plan().backlog.item(navigation_id).unwrap().block,
        Some(first)
    );
    assert_eq!(session.plan().resources, before.resources);
    assert_eq!(*session.schedule(), before_schedule);
    assert_eq!(session.plan().baseline, baseline);
    session.execute(Command::Undo).unwrap();
    assert_eq!(*session.plan(), before);
    session.execute(Command::Redo).unwrap();
    session
        .execute(Command::Backlog(Edit::CarryOver {
            items: [telemetry_id].into(),
            from: first,
            to: None,
        }))
        .unwrap();
    assert_eq!(
        session.plan().backlog.item(telemetry_id).unwrap().block,
        None
    );

    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("hybrid.jplan");
    save_native(&file, session.plan()).unwrap();
    let reopened = Session::new(open_native(&file).unwrap()).unwrap();
    assert_eq!(reopened.plan(), session.plan());
    assert_eq!(reopened.schedule(), &before_schedule);
}

#[test]
fn backlog_subtasks_preserve_prior_work_and_roll_up_each_leaf_once() {
    let mut session = Session::new(Plan::new("Outline", date(5))).unwrap();
    let mut block = |day| {
        session
            .execute(Command::AddTimeBlock {
                after: None,
                name: format!("Window {day}"),
                duration: "1d".parse().unwrap(),
                predecessors: vec![],
                start: date(day).and_hms_opt(8, 0, 0),
            })
            .unwrap()
            .unwrap()
    };
    let first = block(5);
    let second = block(12);
    let [parent, original, group, leaf] = [1, 2, 3, 4].map(ItemId);
    let work = Details {
        title: "Prototype".into(),
        status: Status::InProgress,
        completed: hours(2),
        remaining: Some(hours(5)),
        ..Default::default()
    };
    session
        .execute(Command::Backlog(Edit::Add {
            details: work,
            block: Some(first),
        }))
        .unwrap();
    session
        .execute(Command::Backlog(Edit::CarryOver {
            items: [parent].into(),
            from: first,
            to: Some(second),
        }))
        .unwrap();
    let before = session.plan().clone();
    session
        .execute(Command::Backlog(Edit::AddSubtask {
            parent,
            details: Details {
                title: "Review".into(),
                ..Default::default()
            },
            block: None,
        }))
        .unwrap();
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &before);
    session.execute(Command::Redo).unwrap();
    session
        .execute(Command::Backlog(Edit::AddSubtask {
            parent: group,
            details: Details {
                title: "Check".into(),
                status: Status::Blocked,
                ..Default::default()
            },
            block: Some(first),
        }))
        .unwrap();
    let book = &session.plan().backlog;
    assert_eq!(
        book.item(original).unwrap().history,
        before.backlog.item(parent).unwrap().history
    );
    let s = book.summary(parent).unwrap();
    assert_eq!((s.count, s.done, s.blocked, s.unestimated), (2, 0, 1, 1));
    assert_eq!((s.completed_minutes, s.remaining_minutes), (120, 300));
    assert_eq!(s.status(), Status::InProgress);
    assert_eq!(s.blocks, [first, second].into());
    assert_eq!(book.summary(group).unwrap().status(), Status::Blocked);
    let filtered = book.summaries(|_, id| id == Some(first));
    let s = filtered[0].as_ref().unwrap();
    assert_eq!(
        (s.count, s.completed_minutes, s.remaining_minutes),
        (1, 120, 0)
    );
    assert_eq!(s.single_block(), Some(first));
    assert_eq!(
        book.capacity(session.plan(), session.schedule(), second)
            .unwrap()
            .total
            .demand_minutes,
        300
    );
    assert_eq!(
        book.capacity(session.plan(), session.schedule(), first)
            .unwrap()
            .unestimated,
        1
    );
    let finish = |id, title: &str| {
        Command::Backlog(Edit::Update {
            id,
            details: Details {
                title: title.into(),
                status: Status::Done,
                completed: hours(1),
                remaining: Some(hours(0)),
                ..Default::default()
            },
        })
    };
    assert!(session.execute(finish(parent, "Invalid")).is_err());
    session.execute(finish(original, "Built")).unwrap();
    assert_eq!(
        session.plan().backlog.summary(parent).unwrap().status(),
        Status::Blocked
    );
    session
        .execute(Command::Backlog(Edit::Assign {
            items: [parent, group, leaf].into(),
            block: None,
        }))
        .unwrap();
    let book = &session.plan().backlog;
    assert_eq!(book.item(original).unwrap().block, Some(second));
    assert_eq!(book.item(leaf).unwrap().block, None);
    assert!(book.summary(parent).unwrap().unplanned);
    session.execute(finish(leaf, "Checked")).unwrap();
    let s = session.plan().backlog.summary(parent).unwrap();
    assert_eq!(
        (s.status(), s.completed_minutes, s.done),
        (Status::Done, 240, 2)
    );
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("outline.jplan");
    save_native(&path, session.plan()).unwrap();
    assert_eq!(open_native(&path).unwrap(), *session.plan());
}

#[test]
fn backlog_outline_edits_move_whole_branches_and_keep_other_siblings_in_place() {
    let mut session = Session::new(Plan::new("Outline", date(5))).unwrap();
    for title in ["A", "B", "C", "D", "E"] {
        session
            .execute(Command::Backlog(Edit::Add {
                details: Details {
                    title: title.into(),
                    ..Default::default()
                },
                block: None,
            }))
            .unwrap();
    }
    let shape = |session: &Session| {
        session
            .plan()
            .backlog
            .items()
            .iter()
            .map(|i| (i.id.0, i.depth))
            .collect::<Vec<_>>()
    };
    for id in [3, 2, 4] {
        session
            .execute(Command::Backlog(Edit::Indent(ItemId(id))))
            .unwrap();
    }
    assert_eq!(shape(&session), [(1, 0), (2, 1), (3, 2), (4, 1), (5, 0)]);
    let before = session.plan().clone();
    assert!(
        session
            .execute(Command::Backlog(Edit::Reorder {
                id: ItemId(1),
                anchor: ItemId(3),
                after: true
            }))
            .is_err()
    );
    assert_eq!(*session.plan(), before);
    session
        .execute(Command::Backlog(Edit::Outdent(ItemId(2))))
        .unwrap();
    assert_eq!(shape(&session), [(1, 0), (4, 1), (2, 0), (3, 1), (5, 0)]);
    session
        .execute(Command::Backlog(Edit::ReorderItems {
            items: vec![ItemId(1), ItemId(4)],
            anchor: ItemId(2),
            after: true,
        }))
        .unwrap();
    assert_eq!(shape(&session), [(2, 0), (3, 1), (1, 0), (4, 1), (5, 0)]);
    session.execute(Command::Undo).unwrap();
    session.execute(Command::Undo).unwrap();
    assert_eq!(*session.plan(), before);
}
