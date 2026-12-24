use chrono::NaiveDate;
use jacaplan_core::{
    ActualWork, AssignmentAmount, Command, FULL_UNITS, Plan, Resource, ResourceId, ResourceKind,
    Session, TaskProgressEdit, TaskResources, WorkDuration,
};
use jacaplan_formats::timesheet::{RowStatus, open_timesheet};

#[test]
fn dated_import_matches_names_and_ids_and_preserves_actuals_on_retry() {
    let date = |day| NaiveDate::from_ymd_opt(2026, 1, day).unwrap();
    let mut session = Session::new(Plan::new("Timesheet", date(5))).unwrap();
    let task = session
        .execute(Command::Add {
            after: None,
            name: "Controls, bench test".into(),
            duration: "1w".parse().unwrap(),
            predecessors: vec![],
        })
        .unwrap()
        .unwrap();
    session
        .execute(Command::SaveResource(Resource::new(
            ResourceId(0),
            "Morgan \"Controls\"",
            ResourceKind::Work,
        )))
        .unwrap();
    let resource = ResourceId(1);
    let mut settings = TaskResources::default();
    settings
        .assignments
        .insert(resource, AssignmentAmount::WorkUnits(FULL_UNITS));
    settings
        .planning
        .assignments
        .entry(resource)
        .or_default()
        .actual
        .insert(
            date(5),
            ActualWork {
                regular: WorkDuration::from_minutes(120),
                overtime: WorkDuration::ZERO,
            },
        );
    session
        .execute(Command::SetTaskResources { id: task, settings })
        .unwrap();
    session
        .execute(Command::SetTaskProgress {
            id: task,
            edit: TaskProgressEdit::ActualStart(date(5).and_hms_opt(8, 0, 0)),
        })
        .unwrap();
    let before = session.plan().clone();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("weekly.csv");
    std::fs::write(
        &file,
        concat!(
            "\u{feff}task,resource,date,regular_minutes,overtime_minutes\r\n",
            "\"Controls, bench test\",\"Morgan \"\"Controls\"\"\",2026-01-06,300,30\r\n",
            "#1,#1,2026-01-05,240,0\r\n",
            "#1,#1,2026-01-07,60,\r\n",
            "#1,#1,2026-01-07,90,\r\n",
            "#1,#1,2026-01-04,15,\r\n",
            "#1,#999,2026-01-08,60,\r\n",
            "#1,#1,2026-01-09,not minutes,\r\n",
        ),
    )
    .unwrap();
    let preview = open_timesheet(&file, &session).unwrap();
    assert_eq!(preview.ready_count(), 1);
    assert_eq!(preview.rows.len(), 7);
    assert_eq!(preview.rows[0].line, 2);
    assert_eq!(preview.rows[0].resource, "Morgan \"Controls\" · #1");
    assert_eq!(preview.rows[0].status, RowStatus::Ready);
    assert!(
        preview.rows[1..4]
            .iter()
            .all(|row| matches!(row.status, RowStatus::Duplicate(_)))
    );
    assert!(
        preview.rows[4..]
            .iter()
            .all(|row| matches!(row.status, RowStatus::Invalid(_)))
    );
    assert_eq!(session.plan(), &before);

    let command = preview.command().unwrap();
    session.execute(command.clone()).unwrap();
    let actual = &session.plan().resources.tasks[&task].planning.assignments[&resource].actual;
    assert_eq!(actual.len(), 2);
    assert_eq!(actual[&date(5)].regular.minutes(), 120);
    assert_eq!(actual[&date(6)].regular.minutes(), 300);
    assert_eq!(actual[&date(6)].overtime.minutes(), 30);
    let after = session.plan().clone();
    assert!(session.execute(command).is_err());
    assert_eq!(session.plan(), &after);
    assert_eq!(open_timesheet(&file, &session).unwrap().ready_count(), 0);
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &before);
}
