use super::*;
use crate::tests::{click_at, click_label, example_app, frame, key};
use crate::{Command, TaskId};
use egui::{Event, Key, Modifiers, Pos2, Rect, Shape, vec2};

fn tour(app: &App) -> &Walkthrough {
    app.walkthrough.as_deref().expect("walkthrough is open")
}

fn editor(app: &App) -> &App {
    &tour(app).editor
}

fn open(app: &mut App, ctx: &Context) {
    click_label(app, ctx, "?");
    click_label(app, ctx, "Walkthrough");
    assert!(!app.modal_open());
    assert!(!egui::Popup::is_any_open(ctx));
    assert!(!editor(app).modal_open());
    assert_eq!(tour(app).guide.step, 0);
    let plan = editor(app).session.plan();
    assert!(plan.tasks.is_empty() && plan.resources.pool.is_empty());
    assert!(plan.timeline.is_empty() && plan.reports.is_empty());
    assert!(plan.procurement.is_empty() && plan.backlog.items().is_empty());
}

fn skip_demo(app: &mut App, ctx: &Context) {
    if tour(app).guide.demo.is_some() {
        click_label(app, ctx, "Skip demo");
        assert!(tour(app).guide.demo.is_none());
    }
}

fn click_card(app: &mut App, ctx: &Context, label: &str) {
    let output = frame(app, ctx, vec![]);
    let card = instruction_rect(&output);
    let pos = output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Text(t)
                if t.galley.text() == label
                    && card.contains_rect(t.galley.rect.translate(t.pos.to_vec2())) =>
            {
                Some(t.pos + t.galley.size() * 0.5)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing {label} in {card:?}"));
    if label != "Continue" {
        assert!(label_rect(&output, label).bottom() < card.top());
    }
    click_at(app, ctx, pos, egui::PointerButton::Primary, 2);
}

#[test]
fn clicking_the_demo_skips_without_passing_the_click_to_the_planner() {
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = App::new();
    open(&mut app, &ctx);
    skip_demo(&mut app, &ctx);
    let field = egui::Id::new(("blank-gantt-task", 1usize));
    let pos = ctx.read_response(field).unwrap().interact_rect.center();
    click_label(&mut app, &ctx, "Replay");
    assert!(tour(&app).guide.demo.is_some());
    click_at(&mut app, &ctx, pos, egui::PointerButton::Primary, 2);
    assert!(tour(&app).guide.demo.is_none());
    assert!(tour(&app).guide.turn.preview.is_none());
    assert_eq!(tour(&app).guide.step, 0);
    assert!(
        ctx.read_response(field)
            .unwrap()
            .interact_rect
            .contains(pos)
    );
    assert!(editor(&app).new_task_row.is_none());
    assert_eq!(tour(&app).guide.turn.clicks, 0);

    click_label(&mut app, &ctx, "Replay");
    click_card(&mut app, &ctx, "Pause");
    let card = instruction_rect(&frame(&mut app, &ctx, vec![]));
    click_at(
        &mut app,
        &ctx,
        card.left_top() + vec2(30., 20.),
        egui::PointerButton::Primary,
        2,
    );
    assert!(tour(&app).guide.demo.is_none());
    assert!(tour(&app).guide.turn.preview.is_none());
    click_at(&mut app, &ctx, pos, egui::PointerButton::Primary, 2);
    assert!(editor(&app).new_task_row.is_some());
}

#[test]
fn floating_controls_drive_the_same_demo_and_let_learners_continue() {
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = App::new();
    open(&mut app, &ctx);
    click_card(&mut app, &ctx, "Pause");
    assert!(tour(&app).guide.demo.as_ref().unwrap().paused);
    click_card(&mut app, &ctx, "Resume");
    assert!(!tour(&app).guide.demo.as_ref().unwrap().paused);
    click_card(&mut app, &ctx, "Back");
    assert_eq!(tour(&app).guide.step, 0);
    click_card(&mut app, &ctx, "Skip demo");
    assert!(tour(&app).guide.demo.is_none());
    assert!(tour(&app).guide.turn.preview.is_none());
    click_label(&mut app, &ctx, "New task name");
    enter(&mut app, &ctx, "Prepare kit");
    click_card(&mut app, &ctx, "Continue");
    assert_eq!(tour(&app).guide.step, 1);
    click_card(&mut app, &ctx, "Back");
    assert_eq!(tour(&app).guide.step, 0);
    click_card(&mut app, &ctx, "Continue");
    click_card(&mut app, &ctx, "Next step");
    assert_eq!(tour(&app).guide.step, 2);
    assert_eq!(editor(&app).session.plan().tasks.len(), 1);
}

fn enter(app: &mut App, ctx: &Context, value: &str) {
    frame(app, ctx, vec![Event::Text(value.into())]);
    frame(app, ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    frame(app, ctx, vec![]);
    assert!(editor(app).error.is_none(), "{:?}", editor(app).error);
}

fn click_gantt_cell(app: &mut App, ctx: &Context, row: usize, column: Column) {
    let practice = editor(app);
    let task = practice.session.plan().tasks[row].id;
    let index = crate::board::grid_column(&practice.board_layout.view, column);
    let cell = ctx
        .read_response(crate::board::gantt_cell_id(task, index))
        .expect("Gantt cell is visible");
    click_at(
        app,
        ctx,
        cell.interact_rect.center(),
        egui::PointerButton::Primary,
        2,
    );
}

fn press_edit_key(app: &mut App, ctx: &Context) {
    frame(
        app,
        ctx,
        vec![key(Key::F, Modifiers::NONE), Event::Text("f".into())],
    );
    frame(app, ctx, vec![]);
    let edit = editor(app).edit.as_ref().expect("cell editor opened");
    assert_eq!(edit.text, edit.original);
}

fn done(app: &App) {
    let step = &STEPS[tour(app).guide.step];
    let practice = editor(app);
    assert!(
        practice.error.is_none(),
        "{}: {:?}",
        step.title,
        practice.error
    );
    assert!(
        step.exercise.ready(practice),
        "Prerequisite for {}",
        step.title
    );
    assert!(step.exercise.done(practice), "Not done: {}", step.title);
}

#[test]
fn the_welcome_prompt_starts_or_dismisses_without_changing_the_open_plan() {
    for choice in ["Start walkthrough", "Skip", "Escape"] {
        let ctx = Context::default();
        crate::configure(&ctx);
        let mut app = example_app();
        let original = app.session.plan().clone();
        app.offer_walkthrough = true;
        frame(&mut app, &ctx, vec![]);
        let output = frame(&mut app, &ctx, vec![key(Key::Insert, Modifiers::NONE)]);
        label_rect(&output, "Welcome to JacaPlan");
        assert!(app.new_task_row.is_none());
        if choice == "Escape" {
            frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
        } else {
            click_label(&mut app, &ctx, choice);
        }
        assert!(!app.offer_walkthrough, "{choice}");
        assert_eq!(app.walkthrough.is_some(), choice == "Start walkthrough");
        if app.walkthrough.is_none() {
            open(&mut app, &ctx);
        }
        assert!(editor(&app).session.plan().tasks.is_empty());
        click_label(&mut app, &ctx, "Exit walkthrough");
        assert!(!app.offer_walkthrough && app.walkthrough.is_none());
        assert_eq!(app.session.plan(), &original);
    }
}

#[test]
fn examples_run_end_to_end_in_a_fresh_editor_and_finish_restores_the_dirty_plan() {
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = example_app();
    app.path = Some("open.jplan".into());
    assert!(app.command(Command::SetTaskMilestone {
        id: TaskId(2),
        marked: true
    }));
    app.view = ScheduleView::Backlog;
    let original = app.session.plan().clone();
    let revision = app.session.revision();
    let selected = app.selected;
    open(&mut app, &ctx);
    for (n, step) in STEPS.iter().enumerate() {
        let practice = editor(&app);
        assert_eq!(tour(&app).guide.step, n, "{}", step.title);
        assert_eq!(Page::current(practice), step.page);
        assert!(step.exercise.ready(practice), "{}", step.title);
        assert!(!practice.modal_open());
        assert_eq!(
            tour(&app).guide.demo.is_some(),
            n + 1 < STEPS.len() && !step.exercise.done(practice),
            "{}",
            step.title
        );
        skip_demo(&mut app, &ctx);
        if !matches!(step.exercise, Exercise::Explore(_)) {
            step.exercise
                .apply(&mut app.walkthrough.as_mut().unwrap().editor);
            done(&app);
        }
        if n + 1 == STEPS.len() {
            let plan = editor(&app).session.plan();
            assert_eq!(plan.tasks.len(), 3);
            assert_eq!(plan.timeline[0].entries.len(), 3);
            assert_eq!(plan.backlog.items().len(), 1);
            assert_eq!(plan.procurement.items()[0].details.quantity, 2);
            assert_eq!(plan.reports.len(), 1);
            assert!(editor(&app).report_designer.preview);
            click_label(&mut app, &ctx, "Show answer");
            let output = frame(&mut app, &ctx, vec![]);
            assert!(output.shapes.iter().any(
                |shape| matches!(&shape.shape, Shape::Text(t) if t.galley.text().contains("Predecessors")
                    && t.galley.text().contains("Click it again")
                    && t.galley.text().contains("0d") && t.galley.text().contains("Set baseline"))
            ));
            click_label(&mut app, &ctx, "Hide answer");
            assert!(!tour(&app).guide.show_answer);
            click_label(&mut app, &ctx, "Finish");
        } else {
            click_label(&mut app, &ctx, "Next step");
            let next = STEPS[n + 1].page;
            if next != step.page {
                assert_eq!(Page::current(editor(&app)), step.page);
                assert_eq!(tour(&app).guide.turn.next_tab, Some(next));
                click_label(&mut app, &ctx, next.tab_label(step.page));
            }
        }
    }
    assert!(app.walkthrough.is_none());
    assert_eq!(app.session.plan(), &original);
    assert_eq!(app.session.revision(), revision);
    assert!(app.dirty());
    assert_eq!(
        app.path.as_deref(),
        Some(std::path::Path::new("open.jplan"))
    );
    assert_eq!(app.selected, selected);
    assert_eq!(app.view, ScheduleView::Backlog);
    assert!(app.session.can_undo());
}

#[test]
fn predecessor_prompts_use_the_current_plan_ids() {
    let mut plan = crate::untitled_plan();
    plan.next_id = 42;
    let mut app = App::from_session(crate::Session::new(plan).unwrap());
    for (exercise, id) in [(Exercise::Link, 42), (Exercise::Connect, 43)] {
        exercise.prepare(&mut app);
        let step = STEPS.iter().find(|s| s.exercise == exercise).unwrap();
        assert!(step.prompt(&app).contains(&format!("(`{id}`)")));
    }
}

#[test]
fn keyboard_and_pointer_edits_drive_feedback_and_undo_in_the_real_gantt() {
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = App::new();
    open(&mut app, &ctx);
    skip_demo(&mut app, &ctx);
    click_label(&mut app, &ctx, "New task name");
    enter(&mut app, &ctx, "Build prototype");
    done(&app);
    click_label(&mut app, &ctx, "Next step");
    skip_demo(&mut app, &ctx);
    frame(&mut app, &ctx, vec![key(Key::Insert, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![]);
    enter(&mut app, &ctx, "Inspect prototype");
    done(&app);
    click_label(&mut app, &ctx, "Next step");
    skip_demo(&mut app, &ctx);
    let step = &STEPS[tour(&app).guide.step];
    assert_eq!(step.exercise, Exercise::EntryColumns);
    let revision = editor(&app).session.revision();
    for preset in ["WBS", "Entry"] {
        assert!(!step.exercise.done(editor(&app)));
        assert_eq!(
            marked_phrase(&frame(&mut app, &ctx, vec![]), step),
            "Open Columns"
        );
        click_label(&mut app, &ctx, "Columns");
        let menu = frame(&mut app, &ctx, vec![]);
        assert_eq!(marked_phrase(&menu, step), "hover over Presaved");
        let pos = label_rect(&menu, "Presaved").center();
        frame(&mut app, &ctx, vec![Event::PointerMoved(pos)]);
        let submenu = frame(&mut app, &ctx, vec![]);
        assert_eq!(marked_phrase(&submenu, step), "choose Entry");
        assert!(highlight_ring(&submenu, &ctx, label_rect(&submenu, "Entry")).is_some());
        click_label(&mut app, &ctx, preset);
    }
    done(&app);
    assert_eq!(editor(&app).session.revision(), revision);
    click_label(&mut app, &ctx, "Next step");
    let demo = tour(&app).guide.demo.as_ref().expect("link demo");
    assert!(Exercise::EntryColumns.done(&demo.editor));
    skip_demo(&mut app, &ctx);
    click_gantt_cell(&mut app, &ctx, 1, Column::Predecessors);
    enter(&mut app, &ctx, "1");
    done(&app);
    click_label(&mut app, &ctx, "Next step");
    skip_demo(&mut app, &ctx);
    click_label(&mut app, &ctx, "New task name");
    frame(&mut app, &ctx, vec![Event::Text("Ready".into())]);
    frame(&mut app, &ctx, vec![key(Key::Tab, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![]);
    enter(&mut app, &ctx, "0d");
    done(&app);
    click_label(&mut app, &ctx, "Next step");
    skip_demo(&mut app, &ctx);
    press_edit_key(&mut app, &ctx);
    enter(&mut app, &ctx, "2");
    done(&app);
    click_label(&mut app, &ctx, "Next step");
    skip_demo(&mut app, &ctx);
    click_label(&mut app, &ctx, "Baseline");
    click_label(&mut app, &ctx, "Set baseline");
    done(&app);
    let finish = editor(&app).session.schedule().rows[2].finish;
    click_label(&mut app, &ctx, "Next step");
    skip_demo(&mut app, &ctx);
    press_edit_key(&mut app, &ctx);
    enter(&mut app, &ctx, "3d");
    done(&app);
    let rows = &editor(&app).session.schedule().rows;
    assert!(rows[2].finish.date > finish.date);
    assert_eq!(rows[2].finish, rows[1].finish);
    click_label(&mut app, &ctx, "Undo");
    assert!(!Exercise::Delay.done(editor(&app)));
    assert_eq!(editor(&app).session.schedule().rows[2].finish, finish);
    click_label(&mut app, &ctx, "Redo");
    done(&app);
    click_label(&mut app, &ctx, "Back");
    assert_eq!(STEPS[tour(&app).guide.step].exercise, Exercise::Baseline);
    assert_eq!(editor(&app).session.plan().tasks[0].name, "Build prototype");
    click_label(&mut app, &ctx, "Exit walkthrough");
    assert!(app.walkthrough.is_none() && !app.dirty());
    assert!(app.session.plan().tasks.is_empty());
}

#[test]
fn direct_tab_navigation_tracks_live_views_and_can_supply_skipped_examples() {
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = App::new();
    open(&mut app, &ctx);
    skip_demo(&mut app, &ctx);
    for page in [
        Page::Backlog,
        Page::Timeline,
        Page::Network,
        Page::Calendar,
        Page::Procurement,
        Page::Reports,
        Page::Gantt,
    ] {
        click_label(&mut app, &ctx, page.label());
        skip_demo(&mut app, &ctx);
        assert_eq!(STEPS[tour(&app).guide.step].page, page);
        assert!(editor(&app).session.plan().tasks.is_empty());
    }
    click_label(&mut app, &ctx, "Backlog");
    skip_demo(&mut app, &ctx);
    click_label(&mut app, &ctx, "New backlog item");
    enter(&mut app, &ctx, "Write instructions");
    done(&app);
    click_label(&mut app, &ctx, "Resources");
    skip_demo(&mut app, &ctx);
    click_label(&mut app, &ctx, "New resource name");
    enter(&mut app, &ctx, "Morgan");
    done(&app);
    click_label(&mut app, &ctx, "Task Usage");
    click_label(&mut app, &ctx, "Set up");
    skip_demo(&mut app, &ctx);
    let prompt = STEPS[tour(&app).guide.step].prompt(editor(&app));
    assert!(prompt.contains("Morgan") && !prompt.contains("Alex"));
    assert_eq!(editor(&app).session.plan().tasks.len(), 3);
    click_label(&mut app, &ctx, "Assign Resource");
    enter(&mut app, &ctx, "Morgan");
    done(&app);
    click_label(&mut app, &ctx, "Resource usage");
    skip_demo(&mut app, &ctx);
    click_label(&mut app, &ctx, "Weeks");
    done(&app);
    click_label(&mut app, &ctx, "Resource graph");
    skip_demo(&mut app, &ctx);
    click_label(&mut app, &ctx, "Peak units");
    click_label(&mut app, &ctx, "Work");
    done(&app);
    click_label(&mut app, &ctx, "Team Planner");
    skip_demo(&mut app, &ctx);
    assert_eq!(STEPS[tour(&app).guide.step].page, Page::Team);
    click_label(&mut app, &ctx, "Network");
    skip_demo(&mut app, &ctx);
    click_label(&mut app, &ctx, "Check kit");
    done(&app);
    click_label(&mut app, &ctx, "Next step");
    skip_demo(&mut app, &ctx);
    click_label(&mut app, &ctx, "Link display");
    click_label(&mut app, &ctx, "Dependency labels");
    done(&app);
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    click_label(&mut app, &ctx, "Timeline");
    skip_demo(&mut app, &ctx);
    click_label(&mut app, &ctx, "Quick timeline");
    click_label(&mut app, &ctx, "Milestones (1)");
    done(&app);
    click_label(&mut app, &ctx, "Calendar");
    skip_demo(&mut app, &ctx);
    click_label(&mut app, &ctx, "Week");
    done(&app);
    click_label(&mut app, &ctx, "Procurement");
    skip_demo(&mut app, &ctx);
    click_label(&mut app, &ctx, "+ Add item");
    enter(&mut app, &ctx, "Packing tape");
    done(&app);
    click_label(&mut app, &ctx, "Reports");
    skip_demo(&mut app, &ctx);
    click_label(&mut app, &ctx, "New report…");
    click_label(&mut app, &ctx, "Create report");
    done(&app);
    click_label(&mut app, &ctx, "Exit walkthrough");
    open(&mut app, &ctx);
    skip_demo(&mut app, &ctx);
}

#[test]
fn replay_preserves_a_completed_viewing_exercise_and_names_with_assignment_syntax() {
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = App::new();
    open(&mut app, &ctx);
    skip_demo(&mut app, &ctx);
    click_label(&mut app, &ctx, "Resources");
    skip_demo(&mut app, &ctx);
    click_label(&mut app, &ctx, "New resource name");
    enter(&mut app, &ctx, "Leo [Support]");
    click_label(&mut app, &ctx, "Next step");
    skip_demo(&mut app, &ctx);
    crate::tests::right_click_label(&mut app, &ctx, "Leo [Support]");
    click_label(&mut app, &ctx, "Edit details");
    click_label(&mut app, &ctx, "Cancel");
    frame(&mut app, &ctx, vec![]);
    assert!(tour(&app).guide.completed(editor(&app), &ctx));
    click_label(&mut app, &ctx, "Replay");
    assert!(tour(&app).guide.demo.is_some());
    skip_demo(&mut app, &ctx);
    assert!(tour(&app).guide.completed(editor(&app), &ctx));
    click_label(&mut app, &ctx, "Next step");
    click_label(&mut app, &ctx, "Task Usage");
    click_label(&mut app, &ctx, "Set up");
    skip_demo(&mut app, &ctx);
    let entry = exercises::assignment_entry(editor(&app).session.plan());
    assert_eq!(entry, "#1");
    assert!(
        STEPS[tour(&app).guide.step]
            .prompt(editor(&app))
            .contains(&entry)
    );
    click_label(&mut app, &ctx, "Assign Resource");
    enter(&mut app, &ctx, &entry);
    done(&app);
}

#[test]
fn preview_lesson_keeps_both_report_buttons_visible_and_points_out_export() {
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = App::new();
    open(&mut app, &ctx);
    let w = app.walkthrough.as_mut().unwrap();
    let index = STEPS
        .iter()
        .position(|s| s.exercise == Exercise::Preview)
        .unwrap();
    Exercise::Preview.prepare(&mut w.editor);
    w.guide.go_to(&mut w.editor, index);
    w.guide.demonstrated = true;
    for preview in [false, true] {
        if preview {
            click_label(&mut app, &ctx, "Preview");
        }
        for width in [1260., 640., 760., 960., 1600.] {
            let out = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 560.))),
                    ..Default::default()
                },
                |ctx| app.draw(ctx, None),
            );
            let card = instruction_rect(&out);
            let buttons = ["Preview", "Export PDF…"].map(|label| label_rect(&out, label));
            for button in buttons {
                assert!(
                    !card.intersects(button.expand(8.)),
                    "{width}: {card:?} covers {button:?}"
                );
            }
            assert!(
                highlight_ring(&out, &ctx, buttons[usize::from(preview)]).is_some(),
                "{width}: preview={preview}"
            );
            if preview {
                assert_eq!(marked_phrase(&out, &STEPS[index]), "Export PDF…");
            }
        }
    }
}

#[test]
fn returning_from_preview_exposes_the_layout_controls() {
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = App::new();
    open(&mut app, &ctx);
    let w = app.walkthrough.as_mut().unwrap();
    let preview = STEPS
        .iter()
        .position(|s| s.exercise == Exercise::Preview)
        .unwrap();
    Exercise::Preview.prepare(&mut w.editor);
    w.guide.go_to(&mut w.editor, preview);
    frame(&mut app, &ctx, vec![]);
    skip_demo(&mut app, &ctx);
    click_label(&mut app, &ctx, "Preview");
    assert!(editor(&app).report_designer.preview);
    click_label(&mut app, &ctx, "Back");
    skip_demo(&mut app, &ctx);
    assert!(!editor(&app).report_designer.preview);
    click_label(&mut app, &ctx, "+ Page");
    assert_eq!(editor(&app).session.plan().reports[0].pages.len(), 2);
}

#[test]
fn at_minimum_size_the_guide_leaves_the_planner_interactive_and_file_shortcuts_are_isolated() {
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = example_app();
    open(&mut app, &ctx);
    for k in [Key::S, Key::O, Key::N] {
        frame(&mut app, &ctx, vec![key(k, Modifiers::COMMAND)]);
    }
    assert!(editor(&app).pending.is_none());
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(640.0, 560.0));
    for i in 0..STEPS.len() {
        let w = app.walkthrough.as_mut().unwrap();
        w.guide.go_to(&mut w.editor, i);
        w.guide.demonstrated = true;
        let mut draw = || {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| app.draw(ctx, None),
            )
        };
        draw();
        let output = draw();
        let check = |label| {
            let text = output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.job.text == label => Some(t),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Step {i}: missing {label}"));
            let rect = text.galley.rect.translate(text.pos.to_vec2());
            assert!(
                screen.contains_rect(rect),
                "Step {i}: {label} is off screen at {rect:?}"
            );
        };
        check("Exit walkthrough");
        check("Hide guide");
        check("Back");
        check(if i + 1 == STEPS.len() {
            "Finish"
        } else {
            "Next step"
        });
        check("Resources");
        if i == 0 {
            check("Replay");
            check("New task name");
        }
    }
}

