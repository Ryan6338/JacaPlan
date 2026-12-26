use chrono::NaiveDate;
use jacaplan_core::{
    AssignmentAmount, Calendar, ConstraintKind, DateConstraint, DurationBasis, Link, LinkType,
    Plan, Resource, ResourceId, ResourceKind, Task, TaskId, TaskResources, WorkDuration,
    master::{
        ExternalLink, ExternalLinkStatus, PoolPrecedence, PoolScope, ProjectId, ProjectPath,
        TaskRef,
    },
};
use jacaplan_formats::{NativeSaveConflict, master, save_native};
use std::{fs, path::Path};

fn date(text: &str) -> NaiveDate {
    text.parse().unwrap()
}

fn plan(name: &str, durations: &[u64]) -> Plan {
    let mut plan = Plan::new(name, date("2026-01-05"));
    for (index, &days) in durations.iter().enumerate() {
        plan.tasks.push(Task {
            id: TaskId(index as u32 + 1),
            name: format!("Task {}", index + 1),
            depth: 0,
            duration: WorkDuration::from_minutes(days * 480),
            duration_basis: DurationBasis::Working,
            predecessors: Vec::new(),
        });
    }
    plan.next_id = plan.tasks.len() as u32 + 1;
    plan
}

fn file(directory: &Path, filename: &str, plan: &Plan) {
    save_native(&directory.join(filename), plan).unwrap();
}

fn edge(from: ProjectId, task: u32, to: ProjectId, successor: u32) -> ExternalLink {
    ExternalLink {
        predecessor: TaskRef {
            project: from.into(),
            task: TaskId(task),
        },
        successor: TaskRef {
            project: to.into(),
            task: TaskId(successor),
        },
        link: Link::default(),
    }
}

#[test]
fn standalone_child_reviews_external_dates_and_keeps_last_acceptance_without_source() {
    use jacaplan_core::Command;
    use jacaplan_formats::{mspdi, open_native_session};
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("program.jmaster");
    let source = dir.path().join("supplier.jplan");
    let child = dir.path().join("child.jplan");
    let mut supplier = plan("Supplier", &[1, 1]);
    save_native(&source, &supplier).unwrap();
    save_native(&child, &plan("Child", &[1, 1])).unwrap();
    let mut master = master::MasterFile::new("Program");
    let a = master.add_project("supplier.jplan".into()).unwrap();
    let b = master.add_project("child.jplan".into()).unwrap();
    let mut link = edge(a, 1, b, 1);
    link.link.lag = 480;
    master.links.extend([link, edge(a, 2, b, 2)]);
    master::save(&parent, &master, None).unwrap();
    let mut session = open_native_session(&child).unwrap();
    let initial = master::standalone::read(&parent, &child).unwrap().links;
    assert_eq!(initial.entries.len(), 2);
    session
        .execute(Command::SetExternalLinks(initial.clone()))
        .unwrap();
    assert_eq!(session.schedule().rows[0].start.date, date("2026-01-07"));
    let reason = session.plan().explain_start(&session.schedule().rows[0]);
    assert!(reason.contains(&supplier.tasks[0].name), "{reason}");
    assert!(reason.contains("Supplier"), "{reason}");
    supplier.tasks[0].duration = WorkDuration::from_minutes(960);
    save_native(&source, &supplier).unwrap();
    let supplier_bytes = fs::read(&source).unwrap();
    let refresh = master::standalone::read(&parent, &child).unwrap().links;
    assert_eq!(initial.entries[1], refresh.entries[1]);
    assert_eq!(refresh.entries[0].boundary().date(), date("2026-01-06"));
    let apply = Command::SetExternalLinks(refresh.clone());
    let (_, preview) = session.preview(apply.clone()).unwrap();
    assert_eq!(preview.rows[0].start.date, date("2026-01-08"));
    assert_eq!(session.schedule().rows[0].start.date, date("2026-01-07"));
    session.execute(apply).unwrap();
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan().external_links, initial);
    session.execute(Command::Redo).unwrap();
    assert!(
        mspdi::export(session.plan())
            .unwrap_err()
            .to_string()
            .contains("external predecessors")
    );
    save_native(&child, session.plan()).unwrap();
    let reopened = open_native_session(&child).unwrap();
    assert_eq!(reopened.plan().external_links, refresh);
    assert_eq!(reopened.schedule().rows[0].start.date, date("2026-01-08"));
    let view = master::MasterView::refresh(&parent, &master);
    assert_eq!(
        view.schedule.unwrap().projects[&b.into()].rows()[0].start,
        reopened.schedule().rows[0].start
    );
    assert_eq!(fs::read(&source).unwrap(), supplier_bytes);
    fs::rename(&source, dir.path().join("moved.jplan")).unwrap();
    let missing = master::standalone::read(&parent, &child);
    assert!(
        missing.is_err()
            || missing.is_ok_and(
                |refresh| refresh.links.entries.is_empty() && !refresh.warnings.is_empty()
            )
    );
    assert_eq!(
        open_native_session(&child).unwrap().schedule().rows[0]
            .start
            .date,
        date("2026-01-08")
    );
}

