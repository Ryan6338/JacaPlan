use super::*;

#[test]
fn task_information_shows_an_editable_resizable_comment_on_every_tab() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    let task = TaskId(2);
    app.open_task_information(task, &ctx);
    for _ in 0..6 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(!app.session.plan().comments.contains_key(&task));

    let text_id = egui::Id::new(("task-information-comment", task));
    let resize_id = egui::Id::new(("task-information-comment-resize", task));
    let grip_position = || {
        ctx.read_response(resize_id)
            .expect("vertical resize handle")
            .rect
            .center()
    };
    // Let pointer entry settle the embedded modal's layout before starting the drag.
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![Event::PointerMoved(grip_position())]);
    }
    let before = ctx
        .read_response(text_id)
        .expect("empty comment editor")
        .rect;
    let handle = grip_position();
    let lower = handle + egui::vec2(0.0, 75.0);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    frame(&mut app, &ctx, vec![button(handle, true)]);
    frame(&mut app, &ctx, vec![Event::PointerMoved(lower)]);
    frame(&mut app, &ctx, vec![button(lower, false)]);
    frame(&mut app, &ctx, vec![]);
    let after = ctx.read_response(text_id).unwrap().rect;
    assert!(
        after.height() > before.height() + 40.0,
        "{before:?} -> {after:?}"
    );
    assert!((after.width() - before.width()).abs() <= 1.0);

    click_label(&mut app, &ctx, "Type a comment");
    frame(&mut app, &ctx, vec![Event::Text("First line".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![Event::Text("Second line".into())]);
    assert!(!app.session.plan().comments.contains_key(&task));

    for (tab, occurrence) in [
        ("Scheduling", 0),
        ("Assignments", 0),
        ("Tracking", 1),
        ("Costs", 0),
        ("Risk", 0),
        ("Custom fields", 0),
    ] {
        click_label_at(&mut app, &ctx, tab, occurrence);
        assert!(
            ctx.read_response(text_id).is_some(),
            "comment editor absent on {tab}"
        );
    }
    click_label(&mut app, &ctx, "Save changes");
    assert_eq!(
        app.session.plan().comments[&task].text,
        "First line\nSecond line"
    );
    assert!(app.command(jacaplan_core::Command::Undo));
    assert!(!app.session.plan().comments.contains_key(&task));
}

#[test]
fn file_menu_save_tracks_changes_without_a_confirmation() {
    use jacaplan_formats::{open_native, save_native};

    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("plan.jplan");
    let mut app = example_app();
    let save_disabled = |app: &mut App| {
        let ctx = Context::default();
        ctx.enable_accesskit();
        configure(&ctx);
        click_label(app, &ctx, "File");
        frame(app, &ctx, vec![])
            .platform_output
            .accesskit_update
            .unwrap()
            .nodes
            .into_iter()
            .find_map(|(_, node)| {
                (node.role() == egui::accesskit::Role::Button && node.label() == Some("Save"))
                    .then(|| node.is_disabled())
            })
            .expect("the File menu contains a Save button")
    };
    assert!(
        !save_disabled(&mut app),
        "a new plan can be saved for the first time"
    );
    save_native(&path, app.session.plan()).unwrap();
    app.open(path.clone());
    assert!(save_disabled(&mut app));
    assert!(app.command(jacaplan_core::Command::Add {
        after: app.selected,
        name: "New task".into(),
        duration: WorkDuration::from_minutes(60),
        predecessors: Vec::new(),
    }));
    assert!(app.dirty());
    assert!(!save_disabled(&mut app));

    let ctx = Context::default();
    configure(&ctx);
    let unsaved = frame(&mut app, &ctx, vec![]);
    let status = unsaved
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(text) if text.galley.job.text == "Unsaved changes" => {
                Some(text.galley.rect.translate(text.pos.to_vec2()).left_top())
            }
            _ => None,
        })
        .expect("unsaved changes are visible with both menus closed");
    assert!(status.x > 630.0 && status.y < 30.0);
    assert!(unsaved.shapes.iter().any(|item| matches!(&item.shape,
        Shape::Circle(dot) if dot.fill == Palette::current(&ctx).unsaved
            && (1.0..16.0).contains(&(status.x - dot.center.x))
            && dot.center.y < 30.0)));
    click_label(&mut app, &ctx, "File");
    click_label(&mut app, &ctx, "Save");
    assert_eq!(&open_native(&path).unwrap(), app.session.plan());
    assert!(!app.dirty());
    assert!(app.error.is_none());
    assert!(app.status.is_none());
    assert!(frame(&mut app, &ctx, vec![]).shapes.iter().any(
        |item| matches!(&item.shape, Shape::Text(text) if text.galley.job.text == "Saved locally")
    ));
    assert!(save_disabled(&mut app));
}

#[test]
fn desktop_save_preserves_edits_when_an_agent_has_saved_the_plan() {
    use jacaplan_formats::{open_native, open_native_snapshot, save_native, save_native_versioned};

    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("plan.jplan");
    let mut app = crate::tests::example_app();
    save_native(&path, app.session.plan()).unwrap();
    app.open(path.clone());
    let (mut agent_plan, revision) = open_native_snapshot(&path).unwrap();
    let id = jacaplan_core::TaskId(2);
    let task = &app.session.plan().tasks[app.session.plan().index(id).unwrap()];
    assert!(app.command(jacaplan_core::Command::EditLinked {
        id,
        name: "Desktop draft".into(),
        duration: None,
        predecessors: app.session.plan().dependencies(task).collect(),
        dates: None,
    }));
    agent_plan.name = "Agent save".into();
    save_native_versioned(&path, &agent_plan, Some(&revision)).unwrap();

    assert!(!app.save(false, None));
    assert!(app.error.as_deref().unwrap().contains("changed on disk"));
    assert!(app.dirty());
    assert_eq!(app.session.plan().tasks[1].name, "Desktop draft");
    assert_eq!(open_native(&path).unwrap(), agent_plan);

    // Save As through a different spelling must keep the original revision.
    let nested = temp.path().join("nested");
    std::fs::create_dir(&nested).unwrap();
    let before = std::fs::read(&path).unwrap();
    let hard_link = temp.path().join("hard-link.jplan");
    std::fs::hard_link(&path, &hard_link).unwrap();
    let aliases = vec![nested.join("../plan.jplan"), hard_link];
    #[cfg(unix)]
    let aliases = {
        let link = temp.path().join("alias.jplan");
        std::os::unix::fs::symlink("plan.jplan", &link).unwrap();
        let mut aliases = aliases;
        aliases.push(link);
        aliases
    };
    for alias in aliases {
        app.error = None;
        assert!(!app.save_project_to(alias));
        assert!(app.error.as_deref().unwrap().contains("changed on disk"));
        assert!(app.dirty());
        assert_eq!(app.path.as_ref(), Some(&path));
        assert_eq!(app.saved_revision.as_deref(), Some(revision.as_str()));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
    let copy = temp.path().join("new.jplan");
    assert!(app.save_project_to(copy.clone()));
    assert!(!app.dirty());
    assert_eq!(open_native(&copy).unwrap().tasks[1].name, "Desktop draft");
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn desktop_save_as_detects_a_deleted_original_through_a_relative_alias() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("plan.jplan");
    std::fs::write(&source, SAMPLE).unwrap();
    let mut app = example_app();
    app.open(source.clone());
    std::fs::remove_file(&source).unwrap();
    let nested = dir.path().join("nested");
    std::fs::create_dir(&nested).unwrap();
    assert!(!app.save_project_to(nested.join("../plan.jplan")));
    assert!(app.error.as_deref().unwrap().contains("changed on disk"));
    assert!(!source.exists());
    assert!(app.save_project_to(dir.path().join("copy.jplan")));
}

#[cfg(unix)]
#[test]
fn desktop_exports_protect_the_open_file_and_save_as_checks_aliases() {
    use jacaplan_formats::{mspdi, open_native, open_native_snapshot};
    use std::{fs, os::unix::fs::symlink};

    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("plan.jplan");
    fs::write(&source, SAMPLE).unwrap();
    let mut app = example_app();
    app.open(source.clone());
    let xml = mspdi::review_export(app.session.plan()).unwrap().value;
    let alias = temp.path().join("alias.xml");
    symlink("plan.jplan", &alias).unwrap();
    app.write_project_xml(&alias, &xml);
    assert!(
        app.error
            .take()
            .unwrap()
            .contains("different from the project file")
    );
    assert!(alias.is_symlink());
    assert_eq!(fs::read(&source).unwrap(), SAMPLE);
    assert_eq!(&open_native(&source).unwrap(), app.session.plan());

    let export = temp.path().join("other.xml");
    fs::write(&export, "old export").unwrap();
    app.write_project_xml(&export, &xml);
    assert!(app.error.is_none());
    assert_eq!(fs::read_to_string(&export).unwrap(), xml);
    let alias = temp.path().join("alias.jplan");
    symlink("plan.jplan", &alias).unwrap();
    assert!(app.save_project_to(alias.clone()));
    assert!(alias.is_symlink());
    assert_eq!(
        app.saved_revision.unwrap(),
        open_native_snapshot(&source).unwrap().1
    );
}

#[test]
fn desktop_follows_system_theme_without_reopening_the_plan() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let plan = app.session.plan().clone();
    let selected = app.selected;

    for (system_theme, theme, palette) in [
        (None, egui::Theme::Light, &Palette::LIGHT),
        (Some(egui::Theme::Dark), egui::Theme::Dark, &Palette::DARK),
        (
            Some(egui::Theme::Light),
            egui::Theme::Light,
            &Palette::LIGHT,
        ),
    ] {
        let output = ctx.run(
            egui::RawInput {
                system_theme,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1260.0, 780.0),
                )),
                ..Default::default()
            },
            |ctx| app.draw(ctx, None),
        );
        assert_eq!(ctx.theme(), theme);
        assert_eq!(ctx.style().visuals.window_fill, palette.panel);
        for fill in [
            palette.surface,
            palette.panel,
            palette.stripe,
            palette.critical,
        ] {
            assert!(
                output
                    .shapes
                    .iter()
                    .any(|item| { matches!(&item.shape, Shape::Rect(rect) if rect.fill == fill) })
            );
        }
    }

    assert_eq!(app.session.plan(), &plan);
    assert_eq!(app.selected, selected);
    assert!(!app.dirty());
}