#[test]
fn each_exercise_can_start_from_scratch_and_setup_is_idempotent() {
    for step in STEPS {
        let mut app = App::new();
        assert!(step.page.open(&mut app));
        let exercise = step.exercise;
        exercise.prepare(&mut app);
        assert!(exercise.ready(&app), "Setup for {exercise:?} failed");
        if matches!(exercise, Exercise::Explore(_)) {
            continue;
        }
        exercise.apply(&mut app);
        assert!(exercise.done(&app), "{exercise:?}: {:?}", app.error);
        let revision = app.session.revision();
        exercise.prepare(&mut app);
        exercise.apply(&mut app);
        assert_eq!(revision, app.session.revision(), "{exercise:?}");
    }
}

#[test]
fn hiding_the_guide_keeps_the_practice_editor_and_window_close_protects_the_original() {
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = example_app();
    app.recovered = true;
    let original = app.session.plan().clone();
    open(&mut app, &ctx);
    click_label(&mut app, &ctx, "Hide guide");
    click_label(&mut app, &ctx, "New task name");
    enter(&mut app, &ctx, "Disposable task");
    click_label(&mut app, &ctx, "Show guide");
    done(&app);
    let root = egui::ViewportId::ROOT;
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
    assert!(app.walkthrough.is_none());
    assert_eq!(app.session.plan(), &original);
}