#[test]
fn tentative_bookings_and_conflict_intervals_use_the_same_capacity_for_preview_and_reopen() {
    use jacaplan_core::{Command, ConflictInterval, FULL_UNITS, LevelOptions, Schedule, Session};
    use jacaplan_formats::{mspdi, open_native_session};
    let mut project = plan("Bookings", &[1, 1]);
    let worker = ResourceId(1);
    project.resources.next_id = 2;
    project.resources.pool.insert(
        worker,
        Resource::new(worker, "Engineer", ResourceKind::Work),
    );
    for task in &mut project.tasks {
        task.duration = WorkDuration::from_minutes(240);
        project
            .resources
            .tasks
            .entry(task.id)
            .or_default()
            .assignments
            .insert(worker, AssignmentAmount::WorkUnits(FULL_UNITS));
    }
    project
        .resources
        .tasks
        .get_mut(&TaskId(2))
        .unwrap()
        .planning
        .assignments
        .entry(worker)
        .or_default()
        .proposed = true;
    let count = |schedule: &Schedule| {
        schedule
            .resources
            .overallocations
            .get(&worker)
            .map_or(0, Vec::len)
    };
    assert_eq!(count(&Schedule::calculate(&project).unwrap()), 0);
    project.resources.leveling.include_proposed = true;
    for (interval, expected) in [
        (ConflictInterval::Minute, 1),
        (ConflictInterval::Hour, 4),
        (ConflictInterval::Day, 0),
        (ConflictInterval::Week, 0),
        (ConflictInterval::Month, 0),
    ] {
        project.resources.leveling.interval = interval;
        let schedule = Schedule::calculate(&project).unwrap();
        assert_eq!(count(&schedule), expected, "{}", interval.label());
        assert_eq!(
            schedule.resources.assignments[&worker]
                .iter()
                .map(|row| row.work.minutes())
                .sum::<u64>(),
            480
        );
        assert!(
            schedule.resources.assignments[&worker]
                .iter()
                .all(|row| row.actual_work.is_zero())
        );
    }
    assert!(
        mspdi::export(&project)
            .unwrap_err()
            .to_string()
            .contains("proposed bookings")
    );
    project.resources.leveling = LevelOptions::default();
    let mut session = Session::new(project).unwrap();
    let options = LevelOptions {
        interval: ConflictInterval::Hour,
        include_proposed: true,
        from: Some(date("2026-01-05")),
        through: Some(date("2026-01-05")),
        ..LevelOptions::default()
    };
    let (_, preview) = session
        .preview(Command::ApplyLeveling(options.clone()))
        .unwrap();
    assert_eq!(
        preview.rows[1].start.datetime().to_string(),
        "2026-01-05 13:00:00"
    );
    assert_eq!(
        session.schedule().rows[1].start.datetime().to_string(),
        "2026-01-05 08:00:00"
    );
    session
        .execute(Command::ApplyLeveling(options.clone()))
        .unwrap();
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan().resources.leveling, LevelOptions::default());
    session.execute(Command::Redo).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("capacity.jplan");
    save_native(&path, session.plan()).unwrap();
    let reopened = open_native_session(&path).unwrap();
    assert_eq!(reopened.plan().resources.leveling, options);
    assert_eq!(reopened.schedule().rows, preview.rows);
}

#[test]
fn leveling_order_and_window_are_independent() {
    use jacaplan_core::{Command, FULL_UNITS, LevelOptions, LevelOrder, Session};
    let mut project = plan("Bookings", &[1, 1, 1, 1]);
    let worker = ResourceId(1);
    project.resources.next_id = 2;
    project.resources.pool.insert(
        worker,
        Resource::new(worker, "Engineer", ResourceKind::Work),
    );
    for task in &project.tasks {
        project
            .resources
            .tasks
            .entry(task.id)
            .or_default()
            .assignments
            .insert(worker, AssignmentAmount::WorkUnits(FULL_UNITS));
    }
    project
        .resources
        .tasks
        .get_mut(&TaskId(2))
        .unwrap()
        .planning
        .priority = 800;
    project.task_rules.entry(TaskId(3)).or_default().deadline =
        Some("2026-01-05T17:00:00".parse().unwrap());
    project.task_rules.entry(TaskId(4)).or_default().constraint = Some(DateConstraint {
        kind: ConstraintKind::StartNoEarlier,
        at: "2026-01-09T08:00:00".parse().unwrap(),
    });
    let session = Session::new(project).unwrap();
    for (order, first) in [
        (LevelOrder::Id, 0),
        (LevelOrder::Priority, 1),
        (LevelOrder::Standard, 2),
    ] {
        let (_, proposed) = session
            .preview(Command::ApplyLeveling(LevelOptions {
                order,
                from: Some(date("2026-01-05")),
                through: Some(date("2026-01-07")),
                ..LevelOptions::default()
            }))
            .unwrap();
        assert_eq!(
            proposed.rows[first].start.date,
            date("2026-01-05"),
            "{}",
            order.label()
        );
        assert_eq!(proposed.rows[3].start.date, date("2026-01-09"));
    }
}

#[test]
fn saved_master_reloads_its_sources_and_schedules_into_the_successors_calendar() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("launch.jmaster");
    let mut design = plan("Design", &[1]);
    let mut launch = plan("Launch", &[1, 1]);
    launch.calendar = Calendar {
        holidays: [(date("2026-01-06"), "Holiday".into())].into(),
        ..Calendar::default()
    };
    launch.tasks[1].predecessors.push(TaskId(1));
    file(directory.path(), "design.jplan", &design);
    file(directory.path(), "launch.jplan", &launch);
    let mut opened = master::MasterFile::new("Launch program");
    let a = opened.add_project("design.jplan".into()).unwrap();
    let b = opened.add_project("launch.jplan".into()).unwrap();
    opened.links.push(edge(a, 1, b, 1));
    let revision = master::save(&path, &opened, None).unwrap();
    let (reopened, disk_revision) = master::open(&path).unwrap();
    assert_eq!(reopened, opened);
    assert_eq!(disk_revision, revision);
    let source_before = fs::read(directory.path().join("launch.jplan")).unwrap();
    let view = master::MasterView::refresh(&path, &reopened);
    assert!(view.is_complete(), "{:?}", view.problems);
    let schedule = view.schedule.unwrap();
    assert_eq!(
        schedule.projects[&a.into()].rows()[0]
            .finish
            .datetime()
            .to_string(),
        "2026-01-05 17:00:00"
    );
    assert_eq!(
        schedule.projects[&b.into()].rows()[0]
            .start
            .datetime()
            .to_string(),
        "2026-01-07 08:00:00"
    );
    assert_eq!(
        schedule.projects[&b.into()].rows()[1].start.date,
        date("2026-01-08")
    );
    assert_eq!(
        schedule.projects[&b.into()].start().unwrap().date(),
        date("2026-01-07")
    );
    assert_eq!(
        schedule.projects[&b.into()].rows().len(),
        launch.tasks.len()
    );
    assert!(matches!(
        schedule.links[0].1,
        ExternalLinkStatus::Satisfied { .. }
    ));
    let upstream = schedule.linked_network(&a.into()).unwrap();
    let downstream = schedule.linked_network(&b.into()).unwrap();
    let (&launch_task, launch_ref) = upstream.external.iter().next().unwrap();
    let (&design_task, design_ref) = downstream.external.iter().next().unwrap();
    assert_eq!(launch_ref.project, b.into());
    assert_eq!(design_ref.project, a.into());
    let launch_index = upstream.plan.index(launch_task).unwrap();
    assert!(
        upstream.plan.tasks[launch_index]
            .predecessors
            .contains(&TaskId(1))
    );
    assert_eq!(
        upstream.schedule.rows[launch_index].start,
        schedule.projects[&b.into()].rows()[0].start
    );
    assert!(downstream.plan.tasks[0].predecessors.contains(&design_task));
    assert_eq!(
        downstream.schedule.rows[0].start,
        schedule.projects[&b.into()].rows()[0].start
    );
    let diagram = jacaplan_core::NetworkDiagram::new(
        &downstream.plan,
        &downstream.schedule,
        &downstream.plan.network_layout,
    );
    assert!(
        diagram.incoming[0]
            .iter()
            .any(|link| downstream.plan.tasks[link.source].id == design_task)
    );
    assert_eq!(
        master::relative_path(&path, &directory.path().join("launch.jplan")),
        Path::new("launch.jplan")
    );

    design.tasks[0].duration = WorkDuration::from_minutes(1440);
    file(directory.path(), "design.jplan", &design);
    let view = master::MasterView::refresh(&path, &reopened);
    assert!(view.is_complete(), "{:?}", view.problems);
    assert_eq!(
        view.schedule.unwrap().projects[&b.into()].rows()[0]
            .start
            .date,
        date("2026-01-08")
    );
    assert_eq!(
        fs::read(directory.path().join("launch.jplan")).unwrap(),
        source_before
    );

    let stale = master::save(&path, &reopened, Some("stale")).unwrap_err();
    assert!(matches!(
        stale.downcast_ref::<NativeSaveConflict>(),
        Some(NativeSaveConflict::Changed)
    ));
}

