mod support;

use chrono::{NaiveDate, NaiveTime};
use jacaplan_core::{
    Command, MINUTES_PER_DAY, PlanError, Schedule, Session, StartReason, TaskId, WorkDuration,
};
use jacaplan_formats::{
    mspdi, open_native, open_native_session, open_native_session_snapshot, open_native_snapshot,
    parse_native, save_native,
};

use support::{SAMPLE as NATIVE, sample as session};
const XML: &str = include_str!("../../../examples/parallel-tracks.xml");

#[test]
fn compares_saved_versions_by_confirmed_ids_without_changing_source_bytes() {
    use jacaplan_core::{Resource, ResourceId, ResourceKind};
    use jacaplan_formats::plan_diff::{Entity, Identity, Kind, compare};

    let mut earlier = parse_native(NATIVE).unwrap();
    let old_task = earlier.tasks[1].id;
    let changed_task = earlier.tasks[2].id;
    earlier.tasks[1].name = "Duplicate".into();
    earlier.tasks[2].name = "Duplicate".into();
    let resource = ResourceId(1);
    earlier.resources.pool.insert(
        resource,
        Resource::new(resource, "Engineer", ResourceKind::Work),
    );
    earlier.resources.next_id = 2;
    let mut later = earlier.clone();
    let mut replacement = later.tasks.remove(1);
    replacement.id = TaskId(later.next_id);
    later.next_id += 1;
    let added = replacement.id;
    later.tasks.insert(2, replacement);
    let renamed = later.index(changed_task).unwrap();
    later.tasks[renamed].name = "Acceptance".into();
    later.tasks[renamed].duration = days(2);
    later.tasks.iter_mut().for_each(|task| {
        for predecessor in &mut task.predecessors {
            if *predecessor == old_task {
                *predecessor = added;
            }
        }
    });
    later
        .resources
        .pool
        .get_mut(&resource)
        .unwrap()
        .standard_rate = 23_000;
    let dir = tempfile::tempdir().unwrap();
    let old_path = dir.path().join("earlier.jplan");
    let new_path = dir.path().join("later.jplan");
    save_native(&old_path, &earlier).unwrap();
    save_native(&new_path, &later).unwrap();
    let before = std::fs::read(&old_path).unwrap();
    let after = std::fs::read(&new_path).unwrap();
    let earlier = open_native(&old_path).unwrap();
    let later = open_native(&new_path).unwrap();
    assert!(
        compare(&earlier, &earlier, Identity::Unverified)
            .unwrap()
            .is_empty()
    );
    let differences = compare(&earlier, &later, Identity::SharedIds).unwrap();
    let a = Session::new(earlier.clone()).unwrap();
    let b = Session::new(later.clone()).unwrap();
    for identity in [Identity::SharedIds, Identity::Unverified] {
        assert_eq!(
            jacaplan_formats::plan_diff::compare_sessions(&a, &b, identity),
            compare(&earlier, &later, identity).unwrap()
        );
    }
    for (entity, kind) in [
        (Entity::Task(old_task), Kind::Removed),
        (Entity::Task(added), Kind::Added),
    ] {
        assert!(
            differences
                .iter()
                .any(|row| row.entity == entity && row.kind == kind)
        );
    }
    let task = differences
        .iter()
        .find(|row| row.entity == Entity::Task(changed_task))
        .unwrap();
    assert_eq!(task.before.as_deref(), Some("Duplicate"));
    assert_eq!(task.after.as_deref(), Some("Acceptance"));
    for field in ["Name", "Duration (minutes)", "Finish", "Predecessors"] {
        assert!(
            task.fields
                .iter()
                .any(|change| change.field == field && change.before != change.after),
            "{field}"
        );
    }
    let resource_row = differences
        .iter()
        .find(|row| row.entity == Entity::Resource(resource))
        .unwrap();
    assert!(
        resource_row
            .fields
            .iter()
            .any(|field| field.field == "Standard rate")
    );
    assert!(
        compare(&earlier, &later, Identity::Unverified)
            .unwrap()
            .iter()
            .any(|row| row.entity == Entity::Task(changed_task) && row.kind == Kind::Unverified)
    );
    assert_eq!(std::fs::read(old_path).unwrap(), before);
    assert_eq!(std::fs::read(new_path).unwrap(), after);
}

#[test]
fn native_projects_require_the_jplan_extension() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("Project.JPLAN");
    let plan = parse_native(NATIVE).unwrap();
    save_native(&path, &plan).unwrap();
    assert_eq!(open_native(&path).unwrap(), plan);

    let wrong = directory.path().join("Project.json");
    assert!(save_native(&wrong, &plan).is_err());
    assert!(!wrong.exists());
    std::fs::copy(path, &wrong).unwrap();
    assert!(open_native(&wrong).is_err());
    assert!(open_native_snapshot(&wrong).is_err());
    assert!(open_native_session(&wrong).is_err());
    assert!(open_native_session_snapshot(&wrong).is_err());
}

#[test]
fn native_session_uses_saved_tasks_and_the_original_file_revision() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Example.jplan");
    std::fs::write(&path, NATIVE).unwrap();
    let (plan, revision) = open_native_snapshot(&path).unwrap();
    let (session, session_revision) = open_native_session_snapshot(&path).unwrap();
    assert_eq!(session_revision, revision);
    assert_eq!(session.plan(), &plan);
    assert_eq!(session.schedule(), &Schedule::calculate(&plan).unwrap());

    // Whitespace changes the on-disk revision even when the decoded plan is identical.
    std::fs::write(&path, [NATIVE, b"\n"].concat()).unwrap();
    let (same_plan, changed_revision) = open_native_session_snapshot(&path).unwrap();
    assert_eq!(same_plan.plan(), &plan);
    assert_ne!(changed_revision, revision);

    let mut invalid: serde_json::Value = serde_json::from_slice(NATIVE).unwrap();
    invalid["plan"]["tasks"][0]["id"] = invalid["plan"]["tasks"][1]["id"].clone();
    std::fs::write(&path, serde_json::to_vec(&invalid).unwrap()).unwrap();
    assert!(open_native_session_snapshot(&path).is_err());
}

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 1, day).unwrap()
}