pub(super) fn label_rect(output: &egui::FullOutput, label: &str) -> Rect {
    output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.job.text == label => {
                Some(t.galley.rect.translate(t.pos.to_vec2()))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing {label}"))
}

fn highlight_ring(output: &egui::FullOutput, ctx: &Context, target: Rect) -> Option<Rect> {
    output.shapes.iter().find_map(|s| match &s.shape {
        Shape::Rect(r)
            if r.stroke_kind == egui::StrokeKind::Outside
                && r.stroke.color == Palette::current(ctx).accent
                && r.rect.contains_rect(target) =>
        {
            Some(r.rect)
        }
        _ => None,
    })
}

#[test]
fn demo_types_then_returns_control_without_changing_the_learners_history() {
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = App::new();
    open(&mut app, &ctx);
    let mut partial = false;
    let mut result = false;
    let mut now = ctx.input(|i| i.time);
    for _ in 0..85 {
        let Some(demo) = &tour(&app).guide.demo else {
            break;
        };
        if let Some(row) = &demo.editor.new_task_row {
            partial |= row.name == "Prep";
        }
        result |= demo
            .editor
            .session
            .plan()
            .tasks
            .first()
            .is_some_and(|task| task.name == "Prepare kit");
        assert!(editor(&app).session.plan().tasks.is_empty());
        assert!(editor(&app).new_task_row.is_none());
        now += 0.1;
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1260.0, 780.0))),
                time: Some(now),
                events: vec![Event::Text("Ignored".into())],
                ..Default::default()
            },
            |ctx| app.draw(ctx, None),
        );
    }
    assert!(partial && result && tour(&app).guide.demo.is_none());
    assert!(tour(&app).guide.turn.preview.is_some());
    assert!(!editor(&app).session.can_undo());
    for _ in 0..3 {
        let output = frame(
            &mut app,
            &ctx,
            vec![Event::PointerMoved(egui::pos2(350., 410.))],
        );
        assert_eq!(marked_phrase(&output, &STEPS[0]), "Click New task name");
        assert!(highlight_ring(&output, &ctx, label_rect(&output, "Your turn")).is_none());
        let field = ctx
            .read_response(egui::Id::new(("blank-gantt-task", 1usize)))
            .unwrap()
            .interact_rect;
        assert!(highlight_ring(&output, &ctx, field).is_some());
    }
    click_label(&mut app, &ctx, "New task name");
    assert!(editor(&app).new_task_row.is_some());
    enter(&mut app, &ctx, "My preparation");
    assert!(tour(&app).guide.turn.preview.is_none());
    click_label(&mut app, &ctx, "Undo");
    let revision = editor(&app).session.revision();
    assert!(editor(&app).session.can_redo());
    click_label(&mut app, &ctx, "Replay");
    assert!(tour(&app).guide.demo.is_some());
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(tour(&app).guide.demo.is_none());
    assert_eq!(editor(&app).session.revision(), revision);
    assert!(editor(&app).session.can_redo());
    click_label(&mut app, &ctx, "Redo");
    assert_eq!(editor(&app).session.plan().tasks[0].name, "My preparation");
    done(&app);
    click_label(&mut app, &ctx, "Replay");
    assert!(
        tour(&app)
            .guide
            .demo
            .as_ref()
            .unwrap()
            .editor
            .session
            .plan()
            .tasks
            .is_empty()
    );
    skip_demo(&mut app, &ctx);
    assert_eq!(editor(&app).session.plan().tasks[0].name, "My preparation");
    click_label(&mut app, &ctx, "Next step");
    assert!(tour(&app).guide.demo.is_some());
    skip_demo(&mut app, &ctx);
    assert_eq!(editor(&app).session.plan().tasks.len(), 1);
}

