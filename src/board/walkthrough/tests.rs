use super::*;
use crate::tests::{click_label, example_app, frame, key};
use egui::{Event, Pos2};

fn practice(app: &App) -> &Walkthrough {
    let Some(crate::about::Help::Walkthrough(guide)) = &app.help else {
        panic!("Expected a walkthrough");
    };
    guide
}

fn open(app: &mut App, ctx: &Context) {
    click_label(app, ctx, "?");
    click_label(app, ctx, "Walkthrough");
}

fn enter(app: &mut App, ctx: &Context, value: &str) {
    frame(app, ctx, vec![Event::Text(value.into())]);
    frame(app, ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    frame(app, ctx, vec![]);
}

#[test]
fn practice_edits_reschedule_the_milestone_without_touching_the_project() {
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = example_app();
    let revision = app.session.revision();
    let selected = app.selected;
    let undo = app.session.can_undo();
    open(&mut app, &ctx);
    assert!(app.modal_open());
    for (index, value) in ["Test kit", "1", "0d", "2", "2d"].into_iter().enumerate() {
        assert_eq!(practice(&app).step, index);
        enter(&mut app, &ctx, value);
        let guide = practice(&app);
        assert!(
            guide.complete(),
            "step {index}, input {:?}, error {:?}",
            guide.text,
            guide.error
        );
        let sample = guide.states.last().unwrap().session();
        assert_eq!(sample.plan().tasks[1].name, "Test kit");
        let rows = &sample.schedule().rows;
        match index {
            0 => assert_eq!(rows[0].start, rows[1].start),
            1 => assert!(rows[1].start.date > rows[0].finish.date),
            2 => assert!(rows[2].milestone),
            3 => assert_eq!(rows[2].finish, rows[1].finish),
            _ => assert_eq!(
                rows[2].finish.date,
                NaiveDate::from_ymd_opt(2026, 1, 14).unwrap()
            ),
        }
        click_label(&mut app, &ctx, if index == 4 { "Finish" } else { "Next" });
    }
    assert!(!app.modal_open());
    assert_eq!(app.session.revision(), revision);
    assert_eq!(app.session.can_undo(), undo);
    assert_eq!(app.selected, selected);
    assert!(!app.dirty());
}

#[test]
fn examples_can_be_retried_and_dismissed_from_a_blank_plan() {
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = App::new();
    open(&mut app, &ctx);
    click_label(&mut app, &ctx, "Show me");
    click_label(&mut app, &ctx, "Next");
    enter(&mut app, &ctx, "2");
    assert!(practice(&app).error.is_some());
    assert!(!practice(&app).complete());
    click_label(&mut app, &ctx, "Back");
    assert_eq!(practice(&app).step, 0);
    assert!(practice(&app).error.is_none());
    for index in 0..STEPS.len() {
        click_label(&mut app, &ctx, "Show me");
        assert!(practice(&app).complete());
        if index + 1 != STEPS.len() {
            click_label(&mut app, &ctx, "Next");
        }
    }
    click_label(&mut app, &ctx, "Try again");
    enter(&mut app, &ctx, "4d");
    let sample = practice(&app).states.last().unwrap().session();
    assert_eq!(sample.schedule().rows[2].finish.date.day(), 16);
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(!app.modal_open());
    open(&mut app, &ctx);
    assert_eq!(practice(&app).step, 0);
    click_label(&mut app, &ctx, "Close");
    assert!(!app.modal_open());
    assert!(!app.dirty());
    assert!(app.session.plan().tasks.is_empty());
}

#[test]
fn walkthrough_controls_fit_the_minimum_window_and_block_project_shortcuts() {
    let ctx = Context::default();
    crate::configure(&ctx);
    ctx.enable_accesskit();
    let mut app = example_app();
    open(&mut app, &ctx);
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(640.0, 560.0));
    let mut draw = |events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ctx| app.draw(ctx, None),
        )
    };
    draw(vec![]);
    draw(vec![]);
    let output = draw(vec![key(Key::Delete, Modifiers::NONE)]);
    let tree = output.platform_output.accesskit_update.unwrap();
    for label in [
        "Practice row 2 · Task name",
        "Practice row 1 · Predecessors",
        "Apply",
        "Show me",
        "Close",
    ] {
        let bounds = tree
            .nodes
            .iter()
            .rev()
            .find(|(_, n)| n.label() == Some(label))
            .unwrap_or_else(|| panic!("Missing {label}"))
            .1
            .bounds()
            .unwrap();
        assert!(
            bounds.x0 >= 0.0 && bounds.y0 >= 0.0 && bounds.x1 <= 640.0 && bounds.y1 <= 560.0,
            "{label} is off screen at {bounds:?}"
        );
    }
    assert!(app.deletion.is_none());
    assert!(app.help.is_some());
}