#[test]
fn gantt_view_controls_share_the_undo_and_redo_row() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let output = frame(&mut app, &ctx, vec![]);
    let position = |label: &str| {
        output
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(text) if text.galley.job.text == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label} is visible"))
    };
    let redo = position("Redo");
    let filter = position("All tasks");
    assert!(
        filter.x > redo.x && (filter.y - redo.y).abs() < 8.0,
        "Redo at {redo:?}, All tasks at {filter:?}"
    );
}

#[test]
fn schedule_views_keep_time_block_actions_in_context_menus() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let is_visible = |output: &egui::FullOutput, label| {
        output
            .shapes
            .iter()
            .any(|item| matches!(&item.shape, Shape::Text(text) if text.galley.job.text == label))
    };
    for view in ["Gantt", "Network"] {
        click_label(&mut app, &ctx, view);
        let output = frame(&mut app, &ctx, vec![]);
        for label in [
            "+ Task",
            "+ Milestone",
            "+ Time block",
            "Split task",
            "Organize",
            "Format bar…",
            "Use as time block",
        ] {
            assert!(
                !is_visible(&output, label),
                "{label} appeared in the {view} toolbar"
            );
        }
        right_click_task(&mut app, &ctx, TaskId(2));
        let menu = frame(&mut app, &ctx, vec![]);
        if view == "Gantt" {
            assert!(is_visible(&menu, "Add time block…"));
            assert!(is_visible(&menu, "Use as time block"));
            assert!(is_visible(&menu, "Format bar…"));
            assert!(is_visible(&menu, "Organize"));
            click_label(&mut app, &ctx, "Add time block…");
            assert!(app.task_draft.is_some());
            click_label(&mut app, &ctx, "Cancel");
        } else {
            assert_eq!(app.selected, Some(TaskId(2)));
            assert!(is_visible(&menu, "Convert task to time block"));
            for label in [
                "Add time block…",
                "Use as time block",
                "Format bar…",
                "Organize",
                "Card template",
            ] {
                assert!(!is_visible(&menu, label));
            }
            click_label(&mut app, &ctx, "Convert task to time block");
            assert!(app.session.plan().backlog.blocks().contains(&TaskId(2)));
        }
    }

    use jacaplan_core::{
        Command,
        backlog::{Details, Edit, ItemId, Status},
    };
    assert!(app.command(Command::Backlog(Edit::Add {
        details: Details {
            title: "Inspect controls".into(),
            ..Default::default()
        },
        block: Some(TaskId(2)),
    })));
    let completed = "2h".parse().unwrap();
    assert!(app.command(Command::Backlog(Edit::Add {
        details: Details {
            title: "Check switchgear".into(),
            status: Status::Done,
            completed,
            ..Default::default()
        },
        block: Some(TaskId(2)),
    })));
    right_click_task(&mut app, &ctx, TaskId(2));
    click_label(&mut app, &ctx, "Convert time block to task");
    assert!(is_visible(
        &frame(&mut app, &ctx, vec![]),
        "All backlog items in this time block will move to Unplanned."
    ));
    click_label(&mut app, &ctx, "Cancel");
    assert_eq!(
        app.session.plan().backlog.item(ItemId(1)).unwrap().block,
        Some(TaskId(2))
    );

    right_click_task(&mut app, &ctx, TaskId(2));
    click_label(&mut app, &ctx, "Convert time block to task");
    click_label(&mut app, &ctx, "Convert time block to task");
    let backlog = &app.session.plan().backlog;
    assert!(!backlog.blocks().contains(&TaskId(2)));
    assert_eq!(backlog.item(ItemId(1)).unwrap().block, None);
    let done = backlog.item(ItemId(2)).unwrap();
    assert_eq!(done.block, None);
    assert_eq!(done.details.status, Status::Done);
    assert_eq!(done.history[0].completed, completed);
    assert!(app.command(Command::Undo));
    assert_eq!(
        app.session.plan().backlog.item(ItemId(1)).unwrap().block,
        Some(TaskId(2))
    );
}