#[test]
fn enter_continues_visible_feedback_once_without_reusing_the_edit_keypress() {
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = App::new();
    open(&mut app, &ctx);
    skip_demo(&mut app, &ctx);
    click_label(&mut app, &ctx, "New task name");
    frame(&mut app, &ctx, vec![Event::Text("Prepare kit".into())]);
    let press = key(Key::Enter, Modifiers::NONE);
    let mut release = press.clone();
    if let Event::Key { pressed, .. } = &mut release {
        *pressed = false;
    }
    // Commit the task, then hold Enter. Neither event should dismiss feedback.
    frame(&mut app, &ctx, vec![press.clone()]);
    let feedback = frame(&mut app, &ctx, vec![press.clone()]);
    label_rect(&feedback, "Continue");
    assert_eq!(tour(&app).guide.step, 0);
    assert_eq!(editor(&app).session.plan().tasks.len(), 1);

    frame(&mut app, &ctx, vec![release.clone(), press.clone()]);
    assert_eq!(tour(&app).guide.step, 1);
    assert!(tour(&app).guide.demo.is_some());
    assert!(editor(&app).new_task_row.is_none());
    frame(&mut app, &ctx, vec![release]);

    // Enter also works when revisiting a completed exercise.
    click_label(&mut app, &ctx, "Back");
    assert!(tour(&app).guide.turn.continue_visible);
    frame(&mut app, &ctx, vec![press]);
    assert_eq!(tour(&app).guide.step, 1);
    assert_eq!(editor(&app).session.plan().tasks.len(), 1);
}

