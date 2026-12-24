use super::{App, Context, ScheduleView, click_label, configure, frame};
use eframe::egui::Shape;
use std::path::Path;

#[test]
fn gantt_detail_pane_shares_usage_edits_and_tracks_keyboard_selection() {
    use crate::gantt_usage_pane::Detail;
    use eframe::egui::{self, Event, Key, Modifiers};
    use jacaplan_core::{AssignmentAmount, Command, Resource, ResourceId, ResourceKind, TaskId};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = super::example_app();
    let task = TaskId(2);
    let summary = TaskId(1);
    for (id, name) in [
        (ResourceId(1), "Pane Inspector"),
        (ResourceId(2), "Pane Reviewer"),
    ] {
        assert!(app.command(Command::SaveResource(Resource::new(
            ResourceId(0),
            name,
            ResourceKind::Work
        ))));
        let mut settings = app.session.plan().assignment_settings(task);
        settings
            .assignments
            .insert(id, AssignmentAmount::WorkUnits(10_000));
        assert!(app.command(Command::SetTaskResources { id: task, settings }));
    }
    app.select(task, true);
    let view = app.board_layout.view.clone();
    click_label(&mut app, &ctx, "Details");
    click_label(&mut app, &ctx, "Task Usage");
    assert_eq!(app.gantt_usage.detail, Some(Detail::Tasks));
    assert_eq!(app.gantt_usage.task, Some(task));
    let output = frame(&mut app, &ctx, vec![]);
    let body = app.gantt_usage.body.unwrap();
    for name in ["Pane Inspector", "Pane Reviewer"] {
        assert!(
            output
                .shapes
                .iter()
                .any(|shape| matches!(&shape.shape, Shape::Text(text)
            if text.galley.job.text == name && body.contains(text.pos))),
            "{name}"
        );
    }
    click_label(&mut app, &ctx, "Scheduled work");
    click_label(&mut app, &ctx, "Planned regular work");
    click_label(&mut app, &ctx, "Pane Inspector");
    assert!(app.gantt_usage.focused);
    for _ in 0..5 {
        frame(
            &mut app,
            &ctx,
            vec![super::key(Key::ArrowRight, Modifiers::NONE)],
        );
    }
    let output = frame(&mut app, &ctx, vec![Event::Copy]);
    assert!(
        output
            .platform_output
            .commands
            .iter()
            .any(|cmd| matches!(cmd, egui::OutputCommand::CopyText(value) if value == "1d"))
    );
    frame(&mut app, &ctx, vec![Event::Text("4h".into())]);
    frame(
        &mut app,
        &ctx,
        vec![super::key(Key::Enter, Modifiers::NONE)],
    );
    assert!(app.error.is_none(), "{:?}", app.error);
    let minutes = |app: &App| {
        app.session.schedule().resources.assignments[&ResourceId(1)][0]
            .work
            .minutes()
    };
    assert_eq!(minutes(&app), 240);
    frame(&mut app, &ctx, vec![super::key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(minutes(&app), 480);

    click_label(&mut app, &ctx, "Details");
    click_label(&mut app, &ctx, "Resource Usage");
    assert_eq!(app.gantt_usage.detail, Some(Detail::Resources));
    let output = frame(&mut app, &ctx, vec![]);
    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, Shape::Text(text)
        if text.galley.job.text.contains("Pane Inspector") && text.galley.job.text.contains("assignments"))));
    app.select(summary, false);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.gantt_usage.task, Some(summary));
    app.selected = None;
    let output = frame(&mut app, &ctx, vec![]);
    assert!(
        output
            .shapes
            .iter()
            .any(|shape| matches!(&shape.shape, Shape::Text(text)
        if text.galley.job.text == "Select a task in Gantt to see its usage."))
    );
    click_label(&mut app, &ctx, "Close details");
    assert!(app.gantt_usage.detail.is_none());
    assert_eq!(app.board_layout.view, view);
    assert_eq!(app.view, ScheduleView::Gantt);
}