#[test]
fn conflict_recovery_retries_compatible_changes_against_the_latest_project() {
    use crate::{EditorSnapshot, ProjectAccess};
    use jacaplan_core::{Session, TaskId, server_api::EditorEdit};
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let base = EditorSnapshot {
        access: ProjectAccess::OWNER,
        revision: 1,
        plan: app.saved.clone(),
    };
    let mut local = base.plan.clone();
    let first = local.index(TaskId(2)).unwrap();
    let second = local.index(TaskId(3)).unwrap();
    local.tasks[first].name = "Local conflicting title".into();
    local.tasks[second].name = "Local compatible title".into();
    let mut remote = base.clone();
    remote.revision += 1;
    remote.plan.tasks[first].name = "Shared title".into();
    let mut merged = remote.clone();
    merged.revision += 1;
    merged.plan.tasks[second].name = local.tasks[second].name.clone();
    let (connection, server) = workspace_http_fixture([
        ("PATCH", "/v1/projects/1/editor", "409 Conflict", Vec::new()),
        ("GET", "/v1/projects/1/editor", "200 OK", json_body(&remote)),
        (
            "PATCH",
            "/v1/projects/1/editor",
            "200 OK",
            json_body(&merged),
        ),
    ]);
    app.open_workspace(&ctx, connection, base);
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    app.session = Session::new(local.clone()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.workspace.as_ref().unwrap().error.as_deref()
        != Some(crate::server_client::SAVE_CONFLICT)
    {
        assert!(
            Instant::now() < deadline,
            "The server conflict never reached the desktop"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(app.session.plan(), &local);
    click_label(&mut app, &ctx, "Keep compatible edits");
    while app.saved != merged.plan {
        assert!(
            Instant::now() < deadline,
            "The compatible edits were not saved"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(app.session.plan(), &merged.plan);
    let payloads = server.join().unwrap();
    assert_eq!(
        payloads[2],
        json_body(&EditorEdit {
            base: remote.plan,
            edited: merged.plan
        })
    );
}

#[test]
fn automatic_recovery_preserves_simultaneously_added_tasks_and_their_links() {
    use crate::{EditorSnapshot, ProjectAccess};
    use jacaplan_core::{Command, Dependency, Session, server_api::EditorEdit};
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let base = EditorSnapshot {
        access: ProjectAccess::OWNER,
        revision: 1,
        plan: app.saved.clone(),
    };
    let add = |name: &str, predecessors| Command::AddLinked {
        after: None,
        name: name.into(),
        duration: WorkDuration::DAY.into(),
        predecessors,
    };
    let mut local = Session::new(base.plan.clone()).unwrap();
    let first = local.execute(add("My new task", vec![])).unwrap().unwrap();
    let link = |predecessor| Dependency {
        predecessor,
        link: Default::default(),
    };
    let second = local
        .execute(add("My follow-up", vec![link(first)]))
        .unwrap()
        .unwrap();
    let mut remote = Session::new(base.plan.clone()).unwrap();
    let peer = remote
        .execute(add("Teammate's new task", vec![]))
        .unwrap()
        .unwrap();
    assert_eq!(peer, first);
    let shared = EditorSnapshot {
        revision: 2,
        plan: remote.plan().clone(),
        ..base.clone()
    };
    let first = remote.execute(add("My new task", vec![])).unwrap().unwrap();
    let saved_second = remote
        .execute(add("My follow-up", vec![link(first)]))
        .unwrap()
        .unwrap();
    let merged = EditorSnapshot {
        revision: 3,
        plan: remote.plan().clone(),
        ..base.clone()
    };
    let (connection, server) = workspace_http_fixture([
        ("PATCH", "/v1/projects/1/editor", "409 Conflict", Vec::new()),
        ("GET", "/v1/projects/1/editor", "200 OK", json_body(&shared)),
        (
            "PATCH",
            "/v1/projects/1/editor",
            "200 OK",
            json_body(&merged),
        ),
    ]);
    app.open_workspace(&ctx, connection, base);
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    app.session = local;
    app.select(second, false);
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.saved != merged.plan {
        assert!(
            Instant::now() < deadline,
            "The added tasks were not saved together"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(app.selected, Some(saved_second));
    let plan = app.session.plan();
    assert_eq!(
        plan.dependencies(&plan.tasks[plan.index(saved_second).unwrap()])
            .collect::<Vec<_>>(),
        vec![link(first)]
    );
    let payloads = server.join().unwrap();
    assert_eq!(
        payloads[2],
        json_body(&EditorEdit {
            base: shared.plan,
            edited: merged.plan
        })
    );
}

#[test]
fn desktop_sends_the_revision_with_a_timeline_highlight_when_supported() {
    use crate::{EditorSnapshot, ProjectAccess};
    use jacaplan_core::{Command, TimelineBar, server_api::PresenceResponse};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    assert!(app.command(Command::SetTimeline(vec![TimelineBar::new(
        "Shared delivery"
    )])));
    app.saved = app.session.plan().clone();
    let snapshot = EditorSnapshot {
        access: ProjectAccess::OWNER,
        revision: 3,
        plan: app.saved.clone(),
    };
    let heartbeat = PresenceResponse {
        access: snapshot.access,
        revision: snapshot.revision,
        participants: Vec::new(),
    };
    let (mut connection, server) = workspace_http_fixture([(
        "PUT",
        "/v1/projects/1/presence/revision",
        "200 OK",
        json_body(&heartbeat),
    )]);
    connection.server = connection.server.with_revision_presence_for_test();
    app.open_workspace(&ctx, connection, snapshot);
    app.view = ScheduleView::Timeline;
    frame(&mut app, &ctx, vec![]);
    let requests = server.join().unwrap();
    let body = String::from_utf8_lossy(&requests[0]);
    assert!(body.contains(r#""revision":3"#));
    assert!(body.contains(r#""target":{"kind":"timeline","index":0,"task":null}"#));
}

#[test]
fn finishing_a_task_with_remaining_duration_offers_cancel_or_one_undoable_finish() {
    use jacaplan_core::{Command, TaskId, TaskProgressEdit};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let id = TaskId(2);
    assert!(app.command(Command::SetTaskProgress {
        id,
        edit: TaskProgressEdit::RemainingDuration(Some("2h".parse().unwrap())),
    }));
    let before = app.session.plan().clone();
    let index = before.index(id).unwrap();
    let finish = app.session.schedule().rows[index].finish.datetime();
    let command = Command::SetTaskProgress {
        id,
        edit: TaskProgressEdit::ActualFinish(Some(finish)),
    };
    assert!(!app.command(command.clone()));
    assert_eq!(app.session.plan(), &before);
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    click_label(&mut app, &ctx, "Cancel");
    assert!(app.finish_forecast.is_none());
    assert_eq!(app.session.plan(), &before);

    assert!(!app.command(command));
    frame(&mut app, &ctx, vec![]);
    click_label(&mut app, &ctx, "Clear estimates and finish");
    let planning = &app.session.plan().resources.tasks[&id].planning;
    assert_eq!(planning.actual_finish, Some(finish));
    assert_eq!(planning.remaining_duration, None);
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan(), &before);
}

#[test]
fn calendar_go_to_date_accepts_short_input_and_centres_the_text() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    click_label(&mut app, &ctx, "Calendar");
    let id = egui::Id::new("calendar-go-to-date");
    ctx.memory_mut(|memory| memory.request_focus(id));
    let output = frame(
        &mut app,
        &ctx,
        vec![
            key(Key::A, Modifiers::COMMAND),
            Event::Text("Jan 25".into()),
        ],
    );
    let rect = ctx.read_response(id).unwrap().rect;
    let y = output
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(t) if t.galley.job.text == "Jan 25" && item.clip_rect.intersects(rect) => {
                Some(t.pos.y + t.galley.size().y / 2.0)
            }
            _ => None,
        })
        .expect("Calendar date input");
    assert!((y - rect.center().y).abs() < 1.5, "{y} vs {rect:?}");
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.calendar_focus().to_string(), "2026-01-25");
}

#[test]
fn calendar_moves_links_and_adds_tasks_from_the_month_view() {
    use jacaplan_core::{ConstraintKind, TaskId};
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    click_label(&mut app, &ctx, "Calendar");
    assert!(app.view == ScheduleView::Calendar);
    let find = |app: &mut App, label: &str| {
        frame(app, &ctx, vec![])
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(text) if text.galley.job.text == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label} is visible in Calendar"))
    };
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let drag = |app: &mut App, source: &str, destination: &str| {
        let from = find(app, source);
        let to = find(app, destination);
        frame(
            app,
            &ctx,
            vec![Event::PointerMoved(from), button(from, true)],
        );
        frame(
            app,
            &ctx,
            vec![Event::PointerMoved(from + egui::vec2(5.0, 0.0))],
        );
        frame(app, &ctx, vec![Event::PointerMoved(to)]);
        frame(app, &ctx, vec![button(to, false)]);
    };
    let _ = find(&mut app, "January 2026");
    drag(&mut app, "Draft field guide", "16");
    assert_eq!(
        app.session.schedule().rows[4].start.date.to_string(),
        "2026-01-16"
    );
    click_label(&mut app, &ctx, "Link tasks");
    drag(&mut app, "Task A · Bench setup", "Draft field guide");
    assert!(
        app.session.plan().tasks[4]
            .predecessors
            .contains(&TaskId(2))
    );
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(!app.calendar_view.link_mode);

    click_label(&mut app, &ctx, "14");
    let _ = find(&mut app, "Wednesday, 14 January 2026");
    // The agenda's milestone button sits below the date heading.
    let output = frame(&mut app, &ctx, vec![]);
    let add = output
        .shapes
        .iter()
        .filter_map(|item| match &item.shape {
            Shape::Text(text) if text.galley.job.text == "+ Milestone" => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .max_by(|left, right| left.y.total_cmp(&right.y))
        .unwrap();
    frame(
        &mut app,
        &ctx,
        vec![Event::PointerMoved(add), button(add, true)],
    );
    frame(&mut app, &ctx, vec![button(add, false)]);
    frame(&mut app, &ctx, vec![]);
    frame(
        &mut app,
        &ctx,
        vec![Event::Text("Field date review".into())],
    );
    let output = frame(&mut app, &ctx, vec![]);
    let submit = output
        .shapes
        .iter()
        .filter_map(|item| match &item.shape {
            Shape::Text(text) if text.galley.job.text == "Add milestone" => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .max_by(|left, right| left.y.total_cmp(&right.y))
        .unwrap();
    frame(
        &mut app,
        &ctx,
        vec![Event::PointerMoved(submit), button(submit, true)],
    );
    frame(&mut app, &ctx, vec![button(submit, false)]);
    let new = app.session.plan().tasks.last().unwrap();
    assert_eq!(new.name, "Field date review");
    assert_eq!(
        app.session.plan().constraint(new.id).unwrap().kind,
        ConstraintKind::StartNoEarlier
    );
    assert_eq!(
        app.session
            .schedule()
            .rows
            .last()
            .unwrap()
            .start
            .date
            .to_string(),
        "2026-01-14"
    );
}

#[test]
fn startup_is_empty_and_the_example_opens_as_a_regular_plan() {
    let mut app = App::new();
    assert!(app.session.plan().tasks.is_empty());
    assert!(app.selected.is_none());
    assert!(app.path.is_none());
    assert!(!app.dirty());

    let path =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("examples/parallel-tracks.jplan");
    app.open(path.clone());
    assert_eq!(app.path.as_ref(), Some(&path));
    assert_eq!(app.session.plan().name, "Field Kit Launch");
    assert!(!app.session.plan().tasks.is_empty());
    assert!(!app.dirty());
}

#[test]
fn project_name_tracks_the_native_title_and_stays_out_of_the_planning_area() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    for name in ["Field Kit Launch", "Renamed project"] {
        if app.session.plan().name != name {
            let mut plan = app.session.plan().clone();
            plan.name = name.into();
            app.load(plan, None);
        }
        let output = frame(&mut app, &ctx, vec![]);
        let title = format!("JacaPlan - {name}");
        assert!(
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .iter()
                .any(|command| {
                    matches!(command, egui::ViewportCommand::Title(value) if value == &title)
                })
        );
        assert!(!output.shapes.iter().any(|item| {
            matches!(&item.shape, Shape::Text(text) if (text.galley.job.text == name && text.pos.y >= 30.0)
                || text.galley.job.text == "PROJECT FINISH"
                || text.galley.job.text == "START DRIVER"
                || text.galley.job.text.starts_with("Starts "))
        }));
    }
}

#[test]
fn titlebar_keeps_a_drag_gap_and_the_planning_tabs_in_every_theme() {
    let ctx = Context::default();
    let mut app = example_app();
    let minimum = crate::titlebar::viewport().min_inner_size.unwrap();
    assert!(
        minimum.x <= 640.0,
        "the planner must fit a half-screen tile"
    );
    let mut plan = app.session.plan().clone();
    plan.name = "A very long project title ".repeat(18);
    let name = plan.name.trim().to_owned();
    app.load(plan, None);
    for theme in crate::theme::ThemeChoice::ALL {
        crate::theme::apply(&ctx, theme);
        // A 1469-point work area splits into two slightly different tiles.
        for (width, scale) in [
            (1260.0, 1.0),
            (734.0, 1.25),
            (735.0, 1.25),
            (minimum.x, 1.25),
            (820.0, 1.0),
            (1260.0, 1.0),
        ] {
            let mut input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 680.0),
                )),
                ..Default::default()
            };
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .native_pixels_per_point = Some(scale);
            // Read the drag region in the same pass as the text, including on resize.
            let mut gap = egui::Rect::NOTHING;
            let output = ctx.run(input, |ctx| {
                app.draw(ctx, None);
                gap = ctx
                    .read_response(crate::titlebar::caption_id())
                    .unwrap()
                    .rect;
            });
            let text_rect = |label: &str| {
                output
                    .shapes
                    .iter()
                    .find_map(|item| match &item.shape {
                        Shape::Text(text) if text.galley.job.text == label => {
                            Some(text.galley.rect.translate(text.pos.to_vec2()))
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing {label} at {width} in {theme:?}"))
            };
            let caption = text_rect(&name);
            let file = text_rect("File");
            let menu = ctx
                .read_response(crate::menu::toolbar::project_menu_id())
                .unwrap()
                .rect;
            assert!(file.right() < menu.left() && menu.left() - file.right() < 45.0);
            let status = text_rect("Local plan");
            let version = text_rect(crate::titlebar::VERSION);
            assert!(
                (caption.center().x - gap.center().x).abs() <= 1.0,
                "{caption:?} in {gap:?}"
            );
            assert!(caption.left() > menu.right() && caption.right() < status.left() - 12.0);
            assert!(status.right() < version.left() && version.top() < 30.0);
            let controls = if cfg!(target_os = "macos") {
                0.0
            } else {
                126.0
            };
            assert!((width - controls - version.right() - 12.0).abs() <= 1.0);
            assert!(
                caption.width() >= 90.0 && caption.height() < 30.0,
                "{caption:?}"
            );
            assert!(text_rect("Gantt").top() > menu.bottom());
            assert!(text_rect("Reports").top() > menu.bottom());
        }
    }
    crate::theme::apply(&ctx, crate::theme::ThemeChoice::System);
}

#[test]
fn titlebar_project_menu_opens_settings_at_the_minimum_width() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    let minimum = crate::titlebar::viewport().min_inner_size.unwrap();
    let mut draw = |events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, minimum)),
                events,
                ..Default::default()
            },
            |ctx| app.draw(ctx, None),
        )
    };
    for label in ["Project menu", "Configure Project"] {
        draw(vec![]);
        let output = draw(vec![]);
        let pos = if label == "Project menu" {
            ctx.read_response(crate::menu::toolbar::project_menu_id())
                .unwrap()
                .rect
                .center()
        } else {
            output
                .shapes
                .iter()
                .find_map(|item| match &item.shape {
                    Shape::Text(text) if text.galley.job.text == label => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {label}"))
        };
        let mouse = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        draw(vec![Event::PointerMoved(pos), mouse(true)]);
        draw(vec![mouse(false)]);
    }
    assert!(app.settings.is_some());
    assert!(!egui::Popup::is_any_open(&ctx));
}

#[test]
fn titlebar_drags_only_from_the_project_caption() {
    let ctx = Context::default();
    configure(&ctx);
    for (label, moves) in [
        ("Field Kit Launch", true),
        ("File", false),
        ("Project menu", false),
        ("Local plan", false),
        ("?", false),
        (crate::titlebar::VERSION, false),
        ("Gantt", false),
    ] {
        let mut app = example_app();
        let output = frame(&mut app, &ctx, vec![]);
        let pos = if label == "Project menu" {
            ctx.read_response(crate::menu::toolbar::project_menu_id())
                .unwrap()
                .rect
                .center()
        } else {
            output
                .shapes
                .iter()
                .find_map(|item| match &item.shape {
                    Shape::Text(text) if text.galley.job.text == label => {
                        Some(text.pos + text.galley.rect.center().to_vec2())
                    }
                    _ => None,
                })
                .unwrap()
        };
        let mouse = |pos, pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(
            &mut app,
            &ctx,
            vec![Event::PointerMoved(pos), mouse(pos, true)],
        );
        let end = pos + egui::vec2(60.0, 22.0);
        let moved = frame(&mut app, &ctx, vec![Event::PointerMoved(end)]);
        assert_eq!(
            moved.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::StartDrag),
            moves,
            "{label}"
        );
        frame(&mut app, &ctx, vec![mouse(end, false)]);
    }
}

#[test]
fn titlebar_drag_keeps_the_embedded_dialog_open() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    app.error = Some("Keep this dialog open".into());
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    let caption = egui::pos2(630.0, 15.0);
    for pressed in [true, false] {
        let mut input = egui::RawInput {
            events: vec![
                Event::PointerMoved(caption),
                Event::PointerButton {
                    pos: caption,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
            ..Default::default()
        };
        eframe::App::raw_input_hook(&mut app, &ctx, &mut input);
        let output = ctx.run(input, |ctx| app.draw(ctx, None));
        assert_eq!(
            output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::StartDrag),
            pressed
        );
        assert!(app.error.is_some());
    }
}

#[cfg(not(target_os = "macos"))]
#[test]
fn titlebar_close_preserves_unsaved_edits() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    app.recovered = true;
    frame(&mut app, &ctx, vec![]);
    let pos = egui::pos2(1239.0, 15.0);
    let mouse = |pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(&mut app, &ctx, vec![Event::PointerMoved(pos), mouse(true)]);
    let clicked = frame(&mut app, &ctx, vec![mouse(false)]);
    let root = egui::ViewportId::ROOT;
    assert!(
        clicked.viewport_output[&root]
            .commands
            .contains(&egui::ViewportCommand::Close)
    );
    let mut input = egui::RawInput::default();
    input
        .viewports
        .get_mut(&root)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    let output = ctx.run(input, |ctx| app.draw(ctx, None));
    assert!(
        output.viewport_output[&root]
            .commands
            .contains(&egui::ViewportCommand::CancelClose)
    );
    assert!(matches!(app.pending, Some(crate::Switch::Close)));
    assert!(app.dirty() && !app.close_allowed);
}

#[test]
fn app_quit_keeps_a_task_draft_until_the_user_saves_it() {
    use egui::{ViewportCommand, ViewportEvent, ViewportId};

    let ctx = Context::default();
    configure(&ctx);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("quit.jplan");
    std::fs::write(&path, crate::tests::SAMPLE).unwrap();
    let mut app = example_app();
    app.open(path.clone());
    let task = TaskId(2);
    let comment = "Task draft for Quit";
    app.open_task_information(task, &ctx);
    for _ in 0..6 {
        frame(&mut app, &ctx, vec![]);
    }
    click_label(&mut app, &ctx, "Type a comment");
    frame(&mut app, &ctx, vec![Event::Text(comment.into())]);

    app.request_app_quit(&ctx);
    click_label(&mut app, &ctx, "Keep editing");
    assert!(app.task_information.as_ref().unwrap().dirty());
    assert!(!app.app_quit_close && app.pending.is_none());
    assert_eq!(std::fs::read(&path).unwrap(), crate::tests::SAMPLE);

    app.request_app_quit(&ctx);
    click_label(&mut app, &ctx, "Save task changes");
    assert!(app.task_information.is_none());
    assert_eq!(app.session.plan().comments[&task].text, comment);
    assert_eq!(std::fs::read(&path).unwrap(), crate::tests::SAMPLE);
    assert!(app.app_quit_close);

    let mut input = egui::RawInput::default();
    input
        .viewports
        .get_mut(&ViewportId::ROOT)
        .unwrap()
        .events
        .push(ViewportEvent::Close);
    eframe::App::raw_input_hook(&mut app, &ctx, &mut input);
    let output = ctx.run(input, |ctx| app.draw(ctx, None));
    assert!(
        output.viewport_output[&ViewportId::ROOT]
            .commands
            .contains(&ViewportCommand::CancelClose)
    );
    assert!(matches!(app.pending, Some(crate::Switch::Close)));
    click_label(&mut app, &ctx, "Save");
    assert!(app.close_allowed && !app.dirty());
    let (saved, _) = jacaplan_formats::open_native_session_snapshot(&path).unwrap();
    assert_eq!(saved.plan().comments[&task].text, comment);
}

#[test]
fn project_menu_groups_settings_and_leaves_save_in_file() {
    let ctx = Context::default();
    configure(&ctx);
    ctx.enable_accesskit();
    let mut app = App::new();
    let closed = frame(&mut app, &ctx, vec![]);
    let labels = ["Configure Project", "Theme", "Task categories"];
    let visible = |output: &egui::FullOutput, label: &str| {
        output.shapes.iter().any(|item| {
            matches!(&item.shape,
            Shape::Text(text) if text.galley.job.text == label)
        })
    };
    assert!(visible(&closed, "File"));
    assert!(visible(&closed, "Local plan"));
    assert!(visible(&closed, crate::titlebar::VERSION));
    assert!(!visible(&closed, "Save"));
    assert!(
        closed
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes
            .iter()
            .any(|(_, node)| node.role() == egui::accesskit::Role::Button
                && node.label() == Some("Project menu"))
    );
    assert!(labels.iter().all(|label| !visible(&closed, label)));
    ctx.memory_mut(|memory| memory.request_focus(crate::menu::toolbar::project_menu_id()));
    frame(&mut app, &ctx, vec![key(Key::Space, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![]);
    let opened = frame(&mut app, &ctx, vec![]);
    for label in labels {
        assert!(visible(&opened, label), "missing {label}");
    }
    assert!(!visible(&opened, "Save"));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(!egui::Popup::is_any_open(&ctx));
}

#[test]
fn active_tab_underline_reaches_the_divider() {
    let ctx = Context::default();
    configure(&ctx);
    let output = frame(&mut App::new(), &ctx, vec![]);
    let underline = output
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::LineSegment { points, stroke }
                if stroke.width == 3.0
                    && stroke.color == Palette::LIGHT.accent
                    && points[0].y < 80.0 =>
            {
                Some(points[0].y + stroke.width / 2.0)
            }
            _ => None,
        })
        .expect("the active tab underline is painted");
    assert!(underline < 70.0);
    assert!(output.shapes.iter().any(|item| matches!(&item.shape,
        Shape::LineSegment { points, stroke }
            if stroke.color == Palette::LIGHT.line
                && points[1].x - points[0].x > 500.0
                && (points[0].y + stroke.width / 2.0 - underline).abs() < 0.01
    )));
}

#[test]
fn task_field_formula_is_editable_in_the_dialog_and_calculated_in_the_grid() {
    use jacaplan_core::{CustomFieldId, FieldKind, FieldScope, TaskId};
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    app.board_layout.view.columns = [
        false, true, false, false, false, false, false, false, false, false,
    ];
    app.board_layout.refresh_view();
    click_label(&mut app, &ctx, "Columns");
    click_label(&mut app, &ctx, "Custom fields…");
    click_label(&mut app, &ctx, "Text");
    click_label(&mut app, &ctx, "Number");
    click_label(&mut app, &ctx, "Field name");
    frame(&mut app, &ctx, vec![Event::Text("Duration hours".into())]);
    click_label(&mut app, &ctx, "Calculate with a formula");
    click_label(&mut app, &ctx, "Insert function");
    click_label(&mut app, &ctx, "Abs");
    click_label(&mut app, &ctx, "Insert field");
    click_label(&mut app, &ctx, "Duration");
    frame(&mut app, &ctx, vec![Event::Text(" / 60".into())]);
    click_label(&mut app, &ctx, "Use formula for summary rows");
    click_label(&mut app, &ctx, "Save field");
    let field = CustomFieldId::slot(FieldScope::Task, FieldKind::Number, 1).unwrap();
    assert!(app.error.is_none(), "{:?}", app.error);
    assert_eq!(app.cell_text(TaskId(2), crate::Column::Custom(field)), "8");
    assert_eq!(app.cell_text(TaskId(1), crate::Column::Custom(field)), "32");
    app.start_edit(TaskId(2), crate::Column::Custom(field));
    assert!(app.edit.is_none());
    app.paste_gantt((1, jacaplan_core::GANTT_COLUMNS), "99");
    assert!(app.error.is_some());
    assert_eq!(app.cell_text(TaskId(2), crate::Column::Custom(field)), "8");
}

#[test]
fn green_check_indicator_uses_a_glyph_available_in_the_bundled_fonts() {
    let ctx = Context::default();
    configure(&ctx);
    let _ = ctx.run(egui::RawInput::default(), |ctx| {
        let (mark, _) = crate::field_indicators::glyph(
            jacaplan_core::IndicatorIcon::GreenCheck,
            Palette::current(ctx),
        );
        assert!(ctx.fonts(|fonts| fonts.has_glyphs(&egui::FontId::proportional(15.0), mark)));
    });
}

#[test]
fn custom_fields_can_be_created_and_edited_in_both_tables() {
    use jacaplan_core::{CustomFieldId, FieldKind, FieldScope, ResourceId, TaskId};
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    app.board_layout.view.columns = [
        false, true, false, false, false, false, false, false, false, false,
    ];
    app.board_layout.refresh_view();
    frame(&mut app, &ctx, vec![]);
    click_label(&mut app, &ctx, "Columns");
    click_label(&mut app, &ctx, "Custom fields…");
    click_label(&mut app, &ctx, "Field name");
    frame(&mut app, &ctx, vec![Event::Text("Delivery gate".into())]);
    click_label(&mut app, &ctx, "Save field");
    let field = CustomFieldId::slot(FieldScope::Task, FieldKind::Text, 1).unwrap();
    assert_eq!(
        app.session.plan().custom_fields[&field].definition.name,
        "Delivery gate"
    );
    assert_eq!(
        app.board_layout
            .view
            .custom_column(jacaplan_core::GANTT_COLUMNS),
        Some(field)
    );
    app.start_edit(TaskId(2), crate::Column::Custom(field));
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![Event::Text("Ready".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(
        app.cell_text(TaskId(2), crate::Column::Custom(field)),
        "Ready"
    );
    app.paste_gantt((1, jacaplan_core::GANTT_COLUMNS), "  Reviewed  ");
    assert_eq!(
        app.cell_text(TaskId(2), crate::Column::Custom(field)),
        "  Reviewed  "
    );

    app.view = ScheduleView::Resources;
    frame(&mut app, &ctx, vec![]);
    click_label(&mut app, &ctx, "Planning");
    click_label(&mut app, &ctx, "Custom fields…");
    click_label(&mut app, &ctx, "Field name");
    frame(&mut app, &ctx, vec![Event::Text("Depot".into())]);
    click_label(&mut app, &ctx, "Save field");
    let field = CustomFieldId::slot(FieldScope::Resource, FieldKind::Text, 1).unwrap();
    assert_eq!(
        app.session.plan().custom_fields[&field].definition.name,
        "Depot"
    );
    app.paste_resource_sheet((0, 0), "Field crew\tWork\t\t\t\t\t\t\t\t\tBrisbane");
    let value = |app: &App| {
        app.session
            .plan()
            .custom_value(field, ResourceId(1).0)
            .unwrap()
            .to_string()
    };
    assert_eq!(value(&app), "Brisbane");
    app.paste_resource_sheet((0, 10), "Adelaide");
    assert_eq!(value(&app), "Adelaide");
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(value(&app), "Brisbane");
}

#[test]
fn recurring_task_dialog_merges_compatible_changes_after_a_live_conflict() {
    use crate::{EditorSnapshot, ProjectAccess};
    use jacaplan_core::{Command, Recurrence, RecurrenceEnd, RecurrencePattern, Session};
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let recurrence = Recurrence {
        start: app.session.plan().start,
        every: 1,
        pattern: RecurrencePattern::Daily { working_days: true },
        end: RecurrenceEnd::Count { count: 2 },
        duration: "1h".parse().unwrap(),
        nonworking: Default::default(),
        calendar: None,
        ignore_resource_calendars: false,
    };
    assert!(app.command(Command::AddRecurring {
        after: None,
        name: "Planning review".into(),
        recurrence: recurrence.clone()
    }));
    let task = app.selected.unwrap();
    app.saved = app.session.plan().clone();
    let snapshot = EditorSnapshot {
        access: ProjectAccess::OWNER,
        revision: 1,
        plan: app.saved.clone(),
    };
    let mut remote = Session::new(snapshot.plan.clone()).unwrap();
    remote
        .execute(Command::UpdateRecurring {
            id: task,
            name: "Shared planning review".into(),
            recurrence: Recurrence {
                every: 2,
                ..recurrence
            },
        })
        .unwrap();
    let remote = EditorSnapshot {
        plan: remote.plan().clone(),
        revision: 2,
        ..snapshot.clone()
    };
    let (connection, server) = workspace_refresh_fixture(&remote);
    app.open_workspace(&ctx, connection, snapshot);
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    app.view = ScheduleView::Timeline;
    app.open_recurring_task(Some(task));
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    click_label(&mut app, &ctx, "Planning review");
    frame(&mut app, &ctx, vec![key(Key::A, Modifiers::COMMAND)]);
    frame(
        &mut app,
        &ctx,
        vec![Event::Text("My planning review".into())],
    );
    app.workspace.as_mut().unwrap().resume_test_heartbeat();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.session.plan() != &remote.plan {
        assert!(
            Instant::now() < deadline,
            "The shared recurrence never reached the open editor"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    server.join().unwrap();
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    click_label(&mut app, &ctx, "Save recurring task");
    assert!(app.recurring_task.is_some());
    assert_eq!(app.session.plan(), &remote.plan);
    click_label(&mut app, &ctx, "Keep my changes");
    assert!(app.recurring_task.is_none());
    let plan = app.session.plan();
    assert_eq!(
        plan.tasks[plan.index(task).unwrap()].name,
        "My planning review"
    );
    assert_eq!(
        plan.recurring_tasks[&task].recurrence.every,
        remote.plan.recurring_tasks[&task].recurrence.every
    );
}

#[test]
fn recurring_task_editor_creates_a_series_and_assigns_a_crew() {
    use jacaplan_core::{Command, Resource, ResourceId, ResourceKind};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    assert!(app.command(Command::SaveResource(Resource::new(
        ResourceId(0),
        "Meeting crew",
        ResourceKind::Work
    ))));
    let click = |app: &mut App, label| click_label(app, &ctx, label);
    right_click_task(&mut app, &ctx, TaskId(2));
    click(&mut app, "Organize");
    click(&mut app, "New recurring task…");
    click(&mut app, "Weekly coordination");
    frame(
        &mut app,
        &ctx,
        vec![Event::Text("Weekly coordination".into())],
    );
    click(&mut app, "Daily");
    click(&mut app, "Weekly");
    click(&mut app, "Thu");
    click(&mut app, "Save recurring task");
    assert!(app.error.is_none());
    let summary = app.selected.unwrap();
    let series = &app.session.plan().recurring_tasks[&summary];
    assert_eq!(series.occurrences.len(), 5);
    assert!(
        app.session
            .plan()
            .is_summary(app.session.plan().index(summary).unwrap())
    );
    assert!(
        series
            .occurrences
            .keys()
            .any(|date| chrono::Datelike::weekday(date) == chrono::Weekday::Thu)
    );

    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::ALT)]);
    click(&mut app, "Assignments");
    click(&mut app, "Assign resources");
    click(&mut app, "+ Assign resource");
    click(&mut app, "Meeting crew");
    click(&mut app, "Save changes");
    let plan = app.session.plan();
    let series = &plan.recurring_tasks[&summary];
    assert!(series.assignments.contains_key(&ResourceId(1)));
    assert!(series.occurrences.values().all(|id| {
        plan.resources.tasks[id]
            .assignments
            .contains_key(&ResourceId(1))
    }));
    let occurrence = *series.occurrences.values().next().unwrap();
    app.select(occurrence, true);
    right_click_task(&mut app, &ctx, occurrence);
    click(&mut app, "Organize");
    click(&mut app, "Edit recurring task…");
    assert!(app.recurring_task.is_some());
    click(&mut app, "Cancel");
    assert!(app.recurring_task.is_none());
}

#[test]
fn double_clicking_a_task_shows_its_information_in_both_views() {
    for view in [ScheduleView::Gantt, ScheduleView::Network] {
        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        app.view = view;
        let original = app.session.plan().clone();
        let task = &original.tasks[original.index(crate::TaskId(3)).unwrap()];
        let visible = frame(&mut app, &ctx, vec![]);
        let point = visible
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(shape) if shape.galley.job.text == task.name => {
                    Some(shape.pos + shape.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("task is visible in the schedule");
        let click = |pressed| Event::PointerButton {
            pos: point,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(
            &mut app,
            &ctx,
            vec![Event::PointerMoved(point), click(true)],
        );
        frame(&mut app, &ctx, vec![click(false)]);
        assert!(app.task_information.is_none());
        frame(&mut app, &ctx, vec![click(true)]);
        frame(&mut app, &ctx, vec![click(false)]);

        assert_eq!(app.selected, Some(task.id));
        assert!(app.task_information.is_some());
        assert!(app.edit.is_none());
        let opened = frame(&mut app, &ctx, vec![]);
        for expected in [
            "Task information",
            "Task name",
            "Tue, 13 Jan 2026 08:00",
            "3 working days",
        ] {
            assert!(
                opened
                    .shapes
                    .iter()
                    .any(|item| matches!(&item.shape, Shape::Text(shape)
                if shape.galley.job.text == expected)),
                "missing information: {expected}"
            );
        }
        let mut labels = Vec::new();
        for _ in 0..5 {
            let output = frame(
                &mut app,
                &ctx,
                vec![
                    Event::PointerMoved(egui::pos2(620.0, 490.0)),
                    Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, -130.0),
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
            labels.extend(output.shapes.iter().filter_map(|item| match &item.shape {
                Shape::Text(shape) => Some(shape.galley.job.text.clone()),
                _ => None,
            }));
        }
        for expected in ["#2  Task A · Bench setup", "#7  Release to field"] {
            assert!(
                labels.iter().any(|label| label == expected),
                "missing linked task: {expected}"
            );
        }
        frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
        assert!(app.task_information.is_none());
        frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::ALT)]);
        assert!(app.task_information.is_some());
        assert_eq!(app.session.plan(), &original);
    }
}

#[test]
fn task_information_edits_validate_and_save_together() {
    let ctx = Context::default();
    ctx.set_os(egui::os::OperatingSystem::Windows);
    configure(&ctx);
    let mut app = crate::tests::example_app();
    app.view = ScheduleView::Network;
    let task_id = crate::TaskId(3);
    app.selected = Some(task_id);
    let original = app.session.plan().clone();
    let replace = |value: &str| vec![key(Key::A, Modifiers::COMMAND), Event::Text(value.into())];

    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::ALT)]);
    frame(&mut app, &ctx, replace("Discarded change"));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.task_information.as_ref().unwrap().dirty());
    click_label(&mut app, &ctx, "Discard changes");
    assert!(app.task_information.is_none());
    assert_eq!(app.session.plan(), &original);

    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::ALT)]);
    frame(&mut app, &ctx, replace("Inspect revised kit"));
    frame(&mut app, &ctx, vec![key(Key::Tab, Modifiers::NONE)]);
    let preview = frame(&mut app, &ctx, replace("4h"));
    assert!(
        preview
            .shapes
            .iter()
            .any(|item| matches!(&item.shape, Shape::Text(shape)
        if shape.galley.job.text == "Tue, 13 Jan 2026 12:00"))
    );
    assert_eq!(app.session.plan(), &original);
    frame(&mut app, &ctx, vec![key(Key::Tab, Modifiers::NONE)]);
    frame(&mut app, &ctx, replace("7"));
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.session.plan(), &original);
    assert!(!app.session.can_undo());

    frame(&mut app, &ctx, replace("6"));
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![]);
    let updated = frame(&mut app, &ctx, vec![]);
    assert!(app.task_information.is_some());
    assert_eq!(app.selected, Some(task_id));
    let plan = app.session.plan();
    let row = plan.index(task_id).unwrap();
    let task = &plan.tasks[row];
    assert_eq!(task.name, "Inspect revised kit");
    assert_eq!(task.duration.minutes(), 240);
    assert_eq!(task.predecessors, [crate::TaskId(6)]);
    let timing = &app.session.schedule().rows[row];
    assert!(
        timing.start.date
            > app.session.schedule().rows[plan.index(crate::TaskId(6)).unwrap()]
                .finish
                .date
    );
    assert!(
        updated
            .shapes
            .iter()
            .any(|item| matches!(&item.shape, Shape::Text(shape)
        if shape.galley.job.text == "4 working hours"))
    );

    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(app.session.plan(), &original);
}

