use super::*;
use jacaplan_core::Command;

fn center(output: &egui::FullOutput, text: &str) -> egui::Pos2 {
    output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            Shape::Text(label) if label.galley.job.text == text => {
                Some(label.pos + label.galley.size() * 0.5)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("Missing {text}"))
}

fn drag_block(app: &mut App, ctx: &Context, start: egui::Pos2, end: egui::Pos2, copied: &str) {
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    frame(
        app,
        ctx,
        vec![Event::PointerMoved(start), button(start, true)],
    );
    frame(app, ctx, vec![Event::PointerMoved(end)]);
    frame(app, ctx, vec![button(end, false)]);
    let out = frame(app, ctx, vec![Event::Copy]);
    assert!(
        out.platform_output
            .commands
            .iter()
            .any(|cmd| matches!(cmd,egui::OutputCommand::CopyText(text) if text==copied)),
        "Expected {copied:?}, got {:?}",
        out.platform_output.commands
    );
    let borders = out.shapes.iter().filter(|shape|matches!(&shape.shape, Shape::Rect(r) if r.stroke.color == Palette::current(ctx).accent && r.stroke.width == 2.0 && (r.rect.contains(start)||r.rect.contains(end)))).collect::<Vec<_>>();
    assert_eq!(borders.len(), 1);
    assert!(
        matches!(&borders[0].shape,Shape::Rect(r) if r.rect.contains(start) && r.rect.contains(end))
    );
}

#[test]
fn gantt_rectangle_copies_both_axes_and_outlines_as_one_undo_step() {
    let mut app = example_app();
    let ctx = Context::default();
    configure(&ctx);
    frame(&mut app, &ctx, vec![]);
    let out = frame(&mut app, &ctx, vec![]);
    let start = center(&out, "Task A · Bench setup");
    let end = egui::pos2(
        center(&out, "Duration").x,
        center(&out, "Task B · Validate kit").y,
    );
    drag_block(
        &mut app,
        &ctx,
        start,
        end,
        "Task A · Bench setup\t1d\nTask B · Validate kit\t3d",
    );
    let original = app.session.plan().clone();
    frame(&mut app, &ctx, vec![key(Key::ArrowLeft, Modifiers::ALT)]);
    let changed = app.session.plan().clone();
    assert_eq!(changed.tasks[1].depth, 0, "{:?}", app.error);
    assert_eq!(changed.tasks[2].depth, 0);
    assert_eq!(changed.tasks[1].id, TaskId(2));
    assert_eq!(changed.tasks[2].id, TaskId(3));
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan(), &original);
    assert!(app.command(Command::Redo));
    frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::ALT)]);
    assert_eq!(app.session.plan(), &original);
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan(), &changed);
}

#[test]
fn backlog_range_moves_nested_branches_once_and_keeps_the_selection_after_undo() {
    use jacaplan_core::backlog::{Details, Edit, ItemId};
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    for title in ["Order", "Assembly", "Bearing", "Inspection", "Packing"] {
        assert!(app.command(Command::Backlog(Edit::Add {
            details: Details {
                title: title.into(),
                ..Default::default()
            },
            block: None
        })));
    }
    assert!(app.command(Command::Backlog(Edit::Indent(ItemId(3)))));
    click_label(&mut app, &ctx, "Backlog");
    let original = app.session.plan().clone();
    let out = frame(&mut app, &ctx, vec![]);
    let start = center(&out, "Inspection");
    let end = center(&out, "Assembly");
    drag_block(&mut app, &ctx, start, end, "Assembly\nBearing\nInspection");
    right_click_label(&mut app, &ctx, "Bearing");
    click_label(&mut app, &ctx, "Indent");
    let shape = |app: &App| {
        app.session
            .plan()
            .backlog
            .items()
            .iter()
            .map(|item| (item.id.0, item.depth))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        shape(&app),
        [(1, 0), (2, 1), (3, 2), (4, 1), (5, 0)],
        "{:?}",
        app.error
    );
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan(), &original);
    assert!(app.command(Command::Redo));
    assert!(app.command(Command::Backlog(Edit::Indent(ItemId(5)))));
    let before = app.session.plan().clone();
    frame(&mut app, &ctx, vec![key(Key::ArrowLeft, Modifiers::ALT)]);
    assert_eq!(
        shape(&app),
        [(1, 0), (5, 1), (2, 0), (3, 1), (4, 0)],
        "{:?}",
        app.error
    );
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan(), &before);
    assert!(app.command(Command::Redo));
    frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::ALT)]);
    assert_eq!(shape(&app), [(1, 0), (5, 1), (2, 1), (3, 2), (4, 1)]);

    // Start from the rank column and extend the selection with the keyboard.
    click_label(&mut app, &ctx, "3");
    for _ in 0..2 {
        frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::SHIFT)]);
    }
    frame(&mut app, &ctx, vec![key(Key::ArrowLeft, Modifiers::ALT)]);
    assert_eq!(shape(&app), [(1, 0), (5, 1), (2, 0), (3, 1), (4, 0)]);
}

