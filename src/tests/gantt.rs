use super::*;

#[test]
fn gantt_completes_a_predefined_value_and_advances_the_cursor() {
    use jacaplan_core::GanttField;
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let task = TaskId(2);
    app.start_edit(task, crate::Column::Field(GanttField::Mode));
    frame(&mut app, &ctx, vec![]);
    let preview = frame(&mut app, &ctx, vec![Event::Text("Man".into())]);
    assert!(preview.shapes.iter().any(|shape| matches!(&shape.shape,
        Shape::Text(text) if text.galley.job.text == "ual"
    )));
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.session.plan().manual_schedule(task).is_some());
    assert_eq!(app.selected, Some(TaskId(3)));
}

fn hover_presaved_submenu(app: &mut App, ctx: &Context) {
    let menu = frame(app, ctx, vec![]);
    let pos = menu
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(text) if text.galley.job.text == "Presaved" => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .expect("Presaved submenu is visible");
    frame(app, ctx, vec![Event::PointerMoved(pos)]);
}

#[test]
fn gantt_risk_cells_support_dropdowns_keyboard_entry_and_finish_forecasts() {
    use egui::accesskit::{Action, ActionRequest};
    use jacaplan_core::{
        Command, GanttField,
        schedule_risk::{self, Class, Distribution, Edit, Profile, Range},
    };

    let ctx = Context::default();
    ctx.enable_accesskit();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let task = TaskId(2);
    let start = Profile {
        class: Class::Low,
        range: None,
        distribution: Distribution::Pert,
    };
    let original_schedule = app.session.schedule().clone();

    click_label(&mut app, &ctx, "Columns");
    hover_presaved_submenu(&mut app, &ctx);
    click_label(&mut app, &ctx, "Schedule risk inputs");
    let press = |app: &mut App, button| {
        frame(app, &ctx, vec![key(button, Modifiers::NONE)]);
    };
    let select_class = |app: &mut App| {
        for _ in 0..5 {
            press(app, Key::ArrowLeft);
        }
        click_label(app, &ctx, "Task A · Bench setup");
        press(app, Key::ArrowRight);
        press(app, Key::ArrowRight);
    };
    let open_choices = |app: &mut App, field: &str| {
        let label = format!("Task 2 · {field} choices");
        let tree = frame(app, &ctx, vec![])
            .platform_output
            .accesskit_update
            .unwrap();
        let (id, _) = tree
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(label.as_str()))
            .unwrap_or_else(|| panic!("Missing {label}"));
        frame(
            app,
            &ctx,
            vec![Event::AccessKitActionRequest(ActionRequest {
                target: *id,
                action: Action::Click,
                data: None,
            })],
        );
        frame(app, &ctx, vec![])
    };

    let visible = frame(&mut app, &ctx, vec![]);
    assert!(visible.shapes.iter().any(|item| {
        matches!(&item.shape, Shape::Text(text) if text.galley.job.text == "None")
    }));
    assert!(app.session.plan().schedule_risk.profiles.is_empty());
    let class_choices = open_choices(&mut app, "Risk class");
    assert!(class_choices.shapes.iter().any(|item| {
        matches!(&item.shape, Shape::Text(text) if text.galley.job.text == "None")
    }));
    click_label(&mut app, &ctx, "Low (-10%/+20%)");
    assert_eq!(
        app.session.plan().schedule_risk.profiles[&task],
        Profile::default()
    );
    assert!(
        app.command(jacaplan_core::Command::ScheduleRisk(Edit::Profile {
            task,
            profile: Some(start),
        }))
    );

    open_choices(&mut app, "Risk class");
    click_label(&mut app, &ctx, "Medium (-15%/+50%)");
    assert_eq!(
        app.session.plan().schedule_risk.profiles[&task].class,
        Class::Medium
    );

    select_class(&mut app);
    press(&mut app, Key::F2);
    frame(&mut app, &ctx, vec![Event::Text("High".into())]);
    press(&mut app, Key::Enter);
    let high = Profile {
        class: Class::High,
        ..start
    };
    assert_eq!(app.session.plan().schedule_risk.profiles[&task], high);

    assert_eq!(app.session.schedule(), &original_schedule);
    let row = app.session.plan().index(task).unwrap();
    let mut changes =
        crate::gantt_fields::TaskEdits::new(app.session.plan(), app.session.schedule(), row);
    changes.edit(GanttField::RiskRange, "1d to 8d").unwrap();
    assert!(app.command(changes.finish().pop().unwrap()));
    let custom = Profile {
        range: Some(Range {
            optimistic: "1d".parse().unwrap(),
            pessimistic: "8d".parse().unwrap(),
        }),
        ..high
    };
    assert_eq!(app.session.plan().schedule_risk.profiles[&task], custom);
    let simulation = schedule_risk::simulate(
        app.session.plan(),
        schedule_risk::Options {
            iterations: 60,
            seed: 5,
        },
        |_| true,
    )
    .unwrap();
    let dates = simulation.task_finishes[&task];
    assert!(simulation.task_finishes.contains_key(&TaskId(1)));
    assert!(app.command(Command::ScheduleRisk(Edit::Save(Box::new(
        schedule_risk::SavedRun {
            recorded: chrono::Utc::now(),
            simulation,
        }
    )))));
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("task-forecast.jplan");
    jacaplan_formats::save_native(&path, app.session.plan()).unwrap();
    let reopened = jacaplan_formats::open_native(&path).unwrap();
    assert_eq!(
        reopened
            .schedule_risk
            .current(&reopened)
            .unwrap()
            .simulation
            .task_finishes[&task],
        dates
    );
    let columns = &app.board_layout.view.task_columns;
    assert!(
        !columns
            .iter()
            .any(|column| column.field == GanttField::RiskRange)
    );
    for (field, date) in [
        (GanttField::RiskP50, dates.p50),
        (GanttField::RiskP80, dates.p80),
        (GanttField::RiskP90, dates.p90),
    ] {
        assert!(columns.iter().any(|column| column.field == field));
        assert!(!app.gantt_cell_editable(row, crate::Column::Field(field)));
        assert_eq!(
            crate::gantt_fields::text(&app.session, row, field, false, 0),
            app.session.plan().localisation.date_time(date)
        );
    }
    select_class(&mut app);
    frame(
        &mut app,
        &ctx,
        vec![Event::Paste("Very high\tinvalid".into())],
    );
    assert!(app.error.take().is_some());
    assert_eq!(app.session.plan().schedule_risk.profiles[&task], custom);
    select_class(&mut app);
    frame(&mut app, &ctx, vec![Event::Paste("None".into())]);
    assert!(
        !app.session
            .plan()
            .schedule_risk
            .profiles
            .contains_key(&task)
    );
    assert_eq!(
        crate::gantt_fields::text(&app.session, row, GanttField::RiskP80, false, 0),
        "Stale"
    );
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan().schedule_risk.profiles[&task], custom);
    select_class(&mut app);
    frame(&mut app, &ctx, vec![Event::Paste("Low (-10%/+20%)".into())]);
    assert_eq!(
        app.session.plan().schedule_risk.profiles[&task],
        Profile {
            class: Class::Low,
            ..custom
        }
    );
}

#[test]
fn gantt_adds_milestones_to_the_timeline_and_drag_moves_them_between_bars() {
    use egui::{PointerButton, Pos2};
    use jacaplan_core::{TaskId, TimelineColor};
    let mut app = crate::tests::example_app();
    let ctx = Context::default();
    configure(&ctx);
    let find = |output: egui::FullOutput, label: &str| {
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
    let button = |pos: Pos2, button, pressed| Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let right_click = |app: &mut App, label| {
        let pos = find(frame(app, &ctx, vec![]), label);
        frame(
            app,
            &ctx,
            vec![
                Event::PointerMoved(pos),
                button(pos, PointerButton::Secondary, true),
            ],
        );
        frame(
            app,
            &ctx,
            vec![button(pos, PointerButton::Secondary, false)],
        );
        for _ in 0..5 {
            frame(app, &ctx, vec![]);
        }
    };
    let name = "Release to field";
    let task = TaskId(7);
    right_click(&mut app, name);
    click_label(&mut app, &ctx, "Add to timeline");
    assert!(app.session.plan().timeline[0].entries.contains_key(&task));
    click_label(&mut app, &ctx, "Timeline");
    assert!(app.view == ScheduleView::Timeline);
    right_click(&mut app, name);
    click_label(&mut app, &ctx, "Display as callout");
    assert!(app.session.plan().timeline[0].entries[&task].callout);
    assert_eq!(
        app.session.plan().timeline[0].entries[&task].color,
        TimelineColor::Automatic
    );
    click_label(&mut app, &ctx, "New timeline…");
    click_label(&mut app, &ctx, "Save timeline");
    assert_eq!(app.session.plan().timeline[1].name, "Timeline 2");

    let at = find(frame(&mut app, &ctx, vec![]), name);
    frame(
        &mut app,
        &ctx,
        vec![
            Event::PointerMoved(at),
            button(at, PointerButton::Primary, true),
        ],
    );
    let trigger = at + egui::vec2(0.0, 16.0);
    frame(&mut app, &ctx, vec![Event::PointerMoved(trigger)]);
    let target = find(
        frame(&mut app, &ctx, vec![]),
        "Choose tasks to add to this timeline.",
    );
    frame(&mut app, &ctx, vec![Event::PointerMoved(target)]);
    frame(
        &mut app,
        &ctx,
        vec![button(target, PointerButton::Primary, false)],
    );
    assert!(!app.session.plan().timeline[0].entries.contains_key(&task));
    assert!(app.session.plan().timeline[1].entries[&task].callout);
    assert_eq!(app.session.plan().timeline[1].entries[&task].row, Some(0));
    assert_eq!(
        app.session.schedule().rows[6].start,
        app.session.schedule().rows[6].finish
    );
}

#[test]
fn gantt_task_path_menu_highlights_driving_bars_and_arrows() {
    let mut app = crate::tests::example_app();
    let ctx = Context::default();
    configure(&ctx);
    app.selected = Some(jacaplan_core::TaskId(3));
    click_label(&mut app, &ctx, "Task path");
    click_label(&mut app, &ctx, "Driving predecessors");
    assert!(app.board_layout.view.task_path.driving_predecessors);

    let output = frame(&mut app, &ctx, vec![]);
    let color = Palette::current(&ctx).path_driving;
    assert!(
        output.shapes.iter().any(|shape| {
            matches!(&shape.shape, Shape::Rect(rect) if rect.stroke.color == color)
        })
    );
    assert!(output.shapes.iter().any(|shape| {
        matches!(&shape.shape, Shape::Path(path) if path.stroke.color == egui::epaint::ColorMode::Solid(color))
    }));

    click_label(&mut app, &ctx, "Remove highlighting");
    assert!(app.board_layout.view.task_path.is_empty());
    let output = frame(&mut app, &ctx, vec![]);
    assert!(
        !output.shapes.iter().any(|shape| {
            matches!(&shape.shape, Shape::Rect(rect) if rect.stroke.color == color)
        })
    );
}

#[test]
fn task_and_column_menus_keep_their_actions_accessible() {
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
            .expect("menu command is visible");
        let button = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(app, &ctx, vec![Event::PointerMoved(pos), button(true)]);
        frame(app, &ctx, vec![button(false)]);
        for _ in 0..8 {
            frame(app, &ctx, vec![]);
        }
    };
    click(&mut app, "Columns");
    click(&mut app, "% Complete");
    click(&mut app, "Total Slack");
    assert!(app.board_layout.view.includes_column(7));
    assert!(app.board_layout.view.includes_column(8));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    right_click_task(&mut app, &ctx, TaskId(2));
    click(&mut app, "Organize");
    click(&mut app, "Move down");
    assert_eq!(app.session.plan().index(crate::TaskId(2)), Some(2));

    let narrow = Context::default();
    configure(&narrow);
    let output = narrow.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(820.0, 600.0),
            )),
            ..Default::default()
        },
        |ctx| app.draw(ctx, None),
    );
    assert!(output.shapes.iter().any(|item| matches!(&item.shape, Shape::Text(text)
        if text.galley.job.text == "Tracking" && text.galley.rows.len() == 1 && text.visual_bounding_rect().right() < 820.0)));
    assert!(!output.shapes.iter().any(|item| matches!(&item.shape, Shape::Text(text)
        if matches!(text.galley.job.text.as_str(), "Assign resources" | "Status date…" | "Earned value…"))));

    click(&mut app, "Tracking");
    click(&mut app, "Earned value…");
    assert!(app.earned_value.is_some());
}

#[test]
fn gantt_column_and_divider_drag_resize_the_board() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let header_cell = |output: &egui::FullOutput, name: &str| {
        output
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(shape) if shape.galley.job.text == name => Some(item.clip_rect),
                _ => None,
            })
            .expect("column header is visible")
    };
    let drag = |app: &mut App, from: egui::Pos2, to: egui::Pos2| {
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
        frame(app, &ctx, vec![button(to, false)])
    };

    let initial = frame(&mut app, &ctx, vec![]);
    let name = header_cell(&initial, "Task name");
    let duration = header_cell(&initial, "Duration");
    let name_edge = egui::pos2(name.right() - 1.0, name.center().y);
    let wider = drag(&mut app, name_edge, name_edge + egui::vec2(65.0, 0.0));
    assert!(header_cell(&wider, "Task name").width() > name.width() + 50.0);
    assert!((header_cell(&wider, "Duration").width() - duration.width()).abs() < 1.0);

    let table = header_cell(&wider, "Predecessors");
    let divider = egui::pos2(table.right() + 6.0, table.bottom() + 65.0);
    let wider = drag(&mut app, divider, egui::pos2(1240.0, divider.y));
    let moved_table = header_cell(&wider, "Predecessors");
    assert!(moved_table.right() > table.right() + 50.0);
    let (_, bars) = task_grid_and_bars(&wider, "Task A · Bench setup");
    assert!(bars.first().is_some_and(|&left| left > moved_table.right()));

    // A focused splitter can be nudged repeatedly without changing the selected task.
    let selected = app.selected;
    for _ in 0..2 {
        frame(&mut app, &ctx, vec![key(Key::ArrowLeft, Modifiers::NONE)]);
    }
    let nudged = frame(&mut app, &ctx, vec![]);
    assert!(header_cell(&nudged, "Predecessors").right() < moved_table.right() - 20.0);
    assert_eq!(app.selected, selected);
    assert!(!app.dirty());
}