#[test]
fn task_information_shortcut_saves_only_the_draft_and_escape_offers_three_choices() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    let id = TaskId(2);
    let original = app.session.plan().clone();
    let replace = |text: &str| vec![key(Key::A, Modifiers::COMMAND), Event::Text(text.into())];
    let visible = |out: &egui::FullOutput, name: &str| {
        out.shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.job.text == name))
    };
    app.open_task_information(id, &ctx);
    for _ in 0..5 {
        frame(&mut app, &ctx, vec![]);
    }
    frame(&mut app, &ctx, replace("First revision"));
    assert!(app.task_information.as_ref().unwrap().dirty());
    frame(&mut app, &ctx, vec![key(Key::S, Modifiers::COMMAND)]);
    let ready = frame(&mut app, &ctx, vec![]);
    assert!(visible(&ready, "Saved to plan"));
    assert!(
        app.task_information
            .as_ref()
            .is_some_and(|info| !info.dirty())
    );
    assert_eq!(app.session.plan().tasks[1].name, "First revision");
    assert_eq!(app.saved, original);
    click_label(&mut app, &ctx, "Type a comment");
    frame(&mut app, &ctx, vec![Event::Text("Keep this".into())]);
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    let prompt = frame(&mut app, &ctx, vec![]);
    for name in ["Save Changes?", "Save", "Discard changes", "Keep editing"] {
        assert!(visible(&prompt, name), "{name} missing");
    }
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.task_information.as_ref().unwrap().dirty());
    assert!(!app.session.plan().comments.contains_key(&id));
    click_label(&mut app, &ctx, "Close");
    click_label(&mut app, &ctx, "Save");
    assert!(app.task_information.is_none());
    assert_eq!(app.session.plan().comments[&id].text, "Keep this");
    assert_eq!(app.saved, original);
}

