use super::*;
use crate::Column;
use jacaplan_core::{AssignmentAmount, Command, Resource, ResourceId, ResourceKind};

fn setup() -> (App, Context) {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    for name in ["Zoe Smith", "Alex", "Alexis", "Smith, Sam", "Avery"] {
        assert!(app.command(Command::SaveResource(Resource::new(
            ResourceId(0),
            name,
            ResourceKind::Work
        ))));
    }
    (app, ctx)
}

fn type_text(app: &mut App, ctx: &Context, text: &str) -> egui::FullOutput {
    frame(app, ctx, vec![Event::Text(text.into())]);
    frame(app, ctx, vec![])
}

fn press(app: &mut App, ctx: &Context, k: Key) {
    frame(app, ctx, vec![key(k, Modifiers::NONE)]);
}

fn visible(output: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
    output.shapes.iter().find_map(|s| match &s.shape {
        Shape::Text(t)
            if t.galley.text() == label
                && s.clip_rect.contains(t.visual_bounding_rect().center()) =>
        {
            Some(t.visual_bounding_rect().center())
        }
        _ => None,
    })
}

#[test]
fn gantt_filters_and_completes_just_one_name_keeping_amounts() {
    let (mut app, ctx) = setup();
    let task = TaskId(2);
    assert!(app.start_edit(task, Column::Resources));
    frame(&mut app, &ctx, vec![]);
    let out = type_text(&mut app, &ctx, "Zoe Smith [25%]; al [50%]");
    assert!(visible(&out, "Alex").is_some());
    assert!(visible(&out, "Alexis").is_some());
    assert!(visible(&out, "Avery").is_none());
    press(&mut app, &ctx, Key::ArrowDown);
    assert_eq!(app.edit.as_ref().unwrap().text, "Zoe Smith [25%]; al [50%]");
    press(&mut app, &ctx, Key::Enter);
    assert!(app.error.is_none(), "{:?}", app.error);
    assert_eq!(
        app.session.plan().assignment_settings(task).assignments,
        [
            (ResourceId(1), AssignmentAmount::WorkUnits(2500)),
            (ResourceId(3), AssignmentAmount::WorkUnits(5000))
        ]
        .into()
    );
    assert!(!egui::Popup::is_any_open(&ctx));
    assert!(app.start_edit(task, Column::Resources));
    frame(&mut app, &ctx, vec![]);
    press(&mut app, &ctx, Key::Backspace);
    press(&mut app, &ctx, Key::Enter);
    assert!(
        app.session
            .plan()
            .assignment_settings(task)
            .assignments
            .is_empty()
    );
}

#[test]
fn task_usage_picks_the_top_match_then_filters_out_existing_assignments() {
    let (mut app, ctx) = setup();
    let task = TaskId(2);
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Task Usage");
    click_label(&mut app, &ctx, "Assign Resource");
    let output = type_text(&mut app, &ctx, "smi");
    assert!(visible(&output, "Smith, Sam").unwrap().y < visible(&output, "Zoe Smith").unwrap().y);
    press(&mut app, &ctx, Key::Enter);
    assert!(
        app.session
            .plan()
            .assignment_settings(task)
            .assignments
            .contains_key(&ResourceId(4)),
        "{:?}",
        app.error
    );
    frame(&mut app, &ctx, vec![]);
    let out = type_text(&mut app, &ctx, "al");
    assert!(visible(&out, "Alexis").is_some());
    click_label(&mut app, &ctx, "Alexis");
    assert!(
        app.session
            .plan()
            .assignment_settings(task)
            .assignments
            .contains_key(&ResourceId(3)),
        "{:?}",
        app.error
    );
}

#[test]
fn task_information_enter_accepts_the_prediction_without_saving_the_dialog() {
    let (mut app, ctx) = setup();
    let task = TaskId(2);
    app.open_task_information(task, &ctx);
    for _ in 0..6 {
        frame(&mut app, &ctx, vec![]);
    }
    click_label(&mut app, &ctx, "Assignments");
    let pos = ctx
        .read_response(egui::Id::new(("task-resources", task)))
        .unwrap()
        .rect
        .center();
    click_at(&mut app, &ctx, pos, egui::PointerButton::Primary, 2);
    let output = type_text(&mut app, &ctx, "av");
    assert!(visible(&output, "Avery").is_some());
    press(&mut app, &ctx, Key::Enter);
    assert!(
        app.session
            .plan()
            .assignment_settings(task)
            .assignments
            .is_empty()
    );
    click_label(&mut app, &ctx, "Save changes");
    assert_eq!(app.cell_text(task, Column::Resources), "Avery");
}

#[test]
fn assignment_menu_search_and_arrow_keys_choose_the_highlighted_resource() {
    let (mut app, ctx) = setup();
    app.open_assignments(TaskId(2));
    for _ in 0..6 {
        frame(&mut app, &ctx, vec![]);
    }
    click_label(&mut app, &ctx, "+ Assign resource");
    let output = type_text(&mut app, &ctx, "al");
    assert!(visible(&output, "Avery").is_none());
    assert!(visible(&output, "Alex").is_some());
    press(&mut app, &ctx, Key::ArrowUp);
    press(&mut app, &ctx, Key::Enter);
    click_label(&mut app, &ctx, "Save changes");
    assert_eq!(app.cell_text(TaskId(2), Column::Resources), "Alexis");
}