#[test]
fn gantt_panes_scroll_horizontally_without_moving_each_other() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    app.command(crate::Command::Add {
        after: None,
        name: "Extended build".into(),
        duration: "30d".parse().unwrap(),
        predecessors: vec![crate::TaskId(7)],
    });
    let shape = |output: &egui::FullOutput, label: &str| {
        output
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(text) if text.galley.job.text == label => {
                    Some((text.pos.x, item.clip_rect))
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label} should be visible"))
    };
    let initial = frame(&mut app, &ctx, vec![]);
    let (_, edge) = shape(&initial, "Predecessors");
    let from = egui::pos2(edge.right() + 6.0, edge.bottom() + 68.0);
    let to = from - egui::vec2(140.0, 0.0);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    frame(
        &mut app,
        &ctx,
        vec![Event::PointerMoved(from), button(from, true)],
    );
    frame(&mut app, &ctx, vec![Event::PointerMoved(to)]);
    let narrowed = frame(&mut app, &ctx, vec![button(to, false)]);
    let toggle = || {
        ctx.read_response(egui::Id::new(("summary-toggle", TaskId(1))))
            .unwrap()
            .rect
            .center()
    };
    let arrow = toggle();
    let table_x = shape(&narrowed, "Task name").0;
    let chart_x = task_grid_and_bars(&narrowed, "Extended build").1[0];
    let scroll = |app: &mut App, x, shift| {
        frame(
            app,
            &ctx,
            vec![
                Event::PointerMoved(egui::pos2(x, from.y)),
                Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: if shift {
                        egui::vec2(0.0, -32.0)
                    } else {
                        egui::vec2(-32.0, 0.0)
                    },
                    modifiers: if shift {
                        Modifiers::SHIFT
                    } else {
                        Modifiers::NONE
                    },
                },
            ],
        );
        for _ in 0..10 {
            frame(app, &ctx, vec![]);
        }
        frame(app, &ctx, vec![])
    };
    let left_scrolled = scroll(&mut app, to.x - 100.0, true);
    let new_table_x = shape(&left_scrolled, "Task name").0;
    assert!(new_table_x < table_x - 20.0);
    assert_eq!(
        task_grid_and_bars(&left_scrolled, "Extended build").1[0],
        chart_x
    );

    let right_scrolled = scroll(&mut app, to.x + 180.0, false);
    assert_eq!(shape(&right_scrolled, "Task name").0, new_table_x);
    assert!(task_grid_and_bars(&right_scrolled, "Extended build").1[0] < chart_x - 20.0);
    assert_eq!(toggle(), arrow);
    for collapsed in [true, false] {
        frame(
            &mut app,
            &ctx,
            vec![Event::PointerMoved(arrow), button(arrow, true)],
        );
        frame(&mut app, &ctx, vec![button(arrow, false)]);
        assert_eq!(app.board_layout.collapsed.contains(&TaskId(1)), collapsed);
    }
}

#[test]
fn gantt_drag_selects_rows_and_delete_undo_restores_them_together() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let original = app.session.plan().clone();
    let output = frame(&mut app, &ctx, vec![]);
    let point = |label: &str| {
        output
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(text) if text.galley.job.text == label => {
                    Some(text.pos + text.galley.size() / 2.0)
                }
                _ => None,
            })
            .unwrap()
    };
    let from = point("Task A · Bench setup");
    let to = point("Task B · Validate kit");
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    frame(
        &mut app,
        &ctx,
        vec![Event::PointerMoved(from), button(from, true)],
    );
    frame(&mut app, &ctx, vec![Event::PointerMoved(to)]);
    frame(&mut app, &ctx, vec![button(to, false)]);
    assert_eq!(
        app.baseline_selection(),
        [crate::TaskId(2), crate::TaskId(3)].into()
    );
    assert!(ctx.memory(|memory| memory.has_focus(egui::Id::new((
        "task-cell",
        crate::TaskId(3),
        1usize
    )))));

    frame(&mut app, &ctx, vec![key(Key::Delete, Modifiers::NONE)]);
    click_label(&mut app, &ctx, "Delete");
    assert!(app.session.plan().index(crate::TaskId(2)).is_none());
    assert!(app.session.plan().index(crate::TaskId(3)).is_none());
    assert!(app.session.plan().index(crate::TaskId(4)).is_some());
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(app.session.plan(), &original);

    right_click_label(&mut app, &ctx, "Task B · Validate kit");
    click_label(&mut app, &ctx, "Delete");
    click_label(&mut app, &ctx, "Delete");
    assert!(app.session.plan().index(crate::TaskId(2)).is_some());
    assert!(app.session.plan().index(crate::TaskId(3)).is_none());
}

#[test]
fn row_reorder_moves_selected_gantt_summaries_with_their_children() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    let original = app.session.plan().clone();

    click_label(&mut app, &ctx, "Hardware");
    for _ in 0..3 {
        frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::SHIFT)]);
    }
    assert_eq!(
        app.gantt_row_selection(),
        [TaskId(1), TaskId(2), TaskId(3), TaskId(4)].into()
    );
    drag_table_rows(
        &mut app,
        &ctx,
        "Move task Hardware",
        "Move task Release to field",
        true,
    );

    let ids = app
        .session
        .plan()
        .tasks
        .iter()
        .map(|task| task.id.0)
        .collect::<Vec<_>>();
    assert_eq!(ids, [7, 1, 2, 3, 4, 5, 6]);
    assert_eq!(
        app.gantt_row_selection(),
        [TaskId(1), TaskId(2), TaskId(3), TaskId(4)].into()
    );
    assert!(app.command(crate::Command::Undo));
    assert_eq!(app.session.plan(), &original);
}

#[test]
fn column_presets_can_be_renamed_applied_and_deleted_in_the_project() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let click = |app: &mut App, label| click_label(app, &ctx, label);
    let open = |app: &mut App| {
        click(app, "Columns");
        hover_presaved_submenu(app, &ctx);
    };
    app.board_layout.view.search = "Task A".into();
    app.board_layout.view.filter = jacaplan_core::GanttFilter::Unassigned;
    open(&mut app);
    click(&mut app, "Edit Presaved Columns");
    frame(&mut app, &ctx, vec![Event::Text("Review layout".into())]);
    click(&mut app, "% Complete");
    click(&mut app, "Save preset");
    assert!(app.session.plan().gantt_column_presets.as_ref().unwrap()["Review layout"].columns[7]);

    click_label_at(&mut app, &ctx, "Review layout", 1);
    frame(
        &mut app,
        &ctx,
        vec![
            key(Key::A, Modifiers::COMMAND),
            Event::Text("Progress review".into()),
        ],
    );
    click(&mut app, "Save preset");
    click(&mut app, "Close");
    assert!(
        !app.session
            .plan()
            .gantt_column_presets
            .as_ref()
            .unwrap()
            .contains_key("Review layout")
    );
    let file = tempfile::tempdir().unwrap();
    let path = file
        .path()
        .join(format!("presets.{}", crate::NATIVE_EXTENSION));
    jacaplan_formats::save_native(&path, app.session.plan()).unwrap();
    let reopened = jacaplan_formats::open_native(&path).unwrap();
    assert_eq!(
        reopened.gantt_column_presets,
        app.session.plan().gantt_column_presets
    );

    open(&mut app);
    click(&mut app, "Progress review");
    assert!(app.board_layout.view.columns[7]);
    assert_eq!(app.board_layout.view.search, "Task A");
    assert_eq!(
        app.board_layout.view.filter,
        jacaplan_core::GanttFilter::Unassigned
    );

    open(&mut app);
    click(&mut app, "Edit Presaved Columns");
    click(&mut app, "New preset");
    click(&mut app, "Progress review");
    click(&mut app, "Delete preset");
    assert!(
        !app.session
            .plan()
            .gantt_column_presets
            .as_ref()
            .unwrap()
            .contains_key("Progress review")
    );
}

#[test]
fn keyboard_edit_updates_both_panes_and_undo_restores_them() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let a = "Task A · Bench setup";
    let b = "Task B · Validate kit";
    let before = frame(&mut app, &ctx, vec![]);
    let (a_dates, a_bars) = task_grid_and_bars(&before, a);
    let (b_dates, b_bars) = task_grid_and_bars(&before, b);
    assert!(a_dates.contains(&"09 Jan".into()) && b_dates.contains(&"13 Jan".into()));
    assert_eq!(a_bars.len(), 1);
    frame(&mut app, &ctx, vec![key(Key::F3, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![Event::Text("2".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);

    let changed = frame(&mut app, &ctx, vec![]);
    let (new_a_dates, new_a_bars) = task_grid_and_bars(&changed, a);
    let (new_b_dates, new_b_bars) = task_grid_and_bars(&changed, b);
    assert!(new_a_dates.contains(&"13 Jan".into()) && new_b_dates.contains(&"14 Jan".into()));
    assert_eq!(new_a_bars.len(), 1);
    assert!(new_b_bars[0] > b_bars[0]);

    let undone = frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(task_grid_and_bars(&undone, a), (a_dates, a_bars));
    assert_eq!(task_grid_and_bars(&undone, b), (b_dates, b_bars));
    let redone = frame(&mut app, &ctx, vec![key(Key::Y, Modifiers::COMMAND)]);
    assert_eq!(task_grid_and_bars(&redone, a), (new_a_dates, new_a_bars));
    assert_eq!(app.selected, Some(TaskId(3)));
    assert!(!redone.shapes.iter().any(|item| matches!(&item.shape,
        Shape::Text(text) if text.galley.job.text == "Task details")));
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::ALT)]);
    let inspected = frame(&mut app, &ctx, vec![]);
    assert!(inspected.shapes.iter().any(|item| {
        matches!(&item.shape, Shape::Text(shape)
            if shape.galley.job.text.contains("Driven by Task A")
                && shape.galley.job.text.contains("Wed, 14 Jan"))
    }));
}

#[test]
fn compact_schedule_toolbar_wraps_at_divisions_before_wrapping_buttons() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let render = |app: &mut App, width| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 780.0),
                )),
                ..Default::default()
            },
            |ctx| app.draw(ctx, None),
        )
    };
    let button = |output: &egui::FullOutput, label: &str| {
        output
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(shape) if shape.galley.job.text == label => Some(shape.pos),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label} should be visible"))
    };
    let wide = render(&mut app, 1260.0);
    assert!((button(&wide, "Undo").y - button(&wide, "Details").y).abs() < 2.0);
    let divided = render(&mut app, 960.0);
    let undo = button(&divided, "Undo");
    let tracking = button(&divided, "Tracking");
    let details = button(&divided, "Details");
    let saved_views = button(&divided, "Saved views");
    assert!((undo.y - tracking.y).abs() < 2.0);
    assert!(details.y > tracking.y + 10.0, "{tracking:?} {details:?}");
    assert!(
        (details.y - saved_views.y).abs() < 2.0,
        "{details:?} {saved_views:?}"
    );
    let narrow = render(&mut app, 225.0);
    assert!(button(&narrow, "Tracking").y > button(&narrow, "Undo").y + 10.0);
    assert!(button(&narrow, "Saved views").y > button(&narrow, "Details").y + 10.0);
    for label in [
        "Undo",
        "Redo",
        "Baseline",
        "Tracking",
        "Details",
        "Columns",
        "Saved views",
    ] {
        assert!(button(&narrow, label).x < 205.0, "{label}");
    }
    let wide_again = render(&mut app, 1260.0);
    assert!((button(&wide_again, "Undo").y - button(&wide_again, "Details").y).abs() < 2.0);
}