#[test]
fn task_information_invalid_save_on_close_keeps_the_draft_open() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    let original = app.session.plan().clone();
    app.open_task_information(TaskId(2), &ctx);
    for _ in 0..5 {
        frame(&mut app, &ctx, vec![]);
    }
    frame(&mut app, &ctx, vec![key(Key::Tab, Modifiers::NONE)]);
    frame(
        &mut app,
        &ctx,
        vec![
            key(Key::A, Modifiers::COMMAND),
            Event::Text("invalid duration".into()),
        ],
    );
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    click_label(&mut app, &ctx, "Save");
    assert!(app.task_information.as_ref().unwrap().dirty());
    assert_eq!(app.session.plan(), &original);
    let out = frame(&mut app, &ctx, vec![]);
    assert!(
        out.shapes
            .iter()
            .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.job.text=="invalid duration"))
    );
}

#[test]
fn task_information_native_close_cancels_the_window_until_the_draft_is_resolved() {
    use egui::{ViewportCommand, ViewportEvent, ViewportId};
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };
    let ctx = Context::default();
    configure(&ctx);
    ctx.set_embed_viewports(false);
    let events = Rc::new(RefCell::new(Vec::<Event>::new()));
    let closing = Rc::new(Cell::new(false));
    let prompt = Rc::new(Cell::new(false));
    let input_events = events.clone();
    let close = closing.clone();
    let asked = prompt.clone();
    Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        let id = viewport.ids.this;
        let mut input = egui::RawInput {
            viewport_id: id,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(740., 660.),
            )),
            events: input_events.take(),
            ..Default::default()
        };
        let window = input.viewports.entry(id).or_default();
        window.parent = Some(ViewportId::ROOT);
        if close.get() {
            window.events.push(ViewportEvent::Close);
        }
        let output = ctx.run(input, |ctx| (viewport.viewport_ui_cb)(ctx));
        asked.set(
            output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.job.text=="Save Changes?")),
        );
    });
    let mut app = example_app();
    app.open_task_information(TaskId(2), &ctx);
    for _ in 0..5 {
        frame(&mut app, &ctx, vec![]);
    }
    events.replace(vec![
        key(Key::A, Modifiers::COMMAND),
        Event::Text("Native edit".into()),
    ]);
    frame(&mut app, &ctx, vec![]);
    assert!(app.task_information.as_ref().unwrap().dirty());
    closing.set(true);
    let root = frame(&mut app, &ctx, vec![]);
    let child = crate::popup::TASK_INFORMATION.id();
    assert!(
        root.viewport_output[&child]
            .commands
            .contains(&ViewportCommand::CancelClose)
    );
    assert!(prompt.get());
    assert!(app.task_information.as_ref().unwrap().dirty());
    closing.set(false);
    events.replace(vec![key(Key::S, Modifiers::COMMAND)]);
    frame(&mut app, &ctx, vec![]);
    assert!(app.task_information.is_none());
    assert_eq!(app.session.plan().tasks[1].name, "Native edit");
}

