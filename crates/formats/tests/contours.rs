use chrono::{NaiveDate, Weekday};
use jacaplan_core::{
    ActualWork, AssignmentAmount, AssignmentTiming, Command, LevelOptions, Plan, Resource,
    ResourceId, ResourceKind, Session, TaskId, TaskType, WorkContour, WorkDuration,
};
use jacaplan_formats::{mspdi, open_native, save_native};

const WORKER: ResourceId = ResourceId(1);
const TASK: TaskId = TaskId(1);

fn start() -> NaiveDate {
    NaiveDate::from_weekday_of_month_opt(2026, 1, Weekday::Mon, 1).unwrap()
}

fn assigned(task_type: TaskType) -> Session {
    let mut session = Session::new(Plan::new("Contour check", start())).unwrap();
    session
        .execute(Command::Add {
            after: None,
            name: "Build".into(),
            duration: "5d".parse().unwrap(),
            predecessors: Vec::new(),
        })
        .unwrap();
    let mut worker = Resource::new(ResourceId(0), "Labor", ResourceKind::Work);
    worker.standard_rate = 12_000;
    session.execute(Command::SaveResource(worker)).unwrap();
    let mut settings = session.plan().assignment_settings(TASK);
    settings.task_type = task_type;
    settings
        .assignments
        .insert(WORKER, AssignmentAmount::WorkUnits(10_000));
    session
        .execute(Command::SetTaskResources { id: TASK, settings })
        .unwrap();
    session
}

fn row(session: &Session) -> &AssignmentTiming {
    session.schedule().resources.assignments[&WORKER]
        .iter()
        .find(|row| row.task == TASK)
        .unwrap()
}

fn set(session: &mut Session, contour: WorkContour) {
    session
        .execute(Command::SetAssignmentContour {
            task: TASK,
            resource: WORKER,
            contour,
        })
        .unwrap();
}

#[test]
fn turtle_contour_preserves_forty_hours_and_schedules_roughly_seven_workdays() {
    let mut session = assigned(TaskType::FixedUnits);
    let original = session.plan().clone();
    let flat = row(&session).clone();
    set(&mut session, WorkContour::Turtle);
    let curved = row(&session);
    assert_eq!(curved.work.minutes(), 2400);
    assert_eq!(curved.cost, flat.cost);
    assert_eq!(session.schedule().rows[0].duration.minutes(), 3429);
    assert_eq!(curved.units, Some(10_000));
    assert_eq!(curved.daily.len(), 8);
    assert!(
        curved.daily[&start()].work.minutes()
            < curved.daily.values().nth(2).unwrap().work.minutes()
    );
    assert!(
        curved.daily.values().nth(3).unwrap().work.minutes()
            > curved.daily.values().nth(5).unwrap().work.minutes()
    );
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &original);
    assert_eq!(row(&session), &flat);
}

#[test]
fn all_standard_contours_reopen_with_the_same_weighted_schedule_and_cost() {
    let dir = tempfile::tempdir().unwrap();
    let native = dir.path().join("curve.jplan");
    for kind in [
        TaskType::FixedUnits,
        TaskType::FixedDuration,
        TaskType::FixedWork,
    ] {
        let mut session = assigned(kind);
        for contour in WorkContour::ALL {
            set(&mut session, contour);
            let expected = row(&session);
            assert_eq!(expected.work.minutes(), 2400);
            assert_eq!(expected.cost, 480_000);
            if kind == TaskType::FixedDuration {
                assert_eq!(session.schedule().rows[0].duration.minutes(), 2400);
                if !contour.is_flat() {
                    assert!(expected.units.unwrap() > 10_000);
                    assert!(!session.schedule().resources.overallocations[&WORKER].is_empty());
                }
            }
            save_native(&native, session.plan()).unwrap();
            assert_eq!(open_native(&native).unwrap(), *session.plan());
            let text = mspdi::export(session.plan())
                .unwrap_or_else(|error| panic!("{kind:?} {contour}: {error:#}"));
            if !contour.is_flat() {
                assert!(text.contains(&format!(
                    "<WorkContour>{}</WorkContour>",
                    contour.project_code()
                )));
                assert!(std::fs::read_to_string(&native).unwrap().contains(&format!(
                    r#""version": {}"#,
                    jacaplan_formats::NATIVE_VERSION
                )));
            }
            let rebuilt = Session::new(mspdi::parse(&text).unwrap()).unwrap();
            assert_eq!(&row(&rebuilt).daily, &expected.daily, "{kind:?} {contour}");
            assert_eq!(row(&rebuilt).finish, expected.finish, "{kind:?} {contour}");
            let settings = rebuilt.plan().assignment_settings(TASK);
            assert_eq!(
                settings
                    .planning
                    .assignments
                    .get(&WORKER)
                    .map_or(WorkContour::Flat, |row| row.contour),
                contour
            );
        }
    }
}