#[test]
fn master_rejects_task_cycles_but_accepts_links_in_both_project_directions() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("master.jmaster");
    for name in ["a", "b"] {
        file(
            directory.path(),
            &format!("{name}.jplan"),
            &plan(name, &[1, 1]),
        );
    }
    let mut master = master::MasterFile::new("Bidirectional");
    let a = master.add_project("a.jplan".into()).unwrap();
    let b = master.add_project("b.jplan".into()).unwrap();
    master.links = vec![edge(a, 1, b, 2), edge(b, 1, a, 2)];
    let view = master::MasterView::refresh(&path, &master);
    assert!(view.is_complete(), "{:?}", view.problems);
    let dates = view.schedule.unwrap();
    assert_eq!(
        dates.projects[&a.into()].rows()[1].start.date,
        date("2026-01-06")
    );
    assert_eq!(
        dates.projects[&b.into()].rows()[1].start.date,
        date("2026-01-06")
    );
    master.links = vec![edge(a, 1, b, 1), edge(b, 1, a, 1)];
    let view = master::MasterView::refresh(&path, &master);
    assert!(view.schedule.is_none());
    let detail = view.problems[0].to_string();
    assert!(
        detail.contains("a / Task 1") && detail.contains("b / Task 1"),
        "{detail}"
    );
}

#[test]
fn master_reports_fixed_date_conflicts_and_unresolved_links() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("master.jmaster");
    file(directory.path(), "a.jplan", &plan("A", &[3]));
    let mut b = plan("B", &[1]);
    b.task_rules.entry(TaskId(1)).or_default().constraint = Some(DateConstraint {
        kind: ConstraintKind::MustStart,
        at: "2026-01-05T08:00:00".parse().unwrap(),
    });
    file(directory.path(), "b.jplan", &b);
    let mut master = master::MasterFile::new("Fixed");
    let a = master.add_project("a.jplan".into()).unwrap();
    let b = master.add_project("b.jplan".into()).unwrap();
    let mut link = edge(a, 1, b, 1);
    link.link.kind = LinkType::FinishFinish;
    master.links.push(link.clone());
    let schedule = master::MasterView::refresh(&path, &master)
        .schedule
        .unwrap();
    assert!(
        matches!(schedule.links[0].1, ExternalLinkStatus::Conflict { required, scheduled }
        if required.date() == date("2026-01-07") && scheduled.date() == date("2026-01-05"))
    );

    fs::rename(
        directory.path().join("a.jplan"),
        directory.path().join("moved.jplan"),
    )
    .unwrap();
    let missing = master::MasterView::refresh(&path, &master);
    assert!(!missing.is_complete());
    assert_eq!(missing.schedule.unwrap().projects.len(), 1);
    assert!(
        matches!(&missing.problems[0], master::Problem::ProjectFile { project, .. } if *project == a.into())
    );
    assert!(
        matches!(&missing.problems[1], master::Problem::LinkEndpoint { task } if *task == link.predecessor)
    );
    master.projects[0].path = "moved.jplan".into();
    let repaired = master::MasterView::refresh(&path, &master);
    assert!(repaired.is_complete());
    assert_eq!(master.links[0].predecessor.project, a.into());

    let permitted =
        master::MasterView::refresh_allowed(&path, &master, |path| path.ends_with("b.jplan"));
    assert_eq!(permitted.projects.len(), 1);
    assert!(!permitted.is_complete());
}

fn crew(plan: &mut Plan, rate: u64, max_units: u32, assign: bool) {
    let id = ResourceId(1);
    let mut resource = Resource::new(id, "Installation team", ResourceKind::Work);
    resource.standard_rate = rate;
    resource.max_units = max_units;
    plan.resources.pool.insert(id, resource);
    plan.resources.next_id = 2;
    if assign {
        let mut task = TaskResources::default();
        task.assignments
            .insert(id, AssignmentAmount::WorkUnits(10_000));
        plan.resources.tasks.insert(TaskId(1), task);
    }
}