#[test]
fn start_explanation_and_task_csv_use_the_project_day_for_lag() {
    use jacaplan_core::{Dependency, Link, WorkTimeUnits};
    use jacaplan_formats::reports::{CsvReport, csv};

    let mut session = session();
    session
        .execute(Command::SetWorkTimeUnits(WorkTimeUnits {
            minutes_per_day: 540,
            ..WorkTimeUnits::default()
        }))
        .unwrap();
    let task = &session.plan().tasks[2];
    session
        .execute(Command::EditLinked {
            id: task.id,
            name: task.name.clone(),
            duration: None,
            predecessors: vec![Dependency {
                predecessor: TaskId(2),
                link: Link {
                    lag: 480,
                    ..Link::default()
                },
            }],
            dates: None,
        })
        .unwrap();
    let schedule = session.schedule();
    assert!(
        session
            .plan()
            .explain_start(&schedule.rows[2])
            .contains("2FS+8h")
    );
    assert!(csv(session.plan(), schedule, CsvReport::Tasks).contains("2FS+8h"));
}

#[test]
fn a_flexible_boundary_and_seven_and_a_half_hour_day_survive_both_file_formats() {
    use jacaplan_core::{Plan, TaskDuration, WorkTimeUnits};
    let mut session = Session::new(Plan::new("Conversion boundaries", date(5))).unwrap();
    let units = WorkTimeUnits {
        minutes_per_day: 450,
        minutes_per_week: 2250,
        days_per_month: 22,
    };
    session.execute(Command::SetWorkTimeUnits(units)).unwrap();
    let add = |session: &mut Session, name: &str, after: Option<TaskId>| {
        session
            .execute(Command::Add {
                after,
                name: name.into(),
                duration: units.parse_work("1d").unwrap(),
                predecessors: after.into_iter().collect(),
            })
            .unwrap()
            .unwrap()
    };
    let predecessor = add(&mut session, "Review input", None);
    let successor = add(&mut session, "Review", Some(predecessor));
    session
        .execute(Command::SetGanttDate {
            id: successor,
            finish: false,
            at: Some(date(6).and_hms_opt(8, 0, 0).unwrap()),
        })
        .unwrap();
    assert_eq!(session.schedule().rows[1].start.date, date(6));
    session
        .execute(Command::EditLinked {
            id: predecessor,
            name: "Review input".into(),
            duration: Some(TaskDuration::parse_task_entry("3d", units).unwrap()),
            predecessors: vec![],
            dates: None,
        })
        .unwrap();
    assert_eq!(session.schedule().rows[0].duration.minutes(), 1350);
    assert_eq!(session.schedule().rows[1].start.date, date(7));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("review.jplan");
    save_native(&path, session.plan()).unwrap();
    let exchange = mspdi::export(session.plan()).unwrap();
    for plan in [
        open_native(&path).unwrap(),
        mspdi::parse(&exchange).unwrap(),
    ] {
        assert_eq!(plan.work_time_units, units);
        assert_eq!(
            plan.constraint(successor),
            session.plan().constraint(successor)
        );
        let schedule = Schedule::calculate(&plan).unwrap();
        assert_eq!(schedule.rows[1].start, session.schedule().rows[1].start);
        assert_eq!(schedule.rows[1].duration.minutes(), 450);
    }
}

fn days(days: u64) -> WorkDuration {
    WorkDuration::from_minutes(days * MINUTES_PER_DAY)
}

fn edit(
    session: &mut Session,
    id: u32,
    duration: WorkDuration,
    predecessors: Vec<TaskId>,
) -> Result<Option<TaskId>, PlanError> {
    let id = TaskId(id);
    let name = session.plan().tasks[session.plan().index(id).unwrap()]
        .name
        .clone();
    session.execute(Command::Edit {
        id,
        name,
        duration,
        predecessors,
    })
}

#[test]
fn friday_holiday_edit_undo_and_redo() {
    let mut session = session();
    let before = session.schedule().clone();
    assert_eq!(before.rows[1].start.date, date(9));
    assert_eq!(before.rows[1].finish.date, date(9));
    assert_eq!(before.rows[2].start.date, date(13));
    assert_eq!(
        before.rows[2].reason,
        StartReason::Predecessors {
            links: vec![jacaplan_core::Dependency {
                predecessor: TaskId(2),
                link: jacaplan_core::Link::default()
            }],
            finish: before.rows[1].finish,
            skipped: vec![date(10), date(11), date(12)],
        }
    );
    assert!(
        session
            .plan()
            .explain_start(&before.rows[2])
            .contains("Site holiday")
    );
    edit(&mut session, 2, days(2), vec![]).unwrap();
    let after = session.schedule().clone();
    assert_eq!(after.rows[1].finish.date, date(13));
    assert_eq!(after.rows[2].start.date, date(14));
    assert_eq!(after.finish.unwrap().date, date(16));
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.schedule(), &before);
    session.execute(Command::Redo).unwrap();
    assert_eq!(session.schedule(), &after);
}

#[test]
fn overnight_gap_does_not_give_a_driving_milestone_slack() {
    let mut session = session();
    let milestone = session
        .execute(Command::Add {
            after: Some(TaskId(2)),
            name: "Bench ready".into(),
            duration: WorkDuration::ZERO,
            predecessors: Vec::new(),
        })
        .unwrap()
        .unwrap();
    edit(
        &mut session,
        milestone.0,
        WorkDuration::ZERO,
        vec![TaskId(2)],
    )
    .unwrap();
    edit(&mut session, 3, days(3), vec![milestone]).unwrap();
    let timing = &session.schedule().rows[session.plan().index(milestone).unwrap()];
    assert_eq!(timing.start.date, date(9));
    assert_eq!(
        timing.start.time,
        NaiveTime::from_hms_opt(17, 0, 0).unwrap()
    );
    assert!(timing.critical());
}

#[test]
fn summaries_milestone_and_critical_slack() {
    let session = session();
    let rows = &session.schedule().rows;
    assert_eq!(
        (rows[0].start.date, rows[0].finish.date, rows[0].duration),
        (date(9), date(15), days(4))
    );
    assert_eq!(
        (rows[3].start.date, rows[3].finish.date, rows[3].duration),
        (date(9), date(13), days(2))
    );
    assert_eq!(rows[6].finish, rows[6].start);
    assert_eq!(rows[6].finish, rows[2].finish);
    assert_eq!(
        rows.iter().map(|item| item.slack).collect::<Vec<_>>(),
        [
            None,
            Some(days(0)),
            Some(days(0)),
            None,
            Some(days(2)),
            Some(days(2)),
            Some(days(0))
        ]
    );
}