#[test]
fn backlog_checked_rows_outline_together_and_titles_clear_the_arrows_and_counts() {
    use jacaplan_core::backlog::{Details, Edit};
    let ctx = Context::default();
    ctx.enable_accesskit();
    configure(&ctx);
    let mut app = example_app();
    for title in ["Assembly", "Bearing", "Workshop", "Inspection"] {
        assert!(app.command(Command::Backlog(Edit::Add {
            details: Details {
                title: title.into(),
                ..Default::default()
            },
            block: None
        })));
    }
    click_label(&mut app, &ctx, "Backlog");
    let original = app.session.plan().clone();
    for label in ["Bearing", "Inspection"] {
        let out = frame(&mut app, &ctx, vec![]);
        let y = center(&out, label).y;
        let tree = out.platform_output.accesskit_update.unwrap();
        let bounds = tree
            .nodes
            .iter()
            .find_map(|(_, node)| {
                (node.role() == egui::accesskit::Role::CheckBox)
                    .then(|| node.bounds())
                    .flatten()
                    .filter(|r| (r.y0..=r.y1).contains(&(y as f64)))
            })
            .unwrap();
        let pos = egui::pos2(((bounds.x0 + bounds.x1) / 2.) as f32, y);
        click_at(&mut app, &ctx, pos, egui::PointerButton::Primary, 3);
    }
    frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::ALT)]);
    assert_eq!(
        app.session
            .plan()
            .backlog
            .items()
            .iter()
            .map(|item| item.depth)
            .collect::<Vec<_>>(),
        [0, 1, 0, 1],
        "{:?}",
        app.error
    );
    let verify_layout = |app: &mut App| {
        let out = frame(app, &ctx, vec![]);
        let tree = out.platform_output.accesskit_update.unwrap();
        for title in ["Assembly", "Workshop"] {
            let text = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Text(t) if t.galley.job.text == title => Some(t),
                    _ => None,
                })
                .unwrap();
            let y = text.pos.y + text.galley.size().y * 0.5;
            let arrow = tree
                .nodes
                .iter()
                .find_map(|(_, node)| {
                    (node.label() == Some("Collapse subtasks"))
                        .then(|| node.bounds())
                        .flatten()
                        .filter(|r| (r.y0..=r.y1).contains(&(y as f64)))
                })
                .unwrap();
            let count = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Text(t)
                        if t.galley.job.text == "0/1 done"
                            && (t.pos.y + t.galley.size().y * 0.5 - y).abs() < 3.0 =>
                    {
                        Some(t.pos.x)
                    }
                    _ => None,
                })
                .unwrap();
            assert!(
                text.pos.x >= arrow.x1 as f32 + 3.0,
                "{title} starts at {} and arrow ends at {}",
                text.pos.x,
                arrow.x1
            );
            assert!(text.pos.x + text.galley.size().x < count);
        }
    };
    verify_layout(&mut app);
    click_label(&mut app, &ctx, "Assembly");
    assert!(app.backlog_view.inline_active());
    verify_layout(&mut app);
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    right_click_label(&mut app, &ctx, "Inspection");
    click_label(&mut app, &ctx, "Outdent");
    assert_eq!(app.session.plan(), &original);
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan().backlog.items()[1].depth, 1);
    assert_eq!(app.session.plan().backlog.items()[3].depth, 1);
}

#[test]
fn procurement_reverse_drag_preserves_group_for_menu_confirmation_and_undo() {
    let mut app = example_app();
    let ctx = Context::default();
    configure(&ctx);
    click_label(&mut app, &ctx, "Procurement");
    click_label(&mut app, &ctx, "+ Add item");
    frame(
        &mut app,
        &ctx,
        vec![Event::Paste(
            "Assembly\nBearing\t12\nPlate\t15\nSpare".into(),
        )],
    );
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    let out = frame(&mut app, &ctx, vec![]);
    let start = egui::pos2(center(&out, "Qty").x, center(&out, "Plate").y);
    let end = center(&out, "Bearing");
    drag_block(&mut app, &ctx, start, end, "Bearing\t12\nPlate\t15");
    let original = app.session.plan().clone();
    right_click_at(&mut app, &ctx, start);
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    click_label(&mut app, &ctx, "Indent");
    assert_eq!(app.session.plan(), &original);
    click_label(&mut app, &ctx, "Confirm indent");
    let changed = app.session.plan().clone();
    assert_eq!(
        changed
            .procurement
            .items()
            .iter()
            .map(|i| i.depth)
            .collect::<Vec<_>>(),
        [0, 1, 1, 0]
    );
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan(), &original);
    assert!(app.command(Command::Redo));
    frame(&mut app, &ctx, vec![key(Key::ArrowLeft, Modifiers::ALT)]);
    assert_eq!(app.session.plan(), &original);
}