#[test]
fn task_information_uses_a_separate_viewport() {
    use egui::{ViewportEvent, ViewportId};
    use std::{cell::Cell, rc::Rc};

    let ctx = Context::default();
    configure(&ctx);
    ctx.set_embed_viewports(false);
    let request_close = Rc::new(Cell::new(false));
    let observed = Rc::new(Cell::new(false));
    let size = Rc::new(Cell::new(egui::vec2(740.0, 660.0)));
    let window_size = size.clone();
    let close = request_close.clone();
    let received = observed.clone();
    Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        assert_eq!(viewport.ids.parent, ViewportId::ROOT);
        assert_eq!(
            viewport.ids.this,
            ViewportId::from_hash_of("task-information")
        );
        let mut input = egui::RawInput {
            viewport_id: viewport.ids.this,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                window_size.get(),
            )),
            ..Default::default()
        };
        let window = input.viewports.entry(viewport.ids.this).or_default();
        window.parent = Some(ViewportId::ROOT);
        if close.get() {
            window.events.push(ViewportEvent::Close);
        }
        let output = ctx.run(input, |ctx| (viewport.viewport_ui_cb)(ctx));
        if !close.get() {
            for label in ["Save changes", "Close"] {
                let text = output
                    .shapes
                    .iter()
                    .find_map(|item| match &item.shape {
                        Shape::Text(text) if text.galley.job.text == label => Some(text),
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("Missing button {label}"));
                assert!(
                    text.pos.y + text.galley.size().y <= window_size.get().y - 8.0,
                    "{label} is clipped"
                );
            }
            assert!(
                output
                    .shapes
                    .iter()
                    .any(|item| matches!(&item.shape, Shape::Text(text)
                if text.galley.job.text == "Custom fields"))
            );
        }
        received.set(true);
    });
    let mut app = crate::tests::example_app();
    let original = app.session.plan().clone();
    app.open_task_information(TaskId(2), &ctx);
    frame(&mut app, &ctx, vec![]);
    assert!(observed.get());
    assert!(app.task_information.is_some());

    size.set(egui::vec2(460.0, 400.0));
    frame(&mut app, &ctx, vec![]);
    request_close.set(true);
    let root = frame(&mut app, &ctx, vec![]);
    assert!(app.task_information.is_none());
    assert!(
        !root.viewport_output[&ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::Close)
    );
    assert_eq!(app.session.plan(), &original);
}

