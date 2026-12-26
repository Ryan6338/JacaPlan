use super::*;

#[test]
fn resource_border_insert_is_cancelable_and_saves_order_with_the_resource() {
    use jacaplan_core::{Command, Resource, ResourceId, ResourceKind};
    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    for name in ["Adam", "Clare"] {
        assert!(app.command(Command::SaveResource(Resource::new(
            ResourceId(0),
            name,
            ResourceKind::Work
        ))));
    }
    app.view = ScheduleView::Resources;
    let original = app.session.plan().clone();
    frame(&mut app, &ctx, vec![]);
    click_insert(&mut app, &ctx, "Adam", true, 32.0);
    assert!(app.resource_view.table.creating_resource());
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert_eq!(app.session.plan(), &original);
    click_insert(&mut app, &ctx, "Clare", false, 32.0);
    frame(&mut app, &ctx, vec![Event::Text("Ben".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    let plan = app.session.plan();
    assert_eq!(
        plan.resource_sheet_view.resource_ids(plan),
        [ResourceId(1), ResourceId(3), ResourceId(2)],
        "{:?}",
        app.error
    );
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan(), &original);
}

#[test]
fn row_reorder_moves_selected_resources_together_and_undoes_in_one_step() {
    use jacaplan_core::{Command, Resource, ResourceId, ResourceKind};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    for name in ["Resource Alpha", "Resource Beta", "Resource Gamma"] {
        assert!(app.command(Command::SaveResource(Resource::new(
            ResourceId(0),
            name,
            ResourceKind::Work
        ))));
    }
    let original = app.session.plan().clone();
    app.view = ScheduleView::Resources;
    click_label(&mut app, &ctx, "Resource Alpha");
    frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::SHIFT)]);
    drag_table_rows(
        &mut app,
        &ctx,
        "Move resource Resource Alpha",
        "Move resource Resource Gamma",
        true,
    );

    let plan = app.session.plan();
    assert_eq!(
        plan.resource_sheet_view.resource_ids(plan),
        [ResourceId(3), ResourceId(1), ResourceId(2)]
    );
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("resource-order.jplan");
    jacaplan_formats::save_native(&path, plan).unwrap();
    let saved = jacaplan_formats::parse_native_session(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(saved.plan(), plan);
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan(), &original);
}

