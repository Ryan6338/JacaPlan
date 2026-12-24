use chrono::NaiveDate;
use jacaplan_core::{
    ActualWork, AssignmentAmount, AssignmentTiming, Command, Plan, Resource, ResourceId,
    ResourceKind, Session, TaskId, TaskType, WorkContour, WorkDuration,
};
use jacaplan_formats::{mspdi, open_native, save_native};

const TASK: TaskId = TaskId(1);
const WORKER: ResourceId = ResourceId(1);

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 1, day).unwrap()
}

fn work(minutes: u64) -> WorkDuration {
    WorkDuration::from_minutes(minutes)
}

fn assigned(days: u64, kind: TaskType) -> Session {
    let mut session = Session::new(Plan::new("Window refurbishment", date(5))).unwrap();
    session
        .execute(Command::Add {
            after: None,
            name: "Glaze".into(),
            duration: work(days * 480),
            predecessors: Vec::new(),
        })
        .unwrap();
    let mut worker = Resource::new(ResourceId(0), "Glazier", ResourceKind::Work);
    worker.standard_rate = 6_000;
    session.execute(Command::SaveResource(worker)).unwrap();
    let mut settings = session.plan().assignment_settings(TASK);
    settings.task_type = kind;
    settings
        .assignments
        .insert(WORKER, AssignmentAmount::WorkUnits(10_000));
    session
        .execute(Command::SetTaskResources { id: TASK, settings })
        .unwrap();
    session
}

fn edit(day: u32, days: u16, minutes: u64) -> Command {
    Command::SetAssignmentPeriodWork {
        task: TASK,
        resource: Some(WORKER),
        date: date(day),
        days,
        work: work(minutes),
    }
}

fn row(session: &Session) -> &AssignmentTiming {
    &session.schedule().resources.assignments[&WORKER][0]
}

#[test]
fn edits_keep_exact_period_amounts_and_update_costs_and_capacity() {
    let mut session = assigned(3, TaskType::FixedDuration);
    session.execute(edit(5, 1, 721)).unwrap();
    session.execute(edit(6, 1, 157)).unwrap();
    session.execute(edit(7, 1, 0)).unwrap();
    let row = row(&session);
    assert_eq!(row.planned_regular_work(date(5), 1), work(721));
    assert_eq!(row.planned_regular_work(date(6), 1), work(157));
    assert_eq!(row.planned_regular_work(date(7), 1), work(0));
    assert_eq!(row.planned_regular_work(date(5), 7), work(878));
    assert_eq!(row.daily[&date(5)].cost, 72_100);
    assert_eq!(row.cost, 87_800);
    assert_eq!(row.finish.date, date(7));
    let conflicts = &session.schedule().resources.overallocations[&WORKER];
    assert!(
        conflicts
            .iter()
            .all(|conflict| conflict.start.date == date(5))
    );
    assert_eq!(
        session
            .plan()
            .assignment_settings(TASK)
            .planning
            .assignments[&WORKER]
            .contour,
        WorkContour::Contoured
    );
    let plan = session.plan().clone();
    assert!(session.execute(edit(8, 1, 60)).is_err());
    assert_eq!(session.plan(), &plan);
    session.execute(Command::Undo).unwrap();
    assert_eq!(
        self::row(&session).planned_regular_work(date(7), 1),
        work(480)
    );
}

#[test]
fn a_work_period_edit_can_extend_work_and_moves_with_the_booking() {
    let mut session = assigned(2, TaskType::FixedUnits);
    assert!(session.execute(edit(10, 1, 30)).is_err());
    session.execute(edit(12, 1, 321)).unwrap();
    assert_eq!(row(&session).planned_regular_work(date(5), 7), work(960));
    assert_eq!(row(&session).planned_regular_work(date(12), 1), work(321));
    assert_eq!(row(&session).finish.date, date(12));
    session
        .execute(Command::MoveTaskBar {
            id: TASK,
            start: date(6).and_hms_opt(8, 0, 0).unwrap(),
        })
        .unwrap();
    assert_eq!(row(&session).planned_regular_work(date(13), 1), work(321));
    assert_eq!(row(&session).planned_regular_work(date(12), 1), work(0));
}