#[test]
fn shared_pool_rolls_up_bookings_and_detects_cross_project_overallocations() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("master.jmaster");
    for (name, rate) in [("a", 100), ("b", 200)] {
        let mut project = plan(name, &[1]);
        crew(&mut project, rate, 10_000, true);
        file(directory.path(), &format!("{name}.jplan"), &project);
    }
    let mut pool = plan("Crew pool", &[]);
    crew(&mut pool, 4_000, 15_000, false);
    file(directory.path(), "pool.jplan", &pool);
    let mut master = master::MasterFile::new("Shared");
    let a = master.add_project("a.jplan".into()).unwrap();
    let b = master.add_project("b.jplan".into()).unwrap();
    master.pool = Some("pool.jplan".into());
    for project in &mut master.projects {
        project
            .sharing
            .bindings
            .insert(ResourceId(1), ResourceId(1));
    }
    let view = master::MasterView::refresh(&path, &master);
    assert!(view.is_complete(), "{:?}", view.problems);
    let schedule = view.schedule.unwrap();
    let resource = &schedule.shared_resources[0];
    assert_eq!(resource.bookings.len(), 2);
    assert!(
        resource
            .bookings
            .iter()
            .all(|booking| booking.work == WorkDuration::DAY && booking.cost == 32_000)
    );
    assert_eq!(resource.overallocations.len(), 2);
    assert!(resource.overallocations.iter().all(|conflict| {
        conflict.units == 20_000
            && conflict.capacity == 15_000
            && conflict
                .tasks
                .iter()
                .map(|task| task.project.clone())
                .collect::<Vec<_>>()
                == [a.into(), b.into()]
    }));

    master.projects[0].sharing.precedence = PoolPrecedence::Sharer;
    let view = master::MasterView::refresh(&path, &master);
    assert!(view.is_complete());
    let schedule = view.schedule.unwrap();
    let resource = &schedule.shared_resources[0];
    assert!(resource.bookings.iter().all(|booking| booking.cost == 800));
    assert!(
        resource
            .overallocations
            .iter()
            .all(|conflict| conflict.capacity == 10_000)
    );

    master.projects[1].sharing.precedence = PoolPrecedence::Sharer;
    let view = master::MasterView::refresh(&path, &master);
    assert!(view.schedule.is_none());
    assert!(
        view.problems[0]
            .to_string()
            .contains("conflicting definitions")
    );
}

#[test]
fn cross_project_links_support_each_boundary_and_the_predecessors_percentage_duration() {
    use jacaplan_core::LagKind;
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("master.jmaster");
    file(directory.path(), "a.jplan", &plan("A", &[2]));
    file(directory.path(), "b.jplan", &plan("B", &[1]));
    let mut master = master::MasterFile::new("Links");
    let a = master.add_project("a.jplan".into()).unwrap();
    let b = master.add_project("b.jplan".into()).unwrap();
    let cases = [
        (
            LinkType::FinishStart,
            0,
            LagKind::Working,
            "2026-01-07 08:00:00",
        ),
        (
            LinkType::StartStart,
            120,
            LagKind::Working,
            "2026-01-05 10:00:00",
        ),
        (
            LinkType::FinishFinish,
            0,
            LagKind::Working,
            "2026-01-06 17:00:00",
        ),
        (
            LinkType::StartFinish,
            60,
            LagKind::Elapsed,
            "2026-01-05 17:00:00",
        ),
        (
            LinkType::FinishStart,
            50,
            LagKind::Percent,
            "2026-01-08 08:00:00",
        ),
        (
            LinkType::FinishStart,
            50,
            LagKind::ElapsedPercent,
            "2026-01-07 09:30:00",
        ),
    ];
    for (kind, lag, lag_kind, expected) in cases {
        let link = ExternalLink {
            link: Link {
                kind,
                lag,
                lag_kind,
            },
            ..edge(a, 1, b, 1)
        };
        master.links = vec![link];
        let view = master::MasterView::refresh(&path, &master);
        assert!(view.is_complete(), "{:?}", view.problems);
        let schedule = view.schedule.unwrap();
        assert!(
            matches!(schedule.links[0].1,
                ExternalLinkStatus::Satisfied { scheduled, .. } if scheduled.to_string() == expected
            ),
            "{kind:?}, {lag_kind:?}: {:?}",
            schedule.links[0].1
        );
    }
}

#[test]
fn pool_base_calendar_and_dated_capacity_apply_to_every_sharer() {
    use jacaplan_core::{CapacityPeriod, Shift, WorkingCalendar};
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("master.jmaster");
    for name in ["a", "b"] {
        let mut sharer = plan(name, &[2]);
        crew(&mut sharer, 100, 10_000, true);
        sharer
            .resources
            .calendars
            .insert("Pool resource 1".into(), WorkingCalendar::default());
        file(directory.path(), &format!("{name}.jplan"), &sharer);
    }
    let mut pool = plan("Shift pool", &[]);
    crew(&mut pool, 2_000, 20_000, false);
    let crew = pool.resources.pool.get_mut(&ResourceId(1)).unwrap();
    crew.planning.base_calendar = Some("Late shift".into());
    crew.planning.capacity.push(CapacityPeriod {
        from: date("2026-01-05"),
        through: date("2026-01-05"),
        units: 10_000,
    });
    pool.resources.calendars.insert(
        "Late shift".into(),
        WorkingCalendar {
            week: std::array::from_fn(|day| {
                Some(if day < 5 {
                    vec![Shift {
                        start: 600,
                        finish: 1080,
                    }]
                } else {
                    Vec::new()
                })
            }),
            exceptions: Vec::new(),
        },
    );
    file(directory.path(), "pool.jplan", &pool);
    let mut master = master::MasterFile::new("Shift master");
    master.add_project("a.jplan".into()).unwrap();
    master.add_project("b.jplan".into()).unwrap();
    master.pool = Some("pool.jplan".into());
    for project in &mut master.projects {
        project
            .sharing
            .bindings
            .insert(ResourceId(1), ResourceId(1));
    }
    let view = master::MasterView::refresh(&path, &master);
    assert!(view.is_complete(), "{:?}", view.problems);
    let schedule = view.schedule.unwrap();
    let shared = &schedule.shared_resources[0];
    assert!(
        shared
            .bookings
            .iter()
            .all(|booking| booking.start.to_string() == "2026-01-05 10:00:00"
                && booking.finish.to_string() == "2026-01-06 18:00:00")
    );
    assert_eq!(shared.overallocations.len(), 1);
    assert_eq!(
        shared.overallocations[0].start.to_string(),
        "2026-01-05 10:00:00"
    );
    assert_eq!(
        shared.overallocations[0].finish.to_string(),
        "2026-01-05 18:00:00"
    );
}

#[test]
fn external_boundaries_preserve_the_finish_anchor_of_a_linked_project() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("master.jmaster");
    file(directory.path(), "a.jplan", &plan("Supply", &[1]));
    let mut b = plan("Installation", &[1, 1]);
    b.finish_anchor = Some("2026-01-09T17:00:00".parse().unwrap());
    b.tasks[1].predecessors.push(TaskId(1));
    file(directory.path(), "b.jplan", &b);
    let mut master = master::MasterFile::new("Anchors");
    let a = master.add_project("a.jplan".into()).unwrap();
    let b = master.add_project("b.jplan".into()).unwrap();
    master.links.push(edge(a, 1, b, 1));
    let view = master::MasterView::refresh(&path, &master);
    assert!(view.is_complete(), "{:?}", view.problems);
    let schedule = view.schedule.unwrap();
    assert_eq!(
        schedule.projects[&b.into()].start().unwrap().to_string(),
        "2026-01-08 08:00:00"
    );
    assert_eq!(
        schedule.projects[&b.into()].finish().unwrap().to_string(),
        "2026-01-09 17:00:00"
    );
    assert!(matches!(
        schedule.links[0].1,
        ExternalLinkStatus::Satisfied { .. }
    ));
}