#[test]
fn gantt_usage_resize_and_close_keep_pending_assignment_text() {
    use eframe::egui::{self, Event, Modifiers, PointerButton};
    let ctx = Context::default();
    configure(&ctx);
    let mut app = super::example_app();
    let task = crate::TaskId(2);
    app.select(task, true);
    click_label(&mut app, &ctx, "Details");
    click_label(&mut app, &ctx, "Task Usage");
    let old_height = app.gantt_usage.height;
    let body = app.gantt_usage.body.unwrap();
    let from = egui::pos2(body.center().x, body.top() - 4.0);
    let to = from - egui::vec2(0.0, 46.0);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    frame(
        &mut app,
        &ctx,
        vec![Event::PointerMoved(from), button(from, true)],
    );
    frame(&mut app, &ctx, vec![Event::PointerMoved(to)]);
    frame(&mut app, &ctx, vec![button(to, false)]);
    assert!(app.gantt_usage.height > old_height + 20.0);
    assert_eq!(app.selected, Some(task));
    let original = app.session.plan().clone();
    click_label(&mut app, &ctx, "Assign Resource");
    frame(
        &mut app,
        &ctx,
        vec![Event::Text("Missing pane resource".into())],
    );
    click_label(&mut app, &ctx, "Close details");
    assert!(app.gantt_usage.detail.is_some());
    assert!(app.resource_view.table.dirty());
    assert_eq!(app.selected, Some(task));
    assert_eq!(app.session.plan(), &original);
}

#[test]
fn spreadsheet_preview_needs_an_explicit_choice_to_skip_invalid_rows() {
    use crate::spreadsheet_exchange::{Direction, SpreadsheetExchange};
    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    app.spreadsheet_exchange = Some(SpreadsheetExchange::new(
        app.session.plan(),
        Direction::Import,
    ));
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("incoming.csv");
    std::fs::write(
        &path,
        "Task ID,Name,Duration,Predecessors,Deadline\n1,Valid,1d,,\n2,Invalid,no,,\n",
    )
    .unwrap();
    app.spreadsheet_exchange
        .as_mut()
        .unwrap()
        .read(path)
        .unwrap();
    click_label(&mut app, &ctx, "Configure");
    let configured = frame(&mut app, &ctx, vec![]);
    assert!(
        configured
            .shapes
            .iter()
            .any(|shape| matches!(&shape.shape, Shape::Text(text)
        if text.galley.job.text == "Load mapping…"))
    );
    click_label(&mut app, &ctx, "Done configuring");
    click_label(&mut app, &ctx, "Preview spreadsheet import");
    assert!(app.session.plan().tasks.is_empty());
    click_label(&mut app, &ctx, "Apply spreadsheet import");
    assert!(app.session.plan().tasks.is_empty());
    click_label(&mut app, &ctx, "Exclude invalid rows from this import");
    click_label(&mut app, &ctx, "Apply spreadsheet import");
    assert_eq!(app.session.plan().tasks.len(), 1);
    assert_eq!(app.session.plan().tasks[0].name, "Valid");
    assert!(app.command(crate::Command::Undo));
    assert!(app.session.plan().tasks.is_empty());
}

#[test]
fn file_menu_groups_imports_and_exports_under_separate_submenus() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    click_label(&mut app, &ctx, "File");
    let shown = |output: &eframe::egui::FullOutput, label| {
        output.shapes.iter().any(|shape| {
            matches!(&shape.shape, Shape::Text(text)
            if text.galley.job.text == label)
        })
    };
    let output = frame(&mut app, &ctx, vec![]);
    assert!(shown(&output, "Import"));
    assert!(shown(&output, "Export"));
    assert!(!shown(&output, "Spreadsheet"));
    assert!(!shown(&output, "Schedule XML…"));
    click_label(&mut app, &ctx, "Import");
    let output = frame(&mut app, &ctx, vec![]);
    for label in ["Spreadsheet", "Schedule XML…", "Timesheet…"] {
        assert!(shown(&output, label), "{label} should appear under Import");
    }
    assert!(!shown(&output, "Report…"));
    click_label(&mut app, &ctx, "Export");
    let output = frame(&mut app, &ctx, vec![]);
    for label in [
        "Spreadsheet",
        "Schedule XML…",
        "Report…",
        "Project template…",
    ] {
        assert!(shown(&output, label), "{label} should appear under Export");
    }
    assert!(!shown(&output, "Timesheet…"));
}

#[test]
fn tracking_opens_and_cancels_the_progress_preview() {
    let mut app = super::example_app();
    let ctx = Context::default();
    configure(&ctx);
    frame(&mut app, &ctx, vec![]);
    let original = app.session.plan().clone();
    click_label(&mut app, &ctx, "Tracking");
    click_label(&mut app, &ctx, "Update project progress…");
    assert!(app.progress_update.is_some());
    click_label(&mut app, &ctx, "Preview progress update");
    assert_eq!(app.session.plan(), &original);
    click_label(&mut app, &ctx, "Cancel");
    assert!(app.progress_update.is_none());
    assert_eq!(app.session.plan(), &original);
}