#[test]
fn new_actuals_consume_the_planned_profile_and_preset_switch_keeps_the_total() {
    let mut session = assigned(3, TaskType::FixedUnits);
    session.execute(edit(5, 1, 120)).unwrap();
    session.execute(edit(6, 1, 240)).unwrap();
    let mut settings = session.plan().assignment_settings(TASK);
    settings
        .planning
        .assignments
        .get_mut(&WORKER)
        .unwrap()
        .actual
        .insert(
            date(5),
            ActualWork {
                regular: work(120),
                ..Default::default()
            },
        );
    session
        .execute(Command::SetTaskResources { id: TASK, settings })
        .unwrap();
    assert_eq!(row(&session).actual_work, work(120));
    assert_eq!(row(&session).remaining_work, work(720));
    assert_eq!(row(&session).planned_regular_work(date(6), 1), work(240));

    let xml = mspdi::export(session.plan()).unwrap();
    let reopened = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(row(&reopened).daily, row(&session).daily);
    session
        .execute(Command::SetAssignmentContour {
            task: TASK,
            resource: WORKER,
            contour: WorkContour::BackLoaded,
        })
        .unwrap();
    assert_eq!(row(&session).actual_work, work(120));
    assert_eq!(row(&session).remaining_work, work(720));
    assert!(
        session
            .plan()
            .assignment_settings(TASK)
            .planning
            .assignments[&WORKER]
            .work_profile
            .is_none()
    );
}

#[test]
fn edited_periods_reopen_in_native_and_standard_project_xml() {
    let mut session = assigned(4, TaskType::FixedUnits);
    session.execute(edit(5, 2, 701)).unwrap();
    session.execute(edit(7, 1, 0)).unwrap();
    session.execute(edit(8, 1, 181)).unwrap();
    assert_eq!(row(&session).remaining_work, work(882));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("usage.jplan");
    save_native(&path, session.plan()).unwrap();
    assert_eq!(open_native(&path).unwrap(), *session.plan());
    assert!(std::fs::read_to_string(&path).unwrap().contains(&format!(
        r#""version": {}"#,
        jacaplan_formats::NATIVE_VERSION
    )));
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<WorkContour>8</WorkContour>"));
    let standard = xml
        .lines()
        .filter(|line| !line.starts_with("<?jacaplan-planned-work "))
        .collect::<Vec<_>>()
        .join("\n");
    for source in [xml, standard] {
        let parsed = mspdi::parse(&source).unwrap();
        let details = &parsed.resources.tasks[&TASK].planning.assignments[&WORKER];
        assert_eq!(details.contour, WorkContour::Contoured);
        let reopened = Session::new(parsed).unwrap();
        assert_eq!(row(&reopened).daily, row(&session).daily);
        assert_eq!(row(&reopened).finish, row(&session).finish);
    }
}

#[test]
fn editing_a_task_period_distributes_work_by_the_current_assignments() {
    let mut session = assigned(3, TaskType::FixedUnits);
    let helper = ResourceId(2);
    session
        .execute(Command::SaveResource(Resource::new(
            ResourceId(0),
            "Helper",
            ResourceKind::Work,
        )))
        .unwrap();
    let mut settings = session.plan().assignment_settings(TASK);
    settings
        .assignments
        .insert(helper, AssignmentAmount::WorkUnits(5000));
    session
        .execute(Command::SetTaskResources { id: TASK, settings })
        .unwrap();
    let before = session.plan().clone();
    session
        .execute(Command::SetAssignmentPeriodWork {
            task: TASK,
            resource: None,
            date: date(5),
            days: 1,
            work: work(721),
        })
        .unwrap();
    let roles = &session.schedule().resources.assignments;
    assert_eq!(
        roles[&WORKER][0].planned_regular_work(date(5), 1),
        work(481)
    );
    assert_eq!(
        roles[&helper][0].planned_regular_work(date(5), 1),
        work(240)
    );
    assert_eq!(
        roles[&WORKER][0].planned_regular_work(date(6), 1),
        work(480)
    );
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &before);
}

#[test]
fn reassigning_remaining_work_keeps_the_edited_allocation_and_the_original_actuals() {
    let mut session = assigned(3, TaskType::FixedUnits);
    session.execute(edit(5, 1, 120)).unwrap();
    session.execute(edit(6, 1, 240)).unwrap();
    let helper = ResourceId(2);
    session
        .execute(Command::SaveResource(Resource::new(
            ResourceId(0),
            "Relief",
            ResourceKind::Work,
        )))
        .unwrap();
    let mut settings = session.plan().assignment_settings(TASK);
    settings
        .planning
        .assignments
        .get_mut(&WORKER)
        .unwrap()
        .actual
        .insert(
            date(5),
            ActualWork {
                regular: work(120),
                ..Default::default()
            },
        );
    session
        .execute(Command::SetTaskResources { id: TASK, settings })
        .unwrap();
    session
        .execute(Command::MoveTeamAssignment {
            task: TASK,
            from: Some(WORKER),
            to: Some(helper),
            start: None,
            prevent_overallocations: false,
        })
        .unwrap();
    let relief = &session.schedule().resources.assignments[&helper][0];
    assert_eq!(row(&session).actual_work, work(120));
    assert_eq!(row(&session).remaining_work, work(0));
    assert_eq!(relief.planned_regular_work(date(6), 1), work(240));
    assert_eq!(relief.planned_regular_work(date(7), 1), work(480));
}