#[test]
fn selected_descendants_move_only_once() {
    let app = example_app();
    let plan = app.session.plan();
    assert_eq!(
        crate::table::outline_roots(0..6, |row| plan.subtree_end(row)),
        vec![0, 3]
    );
}

#[test]
fn resource_drag_copies_in_display_order() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    app.view = ScheduleView::Resources;
    app.paste_resource_sheet((0, 0), "Welder\tWork\tWorkshop\nWire\tMaterial\tStores\tkg");
    let mut rules = app.session.plan().resource_sheet_view.clone();
    rules.resource_order = app
        .session
        .plan()
        .resources
        .pool
        .keys()
        .copied()
        .rev()
        .collect();
    assert!(app.command(Command::SetResourceSheetView(rules)));
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    let out = frame(&mut app, &ctx, vec![]);
    let start = center(&out, "Wire");
    let end = center(&out, "Workshop");
    assert!(start.y < end.y);
    drag_block(
        &mut app,
        &ctx,
        start,
        end,
        "Wire\tMaterial\tStores\nWelder\tWork\tWorkshop",
    );
}

#[test]
fn procurement_keyboard_range_keeps_offscreen_rows_for_copy_and_indent() {
    let mut app = example_app();
    let ctx = Context::default();
    configure(&ctx);
    click_label(&mut app, &ctx, "Procurement");
    click_label(&mut app, &ctx, "+ Add item");
    let rows = (1..=34)
        .map(|n| format!("Part {n}\t{n}"))
        .collect::<Vec<_>>()
        .join("\n");
    frame(
        &mut app,
        &ctx,
        vec![Event::Paste(format!("Assembly\n{rows}"))],
    );
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    assert_eq!(
        app.session.plan().procurement.items().len(),
        35,
        "{:?}",
        app.error
    );
    // Pasting into the entry row leaves the cursor below the last added item.
    frame(&mut app, &ctx, vec![key(Key::ArrowUp, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::SHIFT)]);
    for _ in 1..34 {
        frame(&mut app, &ctx, vec![key(Key::ArrowUp, Modifiers::SHIFT)]);
    }
    let out = frame(&mut app, &ctx, vec![Event::Copy]);
    assert!(
        out.platform_output
            .commands
            .iter()
            .any(|cmd| matches!(cmd,egui::OutputCommand::CopyText(text) if text==&rows)),
        "{:?}",
        out.platform_output.commands
    );
    frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::ALT)]);
    click_label(&mut app, &ctx, "Confirm indent");
    assert!(
        app.session.plan().procurement.items()[1..]
            .iter()
            .all(|row| row.depth == 1)
    );
}

#[test]
fn master_task_drag_selects_across_columns() {
    use jacaplan_formats::{master, save_native};
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    let directory = tempfile::tempdir().unwrap();
    save_native(&directory.path().join("linked.jplan"), app.session.plan()).unwrap();
    let mut file = master::MasterFile::new("Clipboard project");
    file.add_project("linked.jplan".into()).unwrap();
    let path = directory.path().join("master.jmaster");
    master::save(&path, &file, None).unwrap();
    app.open(path);
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    let out = frame(&mut app, &ctx, vec![]);
    let start = center(&out, "Task A · Bench setup");
    let end = egui::pos2(
        center(&out, "Duration").x,
        center(&out, "Task B · Validate kit").y,
    );
    drag_block(
        &mut app,
        &ctx,
        start,
        end,
        "Task A · Bench setup\t1d\nTask B · Validate kit\t3d",
    );
    let out = drag_column_before(&mut app, &ctx, "Duration", "Task");
    let start = egui::pos2(
        center(&out, "Duration").x,
        center(&out, "Task A · Bench setup").y,
    );
    drag_block(
        &mut app,
        &ctx,
        start,
        center(&out, "Task B · Validate kit"),
        "1d\tTask A · Bench setup\n3d\tTask B · Validate kit",
    );
}