#[test]
fn gantt_duration_cell_can_change_between_working_and_elapsed_time() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let id = jacaplan_core::TaskId(2);
    app.select(id, false);
    frame(&mut app, &ctx, vec![]);
    let previous = app.session.schedule().clone();
    frame(&mut app, &ctx, vec![key(Key::F3, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![Event::Text("2ed".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.cell_text(id, crate::Column::Duration), "2ed");
    let timing = &app.session.schedule().rows[1];
    assert_eq!(
        (timing.finish.datetime() - timing.start.datetime()).num_hours(),
        48
    );
    assert_eq!(timing.finish.date.to_string(), "2026-01-11");
    assert!(timing.split_gaps.is_empty());
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(*app.session.schedule(), previous);

    for (input, display, partial_minutes) in [("1d 210m", "1d 3h 30m", 210), ("1d3h", "1d 3h", 180)]
    {
        app.select(id, false);
        frame(&mut app, &ctx, vec![key(Key::F3, Modifiers::NONE)]);
        frame(&mut app, &ctx, vec![Event::Text(input.into())]);
        frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
        assert_eq!(app.cell_text(id, crate::Column::Duration), display);
        let plan = app.session.plan();
        let task = &plan.tasks[plan.index(id).unwrap()];
        assert_eq!(
            task.duration.minutes(),
            jacaplan_core::MINUTES_PER_DAY + partial_minutes
        );
    }
}

#[test]
fn editing_a_summary_predecessor_in_the_gantt_reschedules_its_children() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let id = jacaplan_core::TaskId(4);
    app.select(id, false);
    frame(&mut app, &ctx, vec![]);
    let before = app.session.schedule().clone();
    frame(&mut app, &ctx, vec![key(Key::F4, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![Event::Text("2".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.cell_text(id, crate::Column::Predecessors), "2");
    assert_eq!(
        app.session.schedule().rows[4].start.date.to_string(),
        "2026-01-13"
    );
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(*app.session.schedule(), before);
}

#[test]
fn configurable_gantt_filters_rows_and_edits_progress_on_the_selected_task() {
    use jacaplan_core::{GanttFilter, TaskId};
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    frame(&mut app, &ctx, vec![]);
    let search = egui::Id::new("gantt-search");
    ctx.memory_mut(|memory| memory.request_focus(search));
    let filtered = frame(&mut app, &ctx, vec![Event::Text("Bench setup".into())]);
    assert!(filtered.shapes.iter().any(
        |item| matches!(&item.shape, Shape::Text(text) if text.galley.job.text == "Hardware")
    ));
    assert_eq!(app.gantt_rows(), [0, 1]);
    ctx.memory_mut(|memory| memory.surrender_focus(search));
    app.board_layout.view.filter = GanttFilter::Critical;
    app.board_layout.view.columns[7] = true;
    app.board_layout.refresh_view();
    app.select(TaskId(2), false);
    app.start_edit(TaskId(2), crate::Column::Progress);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![Event::Text("50".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    let timing = &app.session.schedule().rows[1];
    assert_eq!(timing.percent_complete, 50);
    assert!(timing.progress_edge().is_some());
    let status = app.session.plan().start;
    app.command(crate::Command::SetStatus {
        date: Some(status),
        reschedule: jacaplan_core::StatusReschedule::KeepSchedule,
    });
    let output = frame(&mut app, &ctx, vec![]);
    assert!(output.shapes.iter().any(
        |item| matches!(&item.shape, Shape::Text(text) if text.galley.job.text == "Status date")
    ));
    app.board_layout.collapsed.insert(TaskId(1));
    assert_eq!(app.gantt_rows(), [0]);
}

#[test]
fn gantt_add_task_below_drafts_one_new_row_at_the_following_outline_level() {
    for (target, collapsed, position, depth) in
        [(2, false, 2, 1), (1, false, 1, 1), (1, true, 3, 0)]
    {
        let ctx = Context::default();
        configure(&ctx);
        let mut app = example_app();
        let original = app.session.plan().clone();
        if collapsed {
            app.board_layout.collapsed.insert(TaskId(target));
        }
        app.select(TaskId(5), false);
        frame(&mut app, &ctx, vec![]);
        right_click_task(&mut app, &ctx, TaskId(target));
        click_label(&mut app, &ctx, "Add task below");

        assert_eq!(app.session.plan(), &original);
        assert!(app.new_task_row.is_some());
        assert_eq!(
            app.board_layout.collapsed.contains(&TaskId(target)),
            collapsed
        );
        frame(&mut app, &ctx, vec![Event::Text("Review fit".into())]);
        frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
        let added = &app.session.plan().tasks[position];
        assert_eq!(added.name, "Review fit");
        assert_eq!(added.depth, depth);
        assert!(app.command(jacaplan_core::Command::Undo));
        assert_eq!(app.session.plan(), &original);
    }
}

#[test]
fn gantt_border_insert_uses_the_next_depth_and_escape_discards_both_drafts() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    let original = app.session.plan().clone();
    let name = &original.tasks[2].name;
    frame(&mut app, &ctx, vec![]);
    right_click_task(&mut app, &ctx, original.tasks[2].id);
    click_label(&mut app, &ctx, "Add task below");
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.new_task_row.is_none());
    assert_eq!(app.session.plan(), &original);
    click_insert(&mut app, &ctx, &original.tasks[0].name, false, 38.0);
    assert!(app.new_task_row.is_some());
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert_eq!(app.session.plan(), &original);
    assert!(!app.session.can_undo());
    click_insert(&mut app, &ctx, name, true, 38.0);
    frame(&mut app, &ctx, vec![Event::Text("At boundary".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.session.plan().tasks[3].name, "At boundary");
    assert_eq!(app.session.plan().tasks[3].depth, original.tasks[3].depth);
}

#[test]
fn gantt_bulk_paste_copy_and_fill_are_desktop_operations() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let start = app.session.plan().start;
    app.load(crate::Plan::new("Batch", start), None);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![key(Key::Insert, Modifiers::NONE)]);
    frame(
        &mut app,
        &ctx,
        vec![Event::Paste("Cut\t2h\r\nFit\t1d\r\n".into())],
    );
    assert_eq!(app.session.plan().tasks.len(), 2);
    let saved = app.session.plan().clone();
    app.select(saved.tasks[0].id, false);
    frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::SHIFT)]);
    frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::SHIFT)]);
    let copied = frame(&mut app, &ctx, vec![Event::Copy]);
    assert!(
        copied
            .platform_output
            .commands
            .iter()
            .any(|command| matches!(command,
        egui::OutputCommand::CopyText(text) if text == "Cut\t2h\nFit\t1d"))
    );
    frame(&mut app, &ctx, vec![key(Key::D, Modifiers::COMMAND)]);
    let tasks = &app.session.plan().tasks;
    assert_eq!(tasks[1].name, "Cut");
    assert_eq!(tasks[1].duration.minutes(), 120);
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(app.session.plan(), &saved);
    frame(
        &mut app,
        &ctx,
        vec![key(Key::Enter, Modifiers::COMMAND | Modifiers::SHIFT)],
    );
    assert_eq!(app.session.plan().tasks.len(), 4);
    assert_eq!(app.session.plan().tasks[2].name, "New task");
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(app.session.plan(), &saved);

    frame(
        &mut app,
        &ctx,
        vec![Event::Paste("Change\t1h\nAlso change\tbad duration".into())],
    );
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("Task row 2"))
    );
    assert_eq!(app.session.plan(), &saved);

    app.error = None;
    app.paste_gantt((0, 5), "2\n1");
    assert!(
        app.error
            .as_deref()
            .is_some_and(|error| error.contains("Circular dependencies"))
    );
    assert_eq!(app.session.plan(), &saved);
}

#[test]
fn gantt_work_table_edits_resource_units_work_and_remaining_work() {
    use jacaplan_core::{
        AssignmentAmount, Command, GanttField, Resource, ResourceId, ResourceKind,
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let task = crate::TaskId(2);
    for name in ["Installer", "Smith, Casey"] {
        assert!(app.command(Command::SaveResource(Resource::new(
            ResourceId(0),
            name,
            ResourceKind::Work,
        ))));
    }
    click_label(&mut app, &ctx, "Columns");
    hover_presaved_submenu(&mut app, &ctx);
    click_label(&mut app, &ctx, "Work");
    assert!(app.board_layout.view.columns[6]);
    assert!(
        app.board_layout
            .view
            .task_columns
            .iter()
            .any(|column| column.field == GanttField::RemainingWork)
    );

    app.start_edit(task, crate::Column::Resources);
    app.edit.as_mut().unwrap().text = "Installer [50%], #2".into();
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.edit.is_none(), "{:?}", app.error);
    assert_eq!(
        app.session.plan().resources.tasks[&task].assignments,
        [
            (ResourceId(1), AssignmentAmount::WorkUnits(5000)),
            (ResourceId(2), AssignmentAmount::WorkUnits(10_000))
        ]
        .into()
    );
    assert_eq!(
        app.cell_text(task, crate::Column::Resources),
        "Installer [50%], #2"
    );

    for (field, text) in [
        (GanttField::Work, "9h"),
        (GanttField::RemainingWork, "270m"),
    ] {
        app.start_edit(task, crate::Column::Field(field));
        app.edit.as_mut().unwrap().text = text.into();
        assert!(app.finish_edit(), "{:?}", app.error);
    }
    assert_eq!(
        app.session.schedule().resources.task_progress[&task]
            .remaining_work
            .minutes(),
        270
    );
    assert!(app.command(Command::Undo));
    assert_eq!(
        app.session.schedule().resources.task_totals[&task]
            .0
            .minutes(),
        540
    );
    app.start_edit(task, crate::Column::Field(GanttField::ActualWork));
    assert!(app.edit.is_none());
}

#[test]
fn summary_priority_follows_nested_tasks_and_undo_restores_mixed_values() {
    use jacaplan_core::{Command, GanttField, Resource, ResourceId, ResourceKind};

    let mut app = example_app();
    let priority = crate::Column::Field(GanttField::Priority);
    let edit = |app: &mut App, id, text: &str| {
        app.start_edit(TaskId(id), priority);
        app.edit.as_mut().unwrap().text = text.into();
        assert!(app.finish_edit(), "{:?}", app.error);
    };
    // Task 1 now contains tasks 2, 3 and summary 4 (with tasks 5 and 6).
    assert!(app.command(Command::Indent(TaskId(4))));
    assert!(app.command(Command::SaveResource(Resource::new(
        ResourceId(0),
        "Installer",
        ResourceKind::Work,
    ))));
    app.start_edit(TaskId(5), crate::Column::Resources);
    app.edit.as_mut().unwrap().text = "Installer [50%]".into();
    assert!(app.finish_edit());
    assert_eq!(app.cell_text(TaskId(1), priority), "500");
    edit(&mut app, 5, "0");
    assert_eq!(app.cell_text(TaskId(4), priority), "Mixed");
    assert_eq!(app.cell_text(TaskId(1), priority), "Mixed");
    let before = app.session.plan().clone();
    app.board_layout.collapsed.insert(TaskId(1));
    edit(&mut app, 1, "1000");
    for id in 1..=6 {
        assert_eq!(app.cell_text(TaskId(id), priority), "1000");
    }
    assert_eq!(app.cell_text(TaskId(7), priority), "500");
    let plan = app.session.plan();
    assert!(!plan.resources.tasks.contains_key(&TaskId(1)));
    assert!(!plan.resources.tasks.contains_key(&TaskId(4)));
    let mut expected = before.resources.tasks[&TaskId(5)].clone();
    expected.planning.priority = 1000;
    assert_eq!(plan.resources.tasks[&TaskId(5)], expected);
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan(), &before);
    assert!(app.command(Command::Redo));
    assert_eq!(app.cell_text(TaskId(1), priority), "1000");

    app.board_layout.collapsed.clear();
    edit(&mut app, 4, "750");
    assert_eq!(app.cell_text(TaskId(4), priority), "750");
    assert_eq!(app.cell_text(TaskId(1), priority), "Mixed");
    edit(&mut app, 1, "");
    assert_eq!(app.cell_text(TaskId(1), priority), "500");
    assert_eq!(app.session.plan().resources.tasks.len(), 1);
}

#[test]
fn summary_priority_paste_respects_explicit_child_values_and_rejects_invalid_input() {
    use jacaplan_core::{Command, GANTT_COLUMNS, GanttField};

    let mut app = example_app();
    app.board_layout.view.task_columns = vec![crate::gantt_fields::column(GanttField::Priority)];
    let priority = crate::Column::Field(GanttField::Priority);
    let original = app.session.plan().clone();
    app.paste_gantt((0, GANTT_COLUMNS), "800\n500");
    assert!(app.error.is_none(), "{:?}", app.error);
    assert_eq!(app.cell_text(TaskId(1), priority), "Mixed");
    assert_eq!(app.cell_text(TaskId(2), priority), "500");
    assert_eq!(app.cell_text(TaskId(3), priority), "800");
    app.paste_gantt((3, GANTT_COLUMNS), "Mixed\n500\n800");
    assert!(app.error.is_none(), "{:?}", app.error);
    assert_eq!(app.cell_text(TaskId(4), priority), "Mixed");
    assert_eq!(app.cell_text(TaskId(6), priority), "800");
    assert!(app.command(Command::Undo));
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan(), &original);
    app.paste_gantt((0, GANTT_COLUMNS), "1001");
    assert!(app.error.is_some());
    assert_eq!(app.session.plan(), &original);
}

#[test]
fn gantt_pastes_task_fields_as_one_undo_step_and_saves_the_column_layout() {
    use jacaplan_core::{Accrual, Command, ConstraintKind, GANTT_COLUMNS, GanttField};

    let mut app = crate::tests::example_app();
    let task = crate::TaskId(2);
    app.board_layout.view.task_columns = [
        GanttField::ConstraintType,
        GanttField::ConstraintDate,
        GanttField::Deadline,
        GanttField::Priority,
        GanttField::FixedCost,
        GanttField::FixedCostAccrual,
    ]
    .into_iter()
    .map(crate::gantt_fields::column)
    .collect();
    app.board_layout.view.task_columns[0].width = 221;
    app.paste_gantt(
        (1, GANTT_COLUMNS),
        "Start no earlier than\t2026-01-13\t2026-01-14\t850\t42.25\tEnd",
    );
    assert!(app.error.is_none(), "{:?}", app.error);
    let plan = app.session.plan();
    let rule = plan.constraint(task).unwrap();
    assert_eq!(rule.kind, ConstraintKind::StartNoEarlier);
    assert_eq!(rule.at.to_string(), "2026-01-13 08:00:00");
    assert_eq!(
        plan.deadline(task).unwrap().to_string(),
        "2026-01-14 17:00:00"
    );
    assert_eq!(plan.resources.tasks[&task].planning.priority, 850);
    assert_eq!(plan.fixed_cost(task).cents, 4225);
    assert_eq!(plan.fixed_cost(task).accrual, Accrual::Finish);

    let snapshot = plan.clone();
    app.paste_gantt((1, GANTT_COLUMNS + 2), "2026-01-15\t1001");
    assert!(app.error.is_some());
    assert_eq!(app.session.plan(), &snapshot);
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan().constraint(task), None);
    assert_eq!(app.session.plan().fixed_cost(task).cents, 0);
    assert!(app.command(Command::Redo));
    let view = app.board_layout.snapshot();
    assert!(app.command(Command::SaveGanttView {
        name: "Scheduling".into(),
        view: Some(view.clone())
    }));
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("plan.jplan");
    jacaplan_formats::save_native(&path, app.session.plan()).unwrap();
    let (reopened, _) = jacaplan_formats::open_native_snapshot(&path).unwrap();
    assert_eq!(reopened.gantt_views["Scheduling"], view);
}

