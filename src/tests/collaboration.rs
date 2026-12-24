use super::*;

#[test]
fn shared_document_uses_the_task_grid_and_keeps_forbidden_areas_read_only() {
    use crate::{
        Column, EditorConnection, EditorSnapshot, PresenceActivity, PresenceMode, PresenceTarget,
        PresenceTaskColumn, ProjectAccess,
    };
    use jacaplan_core::Command;
    use jacaplan_core::{
        server_api::{AreaAccess, CollaboratorPresence},
        shared_workspace::visible_plan,
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let access = ProjectAccess {
        tasks: AreaAccess {
            read: true,
            edit: false,
        },
        ..ProjectAccess::default()
    };
    let mut plan = app.session.plan().clone();
    plan.name = "Shared schedule".into();
    let snapshot = EditorSnapshot {
        access,
        revision: 3,
        plan: visible_plan(&plan, access),
    };
    let task = snapshot.plan.tasks[0].id;
    let name = snapshot.plan.tasks[0].name.clone();
    app.open_workspace(
        &ctx,
        EditorConnection {
            server: crate::server_client::Server::offline_test(),
            project: "1".into(),
        },
        snapshot,
    );
    let workspace = app.workspace.as_mut().expect("main shared editor");
    workspace.defer_test_heartbeat();
    workspace.participants = vec![CollaboratorPresence {
        session: "test-collaborator".into(),
        display_name: "Collaborator".into(),
        activity: PresenceActivity {
            mode: PresenceMode::Editing,
            target: Some(PresenceTarget::Task {
                task,
                column: Some(PresenceTaskColumn::Name),
            }),
        },
    }];

    let output = frame(&mut app, &ctx, vec![]);
    assert!(output.shapes.iter().any(|item| {
        match &item.shape {
            Shape::Text(shape) => shape
                .galley
                .job
                .text
                .contains(&format!("Collaborator is editing · {name}")),
            _ => false,
        }
    }));
    assert_eq!(app.session.plan().name, "Shared schedule");
    assert!(app.view == ScheduleView::Gantt);
    click_label(&mut app, &ctx, "Resources");
    assert!(app.view == ScheduleView::Gantt);
    app.start_edit(task, Column::Name);
    assert!(app.edit.is_none());
    frame(&mut app, &ctx, vec![key(Key::Insert, Modifiers::NONE)]);
    assert!(app.new_task_row.is_none());
    assert!(!app.command(Command::Remove(task)));
    assert!(app.session.plan().index(task).is_some());
}

#[test]
fn collaborator_task_highlights_follow_the_schedule_views() {
    use crate::{
        EditorConnection, EditorSnapshot, PresenceActivity, PresenceMode, PresenceTarget,
        ProjectAccess,
    };
    use jacaplan_core::server_api::CollaboratorPresence;

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let task = jacaplan_core::TaskId(2);
    let snapshot = EditorSnapshot {
        access: ProjectAccess::OWNER,
        revision: 1,
        plan: app.session.plan().clone(),
    };
    app.open_workspace(
        &ctx,
        EditorConnection {
            server: crate::server_client::Server::offline_test(),
            project: "1".into(),
        },
        snapshot,
    );
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    let peer = CollaboratorPresence {
        session: "peer".into(),
        display_name: "Collaborator".into(),
        activity: PresenceActivity {
            mode: PresenceMode::Editing,
            target: Some(PresenceTarget::Task { task, column: None }),
        },
    };
    let marked = |output: egui::FullOutput| {
        output.shapes.iter().any(|shape| {
            matches!(&shape.shape, Shape::Circle(marker)
            if marker.radius == 2.7 && marker.fill == crate::theme::Palette::current(&ctx).accent)
        })
    };
    for (view, label) in [
        (ScheduleView::Calendar, "Calendar"),
        (ScheduleView::Network, "Network"),
        (ScheduleView::TeamPlanner, "Team Planner"),
        (ScheduleView::TaskUsage, "Task Usage"),
    ] {
        app.view = view;
        app.workspace.as_mut().unwrap().participants.clear();
        assert!(!marked(frame(&mut app, &ctx, vec![])));
        app.workspace
            .as_mut()
            .unwrap()
            .participants
            .push(peer.clone());
        assert!(
            marked(frame(&mut app, &ctx, vec![])),
            "missing collaborator marker in {label}"
        );
    }
}

#[test]
fn collaborator_status_identifies_off_screen_timeline_and_report_selections() {
    use crate::{
        EditorConnection, EditorSnapshot, PresenceActivity, PresenceMode, PresenceTarget,
        ProjectAccess,
    };
    use jacaplan_core::{
        Command, TaskId, TimelineBar, TimelineEntry,
        report::{
            ReportAccent, ReportBlock, ReportBounds, ReportContent, ReportPage, ReportTemplate,
        },
        server_api::CollaboratorPresence,
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let task = TaskId(2);
    let mut timeline = TimelineBar::new("Delivery timeline");
    timeline.entries.insert(task, TimelineEntry::default());
    assert!(app.command(Command::SetTimeline(vec![timeline])));
    let mut report = ReportTemplate::Blank.create("Review report".into());
    report.pages.push(ReportPage {
        blocks: vec![ReportBlock {
            title: "Capacity review".into(),
            bounds: ReportBounds::new(0, 0, 18, 7),
            accent: ReportAccent::Teal,
            content: ReportContent::Text {
                body: String::new(),
            },
            appearance: Default::default(),
        }],
    });
    assert!(app.command(Command::SaveReport {
        index: None,
        report
    }));
    let plan = app.session.plan().clone();
    let task_name = plan.tasks[plan.index(task).unwrap()].name.clone();
    app.saved = plan.clone();
    app.open_workspace(
        &ctx,
        EditorConnection {
            server: crate::server_client::Server::offline_test(),
            project: "1".into(),
        },
        EditorSnapshot {
            access: ProjectAccess::OWNER,
            revision: 1,
            plan,
        },
    );
    let workspace = app.workspace.as_mut().unwrap();
    workspace.defer_test_heartbeat();
    workspace.participants = [
        (
            "Riley",
            PresenceMode::Viewing,
            PresenceTarget::Timeline {
                index: 0,
                task: Some(task),
            },
        ),
        (
            "Morgan",
            PresenceMode::Editing,
            PresenceTarget::Report {
                index: 0,
                page: Some(1),
                item: Some(0),
            },
        ),
    ]
    .into_iter()
    .map(|(name, mode, target)| CollaboratorPresence {
        session: name.into(),
        display_name: name.into(),
        activity: PresenceActivity {
            mode,
            target: Some(target),
        },
    })
    .collect();

    assert!(app.view == ScheduleView::Gantt);
    let output = frame(&mut app, &ctx, vec![]);
    for expected in [
        format!("Riley is viewing · Delivery timeline · {task_name}"),
        "Morgan is editing · Review report · Page 2 · Capacity review".into(),
    ] {
        assert!(
            output.shapes.iter().any(|item| {
                matches!(&item.shape, Shape::Text(shape) if shape.galley.job.text == expected)
            }),
            "Missing collaborator location {expected}"
        );
    }
}

#[test]
fn team_presence_identifies_the_selected_booking_when_a_task_has_two_resources() {
    use crate::{EditorConnection, EditorSnapshot, PresenceMode, PresenceTarget, ProjectAccess};
    use jacaplan_core::{
        AssignmentAmount, Command, FULL_UNITS, Resource, ResourceId, ResourceKind, TaskId,
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    for name in ["Adrian", "Braxton"] {
        assert!(app.command(Command::SaveResource(Resource::new(
            ResourceId(0),
            name,
            ResourceKind::Work,
        ))));
    }
    let task = TaskId(2);
    let mut settings = app.session.plan().assignment_settings(task);
    for resource in [ResourceId(1), ResourceId(2)] {
        settings
            .assignments
            .insert(resource, AssignmentAmount::WorkUnits(FULL_UNITS));
    }
    assert!(app.command(Command::SetTaskResources { id: task, settings }));
    app.saved = app.session.plan().clone();
    let mut access = ProjectAccess::OWNER;
    access.tasks.edit = false;
    access.resources.edit = false;
    app.open_workspace(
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
    );
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    app.view = ScheduleView::TeamPlanner;
    frame(&mut app, &ctx, vec![]);
    let name = app.session.plan().tasks[app.session.plan().index(task).unwrap()]
        .name
        .clone();
    for (row, resource) in [ResourceId(1), ResourceId(2)].into_iter().enumerate() {
        let output = frame(&mut app, &ctx, vec![]);
        let point = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                Shape::Text(text) if text.galley.job.text == name => {
                    Some(text.pos + egui::vec2(2.0, 7.0))
                }
                _ => None,
            })
            .nth(row)
            .unwrap();
        let button = |pressed| Event::PointerButton {
            pos: point,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(
            &mut app,
            &ctx,
            vec![Event::PointerMoved(point), button(true)],
        );
        frame(&mut app, &ctx, vec![button(false)]);
        assert!(
            app.task_information.is_none(),
            "Clicking a different booking must only move the highlight"
        );
        let activity = app.workspace_activity(&ctx);
        assert_eq!(activity.mode, PresenceMode::Viewing);
        assert_eq!(
            activity.target,
            Some(PresenceTarget::Booking {
                task,
                resource: Some(resource)
            })
        );
        if row == 1 {
            frame(&mut app, &ctx, vec![button(true)]);
            frame(&mut app, &ctx, vec![button(false)]);
            assert!(
                app.task_information.is_some(),
                "Double-clicking one booking must open Task Information"
            );
        }
    }
}

#[test]
fn shared_cell_draft_survives_a_live_update_and_resolves_a_same_cell_conflict() {
    use crate::{Column, EditorSnapshot, ProjectAccess};
    use jacaplan_core::TaskId;
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let access = ProjectAccess::OWNER;
    let task = TaskId(2);
    let other = TaskId(3);
    let snapshot = EditorSnapshot {
        access,
        revision: 1,
        plan: app.session.plan().clone(),
    };
    let mut remote = snapshot.clone();
    remote.revision = 2;
    let other_row = remote.plan.index(other).unwrap();
    remote.plan.tasks[other_row].name = "Collaborator's other task".into();

    let (connection, server) = workspace_refresh_fixture(&remote);
    app.open_workspace(&ctx, connection, snapshot);
    app.start_edit(task, Column::Name);
    app.edit.as_mut().unwrap().text = "My draft task name".into();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.cell_text(other, Column::Name) != "Collaborator's other task" {
        assert!(
            Instant::now() < deadline,
            "The live update never reached the editor"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    server.join().unwrap();
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    assert_eq!(app.edit.as_ref().unwrap().text, "My draft task name");
    assert!(
        !app.edit
            .as_ref()
            .unwrap()
            .conflicts_with(Some(&app.cell_text(task, Column::Name)))
    );

    let edited_row = remote.plan.index(task).unwrap();
    remote.plan.tasks[edited_row].name = "Shared task name".into();
    remote.revision += 1;
    app.apply_workspace_snapshot(
        crate::workspace::AppliedSnapshot {
            snapshot: remote,
            submitted: None,
        },
        access,
    );
    assert!(!app.finish_edit());
    assert_eq!(app.cell_text(task, Column::Name), "Shared task name");
    assert_eq!(app.edit.as_ref().unwrap().text, "My draft task name");

    let ctx = Context::default();
    configure(&ctx);
    click_label(&mut app, &ctx, "Use my value");
    assert_eq!(app.cell_text(task, Column::Name), "My draft task name");
    assert_eq!(
        app.cell_text(other, Column::Name),
        "Collaborator's other task"
    );
    assert!(app.edit.is_none());
}

#[test]
fn resource_details_saves_a_draft_alongside_a_live_shared_group_change() {
    use crate::{EditorSnapshot, PresenceMode, PresenceTarget, ProjectAccess};
    use jacaplan_core::{
        Command, Resource, ResourceId, ResourceKind, server_api::PresenceResourceField,
    };
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let id = ResourceId(1);
    assert!(app.command(Command::SaveResource(Resource::new(
        ResourceId(0),
        "Original depot",
        ResourceKind::Work,
    ))));
    app.saved = app.session.plan().clone();
    let snapshot = EditorSnapshot {
        access: ProjectAccess::OWNER,
        revision: 1,
        plan: app.saved.clone(),
    };
    let mut remote = snapshot.clone();
    remote.revision += 1;
    remote.plan.resources.pool.get_mut(&id).unwrap().group = "Shared operations".into();
    let (connection, server) = workspace_refresh_fixture(&remote);
    app.open_workspace(&ctx, connection, snapshot);
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    click_label(&mut app, &ctx, "Resources");
    right_click_label(&mut app, &ctx, "Original depot");
    click_label(&mut app, &ctx, "Edit details");
    click_label_at(&mut app, &ctx, "Original depot", 1);
    frame(&mut app, &ctx, vec![key(Key::A, Modifiers::COMMAND)]);
    frame(&mut app, &ctx, vec![Event::Text("Draft depot".into())]);
    let activity = app.workspace_activity(&ctx);
    assert_eq!(activity.mode, PresenceMode::Editing);
    assert_eq!(
        activity.target,
        Some(PresenceTarget::Resource {
            resource: id,
            field: Some(PresenceResourceField::Name),
        })
    );
    frame(&mut app, &ctx, vec![key(Key::Tab, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![key(Key::Tab, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(
        app.workspace_activity(&ctx).target,
        Some(PresenceTarget::Resource {
            resource: id,
            field: Some(PresenceResourceField::Group),
        })
    );
    assert_eq!(
        modal_presence_markers(
            &mut app,
            &ctx,
            "resources-dialog",
            [
                PresenceTarget::Resource {
                    resource: id,
                    field: Some(PresenceResourceField::Group)
                },
                PresenceTarget::Resource {
                    resource: ResourceId(9),
                    field: Some(PresenceResourceField::Group)
                },
            ]
        ),
        1
    );

    app.workspace.as_mut().unwrap().resume_test_heartbeat();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.session.plan().resources.pool[&id].group != "Shared operations" {
        assert!(
            Instant::now() < deadline,
            "The group update never reached the open dialog"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    server.join().unwrap();
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    let output = frame(&mut app, &ctx, vec![]);
    assert!(output.shapes.iter().filter(|shape| {
        matches!(&shape.shape, Shape::Text(text) if text.galley.job.text == "Shared operations")
    }).count() >= 2, "The resource row and the open dialog both show the new group");
    click_label(&mut app, &ctx, "Save changes");
    let resource = &app.session.plan().resources.pool[&id];
    assert_eq!(resource.name, "Draft depot");
    assert_eq!(resource.group, "Shared operations");
}

#[test]
fn open_assignment_editor_preserves_a_teammates_live_assignment() {
    use crate::{EditorSnapshot, PresenceMode, PresenceTarget, PresenceTaskColumn, ProjectAccess};
    use jacaplan_core::{
        AssignmentAmount, Command, Resource, ResourceId, ResourceKind, Session, TaskId,
        server_api::PresenceAssignmentField,
    };
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    for name in ["Local field crew", "Shared field crew"] {
        assert!(app.command(Command::SaveResource(Resource::new(
            ResourceId(0),
            name,
            ResourceKind::Work
        ))));
    }
    app.saved = app.session.plan().clone();
    let task = TaskId(2);
    let snapshot = EditorSnapshot {
        access: ProjectAccess::OWNER,
        revision: 1,
        plan: app.saved.clone(),
    };
    let mut remote = Session::new(snapshot.plan.clone()).unwrap();
    let mut settings = remote.plan().assignment_settings(task);
    settings
        .assignments
        .insert(ResourceId(2), AssignmentAmount::WorkUnits(5000));
    remote
        .execute(Command::SetTaskResources { id: task, settings })
        .unwrap();
    let remote = EditorSnapshot {
        plan: remote.plan().clone(),
        revision: 2,
        ..snapshot.clone()
    };
    let heartbeat = jacaplan_core::server_api::PresenceResponse {
        access: remote.access,
        revision: remote.revision,
        participants: Vec::new(),
    };
    let (connection, server) = workspace_http_fixture([
        (
            "GET",
            "/v1/projects/1/pool-resources",
            "200 OK",
            b"[]".to_vec(),
        ),
        (
            "PUT",
            "/v1/projects/1/presence/controls",
            "200 OK",
            json_body(&heartbeat),
        ),
        ("GET", "/v1/projects/1/editor", "200 OK", json_body(&remote)),
    ]);
    app.open_workspace(&ctx, connection, snapshot);
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    app.select(task, false);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::ALT)]);
    click_label(&mut app, &ctx, "Assignments");
    click_label(&mut app, &ctx, "Assign resources");
    click_label(&mut app, &ctx, "+ Assign resource");
    click_label(&mut app, &ctx, "Local field crew");
    let activity = app.workspace_activity(&ctx);
    assert_eq!(activity.mode, PresenceMode::Editing);
    assert_eq!(
        activity.target,
        Some(PresenceTarget::Task {
            task,
            column: Some(PresenceTaskColumn::Resources),
        })
    );
    click_label(&mut app, &ctx, "100.00%");
    assert_eq!(
        app.workspace_activity(&ctx).target,
        Some(PresenceTarget::Assignment {
            task,
            resource: ResourceId(1),
            field: PresenceAssignmentField::Amount,
        })
    );
    assert_eq!(
        modal_presence_markers(
            &mut app,
            &ctx,
            "resources-dialog",
            [
                PresenceTarget::Assignment {
                    task,
                    resource: ResourceId(1),
                    field: PresenceAssignmentField::Amount
                },
                PresenceTarget::Assignment {
                    task,
                    resource: ResourceId(2),
                    field: PresenceAssignmentField::Amount
                },
            ]
        ),
        1
    );

    app.workspace.as_mut().unwrap().resume_test_heartbeat();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !app
        .session
        .plan()
        .assignment_settings(task)
        .assignments
        .contains_key(&ResourceId(2))
    {
        assert!(
            Instant::now() < deadline,
            "The assignment update never reached the open dialog"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    server.join().unwrap();
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    assert!(app.resource_view.dialog.is_some());
    click_label(&mut app, &ctx, "Save changes");
    let assignments = app.session.plan().assignment_settings(task).assignments;
    assert!(assignments.contains_key(&ResourceId(1)));
    assert_eq!(
        assignments.get(&ResourceId(2)),
        Some(&AssignmentAmount::WorkUnits(5000))
    );
}

#[test]
fn report_text_draft_follows_its_report_through_a_live_update() {
    use crate::{EditorSnapshot, PresenceMode, PresenceTarget, ProjectAccess};
    use jacaplan_core::{
        Command,
        report::{ReportAccent, ReportBlock, ReportBounds, ReportContent, ReportTemplate},
    };
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    assert!(app.command(Command::SaveReport {
        index: None,
        report: ReportTemplate::Blank.create("Earlier report".into()),
    }));
    let mut report = ReportTemplate::Blank.create("Status review".into());
    report.pages[0].blocks.push(ReportBlock {
        title: "Review notes".into(),
        bounds: ReportBounds::new(0, 0, 18, 7),
        accent: ReportAccent::Teal,
        content: ReportContent::Text {
            body: "Original report text".into(),
        },
        appearance: Default::default(),
    });
    assert!(app.command(Command::SaveReport {
        index: None,
        report
    }));
    app.saved = app.session.plan().clone();
    let snapshot = EditorSnapshot {
        access: ProjectAccess::OWNER,
        revision: 1,
        plan: app.saved.clone(),
    };
    let mut remote = snapshot.clone();
    remote.revision += 1;
    remote.plan.reports.remove(0);
    let moved = ReportBounds::new(1, 2, 18, 7);
    remote.plan.reports[0].pages[0].blocks[0].bounds = moved;
    let (connection, server) = workspace_refresh_fixture(&remote);
    app.open_workspace(&ctx, connection, snapshot);
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    click_label(&mut app, &ctx, "Reports");
    click_label(&mut app, &ctx, "Earlier report");
    click_label(&mut app, &ctx, "Status review");
    click_label_at(&mut app, &ctx, "Review notes", 1);
    click_label(&mut app, &ctx, "Edit title and text…");
    click_label_at(&mut app, &ctx, "Original report text", 1);
    frame(&mut app, &ctx, vec![key(Key::A, Modifiers::COMMAND)]);
    frame(
        &mut app,
        &ctx,
        vec![Event::Text("Local report draft".into())],
    );

    app.workspace.as_mut().unwrap().resume_test_heartbeat();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.session.plan().reports.len() != 1 {
        assert!(
            Instant::now() < deadline,
            "The report update never reached the open editor"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    server.join().unwrap();
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    let activity = app.workspace_activity(&ctx);
    assert_eq!(activity.mode, PresenceMode::Editing);
    assert_eq!(
        activity.target,
        Some(PresenceTarget::Report {
            index: 0,
            page: Some(0),
            item: Some(0)
        })
    );
    click_label(&mut app, &ctx, "Apply");
    let block = &app.session.plan().reports[0].pages[0].blocks[0];
    assert_eq!(block.bounds, moved);
    assert!(matches!(&block.content, ReportContent::Text { body } if body == "Local report draft"));
}

#[test]
fn task_information_saves_a_draft_alongside_a_live_shared_duration() {
    use crate::{EditorSnapshot, PresenceMode, PresenceTarget, PresenceTaskColumn, ProjectAccess};
    use jacaplan_core::{Command, Session, TaskId, WorkDuration};
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let task = TaskId(2);
    let snapshot = EditorSnapshot {
        access: ProjectAccess::OWNER,
        revision: 1,
        plan: app.saved.clone(),
    };
    let mut remote = Session::new(snapshot.plan.clone()).unwrap();
    let item = &snapshot.plan.tasks[snapshot.plan.index(task).unwrap()];
    let duration = WorkDuration::from_minutes(item.duration.minutes() + 30);
    remote
        .execute(Command::EditFields {
            id: task,
            name: item.name.clone(),
            duration: Some(duration),
            predecessors: item.predecessors.clone(),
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
    app.open_task_information(task, &ctx);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![key(Key::A, Modifiers::COMMAND)]);
    frame(
        &mut app,
        &ctx,
        vec![Event::Text("Bench setup draft".into())],
    );
    let activity = app.workspace_activity(&ctx);
    assert_eq!(activity.mode, PresenceMode::Editing);
    assert_eq!(
        activity.target,
        Some(PresenceTarget::Task {
            task,
            column: Some(PresenceTaskColumn::Name)
        })
    );
    frame(&mut app, &ctx, vec![key(Key::Tab, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(
        app.workspace_activity(&ctx).target,
        Some(PresenceTarget::Task {
            task,
            column: Some(PresenceTaskColumn::Duration),
        })
    );
    assert_eq!(
        modal_presence_markers(
            &mut app,
            &ctx,
            "task-information",
            [
                PresenceTarget::Task {
                    task,
                    column: Some(PresenceTaskColumn::Duration)
                },
                PresenceTarget::Task {
                    task: TaskId(3),
                    column: Some(PresenceTaskColumn::Duration)
                },
            ]
        ),
        1
    );

    app.workspace.as_mut().unwrap().resume_test_heartbeat();
    let deadline = Instant::now() + Duration::from_secs(5);
    let index = app.session.plan().index(task).unwrap();
    while app.session.plan().tasks[index].duration != duration {
        assert!(
            Instant::now() < deadline,
            "The duration update never reached the open task dialog"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    server.join().unwrap();
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    assert!(app.task_information.is_some());
    click_label(&mut app, &ctx, "Save changes");
    assert_eq!(app.session.plan().tasks[index].name, "Bench setup draft");
    assert_eq!(app.session.plan().tasks[index].duration, duration);
}

#[test]
fn a_local_timeline_reorder_does_not_publish_an_unshared_position() {
    use crate::PresenceTarget;
    use jacaplan_core::{Command, TimelineBar};

    let ctx = Context::default();
    let mut app = App::new();
    let mut bars = vec![TimelineBar::new("Delivery"), TimelineBar::new("Review")];
    assert!(app.command(Command::SetTimeline(bars.clone())));
    app.saved = app.session.plan().clone();
    app.view = ScheduleView::Timeline;
    assert_eq!(
        app.workspace_activity(&ctx).target,
        Some(PresenceTarget::Timeline {
            index: 0,
            task: None
        })
    );
    bars.reverse();
    assert!(app.command(Command::SetTimeline(bars)));
    assert_eq!(app.workspace_activity(&ctx).target, None);
    app.saved = app.session.plan().clone();
    assert_eq!(
        app.workspace_activity(&ctx).target,
        Some(PresenceTarget::Timeline {
            index: 0,
            task: None
        })
    );
}

#[test]
fn timeline_task_picker_merges_with_a_live_update_while_open() {
    use crate::{EditorSnapshot, PresenceMode, PresenceTarget, ProjectAccess};
    use jacaplan_core::{Command, TaskId, TimelineBar, TimelineEntry};
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let mut bar = TimelineBar::new("Shared delivery");
    bar.entries.insert(TaskId(2), TimelineEntry::default());
    assert!(app.command(Command::SetTimeline(vec![TimelineBar::new("Earlier"), bar])));
    app.saved = app.session.plan().clone();
    let snapshot = EditorSnapshot {
        access: ProjectAccess::OWNER,
        revision: 1,
        plan: app.saved.clone(),
    };
    let mut remote = snapshot.clone();
    remote.revision += 1;
    remote.plan.timeline.remove(0);
    let remote_task = TaskId(3);
    let remote_entry = TimelineEntry {
        callout: true,
        ..TimelineEntry::default()
    };
    remote.plan.timeline[0]
        .entries
        .insert(remote_task, remote_entry);
    let (connection, server) = workspace_refresh_fixture(&remote);
    app.open_workspace(&ctx, connection, snapshot);
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    click_label(&mut app, &ctx, "Timeline");
    click_label_at(&mut app, &ctx, "Choose tasks…", 1);
    assert!(app.timeline_view.has_dialog());
    click_label(&mut app, &ctx, "#2  Task A · Bench setup");

    app.workspace.as_mut().unwrap().resume_test_heartbeat();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.session.plan().timeline.len() != 1 {
        assert!(
            Instant::now() < deadline,
            "The timeline update never reached the open dialog"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    server.join().unwrap();
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    let activity = app.workspace_activity(&ctx);
    assert_eq!(activity.mode, PresenceMode::Editing);
    assert_eq!(
        activity.target,
        Some(PresenceTarget::Timeline {
            index: 0,
            task: None
        })
    );
    assert!(app.timeline_view.has_dialog());
    click_label(&mut app, &ctx, "Apply tasks");
    let bar = &app.session.plan().timeline[0];
    assert!(!bar.entries.contains_key(&TaskId(2)));
    assert_eq!(bar.entries.get(&remote_task), Some(&remote_entry));
}

#[test]
fn shared_resource_draft_uses_live_updates_and_requires_conflict_resolution() {
    use crate::{EditorSnapshot, ProjectAccess};
    use jacaplan_core::{Command, Resource, ResourceId, ResourceKind};
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    for name in ["Draft crew", "Other crew"] {
        assert!(app.command(Command::SaveResource(Resource::new(
            ResourceId(0),
            name,
            ResourceKind::Work
        ))));
    }
    app.saved = app.session.plan().clone();
    let access = ProjectAccess::OWNER;
    let draft_resource = ResourceId(1);
    let other = ResourceId(2);
    let snapshot = EditorSnapshot {
        access,
        revision: 1,
        plan: app.saved.clone(),
    };
    let mut remote = snapshot.clone();
    remote.revision = 2;
    remote.plan.resources.pool.get_mut(&other).unwrap().name = "Collaborator's other crew".into();
    let (connection, server) = workspace_refresh_fixture(&remote);
    app.open_workspace(&ctx, connection, snapshot);
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    app.view = ScheduleView::Resources;
    frame(&mut app, &ctx, vec![]);
    click_label(&mut app, &ctx, "Draft crew");
    frame(&mut app, &ctx, vec![key(Key::F2, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![Event::Text("My crew name".into())]);
    assert!(app.resource_view.table.dirty());

    app.workspace.as_mut().unwrap().resume_test_heartbeat();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.session.plan().resources.pool[&other].name != "Collaborator's other crew" {
        assert!(
            Instant::now() < deadline,
            "The live update never reached the resource sheet"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    server.join().unwrap();
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    assert!(app.resource_view.table.dirty());

    remote
        .plan
        .resources
        .pool
        .get_mut(&draft_resource)
        .unwrap()
        .name = "Shared crew name".into();
    remote.revision += 1;
    app.apply_workspace_snapshot(
        crate::workspace::AppliedSnapshot {
            snapshot: remote,
            submitted: None,
        },
        access,
    );
    // The collaboration toolbar runs before the table renders the new snapshot.
    assert!(!app.finish_table_edit());
    frame(&mut app, &ctx, vec![]);
    assert!(!app.finish_table_edit());
    assert_eq!(
        app.session.plan().resources.pool[&draft_resource].name,
        "Shared crew name"
    );
    assert!(app.resource_view.table.dirty());

    let ctx = Context::default();
    configure(&ctx);
    click_label(&mut app, &ctx, "Use my value");
    assert_eq!(
        app.session.plan().resources.pool[&draft_resource].name,
        "My crew name"
    );
    assert_eq!(
        app.session.plan().resources.pool[&other].name,
        "Collaborator's other crew"
    );
    assert!(!app.resource_view.table.active());
}

#[test]
fn shared_resource_sheet_keeps_a_new_resource_draft_visible_after_peer_additions() {
    use crate::{EditorSnapshot, PresenceActivity, PresenceMode, ProjectAccess};
    use jacaplan_core::{Command, Resource, ResourceId, ResourceKind, Session};
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    assert!(app.command(Command::SaveResource(Resource::new(
        ResourceId(0),
        "Existing crew",
        ResourceKind::Work
    ))));
    app.saved = app.session.plan().clone();
    let snapshot = EditorSnapshot {
        access: ProjectAccess::OWNER,
        revision: 1,
        plan: app.saved.clone(),
    };
    let mut remote = Session::new(snapshot.plan.clone()).unwrap();
    for row in 1..=36 {
        remote
            .execute(Command::SaveResource(Resource::new(
                ResourceId(0),
                format!("Peer crew {row}"),
                ResourceKind::Work,
            )))
            .unwrap();
    }
    let remote = EditorSnapshot {
        plan: remote.plan().clone(),
        revision: 2,
        ..snapshot.clone()
    };
    let (connection, server) = workspace_refresh_fixture(&remote);
    app.open_workspace(&ctx, connection, snapshot);
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    app.view = ScheduleView::Resources;
    app.resource_view.selected = Some(ResourceId(1));
    frame(&mut app, &ctx, vec![key(Key::Insert, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![Event::Text("Draft specialist".into())]);
    assert_eq!(
        app.workspace_activity(&ctx),
        PresenceActivity {
            mode: PresenceMode::Editing,
            target: None
        }
    );

    app.workspace.as_mut().unwrap().resume_test_heartbeat();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.session.plan() != &remote.plan {
        assert!(
            Instant::now() < deadline,
            "The shared resources never arrived while the draft was open"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    server.join().unwrap();
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    let output = frame(&mut app, &ctx, vec![]);
    assert!(output.shapes.iter().any(|item| matches!(&item.shape, Shape::Text(text)
        if text.galley.job.text == "Draft specialist" && item.clip_rect.y_range().contains(text.pos.y)
    )), "The new resource input is visible below the shared additions");
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(!app.resource_view.table.creating_resource());
    let resources = &app.session.plan().resources.pool;
    assert_eq!(resources.len(), remote.plan.resources.pool.len() + 1);
    assert_eq!(
        resources.values().next_back().unwrap().name,
        "Draft specialist"
    );
}

#[test]
fn shared_resource_viewers_can_highlight_cells_without_opening_edit_controls() {
    use crate::{EditorSnapshot, PresenceMode, PresenceTarget, ProjectAccess};
    use jacaplan_core::{
        Command, Resource, ResourceId, ResourceKind,
        server_api::{PresenceResourceField, PresenceResponse},
        shared_workspace::visible_plan,
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let mut resource = Resource::new(ResourceId(0), "Field crew", ResourceKind::Work);
    resource.group = "Operations".into();
    assert!(app.command(Command::SaveResource(resource)));
    app.saved = app.session.plan().clone();
    let mut access = ProjectAccess::OWNER;
    access.resources.edit = false;
    let shared = visible_plan(&app.saved, access);
    let heartbeat = PresenceResponse {
        access,
        revision: 1,
        participants: Vec::new(),
    };
    let (connection, server) = workspace_http_fixture([
        (
            "PUT",
            "/v1/projects/1/presence/controls",
            "404 Not Found",
            Vec::new(),
        ),
        (
            "PUT",
            "/v1/projects/1/presence/detail",
            "200 OK",
            json_body(&heartbeat),
        ),
    ]);
    app.open_workspace(
        &ctx,
        connection,
        EditorSnapshot {
            access,
            revision: 1,
            plan: shared.clone(),
        },
    );
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    app.view = ScheduleView::Resources;
    frame(&mut app, &ctx, vec![]);

    click_label_at(&mut app, &ctx, "Work", 0);
    assert!(!egui::Popup::is_any_open(&ctx));
    assert_eq!(
        app.workspace_activity(&ctx).target,
        Some(PresenceTarget::Resource {
            resource: ResourceId(1),
            field: Some(PresenceResourceField::Kind),
        })
    );
    app.workspace.as_mut().unwrap().resume_test_heartbeat();
    frame(&mut app, &ctx, vec![]);
    let requests = server.join().unwrap();
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    assert!(String::from_utf8_lossy(&requests[0]).contains(r#""field":"kind""#));
    assert!(String::from_utf8_lossy(&requests[1]).contains(r#""field":null"#));
    click_label(&mut app, &ctx, "Field crew");
    frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
    let activity = app.workspace_activity(&ctx);
    assert_eq!(activity.mode, PresenceMode::Viewing);
    assert_eq!(
        activity.target,
        Some(PresenceTarget::Resource {
            resource: ResourceId(1),
            field: Some(PresenceResourceField::Group),
        })
    );
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![Event::Text("Unexpected edit".into())]);
    frame(&mut app, &ctx, vec![key(Key::Insert, Modifiers::NONE)]);
    assert!(!app.resource_view.table.active());
    assert_eq!(app.session.plan(), &shared);
}

#[test]
fn removed_shared_cell_preserves_its_draft_until_permissions_change() {
    use crate::{Column, EditorConnection, EditorSnapshot, PresenceMode, ProjectAccess};
    use jacaplan_core::{Command, Session, TaskId};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let access = ProjectAccess::OWNER;
    app.open_workspace(
        &ctx,
        EditorConnection {
            server: crate::server_client::Server::offline_test(),
            project: "1".into(),
        },
        EditorSnapshot {
            access,
            revision: 1,
            plan: app.session.plan().clone(),
        },
    );
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    let task = TaskId(2);
    app.start_edit(task, Column::Name);
    app.edit.as_mut().unwrap().text = "Unsent name".into();
    let mut remote = Session::new(app.session.plan().clone()).unwrap();
    remote.execute(Command::Remove(task)).unwrap();
    let snapshot = EditorSnapshot {
        access,
        revision: 2,
        plan: remote.plan().clone(),
    };
    app.apply_workspace_snapshot(
        crate::workspace::AppliedSnapshot {
            snapshot: snapshot.clone(),
            submitted: None,
        },
        access,
    );
    assert_eq!(app.workspace_activity(&ctx).mode, PresenceMode::Viewing);
    assert!(!app.finish_edit());
    assert_eq!(app.edit.as_ref().unwrap().text, "Unsent name");

    let mut restricted = snapshot;
    restricted.access.tasks.edit = false;
    app.apply_workspace_snapshot(
        crate::workspace::AppliedSnapshot {
            snapshot: restricted,
            submitted: None,
        },
        access,
    );
    assert!(app.edit.is_none());
}

#[test]
fn shared_gantt_keeps_resource_edits_available_to_a_task_reader() {
    use crate::{Column, EditorConnection, EditorSnapshot, ProjectAccess};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let mut access = ProjectAccess::OWNER;
    access.tasks.edit = false;
    access.reports.read = false;
    let snapshot = EditorSnapshot {
        access,
        revision: 1,
        plan: app.session.plan().clone(),
    };
    let task = snapshot
        .plan
        .tasks
        .iter()
        .find(|task| {
            !snapshot
                .plan
                .is_summary(snapshot.plan.index(task.id).unwrap())
        })
        .unwrap()
        .id;
    app.open_workspace(
        &ctx,
        EditorConnection {
            server: crate::server_client::Server::offline_test(),
            project: "1".into(),
        },
        snapshot,
    );
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    frame(&mut app, &ctx, Vec::new());

    click_label(&mut app, &ctx, "Tracking");
    click_label(&mut app, &ctx, "Status date…");
    assert!(app.resource_view.dialog.take().is_some());
    app.start_edit(task, Column::Name);
    assert!(app.edit.is_none());
    app.start_edit(task, Column::Field(jacaplan_core::GanttField::ActualStart));
    assert!(app.edit.as_ref().is_some_and(|edit| edit.id == task));
    app.edit = None;
    app.start_edit(task, Column::Field(jacaplan_core::GanttField::FixedCost));
    assert!(app.edit.is_none());
    app.start_edit(task, Column::Progress);
    app.edit.as_mut().unwrap().text = "25%".into();
    assert!(app.finish_edit());
    assert!(app.session.can_undo());
    click_label(&mut app, &ctx, "Undo");
    assert!(app.session.can_redo());
    assert!(!app.view_editable(ScheduleView::TeamPlanner));
    assert!(app.view_readable(ScheduleView::TeamPlanner));
}

#[cfg(feature = "shared-projects")]
#[test]
fn opening_and_closing_shared_projects_preserves_the_local_plan() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let local = app.session.plan().clone();
    frame(&mut app, &ctx, vec![]);
    click_label(&mut app, &ctx, "File");
    click_label(&mut app, &ctx, "Shared projects…");
    assert!(app.shared_projects.is_open());
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(!app.shared_projects.is_open());
    assert_eq!(app.session.plan(), &local);
    assert!(!app.dirty());
}

#[test]
fn shared_task_deletion_requires_reviewing_new_subtasks() {
    use crate::{EditorSnapshot, ProjectAccess};
    use jacaplan_core::{Command, Session, TaskId, WorkDuration};
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let task = TaskId(2);
    let snapshot = EditorSnapshot {
        access: ProjectAccess::OWNER,
        revision: 1,
        plan: app.saved.clone(),
    };
    let mut remote = Session::new(snapshot.plan.clone()).unwrap();
    let added = remote
        .execute(Command::Add {
            after: Some(task),
            name: "Peer subtask".into(),
            duration: WorkDuration::DAY,
            predecessors: vec![],
        })
        .unwrap()
        .unwrap();
    remote.execute(Command::Indent(added)).unwrap();
    let remote = EditorSnapshot {
        plan: remote.plan().clone(),
        revision: 2,
        ..snapshot.clone()
    };
    let (connection, server) = workspace_refresh_fixture(&remote);
    app.open_workspace(&ctx, connection, snapshot);
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    app.select(task, false);
    frame(&mut app, &ctx, vec![key(Key::Delete, Modifiers::NONE)]);
    assert!(app.deletion.is_some());

    app.workspace.as_mut().unwrap().resume_test_heartbeat();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.session.plan() != &remote.plan {
        assert!(
            Instant::now() < deadline,
            "The shared subtask never reached the open confirmation"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    server.join().unwrap();
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    click_label(&mut app, &ctx, "Delete");
    assert_eq!(app.session.plan(), &remote.plan);
    click_label(&mut app, &ctx, "Include these subtasks");
    click_label(&mut app, &ctx, "Delete");
    let plan = app.session.plan();
    assert!(plan.index(task).is_none());
    assert!(plan.index(added).is_none());
}

#[test]
fn split_task_keeps_a_local_draft_when_teammates_change_shared_splits() {
    use crate::{EditorSnapshot, ProjectAccess};
    use jacaplan_core::{Command, Session, TaskId, TaskSplit};
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let task = TaskId(2);
    let snapshot = EditorSnapshot {
        access: ProjectAccess::OWNER,
        revision: 1,
        plan: app.saved.clone(),
    };
    let mut remote = Session::new(snapshot.plan.clone()).unwrap();
    let row = remote.plan().index(task).unwrap();
    let start = remote.schedule().rows[row].start.datetime();
    let shared = TaskSplit {
        pause: start + chrono::TimeDelta::hours(2),
        resume: start + chrono::TimeDelta::minutes(150),
    };
    remote
        .execute(Command::SetTaskSplits {
            id: task,
            splits: vec![shared],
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
    app.open_task_splits(task);
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
    }
    click_label(&mut app, &ctx, "Remove");

    app.workspace.as_mut().unwrap().resume_test_heartbeat();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.session.plan() != &remote.plan {
        assert!(
            Instant::now() < deadline,
            "The shared splits never reached the open dialog"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    server.join().unwrap();
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    click_label(&mut app, &ctx, "Apply splits");
    assert!(app.task_splits.is_some());
    assert_eq!(app.session.plan(), &remote.plan);
    click_label(&mut app, &ctx, "Keep my splits");
    click_label(&mut app, &ctx, "Apply splits");
    assert!(app.task_splits.is_none());
    assert!(
        app.session
            .plan()
            .assignment_settings(task)
            .planning
            .splits
            .is_empty()
    );
}

#[test]
fn shared_task_dialogs_report_the_item_being_edited() {
    use crate::{
        EditorConnection, EditorSnapshot, PresenceActivity, PresenceMode, PresenceTarget,
        PresenceTaskColumn, ProjectAccess,
    };
    use jacaplan_core::{Command, GanttField, TaskId, TaskProgressEdit};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let task = TaskId(2);
    let other_task = TaskId(3);
    let connection = || EditorConnection {
        server: crate::server_client::Server::offline_test(),
        project: "1".into(),
    };
    let plan = app.session.plan().clone();
    app.open_workspace(
        &ctx,
        connection(),
        EditorSnapshot {
            access: ProjectAccess::OWNER,
            revision: 1,
            plan: plan.clone(),
        },
    );
    app.open_task_splits(task);
    assert!(app.task_splits.is_some());
    app.select(other_task, false);
    assert_eq!(
        app.workspace_activity(&ctx),
        PresenceActivity {
            mode: PresenceMode::Editing,
            target: Some(PresenceTarget::Task { task, column: None }),
        }
    );
    app.task_splits = None;

    app.open_recurring_task(None);
    assert_eq!(
        app.workspace_activity(&ctx),
        PresenceActivity {
            mode: PresenceMode::Editing,
            target: None,
        }
    );
    app.recurring_task = None;

    let mut access = ProjectAccess::OWNER;
    access.tasks.edit = false;
    app.open_workspace(
        &ctx,
        connection(),
        EditorSnapshot {
            access,
            revision: 1,
            plan,
        },
    );
    assert!(app.command(Command::SetTaskProgress {
        id: task,
        edit: TaskProgressEdit::RemainingDuration(Some("2h".parse().unwrap())),
    }));
    let row = app.session.plan().index(task).unwrap();
    let finish = app.session.schedule().rows[row].finish.datetime();
    app.select(other_task, false);
    assert!(!app.command(Command::SetTaskProgress {
        id: task,
        edit: TaskProgressEdit::ActualFinish(Some(finish)),
    }));
    assert!(app.finish_forecast.is_some());
    assert_eq!(
        app.workspace_activity(&ctx),
        PresenceActivity {
            mode: PresenceMode::Editing,
            target: Some(PresenceTarget::Task {
                task,
                column: Some(PresenceTaskColumn::Field(GanttField::ActualFinish)),
            }),
        }
    );
}

#[test]
fn shared_editor_retries_the_same_unsaved_changes_after_reconnecting() {
    use crate::{EditorSnapshot, ProjectAccess};
    use jacaplan_core::{Command, server_api::PresenceResponse};
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let snapshot = EditorSnapshot {
        access: ProjectAccess::OWNER,
        revision: 1,
        plan: app.saved.clone(),
    };
    let mut confirmed = snapshot.clone();
    confirmed.revision = 2;
    confirmed.plan.name = "Project name from the offline edit".into();
    let heartbeat = PresenceResponse {
        access: snapshot.access,
        revision: confirmed.revision,
        participants: Vec::new(),
    };
    let (connection, server) = workspace_http_fixture([
        (
            "PATCH",
            "/v1/projects/1/editor",
            "503 Service Unavailable",
            Vec::new(),
        ),
        (
            "PUT",
            "/v1/projects/1/presence/controls",
            "200 OK",
            json_body(&heartbeat),
        ),
        (
            "PATCH",
            "/v1/projects/1/editor",
            "200 OK",
            json_body(&confirmed),
        ),
    ]);
    app.open_workspace(&ctx, connection, snapshot.clone());
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    assert!(app.command(Command::Settings {
        name: confirmed.plan.name.clone(),
        start: snapshot.plan.start,
        calendar: snapshot.plan.calendar.clone(),
        critical_path: snapshot.plan.critical_path,
    }));
    let deadline = Instant::now() + Duration::from_secs(5);
    while !app.workspace.as_ref().unwrap().waiting_to_retry_save() {
        assert!(
            Instant::now() < deadline,
            "The failed save did not enter reconnect recovery"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(app.saved, snapshot.plan);
    assert_eq!(app.session.plan(), &confirmed.plan);
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![]);
        assert!(!app.workspace.as_ref().unwrap().saving());
    }

    app.workspace.as_mut().unwrap().resume_test_heartbeat();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.saved != confirmed.plan {
        assert!(
            Instant::now() < deadline,
            "The edit did not save after the connection returned"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    let requests = server.join().unwrap();
    assert_eq!(requests[0], requests[2]);
    assert!(app.workspace.as_ref().unwrap().connection_error.is_none());
    assert_eq!(app.session.plan(), &confirmed.plan);
}

#[test]
fn project_calendar_merges_peer_updates_without_requiring_report_edit_access() {
    use crate::{EditorSnapshot, ProjectAccess};
    use jacaplan_core::{Command, Session};
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let mut access = ProjectAccess::OWNER;
    access.reports.edit = false;
    let snapshot = EditorSnapshot {
        access,
        revision: 1,
        plan: app.saved.clone(),
    };
    let original_name = snapshot.plan.name.clone();
    let mut remote = Session::new(snapshot.plan.clone()).unwrap();
    let mut calendar = snapshot.plan.calendar.clone();
    calendar.working_week[5] = !calendar.working_week[5];
    remote
        .execute(Command::Settings {
            name: original_name.clone(),
            start: snapshot.plan.start,
            calendar: calendar.clone(),
            critical_path: snapshot.plan.critical_path,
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
    crate::tests::open_project_menu(&mut app, &ctx);
    click_label(&mut app, &ctx, "Configure Project");
    assert!(app.settings.is_some());
    // The first copy of the name belongs to the draggable title bar.
    click_label_at(&mut app, &ctx, &original_name, 1);
    frame(&mut app, &ctx, vec![key(Key::A, Modifiers::COMMAND)]);
    frame(
        &mut app,
        &ctx,
        vec![Event::Text("Renamed shared project".into())],
    );

    app.workspace.as_mut().unwrap().resume_test_heartbeat();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.session.plan() != &remote.plan {
        assert!(
            Instant::now() < deadline,
            "The shared calendar update never reached the open dialog"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    server.join().unwrap();
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    click_label(&mut app, &ctx, "Apply changes");
    assert!(app.settings.is_none());
    assert_eq!(app.session.plan().name, "Renamed shared project");
    assert_eq!(app.session.plan().calendar, calendar);
    assert_eq!(
        app.session.plan().report_week_start,
        remote.plan.report_week_start
    );
}

#[test]
fn shared_finish_confirmation_reviews_a_teammates_updated_remaining_duration() {
    use crate::{EditorSnapshot, ProjectAccess};
    use jacaplan_core::{Command, Session, TaskId, TaskProgressEdit, WorkDuration};
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let task = TaskId(2);
    let remaining = |value| Command::SetTaskProgress {
        id: task,
        edit: TaskProgressEdit::RemainingDuration(Some(value)),
    };
    assert!(app.command(remaining(WorkDuration::from_minutes(120))));
    app.saved = app.session.plan().clone();
    let snapshot = EditorSnapshot {
        access: ProjectAccess::OWNER,
        revision: 1,
        plan: app.saved.clone(),
    };
    let mut remote = Session::new(snapshot.plan.clone()).unwrap();
    let updated = WorkDuration::from_minutes(240);
    remote.execute(remaining(updated)).unwrap();
    let remote = EditorSnapshot {
        plan: remote.plan().clone(),
        revision: 2,
        ..snapshot.clone()
    };
    let (connection, server) = workspace_refresh_fixture(&remote);
    app.open_workspace(&ctx, connection, snapshot);
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    let row = app.session.plan().index(task).unwrap();
    let finish = app.session.schedule().rows[row].finish.datetime();
    assert!(!app.command(Command::SetTaskProgress {
        id: task,
        edit: TaskProgressEdit::ActualFinish(Some(finish))
    }));
    assert!(app.finish_forecast.is_some());

    app.workspace.as_mut().unwrap().resume_test_heartbeat();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.session.plan() != &remote.plan {
        assert!(
            Instant::now() < deadline,
            "The new duration never reached the finish confirmation"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    server.join().unwrap();
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    let output = frame(&mut app, &ctx, vec![]);
    assert!(
        output
            .shapes
            .iter()
            .any(|item| matches!(&item.shape, Shape::Text(shape)
                if shape.galley.job.text == format!("Remaining duration {updated}")
            ))
    );
    click_label(&mut app, &ctx, "Clear estimates and finish");
    assert_eq!(app.session.plan(), &remote.plan);
    click_label(&mut app, &ctx, "Review complete");
    click_label(&mut app, &ctx, "Clear estimates and finish");
    assert!(app.finish_forecast.is_none());
    let planning = app.session.plan().assignment_settings(task).planning;
    assert_eq!(planning.actual_finish, Some(finish));
    assert_eq!(planning.remaining_duration, None);
}

#[test]
fn open_timesheet_preview_skips_work_a_teammate_already_posted() {
    use crate::{EditorSnapshot, ProjectAccess};
    use jacaplan_core::{
        AssignmentAmount, Command, FULL_UNITS, Resource, ResourceId, ResourceKind, Session, TaskId,
    };
    use jacaplan_formats::timesheet::preview_timesheet;
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let task = TaskId(2);
    let resource = ResourceId(1);
    assert!(app.command(Command::SaveResource(Resource::new(
        ResourceId(0),
        "Bench engineer",
        ResourceKind::Work
    ))));
    let mut settings = app.session.plan().assignment_settings(task);
    settings
        .assignments
        .insert(resource, AssignmentAmount::WorkUnits(FULL_UNITS));
    assert!(app.command(Command::SetTaskResources { id: task, settings }));
    app.saved = app.session.plan().clone();
    let snapshot = EditorSnapshot {
        access: ProjectAccess::OWNER,
        revision: 1,
        plan: app.saved.clone(),
    };
    let mut remote = Session::new(snapshot.plan.clone()).unwrap();
    let teammate = "task,resource,date,regular_minutes\n#2,#1,2026-01-09,120\n";
    let command = preview_timesheet(teammate, &remote)
        .unwrap()
        .command()
        .unwrap();
    remote.execute(command).unwrap();
    let remote = EditorSnapshot {
        plan: remote.plan().clone(),
        revision: 2,
        ..snapshot.clone()
    };
    let (connection, server) = workspace_refresh_fixture(&remote);
    app.open_workspace(&ctx, connection, snapshot);
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    let text = "task,resource,date,regular_minutes\n#2,#1,2026-01-09,240\n#2,#1,2026-01-12,60\n";
    app.timesheet = Some(crate::timesheet_dialog::TimesheetDraft::new(
        "bench.csv".into(),
        preview_timesheet(text, &app.session).unwrap(),
    ));
    assert_eq!(app.timesheet.as_ref().unwrap().preview.ready_count(), 2);
    frame(&mut app, &ctx, vec![]);
    app.workspace.as_mut().unwrap().resume_test_heartbeat();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.session.plan() != &remote.plan {
        assert!(
            Instant::now() < deadline,
            "The shared posting never reached the open timesheet preview"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    server.join().unwrap();
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    assert_eq!(app.timesheet.as_ref().unwrap().preview.ready_count(), 1);
    click_label(&mut app, &ctx, "Import 1 ready row");
    assert_eq!(app.session.plan(), &remote.plan);
    click_label(&mut app, &ctx, "Review complete");
    click_label(&mut app, &ctx, "Import 1 ready row");
    let actual = &app.session.plan().resources.tasks[&task]
        .planning
        .assignments[&resource]
        .actual;
    assert_eq!(
        actual[&"2026-01-09".parse().unwrap()].regular.minutes(),
        120
    );
    assert_eq!(actual[&"2026-01-12".parse().unwrap()].regular.minutes(), 60);
}

#[test]
fn shared_usage_presence_follows_the_selected_assignment_and_header() {
    use crate::{EditorConnection, EditorSnapshot, PresenceMode, PresenceTarget, ProjectAccess};
    use jacaplan_core::{AssignmentAmount, Command, Resource, ResourceId, ResourceKind, TaskId};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let task = TaskId(2);
    let other = TaskId(3);
    let resource = ResourceId(1);
    assert!(app.command(Command::SaveResource(Resource::new(
        ResourceId(0),
        "Field technician",
        ResourceKind::Work,
    ))));
    let mut settings = app.session.plan().assignment_settings(task);
    settings
        .assignments
        .insert(resource, AssignmentAmount::WorkUnits(10_000));
    assert!(app.command(Command::SetTaskResources { id: task, settings }));
    app.saved = app.session.plan().clone();
    app.open_workspace(
        &ctx,
        EditorConnection {
            server: crate::server_client::Server::offline_test(),
            project: "1".into(),
        },
        EditorSnapshot {
            access: ProjectAccess::OWNER,
            revision: 1,
            plan: app.saved.clone(),
        },
    );
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    app.select(task, false);
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Task Usage");
    click_label(&mut app, &ctx, "Field technician");
    let booking = PresenceTarget::Booking {
        task,
        resource: Some(resource),
    };
    assert_eq!(app.workspace_activity(&ctx).target, Some(booking));
    assert_eq!(app.workspace_activity(&ctx).mode, PresenceMode::Viewing);

    let index = app.session.plan().index(other).unwrap();
    let header = app.session.plan().tasks[index].name.clone();
    click_label(&mut app, &ctx, &header);
    assert_eq!(
        app.workspace_activity(&ctx).target,
        Some(PresenceTarget::Task {
            task: other,
            column: None,
        })
    );

    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Resource usage");
    click_label(&mut app, &ctx, "Task A · Bench setup");
    assert_eq!(app.workspace_activity(&ctx).target, Some(booking));
}

#[test]
fn shared_gantt_new_task_draft_stays_open_when_teammates_add_rows() {
    use crate::{EditorSnapshot, PresenceActivity, PresenceMode, ProjectAccess};
    use jacaplan_core::{Command, Session};
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let snapshot = EditorSnapshot {
        access: ProjectAccess::OWNER,
        revision: 1,
        plan: app.saved.clone(),
    };
    let mut remote = Session::new(snapshot.plan.clone()).unwrap();
    for row in 1..=26 {
        remote
            .execute(Command::Add {
                after: None,
                name: format!("Peer task {row}"),
                duration: WorkDuration::DAY,
                predecessors: vec![],
            })
            .unwrap();
    }
    let remote = EditorSnapshot {
        plan: remote.plan().clone(),
        revision: 2,
        ..snapshot.clone()
    };
    let (connection, server) = workspace_refresh_fixture(&remote);
    app.open_workspace(&ctx, connection, snapshot);
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    frame(&mut app, &ctx, vec![key(Key::Insert, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![Event::Text("My shared task".into())]);
    assert_eq!(
        app.workspace_activity(&ctx),
        PresenceActivity {
            mode: PresenceMode::Editing,
            target: None
        }
    );

    app.workspace.as_mut().unwrap().resume_test_heartbeat();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.session.plan() != &remote.plan {
        assert!(
            Instant::now() < deadline,
            "The new shared tasks never arrived while the draft was open"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    server.join().unwrap();
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    assert_eq!(app.new_task_row.as_ref().unwrap().name, "My shared task");
    let output = frame(&mut app, &ctx, vec![]);
    assert!(
        output
            .shapes
            .iter()
            .any(|item| matches!(&item.shape, Shape::Text(text)
                if text.galley.job.text == "My shared task"
            )),
        "The draft row is visible after the shared rows arrive"
    );
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.new_task_row.is_none());
    let plan = app.session.plan();
    assert_eq!(
        &plan.tasks[..remote.plan.tasks.len()],
        remote.plan.tasks.as_slice()
    );
    assert_eq!(plan.tasks.last().unwrap().name, "My shared task");
}