fn address(ids: &[u32]) -> ProjectPath {
    match ids {
        &[id] => ProjectId(id).into(),
        path => ProjectPath::Nested(path.iter().copied().map(ProjectId).collect()),
    }
}

fn nested_edge(predecessor: &[u32], successor: &[u32]) -> ExternalLink {
    ExternalLink {
        predecessor: TaskRef {
            project: address(predecessor),
            task: TaskId(1),
        },
        successor: TaskRef {
            project: address(successor),
            task: TaskId(1),
        },
        link: Link::default(),
    }
}

#[test]
fn nested_master_resolves_local_and_cross_branch_links_without_reusing_project_ids() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let build = root.join("build");
    let components = build.join("components");
    fs::create_dir_all(&components).unwrap();
    file(&build, "design.jplan", &plan("Design", &[1]));
    file(&components, "assembly.jplan", &plan("Assembly", &[2]));
    file(root, "launch.jplan", &plan("Launch", &[1]));

    let mut fabrication = master::MasterFile::new("Fabrication");
    fabrication.add_project("assembly.jplan".into()).unwrap();
    master::save(&components.join("fabrication.jmaster"), &fabrication, None).unwrap();
    let mut production = master::MasterFile::new("Production");
    production.add_project("design.jplan".into()).unwrap();
    production
        .add_project("components/fabrication.jmaster".into())
        .unwrap();
    production.links.push(nested_edge(&[1], &[2, 1]));
    master::save(&build.join("production.jmaster"), &production, None).unwrap();
    let mut program = master::MasterFile::new("Program");
    program
        .add_project("build/production.jmaster".into())
        .unwrap();
    program.add_project("launch.jplan".into()).unwrap();
    program.links.push(nested_edge(&[1, 2, 1], &[2]));
    let path = root.join("program.jmaster");
    master::save(&path, &program, None).unwrap();

    let (mut program, revision) = master::open(&path).unwrap();
    let raw: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(raw["version"], 1);
    assert_eq!(
        raw["links"][0]["predecessor"]["project"],
        serde_json::json!([1, 2, 1])
    );
    assert_eq!(raw["links"][0]["successor"]["project"], 2);
    let view = master::MasterView::refresh(&path, &program);
    assert!(view.is_complete(), "{:?}", view.problems);
    assert_eq!(
        view.entries
            .iter()
            .map(|entry| entry.project.to_string())
            .collect::<Vec<_>>(),
        ["1", "1/1", "1/2", "1/2/1", "2"]
    );
    let schedule = view.schedule.unwrap();
    assert_eq!(
        schedule.projects[&address(&[1, 2, 1])]
            .start()
            .unwrap()
            .date(),
        date("2026-01-06")
    );
    assert_eq!(
        schedule.projects[&address(&[2])].start().unwrap().date(),
        date("2026-01-08")
    );
    let span = schedule.span(&address(&[1]));
    assert_eq!((span.projects, span.tasks), (2, 2));
    assert_eq!(span.finish.unwrap().date(), date("2026-01-07"));
    assert!(
        view.links
            .iter()
            .all(|entry| matches!(entry.status, Some(ExternalLinkStatus::Satisfied { .. })))
    );
    assert_eq!(view.links[1].owner, Some(address(&[1])));

    let mut revised = plan("Design", &[3]);
    revised.start = date("2026-01-05");
    file(&build, "design.jplan", &revised);
    let view = master::MasterView::refresh(&path, &program);
    assert!(view.is_complete(), "{:?}", view.problems);
    assert_eq!(
        view.schedule.unwrap().projects[&address(&[2])]
            .start()
            .unwrap()
            .date(),
        date("2026-01-12")
    );

    program.links.push(nested_edge(&[2], &[1, 1]));
    let view = master::MasterView::refresh(&path, &program);
    assert!(view.schedule.is_none());
    assert!(
        view.problems[0]
            .to_string()
            .to_lowercase()
            .contains("circular dependencies"),
        "{:?}",
        view.problems
    );
    program.remove_project(ProjectId(1));
    assert!(program.links.is_empty());
    master::save(&path, &program, Some(&revision)).unwrap();
}

#[test]
fn nested_master_paths_detect_ancestor_loops_and_duplicate_leaf_files() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let branch = root.join("branch");
    fs::create_dir(&branch).unwrap();
    file(root, "work.jplan", &plan("Work", &[1]));
    let mut top = master::MasterFile::new("Top");
    top.add_project("work.jplan".into()).unwrap();
    top.add_project("branch/child.jmaster".into()).unwrap();
    let path = root.join("top.jmaster");
    master::save(&path, &top, None).unwrap();
    let mut child = master::MasterFile::new("Child");
    child.add_project("../work.jplan".into()).unwrap();
    child.add_project("../top.jmaster".into()).unwrap();
    let child_path = branch.join("child.jmaster");
    master::save(&child_path, &child, None).unwrap();
    let view = master::MasterView::refresh(&path, &top);
    assert!(!view.is_complete());
    assert_eq!(view.projects.len(), 1);
    assert_eq!(view.masters.len(), 1);
    assert_eq!(view.problems.len(), 2);
    assert!(view.problems[0].to_string().contains("already linked"));
    assert!(view.problems[1].to_string().contains("ancestor"));

    fs::rename(&child_path, branch.join("renamed.jmaster")).unwrap();
    let missing = master::MasterView::refresh(&path, &top);
    assert!(
        matches!(&missing.problems[0], master::Problem::ProjectFile { project, .. } if *project == address(&[2]))
    );
    top.projects[1].path = "branch/renamed.jmaster".into();
    child.remove_project(ProjectId(2));
    child.projects[0].path = "new.jplan".into();
    file(&branch, "new.jplan", &plan("Child task", &[1]));
    master::save(&branch.join("renamed.jmaster"), &child, None).unwrap();
    let recovered = master::MasterView::refresh(&path, &top);
    assert!(recovered.is_complete(), "{:?}", recovered.problems);
    assert_eq!(
        recovered.projects[&address(&[2, 1])].plan.name,
        "Child task"
    );
}

