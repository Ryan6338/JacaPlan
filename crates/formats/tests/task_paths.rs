use jacaplan_core::{
    Command, ConstraintKind, DateConstraint, GanttView, PathLink, Plan, Schedule, Session, TaskId,
    TaskPathOptions,
};
use jacaplan_formats::{mspdi, open_native, save_native};
use std::collections::BTreeSet;

fn new_project() -> Session {
    Session::new(Plan::new("Dependency path", "2026-01-09".parse().unwrap())).unwrap()
}

fn add(session: &mut Session, name: &str, duration: &str, predecessors: &[&str]) {
    session
        .execute(Command::AddLinked {
            after: None,
            name: name.into(),
            duration: duration.parse().unwrap(),
            predecessors: predecessors
                .iter()
                .map(|link| link.parse().unwrap())
                .collect(),
        })
        .unwrap();
}

fn tasks(ids: &[u32]) -> BTreeSet<TaskId> {
    ids.iter().copied().map(TaskId).collect()
}

fn links(ids: &[(u32, u32)]) -> BTreeSet<PathLink> {
    ids.iter()
        .map(|&(predecessor, successor)| PathLink {
            predecessor: TaskId(predecessor),
            successor: TaskId(successor),
        })
        .collect()
}

#[test]
fn declared_paths_include_slack_and_driving_paths_keep_ties_over_a_weekend() {
    let mut project = new_project();
    add(&mut project, "Long path", "1d", &[]);
    add(&mut project, "Short path", "1h", &[]);
    add(&mut project, "Equal path", "1d", &[]);
    add(&mut project, "Assemble", "1h", &["1", "2", "3"]);
    add(&mut project, "Finish", "1h", &["4"]);
    add(&mut project, "Independent date", "1h", &["4"]);
    project
        .execute(Command::SetTaskRules {
            id: TaskId(6),
            constraint: Some(DateConstraint {
                kind: ConstraintKind::StartNoEarlier,
                at: "2026-01-13T10:00:00".parse().unwrap(),
            }),
            deadline: None,
        })
        .unwrap();

    let schedule = project.schedule();
    let plan = project.plan();
    assert_eq!(
        schedule.rows[3].start.datetime().to_string(),
        "2026-01-12 08:00:00"
    );
    let result = schedule.task_paths(plan, TaskId(4), TaskPathOptions::ALL);
    assert_eq!(result.predecessors.tasks, tasks(&[1, 2, 3]));
    assert_eq!(result.predecessors.links, links(&[(1, 4), (2, 4), (3, 4)]));
    assert_eq!(result.driving_predecessors.tasks, tasks(&[1, 3]));
    assert_eq!(result.driving_predecessors.links, links(&[(1, 4), (3, 4)]));
    assert_eq!(result.successors.tasks, tasks(&[5, 6]));
    assert_eq!(result.driven_successors.tasks, tasks(&[5]));
    let upstream = schedule.task_paths(plan, TaskId(5), TaskPathOptions::ALL);
    assert_eq!(upstream.driving_predecessors.tasks, tasks(&[1, 3, 4]));
    let all_off = schedule.task_paths(plan, TaskId(4), TaskPathOptions::default());
    assert_eq!(all_off, Default::default());
}

#[test]
fn finish_links_drive_when_the_start_link_allows_an_earlier_finish() {
    let mut project = new_project();
    add(&mut project, "Release input", "1h", &[]);
    add(&mut project, "Finish input", "2d", &[]);
    add(&mut project, "Packaging", "1h", &["1FS", "2FF"]);
    let schedule = project.schedule();
    assert_eq!(schedule.rows[2].finish, schedule.rows[1].finish);
    let result = schedule.task_paths(project.plan(), TaskId(3), TaskPathOptions::ALL);
    assert_eq!(result.predecessors.tasks, tasks(&[1, 2]));
    assert_eq!(result.driving_predecessors.links, links(&[(2, 3)]));
}

#[test]
fn summary_links_use_the_child_driving_the_matching_boundary() {
    let mut project = new_project();
    add(&mut project, "Gate", "1d", &[]);
    add(&mut project, "Phase", "1h", &["1"]);
    add(&mut project, "Short child", "1d", &[]);
    add(&mut project, "Long child", "3d", &[]);
    project.execute(Command::Indent(TaskId(3))).unwrap();
    project.execute(Command::Indent(TaskId(4))).unwrap();
    add(&mut project, "External delivery", "1h", &["2FS-50%"]);

    let view = GanttView {
        task_path: TaskPathOptions::ALL,
        ..Default::default()
    };
    project
        .execute(Command::SaveGanttView {
            name: "Dependency review".into(),
            view: Some(view.clone()),
        })
        .unwrap();

    let schedule = project.schedule();
    let plan = project.plan();
    assert_eq!(
        schedule.rows[4].start.datetime().to_string(),
        "2026-01-13 13:00:00"
    );
    let result = schedule.task_paths(plan, TaskId(5), TaskPathOptions::ALL);
    assert_eq!(result.predecessors.tasks, tasks(&[1, 2]));
    assert_eq!(result.driving_predecessors.tasks, tasks(&[1, 2, 4]));
    assert_eq!(result.driving_predecessors.links, links(&[(1, 2), (2, 5)]));
    let short = schedule.task_paths(plan, TaskId(3), TaskPathOptions::ALL);
    assert!(short.driven_successors.tasks.is_empty());
    let long = schedule.task_paths(plan, TaskId(4), TaskPathOptions::ALL);
    assert_eq!(long.driven_successors.tasks, tasks(&[2, 5]));
    assert_eq!(long.driven_successors.links, links(&[(2, 5)]));

    let xml = mspdi::parse(&mspdi::export(plan).unwrap()).unwrap();
    let xml_schedule = Schedule::calculate(&xml).unwrap();
    assert_eq!(
        xml_schedule.task_paths(&xml, TaskId(5), TaskPathOptions::ALL),
        result
    );

    let temporary = tempfile::tempdir().unwrap();
    let file = temporary.path().join("paths.jplan");
    save_native(&file, plan).unwrap();
    let raw: serde_json::Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(raw["version"], jacaplan_formats::NATIVE_VERSION);
    let saved = open_native(&file).unwrap();
    assert_eq!(saved.gantt_views["Dependency review"], view);
    let reopened = Schedule::calculate(&saved).unwrap();
    assert_eq!(
        reopened.task_paths(&saved, TaskId(5), TaskPathOptions::ALL),
        result
    );
}