#[test]
fn task_information_saves_a_mixed_summary_priority() {
    use egui::accesskit::{Action, ActionRequest, Role};
    use jacaplan_core::{Command, GanttField};

    let ctx = Context::default();
    ctx.enable_accesskit();
    configure(&ctx);
    let mut app = example_app();
    assert!(app.command(Command::SetTaskPriority {
        id: TaskId(2),
        priority: 250
    }));
    let original = app.session.plan().clone();
    app.open_task_information(TaskId(1), &ctx);
    frame(&mut app, &ctx, vec![]);
    click_label(&mut app, &ctx, "Scheduling");
    let tree = frame(&mut app, &ctx, vec![])
        .platform_output
        .accesskit_update
        .unwrap();
    let (input, _) = tree
        .nodes
        .iter()
        .find(|(_, node)| node.role() == Role::TextInput && node.value() == Some("Mixed"))
        .expect("Mixed priority on the summary");
    frame(
        &mut app,
        &ctx,
        vec![Event::AccessKitActionRequest(ActionRequest {
            target: *input,
            action: Action::Focus,
            data: None,
        })],
    );
    frame(
        &mut app,
        &ctx,
        vec![key(Key::A, Modifiers::COMMAND), Event::Text("600".into())],
    );
    assert_eq!(app.session.plan(), &original);
    frame(&mut app, &ctx, vec![key(Key::S, Modifiers::COMMAND)]);
    let priority = crate::Column::Field(GanttField::Priority);
    for id in 1..=3 {
        assert_eq!(app.cell_text(TaskId(id), priority), "600");
    }
    assert_eq!(app.cell_text(TaskId(4), priority), "500");
}