#[test]
fn completion_waits_for_continue_after_undo_hiding_and_review() {
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = App::new();
    open(&mut app, &ctx);
    skip_demo(&mut app, &ctx);
    let wait = |app: &mut App, seconds: f64, focused| {
        let time = ctx.input(|i| i.time) + seconds;
        let _ = ctx.run(
            egui::RawInput {
                time: Some(time),
                focused,
                ..Default::default()
            },
            |ctx| app.draw(ctx, None),
        );
    };
    wait(&mut app, 10., true);
    assert_eq!(tour(&app).guide.step, 0);
    click_label(&mut app, &ctx, "New task name");
    enter(&mut app, &ctx, "Prepare kit");
    wait(&mut app, 60., true);
    assert_eq!(tour(&app).guide.step, 0);
    assert!(tour(&app).guide.turn.continue_visible);
    click_label(&mut app, &ctx, "Undo");
    wait(&mut app, 10., true);
    assert_eq!(tour(&app).guide.step, 0);
    assert!(!tour(&app).guide.turn.continue_visible);
    click_label(&mut app, &ctx, "Redo");
    click_label(&mut app, &ctx, "Hide guide");
    wait(&mut app, 10., true);
    assert_eq!(tour(&app).guide.step, 0);
    click_label(&mut app, &ctx, "Show guide");
    wait(&mut app, 10., false);
    wait(&mut app, 10., true);
    wait(&mut app, 60., true);
    assert_eq!(tour(&app).guide.step, 0);
    click_card(&mut app, &ctx, "Continue");
    assert_eq!(tour(&app).guide.step, 1);
    frame(&mut app, &ctx, vec![]);
    assert!(tour(&app).guide.demo.is_some());
    click_label(&mut app, &ctx, "Back");
    wait(&mut app, 10., true);
    assert_eq!(tour(&app).guide.step, 0);
    assert!(tour(&app).guide.turn.continue_visible);
    assert_eq!(editor(&app).session.plan().tasks.len(), 1);
}