#[test]
fn task_usage_border_insert_places_a_task_before_the_next_task() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    app.view = ScheduleView::TaskUsage;
    frame(&mut app, &ctx, vec![]);
    let name = app.session.plan().tasks[1].name.clone();
    click_insert(&mut app, &ctx, &name, false, 32.0);
    assert!(app.resource_view.table.task_entry().is_some());
    frame(&mut app, &ctx, vec![Event::Text("New usage task".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    let tasks = &app.session.plan().tasks;
    assert_eq!(tasks[1].name, "New usage task", "{:?}", app.error);
    assert_eq!(tasks[1].depth, tasks[2].depth);
    click_label(&mut app, &ctx, "Scheduled work");
    click_label(&mut app, &ctx, "Fixed cost");
    click_insert(&mut app, &ctx, "Hardware", false, 32.0);
    frame(&mut app, &ctx, vec![Event::Text("New cost task".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.session.plan().tasks[0].name, "New cost task");
}

#[test]
fn row_reorder_in_task_usage_changes_the_same_plan_order() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    let original = app.session.plan().clone();
    app.view = ScheduleView::TaskUsage;

    drag_table_rows(
        &mut app,
        &ctx,
        "Move task Release to field",
        "Move task Hardware",
        false,
    );

    let order = app
        .session
        .plan()
        .tasks
        .iter()
        .map(|task| task.id.0)
        .collect::<Vec<_>>();
    assert_eq!(order, [7, 1, 2, 3, 4, 5, 6]);
    assert!(app.command(crate::Command::Undo));
    assert_eq!(app.session.plan(), &original);
}

#[test]
fn resource_sheet_rules_use_typed_values_and_paste_targets_the_sorted_resource() {
    use jacaplan_core::{
        Command, CustomFieldId, CustomValue, FieldDefinition, FieldKind, FieldScope, Resource,
        ResourceId, ResourceKind, SheetComparison, SheetCondition, SheetField, SheetSort,
        SheetView,
    };
    let mut app = App::new();
    for name in ["Zoe", "Alex", "Hidden"] {
        let mut resource = Resource::new(ResourceId(0), name, ResourceKind::Work);
        resource.group = "Delivery".into();
        assert!(app.command(Command::SaveResource(resource)));
    }
    let field = CustomFieldId::slot(FieldScope::Resource, FieldKind::Number, 1).unwrap();
    assert!(app.command(Command::SaveCustomField {
        field,
        definition: Some(FieldDefinition {
            name: "Rating".into(),
            lookup: vec![],
            restricted: false,
            default: None,
            rollup: Default::default(),
            indicators: None,
            formula: None,
        })
    }));
    for (id, rating) in [(1, "10"), (2, "2"), (3, "1")] {
        assert!(app.command(Command::SetCustomFieldValue {
            field,
            row: id,
            value: Some(CustomValue::Number(rating.into())),
        }));
    }
    let rules = SheetView {
        conditions: vec![SheetCondition {
            field: SheetField::Custom(field),
            comparison: SheetComparison::AtLeast,
            operand: "2".into(),
        }],
        sort: vec![SheetSort {
            field: SheetField::Custom(field),
            descending: false,
        }],
        group: Some(SheetField::ResourceGroup),
        ..Default::default()
    };
    assert!(app.command(Command::SetResourceSheetView(rules.clone())));
    assert_eq!(
        rules.resource_rows(
            app.session.plan(),
            app.session.schedule(),
            app.session.plan().start
        ),
        [ResourceId(2), ResourceId(1)]
    );
    app.paste_resource_sheet((0, 0), "First visible");
    assert_eq!(
        app.session.plan().resources.pool[&ResourceId(2)].name,
        "First visible"
    );
    assert_eq!(
        app.session.plan().resources.pool[&ResourceId(1)].name,
        "Zoe"
    );
    assert_eq!(
        app.session.plan().resources.pool[&ResourceId(3)].name,
        "Hidden"
    );
    assert!(app.command(Command::Undo));
    assert_eq!(
        app.session.plan().resources.pool[&ResourceId(2)].name,
        "Alex"
    );
}

#[test]
fn automatic_recovery_preserves_simultaneously_added_resources_and_the_active_row() {
    use crate::{EditorSnapshot, ProjectAccess};
    use jacaplan_core::{
        Command, Resource, ResourceId, ResourceKind, Session, server_api::EditorEdit,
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
    let add =
        |name: &str| Command::SaveResource(Resource::new(ResourceId(0), name, ResourceKind::Work));
    let mut local = Session::new(base.plan.clone()).unwrap();
    let temporary_id = local.next_resource_id();
    local.execute(add("Local technician")).unwrap();
    let mut remote = Session::new(base.plan.clone()).unwrap();
    assert_eq!(remote.next_resource_id(), temporary_id);
    remote.execute(add("Shared site crew")).unwrap();
    let shared = EditorSnapshot {
        revision: 2,
        plan: remote.plan().clone(),
        ..base.clone()
    };
    let assigned_id = remote.next_resource_id();
    remote.execute(add("Local technician")).unwrap();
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
    app.view = ScheduleView::Resources;
    app.resource_view.selected = Some(temporary_id);
    let original = std::mem::replace(&mut app.saved, app.session.plan().clone());
    click_label(&mut app, &ctx, "Local technician");
    app.saved = original;
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.saved != merged.plan {
        assert!(Instant::now() < deadline, "Both resources were not saved");
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(app.resource_view.selected, Some(assigned_id));
    assert_eq!(
        app.workspace_activity(&ctx).target,
        Some(crate::PresenceTarget::Resource {
            resource: assigned_id,
            field: Some(jacaplan_core::server_api::PresenceResourceField::Name),
        })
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
fn resource_grid_navigation_after_switching_views_does_not_start_an_unintended_edit() {
    use crate::{EditorConnection, EditorSnapshot, PresenceTarget, ProjectAccess};
    use jacaplan_core::{
        Command, Resource, ResourceId, ResourceKind, server_api::PresenceResourceField,
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let resource = ResourceId(1);
    let mut crew = Resource::new(ResourceId(0), "Survey crew", ResourceKind::Work);
    crew.group = "Initial operations".into();
    assert!(app.command(Command::SaveResource(crew)));
    app.saved = app.session.plan().clone();
    let mut access = ProjectAccess::OWNER;
    access.tasks.edit = false;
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
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Survey crew");
    assert!(
        !app.resource_view.table.active(),
        "One click after switching views must only select the cell"
    );

    for _ in 0..2 {
        frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
    }
    frame(&mut app, &ctx, vec![key(Key::F2, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![Event::Text("Field operations".into())]);
    assert_eq!(
        app.workspace_activity(&ctx).target,
        Some(PresenceTarget::Resource {
            resource,
            field: Some(PresenceResourceField::Group),
        })
    );
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    let crew = &app.session.plan().resources.pool[&resource];
    assert_eq!(crew.name, "Survey crew");
    assert_eq!(crew.group, "Field operations");
    for _ in 0..24 {
        frame(&mut app, &ctx, vec![]);
    }
    click_label(&mut app, &ctx, "Field operations");
    assert!(!app.resource_view.table.active());
    click_label(&mut app, &ctx, "Field operations");
    assert!(
        app.resource_view.table.active(),
        "A deliberate double-click must still edit the selected cell"
    );
}

#[test]
fn spreadsheet_steps_move_and_accept_resource_dropdown_completion() {
    use jacaplan_core::{
        Command, Resource, ResourceId, ResourceKind,
        server_api::{PresenceResourceField, PresenceTarget},
    };
    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    app.view = ScheduleView::Resources;
    for name in ["First crew", "Second crew"] {
        assert!(app.command(Command::SaveResource(Resource::new(
            ResourceId(0),
            name,
            ResourceKind::Work
        ))));
    }
    let selected = |app: &App, id, field| {
        assert_eq!(
            app.resource_view.table.presence_target(),
            Some(PresenceTarget::Resource {
                resource: ResourceId(id),
                field: Some(field)
            }),
        )
    };
    click_label(&mut app, &ctx, "First crew");
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    selected(&app, 2, PresenceResourceField::Name);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::SHIFT)]);
    selected(&app, 1, PresenceResourceField::Name);
    frame(&mut app, &ctx, vec![key(Key::Tab, Modifiers::NONE)]);
    selected(&app, 1, PresenceResourceField::Kind);
    frame(&mut app, &ctx, vec![key(Key::Tab, Modifiers::SHIFT)]);
    selected(&app, 1, PresenceResourceField::Name);
    frame(&mut app, &ctx, vec![Event::Text("Site crew".into())]);
    frame(&mut app, &ctx, vec![key(Key::Tab, Modifiers::NONE)]);
    selected(&app, 1, PresenceResourceField::Kind);
    let output = frame(&mut app, &ctx, vec![Event::Text("Mat".into())]);
    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
        Shape::Text(text) if text.galley.job.text == "erial"
    )));
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    selected(&app, 2, PresenceResourceField::Kind);
    let first = &app.session.plan().resources.pool[&ResourceId(1)];
    assert_eq!(first.name, "Site crew");
    assert_eq!(first.kind, ResourceKind::Material);
}

#[test]
fn resource_sheet_edits_in_place_and_tab_selects_the_next_cell() {
    use jacaplan_core::{Command, Resource, ResourceId, ResourceKind};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    app.view = ScheduleView::Resources;
    let mut crew = Resource::new(ResourceId(0), "Crew", ResourceKind::Work);
    crew.group = "F".into();
    assert!(app.command(Command::SaveResource(crew)));
    frame(&mut app, &ctx, vec![]);
    let output = frame(&mut app, &ctx, vec![]);
    let position = output
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(text) if text.galley.job.text == "Crew" => {
                Some(text.pos + egui::vec2(text.galley.size().x + 40.0, text.galley.size().y * 0.5))
            }
            _ => None,
        })
        .expect("resource name is visible");
    let mouse = |pressed| Event::PointerButton {
        pos: position,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame_with_time(
        &mut app,
        &ctx,
        vec![Event::PointerMoved(position), mouse(true)],
        Some(1.0),
    );
    frame_with_time(&mut app, &ctx, vec![mouse(false)], Some(1.02));
    assert!(!app.resource_view.table.active());
    frame_with_time(&mut app, &ctx, vec![mouse(true)], Some(1.5));
    frame_with_time(&mut app, &ctx, vec![mouse(false)], Some(1.52));
    frame(&mut app, &ctx, vec![]);
    assert!(app.resource_view.table.active());
    frame(&mut app, &ctx, vec![Event::Text(" on site".into())]);
    frame(&mut app, &ctx, vec![key(Key::Tab, Modifiers::NONE)]);
    assert!(!app.resource_view.table.active());
    frame(&mut app, &ctx, vec![key(Key::Tab, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![Event::Text("F".into())]);
    frame(&mut app, &ctx, vec![Event::Text("ield operations".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    let crew = &app.session.plan().resources.pool[&ResourceId(1)];
    assert_eq!(crew.name, "Crew on site");
    assert_eq!(crew.group, "Field operations");
}

#[test]
fn removed_resource_cell_preserves_a_copyable_draft_without_an_editing_marker() {
    use crate::{EditorConnection, EditorSnapshot, PresenceMode, ProjectAccess};
    use jacaplan_core::{Command, Resource, ResourceId, ResourceKind};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    assert!(app.command(Command::SaveResource(Resource::new(
        ResourceId(0),
        "Crew to remove",
        ResourceKind::Work,
    ))));
    app.saved = app.session.plan().clone();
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
            plan: app.saved.clone(),
        },
    );
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    app.view = ScheduleView::Resources;
    frame(&mut app, &ctx, vec![]);
    click_label(&mut app, &ctx, "Crew to remove");
    frame(&mut app, &ctx, vec![key(Key::F2, Modifiers::NONE)]);
    frame(
        &mut app,
        &ctx,
        vec![Event::Text("My unsent crew name".into())],
    );
    assert!(app.resource_view.table.dirty());

    let mut remote = app.saved.clone();
    remote.resources.pool.clear();
    app.apply_workspace_snapshot(
        crate::workspace::AppliedSnapshot {
            snapshot: EditorSnapshot {
                access,
                revision: 2,
                plan: remote,
            },
            submitted: None,
        },
        access,
    );
    frame(&mut app, &ctx, vec![]);
    assert!(app.resource_view.table.dirty());
    assert!(!app.finish_table_edit());
    let activity = app.workspace_activity(&ctx);
    assert_eq!(activity.mode, PresenceMode::Viewing);
    assert!(activity.target.is_none());
    let output = frame(&mut app, &ctx, vec![]);
    assert!(output.shapes.iter().any(|shape| matches!(
        &shape.shape, Shape::Text(text) if text.galley.job.text == "Copy my draft"
    )));
    click_label(&mut app, &ctx, "Discard draft");
    assert!(!app.resource_view.table.active());
    assert!(app.session.plan().resources.pool.is_empty());
}

#[test]
fn timesheet_preview_can_be_cancelled_or_applied_from_the_desktop() {
    use jacaplan_core::{
        AssignmentAmount, Command, FULL_UNITS, Resource, ResourceId, ResourceKind, TaskId,
        TaskResources,
    };
    use jacaplan_formats::timesheet::preview_timesheet;

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let task = TaskId(2);
    let resource = ResourceId(1);
    assert!(app.command(Command::SaveResource(Resource::new(
        ResourceId(0),
        "Bench engineer",
        ResourceKind::Work,
    ))));
    let mut settings = TaskResources::default();
    settings
        .assignments
        .insert(resource, AssignmentAmount::WorkUnits(FULL_UNITS));
    assert!(app.command(Command::SetTaskResources { id: task, settings }));
    let text = "task\tresource\tdate\tregular_minutes\n#2\tBench engineer\t2026-01-09\t240\n";
    let before = app.session.plan().clone();
    for action in ["Cancel", "Import 1 ready row"] {
        app.timesheet = Some(crate::timesheet_dialog::TimesheetDraft::new(
            "bench.tsv".into(),
            preview_timesheet(text, &app.session).unwrap(),
        ));
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
        }
        assert_eq!(app.session.plan(), &before);
        click_label(&mut app, &ctx, action);
        assert!(app.timesheet.is_none());
    }
    let actual = &app.session.plan().resources.tasks[&task]
        .planning
        .assignments[&resource]
        .actual;
    assert_eq!(
        actual[&"2026-01-09".parse().unwrap()].regular.minutes(),
        240
    );
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan(), &before);
}

#[test]
fn resources_open_the_graph_and_copy_numeric_workload_data() {
    use jacaplan_core::{
        AssignmentAmount, Command, FULL_UNITS, Resource, ResourceId, ResourceKind, TaskId,
    };
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let id = ResourceId(1);
    assert!(app.command(Command::SaveResource(Resource::new(
        ResourceId(0),
        "Bench crew",
        ResourceKind::Work
    ))));
    for task in [TaskId(2), TaskId(5)] {
        let mut settings = app.session.plan().assignment_settings(task);
        settings
            .assignments
            .insert(id, AssignmentAmount::WorkUnits(FULL_UNITS));
        assert!(app.command(Command::SetTaskResources { id: task, settings }));
    }
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Resource graph");
    assert!(app.resource_view.page == crate::resources::ResourcePage::Graph);
    let output = frame(&mut app, &ctx, vec![]);
    let color = Palette::current(&ctx).critical;
    assert!(output.shapes.iter().any(|shape| {
        matches!(&shape.shape, Shape::Rect(rect) if rect.fill == color && rect.rect.height() > 35.0)
    }));
    let copy = output
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(text) if text.galley.job.text == "Copy data" => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .expect("copy button");
    let button = |pressed| Event::PointerButton {
        pos: copy,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(
        &mut app,
        &ctx,
        vec![Event::PointerMoved(copy), button(true)],
    );
    let output = frame(&mut app, &ctx, vec![button(false)]);
    let copied = output
        .platform_output
        .commands
        .iter()
        .find_map(|command| match command {
            egui::OutputCommand::CopyText(value) => Some(value),
            _ => None,
        })
        .expect("chart contents copied");
    assert!(
        copied.starts_with("Start\tFinish\tPeak units (%)\n2026-01-09\t2026-01-09\t200\n"),
        "{copied}"
    );
    click_label(&mut app, &ctx, "Resource usage");
    assert!(app.resource_view.page == crate::resources::ResourcePage::Usage);
}

#[test]
fn team_planner_drag_reassigns_work_and_moves_the_booking_in_time() {
    use jacaplan_core::{Command, Resource, ResourceId, ResourceKind, TaskId};
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    for name in ["Avery", "Braxton"] {
        assert!(app.command(Command::SaveResource(Resource::new(
            ResourceId(0),
            name,
            ResourceKind::Work
        ))));
    }
    assert!(app.command(Command::MoveTeamAssignment {
        task: TaskId(2),
        from: None,
        to: Some(ResourceId(1)),
        start: None,
        prevent_overallocations: false,
    }));
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Team Planner");
    assert!(app.view == ScheduleView::TeamPlanner);
    let output = frame(&mut app, &ctx, vec![]);
    let locate = |output: &egui::FullOutput, label: &str| {
        output
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(text) if text.galley.job.text == label => Some(text.pos),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label} should be visible"))
    };
    let from = locate(&output, "Task A · Bench setup") + egui::vec2(2.0, 7.0);
    let to = egui::pos2(from.x, locate(&output, "Braxton").y + 7.0);
    let drag = |app: &mut App, from, to| {
        let button = |pos, pressed| Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        frame(
            app,
            &ctx,
            vec![Event::PointerMoved(from), button(from, true)],
        );
        frame(app, &ctx, vec![Event::PointerMoved(to)]);
        frame(app, &ctx, vec![button(to, false)]);
    };
    drag(&mut app, from, to);
    assert!(app.error.is_none(), "{:?}", app.error);
    let assigned = &app
        .session
        .plan()
        .assignment_settings(TaskId(2))
        .assignments;
    assert!(assigned.contains_key(&ResourceId(2)));
    assert!(!assigned.contains_key(&ResourceId(1)));
    let output = frame(&mut app, &ctx, vec![]);
    let from = locate(&output, "Task A · Bench setup") + egui::vec2(2.0, 7.0);
    let spacing = locate(&output, "10 Jan").x - locate(&output, "09 Jan").x;
    let original = app.session.plan().clone();
    drag(&mut app, from, from + egui::vec2(spacing * 4.0, 0.0));
    assert!(app.error.is_none(), "{:?}", app.error);
    assert_eq!(
        app.session.schedule().rows[1].start.date.to_string(),
        "2026-01-13"
    );
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(app.session.plan(), &original);
}

#[test]
fn resource_delete_uses_the_selected_rows_in_one_undo_step() {
    use jacaplan_core::{Command, Resource, ResourceId, ResourceKind};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    for name in ["Resource Alpha", "Resource Beta", "Resource Gamma"] {
        assert!(app.command(Command::SaveResource(Resource::new(
            ResourceId(0),
            name,
            ResourceKind::Work
        ))));
    }
    let original = app.session.plan().clone();
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Resource Alpha");
    frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::SHIFT)]);
    frame(&mut app, &ctx, vec![key(Key::Delete, Modifiers::NONE)]);
    click_label(&mut app, &ctx, "Delete resources");

    assert_eq!(
        app.session
            .plan()
            .resources
            .pool
            .values()
            .map(|resource| resource.name.as_str())
            .collect::<Vec<_>>(),
        ["Resource Gamma"],
    );
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(app.session.plan(), &original);

    right_click_label(&mut app, &ctx, "Resource Beta");
    click_label(&mut app, &ctx, "Delete");
    click_label(&mut app, &ctx, "Delete resource");
    assert_eq!(
        app.session
            .plan()
            .resources
            .pool
            .values()
            .map(|resource| resource.name.as_str())
            .collect::<Vec<_>>(),
        ["Resource Alpha", "Resource Gamma"],
    );
}

#[test]
fn resource_tables_share_gantt_column_resizing() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    click_label(&mut app, &ctx, "Resources");

    let header = |output: &egui::FullOutput, label: &str| {
        output
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(text) if text.galley.job.text == label => Some(item.clip_rect),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label} header is visible"))
    };
    for (view, first, next) in [
        ("Task Usage", "Task / Resource", "Work"),
        ("Resource sheet", "Name", "Type"),
    ] {
        click_label(&mut app, &ctx, view);
        let initial = frame(&mut app, &ctx, vec![]);
        let column = header(&initial, first);
        let next_width = header(&initial, next).width();
        let start = egui::pos2(column.right() - 1.0, column.center().y);
        let end = start + egui::vec2(60.0, 0.0);
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(
            &mut app,
            &ctx,
            vec![Event::PointerMoved(start), button(start, true)],
        );
        frame(&mut app, &ctx, vec![Event::PointerMoved(end)]);
        let resized = frame(&mut app, &ctx, vec![button(end, false)]);
        assert!(header(&resized, first).width() > column.width() + 45.0);
        assert!((header(&resized, next).width() - next_width).abs() < 1.0);

        let nudged = frame(&mut app, &ctx, vec![key(Key::ArrowLeft, Modifiers::NONE)]);
        assert!(header(&nudged, first).width() < header(&resized, first).width() - 10.0);
        assert!(!app.dirty());
    }

    click_label(&mut app, &ctx, "Task Usage");
    let reopened = frame(&mut app, &ctx, vec![]);
    assert!(header(&reopened, "Task / Resource").width() > 250.0);
}