#[test]
fn gantt_successor_and_task_mode_edits_recalculate_the_schedule() {
    use jacaplan_core::{GanttField, LinkType, TaskMode};

    let mut app = crate::tests::example_app();
    let task = crate::TaskId(2);
    let old_successor = crate::TaskId(3);
    let new_successor = crate::TaskId(5);
    let edit = |app: &mut App, field, text: &str| {
        app.start_edit(task, crate::Column::Field(field));
        app.edit.as_mut().unwrap().text = text.into();
        app.finish_edit()
    };
    assert!(
        edit(&mut app, GanttField::Successors, "5SS+2h"),
        "{:?}",
        app.error
    );
    let plan = app.session.plan();
    assert!(
        plan.tasks[plan.index(old_successor).unwrap()]
            .predecessors
            .is_empty()
    );
    let link = plan
        .dependencies(&plan.tasks[plan.index(new_successor).unwrap()])
        .next()
        .unwrap();
    assert_eq!(link.predecessor, task);
    assert_eq!(link.link.kind, LinkType::StartStart);
    assert_eq!(link.link.lag, 120);
    assert_eq!(
        app.session.schedule().rows[plan.index(new_successor).unwrap()]
            .start
            .time,
        chrono::NaiveTime::from_hms_opt(10, 0, 0).unwrap()
    );

    assert!(edit(&mut app, GanttField::Mode, "Manual"));
    let index = app.session.plan().index(task).unwrap();
    assert_eq!(app.session.schedule().rows[index].mode, TaskMode::Manual);
    assert!(edit(&mut app, GanttField::Mode, "Automatic"));
    assert_eq!(app.session.schedule().rows[index].mode, TaskMode::Automatic);
    assert!(!edit(&mut app, GanttField::Successors, "2"));
    assert_eq!(
        app.cell_text(task, crate::Column::Field(GanttField::Successors)),
        "5SS+2h"
    );
}

#[test]
fn custom_field_summary_calculates_from_editable_gantt_cells() {
    use jacaplan_core::{CustomFieldId, FieldKind, FieldRollup, FieldScope, TaskId};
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
    frame(&mut app, &ctx, vec![Event::Text("Effort points".into())]);
    click_label(&mut app, &ctx, "None");
    click_label(&mut app, &ctx, "Sum");
    click_label(&mut app, &ctx, "Save field");
    let field = CustomFieldId::slot(FieldScope::Task, FieldKind::Number, 1).unwrap();
    assert_eq!(
        app.session.plan().custom_fields[&field].definition.rollup,
        FieldRollup::Sum
    );
    app.paste_gantt((1, jacaplan_core::GANTT_COLUMNS), "4.5\n3");
    assert!(app.error.is_none(), "{:?}", app.error);
    let output = frame(&mut app, &ctx, vec![]);
    assert!(
        output.shapes.iter().any(
            |shape| matches!(&shape.shape, Shape::Text(text) if text.galley.job.text == "7.5")
        )
    );
    app.start_edit(TaskId(1), crate::Column::Custom(field));
    assert!(app.edit.is_none());
    app.start_edit(TaskId(2), crate::Column::Custom(field));
    assert!(app.edit.is_some());
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    click_label(&mut app, &ctx, "Columns");
    click_label(&mut app, &ctx, "Custom fields…");
    click_label(&mut app, &ctx, "New field");
    click_label(&mut app, &ctx, "Effort points · Number1");
    let output = frame(&mut app, &ctx, vec![]);
    assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, Shape::Text(text) if text.galley.job.text == "Project summary · 7.5")));
}

#[test]
fn gantt_links_scheduling_rules_and_baseline_are_editable_in_the_desktop() {
    use jacaplan_core::{ConstraintKind, LinkType, TaskId};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    app.select(TaskId(3), false);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![key(Key::F4, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![Event::Text("2SS+2h".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    let link = app.session.plan().link(TaskId(3), TaskId(2));
    assert_eq!(link.kind, LinkType::StartStart);
    assert_eq!(link.lag, 120);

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
            .unwrap_or_else(|| panic!("{label} is visible"));
        let mouse = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(app, &ctx, vec![Event::PointerMoved(pos), mouse(true)]);
        frame(app, &ctx, vec![mouse(false)]);
        for _ in 0..8 {
            frame(app, &ctx, vec![]);
        }
    };
    click(&mut app, "Baseline");
    click(&mut app, "Set baseline");
    let saved = app.session.plan().baseline.as_ref().unwrap().tasks[&TaskId(3)]
        .start
        .unwrap();
    assert!(app.tracking);

    app.select(TaskId(3), false);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::ALT)]);
    for _ in 0..8 {
        frame(&mut app, &ctx, vec![]);
    }
    click(&mut app, "Scheduling");
    click(&mut app, "Scheduling rules");
    click(&mut app, "Project default");
    click(&mut app, "Start no earlier than");
    click(&mut app, "YYYY-MM-DD HH:MM");
    frame(&mut app, &ctx, vec![Event::Text("2026-01-13 10:00".into())]);
    click(&mut app, "Optional · YYYY-MM-DD HH:MM");
    frame(&mut app, &ctx, vec![Event::Text("2026-01-13".into())]);
    click(&mut app, "Save changes");
    assert_eq!(
        app.session.plan().constraint(TaskId(3)).unwrap().kind,
        ConstraintKind::StartNoEarlier
    );
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.task_information.is_none());
    assert_eq!(
        app.session.plan().baseline.as_ref().unwrap().tasks[&TaskId(3)].start,
        Some(saved)
    );
    let row = &app.session.schedule().rows[2];
    assert!(row.start.datetime() > saved && row.deadline_missed);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::ALT)]);
    let output = frame(&mut app, &ctx, vec![]);
    assert!(
        output
            .shapes
            .iter()
            .any(|item| matches!(&item.shape, Shape::Text(shape)
        if shape.galley.job.text.contains("Start +") && shape.galley.job.text.contains("Cost")))
    );
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);

    let current_finish = app.session.schedule().finish.unwrap().datetime();
    crate::tests::open_project_menu(&mut app, &ctx);
    click(&mut app, "Configure Project");
    click(&mut app, "Start date");
    click(&mut app, "Finish date");
    click(&mut app, "Monday");
    click(&mut app, "Wednesday");
    click(&mut app, "Apply changes");
    assert_eq!(app.session.plan().finish_anchor, Some(current_finish));
    assert_eq!(app.session.plan().report_week_start, chrono::Weekday::Wed);
    assert_eq!(
        app.session.schedule().finish.unwrap().datetime(),
        current_finish
    );

    click(&mut app, "Baseline");
    click(&mut app, "Baseline 7");
    click(&mut app, "Set baseline");
    assert_eq!(app.baseline_slot, 7);
    assert_eq!(
        app.session.plan().baseline_at(7).unwrap().finish,
        Some(current_finish)
    );
    assert_eq!(
        app.session.plan().baseline_at(0).unwrap().tasks[&TaskId(3)].start,
        Some(saved)
    );
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::ALT)]);
    let output = frame(&mut app, &ctx, vec![]);
    assert!(output.shapes.iter().any(|item| matches!(&item.shape,
        Shape::Text(shape) if shape.galley.job.text == "Baseline 7 variance")));
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);

    click(&mut app, "Baseline");
    click(&mut app, "Baseline 8");
    click(&mut app, "Set for selected tasks…");
    click(&mut app, "#5  Draft field guide");
    click(&mut app, "Save selected tasks");
    let saved_tasks = &app.session.plan().baseline_at(8).unwrap().tasks;
    assert_eq!(
        saved_tasks.keys().copied().collect::<Vec<_>>(),
        [TaskId(3), TaskId(5)]
    );

    click(&mut app, "Baseline");
    click(&mut app, "Clear for selected tasks…");
    click(&mut app, "Clear selected tasks");
    let saved_tasks = &app.session.plan().baseline_at(8).unwrap().tasks;
    assert_eq!(saved_tasks.keys().copied().collect::<Vec<_>>(), [TaskId(5)]);
}

#[test]
fn multiple_baselines_draw_separate_lanes_and_keep_live_bars_editable() {
    use jacaplan_core::{Command, TaskId};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let saved_on = app.session.plan().start;
    for slot in 0..3 {
        assert!(app.command(Command::CaptureBaselineSlot { slot, saved_on }));
    }
    assert!(app.command(Command::Edit {
        id: TaskId(2),
        name: "Task A · Bench setup".into(),
        duration: "2d".parse().unwrap(),
        predecessors: vec![],
    }));
    assert!(app.command(Command::CaptureBaselineSlot { slot: 10, saved_on }));
    let original = app.session.plan().clone();
    let click = |app: &mut App, label| click_label(app, &ctx, label);
    click(&mut app, "Baseline");
    click(&mut app, "Compare baselines…");
    assert_eq!(
        app.baseline_comparison
            .as_ref()
            .unwrap()
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        [0, 1, 2],
    );
    click(&mut app, "Baseline 1");
    click(&mut app, "Baseline 2");
    click(&mut app, "Baseline 10");
    click(&mut app, "Show baselines");
    assert_eq!(
        app.displayed_baselines()
            .map(|(slot, _)| slot)
            .collect::<Vec<_>>(),
        [0, 10],
    );
    assert_eq!(app.session.plan(), &original);
    let output = frame(&mut app, &ctx, vec![]);
    let lines = |slot: usize| {
        output
            .shapes
            .iter()
            .filter_map(|shape| match shape.shape {
                Shape::LineSegment { points, stroke }
                    if stroke.color == Palette::LIGHT.baseline[slot] && stroke.width == 4.0 =>
                {
                    Some(points)
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let old = lines(0);
    let recent = lines(10);
    assert_eq!(old.len(), recent.len());
    let ([start, finish], [old_start, old_finish]) = (recent[1], old[1]);
    assert_eq!(start.y - old_start.y, 8.0);
    assert_eq!(start.x, old_start.x);
    assert!(finish.x > old_finish.x);
    click(&mut app, "Baseline 10");
    assert_eq!(app.focused_baseline().unwrap().0, 10);

    let drag = |app: &mut App, at: egui::Pos2| {
        let to = at + egui::vec2(app.scale, 0.0);
        let mouse = |pos, pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(app, &ctx, vec![Event::PointerMoved(at), mouse(at, true)]);
        frame(app, &ctx, vec![Event::PointerMoved(to)]);
        frame(app, &ctx, vec![mouse(to, false)]);
    };
    let mid = egui::pos2((start.x + finish.x) * 0.5, start.y);
    drag(&mut app, mid);
    assert_eq!(app.session.plan(), &original);
    drag(&mut app, mid - egui::vec2(0.0, 20.0));
    assert_eq!(app.error, None);
    assert_ne!(app.session.plan(), &original);
    assert!(app.session.plan().baselines().eq(original.baselines()));
    click(&mut app, "Baseline");
    click(&mut app, "Track selected baseline only");
    assert_eq!(app.displayed_baselines().next().unwrap().0, 10);
    assert_eq!(app.displayed_baselines().count(), 1);
}

#[test]
fn interim_dates_are_saved_compared_and_cleared_from_the_gantt() {
    use jacaplan_core::{Command, TaskId};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let saved_on = app.session.plan().start;
    assert!(app.command(Command::CaptureBaselineSlot { slot: 6, saved_on }));
    assert!(app.command(Command::Edit {
        id: TaskId(2),
        name: "Task A · Bench setup".into(),
        duration: "3h".parse().unwrap(),
        predecessors: vec![],
    }));
    let click = |app: &mut App, label| click_label(app, &ctx, label);
    click(&mut app, "Baseline");
    click(&mut app, "Interim plans…");
    click(&mut app, "Current schedule");
    click(&mut app, "Baseline 6");
    click(&mut app, "Selected tasks");
    click(&mut app, "Save interim plan");

    let plan = app.session.plan();
    let original = &plan.baseline_at(6).unwrap().tasks[&TaskId(2)];
    let (slot, interim) = app.displayed_interim().unwrap();
    assert_eq!(slot, 1);
    assert_eq!(interim.tasks.len(), 1);
    assert_eq!(interim.tasks[&TaskId(2)].finish, original.finish);
    assert_ne!(
        interim.tasks[&TaskId(2)].finish,
        Some(app.session.schedule().rows[1].finish.datetime())
    );
    let gantt = frame(&mut app, &ctx, vec![]);
    assert!(gantt.shapes.iter().any(|shape| matches!(&shape.shape,
        Shape::LineSegment { stroke, .. } if stroke.color == Palette::LIGHT.interim && stroke.width == 4.0)));
    app.open_task_information(TaskId(2), &ctx);
    assert!(app.task_information.is_some());
    for _ in 0..8 {
        frame(&mut app, &ctx, vec![]);
    }
    let output = frame(&mut app, &ctx, vec![]);
    let labels: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            Shape::Text(text) => Some(text.galley.job.text.as_str()),
            _ => None,
        })
        .collect();
    assert!(labels.contains(&"Start1 / Finish1 variance"), "{labels:?}");
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);

    click(&mut app, "Baseline");
    click(&mut app, "Hide interim dates");
    assert!(app.displayed_interim().is_none());
    click(&mut app, "Baseline");
    click(&mut app, "Interim plans…");
    click(&mut app, "Start2 / Finish2");
    click(&mut app, "Start1 / Finish1");
    click(&mut app, "Clear dates");
    assert!(app.session.plan().interim_plans.is_empty());
    assert!(app.session.plan().baseline_at(6).is_some());
}

#[test]
fn gantt_zoom_out_reaches_a_readable_multi_year_timescale() {
    use crate::{Command, NaiveDate, Plan};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let start = NaiveDate::from_ymd_opt(2027, 1, 11).unwrap();
    app.load(Plan::new("Long project", start), None);
    assert!(app.command(Command::Add {
        after: None,
        name: "Warehouse fleet development".into(),
        duration: "520d".parse().unwrap(),
        predecessors: vec![],
    }));
    let has_label = |output: &egui::FullOutput, label| {
        output.shapes.iter().any(|item| {
            matches!(&item.shape,
                Shape::Text(text) if text.galley.job.text == label
            )
        })
    };

    app.scale = 15.0;
    click_label(&mut app, &ctx, "−");
    assert!(app.scale < 15.0);
    assert!(has_label(&frame(&mut app, &ctx, vec![]), "Jan 2027"));

    app.scale = 2.0;
    click_label(&mut app, &ctx, "−");
    assert!(has_label(&frame(&mut app, &ctx, vec![]), "Jun"));

    app.scale = 0.25;
    app.timeline_offset = 400.0;
    click_label(&mut app, &ctx, "−");
    assert_eq!(app.scale, 0.2);
    assert_eq!(app.timeline_offset, 0.0);
    let output = frame(&mut app, &ctx, vec![]);
    assert!(has_label(&output, "Q3"));
    assert!(has_label(&output, "2027"));
    assert!(has_label(&output, "2028"));

    click_label(&mut app, &ctx, "+");
    assert!(app.scale > 0.2);
}

#[test]
fn gantt_zoom_in_shows_hourly_ticks_and_the_date() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let start = crate::NaiveDate::from_ymd_opt(2027, 1, 11).unwrap();
    app.load(crate::Plan::new("Hourly schedule", start), None);
    app.scale = 800.0;
    click_label(&mut app, &ctx, "+");

    let output = frame(&mut app, &ctx, vec![]);
    for label in ["Mon 11 Jan 2027", "00:00", "01:00"] {
        assert!(
            output.shapes.iter().any(|item| {
                matches!(&item.shape, Shape::Text(text) if text.galley.job.text == label)
            }),
            "missing {label}"
        );
    }
}