#[test]
fn replay_highlight_responds_to_unsuccessful_attempts_and_resets_on_replay_or_success() {
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = App::new();
    open(&mut app, &ctx);
    skip_demo(&mut app, &ctx);
    let click = |app: &mut App| {
        crate::tests::click_at(
            app,
            &ctx,
            egui::pos2(960.0, 570.0),
            egui::PointerButton::Primary,
            2,
        );
    };
    for _ in 0..4 {
        click(&mut app);
        assert!(!tour(&app).guide.turn.suggest_replay);
    }
    click(&mut app);
    assert!(tour(&app).guide.turn.suggest_replay);
    click_label(&mut app, &ctx, "Replay");
    assert!(tour(&app).guide.demo.is_some());
    assert!(!tour(&app).guide.turn.suggest_replay);
    skip_demo(&mut app, &ctx);

    let w = app.walkthrough.as_mut().unwrap();
    Exercise::Milestone.prepare(&mut w.editor);
    w.guide.go_to(
        &mut w.editor,
        STEPS
            .iter()
            .position(|s| s.exercise == Exercise::Milestone)
            .unwrap(),
    );
    frame(&mut app, &ctx, vec![]);
    skip_demo(&mut app, &ctx);
    click_label(&mut app, &ctx, "New task name");
    frame(&mut app, &ctx, vec![Event::Text("Kit ready".into())]);
    assert!(!tour(&app).guide.turn.suggest_replay);
    // A one-day task does not satisfy the milestone exercise.
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![]);
    assert!(tour(&app).guide.turn.suggest_replay);
    click_gantt_cell(&mut app, &ctx, 2, Column::Duration);
    if editor(&app).edit.is_none() {
        click_gantt_cell(&mut app, &ctx, 2, Column::Duration);
    }
    frame(&mut app, &ctx, vec![key(Key::A, Modifiers::COMMAND)]);
    enter(&mut app, &ctx, "0d");
    done(&app);
    assert!(!tour(&app).guide.turn.suggest_replay);
}