#[test]
fn rejected_cycle_names_its_tasks_and_does_not_change_history() {
    let mut session = session();
    let original = session.plan().clone();
    let error = edit(&mut session, 2, days(1), vec![TaskId(3)]).unwrap_err();
    assert!(matches!(error, PlanError::Cycle(_)));
    let text = error.to_string();
    assert!(text.contains("Task A") && text.contains("Task B") && !text.contains("Release"));
    assert_eq!(session.plan(), &original);
    assert!(!session.can_undo());
}

#[test]
fn outline_edits_keep_ids_and_links() {
    let mut session = session();
    session
        .execute(Command::Move {
            id: TaskId(4),
            down: false,
        })
        .unwrap();
    assert_eq!(
        session.plan().tasks[..3]
            .iter()
            .map(|task| task.id.0)
            .collect::<Vec<_>>(),
        [4, 5, 6]
    );
    session.execute(Command::Outdent(TaskId(5))).unwrap();
    assert_eq!(session.plan().tasks[2].id, TaskId(5));
    assert_eq!(session.plan().tasks[1].predecessors, [TaskId(5)]);
    session.execute(Command::Indent(TaskId(5))).unwrap();
    assert_eq!(session.plan().tasks[2].depth, 1);
    let added = session
        .execute(Command::Add {
            after: Some(TaskId(7)),
            name: "Next".into(),
            duration: WorkDuration::ZERO,
            predecessors: Vec::new(),
        })
        .unwrap();
    assert_eq!(added, Some(TaskId(8)));
    session.execute(Command::Undo).unwrap();
    assert_ne!(
        session
            .execute(Command::Add {
                after: None,
                name: "New".into(),
                duration: WorkDuration::DAY,
                predecessors: Vec::new(),
            })
            .unwrap(),
        added
    );
}

#[test]
fn native_save_overwrite_reopen_and_version_check() {
    let mut session = session();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Plan.jplan");
    save_native(&path, session.plan()).unwrap();
    edit(&mut session, 2, "1.5h".parse().unwrap(), vec![]).unwrap();
    assert_eq!(session.plan().tasks[1].duration.minutes(), 90);
    save_native(&path, session.plan()).unwrap();
    let reopened = open_native(&path).unwrap();
    assert_eq!(&reopened, session.plan());
    assert_eq!(&Schedule::calculate(&reopened).unwrap(), session.schedule());
    let bytes = std::fs::read(&path).unwrap();
    let mut file: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let current = jacaplan_formats::NATIVE_VERSION;
    assert_eq!(file["version"], current);
    assert_eq!(current, 1);
    for version in [0, 2, 82] {
        file["version"] = version.into();
        let data = serde_json::to_vec(&file).unwrap();
        std::fs::write(&path, &data).unwrap();
        let error = parse_native(&data).unwrap_err().to_string();
        assert!(error.contains(&format!("version {version}")));
        assert!(error.contains(&format!("only version {current}")));
        assert!(open_native_session_snapshot(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), data);
    }
}

#[test]
fn initial_release_writes_only_version_one_and_rejects_other_file_versions() {
    use jacaplan_core::{master::PoolLeveling, report::ReportTemplate};
    use jacaplan_formats::{
        master::{self, MasterFile},
        open_recovery,
        report_layout::{self, ReportLayout},
        save_recovery,
        spreadsheet_map::{Dataset, Mapping},
        template,
    };
    use std::fs;

    let dir = tempfile::tempdir().unwrap();
    let plan = parse_native(NATIVE).unwrap();
    let template_path = dir.path().join("example.jtemplate");
    let recovery_path = dir.path().join("recovery.json");
    let master_path = dir.path().join("example.jmaster");
    let layout_path = dir.path().join("example.pcreport");
    let library_path = dir.path().join("library.json");
    let map_path = dir.path().join("mapping.jmap");
    let mapping = Mapping::new(Dataset::Tasks, &plan);
    let mut master = MasterFile::new("Programme");
    master.add_project("nested.jmaster".into()).unwrap();
    master.projects[0].read_only = true;
    master.projects[0].priority = Some(200);
    master.pool_leveling = Some(PoolLeveling::default());
    let report = ReportTemplate::Overview.create("Overview".into());
    let layout = ReportLayout::from_plan(&report, &plan);

    template::save(&template_path, &plan).unwrap();
    save_recovery(&recovery_path, &plan, None).unwrap();
    master::save(&master_path, &master, None).unwrap();
    report_layout::save_layout(&layout_path, &layout).unwrap();
    report_layout::copy_to_library(&library_path, layout.clone()).unwrap();
    mapping.save(&map_path).unwrap();
    assert_eq!(Mapping::load(&map_path).unwrap(), mapping);
    assert_eq!(template::open(&template_path).unwrap(), plan);
    assert_eq!(open_recovery(&recovery_path).unwrap().plan, plan);
    assert_eq!(master::open(&master_path).unwrap().0, master);
    assert_eq!(report_layout::open_layout(&layout_path).unwrap(), layout);
    assert_eq!(
        report_layout::open_library(&library_path).unwrap(),
        std::slice::from_ref(&layout)
    );

    let check = |path: &std::path::Path, rejected: &dyn Fn() -> bool| {
        let mut file: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(file["version"], 1);
        file.as_object_mut().unwrap().remove("version");
        fs::write(path, serde_json::to_vec(&file).unwrap()).unwrap();
        assert!(
            rejected(),
            "{} accepted an unversioned file",
            path.display()
        );
        for version in [0, 2, 3, 4, 82] {
            file["version"] = version.into();
            let bytes = serde_json::to_vec(&file).unwrap();
            fs::write(path, &bytes).unwrap();
            assert!(rejected(), "{} accepted version {version}", path.display());
            assert_eq!(fs::read(path).unwrap(), bytes);
        }
    };
    check(&template_path, &|| template::open(&template_path).is_err());
    check(&recovery_path, &|| open_recovery(&recovery_path).is_err());
    check(&master_path, &|| master::open(&master_path).is_err());
    check(&map_path, &|| Mapping::load(&map_path).is_err());
    check(&layout_path, &|| {
        report_layout::open_layout(&layout_path).is_err()
    });
    check(&library_path, &|| {
        report_layout::open_library(&library_path).is_err()
            && report_layout::copy_to_library(&library_path, layout.clone()).is_err()
    });
}