#[test]
fn project_xml_review_preserves_the_current_plan_until_confirmed() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let original = app.session.plan().clone();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("schedule.xml");
    let xml = include_str!("../../examples/parallel-tracks.xml");
    std::fs::write(
        &path,
        xml.replace(">2400</MinutesPerWeek>", ">0</MinutesPerWeek>"),
    )
    .unwrap();
    app.review_xml_import(path.clone());
    assert!(app.xml_import.is_none());
    assert!(app.error.take().unwrap().contains("MinutesPerWeek=0"));
    assert_eq!(app.session.plan(), &original);

    let with_omissions = xml.replacen("<UID>2</UID>", "<UID>2</UID><HideBar>1</HideBar>", 1);
    assert_ne!(with_omissions, xml);
    std::fs::write(&path, &with_omissions).unwrap();
    app.review_xml_import(path.clone());
    assert!(
        app.xml_import
            .as_ref()
            .unwrap()
            .omissions
            .iter()
            .any(|item| item.contains("(#2)") && item.contains("HideBar"))
    );
    assert_eq!(app.session.plan(), &original);
    frame(&mut app, &ctx, vec![]);
    click_label(&mut app, &ctx, "Cancel");
    assert!(app.xml_import.is_none());
    assert_eq!(app.session.plan(), &original);
    app.review_xml_import(path.clone());
    frame(&mut app, &ctx, vec![]);
    click_label(&mut app, &ctx, "Open imported plan");
    assert_eq!(app.session.plan().name, "Field Kit Launch");
    assert!(app.path.is_none());
    assert_eq!(std::fs::read_to_string(path).unwrap(), with_omissions);
}

#[test]
fn tracking_opens_move_project_and_cancel_preserves_the_session() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let original = app.session.plan().clone();
    frame(&mut app, &ctx, vec![]);
    click_label(&mut app, &ctx, "Tracking");
    click_label(&mut app, &ctx, "Move project…");
    click_label(&mut app, &ctx, "Preview project move");
    assert_eq!(app.session.plan(), &original);
    click_label(&mut app, &ctx, "Cancel");
    assert!(app.move_project.is_none());
    assert_eq!(app.session.plan(), &original);
}

#[test]
fn gantt_print_setup_opens_the_current_view_preview_and_closes_cleanly() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let original = app.session.plan().clone();
    app.open_gantt_print();
    frame(&mut app, &ctx, vec![]);
    assert!(app.gantt_print.is_some());
    click_label(&mut app, &ctx, "Close");
    assert!(app.gantt_print.is_none());
    assert_eq!(app.session.plan(), &original);
}

fn hardware_project() -> (tempfile::TempDir, App, Context) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("kestrel.jplan");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("crates/formats/tests/fixtures/kestrel-hardware.jplan"),
        &path,
    )
    .unwrap();
    let mut app = App::new();
    app.open(path);
    assert!(app.error.is_none(), "{:?}", app.error);
    let ctx = Context::default();
    ctx.enable_accesskit();
    configure(&ctx);
    (directory, app, ctx)
}

fn visible(app: &mut App, ctx: &Context, label: &str) -> bool {
    frame(app, ctx, vec![]).shapes.iter().any(|shape| {
        matches!(&shape.shape, Shape::Text(text) if text.galley.job.text == label
            && shape.clip_rect.contains(text.pos + text.galley.size() * 0.5))
    })
}

#[cfg(not(feature = "shared-projects"))]
#[test]
fn file_menu_keeps_local_planning_without_server_controls() {
    let (_directory, mut app, ctx) = hardware_project();
    frame(&mut app, &ctx, vec![]);
    click_label(&mut app, &ctx, "File");
    assert!(visible(&mut app, &ctx, "Open plan…"));
    assert!(visible(&mut app, &ctx, "Master project…"));
    assert!(!visible(&mut app, &ctx, "Shared projects…"));
}