#[test]
fn nested_resource_pools_merge_by_file_and_keep_distinct_resource_namespaces() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let branch = root.join("branch");
    fs::create_dir(&branch).unwrap();
    for leaf in ["a", "b", "c", "d"] {
        let mut project = plan(leaf, &[1]);
        crew(&mut project, 100, 10_000, true);
        file(root, &format!("{leaf}.jplan"), &project);
    }
    let mut shared = plan("Main pool", &[]);
    crew(&mut shared, 1_000, 20_000, false);
    file(root, "pool.jplan", &shared);
    let mut other = plan("Regional pool", &[]);
    crew(&mut other, 3_000, 10_000, false);
    file(&branch, "regional.jplan", &other);
    for (master_name, leaf, pool) in [
        ("inherited", "b", None),
        ("regional", "c", Some("regional.jplan")),
        ("same", "d", Some("../pool.jplan")),
    ] {
        let mut file = master::MasterFile::new(master_name);
        file.add_project(format!("../{leaf}.jplan").into()).unwrap();
        file.pool = pool.map(Into::into);
        file.projects[0]
            .sharing
            .bindings
            .insert(ResourceId(1), ResourceId(1));
        master::save(&branch.join(format!("{master_name}.jmaster")), &file, None).unwrap();
    }
    let mut top = master::MasterFile::new("Pooled program");
    top.add_project("a.jplan".into()).unwrap();
    for name in ["inherited", "regional", "same"] {
        top.add_project(format!("branch/{name}.jmaster").into())
            .unwrap();
    }
    top.pool = Some("pool.jplan".into());
    top.projects[0]
        .sharing
        .bindings
        .insert(ResourceId(1), ResourceId(1));
    let path = root.join("top.jmaster");
    master::save(&path, &top, None).unwrap();
    let view = master::MasterView::refresh(&path, &top);
    assert!(view.is_complete(), "{:?}", view.problems);
    assert_eq!(view.pools.len(), 2);
    let schedule = view.schedule.unwrap();
    let main = &schedule.shared_resources[0];
    assert_eq!(main.pool, PoolScope::Root);
    assert_eq!(main.bookings.len(), 3);
    assert!(main.bookings.iter().all(|booking| booking.cost == 8_000));
    assert!(
        main.overallocations
            .iter()
            .all(|entry| entry.units == 30_000 && entry.capacity == 20_000)
    );
    assert_eq!(main.overallocations.len(), 2);
    let regional = &schedule.shared_resources[1];
    assert_eq!(regional.pool, PoolScope::Nested(address(&[3])));
    assert_eq!(regional.resource, main.resource);
    assert_eq!(regional.bookings[0].cost, 24_000);
    assert!(regional.overallocations.is_empty());
}

#[test]
fn master_source_saves_check_all_revisions_before_replacing_any_files() {
    use jacaplan_formats::{open_native, open_native_snapshot};
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("program.jmaster");
    let a = directory.path().canonicalize().unwrap().join("a.jplan");
    let b = directory.path().canonicalize().unwrap().join("b.jplan");
    let base_a = plan("A", &[1]);
    let base_b = plan("B", &[1]);
    save_native(&a, &base_a).unwrap();
    save_native(&b, &base_b).unwrap();
    let mut master = master::MasterFile::new("Program");
    master.add_project("a.jplan".into()).unwrap();
    master.add_project("b.jplan".into()).unwrap();
    let revision = master::save(&path, &master, None).unwrap();
    let a_revision = open_native_snapshot(&a).unwrap().1;
    let b_revision = open_native_snapshot(&b).unwrap().1;

    let mut edit_a = base_a.clone();
    edit_a.tasks[0].name = "Edited A".into();
    let mut edit_b = base_b.clone();
    edit_b.tasks[0].name = "Edited B".into();
    let drafts = [
        (
            a.clone(),
            master::SourceEdit {
                plan: &edit_a,
                revision: &a_revision,
            },
        ),
        (
            b.clone(),
            master::SourceEdit {
                plan: &edit_b,
                revision: &b_revision,
            },
        ),
    ]
    .into_iter()
    .collect();
    let preview = master::MasterView::refresh_with_edits(&path, &master, &drafts, false);
    assert!(preview.is_complete());
    assert_eq!(
        preview.schedule.unwrap().projects[&address(&[2])]
            .plan()
            .tasks[0]
            .name,
        "Edited B"
    );
    assert_eq!(open_native(&b).unwrap(), base_b);

    #[cfg(unix)]
    {
        let alias = a.with_file_name("alias.jplan");
        std::os::unix::fs::symlink("a.jplan", &alias).unwrap();
        let duplicates = [a.clone(), alias]
            .into_iter()
            .map(|p| {
                (
                    p,
                    master::SourceEdit {
                        plan: &edit_a,
                        revision: &a_revision,
                    },
                )
            })
            .collect();
        let error = master::save_with_sources(&path, &master, Some(&revision), true, &duplicates)
            .err()
            .unwrap();
        assert!(error.to_string().contains("same save destination"));
        assert_eq!(open_native(&a).unwrap(), base_a);
    }
    let mut concurrent = base_b;
    concurrent.tasks[0].name = "Concurrent B".into();
    save_native(&b, &concurrent).unwrap();
    assert!(master::save_with_sources(&path, &master, Some(&revision), true, &drafts).is_err());
    assert_eq!(open_native(&a).unwrap(), base_a);
    assert_eq!(open_native(&b).unwrap(), concurrent);
    assert_eq!(master::open(&path).unwrap().1, revision);

    let fresh_revision = open_native_snapshot(&b).unwrap().1;
    let updated = drafts
        .into_iter()
        .map(|(path, mut edit)| {
            if path == b {
                edit.revision = &fresh_revision;
            }
            (path, edit)
        })
        .collect();
    let saved =
        master::save_with_sources(&path, &master, Some(&revision), false, &updated).unwrap();
    assert!(saved.failure.is_none());
    assert!(saved.master_revision.is_none());
    assert_eq!(saved.sources.len(), 2);
    assert_eq!(open_native(&a).unwrap(), edit_a);
    assert_eq!(open_native(&b).unwrap(), edit_b);
}