#[test]
fn subday_work_respects_breaks_and_round_trips_through_project_xml() {
    let mut session = session();
    edit(&mut session, 2, "4h".parse().unwrap(), vec![]).unwrap();
    edit(
        &mut session,
        3,
        "45 minutes".parse().unwrap(),
        vec![TaskId(2)],
    )
    .unwrap();
    let rows = &session.schedule().rows;
    let at = |day, hour, minute| date(day).and_hms_opt(hour, minute, 0).unwrap();
    assert_eq!(rows[1].finish.datetime(), at(9, 12, 0));
    assert_eq!(rows[2].start.datetime(), at(9, 13, 0));
    assert_eq!(rows[2].finish.datetime(), at(9, 13, 45));
    assert_eq!(rows[0].duration.minutes(), 285);
    assert_eq!(rows[1].slack.unwrap().minutes(), 675);

    edit(&mut session, 2, ".625d".parse().unwrap(), vec![]).unwrap();
    let rows = &session.schedule().rows;
    assert_eq!(rows[1].finish.datetime(), at(9, 14, 0));
    assert_eq!(rows[2].start, rows[1].finish);
    assert_eq!(rows[2].finish.datetime(), at(9, 14, 45));

    edit(&mut session, 2, "8 hours".parse().unwrap(), vec![]).unwrap();
    let rows = &session.schedule().rows;
    assert_eq!(rows[1].finish.datetime(), at(9, 17, 0));
    assert_eq!(rows[2].start.datetime(), at(13, 8, 0));
    assert_eq!(rows[2].finish.datetime(), at(13, 8, 45));
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<Duration>PT0H45M0S</Duration>"));
    assert!(xml.contains("<Finish>2026-01-13T08:45:00</Finish>"));
    let imported = mspdi::parse(&xml).unwrap();
    assert_eq!(&imported, session.plan());
    assert_eq!(&Schedule::calculate(&imported).unwrap(), session.schedule());

    let subminute = xml.replace("PT0H45M0S", "PT0H45M1S");
    assert!(
        mspdi::parse(&subminute)
            .unwrap_err()
            .to_string()
            .contains("minute precision")
    );
    assert_eq!("1w".parse::<WorkDuration>().unwrap(), days(5));
    assert!("0.5m".parse::<WorkDuration>().is_err());
}