#[test]
fn hourly_gantt_collapse_toggle_wraps_after_the_legend_when_space_runs_out() {
    for (width, fits) in [(1260.0, true), (350.0, false)] {
        let ctx = Context::default();
        configure(&ctx);
        let mut app = example_app();
        app.scale = 1200.0;
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 780.0),
                )),
                ..Default::default()
            },
            |ctx| app.draw(ctx, None),
        );
        let text_rect = |label| {
            output
                .shapes
                .iter()
                .find_map(|item| match &item.shape {
                    Shape::Text(text) if text.galley.job.text == label => {
                        Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {label} at width {width}"))
        };
        let legend = text_rect("In progress");
        let toggle = text_rect("Collapse:");

        if fits {
            assert!(toggle.left() > legend.right());
            assert!(toggle.y_range().intersects(legend.y_range()));
        } else {
            assert!(toggle.top() > legend.bottom());
        }
        assert!(text_rect("Hours").right() <= width);
    }
}

#[test]
fn hourly_gantt_shades_and_collapses_gaps_in_the_project_calendar() {
    use jacaplan_core::{Shift, WorkingCalendar};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let start = crate::NaiveDate::from_ymd_opt(2027, 1, 11).unwrap();
    let mut plan = crate::Plan::new("Shifts", start);
    let mut calendar = WorkingCalendar::default();
    calendar.week[0] = Some(vec![
        Shift {
            start: 60,
            finish: 180,
        },
        Shift {
            start: 240,
            finish: 420,
        },
    ]);
    plan.resources
        .calendars
        .insert("Split shifts".into(), calendar);
    plan.resources.project_calendar = Some("Split shifts".into());
    app.load(plan, None);
    app.scale = 1200.0;

    let labelled = |output: &egui::FullOutput, label: &str| {
        output.shapes.iter().find_map(|item| match &item.shape {
            Shape::Text(text) if text.galley.job.text == label => Some(text.pos.x),
            _ => None,
        })
    };
    let expanded = frame(&mut app, &ctx, vec![]);
    let expanded_gap =
        labelled(&expanded, "04:00").unwrap() - labelled(&expanded, "02:00").unwrap();
    assert!(labelled(&expanded, "03:00").is_some());
    assert!(expanded.shapes.iter().any(|item| {
        matches!(&item.shape, Shape::Rect(rect) if rect.fill == Palette::LIGHT.nonworking
            && (rect.rect.width() - 50.0).abs() < 0.1)
    }));

    click_label(&mut app, &ctx, "Hours");
    let collapsed = frame(&mut app, &ctx, vec![]);
    let collapsed_gap =
        labelled(&collapsed, "04:00").unwrap() - labelled(&collapsed, "02:00").unwrap();
    assert!(labelled(&collapsed, "03:00").is_none());
    assert!((expanded_gap - collapsed_gap - 50.0).abs() < 0.1);

    click_label(&mut app, &ctx, "Hours");
    assert!(labelled(&frame(&mut app, &ctx, vec![]), "03:00").is_some());
}

#[test]
fn gantt_hours_collapse_days_without_changing_the_days_checkbox() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let sunday = crate::NaiveDate::from_ymd_opt(2027, 1, 10).unwrap();
    app.load(crate::Plan::new("Weekend", sunday), None);
    app.scale = 1200.0;
    let visible = |app: &mut App, label| {
        frame(app, &ctx, vec![])
            .shapes
            .iter()
            .any(|item| matches!(&item.shape, Shape::Text(text) if text.galley.job.text == label))
    };

    for days_checked in [false, true] {
        if days_checked {
            click_label(&mut app, &ctx, "Days");
        }
        click_label(&mut app, &ctx, "Hours");
        app.timeline_offset = 0.0;
        assert!(!visible(&mut app, "Sun 10 Jan 2027"));
        assert!(visible(&mut app, "08:00"));

        click_label(&mut app, &ctx, "Days");
        click_label(&mut app, &ctx, "Hours");
        app.timeline_offset = 0.0;
        assert_eq!(visible(&mut app, "Sun 10 Jan 2027"), !days_checked);
        assert!(visible(&mut app, "00:00"));
    }
}

#[test]
fn gantt_remembers_collapse_settings_and_columns_after_reopening() {
    use jacaplan_core::{
        Command, CustomColumn, CustomFieldId, FieldDefinition, FieldKind, FieldScope, GanttField,
    };

    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("gantt-layout.json");
    let ctx = Context::default();
    configure(&ctx);
    let sunday = crate::NaiveDate::from_ymd_opt(2027, 1, 10).unwrap();
    let mut app = App::new();
    app.load(crate::Plan::new("Weekend", sunday), None);
    let field = CustomFieldId::slot(FieldScope::Task, FieldKind::Text, 1).unwrap();
    assert!(app.command(Command::SaveCustomField {
        field,
        definition: Some(FieldDefinition {
            name: "Zone".into(),
            ..Default::default()
        }),
    }));
    app.scale = 1200.0;
    click_label(&mut app, &ctx, "Days");
    click_label(&mut app, &ctx, "Hours");
    let view = &mut app.board_layout.view;
    view.columns[2] = false;
    view.task_columns
        .push(crate::gantt_fields::column(GanttField::Priority));
    view.custom_columns.push(CustomColumn::new(field));

    let plan = app.session.plan().clone();
    let mut preferences = crate::board::GanttPreferences::load(file.clone());
    preferences.update(&app.board_layout, &plan).unwrap();

    let mut restarted = App::new();
    restarted.gantt_preferences = Some(crate::board::GanttPreferences::load(file));
    let mut different = plan.clone();
    different
        .custom_fields
        .get_mut(&field)
        .unwrap()
        .definition
        .name = "Other field".into();
    restarted.load(different, None);
    assert!(restarted.board_layout.view.custom_columns.is_empty());

    restarted.load(plan, None);
    assert!(!restarted.board_layout.view.columns[2]);
    assert_eq!(
        restarted.board_layout.view.task_columns[0].field,
        GanttField::Priority
    );
    assert_eq!(restarted.board_layout.view.custom_columns[0].field, field);

    restarted.scale = 1200.0;
    let ctx = Context::default();
    configure(&ctx);
    let visible = |app: &mut App, label| {
        frame(app, &ctx, vec![])
            .shapes
            .iter()
            .any(|item| matches!(&item.shape, Shape::Text(text) if text.galley.job.text == label))
    };
    assert!(visible(&mut restarted, "08:00"));
    click_label(&mut restarted, &ctx, "Hours");
    restarted.timeline_offset = 0.0;
    assert!(visible(&mut restarted, "00:00"));
    assert!(!visible(&mut restarted, "Sun 10 Jan 2027"));
}

#[test]
fn gantt_collapses_hours_at_day_scale_and_keeps_dates_past_a_trailing_closure() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let start = crate::NaiveDate::from_ymd_opt(2027, 1, 8).unwrap();
    let mut plan = crate::Plan::new("Holiday closure", start);
    for date in start.iter_days().skip(1).take(10) {
        plan.calendar.holidays.insert(date, "Closure".into());
    }
    app.load(plan, None);
    app.scale = 96.0;

    click_label(&mut app, &ctx, "Hours");
    assert_eq!(app.timeline_offset, 8.0 / 24.0);
    click_label(&mut app, &ctx, "Hours");
    click_label(&mut app, &ctx, "Days");
    let output = frame(&mut app, &ctx, vec![]);
    for label in ["08", "19", "20"] {
        assert!(
            output.shapes.iter().any(|item| {
                matches!(&item.shape, Shape::Text(text) if text.galley.job.text == label)
            }),
            "missing date {label}"
        );
    }
}

#[test]
fn gantt_type_to_edit_keeps_the_first_character_in_existing_and_new_tasks() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();

    click_label(&mut app, &ctx, "Task A · Bench setup");
    frame(&mut app, &ctx, vec![Event::Text("N".into())]);
    frame(&mut app, &ctx, vec![Event::Text("ew".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.session.plan().tasks[1].name, "New");

    click_label(&mut app, &ctx, "Release to field");
    frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::NONE)]);
    assert!(app.new_task_row.is_none());
    frame(&mut app, &ctx, vec![Event::Text("N".into())]);
    assert!(app.new_task_row.is_some());
    frame(&mut app, &ctx, vec![Event::Text("ext task".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.session.plan().tasks.last().unwrap().name, "Next task");
}

fn task_name_click_point(app: &mut App, ctx: &Context, index: usize) -> egui::Pos2 {
    let output = frame_with_time(app, ctx, vec![], Some(0.0));
    let label = output
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(text) if text.galley.job.text == "Task A · Bench setup" => Some(text),
            _ => None,
        })
        .expect("task name is visible");
    let cursor = label
        .galley
        .pos_from_cursor(egui::text::CCursor::new(index));
    label.pos + egui::vec2(cursor.left(), label.galley.size().y * 0.5)
}

fn click_task_name_at(app: &mut App, ctx: &Context, pos: egui::Pos2, time: f64) {
    let button = |pressed| Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    frame_with_time(
        app,
        ctx,
        vec![Event::PointerMoved(pos), button(true)],
        Some(time - 0.02),
    );
    frame_with_time(app, ctx, vec![button(false)], Some(time));
}

#[test]
fn gantt_editors_align_with_single_line_row_text() {
    use crate::Column;

    let task = TaskId(3);
    for column in [
        Column::Name,
        Column::Duration,
        Column::Start,
        Column::Finish,
    ] {
        let ctx = Context::default();
        configure(&ctx);
        let mut app = example_app();
        let name = app.cell_text(task, Column::Name);
        let edit_text = app.cell_text(task, column);
        // Start and Finish display two lines, but their editor is one line
        // using the same font and vertical centre as Duration.
        let display_text = if matches!(column, Column::Start | Column::Finish) {
            app.cell_text(task, Column::Duration)
        } else {
            edit_text.clone()
        };
        let before = frame(&mut app, &ctx, vec![]);
        let row_y = before
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(text) if text.galley.job.text == name => Some(text.pos.y),
                _ => None,
            })
            .expect("task row is visible");
        let baseline = |output: &egui::FullOutput, label: &str| {
            output
                .shapes
                .iter()
                .filter_map(|item| match &item.shape {
                    Shape::Text(text)
                        if text.galley.job.text == label && (text.pos.y - row_y).abs() < 14.0 =>
                    {
                        let row = &text.galley.rows[0];
                        Some((text.pos.x, text.pos.y + row.pos.y + row.glyphs[0].pos.y))
                    }
                    _ => None,
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .unwrap_or_else(|| panic!("{label} is visible in the task row"))
                .1
        };
        let before_y = baseline(&before, &display_text);
        assert!(app.start_edit(task, column));
        let after = frame(&mut app, &ctx, vec![]);
        let after_y = baseline(&after, &edit_text);
        assert!(
            (before_y - after_y).abs() <= 0.5,
            "{column:?}: {before_y} -> {after_y}"
        );
    }
}