#[test]
fn planning_tabs_open_schedule_views_without_records() {
    let (_directory, mut app, ctx) = hardware_project();
    let before = app.session.plan().clone();
    for label in [
        "Overview",
        "Plan",
        "Builds",
        "Reviews",
        "Records",
        "Task Usage",
        "Team Planner",
    ] {
        assert!(
            !visible(&mut app, &ctx, label),
            "{label} is still a navigation tab"
        );
    }
    for (label, view) in [
        ("Network", ScheduleView::Network),
        ("Backlog", ScheduleView::Backlog),
        ("Timeline", ScheduleView::Timeline),
        ("Calendar", ScheduleView::Calendar),
        ("Resources", ScheduleView::Resources),
        ("Procurement", ScheduleView::Procurement),
        ("Reports", ScheduleView::Reports),
        ("Tracking Gantt", ScheduleView::Gantt),
    ] {
        click_label(&mut app, &ctx, label);
        assert_eq!(app.view, view);
        if view == ScheduleView::Resources {
            click_label(&mut app, &ctx, "Team Planner");
            assert_eq!(app.view, ScheduleView::TeamPlanner);
            click_label(&mut app, &ctx, "Task Usage");
            assert_eq!(app.view, ScheduleView::TaskUsage);
            click_label(&mut app, &ctx, "Resource sheet");
            assert_eq!(app.view, ScheduleView::Resources);
        }
    }
    click_label(&mut app, &ctx, "Release enclosure drawing");
    assert!(!visible(&mut app, &ctx, "Compare task recovery"));
    assert_eq!(app.session.plan(), &before);
}

#[test]
fn gantt_tracking_menu_opens_schedule_risk() {
    let mut app = crate::tests::example_app();
    let ctx = Context::default();
    configure(&ctx);
    assert!(!visible(&mut app, &ctx, "Schedule risk"));
    click_label(&mut app, &ctx, "Tracking");
    click_label(&mut app, &ctx, "Schedule risk");
    assert!(visible(&mut app, &ctx, "Run simulation"));
}

#[test]
fn resource_planning_and_forecast_omit_removed_workflows() {
    use std::time::{Duration, Instant};

    let (_directory, mut app, ctx) = hardware_project();
    let original = app.session.plan().clone();
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Planning");
    for removed in [
        "Resource",
        "Schedule risk",
        "Recovery scenarios",
        "Status date",
        "Project currency",
        "Clear leveling",
    ] {
        assert!(!visible(&mut app, &ctx, removed), "{removed}");
    }
    eframe::egui::Popup::close_all(&ctx);
    click_label(&mut app, &ctx, "Tracking Gantt");
    click_label(&mut app, &ctx, "Tracking");
    click_label(&mut app, &ctx, "Schedule risk");
    for label in [
        "Forecast",
        "Task uncertainty",
        "Class ranges",
        "Run simulation",
    ] {
        assert!(visible(&mut app, &ctx, label), "{label} is missing");
    }
    assert!(!visible(&mut app, &ctx, "Risk events"));
    click_label(&mut app, &ctx, "Run simulation");
    let deadline = Instant::now() + Duration::from_secs(5);
    while !visible(&mut app, &ctx, "Simulation finished.") {
        assert!(Instant::now() < deadline, "Forecast did not finish");
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(app.session.plan(), &original);
    click_label(&mut app, &ctx, "Close");
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Leveling");
    for label in ["Preview leveling", "Apply leveling", "Clear leveling"] {
        assert!(visible(&mut app, &ctx, label));
    }
}

#[test]
fn ordinary_schedule_can_be_created_and_saved_without_engineering_setup() {
    use eframe::egui::{Event, Key, Modifiers};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Ordinary.jplan");
    let initial = jacaplan_core::Plan::new("Ordinary project", "2026-06-08".parse().unwrap());
    jacaplan_formats::save_native(&path, &initial).unwrap();
    let mut app = App::new();
    app.open(path.clone());
    let ctx = Context::default();
    ctx.enable_accesskit();
    configure(&ctx);
    assert_eq!(app.view, ScheduleView::Gantt);
    frame(
        &mut app,
        &ctx,
        vec![super::key(Key::Enter, Modifiers::COMMAND)],
    );
    frame(&mut app, &ctx, vec![]);
    frame(
        &mut app,
        &ctx,
        vec![Event::Text("Plan the bench work".into())],
    );
    frame(
        &mut app,
        &ctx,
        vec![super::key(Key::Enter, Modifiers::NONE)],
    );
    click_label(&mut app, &ctx, "File");
    click_label(&mut app, &ctx, "Save");
    let stored = jacaplan_formats::open_native(&path).unwrap();
    assert_eq!(stored.tasks.len(), 1);
    assert_eq!(stored.tasks[0].name, "Plan the bench work");
    assert_eq!(stored.engineering, initial.engineering);
    assert!(app.workspace.is_none());
}