#[test]
fn outdent_leaves_unselected_siblings_behind_and_keeps_the_block_selected() {
    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    app.load(crate::Plan::new("Outline", app.session.plan().start), None);
    app.paste_gantt((0, 1), "Parent\nFirst\nSecond\nLast");
    let ids: Vec<_> = app.session.plan().tasks.iter().map(|t| t.id).collect();
    for &id in &ids[1..] {
        assert!(app.command(Command::Indent(id)));
    }
    app.select(ids[1], false);
    frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::SHIFT)]);
    let selected = [ids[1], ids[2]].into();
    assert_eq!(app.gantt_row_selection(), selected);
    frame(&mut app, &ctx, vec![key(Key::ArrowLeft, Modifiers::ALT)]);
    assert_eq!(app.session.plan().tasks[1].id, ids[3]);
    assert_eq!(app.session.plan().tasks[1].depth, 1);
    assert_eq!(app.gantt_row_selection(), selected);
    assert!(app.command(Command::Undo));
    assert_eq!(app.gantt_row_selection(), selected);
    assert!(app.command(Command::Redo));
    assert_eq!(app.gantt_row_selection(), selected);
}

#[test]
fn row_drop_reparents_task_branches_and_matches_indented_leaf_depth() {
    for view in [ScheduleView::Gantt, ScheduleView::TaskUsage] {
        let ctx = Context::default();
        configure(&ctx);
        let mut app = App::new();
        app.load(crate::Plan::new("Drop", app.session.plan().start), None);
        app.paste_gantt((0, 1), "Parent\nExisting\nBranch\nNested\nLoose");
        let ids: Vec<_> = app.session.plan().tasks.iter().map(|t| t.id).collect();
        for id in [ids[1], ids[3]] {
            assert!(app.command(Command::Indent(id)));
        }
        app.view = view;
        let original = app.session.plan().clone();
        let outline = |app: &App| {
            app.session
                .plan()
                .tasks
                .iter()
                .map(|t| (t.id, t.depth))
                .collect::<Vec<_>>()
        };
        drag_table_rows(&mut app, &ctx, "Move task Branch", "Move task Parent", true);
        assert_eq!(
            outline(&app),
            [
                (ids[0], 0),
                (ids[2], 1),
                (ids[3], 2),
                (ids[1], 1),
                (ids[4], 0)
            ]
        );
        assert!(
            !app.session
                .plan()
                .can_reorder_tasks(&[ids[2]], ids[3], true)
        );
        drag_table_rows(&mut app, &ctx, "Move task Loose", "Move task Nested", true);
        assert_eq!(
            outline(&app),
            [
                (ids[0], 0),
                (ids[2], 1),
                (ids[3], 2),
                (ids[4], 2),
                (ids[1], 1)
            ]
        );
        assert!(app.command(Command::Undo));
        assert!(app.command(Command::Undo));
        assert_eq!(app.session.plan(), &original);
    }
}

#[test]
fn full_sheets_alternate_rows_and_keep_read_only_cells_shaded() {
    use crate::theme::ThemeChoice;
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    click_label(&mut app, &ctx, "Procurement");
    click_label(&mut app, &ctx, "+ Add item");
    frame(
        &mut app,
        &ctx,
        vec![Event::Paste("Motor\nSeal\nWheel\nBolt".into())],
    );
    let mut resources = App::new();
    resources.view = ScheduleView::Resources;
    resources.paste_resource_sheet(
        (0, 0),
        "Welder\tWork\nWire\tMaterial\nDriver\tWork\nCrane\tWork",
    );
    for choice in ThemeChoice::ALL {
        crate::theme::apply(&ctx, choice);
        for (sheet, names) in [
            (&mut app, ["Motor", "Seal", "Wheel", "Bolt"]),
            (&mut resources, ["Welder", "Wire", "Driver", "Crane"]),
        ] {
            for _ in 0..3 {
                frame(sheet, &ctx, vec![]);
            }
            click_label(sheet, &ctx, names[3]);
            let output = frame(sheet, &ctx, vec![]);
            let palette = Palette::current(&ctx);
            for (name, fill) in names.into_iter().zip([
                palette.panel,
                palette.stripe,
                palette.panel,
                palette.cell_selection,
            ]) {
                let point = center(&output, name);
                assert!(output.shapes.iter().any(|s| matches!(&s.shape,
                    Shape::Rect(r) if (r.rect.height()-crate::table::ROW_HEIGHT).abs()<0.5 && r.rect.contains(point) && r.fill==fill
                )), "Wrong row fill for {name} in {choice:?}");
            }
        }
        let output = frame(&mut app, &ctx, vec![]);
        let editable = center(&output, "Seal");
        let read_only = egui::pos2(center(&output, "BOM").x, editable.y);
        let shaded = |point| {
            output.shapes.iter().any(|s| matches!(&s.shape, Shape::Rect(r)
            if r.rect.contains(point) && (r.rect.height()-crate::table::ROW_HEIGHT+1.0).abs()<0.5 && matches!(r.fill.a(),24|26)))
        };
        assert!(shaded(read_only));
        assert!(!shaded(editable));
    }
    crate::theme::apply(&ctx, ThemeChoice::System);
}