#[test]
fn gantt_shows_date_entry_help_without_repeating_the_task_name_on_hover() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    let name = "Task A · Bench setup";
    let name_pos = task_name_click_point(&mut app, &ctx, 5);
    frame_with_time(
        &mut app,
        &ctx,
        vec![Event::PointerMoved(name_pos)],
        Some(1.0),
    );
    let hovered = frame_with_time(&mut app, &ctx, vec![], Some(1.3));
    assert_eq!(
        hovered
            .shapes
            .iter()
            .filter(|item| {
                matches!(&item.shape, Shape::Text(text) if text.galley.job.text == name)
            })
            .count(),
        1
    );

    let start = hovered
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(text) if text.galley.job.text == "Start" => Some(egui::pos2(
                text.pos.x + text.galley.size().x / 2.0,
                name_pos.y,
            )),
            _ => None,
        })
        .expect("Start column is visible");
    frame_with_time(&mut app, &ctx, vec![Event::PointerMoved(start)], Some(1.5));
    let moved = frame_with_time(&mut app, &ctx, vec![], Some(1.8));
    assert!(moved.shapes.iter().any(|item| {
        matches!(&item.shape, Shape::Text(text) if text.galley.job.text.contains("Clear the cell to restore the automatic date"))
    }));
}

#[test]
fn gantt_second_click_edits_at_the_clicked_character() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    let position = task_name_click_point(&mut app, &ctx, 5);
    click_task_name_at(&mut app, &ctx, position, 1.0);
    assert!(app.edit.is_none());

    click_task_name_at(&mut app, &ctx, position, 1.5);
    assert!(
        app.edit
            .as_ref()
            .is_some_and(|editor| editor.column == crate::Column::Name)
    );
    assert!(app.task_information.is_none());
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![Event::Text("new ".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.session.plan().tasks[1].name, "Task new A · Bench setup");
}