#[test]
fn overlapping_work_uses_the_contour_units_for_capacity_and_leveling() {
    let mut session = assigned(TaskType::FixedUnits);
    set(&mut session, WorkContour::BackLoaded);
    let first = row(&session).start;
    session
        .execute(Command::Add {
            after: None,
            name: "Review support".into(),
            duration: WorkDuration::DAY,
            predecessors: Vec::new(),
        })
        .unwrap();
    let mut settings = session.plan().assignment_settings(TaskId(2));
    settings
        .assignments
        .insert(WORKER, AssignmentAmount::WorkUnits(5_000));
    session
        .execute(Command::SetTaskResources {
            id: TaskId(2),
            settings,
        })
        .unwrap();
    assert!(session.schedule().resources.overallocations.is_empty());
    session
        .execute(Command::SetTaskDate {
            id: TaskId(2),
            finish: false,
            at: row(&session)
                .daily
                .keys()
                .nth(5)
                .unwrap()
                .and_hms_opt(8, 0, 0),
        })
        .unwrap();
    assert!(
        session
            .schedule()
            .resources
            .overallocations
            .contains_key(&WORKER)
    );
    session
        .execute(Command::ApplyLeveling(LevelOptions {
            split: true,
            independent: true,
            ..Default::default()
        }))
        .unwrap();
    assert!(session.schedule().resources.overallocations.is_empty());
    let moved = row(&session);
    assert!(moved.finish > first);
    assert_eq!(moved.work.minutes(), 2400);
    assert!(moved.daily.values().nth(3).unwrap().work > moved.daily.values().next().unwrap().work);
}

#[test]
fn contour_changes_do_not_reallocate_actual_hours_or_posted_cost() {
    let mut session = assigned(TaskType::FixedUnits);
    let mut settings = session.plan().assignment_settings(TASK);
    settings
        .planning
        .assignments
        .entry(WORKER)
        .or_default()
        .actual
        .insert(
            start(),
            ActualWork {
                regular: WorkDuration::DAY,
                ..Default::default()
            },
        );
    session
        .execute(Command::SetTaskResources { id: TASK, settings })
        .unwrap();
    let before = row(&session).clone();
    set(&mut session, WorkContour::FrontLoaded);
    let after = row(&session);
    assert_eq!(after.actual_start, before.actual_start);
    assert_eq!(after.actual_work, before.actual_work);
    assert_eq!(after.actual_cost, before.actual_cost);
    assert_eq!(after.remaining_work, before.remaining_work);
    assert!(after.finish > before.finish);
    let xml = mspdi::export(session.plan()).unwrap();
    let restored = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(row(&restored).daily, after.daily);
}

#[test]
fn a_preset_contour_and_total_work_can_define_a_standard_project_assignment() {
    let mut session = assigned(TaskType::FixedUnits);
    set(&mut session, WorkContour::BackLoaded);
    let source = mspdi::export(session.plan()).unwrap();
    let document = roxmltree::Document::parse(&source).unwrap();
    // A Project implementation can send just the contour and total work instead
    // of publishing the independently calculable remaining profile.
    let mut muted: Vec<_> = document
        .descendants()
        .filter(|node| {
            node.parent()
                .is_some_and(|parent| parent.has_tag_name("Assignment"))
                && (node.has_tag_name("TimephasedData") || node.has_tag_name("RemainingWork"))
        })
        .map(|node| node.range())
        .collect();
    muted.sort_by_key(|range| std::cmp::Reverse(range.start));
    let mut standard = source;
    for range in muted {
        standard.replace_range(range, "");
    }
    let reopened = Session::new(mspdi::parse(&standard).unwrap()).unwrap();
    assert_eq!(row(&reopened).daily, row(&session).daily);
    assert_eq!(
        reopened
            .plan()
            .assignment_settings(TASK)
            .planning
            .assignments[&WORKER]
            .contour,
        WorkContour::BackLoaded
    );
}

#[test]
fn finish_anchored_placement_keeps_the_front_loaded_effort_distribution() {
    let mut session = assigned(TaskType::FixedUnits);
    let finish = NaiveDate::from_ymd_opt(2026, 1, 23)
        .unwrap()
        .and_hms_opt(17, 0, 0)
        .unwrap();
    session
        .execute(Command::SetProjectAnchor {
            finish: Some(finish),
        })
        .unwrap();
    set(&mut session, WorkContour::FrontLoaded);
    let expected = row(&session);
    assert_eq!(expected.finish.datetime(), finish);
    assert_eq!(expected.work.minutes(), 2400);
    assert!(
        expected.daily.values().nth(1).unwrap().work
            > expected.daily.values().nth_back(1).unwrap().work
    );
    let xml = mspdi::export(session.plan()).unwrap();
    let rebuilt = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(&row(&rebuilt).daily, &expected.daily);
    assert_eq!(row(&rebuilt).start, expected.start);
}
