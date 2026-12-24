mod support;

use chrono::{NaiveDate, NaiveDateTime};
use jacaplan_core::{
    ActualWork, AssignmentAmount, Command, ManualSchedule, Resource, ResourceId, ResourceKind,
    Session, TaskId, WorkDuration,
};
use jacaplan_formats::{mspdi, open_native, save_native};

fn session() -> Session {
    let mut session = support::sample();
    for (name, kind) in [
        ("Avery", ResourceKind::Work),
        ("Braxton", ResourceKind::Work),
        ("Shipping", ResourceKind::Cost),
    ] {
        session
            .execute(Command::SaveResource(Resource::new(
                ResourceId(0),
                name,
                kind,
            )))
            .unwrap();
    }
    session
}

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 1, day).unwrap()
}

fn movement(
    task: u32,
    from: Option<u32>,
    to: Option<u32>,
    start: Option<NaiveDateTime>,
) -> Command {
    Command::MoveTeamAssignment {
        task: TaskId(task),
        from: from.map(ResourceId),
        to: to.map(ResourceId),
        start,
        prevent_overallocations: false,
    }
}

#[test]
fn team_planning_moves_unassigned_work_atomically_and_reopens_the_result() {
    let mut session = session();
    let original = session.plan().clone();
    let start = date(13).and_hms_opt(10, 0, 0).unwrap();
    session
        .execute(movement(2, None, Some(1), Some(start)))
        .unwrap();
    let first = &session.schedule().resources.assignments[&ResourceId(1)][0];
    assert_eq!(first.start.datetime(), start);
    assert_eq!(first.work, WorkDuration::DAY);
    assert!(session.schedule().rows[2].start >= first.finish);
    let assigned = session.plan().clone();
    assert!(
        session
            .execute(movement(2, Some(1), Some(3), None))
            .is_err()
    );
    assert_eq!(session.plan(), &assigned);
    session
        .execute(movement(2, Some(1), Some(2), None))
        .unwrap();
    assert!(
        !session
            .schedule()
            .resources
            .assignments
            .contains_key(&ResourceId(1))
    );
    let second = &session.schedule().resources.assignments[&ResourceId(2)][0];
    assert_eq!(second.start.datetime(), start);
    assert_eq!(second.work, WorkDuration::DAY);
    let path = tempfile::tempdir().unwrap();
    let path = path.path().join("team.jplan");
    save_native(&path, session.plan()).unwrap();
    assert_eq!(open_native(&path).unwrap(), *session.plan());
    let xml = mspdi::export(session.plan()).unwrap();
    let exchanged = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(
        exchanged.schedule().resources.assignments,
        session.schedule().resources.assignments
    );
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &assigned);
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &original);
}

#[test]
fn team_planning_retains_actual_work_when_remaining_work_is_reassigned() {
    let mut session = session();
    session.execute(movement(3, None, Some(1), None)).unwrap();
    let mut settings = session.plan().assignment_settings(TaskId(3));
    let first_day = session.schedule().rows[2].start.date;
    settings
        .planning
        .assignments
        .entry(ResourceId(1))
        .or_default()
        .actual
        .insert(
            first_day,
            ActualWork {
                regular: WorkDuration::DAY,
                ..Default::default()
            },
        );
    session
        .execute(Command::SetTaskResources {
            id: TaskId(3),
            settings,
        })
        .unwrap();
    let first = &session.schedule().resources.assignments[&ResourceId(1)][0];
    let old_start = first.actual_start;
    let remaining = first.remaining_work;
    assert!(!remaining.is_zero());
    let before = session.plan().clone();
    let could_not_unassign = session.execute(movement(3, Some(1), None, None));
    assert!(could_not_unassign.is_err());
    assert_eq!(session.plan(), &before);

    let new_start = date(20).and_hms_opt(8, 0, 0).unwrap();
    session
        .execute(movement(3, Some(1), Some(2), Some(new_start)))
        .unwrap();
    let first = &session.schedule().resources.assignments[&ResourceId(1)][0];
    let next = &session.schedule().resources.assignments[&ResourceId(2)][0];
    assert_eq!(first.actual_start, old_start);
    assert_eq!(first.actual_work, WorkDuration::DAY);
    assert!(first.remaining_work.is_zero());
    assert_eq!(Some(first.finish), first.actual_stop);
    assert_eq!(next.start.datetime(), new_start);
    assert!(next.actual_work.is_zero());
    assert_eq!(next.remaining_work, remaining);
    assert_eq!(session.schedule().rows[2].actual_start, old_start);
    let xml = mspdi::export(session.plan()).unwrap();
    let reopened = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    let rows = &reopened.schedule().resources.assignments;
    assert_eq!(rows[&ResourceId(1)][0].actual_work, WorkDuration::DAY);
    assert_eq!(rows[&ResourceId(2)][0].remaining_work, remaining);
    assert_eq!(rows[&ResourceId(2)][0].start.datetime(), new_start);
    assert!(
        session
            .execute(movement(3, Some(1), Some(2), None))
            .is_err()
    );
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &before);
}

#[test]
fn unscheduled_manual_work_can_be_assigned_before_choosing_a_date() {
    let mut session = session();
    session
        .execute(Command::SetManualSchedule {
            id: TaskId(2),
            schedule: Some(ManualSchedule {
                duration: "4h".into(),
                ..Default::default()
            }),
        })
        .unwrap();
    session.execute(movement(2, None, Some(1), None)).unwrap();
    assert!(!session.schedule().rows[1].scheduled);
    assert_eq!(
        session.plan().assignment_settings(TaskId(2)).assignments[&ResourceId(1)],
        AssignmentAmount::WorkUnits(10_000)
    );
    let start = date(13).and_hms_opt(9, 0, 0).unwrap();
    session
        .execute(movement(2, Some(1), Some(1), Some(start)))
        .unwrap();
    let row = &session.schedule().resources.assignments[&ResourceId(1)][0];
    assert_eq!(row.start.datetime(), start);
    assert_eq!(row.work.minutes(), 240);
}

#[test]
fn automatic_leveling_after_a_team_move_respects_the_moved_booking() {
    let mut session = session();
    session.execute(movement(5, None, Some(1), None)).unwrap();
    let at = date(9).and_hms_opt(8, 0, 0).unwrap();
    session
        .execute(Command::MoveTeamAssignment {
            task: TaskId(2),
            from: None,
            to: Some(ResourceId(1)),
            start: Some(at),
            prevent_overallocations: true,
        })
        .unwrap();
    let rows = &session.schedule().resources.assignments[&ResourceId(1)];
    let moved = rows.iter().find(|row| row.task == TaskId(2)).unwrap();
    let prior = rows.iter().find(|row| row.task == TaskId(5)).unwrap();
    assert_eq!(moved.start.datetime(), at);
    assert!(prior.start >= moved.finish);
    assert!(session.schedule().resources.overallocations.is_empty());
}
