use jacaplan_core::{
    Command, TaskId, TimelineBar, TimelineColor, TimelineDates, TimelineEntry, TimelineRange,
};
use jacaplan_formats::{open_native, parse_native, save_native};

#[test]
fn timeline_keeps_live_dates_styles_and_selection_across_native_save_and_undo() {
    let plan = parse_native(include_bytes!("../../../examples/parallel-tracks.jplan")).unwrap();
    let mut project = jacaplan_core::Session::new(plan).unwrap();
    let build = TaskId(3);
    let release = TaskId(7);
    let mut overview = TimelineBar::new("Client milestones");
    let mut work = TimelineBar::new("Build sequence");
    work.dates = TimelineDates::Hidden;
    work.range = Some(TimelineRange {
        from: "2026-01-09".parse().unwrap(),
        through: "2026-01-31".parse().unwrap(),
    });
    work.entries.insert(build, TimelineEntry::default());
    overview.entries.insert(
        release,
        TimelineEntry {
            color: TimelineColor::Violet,
            callout: true,
            row: Some(1),
        },
    );
    project
        .execute(Command::SetTimeline(vec![work.clone(), overview.clone()]))
        .unwrap();
    assert_eq!(
        work.visible_range(project.plan(), project.schedule()),
        work.range.unwrap()
    );
    let range = overview.visible_range(project.plan(), project.schedule());
    assert_eq!(range.days(), 1);
    assert_eq!(range.from, project.schedule().rows[6].start.date);
    let range_of = |bar: &TimelineBar, project: &jacaplan_core::Session| {
        bar.visible_range(project.plan(), project.schedule())
    };
    project
        .execute(Command::Edit {
            id: build,
            name: "Updated build".into(),
            duration: "10d".parse().unwrap(),
            predecessors: vec![TaskId(2)],
        })
        .unwrap();
    assert!(range_of(&overview, &project).from > range.from);
    assert_eq!(
        work.tasks(project.plan(), project.schedule())
            .next()
            .unwrap()
            .0
            .name,
        "Updated build"
    );
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("timeline.jplan");
    save_native(&path, project.plan()).unwrap();
    let contents: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(contents["version"], jacaplan_formats::NATIVE_VERSION);
    let reopened = open_native(&path).unwrap();
    assert_eq!(reopened.timeline, [work.clone(), overview.clone()]);
    project.execute(Command::Remove(release)).unwrap();
    assert!(project.plan().timeline[1].entries.is_empty());
    project.execute(Command::Undo).unwrap();
    assert_eq!(project.plan().timeline[1], overview);
}

#[test]
fn malformed_timeline_drafts_do_not_change_the_project() {
    let plan = parse_native(include_bytes!("../../../examples/parallel-tracks.jplan")).unwrap();
    let mut project = jacaplan_core::Session::new(plan.clone()).unwrap();
    let mut timeline = TimelineBar::new("Delivery");
    timeline
        .entries
        .insert(TaskId(800), TimelineEntry::default());
    assert!(
        project
            .execute(Command::SetTimeline(vec![timeline.clone()]))
            .is_err()
    );
    timeline.entries.clear();
    timeline.range = Some(TimelineRange {
        from: "2026-02-01".parse().unwrap(),
        through: "2026-01-01".parse().unwrap(),
    });
    assert!(
        project
            .execute(Command::SetTimeline(vec![timeline.clone()]))
            .is_err()
    );
    timeline.range = None;
    assert!(
        project
            .execute(Command::SetTimeline(vec![
                timeline,
                TimelineBar::new(" delivery ")
            ]))
            .is_err()
    );
    assert_eq!(project.plan(), &plan);
}

#[test]
fn timeline_pdf_prints_multiple_bars_and_paginates_rows() {
    let plan = parse_native(include_bytes!("../../../examples/parallel-tracks.jplan")).unwrap();
    assert!(
        jacaplan_formats::reports::timeline_pdf(
            &plan,
            &jacaplan_core::Schedule::calculate(&plan).unwrap()
        )
        .is_err()
    );
    let mut project = jacaplan_core::Session::new(plan).unwrap();
    let mut overview = TimelineBar::new("Delivery");
    overview.entries.insert(
        TaskId(7),
        TimelineEntry {
            callout: true,
            ..Default::default()
        },
    );
    let mut detailed = TimelineBar::new("Workstreams");
    for number in 1..=13 {
        let id = project
            .execute(Command::Add {
                after: None,
                name: format!("Workstream {number}"),
                duration: "1d".parse().unwrap(),
                predecessors: Vec::new(),
            })
            .unwrap()
            .unwrap();
        detailed.entries.insert(id, TimelineEntry::default());
    }
    project
        .execute(Command::SetTimeline(vec![overview, detailed]))
        .unwrap();
    let bytes =
        jacaplan_formats::reports::timeline_pdf(project.plan(), project.schedule()).unwrap();
    let document = String::from_utf8_lossy(&bytes);
    assert!(document.starts_with("%PDF"));
    assert!(document.contains("/Count 3"));
}