#[test]
fn mspdi_fixture_and_round_trip_preserve_plan_and_schedule() {
    let session = session();
    assert_eq!(mspdi::parse(XML).unwrap(), *session.plan());
    let xml = mspdi::export(session.plan()).unwrap();
    assert_eq!(xml, XML.replace("\r\n", "\n"));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("exchange.xml");
    mspdi::save(&path, session.plan()).unwrap();
    let imported = mspdi::open(&path).unwrap();
    assert_eq!(&imported, session.plan());
    assert_eq!(&Schedule::calculate(&imported).unwrap(), session.schedule());
    let utf16: Vec<u8> = [0xff, 0xfe]
        .into_iter()
        .chain(xml.encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    assert_eq!(mspdi::parse_bytes(&utf16).unwrap(), imported);
}

#[test]
fn xml_exchange_identifies_unsupported_values_before_replacing_files() {
    let start = XML.find("<UID>2</UID>").unwrap();
    let end = start + XML[start..].find("</Task>").unwrap();
    let change_task = |from: &str, to: &str| {
        format!(
            "{}{}{}",
            &XML[..start],
            XML[start..end].replacen(from, to, 1),
            &XML[end..]
        )
    };
    for (source, expected) in [
        (
            change_task(
                "</CalendarUID>",
                "</CalendarUID><LevelingCanSplit>unknown</LevelingCanSplit>",
            ),
            vec!["(#2)", "LevelingCanSplit"],
        ),
        (
            XML.replacen(
                "<CrossProject>0</CrossProject>",
                "<CrossProject>1</CrossProject><CrossProjectName>Other.xml</CrossProjectName>",
                1,
            ),
            vec!["(#3)", "external project"],
        ),
    ] {
        let error = mspdi::parse(&source).unwrap_err().to_string();
        for field in expected {
            assert!(error.contains(field), "{error}");
        }
    }
    let control = mspdi::parse(XML).unwrap();
    assert_eq!(
        mspdi::parse(&mspdi::export(&control).unwrap()).unwrap(),
        control
    );
    for (value, protected) in [(0, true), (1, false)] {
        let input = change_task(
            "</CalendarUID>",
            &format!("</CalendarUID><LevelingCanSplit>{value}</LevelingCanSplit>"),
        );
        let plan = mspdi::parse(&input).unwrap();
        assert_eq!(
            plan.task_rules
                .get(&TaskId(2))
                .is_some_and(|rules| rules.prevent_leveling_split),
            protected
        );
        assert_eq!(mspdi::parse(&mspdi::export(&plan).unwrap()).unwrap(), plan);
    }
    let linked = mspdi::parse(&change_task(
        "</CalendarUID>",
        "</CalendarUID><Notes>Keep the brief</Notes><Hyperlink>Brief</Hyperlink><HyperlinkAddress>https://example.org/brief?a=1&amp;b=2</HyperlinkAddress><HyperlinkSubAddress>Section 1</HyperlinkSubAddress>",
    )).unwrap();
    assert_eq!(linked.comments[&TaskId(2)].text, "Keep the brief");
    assert_eq!(
        linked.task_rules[&TaskId(2)].hyperlink.address,
        "https://example.org/brief?a=1&b=2"
    );
    assert_eq!(
        Schedule::calculate(&linked).unwrap(),
        Schedule::calculate(&control).unwrap()
    );
    assert_eq!(
        mspdi::parse(&mspdi::export(&linked).unwrap()).unwrap(),
        linked
    );
    let rollup = mspdi::parse(&change_task(
        "</CalendarUID>",
        "</CalendarUID><Rollup>1</Rollup>",
    ))
    .unwrap();
    assert!(rollup.task_rules[&TaskId(2)].rollup_milestone);
    assert_eq!(
        mspdi::parse(&mspdi::export(&rollup).unwrap()).unwrap(),
        rollup
    );
    let hidden_bar = change_task("</CalendarUID>", "</CalendarUID><HideBar>1</HideBar>");
    let reviewed = mspdi::review(&hidden_bar).unwrap();
    assert_eq!(reviewed.value, control);
    assert!(
        reviewed
            .omissions
            .iter()
            .any(|entry| entry.contains("(#2)") && entry.contains("HideBar"))
    );
    assert!(
        mspdi::parse(&hidden_bar)
            .unwrap_err()
            .to_string()
            .contains("HideBar")
    );
    let wbs = mspdi::parse(&change_task(
        "<OutlineNumber>",
        "<WBS>HW-01</WBS><OutlineNumber>",
    ))
    .unwrap();
    assert_eq!(wbs.wbs_code(TaskId(2)), Some("HW-01"));
    assert_eq!(mspdi::parse(&mspdi::export(&wbs).unwrap()).unwrap(), wbs);
    for (day, week) in [(450, 2250), (480, 2160)] {
        let source = XML
            .replace(">480</MinutesPerDay>", &format!(">{day}</MinutesPerDay>"))
            .replace(
                ">2400</MinutesPerWeek>",
                &format!(">{week}</MinutesPerWeek><DaysPerMonth>22</DaysPerMonth>"),
            );
        let imported = mspdi::parse(&source).unwrap();
        assert_eq!(imported.work_time_units.minutes_per_day, day);
        assert_eq!(imported.work_time_units.minutes_per_week, week);
        assert_eq!(imported.work_time_units.days_per_month, 22);
        assert_eq!(
            Schedule::calculate(&imported).unwrap(),
            Schedule::calculate(&control).unwrap()
        );
        assert_eq!(
            mspdi::parse(&mspdi::export(&imported).unwrap()).unwrap(),
            imported
        );
    }

    let mut plan = control;
    plan.resources.status_date = Some(plan.start);
    plan.resources.reschedule_remaining = true;
    let dir = tempfile::tempdir().unwrap();
    let destination = dir.path().join("existing.xml");
    std::fs::write(&destination, b"original").unwrap();
    let error = mspdi::save(&destination, &plan).unwrap_err().to_string();
    assert!(error.contains("Automatic rescheduling"), "{error}");
    assert_eq!(std::fs::read(&destination).unwrap(), b"original");

    let wrong_extension = dir.path().join("existing.bin");
    std::fs::write(&wrong_extension, b"original file").unwrap();
    let error = mspdi::write_reviewed(&wrong_extension, XML)
        .unwrap_err()
        .to_string();
    assert!(error.contains(".xml destination"));
    assert_eq!(std::fs::read(&wrong_extension).unwrap(), b"original file");
}

#[test]
fn xml_exchange_preserves_resolved_external_predecessor_and_rejects_missing_identity() {
    use jacaplan_core::master::{ExternalLink, ExternalWindow, ProjectId, StandaloneLink, TaskRef};

    let mut plan = mspdi::parse(XML).unwrap();
    let task = plan.index(TaskId(3)).unwrap();
    let predecessor = plan.dependencies(&plan.tasks[task]).next().unwrap();
    let schedule = Schedule::calculate(&plan).unwrap();
    let window =
        ExternalWindow::of(&schedule.rows[plan.index(predecessor.predecessor).unwrap()]).unwrap();
    plan.tasks[task]
        .predecessors
        .retain(|&id| id != predecessor.predecessor);
    if let Some(rules) = plan.task_rules.get_mut(&TaskId(3)) {
        rules.links.remove(&predecessor.predecessor);
    }
    plan.external_links.entries.push(StandaloneLink {
        link: ExternalLink {
            predecessor: TaskRef {
                project: ProjectId(2).into(),
                task: TaskId(99),
            },
            successor: TaskRef {
                project: ProjectId(1).into(),
                task: TaskId(3),
            },
            link: jacaplan_core::Link {
                lag: 30,
                ..predecessor.link
            },
        },
        source_name: "Source & preparation.xml".into(),
        task_name: "Prepare tooling".into(),
        window,
    });
    let expected = Schedule::calculate(&plan).unwrap();

    let xml = mspdi::export(&plan).unwrap();
    assert!(xml.contains("<CrossProjectName>Source &amp; preparation.xml</CrossProjectName>"));
    assert!(xml.contains("<ExternalTask>1</ExternalTask>"));
    let reopened = mspdi::parse(&xml).unwrap();
    assert_eq!(reopened.external_links, plan.external_links);
    assert_eq!(reopened.tasks.len(), plan.tasks.len());
    assert_eq!(
        Schedule::calculate(&reopened).unwrap().rows[task].start,
        expected.rows[task].start
    );

    plan.external_links.entries[0].source_name.clear();
    let error = mspdi::export(&plan).unwrap_err().to_string();
    assert!(
        error.contains("#3") && error.contains("#99") && error.contains("unresolved"),
        "{error}"
    );
}

#[test]
fn live_project_move_preserves_actuals_and_baselines_and_undoes_in_one_step() {
    use jacaplan_core::{
        ConstraintKind, DateConstraint, ManualSchedule, project_move::MoveProject,
    };

    let mut plan = mspdi::parse(XML).unwrap();
    let tracked = TaskId(2);
    let manual = TaskId(5);
    let constrained = TaskId(6);
    let actual_start = "2026-01-09T08:00:00".parse().unwrap();
    let progress = &mut plan.resources.tasks.entry(tracked).or_default().planning;
    progress.actual_start = Some(actual_start);
    progress.remaining_duration = Some("4h".parse().unwrap());
    let mut manual_input = ManualSchedule::default();
    manual_input.set_date(false, Some("2026-01-13T08:00:00".parse().unwrap()));
    manual_input.set_date(true, Some("2026-01-13T17:00:00".parse().unwrap()));
    plan.task_rules.entry(manual).or_default().manual = Some(manual_input);
    let rule = plan.task_rules.entry(constrained).or_default();
    rule.constraint = Some(DateConstraint {
        kind: ConstraintKind::StartNoEarlier,
        at: "2026-01-14T08:00:00".parse().unwrap(),
    });
    rule.deadline = Some("2026-01-18T17:00:00".parse().unwrap());
    let mut session = Session::new(plan).unwrap();
    session
        .execute(Command::CaptureBaseline(session.plan().start))
        .unwrap();
    let before = session.plan().clone();
    let date = "2026-01-16".parse().unwrap();
    let preview = session
        .preview(Command::MoveProject(MoveProject {
            date,
            move_deadlines: false,
        }))
        .unwrap()
        .0;
    assert_eq!(preview.deadline(constrained), before.deadline(constrained));
    assert_eq!(session.plan(), &before);

    session
        .execute(Command::MoveProject(MoveProject {
            date,
            move_deadlines: true,
        }))
        .unwrap();
    let moved = session.plan();
    assert_eq!(moved.start, date);
    assert_eq!(
        moved.resources.tasks[&tracked].planning.actual_start,
        Some(actual_start)
    );
    assert_eq!(moved.baseline, before.baseline);
    assert_eq!(
        moved.constraint(constrained).unwrap().at,
        "2026-01-21T08:00:00".parse().unwrap()
    );
    assert_eq!(
        moved.deadline(constrained),
        Some("2026-01-25T17:00:00".parse().unwrap())
    );
    assert_eq!(
        moved.task_rules[&manual]
            .manual
            .as_ref()
            .unwrap()
            .date(false),
        Some("2026-01-20T08:00:00".parse().unwrap())
    );

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("moved.jplan");
    jacaplan_formats::save_native(&path, moved).unwrap();
    assert_eq!(jacaplan_formats::open_native(&path).unwrap(), *moved);
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &before);
    let finish = "2026-01-22T15:30:00".parse().unwrap();
    let mut backward =
        Session::new(jacaplan_core::Plan::new("Finish-based", before.start)).unwrap();
    backward
        .execute(Command::SetProjectAnchor {
            finish: Some(finish),
        })
        .unwrap();
    backward
        .execute(Command::MoveProject(MoveProject {
            date,
            move_deadlines: false,
        }))
        .unwrap();
    assert_eq!(
        backward.plan().finish_anchor,
        Some("2026-01-16T15:30:00".parse().unwrap())
    );
}