#[test]
fn replay_hint_distinguishes_partial_progress_errors_and_open_ended_exercises() {
    let mut app = App::new();
    let mut turn = Turn::default();
    Exercise::Price.prepare(&mut app);
    turn.observe(&app, Exercise::Price);
    let item = &app.session.plan().procurement.items()[0];
    let mut details = item.details.clone();
    details.quantity = 2;
    assert!(app.command(Command::Procurement(
        jacaplan_core::procurement::Edit::Update {
            id: item.id,
            details,
        }
    )));
    turn.observe(&app, Exercise::Price);
    assert!(!turn.suggest_replay);
    app.error = Some("Invalid price".into());
    turn.observe(&app, Exercise::Price);
    assert!(turn.suggest_replay);
    let mut exploring = Turn::default();
    exploring.observe(&app, Exercise::Explore(&[]));
    assert!(!exploring.suggest_replay);
    exploring.observe(&app, Exercise::Explore(&[Exercise::Worker]));
    assert!(exploring.suggest_replay);
}

#[test]
fn the_live_outline_pulses_without_moving_the_underlying_control() {
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = App::new();
    open(&mut app, &ctx);
    skip_demo(&mut app, &ctx);
    let mut sample = |time| {
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1260.0, 780.0))),
                time: Some(time),
                ..Default::default()
            },
            |ctx| app.draw(ctx, None),
        );
        let field = ctx
            .read_response(egui::Id::new(("blank-gantt-task", 1usize)))
            .unwrap()
            .interact_rect;
        let ring =
            highlight_ring(&output, &ctx, field).expect("visible outline around new task field");
        (field, ring)
    };
    let (field, small) = sample(16.0);
    let (same, large) = sample(16.8);
    assert_eq!(field, same);
    assert_eq!(small.center(), large.center());
    assert!(large.width() > small.width() + 4.0);
    assert_eq!(sample(17.6).1, small);
    ctx.style_mut(|style| style.animation_time = 0.);
    assert_eq!(sample(18.4), sample(19.2));
}