/// Drag from the header label, avoiding both resize handles.
pub(super) fn drag_column_before(
    app: &mut App,
    ctx: &Context,
    source: &str,
    target: &str,
) -> egui::FullOutput {
    for _ in 0..3 {
        frame(app, ctx, vec![]);
    }
    let out = frame(app, ctx, vec![]);
    let start = center(&out, source);
    let mut end = center(&out, target);
    end.x -= 9.0;
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    frame(
        app,
        ctx,
        vec![Event::PointerMoved(start), button(start, true)],
    );
    frame(app, ctx, vec![Event::PointerMoved(end)]);
    frame(app, ctx, vec![button(end, false)]);
    for _ in 0..3 {
        frame(app, ctx, vec![]);
    }
    let out = frame(app, ctx, vec![]);
    assert!(
        center(&out, source).x < center(&out, target).x,
        "{source} should precede {target}"
    );
    out
}

#[test]
fn reordered_resource_columns_persist_and_copy_and_paste_in_display_order() {
    let dir = tempfile::tempdir().unwrap();
    let prefs = dir.path().join("table-columns.json");
    let ctx = Context::default();
    configure(&ctx);
    crate::table::columns::load(&ctx, prefs.clone());
    let mut app = App::new();
    app.view = ScheduleView::Resources;
    app.paste_resource_sheet((0, 0), "Welder\tWork\tWorkshop");
    let out = drag_column_before(&mut app, &ctx, "Type", "Name");
    drag_block(
        &mut app,
        &ctx,
        center(&out, "Work"),
        center(&out, "Workshop"),
        "Work\tWelder\tWorkshop",
    );
    let ctx = Context::default();
    configure(&ctx);
    crate::table::columns::load(&ctx, prefs);
    let mut app = App::new();
    app.view = ScheduleView::Resources;
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![]);
    }
    app.paste_resource_sheet((0, 0), "Work\tFitter\tAssembly");
    assert!(app.error.is_none(), "{:?}", app.error);
    let out = frame(&mut app, &ctx, vec![]);
    assert!(center(&out, "Type").x < center(&out, "Name").x);
    assert!(center(&out, "Work").x < center(&out, "Fitter").x);
    app.resource_view.table.start_new();
    frame(&mut app, &ctx, vec![]);
    frame(
        &mut app,
        &ctx,
        vec![Event::Paste("Welder\tFabrication".into())],
    );
    assert!(app.error.is_none(), "{:?}", app.error);
    assert_eq!(
        app.session
            .plan()
            .resources
            .pool
            .values()
            .last()
            .unwrap()
            .name,
        "Welder"
    );
}

#[test]
fn reordered_gantt_columns_copy_and_paste_in_display_order() {
    let mut app = example_app();
    let ctx = Context::default();
    configure(&ctx);
    let out = drag_column_before(&mut app, &ctx, "Duration", "Task name");
    let start = egui::pos2(
        center(&out, "Duration").x,
        center(&out, "Task A · Bench setup").y,
    );
    drag_block(
        &mut app,
        &ctx,
        start,
        center(&out, "Task B · Validate kit"),
        "1d\tTask A · Bench setup\n3d\tTask B · Validate kit",
    );
    frame(
        &mut app,
        &ctx,
        vec![Event::Paste("2d\tReplaced task".into())],
    );
    assert!(app.error.is_none(), "{:?}", app.error);
    assert_eq!(app.session.plan().tasks[1].name, "Replaced task");
}

#[test]
fn reordered_usage_columns_move_the_cells_with_the_heading() {
    let mut app = example_app();
    let ctx = Context::default();
    configure(&ctx);
    let id = app.selected.unwrap();
    let name = app.session.plan().tasks[app.session.plan().index(id).unwrap()]
        .name
        .clone();
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Task Usage");
    let out = drag_column_before(&mut app, &ctx, "Task / Resource", "ID");
    let start = center(&out, &name);
    let end = center(&out, &id.to_string());
    assert!(start.x < end.x);
    drag_block(&mut app, &ctx, start, end, &format!("{name}\t{id}"));
}