#[test]
fn saved_sheet_date_prompt_and_nested_groups_reopen_with_independent_ranges() {
    use jacaplan_core::{GanttView, SheetField, SheetView};
    let mut plan = mspdi::parse(XML).unwrap();
    let view = GanttView {
        sheet: SheetView {
            group: Some(SheetField::Phase),
            then_group: Some(SheetField::Name),
            date_prompt: Some(SheetField::Finish),
            ..Default::default()
        },
        ..Default::default()
    };
    plan.gantt_views
        .insert("Handoff review".into(), view.clone());
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("saved-view.jplan");
    jacaplan_formats::save_native(&path, &plan).unwrap();
    let plan = jacaplan_formats::open_native(&path).unwrap();
    let schedule = Schedule::calculate(&plan).unwrap();
    let view = &plan.gantt_views["Handoff review"];
    let rows = |date| {
        view.rows_with_prompt(
            &plan,
            &schedule,
            &Default::default(),
            plan.start,
            0,
            Some((date, date)),
        )
    };
    let first = schedule.rows[plan.index(TaskId(2)).unwrap()].finish.date;
    let second = schedule.rows[plan.index(TaskId(7)).unwrap()].finish.date;
    let a = rows(first);
    let b = rows(second);
    assert!(!a.is_empty() && !b.is_empty());
    assert_ne!(a, b);
    assert!(
        a.iter()
            .all(|&index| schedule.rows[index].finish.date == first)
    );
    assert_eq!(view.sheet.task_groups(&plan, &schedule, a[0], 0).len(), 2);
    assert_eq!(view.sheet.date_prompt, Some(SheetField::Finish));
}

#[test]
fn current_gantt_print_uses_visible_rows_columns_and_one_marker_per_date() {
    use jacaplan_core::report::{ReportOrientation, ReportPageSetup, ReportPaper};
    use jacaplan_formats::reports::{
        GanttPrintColumn, GanttPrintOptions, GanttPrintRow, PrintMark, gantt_print_document,
    };

    let mut plan = mspdi::parse(XML).unwrap();
    let milestone = plan.index(TaskId(7)).unwrap();
    plan.tasks[milestone].depth = 1;
    plan.task_rules
        .entry(TaskId(7))
        .or_default()
        .rollup_milestone = true;
    let mut same_day = plan.tasks[milestone].clone();
    same_day.id = TaskId(plan.next_id);
    plan.next_id += 1;
    plan.task_rules
        .entry(same_day.id)
        .or_default()
        .rollup_milestone = true;
    plan.tasks.push(same_day);
    let schedule = Schedule::calculate(&plan).unwrap();
    let summary = plan.index(TaskId(4)).unwrap();
    let markers = plan.milestone_rollups(&schedule, summary);
    assert_eq!(markers.len(), 1);
    assert_eq!(markers.values().next().unwrap().len(), 2);
    let columns = [GanttPrintColumn {
        label: "Phase name".into(),
        width: 130.0,
    }];
    let rows = [GanttPrintRow {
        task: Some(summary),
        cells: vec!["Selected phase".into()],
        group: None,
        collapsed_summary: true,
    }];
    let options = GanttPrintOptions {
        from: plan.start,
        through: schedule.finish.unwrap().date,
        setup: ReportPageSetup {
            paper: ReportPaper::Letter,
            orientation: ReportOrientation::Portrait,
            ..Default::default()
        },
        fit_wide: 2,
        pages: None,
        legend: true,
        baselines: Vec::new(),
        interim: None,
    };
    let full = gantt_print_document(&plan, &schedule, &columns, &rows, &options).unwrap();
    assert_eq!(full.size, [612.0, 792.0]);
    assert_eq!(full.pages.len(), 2);
    assert_eq!(
        full.pages
            .iter()
            .flat_map(|page| &page.marks)
            .filter(|mark| matches!(mark, PrintMark::Diamond { .. }))
            .count(),
        1
    );
    assert!(full.pages.iter().all(|page| page.tasks == [TaskId(4)]));
    assert!(
        full.pages[0]
            .marks
            .iter()
            .any(|mark| matches!(mark, PrintMark::Text { text, .. } if text == "Phase name"))
    );
    let selected = gantt_print_document(
        &plan,
        &schedule,
        &columns,
        &rows,
        &GanttPrintOptions {
            pages: Some((2, 2)),
            ..options
        },
    )
    .unwrap();
    assert_eq!(selected.pages[0].number, 2);
    assert_eq!(selected.total_pages, 2);
    assert!(selected.pdf("Filtered schedule").starts_with(b"%PDF"));
    let xml = mspdi::export(&plan).unwrap();
    let plan = mspdi::parse(&xml).unwrap();
    assert!(plan.task_rules[&TaskId(7)].rollup_milestone);
}