#[test]
fn task_usage_fills_down_planned_work_through_the_shared_grid() {
    use jacaplan_core::{AssignmentAmount, Command, Resource, ResourceId, ResourceKind};

    for minutes_per_day in [450, 480] {
        let ctx = Context::default();
        configure(&ctx);
        let mut app = example_app();
        let task = app.selected.unwrap();
        assert!(
            app.command(Command::SetWorkTimeUnits(jacaplan_core::WorkTimeUnits {
                minutes_per_day,
                minutes_per_week: minutes_per_day * 5,
                days_per_month: 22
            }))
        );
        for name in ["First crew", "Second crew"] {
            assert!(app.command(Command::SaveResource(Resource::new(
                ResourceId(0),
                name,
                ResourceKind::Work,
            ))));
        }
        let mut settings = app.session.plan().assignment_settings(task);
        for id in [ResourceId(1), ResourceId(2)] {
            settings
                .assignments
                .insert(id, AssignmentAmount::WorkUnits(5_000));
        }
        assert!(app.command(Command::SetTaskResources { id: task, settings }));
        let before = app.session.plan().clone();
        click_label(&mut app, &ctx, "Resources");
        click_label(&mut app, &ctx, "Task Usage");
        click_label(&mut app, &ctx, "Scheduled work");
        click_label(&mut app, &ctx, "Planned regular work");
        click_label(&mut app, &ctx, "First crew");
        for _ in 0..5 {
            frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
        }
        frame(&mut app, &ctx, vec![Event::Paste("8h".into())]);
        let after_source = app.session.plan().clone();
        assert_ne!(after_source, before);
        let copied = frame(&mut app, &ctx, vec![Event::Copy]);
        let expected = if minutes_per_day == 450 {
            "1d 30m"
        } else {
            "1d"
        };
        assert!(
            copied
                .platform_output
                .commands
                .iter()
                .any(|cmd| matches!(cmd, egui::OutputCommand::CopyText(text) if text == expected))
        );

        frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::SHIFT)]);
        frame(&mut app, &ctx, vec![key(Key::D, Modifiers::COMMAND)]);
        let schedule = &app.session.schedule().resources;
        for id in [ResourceId(1), ResourceId(2)] {
            assert_eq!(
                schedule.assignments[&id][0]
                    .planned_regular_work(before.start, 1)
                    .minutes(),
                480
            );
        }
        frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
        assert_eq!(app.session.plan(), &after_source);
    }
}

#[test]
fn task_usage_drag_copies_the_task_id_and_name_as_separate_cells() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    let task = app.selected.unwrap();
    let name = app.session.plan().tasks[app.session.plan().index(task).unwrap()]
        .name
        .clone();

    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Task Usage");
    let output = frame(&mut app, &ctx, vec![]);
    let center = |label: &str| {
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
    let start = center(&task.to_string());
    let end = center(&name);
    assert!(start.x < end.x && (start.y - end.y).abs() < 3.0);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(
        &mut app,
        &ctx,
        vec![Event::PointerMoved(start), button(start, true)],
    );
    frame(&mut app, &ctx, vec![Event::PointerMoved(end)]);
    frame(&mut app, &ctx, vec![button(end, false)]);
    let output = frame(&mut app, &ctx, vec![Event::Copy]);
    let expected = format!("{task}\t{name}");
    assert!(
        output
            .platform_output
            .commands
            .iter()
            .any(|command| matches!(
                command, egui::OutputCommand::CopyText(text) if text == &expected
            ))
    );
}