pub(super) fn instruction_rect(output: &egui::FullOutput) -> Rect {
    let node = output
        .platform_output
        .accesskit_update
        .as_ref()
        .unwrap()
        .nodes
        .iter()
        .find(|(id, _)| id.0 == egui::Id::new("walkthrough-instruction").value())
        .expect("accessible floating instructions");
    let bounds = node.1.bounds().unwrap();
    Rect::from_min_max(
        egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
        egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
    )
}

// Check the glyphs under the marker, including phrases split across rows.
pub(super) fn marked_phrase(output: &egui::FullOutput, step: &Step) -> String {
    // The corner player has a scaled copy of the same title and its own marker.
    let live = instruction_rect(output);
    let Some(label) = output.shapes.iter().find_map(|s| match &s.shape {
        Shape::Text(t) if live.contains(t.pos) && t.galley.text().starts_with(step.title) => {
            Some(t)
        }
        _ => None,
    }) else {
        return String::new();
    };
    let mut result = String::new();
    for shape in &output.shapes {
        let Shape::Vec(shapes) = &shape.shape else {
            continue;
        };
        for pair in shapes.as_chunks::<2>().0 {
            let [Shape::Rect(marker), Shape::LineSegment { .. }] = pair else {
                continue;
            };
            for row in &label.galley.rows {
                for g in &row.glyphs {
                    let center =
                        label.pos + row.pos.to_vec2() + g.logical_rect().center().to_vec2();
                    if marker.rect.contains(center) {
                        result.push(g.chr);
                    }
                }
            }
        }
    }
    result
}

#[test]
fn instruction_follows_a_field_from_click_to_confirmation_and_undo() {
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = App::new();
    open(&mut app, &ctx);
    skip_demo(&mut app, &ctx);
    let read = |app: &mut App, events| marked_phrase(&frame(app, &ctx, events), &STEPS[0]);
    assert_eq!(read(&mut app, vec![]), "Click New task name");
    click_label(&mut app, &ctx, "New task name");
    assert_eq!(read(&mut app, vec![]), "type Prepare kit");
    assert_eq!(
        read(&mut app, vec![Event::Text("Pre".into())]),
        "type Prepare kit"
    );
    assert_eq!(
        read(&mut app, vec![Event::Text("pare kit".into())]),
        "press Enter"
    );
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(read(&mut app, vec![]), "");
    click_label(&mut app, &ctx, "Undo");
    assert_eq!(read(&mut app, vec![]), "Click New task name");
}

#[test]
fn pausing_or_leaving_the_window_freezes_the_demonstration_in_place() {
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = App::new();
    open(&mut app, &ctx);
    let mut now = ctx.input(|i| i.time);
    let draw = |app: &mut App, time, focused, events| {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(640., 560.))),
            events,
            time: Some(time),
            focused,
            ..Default::default()
        };
        ctx.run(input, |ctx| app.draw(ctx, None))
    };
    let typed = |app: &App| {
        tour(app)
            .guide
            .demo
            .as_ref()
            .unwrap()
            .editor
            .new_task_row
            .as_ref()
            .map(|r| r.name.clone())
    };
    for _ in 0..50 {
        now += 0.1;
        draw(&mut app, now, true, vec![]);
        if typed(&app).as_deref() == Some("Prep") {
            break;
        }
    }
    assert_eq!(typed(&app).as_deref(), Some("Prep"));
    let out = draw(
        &mut app,
        now + 0.1,
        true,
        vec![key(Key::Space, Modifiers::NONE)],
    );
    for label in ["Paused", "Skip demo", "Resume", "Next step"] {
        assert!(out.shapes.iter().any(|s| matches!(&s.shape,Shape::Text(t) if t.galley.text()==label && t.pos.x+t.galley.size().x<=640.0)), "missing {label}");
    }
    for time in [now + 10., now + 11.] {
        let mut held = key(Key::Space, Modifiers::NONE);
        if let Event::Key { repeat, .. } = &mut held {
            *repeat = true;
        }
        let out = draw(&mut app, time, true, vec![held]);
        assert!(tour(&app).guide.demo.as_ref().unwrap().paused);
        assert_eq!(typed(&app).as_deref(), Some("Prep"));
        assert_eq!(marked_phrase(&out, &STEPS[0]), "type Prepare kit");
    }
    click_label(&mut app, &ctx, "Resume");
    assert!(!tour(&app).guide.demo.as_ref().unwrap().paused);
    let after = typed(&app);
    for i in 0..40 {
        draw(&mut app, now + 12. + i as f64, false, vec![]);
    }
    assert_eq!(typed(&app), after);
    for i in 0..70 {
        draw(&mut app, now + 53. + i as f64 * 0.1, true, vec![]);
    }
    assert!(tour(&app).guide.demo.is_none());
    let output = draw(&mut app, now + 60., true, vec![]);
    assert_eq!(marked_phrase(&output, &STEPS[0]), "Click New task name");
    // At minimum size both bottom corners are occupied by the field and card.
    let preview = label_rect(&output, "Looping demo");
    assert!(preview.right() <= 640. && preview.bottom() < instruction_rect(&output).top());
    assert!(editor(&app).session.plan().tasks.is_empty());
}