#[test]
fn duration_milestones_and_estimates_round_trip_independently() {
    use jacaplan_core::{AssignmentAmount, Resource, ResourceId, ResourceKind, TaskDuration};
    let original = mspdi::parse(XML).unwrap();
    let id = TaskId(2);
    let mut session = Session::new(original).unwrap();
    let row = session.plan().index(id).unwrap();
    let worker = ResourceId(1);
    let mut resource = Resource::new(ResourceId(0), "Inspector", ResourceKind::Work);
    resource.standard_rate = 6_000;
    session.execute(Command::SaveResource(resource)).unwrap();
    let mut settings = session.plan().assignment_settings(id);
    settings
        .assignments
        .insert(worker, AssignmentAmount::WorkUnits(10_000));
    session
        .execute(Command::SetTaskResources { id, settings })
        .unwrap();
    let mut expected = session.schedule().rows[row].clone();
    let totals = session.schedule().resources.task_totals[&id];
    session
        .execute(Command::SetTaskMilestone { id, marked: true })
        .unwrap();
    expected.milestone = true;
    assert_eq!(session.schedule().rows[row], expected);
    assert_eq!(session.schedule().resources.task_totals[&id], totals);
    assert!(
        session
            .plan()
            .timeline_pick(session.schedule(), jacaplan_core::TimelinePick::Milestones)
            .contains(&id)
    );
    session.execute(Command::Undo).unwrap();
    assert!(!session.schedule().rows[row].milestone);
    session.execute(Command::Redo).unwrap();
    let update = |session: &mut Session, duration: &str| {
        let plan = session.plan();
        let task = &plan.tasks[row];
        session
            .execute(Command::EditLinked {
                id,
                name: task.name.clone(),
                duration: Some(
                    TaskDuration::parse_task_entry(duration, plan.work_time_units).unwrap(),
                ),
                predecessors: plan.dependencies(task).collect(),
                dates: None,
            })
            .unwrap();
    };
    let before = session.plan().clone();
    let old = Schedule::calculate(&before).unwrap();
    update(&mut session, "3d?");
    let plan = session.plan();
    let schedule = session.schedule();
    let at = schedule.rows[row].finish;
    let calendar = jacaplan_core::calendar_weeks(
        plan,
        schedule,
        at.date..=at.date,
        jacaplan_core::CalendarStyle {
            show_tasks: false,
            ..Default::default()
        },
        |_| true,
    )
    .unwrap();
    assert!(
        calendar
            .iter()
            .flat_map(|week| &week.bars)
            .any(|bar| bar.task_index == row && bar.milestone)
    );
    let comparison = jacaplan_core::scenarios::Comparison::between(&before, &old, plan, schedule);
    assert!(
        comparison
            .milestones
            .iter()
            .any(|change| change.task == id && change.timing.after.finish == Some(at.datetime()))
    );
    let risk = jacaplan_core::schedule_risk::simulate(
        plan,
        jacaplan_core::schedule_risk::Options {
            iterations: 3,
            seed: 42,
        },
        |_| true,
    )
    .unwrap();
    assert!(risk.is_current(plan));
    assert_eq!(risk.milestones[&id].deterministic, at.datetime());
    let csv = jacaplan_formats::reports::csv(
        plan,
        schedule,
        jacaplan_formats::reports::CsvReport::Milestones,
    );
    assert!(csv.contains(&plan.tasks[row].name));
    assert_eq!(session.schedule().rows[row].duration.minutes(), 1440);
    assert!(session.schedule().rows[row].estimated);
    assert!(TaskDuration::parse_task_entry("3d??", session.plan().work_time_units).is_err());
    update(&mut session, "3d");
    assert_eq!(session.schedule().rows[row].duration.minutes(), 1440);
    assert!(!session.schedule().rows[row].estimated);
    update(&mut session, "8h?");
    assert_eq!(session.schedule().rows[row].duration.minutes(), 480);
    let source = mspdi::export(session.plan()).unwrap();
    let reopened = mspdi::parse(&source).unwrap();
    assert!(reopened.task_rules[&id].milestone && reopened.task_rules[&id].estimated);
    assert_eq!(
        Schedule::calculate(&reopened)
            .unwrap()
            .resources
            .task_totals[&id],
        (WorkDuration::from_minutes(480), 48_000)
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("milestones.jplan");
    save_native(&path, session.plan()).unwrap();
    assert_eq!(open_native(&path).unwrap(), *session.plan());
    session
        .execute(Command::SetTaskMilestone { id, marked: false })
        .unwrap();
    assert!(!session.schedule().rows[row].milestone);
    assert!(session.schedule().rows[row].estimated);
    assert_eq!(
        session.schedule().resources.task_totals[&id].0.minutes(),
        480
    );

    let start = XML.find("<UID>2</UID>").unwrap();
    let end = start + XML[start..].find("</Task>").unwrap();
    let task = XML[start..end].replacen(
        "<Milestone>0</Milestone>",
        "<Milestone>1</Milestone><Estimated>1</Estimated>",
        1,
    );
    let imported = mspdi::parse(&format!("{}{}{}", &XML[..start], task, &XML[end..])).unwrap();
    assert!(imported.task_rules[&id].milestone);
    assert!(imported.task_rules[&id].estimated);
    assert_eq!(
        mspdi::parse(&mspdi::export(&imported).unwrap()).unwrap(),
        imported
    );
    let example = parse_native(NATIVE).unwrap();
    assert!(
        Schedule::calculate(&example)
            .unwrap()
            .rows
            .iter()
            .any(|row| row.milestone && row.duration.is_zero())
    );
}

#[test]
fn wbs_codes_survive_outline_moves_and_scoped_numbering() {
    use jacaplan_core::{WbsLevel, WbsScheme, WbsSequence};

    let mut session = Session::new(mspdi::parse(XML).unwrap()).unwrap();
    let task = TaskId(2);
    session
        .execute(Command::SetWbsCode {
            id: task,
            code: Some("HW-01".into()),
        })
        .unwrap();
    let exchanged = mspdi::export(session.plan()).unwrap();
    assert!(exchanged.contains("<WBS>HW-01</WBS>\n      <OutlineNumber>1.1</OutlineNumber>"));
    assert_eq!(
        mspdi::parse(&exchanged).unwrap().wbs_code(task),
        Some("HW-01")
    );
    assert!(
        session
            .execute(Command::SetWbsCode {
                id: TaskId(4),
                code: Some("hw-01".into())
            })
            .is_err()
    );
    session
        .execute(Command::CaptureBaseline(session.plan().start))
        .unwrap();
    let baseline = session.plan().baseline_at(0).unwrap().clone();
    session.execute(Command::Outdent(task)).unwrap();
    assert_eq!(session.plan().wbs_code(task), Some("HW-01"));
    assert_ne!(
        session.schedule().rows[session.plan().index(task).unwrap()].outline_number,
        "1.1"
    );
    assert_eq!(session.plan().baseline_at(0), Some(&baseline));
    assert!(
        session.plan().tasks[session.plan().index(TaskId(3)).unwrap()]
            .predecessors
            .contains(&task)
    );
    session.execute(Command::Undo).unwrap();
    let scheme = WbsScheme {
        prefix: "HW-".into(),
        levels: vec![
            WbsLevel {
                sequence: WbsSequence::Numbers,
                length: 2,
                separator: ".".into(),
            },
            WbsLevel {
                sequence: WbsSequence::Uppercase,
                length: 1,
                separator: ".".into(),
            },
        ],
    };
    session
        .execute(Command::SetWbsScheme(scheme.clone()))
        .unwrap();
    assert!(
        session
            .execute(Command::SetWbsCode {
                id: task,
                code: Some("XX-01".into())
            })
            .is_err()
    );
    session
        .execute(Command::SetWbsCode {
            id: TaskId(4),
            code: Some("HW-88".into()),
        })
        .unwrap();
    let preview = scheme.numbering(session.plan(), Some(TaskId(1))).unwrap();
    assert_eq!(preview[&task], "HW-01.A");
    assert_eq!(session.plan().wbs_code(task), Some("HW-01"));
    session
        .execute(Command::RenumberWbs(Some(TaskId(1))))
        .unwrap();
    assert_eq!(session.plan().wbs_code(TaskId(4)), Some("HW-88"));
    assert_eq!(session.plan().wbs_code(task), Some("HW-01.A"));
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan().wbs_code(task), Some("HW-01"));
    session.execute(Command::Redo).unwrap();
    session.execute(Command::RenumberWbs(None)).unwrap();
    assert_eq!(session.plan().wbs_code(TaskId(4)), Some("HW-02"));
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("wbs.jplan");
    save_native(&path, session.plan()).unwrap();
    assert_eq!(open_native(&path).unwrap(), *session.plan());
    let xml = mspdi::parse(&mspdi::export(session.plan()).unwrap()).unwrap();
    assert_eq!(xml.wbs_scheme, scheme);
    assert_eq!(xml.wbs_code(task), Some("HW-01.A"));
}