#[test]
fn read_only_nested_links_preserve_the_source_and_mark_a_staged_edit() {
    use jacaplan_formats::open_native_snapshot;
    let directory = tempfile::tempdir().unwrap();
    let source_path = directory.path().join("source.jplan");
    file(directory.path(), "source.jplan", &plan("Plan", &[1]));
    let mut nested = master::MasterFile::new("Nested");
    nested.add_project("source.jplan".into()).unwrap();
    master::save(&directory.path().join("nested.jmaster"), &nested, None).unwrap();
    let mut root = master::MasterFile::new("Root");
    root.add_project("nested.jmaster".into()).unwrap();
    root.projects[0].read_only = true;
    let root_path = directory.path().join("root.jmaster");
    master::save(&root_path, &root, None).unwrap();
    let raw: serde_json::Value = serde_json::from_slice(&fs::read(&root_path).unwrap()).unwrap();
    assert_eq!(raw["version"], 1);
    assert!(master::open(&root_path).unwrap().0.projects[0].read_only);

    let view = master::MasterView::refresh(&root_path, &root);
    assert!(view.is_complete());
    assert!(view.entries.iter().all(|entry| entry.read_only));
    let (mut dirty, revision) = open_native_snapshot(&source_path).unwrap();
    dirty.tasks[0].name = "Pending edit".into();
    let drafts = [(
        source_path.canonicalize().unwrap(),
        master::SourceEdit {
            plan: &dirty,
            revision: &revision,
        },
    )]
    .into_iter()
    .collect();
    let view = master::MasterView::refresh_with_edits(&root_path, &root, &drafts, false);
    assert!(
        matches!(&view.problems[0], master::Problem::SourceReadOnly { project } if *project == address(&[1, 1]))
    );
}

fn pooled_pair(
    directory: &Path,
    a: &Plan,
    b: &Plan,
) -> (master::MasterFile, ProjectPath, ProjectPath) {
    file(directory, "a.jplan", a);
    file(directory, "b.jplan", b);
    let mut pool = plan("Crew pool", &[]);
    crew(&mut pool, 4000, 10_000, false);
    file(directory, "pool.jplan", &pool);
    let mut master = master::MasterFile::new("Shared schedule");
    let a = master.add_project("a.jplan".into()).unwrap().into();
    let b = master.add_project("b.jplan".into()).unwrap().into();
    master.pool = Some("pool.jplan".into());
    for project in &mut master.projects {
        project
            .sharing
            .bindings
            .insert(ResourceId(1), ResourceId(1));
    }
    (master, a, b)
}

fn scheduled_master(
    path: &Path,
    file: &master::MasterFile,
) -> jacaplan_core::master::MasterSchedule {
    let view = master::MasterView::refresh(path, file);
    assert!(view.is_complete(), "{:?}", view.problems);
    view.schedule.unwrap()
}

#[test]
fn pooled_leveling_persists_and_propagates_later_bookings_without_editing_sources() {
    use jacaplan_core::master::PoolLeveling;
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let path = root.join("master.jmaster");
    let mut first = plan("First", &[1]);
    let mut second = plan("Second", &[1]);
    crew(&mut first, 100, 10_000, true);
    crew(&mut second, 100, 10_000, true);
    let (mut master, a, b) = pooled_pair(root, &first, &second);
    master.projects[0].priority = Some(100);
    master.projects[1].priority = Some(900);
    file(root, "successor.jplan", &plan("Successor", &[1]));
    let c = master.add_project("successor.jplan".into()).unwrap();
    master.links.push(ExternalLink {
        predecessor: TaskRef {
            project: a.clone(),
            task: TaskId(1),
        },
        successor: TaskRef {
            project: c.into(),
            task: TaskId(1),
        },
        link: Link::default(),
    });

    let before = scheduled_master(&path, &master);
    assert_eq!(before.shared_resources[0].overallocations.len(), 2);
    assert_eq!(
        before.projects[&c.into()].rows()[0].start.date,
        date("2026-01-06")
    );

    master.pool_leveling = Some(PoolLeveling::default());
    master::save(&path, &master, None).unwrap();
    let (mut master, revision) = master::open(&path).unwrap();
    let after = scheduled_master(&path, &master);
    assert!(after.shared_resources[0].overallocations.is_empty());
    assert_eq!(after.projects[&b].rows()[0].start.date, date("2026-01-05"));
    let shifted = &after.projects[&a].rows()[0];
    assert_eq!(shifted.start.date, date("2026-01-06"));
    assert!(shifted.leveling_delay);
    assert_eq!(
        after.projects[&c.into()].rows()[0].start.date,
        date("2026-01-07")
    );
    assert!(matches!(
        after.links[0].1,
        ExternalLinkStatus::Satisfied { .. }
    ));
    assert_eq!(
        jacaplan_formats::open_native(&root.join("a.jplan")).unwrap(),
        first
    );
    assert_eq!(
        jacaplan_formats::open_native(&root.join("b.jplan")).unwrap(),
        second
    );

    master.pool_leveling = None;
    master::save(&path, &master, Some(&revision)).unwrap();
    let (master, _) = master::open(&path).unwrap();
    let cleared = scheduled_master(&path, &master);
    assert_eq!(cleared.shared_resources, before.shared_resources);
    assert_eq!(cleared.projects[&a].rows(), before.projects[&a].rows());
}

#[test]
fn native_facility_reservation_preserves_occupancy_separately_from_work() {
    use jacaplan_core::{
        Resource, ResourceKind, Shift, TaskResources, WorkingCalendar,
        facilities::{self, CapacityClass, Reservation},
    };
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let mut project = plan("Environmental pilot", &[1]);
    let task = project.tasks[0].id;
    let chamber = ResourceId(1);
    let mut asset = Resource::new(chamber, "Chamber", ResourceKind::Work);
    asset.planning.capacity_class = CapacityClass::Facility;
    asset.planning.calendar = WorkingCalendar {
        week: std::array::from_fn(|_| {
            Some(vec![Shift {
                start: 0,
                finish: 1440,
            }])
        }),
        exceptions: Vec::new(),
    };
    project.resources.pool.insert(chamber, asset);
    project.resources.next_id = 2;
    let mut settings = TaskResources::default();
    settings.planning.facility_reservations.insert(
        chamber,
        Reservation {
            units: 1,
            contiguous: true,
            length: WorkDuration::from_minutes(48 * 60),
        },
    );
    project.resources.tasks.insert(task, settings);
    file(root, "facility.jplan", &project);
    let reopened = jacaplan_formats::open_native(&root.join("facility.jplan")).unwrap();
    let session = jacaplan_core::Session::new(reopened).unwrap();
    let usage = facilities::occupancy(session.plan(), session.schedule(), chamber).unwrap();
    assert_eq!(usage.bookings.len(), 1);
    assert_eq!(
        (usage.bookings[0].span.finish - usage.bookings[0].span.start).num_hours(),
        48
    );
    assert!(
        !session
            .schedule()
            .resources
            .assignments
            .contains_key(&chamber)
    );
    assert!(
        jacaplan_formats::mspdi::export(session.plan())
            .unwrap_err()
            .to_string()
            .contains("facility reservations")
    );
}

