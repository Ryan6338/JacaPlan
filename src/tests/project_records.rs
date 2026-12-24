use super::*;

#[test]
fn automatic_recovery_preserves_simultaneous_backlog_items_and_the_open_card() {
    use crate::{EditorSnapshot, PresenceTarget, ProjectAccess};
    use jacaplan_core::{
        Command, Session,
        backlog::{Details, Edit},
        server_api::EditorEdit,
    };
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
    let add = |title: &str| {
        Command::Backlog(Edit::Add {
            details: Details {
                title: title.into(),
                ..Details::default()
            },
            block: None,
        })
    };
    let mut local = Session::new(base.plan.clone()).unwrap();
    local.execute(add("My Backlog review")).unwrap();
    let original_id = local.plan().backlog.items().last().unwrap().id;
    let mut remote = Session::new(base.plan.clone()).unwrap();
    remote.execute(add("Peer Backlog review")).unwrap();
    assert_eq!(
        remote.plan().backlog.items().last().unwrap().id,
        original_id
    );
    let shared = EditorSnapshot {
        revision: 2,
        plan: remote.plan().clone(),
        ..base.clone()
    };
    remote.execute(add("My Backlog review")).unwrap();
    let assigned = remote.plan().backlog.items().last().unwrap().id;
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
    app.view = ScheduleView::Backlog;
    let original = std::mem::replace(&mut app.saved, app.session.plan().clone());
    click_label(&mut app, &ctx, "My Backlog review");
    assert_eq!(
        app.workspace_activity(&ctx).target,
        Some(PresenceTarget::Backlog { item: original_id })
    );
    app.saved = original;
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.saved != merged.plan {
        assert!(
            Instant::now() < deadline,
            "Both Backlog items were not saved"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        app.workspace_activity(&ctx).target,
        Some(PresenceTarget::Backlog { item: assigned })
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
fn backlog_draft_receives_live_changes_and_saves_only_its_own_fields() {
    use crate::{EditorSnapshot, PresenceMode, PresenceTarget, ProjectAccess};
    use jacaplan_core::{
        Command, Session,
        backlog::{Details, Edit, ItemId, Status},
    };
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let item = ItemId(1);
    let original = Details {
        title: "Inspect field cabinet".into(),
        ..Details::default()
    };
    assert!(app.command(Command::Backlog(Edit::Add {
        details: original.clone(),
        block: None
    })));
    app.saved = app.session.plan().clone();
    let snapshot = EditorSnapshot {
        access: ProjectAccess::OWNER,
        revision: 1,
        plan: app.saved.clone(),
    };
    let mut remote = Session::new(snapshot.plan.clone()).unwrap();
    remote
        .execute(Command::Backlog(Edit::Update {
            id: item,
            details: Details {
                status: Status::Blocked,
                ..original
            },
        }))
        .unwrap();
    let remote = EditorSnapshot {
        plan: remote.plan().clone(),
        revision: 2,
        ..snapshot.clone()
    };
    let (connection, server) = workspace_refresh_fixture(&remote);
    app.open_workspace(&ctx, connection, snapshot);
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    click_label(&mut app, &ctx, "Backlog");
    right_click_label(&mut app, &ctx, "Inspect field cabinet");
    click_label(&mut app, &ctx, "Item information…");
    frame(&mut app, &ctx, vec![key(Key::A, Modifiers::COMMAND)]);
    frame(
        &mut app,
        &ctx,
        vec![Event::Text("Inspect west cabinet".into())],
    );
    let activity = app.workspace_activity(&ctx);
    assert_eq!(activity.mode, PresenceMode::Editing);
    assert_eq!(activity.target, Some(PresenceTarget::Backlog { item }));

    app.workspace.as_mut().unwrap().resume_test_heartbeat();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app
        .session
        .plan()
        .backlog
        .item(item)
        .unwrap()
        .details
        .status
        != Status::Blocked
    {
        assert!(
            Instant::now() < deadline,
            "The live update never reached the Backlog editor"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    server.join().unwrap();
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    let output = frame(&mut app, &ctx, vec![]);
    let visible_statuses = output
        .shapes
        .iter()
        .filter(
            |shape| matches!(&shape.shape, Shape::Text(text) if text.galley.job.text == "Blocked"),
        )
        .count();
    assert!(
        visible_statuses >= 2,
        "Both the row and the open editor show the shared status"
    );
    click_label(&mut app, &ctx, "Save item");
    let details = &app.session.plan().backlog.item(item).unwrap().details;
    assert_eq!(details.title, "Inspect west cabinet");
    assert_eq!(details.status, Status::Blocked);
}

#[test]
fn backlog_item_editor_saves_on_shortcut_or_close_and_allows_discard() {
    use jacaplan_core::{
        Command,
        backlog::{Details, Edit},
    };
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    assert!(app.command(Command::Backlog(Edit::Add {
        details: Details {
            title: "Original work".into(),
            ..Default::default()
        },
        block: None,
    })));
    click_label(&mut app, &ctx, "Backlog");
    for (before, after, button) in [
        ("Original work", "Revised work", None),
        ("Revised work", "Temporary work", Some("Discard changes")),
        ("Revised work", "Final work", Some("Save")),
    ] {
        right_click_label(&mut app, &ctx, before);
        click_label(&mut app, &ctx, "Item information…");
        frame(
            &mut app,
            &ctx,
            vec![key(Key::A, Modifiers::COMMAND), Event::Text(after.into())],
        );
        if let Some(label) = button {
            frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
            for _ in 0..3 {
                frame(&mut app, &ctx, vec![]);
            }
            click_label(&mut app, &ctx, label);
        } else {
            frame(&mut app, &ctx, vec![key(Key::S, Modifiers::COMMAND)]);
        }
        assert!(!app.backlog_view.has_dialog());
        assert_eq!(
            app.session.plan().backlog.items()[0].details.title,
            if button == Some("Discard changes") {
                before
            } else {
                after
            }
        );
    }
}

#[test]
fn backlog_table_enters_a_row_and_edits_or_cancels_cells() {
    use jacaplan_core::{Command, backlog::Status};
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    click_label(&mut app, &ctx, "Backlog");
    click_label(&mut app, &ctx, "New backlog item");
    frame(&mut app, &ctx, vec![Event::Text("Check connectors".into())]);
    frame(&mut app, &ctx, vec![key(Key::Tab, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![Event::Text("Blocked".into())]);
    for _ in 0..2 {
        frame(&mut app, &ctx, vec![key(Key::Tab, Modifiers::NONE)]);
        frame(&mut app, &ctx, vec![]);
    }
    frame(&mut app, &ctx, vec![Event::Text("2h 30m".into())]);
    assert!(app.session.plan().backlog.items().is_empty());
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    let items = app.session.plan().backlog.items();
    assert_eq!(items.len(), 1, "{:?}", app.error);
    assert_eq!(items[0].details.title, "Check connectors");
    assert_eq!(items[0].details.status, Status::Blocked);
    assert_eq!(items[0].details.remaining.unwrap().minutes(), 150);
    assert!(app.command(Command::Undo));
    assert!(app.session.plan().backlog.items().is_empty());
    assert!(app.command(Command::Redo));
    click_label(&mut app, &ctx, "Check connectors");
    frame(
        &mut app,
        &ctx,
        vec![Event::Text("Inspect connectors".into())],
    );
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(
        app.session.plan().backlog.items()[0].details.title,
        "Inspect connectors"
    );
    click_label(&mut app, &ctx, "2h 30m");
    frame(&mut app, &ctx, vec![Event::Text("8h".into())]);
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert_eq!(
        app.session.plan().backlog.items()[0]
            .details
            .remaining
            .unwrap()
            .minutes(),
        150
    );
    click_label(&mut app, &ctx, "Blocked");
    click_label_at(&mut app, &ctx, "In progress", 0);
    assert_eq!(
        app.session.plan().backlog.items()[0].details.status,
        Status::InProgress
    );
}

#[test]
fn backlog_enter_continues_entry_and_the_editor_menu_saves_before_assigning() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    click_label(&mut app, &ctx, "Backlog");
    click_label(&mut app, &ctx, "New backlog item");
    for title in ["Check sensors", "Calibrate"] {
        frame(&mut app, &ctx, vec![Event::Text(title.into())]);
        frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    }
    assert_eq!(app.session.plan().backlog.items().len(), 2);
    click_label(&mut app, &ctx, "Calibrate");
    frame(
        &mut app,
        &ctx,
        vec![Event::Text("Calibrate sensors".into())],
    );
    right_click_label(&mut app, &ctx, "Calibrate sensors");
    click_label(&mut app, &ctx, "Assign item…");
    assert!(app.backlog_view.has_dialog());
    assert_eq!(
        app.session.plan().backlog.items()[1].details.title,
        "Calibrate sensors"
    );
    click_label(&mut app, &ctx, "Cancel");
    assert!(!app.backlog_view.editing());
}

#[test]
fn backlog_read_only_access_hides_row_entry_and_the_edit_menu() {
    use crate::{EditorConnection, EditorSnapshot, ProjectAccess};
    use jacaplan_core::{
        Command,
        backlog::{Details, Edit},
    };
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    assert!(app.command(Command::Backlog(Edit::Add {
        details: Details {
            title: "Read only check".into(),
            ..Default::default()
        },
        block: None,
    })));
    let mut access = ProjectAccess::OWNER;
    access.resources.edit = false;
    app.saved = app.session.plan().clone();
    assert!(app.open_workspace(
        &ctx,
        EditorConnection {
            server: crate::server_client::Server::offline_test(),
            project: "1".into(),
        },
        EditorSnapshot {
            access,
            revision: 1,
            plan: app.saved.clone(),
        },
    ));
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    click_label(&mut app, &ctx, "Backlog");
    click_label(&mut app, &ctx, "Read only check");
    frame(&mut app, &ctx, vec![key(Key::Insert, Modifiers::NONE)]);
    right_click_label(&mut app, &ctx, "Read only check");
    let output = frame(&mut app, &ctx, vec![]);
    assert!(!app.backlog_view.editing());
    assert!(!output.shapes.iter().any(|s| matches!(&s.shape, Shape::Text(t)
        if matches!(t.galley.job.text.as_str(), "New backlog item" | "Add item below" | "Edit cell"))));
}

#[test]
fn backlog_border_insert_can_prepend_and_cancel_a_new_item() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    click_label(&mut app, &ctx, "Backlog");
    click_label(&mut app, &ctx, "New backlog item");
    frame(&mut app, &ctx, vec![Event::Text("Second".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    click_insert(&mut app, &ctx, "Second", true, 32.0);
    assert!(app.backlog_view.inline_active());
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert_eq!(app.session.plan().backlog.items().len(), 1);
    click_insert(&mut app, &ctx, "Second", false, 32.0);
    frame(&mut app, &ctx, vec![Event::Text("First".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.session.plan().backlog.items()[0].details.title, "First");
}

#[test]
fn backlog_right_click_inserts_below_and_undo_removes_only_the_insert() {
    use jacaplan_core::{
        Command,
        backlog::{Details, Edit},
    };
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    for title in ["First check", "Last check"] {
        assert!(app.command(Command::Backlog(Edit::Add {
            details: Details {
                title: title.into(),
                ..Default::default()
            },
            block: None,
        })));
    }
    click_label(&mut app, &ctx, "Backlog");
    right_click_label(&mut app, &ctx, "First check");
    click_label(&mut app, &ctx, "Add item below");
    frame(&mut app, &ctx, vec![Event::Text("Middle check".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    let titles = |app: &App| {
        app.session
            .plan()
            .backlog
            .items()
            .iter()
            .map(|item| item.details.title.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(titles(&app), ["First check", "Middle check", "Last check"]);
    assert!(app.command(Command::Undo));
    assert_eq!(titles(&app), ["First check", "Last check"]);
    right_click_label(&mut app, &ctx, "Last check");
    click_label(&mut app, &ctx, "Edit cell");
    frame(&mut app, &ctx, vec![Event::Text("Renamed".into())]);
    click_label(&mut app, &ctx, "Gantt");
    assert_eq!(titles(&app), ["First check", "Renamed"]);
}

#[test]
fn backlog_owner_effort_and_invalid_entries_use_cell_validation() {
    use jacaplan_core::{Command, Resource, ResourceId, ResourceKind};
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    assert!(app.command(Command::SaveResource(Resource::new(
        ResourceId(0),
        "Lee",
        ResourceKind::Work
    ))));
    let owner = *app.session.plan().resources.pool.keys().next().unwrap();
    click_label(&mut app, &ctx, "Backlog");
    right_click_label(&mut app, &ctx, "New backlog item");
    click_label(&mut app, &ctx, "Add item");
    frame(&mut app, &ctx, vec![Event::Text("Check wiring".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    click_label(&mut app, &ctx, "Unassigned");
    click_label(&mut app, &ctx, &format!("Lee · #{owner}"));
    assert_eq!(
        app.session.plan().backlog.items()[0].details.owner,
        Some(owner)
    );
    click_label(&mut app, &ctx, "0h");
    frame(&mut app, &ctx, vec![Event::Text("25m".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    click_label(&mut app, &ctx, "Unestimated");
    frame(&mut app, &ctx, vec![Event::Text("bad".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.backlog_view.inline_active() && app.error.is_some());
    assert!(
        app.session.plan().backlog.items()[0]
            .details
            .remaining
            .is_none()
    );
    click_label(&mut app, &ctx, "OK");
    frame(&mut app, &ctx, vec![key(Key::A, Modifiers::COMMAND)]);
    frame(&mut app, &ctx, vec![Event::Text("45m".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    let details = &app.session.plan().backlog.items()[0].details;
    assert_eq!(details.completed.minutes(), 25);
    assert_eq!(
        details.remaining,
        Some(WorkDuration::from_minutes(45)),
        "{:?}",
        app.error
    );
}

#[test]
fn backlog_subtasks_support_inline_entry_collapse_outline_and_bulk_ownership() {
    use jacaplan_core::{
        Command, Resource, ResourceId, ResourceKind,
        backlog::{Details, Edit},
    };
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    assert!(app.command(Command::SaveResource(Resource::new(
        ResourceId(0),
        "Lee",
        ResourceKind::Work
    ))));
    let owner = app.session.plan().resources.pool.keys().next().copied();
    for title in ["Prototype", "Delivery"] {
        assert!(app.command(Command::Backlog(Edit::Add {
            details: Details {
                title: title.into(),
                owner,
                ..Default::default()
            },
            block: None,
        })));
    }
    click_label(&mut app, &ctx, "Backlog");
    right_click_label(&mut app, &ctx, "Prototype");
    click_label(&mut app, &ctx, "Add subtask");
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert_eq!(app.session.plan().backlog.items().len(), 2);
    right_click_label(&mut app, &ctx, "Prototype");
    click_label(&mut app, &ctx, "Add subtask");
    frame(&mut app, &ctx, vec![Event::Text("Build board".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    let child = &app.session.plan().backlog.items()[1];
    assert_eq!(
        (
            child.depth,
            child.details.owner,
            child.details.title.as_str()
        ),
        (1, owner, "Build board")
    );
    ctx.enable_accesskit();
    let toggle = |app: &mut App, label: &str| {
        let output = frame(app, &ctx, vec![]);
        let tree = output.platform_output.accesskit_update.unwrap();
        let bounds = tree
            .nodes
            .iter()
            .find_map(|(_, node)| {
                (node.label() == Some(label))
                    .then(|| node.bounds())
                    .flatten()
            })
            .unwrap_or_else(|| panic!("Missing {label}"));
        let pos = egui::pos2(
            ((bounds.x0 + bounds.x1) / 2.) as f32,
            ((bounds.y0 + bounds.y1) / 2.) as f32,
        );
        click_at(app, &ctx, pos, egui::PointerButton::Primary, 6);
    };
    toggle(&mut app, "Collapse subtasks");
    let output = frame(&mut app, &ctx, vec![]);
    assert!(
        !output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.job.text == "Build board"))
    );
    assert!(
        output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.job.text == "0/1 done"))
    );
    toggle(&mut app, "Expand subtasks");
    click_label(&mut app, &ctx, "Build board");
    frame(&mut app, &ctx, vec![key(Key::ArrowLeft, Modifiers::ALT)]);
    assert_eq!(app.session.plan().backlog.items()[1].depth, 0);
    click_label(&mut app, &ctx, "Build board");
    frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::ALT)]);
    assert_eq!(app.session.plan().backlog.items()[1].depth, 1);
    click_label(&mut app, &ctx, "Lee");
    click_label(&mut app, &ctx, "Unassigned");
    assert_eq!(app.session.plan().backlog.items()[0].details.owner, None);
    assert_eq!(app.session.plan().backlog.items()[1].details.owner, owner);
    right_click_label(&mut app, &ctx, "Prototype");
    click_label(&mut app, &ctx, "Assign owner to all subtasks…");
    click_label(&mut app, &ctx, "Apply to all");
    assert_eq!(app.session.plan().backlog.items()[1].details.owner, None);
    click_insert(&mut app, &ctx, "Build board", false, 32.0);
    frame(&mut app, &ctx, vec![Event::Text("Design board".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.session.plan().backlog.items()[1].depth, 1);
    drag_table_rows(
        &mut app,
        &ctx,
        "Move backlog item Prototype",
        "Move backlog item Delivery",
        true,
    );
    let items = app.session.plan().backlog.items();
    assert_eq!(
        items
            .iter()
            .map(|i| (i.details.title.as_str(), i.depth))
            .collect::<Vec<_>>(),
        [
            ("Delivery", 0),
            ("Prototype", 0),
            ("Design board", 1),
            ("Build board", 1)
        ]
    );
}

#[test]
fn backlog_summary_block_assignment_leaves_completed_work_in_place() {
    use jacaplan_core::{
        Command,
        backlog::{Details, Edit, ItemId, Status},
    };
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    let block = add_time_block_in_desktop(&mut app, &ctx, "Build window");
    let parent = ItemId(1);
    assert!(app.command(Command::Backlog(Edit::Add {
        details: Details {
            title: "Batch".into(),
            ..Default::default()
        },
        block: None
    })));
    for (title, status, target) in [
        ("Tested", Status::Done, Some(block)),
        ("Rework", Status::Ready, None),
    ] {
        assert!(app.command(Command::Backlog(Edit::AddSubtask {
            parent,
            details: Details {
                title: title.into(),
                status,
                ..Default::default()
            },
            block: target
        })));
    }
    click_label(&mut app, &ctx, "Backlog");
    click_label(&mut app, &ctx, "Partially planned");
    click_label(&mut app, &ctx, "Choose a destination");
    click_label_at(&mut app, &ctx, &format!("Build window · #{block}"), 1);
    click_label(&mut app, &ctx, "Assign");
    assert_eq!(
        app.session
            .plan()
            .backlog
            .summary(parent)
            .unwrap()
            .single_block(),
        Some(block)
    );
    assert!(app.command(Command::Backlog(Edit::AddSubtask {
        parent,
        details: Details {
            title: "Later".into(),
            ..Default::default()
        },
        block: None,
    })));
    app.backlog_view.filter = crate::backlog_view::Filter::Block(block);
    let output = frame(&mut app, &ctx, vec![]);
    assert!(
        output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.job.text == "1/2 done"))
    );
    assert!(
        !output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.job.text == "Later"))
    );
    right_click_label(&mut app, &ctx, "Batch");
    click_label(&mut app, &ctx, "Assign unfinished subtasks…");
    let dialog = frame(&mut app, &ctx, vec![]);
    assert!(
        dialog
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.job.text == "1 selected"))
    );
    click_label(&mut app, &ctx, "Choose a destination");
    click_label(&mut app, &ctx, "Unplanned");
    click_label(&mut app, &ctx, "Assign");
    let book = &app.session.plan().backlog;
    assert_eq!(book.items()[1].block, Some(block));
    assert_eq!(book.items()[2].block, None);
}

#[test]
fn backlog_insert_uses_the_active_block_and_the_cell_can_reassign_it() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    let block = add_time_block_in_desktop(&mut app, &ctx, "Build window");
    click_label(&mut app, &ctx, "Open backlog");
    frame(&mut app, &ctx, vec![key(Key::Insert, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![Event::Text("Build parts".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.session.plan().backlog.items()[0].block, Some(block));
    click_label_at(&mut app, &ctx, &format!("Build window · #{block}"), 1);
    click_label(&mut app, &ctx, "Unplanned");
    assert_eq!(app.session.plan().backlog.items()[0].block, None);
    frame(&mut app, &ctx, vec![key(Key::Insert, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![Event::Text("Discard this".into())]);
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert_eq!(app.session.plan().backlog.items().len(), 1);
}

#[test]
fn schedule_views_open_the_block_backlog_and_apply_bulk_moves() {
    use crate::backlog_view::Filter;
    use jacaplan_core::{
        Command, ConstraintKind, DateConstraint, WorkDuration,
        backlog::{Details, Edit, ItemId, Status},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let first = add_time_block_in_desktop(&mut app, &ctx, "Controls window");
    click_label(&mut app, &ctx, "Open backlog");
    assert!(app.view == crate::ScheduleView::Backlog);
    assert_eq!(app.backlog_view.filter, Filter::Block(first));

    click_label(&mut app, &ctx, "Network");
    let second = add_time_block_in_desktop(&mut app, &ctx, "Review window");
    let start = chrono::NaiveDate::from_ymd_opt(2026, 2, 20)
        .unwrap()
        .and_hms_opt(8, 0, 0)
        .unwrap();
    assert!(app.command(Command::SetTaskRules {
        id: second,
        constraint: Some(DateConstraint {
            kind: ConstraintKind::StartNoEarlier,
            at: start
        }),
        deadline: None,
    }));
    click_label(&mut app, &ctx, "Open backlog");
    assert!(app.view == crate::ScheduleView::Backlog);
    assert_eq!(app.backlog_view.filter, Filter::Block(second));
    assert_ne!(first, second);

    click_label(&mut app, &ctx, &format!("Review window · #{second}"));
    click_label(&mut app, &ctx, "Unplanned");
    right_click_label(&mut app, &ctx, "New backlog item");
    click_label(&mut app, &ctx, "Add item with details…");
    frame(&mut app, &ctx, vec![Event::Text("Tune controls".into())]);
    click_label(&mut app, &ctx, "Save item");
    assert_eq!(
        app.session
            .plan()
            .backlog
            .item(ItemId(1))
            .unwrap()
            .details
            .title,
        "Tune controls"
    );
    assert!(app.command(Command::Backlog(Edit::Add {
        details: Details {
            title: "Review tests".into(),
            ..Default::default()
        },
        block: None
    })));
    click_label(&mut app, &ctx, "Select visible");
    click_label(&mut app, &ctx, "Assign selected…");
    click_label(&mut app, &ctx, "Choose a destination");
    click_label(&mut app, &ctx, &format!("Controls window · #{first}"));
    click_label(&mut app, &ctx, "Assign");
    assert_eq!(app.backlog_view.filter, Filter::Unplanned);
    assert!(
        app.session
            .plan()
            .backlog
            .items()
            .iter()
            .all(|item| item.block == Some(first))
    );
    click_label(&mut app, &ctx, "Undo");
    assert!(
        app.session
            .plan()
            .backlog
            .items()
            .iter()
            .all(|item| item.block.is_none())
    );
    click_label(&mut app, &ctx, "Redo");

    assert!(app.command(Command::Backlog(Edit::Update {
        id: ItemId(1),
        details: Details {
            title: "Tune controls".into(),
            status: Status::InProgress,
            remaining: Some("5h".parse().unwrap()),
            completed: "3h".parse().unwrap(),
            ..Default::default()
        }
    })));
    assert!(app.command(Command::Backlog(Edit::Update {
        id: ItemId(2),
        details: Details {
            title: "Review tests".into(),
            status: Status::Done,
            ..Default::default()
        }
    })));
    click_label(&mut app, &ctx, "Unplanned");
    click_label(&mut app, &ctx, &format!("Controls window · #{first}"));
    click_label(&mut app, &ctx, "Select visible");
    click_label(&mut app, &ctx, "Carry over selected…");
    click_label(&mut app, &ctx, "Choose a destination");
    click_label(&mut app, &ctx, &format!("Review window · #{second}"));
    click_label(&mut app, &ctx, "Carry over");
    assert_eq!(app.backlog_view.filter, Filter::Block(first));
    let plan = app.session.plan();
    assert_eq!(plan.backlog.item(ItemId(2)).unwrap().block, Some(first));
    let carried = plan.backlog.item(ItemId(1)).unwrap();
    assert_eq!(carried.block, Some(second));
    assert_eq!(carried.details.remaining, Some("5h".parse().unwrap()));
    assert_eq!(carried.details.completed, WorkDuration::ZERO);
    assert_eq!(carried.history[0].completed, "3h".parse().unwrap());

    click_label(&mut app, &ctx, "Show in Gantt");
    let existing = jacaplan_core::TaskId(2);
    app.select(existing, true);
    let schedule = app.session.schedule().clone();
    right_click_task(&mut app, &ctx, existing);
    click_label(&mut app, &ctx, "Use as time block");
    assert!(app.session.plan().backlog.blocks().contains(&existing));
    assert_eq!(app.session.schedule(), &schedule);
    click_label(&mut app, &ctx, "Open backlog");
    assert_eq!(app.backlog_view.filter, Filter::Block(existing));
}

#[test]
fn backlog_time_block_label_aligns_with_the_filter_without_an_add_button() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    click_label(&mut app, &ctx, "Backlog");
    let output = frame(&mut app, &ctx, vec![]);
    let center = |label: &str| {
        output
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(text) if text.galley.job.text == label => {
                    Some(text.pos.y + text.galley.size().y / 2.0)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label} is visible"))
    };
    let label = center("Time block");
    assert!((label - center("All")).abs() < 1.0);
    assert!(
        !output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.job.text == "+ Backlog item"))
    );
}