fn set_manual(project: &mut Session, id: u32, start: &str, duration: &str) {
    project
        .execute(Command::SetManualSchedule {
            id: TaskId(id),
            schedule: Some(jacaplan_core::ManualSchedule {
                start: start.into(),
                duration: duration.into(),
                ..Default::default()
            }),
        })
        .unwrap();
}

#[test]
fn manual_criticality_follows_the_project_finish_even_with_a_deadline_or_separate_paths() {
    let mut project = new_project();
    add(&mut project, "Independent work", "1d", &[]);
    add(&mut project, "Longer path", "5d", &[]);
    set_manual(&mut project, 1, "2026-01-09", "1d");
    let finish = project.schedule().finish;
    assert_eq!(
        project.schedule().rows[0].slack,
        Some(jacaplan_core::WorkDuration::ZERO)
    );
    assert!(!project.schedule().rows[0].critical());
    set_manual(&mut project, 1, "2026-01-09 09:00", "1d");
    assert_eq!(project.schedule().finish, finish);
    project
        .execute(Command::SetTaskRules {
            id: TaskId(1),
            constraint: None,
            deadline: Some("2026-01-09T12:00:00".parse().unwrap()),
        })
        .unwrap();
    let mut plan = project.plan().clone();
    plan.critical_path.multiple = true;
    plan.critical_path.slack_days = 10;
    let schedule = Schedule::calculate(&plan).unwrap();
    assert!(schedule.rows[0].deadline_missed && schedule.rows[0].negative_slack);
    assert!(!schedule.rows[0].critical());
    assert!(schedule.rows[1].critical());

    set_manual(&mut project, 1, "2026-01-15", "1d");
    assert_eq!(project.schedule().finish, finish);
    assert!(project.schedule().rows[0].critical());
    set_manual(&mut project, 1, "2026-01-16", "1d");
    assert!(project.schedule().finish > finish);
    assert!(project.schedule().rows[0].critical());
}

#[test]
fn manual_drivers_follow_tied_links_across_a_weekend_but_stop_at_a_fixed_successor() {
    let mut project = new_project();
    for (id, length) in [(1, "1d"), (2, "1h"), (3, "1d")] {
        add(&mut project, "Input", length, &[]);
        set_manual(&mut project, id, "2026-01-09", length);
    }
    add(&mut project, "Assemble", "2h", &["1", "2", "3"]);
    add(&mut project, "Ship", "2h", &["4"]);
    let finish = project.schedule().finish;
    let rows = &project.schedule().rows;
    assert!(rows[0].critical() && rows[2].critical());
    assert!(!rows[1].critical());
    set_manual(&mut project, 1, "2026-01-09 09:00", "1d");
    assert!(project.schedule().finish > finish);
    project.execute(Command::Undo).unwrap();

    set_manual(&mut project, 4, "2026-01-12", "2h");
    assert!(project.schedule().rows[3].critical());
    assert!(
        project.schedule().rows[..3]
            .iter()
            .all(|row| !row.critical())
    );
    set_manual(&mut project, 1, "2026-01-09 09:00", "1d");
    assert_eq!(project.schedule().finish, finish);
    assert!(project.schedule().rows[3].dependency_conflict);
    assert!(!project.schedule().rows[0].critical());
}

#[test]
fn manual_summary_children_drive_only_the_boundary_used_by_the_successor() {
    let mut project = new_project();
    add(&mut project, "Phase", "1d", &[]);
    for id in [2, 3] {
        add(&mut project, "Input", "1d", &[]);
        project.execute(Command::Indent(TaskId(id))).unwrap();
    }
    set_manual(&mut project, 2, "2026-01-09", "1d");
    set_manual(&mut project, 3, "2026-01-12", "1d");
    add(&mut project, "Delivery", "5d", &["1SS"]);
    assert!(project.schedule().rows[1].critical());
    assert!(!project.schedule().rows[2].critical());
    set_manual(&mut project, 3, "2026-01-09", "1d");
    assert!(!project.schedule().rows[1].critical());
    assert!(!project.schedule().rows[2].critical());
}

#[test]
fn a_calendar_gap_can_absorb_a_manual_delay_even_on_the_only_path() {
    let mut plan = Plan::new("Site closed", "2026-01-09".parse().unwrap());
    plan.calendar
        .holidays
        .insert("2026-01-09".parse().unwrap(), "Closed".into());
    let mut project = Session::new(plan).unwrap();
    add(&mut project, "Supplier", "1h", &[]);
    set_manual(&mut project, 1, "2026-01-09 08:00", "1h");
    add(&mut project, "Install", "2h", &["1"]);
    let finish = project.schedule().finish;
    set_manual(&mut project, 1, "2026-01-09 09:00", "1h");
    assert_eq!(project.schedule().finish, finish);
    assert!(!project.schedule().rows[0].critical());
}