#[test]
fn backlog_owner_search_uses_the_selected_id() {
    let (mut app, ctx) = setup();
    click_label(&mut app, &ctx, "Backlog");
    right_click_label(&mut app, &ctx, "New backlog item");
    click_label(&mut app, &ctx, "Add item");
    type_text(&mut app, &ctx, "Inspect");
    press(&mut app, &ctx, Key::Enter);
    click_label(&mut app, &ctx, "Unassigned");
    let output = type_text(&mut app, &ctx, "al");
    assert!(visible(&output, "Alex · #2").is_some());
    assert!(visible(&output, "Avery · #5").is_none());
    press(&mut app, &ctx, Key::ArrowDown);
    press(&mut app, &ctx, Key::Enter);
    assert_eq!(
        app.session.plan().backlog.items()[0].details.owner,
        Some(ResourceId(3))
    );
}

#[test]
fn long_resource_lists_scroll_and_pick_with_the_mouse() {
    let (mut app, ctx) = setup();
    for i in 0..24 {
        assert!(app.command(Command::SaveResource(Resource::new(
            ResourceId(0),
            format!("Crew {i:02}"),
            ResourceKind::Work
        ))));
    }
    let task = TaskId(2);
    assert!(app.start_edit(task, Column::Resources));
    frame(&mut app, &ctx, vec![]);
    let output = type_text(&mut app, &ctx, "cre");
    let pos = visible(&output, "Crew 02").unwrap();
    assert!(visible(&output, "Crew 18").is_none());
    frame(
        &mut app,
        &ctx,
        vec![
            Event::PointerMoved(pos),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0., -480.),
                modifiers: Modifiers::NONE,
            },
        ],
    );
    for _ in 0..30 {
        frame(&mut app, &ctx, vec![]);
    }
    let output = frame(&mut app, &ctx, vec![]);
    assert!(visible(&output, "Crew 02").is_none());
    let pos = visible(&output, "Crew 18").unwrap();
    click_at(&mut app, &ctx, pos, egui::PointerButton::Primary, 2);
    assert_eq!(app.cell_text(task, Column::Resources), "Crew 18");
}

#[test]
fn duplicate_resource_names_are_distinguished_and_escape_cancels() {
    let (mut app, ctx) = setup();
    assert!(app.command(Command::SaveResource(Resource::new(
        ResourceId(0),
        "Alex",
        ResourceKind::Work
    ))));
    let task = TaskId(2);
    assert!(app.start_edit(task, Column::Resources));
    frame(&mut app, &ctx, vec![]);
    let out = type_text(&mut app, &ctx, "alex");
    assert!(visible(&out, "Alex · #2").is_some() && visible(&out, "Alex · #6").is_some());
    press(&mut app, &ctx, Key::Escape);
    assert!(app.edit.is_none());
    assert!(
        app.session
            .plan()
            .assignment_settings(task)
            .assignments
            .is_empty()
    );
    assert!(!egui::Popup::is_any_open(&ctx));
    assert!(app.start_edit(task, Column::Resources));
    frame(&mut app, &ctx, vec![]);
    type_text(&mut app, &ctx, "#6");
    press(&mut app, &ctx, Key::Enter);
    assert_eq!(app.cell_text(task, Column::Resources), "#6");
}

#[test]
fn team_planner_can_search_the_assignment_submenu() {
    let (mut app, ctx) = setup();
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Team Planner");
    let card = ctx
        .read_response(egui::Id::new((
            "team-booking",
            TaskId(2),
            None::<ResourceId>,
        )))
        .unwrap()
        .rect
        .center();
    right_click_at(&mut app, &ctx, card);
    let output = frame(&mut app, &ctx, vec![]);
    let item = visible(&output, "Assign to").unwrap();
    for _ in 0..10 {
        frame(&mut app, &ctx, vec![Event::PointerMoved(item)]);
    }
    let output = type_text(&mut app, &ctx, "av");
    assert!(visible(&output, "av").is_some());
    press(&mut app, &ctx, Key::Enter);
    assert_eq!(app.cell_text(TaskId(2), Column::Resources), "Avery");
}

#[test]
fn tab_skips_empty_resource_cells_and_typing_filters_from_the_first_character() {
    let (mut app, ctx) = setup();
    let task = TaskId(2);
    assert!(app.start_edit(task, Column::Resources));
    frame(&mut app, &ctx, vec![]);
    press(&mut app, &ctx, Key::Tab);
    assert!(
        app.session
            .plan()
            .assignment_settings(task)
            .assignments
            .is_empty()
    );
    assert!(app.edit.is_none());
    assert!(!egui::Popup::is_any_open(&ctx));

    assert!(app.start_edit(task, Column::Resources));
    frame(&mut app, &ctx, vec![]);
    press(&mut app, &ctx, Key::Escape);
    let out = type_text(&mut app, &ctx, "z");
    assert!(visible(&out, "Zoe Smith").is_some());
    assert!(visible(&out, "Alex").is_none());
    press(&mut app, &ctx, Key::Enter);
    assert_eq!(app.cell_text(task, Column::Resources), "Zoe Smith");
}