#[test]
fn gantt_text_selection_tracks_x_below_the_glyphs() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    let from = task_name_click_point(&mut app, &ctx, 5) + egui::vec2(0.0, 12.0);
    let to = task_name_click_point(&mut app, &ctx, 9) + egui::vec2(0.0, 12.0);
    assert!(app.start_edit(TaskId(2), crate::Column::Name));
    frame_with_time(&mut app, &ctx, vec![], Some(1.0));

    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    frame_with_time(
        &mut app,
        &ctx,
        vec![Event::PointerMoved(from), button(from, true)],
        Some(1.5),
    );
    frame_with_time(&mut app, &ctx, vec![Event::PointerMoved(to)], Some(1.6));
    frame_with_time(&mut app, &ctx, vec![button(to, false)], Some(1.7));
    frame(&mut app, &ctx, vec![Event::Text("X".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.session.plan().tasks[1].name, "Task XBench setup");
}

#[test]
fn gantt_fast_double_click_opens_task_information_even_after_selection() {
    for already_selected in [false, true] {
        let ctx = Context::default();
        configure(&ctx);
        let mut app = example_app();
        let position = task_name_click_point(&mut app, &ctx, 5);
        click_task_name_at(&mut app, &ctx, position, 1.0);
        assert!(app.edit.is_none());
        if already_selected {
            click_task_name_at(&mut app, &ctx, position, 1.5);
            assert!(app.edit.is_some());
        }
        click_task_name_at(
            &mut app,
            &ctx,
            position,
            if already_selected { 1.6 } else { 1.1 },
        );
        assert_eq!(
            app.task_information.as_ref().map(|info| info.id),
            Some(TaskId(2))
        );
        assert!(app.edit.is_none());
    }
}

#[test]
fn gantt_cells_and_the_new_task_row_are_editable() {
    let mut app = crate::tests::example_app();
    let ctx = Context::default();
    configure(&ctx);
    let click_text = |app: &mut App, label: &str| {
        let displayed = frame(app, &ctx, vec![]);
        let pos = displayed
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(shape) if shape.galley.job.text == label => {
                    Some(shape.pos + shape.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("Gantt cell is visible");
        let button = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(app, &ctx, vec![Event::PointerMoved(pos), button(true)]);
        frame(app, &ctx, vec![button(false)]);
        frame(app, &ctx, vec![]);
    };

    click_text(&mut app, "Task A · Bench setup");
    frame(&mut app, &ctx, vec![key(Key::F2, Modifiers::NONE)]);
    assert_eq!(
        app.edit.as_ref().map(|cell| cell.column),
        Some(crate::Column::Name)
    );
    frame(&mut app, &ctx, vec![Event::Text("Prepare bench".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.session.plan().tasks[1].name, "Prepare bench");
    assert_eq!(app.selected, Some(TaskId(3)));

    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::SHIFT)]);
    assert_eq!(app.selected, Some(TaskId(2)));
    frame(&mut app, &ctx, vec![key(Key::Tab, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![Event::Text("2d".into())]);
    assert_eq!(
        app.edit.as_ref().map(|cell| cell.column),
        Some(crate::Column::Duration)
    );
    frame(&mut app, &ctx, vec![key(Key::ArrowLeft, Modifiers::NONE)]);
    assert_eq!(
        app.edit.as_ref().map(|cell| cell.column),
        Some(crate::Column::Duration)
    );
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(app.session.plan().tasks[1].duration.minutes(), 960);
    assert_eq!(app.selected, Some(crate::TaskId(3)));
    let before = app.session.plan().tasks.len();
    click_text(&mut app, "New task name");
    assert!(app.new_task_row.is_some());
    assert_eq!(app.session.plan().tasks.len(), before);
    frame(&mut app, &ctx, vec![Event::Text("Audit kit".into())]);
    frame(&mut app, &ctx, vec![key(Key::Tab, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![Event::Text("2h".into())]);
    frame(&mut app, &ctx, vec![key(Key::Tab, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![Event::Text("3".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    let plan = app.session.plan();
    assert_eq!(plan.tasks.len(), before + 1);
    let task = plan.tasks.last().unwrap();
    assert_eq!(task.name, "Audit kit");
    assert_eq!(task.duration.minutes(), 120);
    assert_eq!(task.predecessors, vec![crate::TaskId(3)]);
    assert_eq!(task.depth, 0);
    assert_eq!(app.session.schedule().rows.len(), before + 1);

    frame(&mut app, &ctx, vec![key(Key::Insert, Modifiers::NONE)]);
    assert!(app.new_task_row.is_some());
    frame(&mut app, &ctx, vec![Event::Text("Discard this".into())]);
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.new_task_row.is_none());
    assert_eq!(app.session.plan().tasks.len(), before + 1);

    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(app.session.plan().tasks.len(), before);
}

#[test]
fn short_dates_are_centred_while_editing_and_work_in_paste() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    let task = TaskId(2);
    let column = crate::Column::Start;
    assert!(app.start_edit(task, column));
    app.edit.as_mut().unwrap().text = "15 Jan".into();
    let out = frame(&mut app, &ctx, vec![]);
    let editor = ctx
        .read_response(egui::Id::new(("edit-task", task, column)))
        .unwrap();
    let center = out
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(t)
                if t.galley.job.text == "15 Jan" && item.clip_rect.intersects(editor.rect) =>
            {
                Some(t.pos.y + t.galley.size().y / 2.0)
            }
            _ => None,
        })
        .expect("typed date");
    assert!(
        (center - editor.rect.center().y).abs() < 1.5,
        "{center} vs {:?}",
        editor.rect
    );
    assert!(app.finish_edit(), "{:?}", app.error);
    assert_eq!(
        app.session.plan().constraint(task).unwrap().at.to_string(),
        "2026-01-15 08:00:00"
    );
    app.paste_gantt((1, 3), "16-01");
    assert!(app.error.is_none(), "{:?}", app.error);
    assert_eq!(
        app.session.plan().constraint(task).unwrap().at.to_string(),
        "2026-01-16 08:00:00"
    );
}

#[test]
fn gantt_date_cells_and_split_dialog_update_the_schedule() {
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
            .unwrap_or_else(|| panic!("{label} is visible"));
        let button = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(app, &ctx, vec![Event::PointerMoved(pos), button(true)]);
        frame(app, &ctx, vec![button(false)]);
        for _ in 0..8 {
            frame(app, &ctx, vec![]);
        }
    };
    click(&mut app, "Task A · Bench setup");
    frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![Event::Text("2026-01-09 09:00".into())]);
    assert_eq!(
        app.edit.as_ref().map(|cell| cell.column),
        Some(crate::Column::Start)
    );
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(!app.session.schedule().rows[1].manual_start);
    assert_eq!(
        app.session
            .plan()
            .constraint(crate::TaskId(2))
            .unwrap()
            .kind,
        jacaplan_core::ConstraintKind::StartNoEarlier
    );
    let finish = app.session.schedule().rows[1].finish;
    app.open_task_splits(crate::TaskId(2));
    for _ in 0..8 {
        frame(&mut app, &ctx, vec![]);
    }
    assert!(app.task_splits.is_some());
    click_insert(&mut app, &ctx, "Remove", false, 32.0);
    let output = frame(&mut app, &ctx, vec![]);
    assert_eq!(
        output
            .shapes
            .iter()
            .filter(|s| matches!(&s.shape, Shape::Text(t) if t.galley.job.text == "Remove"))
            .count(),
        2
    );
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.task_splits.is_some());
    click(&mut app, "Apply splits");
    assert!(app.task_splits.is_none());
    let schedule = app.session.schedule();
    assert_eq!(schedule.rows[1].duration, WorkDuration::DAY);
    assert!(schedule.rows[1].finish > finish);
    assert!(schedule.rows[1].work_segments.len() >= 2);
    assert!(schedule.rows[2].start >= schedule.rows[1].finish);

    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(app.session.schedule().rows[1].finish, finish);
}

#[test]
fn schedule_columns_show_free_slack_and_filter_on_the_selected_baseline() {
    use chrono::NaiveDate;
    use jacaplan_core::{
        Command, ConstraintKind, DateConstraint, GanttField, SheetComparison, SheetCondition,
        SheetField, TaskId,
    };
    let day = |number| NaiveDate::from_ymd_opt(2026, 1, number).unwrap();
    let mut session = crate::Session::new(crate::Plan::new("Schedule table", day(5))).unwrap();
    for (name, duration, predecessors) in [
        ("Short predecessor", "1d", vec![]),
        ("Short successor", "1d", vec![TaskId(1)]),
        ("Long chain", "10d", vec![]),
    ] {
        session
            .execute(Command::Add {
                after: None,
                name: name.into(),
                duration: duration.parse().unwrap(),
                predecessors,
            })
            .unwrap();
    }
    let short = &session.schedule().rows[0];
    assert_eq!(short.free_slack, Some(WorkDuration::ZERO));
    assert!(short.slack.unwrap() > WorkDuration::ZERO);
    assert_eq!(short.early_start.unwrap().date, day(5));
    assert_eq!(short.early_finish.unwrap().date, day(5));
    assert_eq!(short.late_start.unwrap().date, day(15));
    assert_eq!(short.late_finish.unwrap().date, day(15));
    session.execute(Command::CaptureBaseline(day(5))).unwrap();
    let mut app = App::new();
    app.load(session.plan().clone(), None);
    app.paste_gantt((0, 2), "2d");
    assert!(app.command(Command::CaptureBaselineSlot {
        slot: 1,
        saved_on: day(5)
    }));
    let finish_variance = crate::Column::Field(GanttField::FinishVariance);
    assert_eq!(app.cell_text(TaskId(2), finish_variance), "+1d 00h 00m");
    app.board_layout.view.sheet.conditions = vec![SheetCondition {
        field: SheetField::FinishVariance,
        comparison: SheetComparison::AtLeast,
        operand: "1".into(),
    }];
    assert_eq!(app.gantt_rows(), [0, 1]);
    app.baseline_slot = 1;
    assert_eq!(app.cell_text(TaskId(2), finish_variance), "0m");
    assert!(app.gantt_rows().is_empty());
    app.baseline_slot = 2;
    assert_eq!(app.cell_text(TaskId(2), finish_variance), "—");
    app.board_layout.view.sheet.conditions.clear();

    assert!(app.command(Command::SetTaskRules {
        id: TaskId(2),
        constraint: Some(DateConstraint {
            kind: ConstraintKind::FinishNoLater,
            at: day(6).and_hms_opt(12, 0, 0).unwrap(),
        }),
        deadline: day(6).and_hms_opt(12, 0, 0),
    }));
    assert!(app.session.schedule().rows[1].negative_slack);
    let mut column = crate::gantt_fields::column(GanttField::FreeSlack);
    column.width = 168;
    app.board_layout.view.task_columns = vec![column];
    assert!(app.command(Command::SaveGanttView {
        name: "Schedule review".into(),
        view: Some(app.board_layout.snapshot())
    }));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("schedule.jplan");
    jacaplan_formats::save_native(&path, app.session.plan()).unwrap();
    let reopened = jacaplan_formats::open_native(&path).unwrap();
    assert_eq!(
        reopened.gantt_views["Schedule review"].task_columns,
        [column]
    );
}

#[test]
fn saved_sheet_rules_group_and_sort_visible_tasks_without_reordering_the_outline() {
    use chrono::NaiveDate;
    use jacaplan_core::{
        AssignmentAmount, Command, Resource, ResourceId, ResourceKind, SheetComparison,
        SheetCondition, SheetField, SheetSort, SheetView, TaskId, TaskProgressEdit, TaskResources,
    };

    let day = |day| NaiveDate::from_ymd_opt(2026, 1, day).unwrap();
    let mut session = crate::Session::new(crate::Plan::new("Fortnight review", day(5))).unwrap();
    for name in ["Alex", "Morgan"] {
        session
            .execute(Command::SaveResource(Resource::new(
                ResourceId(0),
                name,
                ResourceKind::Work,
            )))
            .unwrap();
    }
    for (name, duration) in [
        ("Later shared", "2d"),
        ("Early shared", "1d"),
        ("Unassigned", "1d"),
        ("Completed", "1d"),
        ("After window", "20d"),
    ] {
        session
            .execute(Command::Add {
                after: None,
                name: name.into(),
                duration: duration.parse().unwrap(),
                predecessors: vec![],
            })
            .unwrap();
    }
    session
        .execute(Command::SetTaskRules {
            id: TaskId(3),
            constraint: None,
            deadline: day(19).and_hms_opt(17, 0, 0),
        })
        .unwrap();
    session
        .execute(Command::EditLinked {
            id: TaskId(1),
            name: "Later shared".into(),
            duration: None,
            predecessors: vec!["2".parse().unwrap()],
            dates: None,
        })
        .unwrap();
    for task in [TaskId(1), TaskId(2)] {
        let mut settings = TaskResources::default();
        for id in [ResourceId(1), ResourceId(2)] {
            settings
                .assignments
                .insert(id, AssignmentAmount::WorkUnits(10_000));
        }
        session
            .execute(Command::SetTaskResources { id: task, settings })
            .unwrap();
    }
    session
        .execute(Command::SetTaskProgress {
            id: TaskId(4),
            edit: TaskProgressEdit::Percent(Some(100)),
        })
        .unwrap();
    session
        .execute(Command::SetStatus {
            date: Some(day(5)),
            reschedule: jacaplan_core::StatusReschedule::KeepSchedule,
        })
        .unwrap();
    let mut app = App::new();
    app.load(session.plan().clone(), None);
    app.board_layout.view.sheet = SheetView {
        conditions: vec![
            SheetCondition {
                field: SheetField::PercentComplete,
                comparison: SheetComparison::AtMost,
                operand: "99".into(),
            },
            SheetCondition {
                field: SheetField::Due,
                comparison: SheetComparison::InNextDays,
                operand: "14".into(),
            },
        ],
        sort: vec![SheetSort {
            field: SheetField::Finish,
            descending: false,
        }],
        group: Some(SheetField::Resources),
        ..Default::default()
    };
    assert_eq!(app.gantt_rows(), [1, 0, 2]);
    assert!(app.command(Command::SaveGanttView {
        name: "Fortnight".into(),
        view: Some(app.board_layout.snapshot())
    }));
    let ctx = Context::default();
    configure(&ctx);
    frame(&mut app, &ctx, vec![]);
    let output = frame(&mut app, &ctx, vec![]);
    assert!(
        output
            .shapes
            .iter()
            .any(|shape| matches!(&shape.shape, Shape::Text(text)
        if text.galley.job.text.starts_with("Alex, Morgan · 2 tasks ·")))
    );
    app.paste_gantt((0, 1), "First visible\nSecond visible");
    assert_eq!(app.session.plan().tasks[1].name, "First visible");
    assert_eq!(app.session.plan().tasks[0].name, "Second visible");
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan().tasks[1].name, "Early shared");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fortnight.jplan");
    jacaplan_formats::save_native(&path, app.session.plan()).unwrap();
    let plan = jacaplan_formats::open_native(&path).unwrap();
    assert_eq!(
        plan.gantt_views["Fortnight"].sheet,
        app.board_layout.view.sheet
    );
    assert_eq!(
        plan.tasks.iter().map(|task| task.id.0).collect::<Vec<_>>(),
        [1, 2, 3, 4, 5]
    );
    app.board_layout.view.sheet = SheetView::default();
    assert_eq!(app.gantt_rows(), [0, 1, 2, 3, 4]);
}

#[test]
fn gantt_uses_project_work_time_conversions_without_changing_shifts() {
    use jacaplan_core::{Command, TaskDuration, TaskId, WorkTimeUnits};

    let units = WorkTimeUnits {
        minutes_per_day: 450,
        minutes_per_week: 2160,
        days_per_month: 22,
    };
    let mut app = crate::tests::example_app();
    let before = app.session.plan().clone();
    let timing = app.session.schedule().rows[1].clone();
    assert!(app.command(Command::SetWorkTimeUnits(units)));
    assert_eq!(app.session.schedule().rows[1].start, timing.start);
    assert_eq!(app.session.schedule().rows[1].duration, timing.duration);
    assert_eq!(app.session.plan().calendar, before.calendar);
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan(), &before);
    assert!(app.command(Command::Redo));
    assert_eq!(app.session.plan().work_time_units, units);

    for (input, minutes) in [("1w", 2160), ("1mo", 9900), ("1ed", 1440)] {
        assert_eq!(
            TaskDuration::parse_with_units(input, units)
                .unwrap()
                .length
                .minutes(),
            minutes
        );
    }
    app.paste_gantt((1, 2), "2d");
    assert!(app.error.is_none(), "{:?}", app.error);
    assert_eq!(app.session.plan().tasks[1].duration.minutes(), 900);
    assert_eq!(app.cell_text(TaskId(2), crate::Column::Duration), "2d");
    app.paste_gantt((2, 5), "2FS+1d");
    assert!(app.error.is_none(), "{:?}", app.error);
    assert_eq!(app.session.plan().link(TaskId(3), TaskId(2)).lag, 450);
    assert_eq!(
        app.cell_text(TaskId(3), crate::Column::Predecessors),
        "2FS+1d"
    );

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("conversions.jplan");
    jacaplan_formats::save_native(&path, app.session.plan()).unwrap();
    assert_eq!(
        jacaplan_formats::open_native(&path).unwrap(),
        *app.session.plan()
    );
    assert!(!app.command(Command::SetWorkTimeUnits(WorkTimeUnits {
        minutes_per_day: 0,
        ..units
    })));
    assert_eq!(app.session.plan().work_time_units, units);
}

#[test]
fn gantt_date_paste_follows_dependencies_and_round_trips() {
    use chrono::NaiveDate;
    use jacaplan_core::{Command, ConstraintKind, TaskId};

    let day = |day| NaiveDate::from_ymd_opt(2026, 1, day).unwrap();
    let at = |day_of_month, hour| day(day_of_month).and_hms_opt(hour, 0, 0).unwrap();
    let mut session = crate::Session::new(crate::Plan::new("Date review", day(5))).unwrap();
    let design = TaskId(1);
    let review = TaskId(2);
    for (name, predecessors) in [("Design", vec![]), ("Review", vec![design])] {
        session
            .execute(Command::Add {
                after: None,
                name: name.into(),
                duration: WorkDuration::DAY,
                predecessors,
            })
            .unwrap();
    }
    let mut app = App::new();
    app.load(session.plan().clone(), None);
    app.paste_gantt((0, 3), "2026-01-05 08:00\n2026-01-06 08:00");
    assert!(app.error.is_none(), "{:?}", app.error);
    for id in [design, review] {
        assert_eq!(
            app.session.plan().constraint(id).unwrap().kind,
            ConstraintKind::StartNoEarlier
        );
    }
    let pasted = app.session.plan().clone();
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan(), session.plan());
    assert!(app.command(Command::Redo));
    assert_eq!(app.session.plan(), &pasted);

    app.paste_gantt((0, 2), "3d");
    assert!(app.error.is_none(), "{:?}", app.error);
    assert_eq!(app.session.schedule().rows[1].start.datetime(), at(8, 8));
    assert_eq!(app.session.schedule().finish.unwrap().datetime(), at(8, 17));
    assert!(!app.session.schedule().rows[1].dependency_conflict);

    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("date-review.jplan");
    let plan = app.session.plan();
    jacaplan_formats::save_native(&path, plan).unwrap();
    let xml = jacaplan_formats::mspdi::export(plan).unwrap();
    for reopened in [
        jacaplan_formats::open_native(&path).unwrap(),
        jacaplan_formats::mspdi::parse(&xml).unwrap(),
    ] {
        assert_eq!(reopened.constraint(review), plan.constraint(review));
        let reopened = crate::Session::new(reopened).unwrap();
        assert_eq!(reopened.schedule().rows[1].start.datetime(), at(8, 8));
    }
    app.paste_gantt((1, 3), "auto");
    assert_eq!(app.session.plan().constraint(review), None);
    assert!(app.session.plan().constraint(design).is_some());
}

#[test]
fn gantt_marks_collapsed_work_and_blocks_dragging_the_marker() {
    let ctx = Context::default();
    configure(&ctx);
    let day = crate::NaiveDate::from_ymd_opt(2027, 1, 11).unwrap();
    let mut app = App::new();
    app.load(crate::Plan::new("Collapsed work", day), None);
    assert!(app.command(crate::Command::AddLinked {
        after: None,
        name: "Continuous test".into(),
        duration: crate::TaskDuration::parse_task_entry("10eh", Default::default()).unwrap(),
        predecessors: vec![],
    }));
    app.scale = 1200.0;
    let before = app.session.schedule().rows[0].clone();
    let color = if before.critical() {
        Palette::LIGHT.critical
    } else {
        Palette::LIGHT.task_bar
    };
    let markers = |output: &egui::FullOutput| {
        output
            .shapes
            .iter()
            .filter_map(|item| match &item.shape {
                Shape::Rect(rect)
                    if rect.fill == color
                        && rect.stroke.color == color
                        && rect.rect.width() == 3.0
                        && rect.rect.height() == 15.0 =>
                {
                    Some(rect.rect.center())
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert!(markers(&frame(&mut app, &ctx, vec![])).is_empty());
    click_label(&mut app, &ctx, "Hours");
    let output = frame(&mut app, &ctx, vec![]);
    let markers = markers(&output);
    assert_eq!(
        markers.len(),
        2,
        "expected the lunch seam and the hidden finish"
    );
    let from = *markers.iter().max_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
    let to = from + egui::vec2(45.0, 0.0);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    frame(
        &mut app,
        &ctx,
        vec![Event::PointerMoved(from), button(from, true)],
    );
    frame(&mut app, &ctx, vec![Event::PointerMoved(to)]);
    frame(&mut app, &ctx, vec![button(to, false)]);
    let after = &app.session.schedule().rows[0];
    assert_eq!((after.start, after.finish), (before.start, before.finish));
}

#[test]
fn dragging_bars_and_their_handles_updates_gantt_work() {
    let ctx = Context::default();
    configure(&ctx);
    let day = chrono::NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
    let mut session = crate::Session::new(crate::Plan::new("Drag test", day)).unwrap();
    for (name, duration, predecessors) in [
        ("Prepare bench", "6h", vec![]),
        ("Inspect", "2h", vec![crate::TaskId(1)]),
    ] {
        session
            .execute(crate::Command::Add {
                after: None,
                name: name.into(),
                duration: duration.parse().unwrap(),
                predecessors,
            })
            .unwrap();
    }
    let mut app = App::new();
    app.load(session.plan().clone(), None);
    app.scale = 96.0;
    let layout = frame(&mut app, &ctx, vec![]);
    let grid_right = layout
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(shape) if shape.galley.job.text == "Predecessors" => {
                Some(item.clip_rect.right())
            }
            _ => None,
        })
        .unwrap();
    let y = layout
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(shape) if shape.galley.job.text == "Prepare bench" => {
                Some(shape.pos.y + shape.galley.size().y * 0.5)
            }
            _ => None,
        })
        .unwrap();
    let x = |day_offset: f32, hour: f32| grid_right + 12.0 + (day_offset + hour / 24.0) * 96.0;
    let drag_at = |app: &mut App, from: f32, to: f32, y_offset: f32| {
        let from = egui::pos2(from, y + y_offset);
        let to = egui::pos2(to, y + y_offset);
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
    let drag = |app: &mut App, from, to| drag_at(app, from, to, 0.0);
    let at = |days, hour| {
        (day + chrono::Duration::days(days))
            .and_hms_opt(hour, 0, 0)
            .unwrap()
    };

    drag(&mut app, x(0.0, 10.0), x(1.0, 10.0));
    let rule = app.session.plan().constraint(crate::TaskId(1)).unwrap();
    assert_eq!(rule.kind, jacaplan_core::ConstraintKind::StartNoEarlier);
    assert_eq!(rule.at, at(1, 8));
    let moved = &app.session.schedule().rows[0];
    assert_eq!(moved.mode, jacaplan_core::TaskMode::Automatic);
    assert!(!moved.manual_start && !moved.manual_finish);
    assert_eq!(moved.start.datetime(), at(1, 8));
    assert_eq!(app.session.schedule().rows[0].finish.datetime(), at(1, 15));
    assert_eq!(app.session.schedule().rows[0].duration.minutes(), 360);

    let moved = frame(&mut app, &ctx, vec![]);
    assert_eq!(task_grid_and_bars(&moved, "Prepare bench").1.len(), 1);

    drag(&mut app, x(1.0, 15.0), x(1.0, 17.0));
    assert_eq!(app.session.schedule().rows[0].finish.datetime(), at(1, 17));
    assert_eq!(app.session.schedule().rows[0].duration, WorkDuration::DAY);
    assert_eq!(app.session.schedule().rows[1].start.datetime(), at(2, 8));

    drag(&mut app, x(1.0, 8.0), x(1.0, 9.0));
    assert_eq!(app.session.schedule().rows[0].start.datetime(), at(1, 9));
    assert_eq!(app.session.schedule().rows[0].duration.minutes(), 420);

    app.command(crate::Command::SetTaskDate {
        id: crate::TaskId(1),
        finish: true,
        at: None,
    });
    let before = app.session.schedule().clone();
    let bar = egui::pos2(x(1.0, 11.0), y);
    right_click_at(&mut app, &ctx, bar);
    click_label(&mut app, &ctx, "Split on chart");
    assert!(app.board_layout.split_tool());
    drag(&mut app, x(1.0, 11.0), x(1.0, 14.0));
    let row = &app.session.schedule().rows[0];
    assert_eq!(row.work_segments[0].1.datetime(), at(1, 11));
    assert_eq!(row.work_segments[1].0.datetime(), at(1, 14));
    assert_eq!(row.finish.datetime(), at(2, 10));
    assert_eq!(row.duration.minutes(), 420);
    let split = frame(&mut app, &ctx, vec![]);
    assert_eq!(task_grid_and_bars(&split, "Prepare bench").1.len(), 2);
    let split = app.session.schedule().clone();
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    drag(&mut app, x(1.0, 10.0), x(1.0, 10.5));
    let moved = &app.session.schedule().rows[0];
    assert_eq!(
        moved.start.datetime(),
        at(1, 9) + chrono::Duration::minutes(30)
    );
    assert_eq!(
        moved.split_gaps[0].0.datetime(),
        at(1, 11) + chrono::Duration::minutes(30)
    );
    assert_eq!(moved.split_gaps[0].1.datetime(), at(1, 14));
    assert_eq!(moved.finish.datetime(), at(2, 10));
    assert_eq!(moved.duration.minutes(), 420);

    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(app.session.schedule(), &split);

    // Shorten the first segment using its lower right grip.
    drag_at(&mut app, x(1.0, 11.0), x(1.0, 10.0), 5.0);
    let shortened = &app.session.schedule().rows[0];
    assert_eq!(shortened.start.datetime(), at(1, 9));
    assert_eq!(shortened.split_gaps[0].0.datetime(), at(1, 10));
    assert_eq!(shortened.split_gaps[0].1.datetime(), at(1, 14));
    assert_eq!(shortened.finish.datetime(), at(2, 10));
    assert_eq!(shortened.duration.minutes(), 360);

    // The one-hour segment still has a separate start grip at this zoom.
    drag_at(&mut app, x(1.0, 9.0), x(1.0, 8.0), -7.0);
    assert_eq!(app.session.schedule().rows[0].start.datetime(), at(1, 8));
    assert_eq!(
        app.session.schedule().rows[0].split_gaps[0].0.datetime(),
        at(1, 10)
    );
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);

    // Extend the second segment using its upper left grip.
    drag_at(&mut app, x(1.0, 14.0), x(1.0, 13.0), -5.0);
    let extended = &app.session.schedule().rows[0];
    assert_eq!(extended.start.datetime(), at(1, 9));
    assert_eq!(extended.split_gaps[0].0.datetime(), at(1, 10));
    assert_eq!(extended.split_gaps[0].1.datetime(), at(1, 13));
    assert_eq!(extended.finish.datetime(), at(2, 10));
    assert_eq!(extended.duration.minutes(), 420);

    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(app.session.schedule(), &split);
    frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
    assert_eq!(app.session.schedule(), &before);

    let pause_at = egui::pos2(x(1.0, 11.0), y);
    let mouse = |pos, button, pressed| Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(
        &mut app,
        &ctx,
        vec![
            Event::PointerMoved(pause_at),
            mouse(pause_at, egui::PointerButton::Secondary, true),
        ],
    );
    frame(
        &mut app,
        &ctx,
        vec![mouse(pause_at, egui::PointerButton::Secondary, false)],
    );
    for _ in 0..8 {
        frame(&mut app, &ctx, vec![]);
    }
    let menu = frame(&mut app, &ctx, vec![]);
    let split_here = menu
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(shape) if shape.galley.job.text == "Split here" => {
                Some(shape.pos + shape.galley.size() * 0.5)
            }
            _ => None,
        })
        .expect("right-clicking work opens the Split here action");
    frame(
        &mut app,
        &ctx,
        vec![
            Event::PointerMoved(split_here),
            mouse(split_here, egui::PointerButton::Primary, true),
        ],
    );
    frame(
        &mut app,
        &ctx,
        vec![mouse(split_here, egui::PointerButton::Primary, false)],
    );
    let gap = app.session.schedule().rows[0].split_gaps[0];
    assert_eq!(gap.0.datetime(), at(1, 11));
    assert_eq!(gap.1.datetime(), at(1, 12));
}