#[test]
fn task_information_keeps_edits_across_tabs_and_saves_as_one_undo_step() {
    use egui::accesskit::{Action, ActionRequest, Role};
    use jacaplan_core::{Command, CustomFieldId, FieldDefinition, FieldKind, FieldScope};

    let ctx = Context::default();
    ctx.enable_accesskit();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let task = TaskId(2);
    let custom = CustomFieldId::slot(FieldScope::Task, FieldKind::Text, 1).unwrap();
    assert!(app.command(Command::SaveCustomField {
        field: custom,
        definition: Some(FieldDefinition {
            name: "Zone".into(),
            ..Default::default()
        }),
    }));
    let original = app.session.plan().clone();
    app.select(task, false);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::ALT)]);

    let type_field = |app: &mut App, label: &str, value: &str| {
        let tree = frame(app, &ctx, vec![])
            .platform_output
            .accesskit_update
            .unwrap();
        let input = tree
            .nodes
            .iter()
            .find(|(_, node)| {
                node.role() == Role::TextInput
                    && node.labelled_by().iter().any(|label_id| {
                        tree.nodes
                            .iter()
                            .any(|(id, item)| id == label_id && item.value() == Some(label))
                    })
            })
            .unwrap_or_else(|| panic!("Missing field {label}"));
        frame(
            app,
            &ctx,
            vec![Event::AccessKitActionRequest(ActionRequest {
                target: input.0,
                action: Action::Focus,
                data: None,
            })],
        );
        frame(
            app,
            &ctx,
            vec![key(Key::A, Modifiers::COMMAND), Event::Text(value.into())],
        );
    };
    click_label(&mut app, &ctx, "Costs");
    type_field(&mut app, "Fixed Cost", "42.50");
    click_label(&mut app, &ctx, "Custom fields");
    type_field(&mut app, "Zone", "Assembly bay");
    click_label_at(&mut app, &ctx, "Tracking", 1);
    type_field(&mut app, "% Complete", "25%");
    assert_eq!(app.session.plan(), &original);
    click_label(&mut app, &ctx, "Save changes");
    let plan = app.session.plan();
    assert_eq!(plan.fixed_cost(task).cents, 4_250);
    assert_eq!(
        app.cell_text(task, crate::Column::Custom(custom)),
        "Assembly bay"
    );
    assert_eq!(
        app.session.schedule().rows[plan.index(task).unwrap()].percent_complete,
        25
    );
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(app.session.plan(), &original);
}

#[test]
fn network_add_rejects_invalid_links_and_undo_removes_a_complete_task() {
    let ctx = Context::default();
    ctx.set_os(egui::os::OperatingSystem::Windows);
    configure(&ctx);
    let mut app = crate::tests::example_app();
    app.view = ScheduleView::Network;
    app.network.focus_selection();
    let original = app.session.plan().clone();
    let predecessor = app.selected.unwrap();
    let name = "Inspect spares";

    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![key(Key::Insert, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![Event::Text(name.into())]);
    frame(&mut app, &ctx, vec![key(Key::Tab, Modifiers::NONE)]);
    frame(
        &mut app,
        &ctx,
        vec![key(Key::A, Modifiers::COMMAND), Event::Text("2".into())],
    );
    frame(&mut app, &ctx, vec![key(Key::Tab, Modifiers::NONE)]);
    frame(
        &mut app,
        &ctx,
        vec![Event::Text(original.next_id.saturating_add(1).to_string())],
    );
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.task_draft.is_some());
    assert_eq!(app.session.plan(), &original);
    assert!(!app.session.can_undo());

    frame(
        &mut app,
        &ctx,
        vec![
            key(Key::A, Modifiers::COMMAND),
            Event::Text(format!("#{predecessor}")),
        ],
    );
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    let created = frame(&mut app, &ctx, vec![]);
    assert!(app.task_draft.is_none());
    let plan = app.session.plan();
    let row = plan.index(app.selected.unwrap()).unwrap();
    let task = &plan.tasks[row];
    assert_eq!(task.name, name);
    assert_eq!(task.duration.minutes(), WorkDuration::DAY.minutes() * 2);
    assert_eq!(task.predecessors, [predecessor]);
    let schedule = app.session.schedule();
    let from = &schedule.rows[plan.index(predecessor).unwrap()];
    assert!(schedule.rows[row].start.date > from.finish.date);
    assert!(
        created
            .shapes
            .iter()
            .any(|item| matches!(&item.shape, Shape::Text(shape)
        if shape.galley.job.text == name))
    );
    let new_id = task.id;

    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(app.session.plan(), &original);
    frame(&mut app, &ctx, vec![key(Key::Y, Modifiers::COMMAND)]);
    let plan = app.session.plan();
    assert_eq!(
        plan.tasks[plan.index(new_id).unwrap()].predecessors,
        [predecessor]
    );
}

#[test]
fn replacing_the_document_discards_confirmations_and_settings_for_the_old_tasks() {
    let mut app = crate::tests::example_app();
    let task = app.session.plan().tasks[0].id;
    app.confirm_task_deletion(task);
    assert!(app.deletion.is_some());
    app.settings = Some(crate::dialogs::Settings::new(
        app.session.plan(),
        app.session.schedule(),
    ));
    app.schedule_risk = Some(Default::default());
    app.finish_forecast = Some(crate::dialogs::FinishForecastDraft::new(
        jacaplan_core::Command::SetTaskActive {
            id: task,
            active: false,
        },
        task,
        None,
        0,
    ));
    let replacement = jacaplan_core::Plan::new("New document", app.session.plan().start);
    app.load(replacement, None);
    assert!(app.deletion.is_none());
    assert!(app.settings.is_none());
    assert!(app.finish_forecast.is_none());
    assert!(app.schedule_risk.is_none());
}

#[test]
fn task_information_clears_the_main_window_hover_once_and_allows_idle_frames() {
    let ctx = Context::default();
    configure(&ctx);
    ctx.set_embed_viewports(false);
    let mut app = example_app();
    let at = egui::pos2(90.0, 180.0);
    frame(&mut app, &ctx, vec![Event::PointerMoved(at)]);
    assert_eq!(ctx.pointer_hover_pos(), Some(at));
    app.open_task_information(TaskId(2), &ctx);
    let mut first = egui::RawInput::default();
    app.route_popup_input(&ctx, &mut first);
    assert!(matches!(first.events.as_slice(), [Event::PointerGone]));
    let _ = ctx.run(first, |_| {});
    assert_eq!(ctx.pointer_hover_pos(), None);
    let mut idle = egui::RawInput::default();
    app.route_popup_input(&ctx, &mut idle);
    assert!(
        idle.events.is_empty(),
        "Idle popups must not queue another frame"
    );
}

#[test]
fn main_window_click_raises_the_native_popup_without_forwarding_the_click() {
    let ctx = Context::default();
    configure(&ctx);
    ctx.set_embed_viewports(false);
    let mut app = example_app();
    frame(&mut app, &ctx, vec![]);
    let menu = ctx
        .read_response(crate::menu::toolbar::project_menu_id())
        .unwrap()
        .rect
        .center();
    app.open_task_information(TaskId(2), &ctx);
    let task = crate::popup::TASK_INFORMATION.id();
    let shared = crate::popup::SHARED_PROJECTS.id();
    let click = |pos| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    };

    let body = egui::pos2(80.0, 80.0);
    for (popup, pos) in [(task, menu), (shared, body)] {
        if popup == shared {
            app.shared_projects.open();
        }
        let mut input = egui::RawInput {
            events: vec![click(pos)],
            ..Default::default()
        };
        app.route_popup_input(&ctx, &mut input);
        assert!(matches!(input.events.as_slice(), [Event::PointerGone]));
        let output = ctx.run(input, |ctx| {
            ctx.show_viewport_deferred(popup, egui::ViewportBuilder::default(), |_, _| {});
        });
        assert!(
            !output.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::StartDrag)
        );
        assert!(matches!(
            output.viewport_output[&popup].commands.as_slice(),
            [
                egui::ViewportCommand::Minimized(false),
                egui::ViewportCommand::Focus
            ]
        ));
    }

    app.error = Some("A dialog in the main window".into());
    let mut input = egui::RawInput {
        events: vec![click(body)],
        ..Default::default()
    };
    app.route_popup_input(&ctx, &mut input);
    assert!(matches!(
        input.events.as_slice(),
        [Event::PointerButton { pressed: true, .. }]
    ));
}