#[test]
fn task_usage_milestones_show_a_diamond_without_an_expandable_add_row() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let saturday = chrono::NaiveDate::from_ymd_opt(2026, 12, 26).unwrap();
    app.load(jacaplan_core::Plan::new("Milestone", saturday), None);
    assert!(app.command(jacaplan_core::Command::Add {
        after: None,
        name: "Release approved".into(),
        duration: "0d".parse().unwrap(),
        predecessors: vec![],
    }));
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Task Usage");
    click_label(&mut app, &ctx, "Release approved");

    let output = frame(&mut app, &ctx, vec![]);
    let task = output
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(text) if text.galley.job.text == "Release approved" => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .expect("milestone name is visible");
    let accent = Palette::current(&ctx).accent;
    let date = app.session.schedule().rows[0].start.date;
    let label = crate::locale::get().short_date(date);
    let weekday = date.format("%a").to_string();
    let header = |output: &egui::FullOutput, label: &str| {
        output
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(text) if text.galley.job.text == label => Some(item.clip_rect),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label} header is visible"))
    };
    let date_header = header(&output, &label);
    let weekday_header = header(&output, &weekday);
    assert!(weekday_header.center().y < date_header.center().y);
    assert!((weekday_header.center().x - date_header.center().x).abs() < 1.0);

    let diamonds = |output: &egui::FullOutput| {
        output
            .shapes
            .iter()
            .filter_map(|item| match &item.shape {
                Shape::Path(path)
                    if path.closed
                        && path.points.len() == 4
                        && path.fill == accent
                        && (path.points[0].y + 4.0 - task.y).abs() < 3.0 =>
                {
                    Some(path.points[0].x)
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let daily = diamonds(&output);
    assert_eq!(daily.len(), 2);
    assert!(daily.iter().any(|&x| x < task.x));
    assert!(daily.iter().any(|&x| date_header.x_range().contains(x)));

    click_label(&mut app, &ctx, "Weeks");
    let weekly = frame(&mut app, &ctx, vec![]);
    let week_header = header(&weekly, &crate::locale::get().short_date(saturday));
    assert!(
        diamonds(&weekly)
            .iter()
            .any(|&x| week_header.x_range().contains(x))
    );
    assert!(!output.shapes.iter().any(|item| {
        matches!(&item.shape, Shape::Text(text) if text.galley.job.text == "Assign Resource")
    }));
}

#[test]
fn task_usage_columns_menu_toggles_summary_columns() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Task Usage");

    let visible = |output: &egui::FullOutput, label: &str| {
        output
            .shapes
            .iter()
            .any(|item| matches!(&item.shape, Shape::Text(text) if text.galley.job.text == label))
    };
    let initial = frame(&mut app, &ctx, vec![]);
    assert!(visible(&initial, "Work"));
    assert!(visible(&initial, "%"));
    assert!(visible(&initial, "Complete"));
    assert!(initial.shapes.iter().any(|item| {
        matches!(&item.shape, Shape::Text(text)
            if text.galley.job.text == "Complete" && item.clip_rect.width() <= 60.0)
    }));

    click_label(&mut app, &ctx, "Columns");
    click_label_at(&mut app, &ctx, "Work", 1);
    click_label(&mut app, &ctx, "% Complete");
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    let changed = frame(&mut app, &ctx, vec![]);
    assert!(!visible(&changed, "Work"));
    assert!(visible(&changed, "Actual"));
    assert!(visible(&changed, "Remaining"));
    assert!(!visible(&changed, "Complete"));

    right_click_label(&mut app, &ctx, "Actual");
    click_label(&mut app, &ctx, "Work");
    click_label_at(&mut app, &ctx, "Remaining", 1);
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    let changed = frame(&mut app, &ctx, vec![]);
    assert!(visible(&changed, "Work"));
    assert!(visible(&changed, "Actual"));
    assert!(!visible(&changed, "Remaining"));
    assert!(!visible(&changed, "Complete"));
    assert!(!app.dirty());
}

#[test]
fn task_usage_assigns_existing_resources_from_the_grid() {
    use jacaplan_core::{AssignmentAmount, Command, Resource, ResourceId, ResourceKind};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    let task = app.selected.unwrap();
    for name in ["Avery", "Braxton"] {
        assert!(app.command(Command::SaveResource(Resource::new(
            ResourceId(0),
            name,
            ResourceKind::Work,
        ))));
    }
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Task Usage");
    click_label(&mut app, &ctx, "Assign Resource");
    assert!(app.resource_view.table.active());
    frame(&mut app, &ctx, vec![Event::Text("avery".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![Event::Text("Braxton [50%]".into())]);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.error.is_none());
    let assignments = app.session.plan().assignment_settings(task).assignments;
    assert_eq!(assignments.len(), 2);
    assert_eq!(
        assignments[&ResourceId(1)],
        AssignmentAmount::WorkUnits(10_000)
    );
    assert_eq!(
        assignments[&ResourceId(2)],
        AssignmentAmount::WorkUnits(5_000)
    );
    let output = frame(&mut app, &ctx, vec![]);
    let row_y = |label: &str| {
        output
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(text) if text.galley.job.text == label => Some(text.pos.y),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label} is visible"))
    };
    assert!(row_y("Assign Resource") > row_y("Avery"));
    assert!(row_y("Assign Resource") > row_y("Braxton"));
}

#[test]
fn task_usage_edits_physical_progress_and_opens_earned_value() {
    use jacaplan_core::{Command, EarnedValueMethod, TaskId};
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let task = TaskId(2);
    app.view = ScheduleView::TaskUsage;
    app.select(task, false);
    assert!(app.command(Command::SetTaskEarnedValue {
        id: task,
        method: EarnedValueMethod::PhysicalPercentComplete,
        physical_percent_complete: Some(20),
    }));
    click_label(&mut app, &ctx, "Usage details…");
    click_label(&mut app, &ctx, "20%");
    frame(&mut app, &ctx, vec![Event::Text("35".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(
        app.session.plan().task_earned_value(task),
        (EarnedValueMethod::PhysicalPercentComplete, Some(35))
    );
    assert_eq!(app.session.schedule().rows[1].percent_complete, 0);
    click_label(&mut app, &ctx, "Earned value…");
    let output = frame(&mut app, &ctx, vec![]);
    assert!(app.earned_value.is_some());
    assert!(output.shapes.iter().any(|item| {
        matches!(&item.shape, Shape::Text(shape) if shape.galley.job.text == "PV / BCWS")
    }));
}

#[test]
fn resource_usage_border_insert_and_assignment_draft_respect_escape() {
    use jacaplan_core::{Command, Resource, ResourceId, ResourceKind};
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    for name in ["Crew", "Spare"] {
        assert!(app.command(Command::SaveResource(Resource::new(
            ResourceId(0),
            name,
            ResourceKind::Work,
        ))));
    }
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Resource usage");
    click_insert(&mut app, &ctx, "Spare · 0 assignments", false, 32.0);
    frame(&mut app, &ctx, vec![Event::Text("Second crew".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    let plan = app.session.plan();
    assert_eq!(
        plan.resource_sheet_view.resource_ids(plan),
        [ResourceId(1), ResourceId(3), ResourceId(2)]
    );
    click_label(&mut app, &ctx, "Gantt");
    app.open_assignments(TaskId(2));
    for _ in 0..6 {
        frame(&mut app, &ctx, vec![]);
    }
    click_label(&mut app, &ctx, "+ Assign resource");
    click_label(&mut app, &ctx, "Crew");
    click_insert(&mut app, &ctx, "Remove", true, 32.0);
    let output = frame(&mut app, &ctx, vec![]);
    assert!(
        output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.job.text == "Choose resource"))
    );
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.resource_view.dialog.is_some());
    click_insert(&mut app, &ctx, "Remove", false, 32.0);
    click_label(&mut app, &ctx, "Choose resource");
    click_label(&mut app, &ctx, "Spare");
    click_label(&mut app, &ctx, "Save changes");
    assert_eq!(
        app.session
            .plan()
            .assignment_settings(TaskId(2))
            .assignments
            .len(),
        2
    );
}

#[test]
fn resource_usage_toggles_assignments_only_on_the_arrow() {
    use jacaplan_core::{AssignmentAmount, Command, Resource, ResourceId, ResourceKind, TaskId};
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    for name in ["Crew", "Spare"] {
        assert!(app.command(Command::SaveResource(Resource::new(
            ResourceId(0),
            name,
            ResourceKind::Work,
        ))));
    }
    let id = TaskId(2);
    let mut settings = app.session.plan().assignment_settings(id);
    settings
        .assignments
        .insert(ResourceId(1), AssignmentAmount::WorkUnits(10_000));
    assert!(app.command(Command::SetTaskResources { id, settings }));
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Resource usage");

    let check = |app: &mut App, expanded: bool| {
        let out = frame(app, &ctx, vec![]);
        let label = |name: &str| {
            out.shapes.iter().find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.job.text == name => Some(t.pos + t.galley.size() * 0.5),
                _ => None,
            })
        };
        let arrow = |name: &str| {
            let y = label(name).unwrap().y;
            out.shapes.iter().find_map(|s| match &s.shape {
                Shape::Path(p)
                    if p.closed
                        && p.points.len() == 3
                        && p.fill == Palette::current(&ctx).muted
                        && (p.points[0].y - y).abs() < 6.0 =>
                {
                    Some(egui::Rect::from_points(&p.points))
                }
                _ => None,
            })
        };
        assert!(arrow("Spare · 0 assignments").is_none());
        let rect = arrow("Crew · 1 assignments").unwrap();
        assert_eq!(rect.width() > rect.height(), expanded, "arrow at {rect:?}");
        assert_eq!(label("Task A · Bench setup").is_some(), expanded);
        rect.center()
    };
    let toggle = |app: &mut App, pos| {
        frame(app, &ctx, vec![Event::PointerMoved(pos)]);
        frame(app, &ctx, vec![report_pointer_button(pos, true)]);
        frame(app, &ctx, vec![report_pointer_button(pos, false)]);
    };
    let down = check(&mut app, true);
    toggle(&mut app, down);
    let right = check(&mut app, false);
    toggle(&mut app, right);
    check(&mut app, true);
    click_label(&mut app, &ctx, "Crew · 1 assignments");
    click_label(&mut app, &ctx, "Crew · 1 assignments");
    check(&mut app, true);
}

#[test]
fn usage_cells_edit_period_work_in_the_task_and_resource_views() {
    use jacaplan_core::{AssignmentAmount, Command, Resource, ResourceId, ResourceKind, TaskId};
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let task = TaskId(2);
    let resource = ResourceId(1);
    let date = app.session.plan().start;
    assert!(app.command(Command::SaveResource(Resource::new(
        ResourceId(0),
        "Forecaster",
        ResourceKind::Work
    ))));
    let mut settings = app.session.plan().assignment_settings(task);
    settings
        .assignments
        .insert(resource, AssignmentAmount::WorkUnits(10_000));
    assert!(app.command(Command::SetTaskResources { id: task, settings }));
    app.select(task, true);
    let arrows = |app: &mut App, count| {
        for _ in 0..count {
            frame(app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
        }
    };
    let enter = |app: &mut App, value: &str| {
        frame(app, &ctx, vec![Event::Text(value.into())]);
        frame(app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
        assert!(app.error.is_none(), "{:?}", app.error);
    };
    let planned = |app: &App| {
        app.session.schedule().resources.assignments[&resource][0]
            .planned_regular_work(date, 1)
            .minutes()
    };
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Task Usage");
    click_label(&mut app, &ctx, "Scheduled work");
    click_label(&mut app, &ctx, "Planned regular work");
    click_label(&mut app, &ctx, "Forecaster");
    arrows(&mut app, 5);
    enter(&mut app, "321m");
    assert_eq!(planned(&app), 321);
    click_label(&mut app, &ctx, "Weeks");
    click_label(&mut app, &ctx, "Task total");
    arrows(&mut app, 5);
    enter(&mut app, "6h");
    assert_eq!(planned(&app), 360);

    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Resource usage");
    click_label(&mut app, &ctx, "Planned regular work");
    click_label(&mut app, &ctx, "Days");
    click_label(&mut app, &ctx, "Task A · Bench setup");
    arrows(&mut app, 8);
    enter(&mut app, "241m");
    assert_eq!(planned(&app), 241);
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(planned(&app), 360);
}

#[test]
fn usage_clipboard_preserves_multiple_work_periods_and_undoes_as_one_edit() {
    use jacaplan_core::{AssignmentAmount, Command, Resource, ResourceId, ResourceKind};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let task = TaskId(2);
    let resource = ResourceId(1);
    assert!(app.command(Command::SaveResource(Resource::new(
        ResourceId(0),
        "Clipboard crew",
        ResourceKind::Work,
    ))));
    let mut settings = app.session.plan().assignment_settings(task);
    settings
        .assignments
        .insert(resource, AssignmentAmount::WorkUnits(10_000));
    assert!(app.command(Command::SetTaskResources { id: task, settings }));
    let original = app.session.plan().clone();
    app.select(task, true);
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Task Usage");
    click_label(&mut app, &ctx, "Scheduled work");
    click_label(&mut app, &ctx, "Planned regular work");
    click_label(&mut app, &ctx, "Clipboard crew");
    for _ in 0..5 {
        frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
    }

    frame(
        &mut app,
        &ctx,
        vec![Event::Paste("3h\t0m\t0m\t0m\t2h\r\n".into())],
    );
    assert!(app.error.is_none(), "{:?}", app.error);
    let start = original.start;
    let tuesday = start.checked_add_days(chrono::Days::new(4)).unwrap();
    let assignment = &app.session.schedule().resources.assignments[&resource][0];
    assert_eq!(assignment.planned_regular_work(start, 1).minutes(), 180);
    assert_eq!(assignment.planned_regular_work(tuesday, 1).minutes(), 120);
    let updated = app.session.plan().clone();
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::SHIFT)]);
    }
    let output = frame(&mut app, &ctx, vec![Event::Copy]);
    assert!(
        output
            .platform_output
            .commands
            .iter()
            .any(|command| matches!(
                command, egui::OutputCommand::CopyText(text) if text == "3h\t\t\t\t2h"
            ))
    );
    frame(&mut app, &ctx, vec![Event::Paste("1h\tinvalid".into())]);
    assert!(app.error.is_some());
    assert_eq!(app.session.plan(), &updated);
    app.error = None;
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(app.session.plan(), &original);
}

#[test]
fn task_usage_edits_the_work_contour_directly() {
    use jacaplan_core::{
        AssignmentAmount, Command, Resource, ResourceId, ResourceKind, TaskId, WorkContour,
    };
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let task = TaskId(2);
    let resource = ResourceId(1);
    assert!(app.command(Command::SaveResource(Resource::new(
        ResourceId(0),
        "Contour worker",
        ResourceKind::Work
    ))));
    let mut settings = app.session.plan().assignment_settings(task);
    settings
        .assignments
        .insert(resource, AssignmentAmount::WorkUnits(10_000));
    assert!(app.command(Command::SetTaskResources { id: task, settings }));
    app.select(task, true);
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Task Usage");
    click_label(&mut app, &ctx, "Contour worker");
    click_label(&mut app, &ctx, "Usage details…");
    click_label(&mut app, &ctx, "Flat");
    frame(&mut app, &ctx, vec![Event::Text("Turtle".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    let settings = app.session.plan().assignment_settings(task);
    assert_eq!(
        settings.planning.assignments[&resource].contour,
        WorkContour::Turtle
    );
    assert_eq!(
        app.session.schedule().resources.assignments[&resource][0]
            .work
            .minutes(),
        480
    );
    assert_eq!(app.session.schedule().rows[1].duration.minutes(), 686);
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(app.session.schedule().rows[1].duration.minutes(), 480);
}

#[test]
fn task_usage_allows_editing_assignment_estimates() {
    use jacaplan_core::{
        AssignmentAmount, Command, FULL_UNITS, Resource, ResourceId, ResourceKind, TaskId,
        TaskResources,
    };
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    app.command(Command::SaveResource(Resource::new(
        ResourceId(0),
        "Bench technician",
        ResourceKind::Work,
    )));
    let mut settings = TaskResources::default();
    settings
        .assignments
        .insert(ResourceId(1), AssignmentAmount::WorkUnits(FULL_UNITS));
    app.command(Command::SetTaskResources {
        id: TaskId(2),
        settings,
    });
    app.view = ScheduleView::TaskUsage;
    let output = frame(&mut app, &ctx, vec![]);
    let pos = output
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(text) if text.galley.job.text == "Bench technician" => {
                Some(text.visual_bounding_rect().center())
            }
            _ => None,
        })
        .expect("the assignment is shown under the selected task");
    let click = |pressed| Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    frame(&mut app, &ctx, vec![Event::PointerMoved(pos), click(true)]);
    frame(&mut app, &ctx, vec![click(false)]);
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
    }
    frame(&mut app, &ctx, vec![Event::Text("2h".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(
        app.session.plan().resources.tasks[&TaskId(2)]
            .planning
            .assignments[&ResourceId(1)]
            .remaining
            .unwrap()
            .minutes(),
        120
    );
    assert_eq!(
        app.session.schedule().resources.assignments[&ResourceId(1)][0]
            .remaining_work
            .minutes(),
        120
    );

    let click_label = |app: &mut App, label: &str| {
        let output = frame(app, &ctx, vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(text) if text.galley.job.text == label => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .unwrap();
        let click = |pressed| Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        frame(app, &ctx, vec![Event::PointerMoved(pos), click(true)]);
        frame(app, &ctx, vec![click(false)]);
        for _ in 0..8 {
            frame(app, &ctx, vec![]);
        }
    };
    click_label(&mut app, "Scheduled work");
    click_label(&mut app, "Actual regular work");
    click_label(&mut app, "Bench technician");
    for _ in 0..5 {
        frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
    }
    frame(&mut app, &ctx, vec![Event::Text("1h".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    let posted = &app.session.schedule().resources.assignments[&ResourceId(1)][0];
    assert_eq!(posted.actual_work.minutes(), 60);
    assert_eq!(posted.remaining_work.minutes(), 120);
}

#[test]
fn graphical_indicators_render_without_replacing_task_and_resource_inputs() {
    use jacaplan_core::{
        Command, CustomFieldId, FieldDefinition, FieldIndicators, FieldKind, FieldScope,
        IndicatorIcon, IndicatorRule, IndicatorTest, Resource, ResourceId, ResourceKind, TaskId,
    };
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    app.board_layout.view.columns = [
        false, true, false, false, false, false, false, false, false, false,
    ];
    app.board_layout.refresh_view();
    click_label(&mut app, &ctx, "Columns");
    click_label(&mut app, &ctx, "Custom fields…");
    click_label(&mut app, &ctx, "Field name");
    frame(&mut app, &ctx, vec![Event::Text("Risk".into())]);
    click_label(&mut app, &ctx, "Graphical indicators…");
    click_label(&mut app, &ctx, "Show indicators in cells");
    click_label(&mut app, &ctx, "Add rule");
    click_label(&mut app, &ctx, "Value or [Field]");
    frame(&mut app, &ctx, vec![Event::Text("Late".into())]);
    click_label(&mut app, &ctx, "● Green circle");
    click_label(&mut app, &ctx, "■ Red square");
    click_label(&mut app, &ctx, "Back to field");
    click_label(&mut app, &ctx, "Save field");
    app.paste_gantt((1, jacaplan_core::GANTT_COLUMNS), "Late");
    let field = CustomFieldId::slot(FieldScope::Task, FieldKind::Text, 1).unwrap();
    assert_eq!(
        app.cell_text(TaskId(2), crate::Column::Custom(field)),
        "Late"
    );
    let output = frame(&mut app, &ctx, vec![]);
    assert!(output.shapes.iter().any(|shape| {
        matches!(&shape.shape, Shape::Text(text) if text.galley.job.text == "■")
    }));
    assert!(!output.shapes.iter().any(|shape| {
        matches!(&shape.shape, Shape::Text(text) if text.galley.job.text == "Late")
    }));
    app.start_edit(TaskId(2), crate::Column::Custom(field));
    let output = frame(&mut app, &ctx, vec![]);
    assert!(output.shapes.iter().any(|shape| {
        matches!(&shape.shape, Shape::Text(text) if text.galley.job.text == "Late")
    }));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);

    assert!(app.command(Command::SaveResource(Resource::new(
        ResourceId(0),
        "Crew",
        ResourceKind::Work
    ))));
    let field = CustomFieldId::slot(FieldScope::Resource, FieldKind::Text, 1).unwrap();
    assert!(app.command(Command::SaveCustomField {
        field,
        definition: Some(FieldDefinition {
            name: "Status".into(),
            indicators: Some(FieldIndicators {
                tasks: vec![IndicatorRule {
                    test: IndicatorTest::AnyValue,
                    icon: IndicatorIcon::BlueDiamond,
                    values: Vec::new()
                }],
                ..Default::default()
            }),
            ..Default::default()
        })
    }));
    click_label(&mut app, &ctx, "Resources");
    let output = frame(&mut app, &ctx, vec![]);
    assert!(
        output
            .shapes
            .iter()
            .any(|shape| matches!(&shape.shape, Shape::Text(text) if text.galley.job.text == "◆"))
    );
}

#[test]
fn resource_sheet_bulk_paste_validates_all_rows_and_undoes_together() {
    use jacaplan_core::ResourceKind;
    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    app.view = ScheduleView::Resources;
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![key(Key::Insert, Modifiers::NONE)]);
    frame(
        &mut app,
        &ctx,
        vec![Event::Paste(
            "Welder\tWork\tWorkshop\t\t100%\t50.00\nWire\tMaterial\tStores\tkg\t\t3.25".into(),
        )],
    );
    let saved = app.session.plan().clone();
    let resources: Vec<_> = saved.resources.pool.values().collect();
    assert_eq!(resources.len(), 2);
    assert_eq!(resources[0].standard_rate, 5000);
    assert_eq!(resources[1].kind, ResourceKind::Material);
    assert_eq!(resources[1].material_label, "kg");
    app.resource_view.table.reset_selection();
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::SHIFT)]);
    let copied = frame(&mut app, &ctx, vec![Event::Copy]);
    assert!(
        copied
            .platform_output
            .commands
            .iter()
            .any(|command| matches!(command,
        egui::OutputCommand::CopyText(text) if text == "Welder\nWire"))
    );
    frame(&mut app, &ctx, vec![Event::Paste("Changed\n".into())]);
    assert_eq!(
        app.session
            .plan()
            .resources
            .pool
            .values()
            .next()
            .unwrap()
            .name,
        "Changed"
    );
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(app.session.plan(), &saved);
    frame(
        &mut app,
        &ctx,
        vec![Event::Paste("Side effect\tWork\nBad\tUnknown kind".into())],
    );
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("Resource row 2"))
    );
    assert_eq!(app.session.plan(), &saved);
    app.error = None;
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert!(app.session.plan().resources.pool.is_empty());
}

#[test]
fn task_usage_edits_fixed_costs_in_the_grid() {
    use jacaplan_core::{Accrual, Command, FixedCost, TaskId};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let task = TaskId(2);
    assert!(app.command(Command::SetFixedCost {
        task,
        cost: FixedCost {
            cents: 7_500,
            accrual: Accrual::Start
        },
    }));
    assert!(app.command(Command::SetFixedCost {
        task: TaskId(0),
        cost: FixedCost {
            cents: 1_000,
            accrual: Accrual::Prorated
        },
    }));
    assert!(app.command(Command::SetFixedCost {
        task: TaskId(1),
        cost: FixedCost {
            cents: 200,
            accrual: Accrual::Prorated
        },
    }));
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Task Usage");
    click_label(&mut app, &ctx, "Scheduled work");
    click_label(&mut app, &ctx, "Fixed cost");
    click_label(&mut app, &ctx, "USD 75.00");
    frame(&mut app, &ctx, vec![key(Key::F2, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![Event::Text("123.45".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.error.is_none());
    assert_eq!(app.session.plan().fixed_cost(task).cents, 12_345);
    assert_eq!(app.session.schedule().resources.total_cost, 13_545);
}

#[test]
fn usage_tables_edit_the_actual_cost_of_a_completed_assignment() {
    use jacaplan_core::{
        ActualWork, AssignmentAmount, AssignmentProgress, Command, Resource, ResourceId,
        ResourceKind, TaskId, TaskProgressEdit, TaskResources,
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let task = TaskId(2);
    let resource = ResourceId(1);
    let start = app.session.plan().start;
    let mut worker = Resource::new(ResourceId(0), "Technician", ResourceKind::Work);
    worker.standard_rate = 1_000;
    assert!(app.command(Command::SaveResource(worker)));
    let mut settings = TaskResources::default();
    settings
        .assignments
        .insert(resource, AssignmentAmount::WorkUnits(10_000));
    settings.planning.assignments.insert(
        resource,
        AssignmentProgress {
            actual: [(
                start,
                ActualWork {
                    regular: "8h".parse().unwrap(),
                    ..Default::default()
                },
            )]
            .into(),
            ..Default::default()
        },
    );
    assert!(app.command(Command::SetTaskResources { id: task, settings }));
    assert!(app.command(Command::SetTaskProgress {
        id: task,
        edit: TaskProgressEdit::Percent(Some(100))
    }));
    assert_eq!(app.session.schedule().resources.actual_cost, 8_000);
    app.select(task, true);
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Task Usage");
    click_label(&mut app, &ctx, "Scheduled work");
    click_label(&mut app, &ctx, "Actual cost");
    click_label(&mut app, &ctx, "Technician");
    click_label(&mut app, &ctx, "USD 80.00");
    frame(&mut app, &ctx, vec![key(Key::F2, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![Event::Text("123.45".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.error.is_none());
    assert_eq!(app.session.schedule().resources.actual_cost, 12_345);

    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Resource usage");
    click_label(&mut app, &ctx, "Actual cost");
    let task_label = app.session.plan().tasks[app.session.plan().index(task).unwrap()]
        .name
        .clone();
    click_label(&mut app, &ctx, &task_label);
    for _ in 0..8 {
        frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
    }
    frame(&mut app, &ctx, vec![key(Key::F2, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![key(Key::Backspace, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.error.is_none());
    assert_eq!(app.session.schedule().resources.actual_cost, 8_000);
}

#[test]
fn task_usage_edits_a_dated_actual_cost_directly_in_the_table() {
    use jacaplan_core::{
        AssignmentActualCosts, AssignmentAmount, Command, Resource, ResourceId, ResourceKind,
        TaskId, TaskResources,
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let task = TaskId(2);
    let resource = ResourceId(1);
    assert!(app.command(Command::SaveResource(Resource::new(
        ResourceId(0),
        "Technician",
        ResourceKind::Work
    ))));
    assert!(app.command(Command::SetTaskResources {
        id: task,
        settings: TaskResources {
            assignments: [(resource, AssignmentAmount::WorkUnits(10_000))].into(),
            ..Default::default()
        },
    }));
    app.select(task, true);
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Task Usage");
    click_label(&mut app, &ctx, "Scheduled work");
    click_label(&mut app, &ctx, "Actual cost");
    click_label(&mut app, &ctx, "Manual actual costs");
    assert!(app.session.plan().resources.manual_actual_costs);

    let date = app.session.plan().start;
    assert!(app.command(Command::SetAssignmentActualCosts {
        task,
        resource,
        costs: Some(AssignmentActualCosts {
            by_date: [(date, 7_500), (date.succ_opt().unwrap(), 1_000)].into(),
            ..Default::default()
        }),
    }));
    click_label(&mut app, &ctx, "Technician");
    for _ in 0..5 {
        frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
    }
    frame(&mut app, &ctx, vec![key(Key::F2, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![Event::Text("91.30".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.error.is_none());
    assert_eq!(app.session.schedule().resources.actual_cost, 10_130);
    assert_eq!(
        app.session.schedule().resources.assignments[&resource][0].daily[&date].actual_cost,
        9_130
    );
}

#[test]
fn baseline_work_and_cost_are_visible_in_resource_and_task_usage() {
    use jacaplan_core::{
        AssignmentAmount, Command, Resource, ResourceId, ResourceKind, TaskId, TaskResources,
        procurement::{Details, Edit},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let task = TaskId(2);
    let resource = ResourceId(1);
    let mut crew = Resource::new(ResourceId(0), "Baseline crew", ResourceKind::Work);
    crew.standard_rate = 1000;
    assert!(app.command(Command::Procurement(Edit::Add {
        after: None,
        details: Details {
            name: "Shared component".into(),
            part_number: String::new(),
            supplier: String::new(),
            quantity: 2,
            price_cents: 600,
            price_estimated: false,
            planned_date: None,
            ordered_date: None,
            received_date: None,
            lead_time: "0d".parse().unwrap(),
            predecessors: Default::default(),
            required_by: [TaskId(3), TaskId(5)].into(),
        },
    })));
    assert!(app.command(Command::SaveResource(crew)));
    assert!(app.command(Command::SetTaskResources {
        id: task,
        settings: TaskResources {
            assignments: [(resource, AssignmentAmount::WorkUnits(10_000))].into(),
            ..Default::default()
        },
    }));
    assert!(app.command(Command::CaptureBaselineSlot {
        slot: 4,
        saved_on: app.session.plan().start
    }));
    assert!(app.command(Command::Edit {
        id: task,
        name: "Task A · Bench setup".into(),
        duration: "4h".parse().unwrap(),
        predecessors: vec![],
    }));
    let original = app.session.plan().clone();
    let click = |app: &mut App, label| click_label(app, &ctx, label);
    let shown = |output: &egui::FullOutput, text: &str| {
        output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Text(shape) if shape.galley.job.text == text))
    };
    click(&mut app, "Resources");
    click(&mut app, "Resource usage");
    click(&mut app, "Baseline work");
    let output = frame(&mut app, &ctx, vec![]);
    assert!(shown(&output, "Baseline 4"));
    assert!(shown(&output, "Resource total"));
    assert!(shown(&output, "−4h"));
    click(&mut app, "Task Usage");
    click(&mut app, "Scheduled work");
    click(&mut app, "Baseline cost");
    let output = frame(&mut app, &ctx, vec![]);
    assert!(shown(&output, "Baseline crew"));
    assert!(shown(&output, "Task total"));
    assert!(shown(&output, "Project total"));
    assert!(shown(&output, "USD 92.00"));
    assert!(shown(&output, "USD 52.00"));
    assert!(shown(&output, "USD 12.00"));
    assert!(shown(&output, "2026-01-09 17:00"));
    assert!(shown(&output, "−USD 40.00"));
    assert_eq!(app.session.plan(), &original);
}

#[test]
fn resource_table_header_and_cells_scroll_horizontally_together() {
    use jacaplan_core::{Command, Resource, ResourceId, ResourceKind};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    app.view = ScheduleView::Resources;
    app.command(Command::SaveResource(Resource::new(
        ResourceId(0),
        "Workshop crew",
        ResourceKind::Work,
    )));
    let render = |app: &mut App, events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(820.0, 690.0),
                )),
                events,
                ..Default::default()
            },
            |ctx| app.draw(ctx, None),
        )
    };
    let x = |output: &egui::FullOutput, label: &str| {
        output
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(text) if text.galley.job.text == label => Some(text.pos.x),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label} should be rendered"))
    };
    render(&mut app, vec![]);
    let before = render(&mut app, vec![]);
    render(
        &mut app,
        vec![
            Event::PointerMoved(egui::pos2(410.0, 260.0)),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(-24.0, 0.0),
                modifiers: Modifiers::NONE,
            },
        ],
    );
    for _ in 0..10 {
        render(&mut app, vec![]);
    }
    let after = render(&mut app, vec![]);
    let header_delta = x(&after, "Max units") - x(&before, "Max units");
    let value_delta = x(&after, "100.00%") - x(&before, "100.00%");
    assert!(header_delta < -15.0);
    assert!((header_delta - value_delta).abs() < 1.0);
}

#[test]
fn resource_workflows_are_reachable_from_the_schedule_toolbar() {
    use jacaplan_core::{
        ActualWork, AssignmentAmount, AssignmentProgress, Command, ResourceId, ResourceKind,
        TaskResources,
    };

    let mut app = crate::tests::example_app();
    let ctx = Context::default();
    configure(&ctx);
    let click = |app: &mut App, label: &str| {
        let output = frame(app, &ctx, vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(shape) if shape.galley.job.text == label => {
                    Some(shape.pos + shape.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("toolbar action is visible");
        let button = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(app, &ctx, vec![Event::PointerMoved(pos), button(true)]);
        frame(app, &ctx, vec![button(false)]);
        for _ in 0..12 {
            frame(app, &ctx, vec![]);
        }
        frame(app, &ctx, vec![])
    };

    let assert_column = |output: &egui::FullOutput, heading: &str, value: &str| {
        let positions = |text: &str| {
            output
                .shapes
                .iter()
                .filter_map(|item| match &item.shape {
                    Shape::Text(shape) if shape.galley.job.text == text => Some(shape.pos.x),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let heading_positions = positions(heading);
        let value_positions = positions(value);
        assert!(
            heading_positions.iter().any(|left| value_positions
                .iter()
                .any(|right| (left - right).abs() <= 8.0)),
            "{heading} at {heading_positions:?} should align with {value} at {value_positions:?}"
        );
    };

    click(&mut app, "Resources");
    assert!(app.session.plan().resources.pool.is_empty());
    click(&mut app, "New resource name");
    frame(&mut app, &ctx, vec![Event::Text("Crew A".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(
        app.session.plan().resources.pool[&ResourceId(1)].name,
        "Crew A"
    );
    assert_eq!(
        app.session.plan().resources.pool[&ResourceId(1)].kind,
        ResourceKind::Work
    );
    let output = frame(&mut app, &ctx, vec![]);
    assert!(output.shapes.iter().any(|item| matches!(&item.shape,
        Shape::Text(shape) if shape.galley.job.text == "New resource name"
    )));
    frame(&mut app, &ctx, vec![key(Key::Insert, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![Event::Text("Crew C".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.session.plan().resources.pool.len(), 2);
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(app.session.plan().resources.pool.len(), 1);
    click(&mut app, "Gantt");
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::ALT)]);
    click(&mut app, "Assignments");
    click(&mut app, "Assign resources");
    assert!(matches!(
        app.resource_view.dialog,
        Some(crate::resources::ResourceDialog::Assign(_))
    ));
    let output = click(&mut app, "Task calendar, priority and progress");
    assert!(output.shapes.iter().any(|item| matches!(&item.shape,
        Shape::Text(shape) if shape.galley.job.text == "Percent complete"
    )));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.resource_view.dialog.is_none());

    let output = click(&mut app, "Resources");
    assert!(app.view == ScheduleView::Resources);
    assert!(output.shapes.iter().any(|item| matches!(&item.shape,
        Shape::Text(shape) if shape.galley.job.text == "Crew A"
    )));
    assert_column(&output, "Name", "Crew A");
    assert_column(&output, "Type", "Work");
    assert_column(&output, "Max units", "100.00%");
    let id = ResourceId(1);
    click(&mut app, "Crew A");
    frame(&mut app, &ctx, vec![key(Key::F2, Modifiers::NONE)]);
    let editing = frame(&mut app, &ctx, vec![]);
    assert!(app.resource_view.table.active());
    assert_column(&editing, "Name", "Crew A");
    assert_column(&editing, "Max units", "100.00%");
    frame(&mut app, &ctx, vec![Event::Text("Crew B".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.session.plan().resources.pool[&id].name, "Crew B");
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(app.session.plan().resources.pool[&id].name, "Crew A");

    click(&mut app, "Crew A");
    frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![Event::Text("Fabrication".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.session.plan().resources.pool[&id].group, "Fabrication");

    click(&mut app, "100.00%");
    frame(&mut app, &ctx, vec![Event::Text("50%".into())]);
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert_eq!(app.session.plan().resources.pool[&id].max_units, 10_000);

    let task = crate::TaskId(2);
    app.command(Command::SetTaskResources {
        id: task,
        settings: TaskResources {
            assignments: [(id, AssignmentAmount::WorkUnits(10_000))].into(),
            ..Default::default()
        },
    });
    let output = click(&mut app, "Resource usage");
    assert!(output.shapes.iter().any(|item| matches!(&item.shape,
        Shape::Text(shape) if shape.galley.job.text.contains("Crew A") && shape.galley.job.text.contains("assignments")
    )));
    assert_column(&output, "Assignment", "100.00%");
    assert_column(&output, "Remaining work", "1d");
    click(&mut app, "100.00%");
    frame(&mut app, &ctx, vec![Event::Text("50%".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(
        app.session.plan().resources.tasks[&task].assignments[&id],
        AssignmentAmount::WorkUnits(5_000)
    );
    assert_eq!(
        app.session.schedule().resources.assignments[&id][0]
            .work
            .minutes(),
        240
    );
    let day = app.session.plan().start;
    let mut settings = app.session.plan().resources.tasks[&task].clone();
    settings.planning.assignments.insert(
        id,
        AssignmentProgress {
            remaining: Some(WorkDuration::from_minutes(180)),
            actual: [(
                day,
                ActualWork {
                    regular: WorkDuration::from_minutes(120),
                    overtime: WorkDuration::ZERO,
                },
            )]
            .into(),
            ..Default::default()
        },
    );
    app.command(Command::SetTaskResources { id: task, settings });
    click(&mut app, "Actual regular work");
    click(&mut app, "2h");
    frame(&mut app, &ctx, vec![Event::Text("1h".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    let actual = app.session.plan().resources.tasks[&task]
        .planning
        .assignments[&id]
        .actual[&day];
    assert_eq!(actual.regular.minutes(), 60);
    let output = click(&mut app, "Leveling");
    assert!(output.shapes.iter().any(|item| matches!(&item.shape,
        Shape::Text(shape) if shape.galley.job.text == "Choose tasks"
    )));
    click(&mut app, "Choose tasks");
    click(&mut app, "Preview leveling");
    assert!(!app.session.plan().resources.leveled);
    click(&mut app, "Apply leveling");
    assert!(app.session.plan().resources.leveled);
    click(&mut app, "Planning");
    let output = click(&mut app, "Base calendars");
    assert!(output.shapes.iter().any(|item| matches!(&item.shape,
        Shape::Text(shape) if shape.galley.job.text == "Project calendar"
    )));
}

#[test]
fn configure_project_combines_currency_and_status_and_leveling_can_be_cleared_without_preview() {
    use jacaplan_core::{Command, StatusReschedule};
    let mut app = example_app();
    let ctx = Context::default();
    configure(&ctx);
    assert!(app.command(Command::SetStatus {
        date: Some("2026-01-13".parse().unwrap()),
        reschedule: StatusReschedule::KeepSchedule
    }));
    let original = app.session.plan().clone();
    crate::tests::open_project_menu(&mut app, &ctx);
    click_label(&mut app, &ctx, "Configure Project");
    for (label, value) in [("USD", "aud"), ("2026-01-13", "2026-01-14")] {
        click_label(&mut app, &ctx, label);
        frame(
            &mut app,
            &ctx,
            vec![key(Key::A, Modifiers::COMMAND), Event::Text(value.into())],
        );
    }
    click_label(&mut app, &ctx, "Apply changes");
    let resources = &app.session.plan().resources;
    assert_eq!(resources.currency, "AUD", "{:?}", app.error);
    assert_eq!(resources.status_date, Some("2026-01-14".parse().unwrap()));
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan(), &original);
    assert!(app.command(Command::LevelResources(true)));
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Leveling");
    click_label(&mut app, &ctx, "Clear leveling");
    assert!(!app.session.plan().has_leveling());
    assert!(app.resource_view.dialog.is_none());
    assert!(app.command(Command::Undo));
    assert!(app.session.plan().has_leveling());
}

#[test]
fn resource_fill_down_reads_the_sorted_source() {
    use jacaplan_core::{Command, SheetField, SheetSort, SheetView};
    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    app.view = ScheduleView::Resources;
    app.paste_resource_sheet(
        (0, 0),
        "Zoe\tWork\tZulu\nAlex\tWork\tAlpha\nBea\tWork\tBravo",
    );
    let rules = SheetView {
        sort: vec![SheetSort {
            field: SheetField::Name,
            descending: false,
        }],
        ..Default::default()
    };
    assert!(app.command(Command::SetResourceSheetView(rules)));
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    let before = app.session.plan().clone();
    click_label(&mut app, &ctx, "Alpha");
    frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::SHIFT)]);
    frame(&mut app, &ctx, vec![key(Key::D, Modifiers::COMMAND)]);
    assert_eq!(
        app.session.plan().resources.pool[&jacaplan_core::ResourceId(3)].group,
        "Alpha"
    );
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan(), &before);
}

fn collapsed_resource_sheet() -> (App, Context) {
    use jacaplan_core::{Command, SheetField, SheetView};
    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    app.view = ScheduleView::Resources;
    app.paste_resource_sheet(
        (0, 0),
        "Zoe\tWork\tAlpha\nAlex\tWork\tBravo\nBea\tWork\tBravo",
    );
    assert!(app.command(Command::SetResourceSheetView(SheetView {
        group: Some(SheetField::ResourceGroup),
        ..Default::default()
    })));
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    click_label(&mut app, &ctx, "▾ Alpha");
    let output = frame(&mut app, &ctx, vec![]);
    assert!(
        !output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.job.text=="Zoe"))
    );
    click_label(&mut app, &ctx, "Alex");
    (app, ctx)
}

#[test]
fn collapsed_resource_rows_are_skipped_by_paste() {
    let (mut app, ctx) = collapsed_resource_sheet();
    let before = app.session.plan().clone();
    frame(&mut app, &ctx, vec![Event::Paste("Renamed\nNext".into())]);
    assert_eq!(
        app.session
            .plan()
            .resources
            .pool
            .values()
            .map(|r| r.name.as_str())
            .collect::<Vec<_>>(),
        ["Zoe", "Renamed", "Next"]
    );
    assert!(app.command(crate::Command::Undo));
    assert_eq!(app.session.plan(), &before);
}

#[test]
fn collapsed_resource_rows_are_skipped_by_delete() {
    let (mut app, ctx) = collapsed_resource_sheet();
    frame(&mut app, &ctx, vec![key(Key::Delete, Modifiers::NONE)]);
    assert!(
        matches!(&app.resource_view.dialog, Some(crate::resources::ResourceDialog::Delete(ids)) if ids == &[jacaplan_core::ResourceId(2)])
    );
}

fn large_resource_usage_grid() -> (App, Context, jacaplan_core::ResourceId) {
    use jacaplan_core::{
        AssignmentAmount, FULL_UNITS, Plan, Resource, ResourceId, ResourceKind, Session, Task,
    };

    let mut plan = Plan::new("Grid", "2026-01-01".parse().unwrap());
    let worker = ResourceId(1);
    plan.resources
        .pool
        .insert(worker, Resource::new(worker, "Crew", ResourceKind::Work));
    plan.resources.next_id = 2;
    for i in 1..=100 {
        let id = TaskId(i);
        plan.tasks.push(Task {
            id,
            name: format!("Task {i}"),
            depth: 0,
            duration: WorkDuration::DAY,
            duration_basis: Default::default(),
            predecessors: if i == 1 { vec![] } else { vec![TaskId(i - 1)] },
        });
        plan.resources
            .tasks
            .entry(id)
            .or_default()
            .assignments
            .insert(worker, AssignmentAmount::WorkUnits(FULL_UNITS));
    }
    plan.next_id = 101;
    let total = format!(
        "{} total",
        WorkDuration::from_minutes(100 * WorkDuration::DAY.minutes())
            .display_with_units(plan.work_time_units)
    );
    let mut app = App::from_session(Session::new(plan).unwrap());
    let ctx = Context::default();
    configure(&ctx);
    app.view = ScheduleView::Resources;
    app.resource_view.page = crate::resources::ResourcePage::Usage;
    app.usage_range.scale = crate::usage_range::Scale::Hours;
    frame(&mut app, &ctx, vec![]);
    let out = frame(&mut app, &ctx, vec![]);
    assert!(
        out.shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.job.text == total))
    );
    assert!(app.resource_view.table.rendered_cells() < 1000);
    (app, ctx, worker)
}

#[test]
fn resource_usage_large_grid_keeps_the_active_editor_when_scrolled_away() {
    use jacaplan_core::{AssignmentAmount, FULL_UNITS};

    let (mut app, ctx, worker) = large_resource_usage_grid();
    click_label(&mut app, &ctx, "Task 1");
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
    }
    frame(&mut app, &ctx, vec![key(Key::F2, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![Event::Text("75%".into())]);
    let focus = ctx.memory(|m| m.focused()).unwrap();
    for dy in [-1600.0, 1600.0] {
        frame(
            &mut app,
            &ctx,
            vec![
                Event::PointerMoved(egui::pos2(410.0, 350.0)),
                Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, dy),
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        for _ in 0..18 {
            frame(&mut app, &ctx, vec![]);
        }
        let out = frame(&mut app, &ctx, vec![]);
        let first_visible = out
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, Shape::Text(t) if t.galley.job.text == "Task 1"));
        assert_eq!(first_visible, dy > 0.0);
        assert!(app.resource_view.table.editing());
        assert_eq!(ctx.memory(|m| m.focused()), Some(focus));
    }
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    let tasks = &app.session.plan().resources.tasks;
    assert_eq!(
        tasks[&TaskId(1)].assignments[&worker],
        AssignmentAmount::WorkUnits(7500)
    );
    assert_eq!(
        tasks[&TaskId(2)].assignments[&worker],
        AssignmentAmount::WorkUnits(FULL_UNITS)
    );
}

#[test]
fn resource_usage_large_grid_copies_and_edits_offscreen_bookings() {
    use jacaplan_core::{AssignmentAmount, FULL_UNITS};

    let (mut app, ctx, worker) = large_resource_usage_grid();
    click_label(&mut app, &ctx, "Task 1");
    assert_eq!(app.resource_view.selected, Some(worker));
    for _ in 0..36 {
        frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::SHIFT)]);
    }
    let out = frame(&mut app, &ctx, vec![Event::Copy]);
    let expected = (1..=37)
        .map(|i| format!("Task {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    let copied = out
        .platform_output
        .commands
        .iter()
        .find_map(|cmd| match cmd {
            egui::OutputCommand::CopyText(text) => Some(text),
            _ => None,
        });
    assert_eq!(copied, Some(&expected));

    // Paste from the active booking into rows beyond the viewport.
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
    }
    frame(
        &mut app,
        &ctx,
        vec![Event::Paste(vec!["50%"; 40].join("\n"))],
    );
    assert!(app.error.is_none(), "{:?}", app.error);
    let units = |app: &App, i| app.session.plan().resources.tasks[&TaskId(i)].assignments[&worker];
    assert_eq!(units(&app, 36), AssignmentAmount::WorkUnits(FULL_UNITS));
    for i in 37..=76 {
        assert_eq!(
            units(&app, i),
            AssignmentAmount::WorkUnits(FULL_UNITS / 2),
            "Task {i}"
        );
    }
    assert_eq!(units(&app, 77), AssignmentAmount::WorkUnits(FULL_UNITS));
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(units(&app, 76), AssignmentAmount::WorkUnits(FULL_UNITS));
    assert!(app.resource_view.table.rendered_cells() < 1000);
}

#[test]
fn task_usage_large_grid_keeps_offscreen_selection_and_limits_rendered_cells() {
    use jacaplan_core::{Plan, Session, Task};
    use std::time::Instant;

    for n in [100, 500, 2500] {
        let mut plan = Plan::new("Grid", "2026-01-01".parse().unwrap());
        for i in 1..=n {
            plan.tasks.push(Task {
                id: TaskId(i),
                name: format!("Task {i}"),
                depth: 0,
                duration: WorkDuration::DAY,
                duration_basis: Default::default(),
                predecessors: vec![],
            });
        }
        plan.next_id = n + 1;
        let mut app = App::from_session(Session::new(plan).unwrap());
        let ctx = Context::default();
        configure(&ctx);
        for (name, view) in [
            ("Gantt", ScheduleView::Gantt),
            ("Task Usage", ScheduleView::TaskUsage),
        ] {
            app.view = view;
            for _ in 0..2 {
                frame(&mut app, &ctx, vec![]);
            }
            let mut times = Vec::new();
            for _ in 0..7 {
                let now = Instant::now();
                let out = frame(&mut app, &ctx, vec![]);
                times.push(now.elapsed());
                assert!(!out.shapes.is_empty());
            }
            times.sort();
            println!("{name}, {n} tasks, median frame {:?}", times[3]);
        }
        assert!(app.resource_view.table.rendered_cells() < 500);
        if n == 2500 {
            click_label(&mut app, &ctx, "Scheduled work");
            click_label(&mut app, &ctx, "Fixed cost");
            click_label(&mut app, &ctx, "Task 1");
            frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
            assert!(app.resource_view.table.rendered_cells() < 500);
            let column = (1..=45)
                .map(|i| format!("{i}.50"))
                .collect::<Vec<_>>()
                .join("\n");
            frame(&mut app, &ctx, vec![Event::Paste(column)]);
            assert!(app.error.is_none(), "{:?}", app.error);
            for id in 1..=45 {
                assert_eq!(
                    app.session.plan().fixed_cost(TaskId(id)).cents,
                    u64::from(id) * 100 + 50
                );
            }
            assert_eq!(app.session.plan().fixed_cost(TaskId(46)).cents, 0);
            assert_eq!(app.session.plan().fixed_cost(TaskId(0)).cents, 0);
            frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
            assert_eq!(app.session.schedule().resources.total_cost, 0);
        }
        if n == 100 {
            click_label(&mut app, &ctx, "Task 2");
            for _ in 0..36 {
                frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::SHIFT)]);
            }
            let out = frame(&mut app, &ctx, vec![Event::Copy]);
            let copied = out
                .platform_output
                .commands
                .iter()
                .find_map(|cmd| match cmd {
                    egui::OutputCommand::CopyText(text) => Some(text),
                    _ => None,
                })
                .unwrap();
            let names = copied
                .lines()
                .filter(|s| s.starts_with("Task "))
                .collect::<Vec<_>>();
            assert!(names.len() >= 35, "{copied}");
            for (i, name) in names.iter().enumerate() {
                assert_eq!(*name, format!("Task {}", i + 2));
            }
        }
    }
}