#[test]
fn mac_command_return_adds_a_task_without_an_insert_key() {
    let ctx = Context::default();
    ctx.set_os(egui::os::OperatingSystem::Mac);
    configure(&ctx);
    let mut app = App::new();
    let before = app.session.plan().tasks.len();
    let command = Modifiers {
        mac_cmd: true,
        command: true,
        ..Modifiers::NONE
    };
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![key(Key::Enter, command)]);
    assert_eq!(app.session.plan().tasks.len(), before + 1);
    assert!(app.edit.is_some());
}

#[test]
fn gantt_places_an_undated_manual_bar_only_when_dropped() {
    use crate::{Command, ManualSchedule, Plan};

    let ctx = Context::default();
    configure(&ctx);
    let day = crate::NaiveDate::from_ymd_opt(2027, 1, 11).unwrap();
    let mut app = App::new();
    app.load(Plan::new("Manual placement", day), None);
    assert!(app.command(Command::Add {
        after: None,
        name: "Unassigned manual task".into(),
        duration: "2h".parse().unwrap(),
        predecessors: vec![],
    }));
    let id = app.session.plan().tasks[0].id;
    let undated = ManualSchedule {
        duration: "2h".into(),
        ..Default::default()
    };
    assert!(app.command(Command::SetManualSchedule {
        id,
        schedule: Some(undated.clone())
    }));
    app.scale = 96.0;

    let layout = frame(&mut app, &ctx, vec![]);
    let grey = Palette::LIGHT.muted.gamma_multiply(0.35);
    let bar = layout
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Rect(rect) if rect.fill == grey && rect.rect.height() == 8.0 => Some(rect.rect),
            _ => None,
        })
        .expect("undated task has a grey bar");
    let chart_left = layout
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(text) if text.galley.job.text == "Predecessors" => {
                Some(item.clip_rect.right() + 12.0)
            }
            _ => None,
        })
        .unwrap();
    assert_eq!(bar.left(), chart_left);

    let from = bar.center();
    click_task_name_at(&mut app, &ctx, from, 1.0);
    assert_eq!(app.session.plan().manual_schedule(id), Some(&undated));

    let to = from + egui::vec2(128.0, 0.0);
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    frame_with_time(
        &mut app,
        &ctx,
        vec![Event::PointerMoved(from), button(from, true)],
        Some(2.0),
    );
    frame_with_time(&mut app, &ctx, vec![Event::PointerMoved(to)], Some(2.1));
    assert_eq!(app.session.plan().manual_schedule(id), Some(&undated));
    frame_with_time(&mut app, &ctx, vec![button(to, false)], Some(2.2));
    let placed = app.session.plan().manual_schedule(id).unwrap();
    let next_day = day.succ_opt().unwrap();
    assert_eq!(placed.date(false), next_day.and_hms_opt(8, 0, 0));
    assert_eq!(placed.date(true), next_day.and_hms_opt(10, 0, 0));
    assert!(app.session.schedule().rows[0].scheduled);
}

#[test]
fn gantt_edits_manual_inputs_and_resolves_a_placeholder() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let id = crate::TaskId(2);
    app.open_task_information(id, &ctx);
    let mut opened = frame(&mut app, &ctx, vec![]);
    for _ in 0..3 {
        opened = frame(&mut app, &ctx, vec![]);
    }
    let toggle = opened
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(shape) if shape.galley.job.text == "Manual" => {
                Some(shape.pos + shape.galley.size() * 0.5)
            }
            _ => None,
        })
        .expect("manual control is visible");
    let button = |pressed| Event::PointerButton {
        pos: toggle,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(
        &mut app,
        &ctx,
        vec![Event::PointerMoved(toggle), button(true)],
    );
    frame(&mut app, &ctx, vec![button(false)]);
    click_label(&mut app, &ctx, "Save changes");
    assert!(app.session.plan().manual_schedule(id).is_some());
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);

    for (column, text) in [
        (crate::Column::Start, "Awaiting access"),
        (crate::Column::Finish, ""),
    ] {
        app.start_edit(id, column);
        app.edit.as_mut().unwrap().text = text.into();
        assert!(app.finish_edit());
    }
    let row = app.session.plan().index(id).unwrap();
    assert_eq!(
        app.session.schedule().rows[row].mode,
        jacaplan_core::TaskMode::Placeholder
    );
    assert_eq!(app.cell_text(id, crate::Column::Start), "Awaiting access");

    app.start_edit(id, crate::Column::Finish);
    app.edit.as_mut().unwrap().text = "2026-01-15".into();
    assert!(app.finish_edit());
    assert_eq!(
        app.session.schedule().rows[row].mode,
        jacaplan_core::TaskMode::Manual
    );
    assert_eq!(
        app.session.schedule().rows[row]
            .finish
            .datetime()
            .to_string(),
        "2026-01-15 17:00:00"
    );
}

#[test]
fn gantt_column_header_context_menu_toggles_columns() {
    use egui::{PointerButton, Pos2};
    use jacaplan_core::{
        Command, CustomFieldId, FieldDefinition, FieldKind, FieldScope, GanttField,
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let custom_field = CustomFieldId::slot(FieldScope::Task, FieldKind::Text, 1).unwrap();
    let custom_name = "Zone";
    assert!(app.command(Command::SaveCustomField {
        field: custom_field,
        definition: Some(FieldDefinition {
            name: custom_name.into(),
            ..Default::default()
        }),
    }));

    let button = |pos: Pos2, pointer_button, pressed| Event::PointerButton {
        pos,
        button: pointer_button,
        pressed,
        modifiers: Modifiers::NONE,
    };
    let find_last = |app: &mut App, label: &str| {
        let output = frame(app, &ctx, vec![]);
        output
            .shapes
            .iter()
            .rev()
            .find_map(|item| match &item.shape {
                Shape::Text(text) if text.galley.job.text == label => {
                    let center = text.pos + text.galley.size() * 0.5;
                    item.clip_rect.contains(center).then_some(center)
                }
                _ => None,
            })
    };
    let click_last_label = |app: &mut App, label: &str| {
        let pos = find_last(app, label).unwrap_or_else(|| panic!("{label} is visible"));
        frame(app, &ctx, vec![Event::PointerMoved(pos)]);
        frame(app, &ctx, vec![button(pos, PointerButton::Primary, true)]);
        frame(app, &ctx, vec![button(pos, PointerButton::Primary, false)]);
        for _ in 0..8 {
            frame(app, &ctx, vec![]);
        }
    };

    let output = frame(&mut app, &ctx, vec![]);
    let header_pos = output
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(text) if text.galley.job.text == "Duration" => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .expect("Duration column heading is visible");
    frame(
        &mut app,
        &ctx,
        vec![
            Event::PointerMoved(header_pos),
            button(header_pos, PointerButton::Secondary, true),
        ],
    );
    frame(
        &mut app,
        &ctx,
        vec![button(header_pos, PointerButton::Secondary, false)],
    );
    for _ in 0..5 {
        frame(&mut app, &ctx, vec![]);
    }

    assert!(!app.board_layout.view.columns[8]);
    click_last_label(&mut app, "Total Slack");
    assert!(app.board_layout.view.columns[8]);

    // Menu remains open so multiple columns can be toggled without reopening.
    click_last_label(&mut app, "Scheduling");
    click_last_label(&mut app, "Task Mode");
    assert!(
        app.board_layout
            .view
            .task_columns
            .iter()
            .any(|column| column.field == GanttField::Mode)
    );
    click_last_label(&mut app, "Scheduling");

    assert!(app.board_layout.view.columns[5]);
    click_last_label(&mut app, "Predecessors");
    assert!(!app.board_layout.view.columns[5]);

    let scroll_anchor = find_last(&mut app, "Cost").expect("Cost item is visible");
    for _ in 0..10 {
        if find_last(&mut app, custom_name).is_some() {
            break;
        }
        frame(
            &mut app,
            &ctx,
            vec![
                Event::PointerMoved(scroll_anchor),
                Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -85.0),
                    modifiers: Modifiers::NONE,
                },
            ],
        );
        for _ in 0..4 {
            frame(&mut app, &ctx, vec![]);
        }
    }
    click_last_label(&mut app, custom_name);
    assert!(
        app.board_layout
            .view
            .custom_columns
            .iter()
            .any(|column| column.field == custom_field)
    );
    click_last_label(&mut app, custom_name);
    assert!(
        !app.board_layout
            .view
            .custom_columns
            .iter()
            .any(|column| column.field == custom_field)
    );
}

#[test]
fn reordered_gantt_columns_survive_restart_and_project_presets() {
    let dir = tempfile::tempdir().unwrap();
    let prefs = dir.path().join("gantt-layout.json");
    let mut app = App::new();
    let ctx = Context::default();
    configure(&ctx);
    super::selection::drag_column_before(&mut app, &ctx, "Duration", "Task name");
    let order = app.board_layout.view.visible_columns();
    assert_eq!(&order[..3], &[0, 2, 1]);
    crate::board::GanttPreferences::load(prefs.clone())
        .update(&app.board_layout, app.session.plan())
        .unwrap();
    click_label(&mut app, &ctx, "Columns");
    hover_presaved_submenu(&mut app, &ctx);
    click_label(&mut app, &ctx, "Edit Presaved Columns");
    frame(&mut app, &ctx, vec![Event::Text("Durations first".into())]);
    click_label(&mut app, &ctx, "Save preset");
    click_label(&mut app, &ctx, "Close");
    let path = dir.path().join("ordered.jplan");
    jacaplan_formats::save_native(&path, app.session.plan()).unwrap();
    let mut app = App::new();
    app.gantt_preferences = Some(crate::board::GanttPreferences::load(prefs));
    app.open(path);
    assert_eq!(app.board_layout.view.visible_columns(), order);
    let ctx = Context::default();
    configure(&ctx);
    for label in ["Entry", "Durations first"] {
        click_label(&mut app, &ctx, "Columns");
        hover_presaved_submenu(&mut app, &ctx);
        click_label(&mut app, &ctx, label);
        egui::Popup::close_all(&ctx);
        assert_eq!(
            app.board_layout.view.visible_columns() == order,
            label == "Durations first"
        );
    }
}