#[test]
fn pooled_leveling_obeys_protected_bookings_range_and_available_slack() {
    use jacaplan_core::master::PoolLeveling;
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let path = root.join("master.jmaster");
    let mut first = plan("Protected project", &[1]);
    let mut second = plan("Project with slack", &[1, 3]);
    crew(&mut first, 100, 10_000, true);
    crew(&mut second, 100, 10_000, true);
    let (mut master, a, b) = pooled_pair(root, &first, &second);
    master.projects[0].read_only = true;
    master.projects[1].priority = Some(1000);
    master.pool_leveling = Some(PoolLeveling::default());
    let protected = scheduled_master(&path, &master);
    assert_eq!(protected.shared_resources[0].overallocations.len(), 2);

    master.projects[1].priority = None;
    master.pool_leveling = Some(PoolLeveling {
        from: Some(date("2026-01-06")),
        through: Some(date("2026-01-07")),
        ..Default::default()
    });
    let excluded = scheduled_master(&path, &master);
    assert_eq!(excluded.shared_resources, protected.shared_resources);

    let task = second.resources.tasks.get_mut(&TaskId(1)).unwrap();
    task.planning.priority = 1000;
    file(root, "b.jplan", &second);
    master.pool_leveling = Some(PoolLeveling {
        within_slack: true,
        ..Default::default()
    });
    assert_eq!(
        scheduled_master(&path, &master).shared_resources,
        protected.shared_resources
    );

    second
        .resources
        .tasks
        .get_mut(&TaskId(1))
        .unwrap()
        .planning
        .priority = 500;
    file(root, "b.jplan", &second);
    let leveled = scheduled_master(&path, &master);
    assert!(leveled.shared_resources[0].overallocations.is_empty());
    assert_eq!(leveled.projects[&a].rows(), protected.projects[&a].rows());
    assert_eq!(
        leveled.projects[&b].finish(),
        protected.projects[&b].finish()
    );
    assert_eq!(
        leveled.projects[&b].rows()[0].start.date,
        date("2026-01-06")
    );

    second.tasks[1].predecessors.push(TaskId(1));
    file(root, "b.jplan", &second);
    let no_slack = scheduled_master(&path, &master);
    assert_eq!(no_slack.shared_resources[0].overallocations.len(), 2);
}

#[test]
fn pooled_leveling_splits_group_work_or_moves_only_the_conflicting_assignment() {
    use jacaplan_core::master::PoolLeveling;
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let path = root.join("master.jmaster");
    let mut first = plan("Fixed appointment", &[1]);
    let mut second = plan("Two workers", &[1]);
    first.tasks[0].duration = WorkDuration::from_minutes(120);
    first.task_rules.entry(TaskId(1)).or_default().constraint = Some(DateConstraint {
        kind: ConstraintKind::MustStart,
        at: "2026-01-05T10:00:00".parse().unwrap(),
    });
    crew(&mut first, 100, 10_000, true);
    crew(&mut second, 100, 10_000, true);
    let private = ResourceId(2);
    second.resources.pool.insert(
        private,
        Resource::new(private, "Second worker", ResourceKind::Work),
    );
    second.resources.next_id = 3;
    second
        .resources
        .tasks
        .get_mut(&TaskId(1))
        .unwrap()
        .assignments
        .insert(private, AssignmentAmount::WorkUnits(10_000));
    let (mut master, a, b) = pooled_pair(root, &first, &second);
    master.pool_leveling = Some(PoolLeveling {
        split: true,
        ..Default::default()
    });
    let split = scheduled_master(&path, &master);
    assert!(split.shared_resources[0].overallocations.is_empty());
    assert_eq!(
        split.projects[&a].rows()[0].start.datetime().to_string(),
        "2026-01-05 10:00:00"
    );
    let worked = &split.projects[&b].rows()[0];
    assert_eq!(worked.start.datetime().to_string(), "2026-01-05 08:00:00");
    assert_eq!(worked.finish.datetime().to_string(), "2026-01-06 10:00:00");
    assert_eq!(worked.leveling_splits.len(), 1);
    assert_eq!(
        worked.leveling_splits[0].pause.to_string(),
        "2026-01-05 10:00:00"
    );

    master.pool_leveling = Some(PoolLeveling {
        independent: true,
        ..Default::default()
    });
    let independent = scheduled_master(&path, &master);
    assert!(independent.shared_resources[0].overallocations.is_empty());
    let resource = &independent.shared_resources[0];
    let shared = resource
        .bookings
        .iter()
        .find(|booking| booking.task.project == b)
        .unwrap();
    assert_eq!(shared.start.to_string(), "2026-01-05 13:00:00");
    let task = &independent.projects[&b].rows()[0];
    assert_eq!(task.start.datetime().to_string(), "2026-01-05 08:00:00");
    assert!(task.leveling_delay);
    assert!(task.leveling_splits.is_empty());
}

#[test]
fn finish_anchored_pool_leveling_moves_work_earlier() {
    use jacaplan_core::master::PoolLeveling;
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let path = root.join("master.jmaster");
    let mut first = plan("Reserved", &[1]);
    let mut second = plan("Finish-anchored", &[1]);
    crew(&mut first, 100, 10_000, true);
    crew(&mut second, 100, 10_000, true);
    first.start = date("2026-01-09");
    second.finish_anchor = Some("2026-01-09T17:00:00".parse().unwrap());
    let (mut master, a, b) = pooled_pair(root, &first, &second);
    master.projects[0].read_only = true;
    master.pool_leveling = Some(PoolLeveling::default());
    let leveled = scheduled_master(&path, &master);
    assert!(
        leveled.shared_resources[0].overallocations.is_empty(),
        "{:?}",
        leveled.shared_resources[0]
    );
    assert_eq!(
        leveled.projects[&a].rows()[0].start.date,
        date("2026-01-09")
    );
    let row = &leveled.projects[&b].rows()[0];
    assert_eq!(row.finish.date, date("2026-01-08"));
    assert!(row.leveling_offset_minutes < 0);
}