#[test]
fn exchange_reports_features_without_writing_a_partial_export() {
    let unsupported = XML
        .replacen(
            "<ConstraintType>0</ConstraintType>",
            "<ConstraintType>4</ConstraintType>",
            1,
        )
        .replacen("<LinkLag>0</LinkLag>", "<LinkLag>481</LinkLag>", 1)
        .replacen(
            "<MinutesPerDay>480</MinutesPerDay>",
            "<MinutesPerDay>0</MinutesPerDay>",
            1,
        );
    let message = mspdi::parse(&unsupported).unwrap_err().to_string();
    for reason in ["date constraint", "lag", "MinutesPerDay=0"] {
        assert!(message.contains(reason), "{message}");
    }
    let different = XML.replacen("2026-01-09T17:00:00", "2026-01-12T17:00:00", 1);
    assert!(
        mspdi::parse(&different)
            .unwrap_err()
            .to_string()
            .contains("differs from recalculated")
    );

    let mut plan = session().plan().clone();
    plan.name = "Native\u{1} name".into();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("existing.xml");
    std::fs::write(&path, b"original").unwrap();
    assert!(
        mspdi::save(&path, &plan)
            .unwrap_err()
            .to_string()
            .contains("character XML")
    );
    assert_eq!(std::fs::read(&path).unwrap(), b"original");
}

#[test]
fn comparisons_report_deadlines_constraints_and_other_project_changes() {
    use jacaplan_formats::plan_diff::{Entity, Identity, Kind, compare};
    let plan = parse_native(NATIVE).unwrap();
    let mut next = plan.clone();
    let id = TaskId(2);
    let at = "2026-02-28T17:00:00".parse().unwrap();
    next.task_rules.entry(id).or_default().deadline = Some(at);
    for (a, b) in [(&plan, &next), (&next, &plan)] {
        let changes = compare(a, b, Identity::SharedIds).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].entity, Entity::Task(id));
        assert!(
            changes[0]
                .fields
                .iter()
                .any(|f| f.field == "Deadline" && f.before != f.after)
        );
        assert!(
            compare(a, b, Identity::Unverified)
                .unwrap()
                .iter()
                .all(|c| c.kind == Kind::Unverified)
        );
    }
    next.task_rules.entry(id).or_default().constraint = Some(jacaplan_core::DateConstraint {
        kind: jacaplan_core::ConstraintKind::FinishNoLater,
        at,
    });
    assert!(
        compare(&plan, &next, Identity::SharedIds)
            .unwrap()
            .iter()
            .any(|c| c
                .fields
                .iter()
                .any(|f| f.field == "Constraint" && f.before != f.after))
    );
    let mut renamed = plan.clone();
    renamed.name.push('!');
    assert_eq!(
        compare(&plan, &renamed, Identity::SharedIds).unwrap()[0].entity,
        Entity::Project
    );
    assert!(
        compare(&plan, &plan, Identity::SharedIds)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn reviewed_xml_session_encodes_the_validated_revision_and_checks_writes() {
    use jacaplan_formats::{NativeSaveConflict, NativeSnapshot, encode_native};
    let session = mspdi::review_session(XML)
        .unwrap()
        .require_lossless("import")
        .unwrap();
    assert_eq!(
        session.schedule(),
        &Schedule::calculate(session.plan()).unwrap()
    );
    let snapshot = NativeSnapshot::from_session(&session).unwrap();
    assert_eq!(snapshot.bytes(), encode_native(session.plan()).unwrap());
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("reviewed.jplan");
    assert!(snapshot.save(&path.with_extension("xml"), None).is_err());
    let revision = snapshot.save(&path, None).unwrap();
    assert_eq!(open_native(&path).unwrap(), *session.plan());
    assert_eq!(snapshot.save(&path, Some(&revision)).unwrap(), revision);
    let error = snapshot.save(&path, Some("stale")).unwrap_err();
    assert!(matches!(
        error.downcast_ref(),
        Some(NativeSaveConflict::Changed)
    ));
    let mut invalid = session.into_plan();
    invalid.tasks[1].name.clear();
    assert!(encode_native(&invalid).is_err());
}
