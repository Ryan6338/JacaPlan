use super::*;
use jacaplan_core::{Command, procurement::ItemId};

fn click_check(app: &mut App, ctx: &Context, label: &str) {
    let tree = frame(app, ctx, vec![])
        .platform_output
        .accesskit_update
        .unwrap();
    let rect = tree
        .nodes
        .iter()
        .find_map(|(_, node)| {
            (node.label() == Some(label))
                .then(|| node.bounds())
                .flatten()
        })
        .unwrap_or_else(|| panic!("Missing checkbox {label}"));
    let pos = egui::pos2(
        (rect.x0 + rect.x1) as f32 / 2.0,
        (rect.y0 + rect.y1) as f32 / 2.0,
    );
    let press = |pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(app, ctx, vec![Event::PointerMoved(pos), press(true)]);
    frame(app, ctx, vec![press(false)]);
    frame(app, ctx, vec![]);
}

fn settle_grid(app: &mut App, ctx: &Context) {
    for _ in 0..5 {
        frame(app, ctx, vec![]);
    }
}

fn show_all_columns(app: &mut App, ctx: &Context) {
    click_label(app, ctx, "Columns");
    click_label(app, ctx, "Show all columns");
    egui::Popup::close_all(ctx);
    settle_grid(app, ctx);
}

fn grid_text(app: &mut App, ctx: &Context, text: &str, step: Key) {
    frame(app, ctx, vec![Event::Text(text.to_owned())]);
    frame(app, ctx, vec![key(step, Modifiers::NONE)]);
    settle_grid(app, ctx);
    assert!(app.error.is_none(), "{:?}", app.error);
}

fn grid_label(app: &mut App, ctx: &Context, label: &str) -> Option<egui::Pos2> {
    frame(app, ctx, vec![])
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Text(text) if text.galley.job.text == label => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
}

#[test]
fn procurement_paste_and_drag_are_atomic_and_preserve_task_links() {
    let mut app = example_app();
    let ctx = Context::default();
    configure(&ctx);
    click_label(&mut app, &ctx, "Procurement");
    show_all_columns(&mut app, &ctx);
    click_label(&mut app, &ctx, "+ Add item");
    frame(
        &mut app,
        &ctx,
        vec![Event::Paste(
            "Motor\t2\t6.50\t\t\t\t2d\t999 days\t\t2\t5\nBracket\t4\t1.25".into(),
        )],
    );
    settle_grid(&mut app, &ctx);
    assert!(app.error.is_none(), "{:?}", app.error);
    let parts = app.session.plan().procurement.items();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0].details.required_by, [TaskId(5)].into());
    assert_eq!(parts[0].details.predecessors, [TaskId(2)].into());
    assert_eq!(parts[1].details.price_cents, 125);
    assert_eq!(
        app.session.schedule().rows[4].start.date.to_string(),
        "2026-01-15"
    );
    drag_table_rows(
        &mut app,
        &ctx,
        "Move procurement item Motor",
        "Move procurement item Bracket",
        true,
    );
    assert_eq!(
        app.session.plan().procurement.items()[1].details.name,
        "Motor"
    );
    assert_eq!(
        app.session.schedule().rows[4].start.date.to_string(),
        "2026-01-15"
    );
    assert!(app.command(Command::Undo));
    assert_eq!(
        app.session.plan().procurement.items()[0].details.name,
        "Motor"
    );
    assert!(app.command(Command::Undo));
    assert!(app.session.plan().procurement.is_empty());
}

#[test]
fn procurement_invalid_price_keeps_the_previous_value_and_can_be_corrected() {
    let mut app = example_app();
    let ctx = Context::default();
    configure(&ctx);
    click_label(&mut app, &ctx, "Procurement");
    click_label(&mut app, &ctx, "+ Add item");
    grid_text(&mut app, &ctx, "Bearing", Key::Tab);
    grid_text(&mut app, &ctx, "1", Key::Tab);
    frame(&mut app, &ctx, vec![Event::Text("-9".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    settle_grid(&mut app, &ctx);
    assert!(app.error.is_some());
    assert_eq!(
        app.session.plan().procurement.items()[0]
            .details
            .price_cents,
        0
    );
    click_label(&mut app, &ctx, "OK");
    assert!(app.error.is_none());
    assert!(app.procurement_view.inline_active());
    frame(
        &mut app,
        &ctx,
        vec![key(Key::A, Modifiers::COMMAND), Event::Text("4.30".into())],
    );
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    settle_grid(&mut app, &ctx);
    assert_eq!(
        app.session.plan().procurement.items()[0]
            .details
            .price_cents,
        430
    );
}

#[test]
fn procurement_inline_tab_typing_prices_cancel_and_save() {
    let mut app = example_app();
    let ctx = Context::default();
    configure(&ctx);
    click_label(&mut app, &ctx, "Procurement");
    click_label(&mut app, &ctx, "+ Add item");
    grid_text(&mut app, &ctx, "Drive assembly", Key::Tab);
    assert_eq!(
        app.session.plan().procurement.items()[0].details.name,
        "Drive assembly"
    );
    grid_text(&mut app, &ctx, "2", Key::Tab);
    grid_text(&mut app, &ctx, "123.45", Key::Enter);
    let item = &app.session.plan().procurement.items()[0];
    assert_eq!(item.details.quantity, 2);
    assert_eq!(item.details.price_cents, 12345);
    assert_eq!(app.session.schedule().procurement.total(item).cents, 24690);
    click_label(&mut app, &ctx, "Drive assembly");
    frame(&mut app, &ctx, vec![Event::Text("Discard me".into())]);
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    settle_grid(&mut app, &ctx);
    assert_eq!(
        app.session.plan().procurement.items()[0].details.name,
        "Drive assembly"
    );
    frame(&mut app, &ctx, vec![key(Key::Insert, Modifiers::NONE)]);
    settle_grid(&mut app, &ctx);
    grid_text(&mut app, &ctx, "Motor", Key::Enter);
    assert_eq!(
        app.session.plan().procurement.items()[1].details.name,
        "Motor"
    );
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("prices.jplan");
    jacaplan_formats::save_native(&path, app.session.plan()).unwrap();
    assert_eq!(
        jacaplan_formats::open_native(&path).unwrap(),
        *app.session.plan()
    );
}

#[test]
fn estimated_prices_display_copy_save_and_resolve_in_the_bom() {
    let mut app = example_app();
    let ctx = Context::default();
    configure(&ctx);
    click_label(&mut app, &ctx, "Procurement");
    show_all_columns(&mut app, &ctx);
    click_label(&mut app, &ctx, "+ Add item");
    frame(
        &mut app,
        &ctx,
        vec![Event::Paste("Pump\t2\t0\nCase\t1\t0".into())],
    );
    settle_grid(&mut app, &ctx);
    let pos = grid_label(&mut app, &ctx, "Pump").unwrap();
    right_click_at(&mut app, &ctx, pos);
    settle_grid(&mut app, &ctx);
    click_label(&mut app, &ctx, "Add component");
    grid_text(&mut app, &ctx, "Seal", Key::Tab);
    grid_text(&mut app, &ctx, "3", Key::Tab);
    frame(&mut app, &ctx, vec![Event::Text("?".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    settle_grid(&mut app, &ctx);
    assert!(app.error.is_some());
    assert!(!app.session.schedule().procurement.total_price.estimated);
    click_label(&mut app, &ctx, "OK");
    frame(&mut app, &ctx, vec![key(Key::A, Modifiers::COMMAND)]);
    grid_text(&mut app, &ctx, "1000?", Key::Enter);
    let currency = app.session.plan().resources.currency.clone();
    assert!(grid_label(&mut app, &ctx, &format!("{currency} 6000.00?")).is_some());

    let estimated_cells = |app: &mut App| {
        frame(app, &ctx, vec![])
            .shapes
            .iter()
            .filter(|s| matches!(&s.shape, Shape::Text(t) if t.galley.job.text.starts_with(&currency) && t.galley.job.text.ends_with('?')))
            .count()
    };
    // The leaf and parent each show ? for Price and Total, plus the project total.
    assert_eq!(estimated_cells(&mut app), 5);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("quotes.jplan");
    jacaplan_formats::save_native(&path, app.session.plan()).unwrap();
    let saved = jacaplan_formats::open_native(&path).unwrap();
    assert_eq!(saved.procurement.items()[1].details.price_cents, 100000);
    assert!(saved.procurement.items()[1].details.price_estimated);
    assert_eq!(saved.procurement.items()[2].details.price_cents, 0);

    click_label(&mut app, &ctx, "Seal");
    for _ in 0..2 {
        frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
    }
    let copied = frame(&mut app, &ctx, vec![Event::Copy]);
    assert!(
        copied
            .platform_output
            .commands
            .iter()
            .any(|command| matches!(command, egui::OutputCommand::CopyText(text) if text == &format!("{currency} 1000.00?")))
    );
    frame(&mut app, &ctx, vec![Event::Paste("1.50".into())]);
    settle_grid(&mut app, &ctx);
    assert_eq!(estimated_cells(&mut app), 0);
    assert_eq!(app.session.schedule().procurement.total_price.cents, 900);
    frame(
        &mut app,
        &ctx,
        vec![Event::Paste(format!("{currency} 1.25?"))],
    );
    settle_grid(&mut app, &ctx);
    assert_eq!(estimated_cells(&mut app), 5);
    assert_eq!(app.session.schedule().procurement.total_price.cents, 750);
}

#[test]
fn procurement_context_inserts_component_and_column_pickers_agree() {
    let mut app = example_app();
    let dir = tempfile::tempdir().unwrap();
    let prefs = dir.path().join("procurement-columns.json");
    app.procurement_view.load_columns(prefs.clone());
    let ctx = Context::default();
    configure(&ctx);
    click_label(&mut app, &ctx, "Procurement");
    click_label(&mut app, &ctx, "+ Add item");
    grid_text(&mut app, &ctx, "Gearbox", Key::Enter);
    let pos = grid_label(&mut app, &ctx, "Gearbox").unwrap();
    right_click_at(&mut app, &ctx, pos);
    settle_grid(&mut app, &ctx);
    click_label(&mut app, &ctx, "Add component");
    grid_text(&mut app, &ctx, "Gear", Key::Tab);
    grid_text(&mut app, &ctx, "3", Key::Tab);
    grid_text(&mut app, &ctx, "12.50", Key::Enter);
    let parts = app.session.plan().procurement.items();
    assert_eq!(parts[1].depth, 1);
    assert_eq!(
        app.session.schedule().procurement.price(&parts[0]).cents,
        3750
    );
    let header = grid_label(&mut app, &ctx, "Price").unwrap();
    right_click_at(&mut app, &ctx, header);
    settle_grid(&mut app, &ctx);
    click_label_at(&mut app, &ctx, "Price", 1);
    egui::Popup::close_all(&ctx);
    settle_grid(&mut app, &ctx);
    assert!(grid_label(&mut app, &ctx, "Price").is_none());
    app.procurement_view = Default::default();
    app.procurement_view.load_columns(prefs);
    assert!(grid_label(&mut app, &ctx, "Price").is_none());
    click_label(&mut app, &ctx, "Columns");
    click_label(&mut app, &ctx, "Price");
    egui::Popup::close_all(&ctx);
    settle_grid(&mut app, &ctx);
    assert!(grid_label(&mut app, &ctx, "Price").is_some());
}

#[test]
fn procurement_dates_are_independent_and_undoable() {
    let mut app = example_app();
    let ctx = Context::default();
    configure(&ctx);
    click_label(&mut app, &ctx, "Procurement");
    show_all_columns(&mut app, &ctx);
    assert!(grid_label(&mut app, &ctx, "Status").is_none());
    assert!(grid_label(&mut app, &ctx, "+ Item").is_none());
    click_label(&mut app, &ctx, "+ Add item");
    grid_text(&mut app, &ctx, "Gasket", Key::Tab);
    grid_text(&mut app, &ctx, "1", Key::Tab);
    grid_text(&mut app, &ctx, "12", Key::Tab);
    let ordered = "2026-01-14".parse().unwrap();
    let received = "2026-01-16".parse().unwrap();
    let loc = app.session.plan().localisation;
    grid_text(&mut app, &ctx, &loc.input_date(ordered), Key::Tab);
    grid_text(&mut app, &ctx, &loc.input_date(received), Key::Enter);
    let d = &app.session.plan().procurement.items()[0].details;
    assert_eq!(d.ordered_date, Some(ordered));
    assert_eq!(d.received_date, Some(received));
    assert!(grid_label(&mut app, &ctx, "Estimated Lead Time").is_some());
    assert!(grid_label(&mut app, &ctx, "Actual Lead Time").is_some());
    assert!(grid_label(&mut app, &ctx, "2 days").is_some());
    assert!(app.command(Command::Undo));
    let d = &app.session.plan().procurement.items()[0].details;
    assert_eq!(d.ordered_date, Some(ordered));
    assert_eq!(d.received_date, None);
    assert!(grid_label(&mut app, &ctx, "2 days").is_none());
}

fn new_item_form(app: &mut App, ctx: &Context) {
    let pos = grid_label(app, ctx, "+ Add item").unwrap();
    right_click_at(app, ctx, pos);
    settle_grid(app, ctx);
    click_label(app, ctx, "Add item with details…");
}

#[test]
fn procurement_xml_choice_regenerates_the_preview_for_each_export() {
    use jacaplan_core::procurement::{Details, Edit};
    let ctx = Context::default();
    configure(&ctx);
    ctx.enable_accesskit();
    let mut app = example_app();
    app.session
        .execute(Command::Procurement(Edit::Add {
            after: None,
            details: Details {
                name: "Bearing".into(),
                part_number: String::new(),
                supplier: String::new(),
                quantity: 2,
                price_cents: 3500,
                price_estimated: false,
                planned_date: None,
                ordered_date: None,
                received_date: None,
                lead_time: "1d".parse().unwrap(),
                predecessors: [TaskId(2)].into(),
                required_by: [TaskId(3)].into(),
            },
        }))
        .unwrap();
    let original = app.session.plan().clone();
    let has_purchase = |app: &App| {
        let preview = app.xml_export_review.as_ref().unwrap();
        preview
            .review
            .as_ref()
            .unwrap()
            .value
            .contains("<Name>Bearing</Name>")
    };
    app.export(None);
    settle_grid(&mut app, &ctx);
    let tasks = "Export procurement items as tasks";
    assert!(has_purchase(&app));
    click_check(&mut app, &ctx, tasks);
    assert!(!has_purchase(&app));
    settle_grid(&mut app, &ctx);
    click_label(&mut app, &ctx, "Cancel");
    assert!(app.xml_export_review.is_none());
    app.export(None);
    assert!(has_purchase(&app));
    assert_eq!(app.session.plan(), &original);
    settle_grid(&mut app, &ctx);
    click_label(&mut app, &ctx, "Cancel");

    app.session
        .execute(Command::CaptureBaseline(original.start))
        .unwrap();
    app.export(None);
    settle_grid(&mut app, &ctx);
    let budget = |app: &App| {
        let preview = app
            .xml_export_review
            .as_ref()
            .unwrap()
            .review
            .as_ref()
            .unwrap();
        jacaplan_formats::mspdi::parse(&preview.value)
            .unwrap()
            .baseline
            .unwrap()
            .usage
            .cost
    };
    assert!(has_purchase(&app));
    assert_eq!(budget(&app), 7000);
    click_check(&mut app, &ctx, tasks);
    assert!(!has_purchase(&app));
    assert_eq!(budget(&app), 0);
    settle_grid(&mut app, &ctx);
    click_check(&mut app, &ctx, tasks);
    assert!(has_purchase(&app));
    assert_eq!(budget(&app), 7000);
    assert_eq!(app.session.plan().baseline_at(0).unwrap().usage.cost, 7000);
    settle_grid(&mut app, &ctx);
    click_label(&mut app, &ctx, "Cancel");
    let item = app.session.plan().procurement.items()[0].id;
    app.session
        .execute(Command::Procurement(Edit::Remove(item)))
        .unwrap();
    app.export(None);
    settle_grid(&mut app, &ctx);
    assert_eq!(budget(&app), 7000);
    click_check(&mut app, &ctx, "Export procurement history");
    assert_eq!(budget(&app), 0);
    assert!(!has_purchase(&app));
}

#[test]
fn procurement_editor_links_both_ways_and_round_trips() {
    let ctx = Context::default();
    configure(&ctx);
    ctx.enable_accesskit();
    let mut app = example_app();
    click_label(&mut app, &ctx, "Procurement");
    new_item_form(&mut app, &ctx);
    frame(&mut app, &ctx, vec![Event::Text("Bearing".into())]);
    click_label(&mut app, &ctx, "0d");
    frame(
        &mut app,
        &ctx,
        vec![key(Key::A, Modifiers::COMMAND), Event::Text("1d".into())],
    );
    click_check(&mut app, &ctx, "Predecessor · #2 Task A · Bench setup");
    click_check(&mut app, &ctx, "Requires item · #5 Draft field guide");
    click_label(&mut app, &ctx, "Add item");
    assert!(!app.procurement_view.editing());
    let item = &app.session.plan().procurement.items()[0];
    assert_eq!(item.details.name, "Bearing");
    assert_eq!(item.details.lead_time.length, WorkDuration::DAY);
    assert_eq!(item.details.predecessors, [TaskId(2)].into());
    assert_eq!(item.details.required_by, [TaskId(5)].into());
    assert_eq!(
        app.session.schedule().rows[4].start.date.to_string(),
        "2026-01-14"
    );

    click_label(&mut app, &ctx, "Gantt");
    app.open_task_information(TaskId(3), &ctx);
    for _ in 0..8 {
        frame(&mut app, &ctx, vec![]);
    }
    click_label(&mut app, &ctx, "Select items…");
    let choice = frame(&mut app, &ctx, vec![])
        .shapes
        .into_iter()
        .find_map(|s| match s.shape {
            Shape::Text(text) if text.galley.job.text.starts_with("Bearing  ·") => {
                Some(text.galley.job.text.clone())
            }
            _ => None,
        })
        .expect("required item option");
    click_label(&mut app, &ctx, &choice);
    if egui::Popup::is_any_open(&ctx) {
        click_label(&mut app, &ctx, "Required items");
    }
    click_label(&mut app, &ctx, "Save changes");
    assert_eq!(
        app.session.plan().procurement.required_for(TaskId(3)),
        [ItemId(1)].into()
    );
    assert_eq!(
        app.session.schedule().rows[2].start.date.to_string(),
        "2026-01-14"
    );
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("purchase.jplan");
    jacaplan_formats::save_native(&path, app.session.plan()).unwrap();
    let reopened = jacaplan_formats::open_native_session(&path).unwrap();
    assert_eq!(reopened.plan(), app.session.plan());
    assert_eq!(reopened.schedule(), app.session.schedule());
    let xml = jacaplan_formats::mspdi::review_export(reopened.plan()).unwrap();
    assert!(xml.value.contains("<Name>Bearing</Name>"));
    assert!(
        xml.omissions
            .iter()
            .any(|line| line.contains("editable bill of materials"))
    );
}

#[test]
fn gantt_predecessors_edit_task_and_bom_links_together() {
    use jacaplan_core::procurement::{Edit, Outline};
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    click_label(&mut app, &ctx, "Procurement");
    click_label(&mut app, &ctx, "+ Add item");
    frame(
        &mut app,
        &ctx,
        vec![Event::Paste("Motor\nShaft\nPlate\nCable".into())],
    );
    settle_grid(&mut app, &ctx);
    assert!(app.command(Command::Procurement(Edit::Outline(
        ItemId(2),
        Outline::Indent
    ))));
    click_label(&mut app, &ctx, "Gantt");
    let column = crate::Column::Predecessors;
    app.select(TaskId(5), false);
    frame(&mut app, &ctx, vec![key(Key::F4, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![Event::Text("BOM[1.1, 3]".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert!(app.error.is_none(), "{:?}", app.error);
    assert_eq!(
        app.session.plan().procurement.required_for(TaskId(5)),
        [ItemId(2), ItemId(4)].into()
    );
    assert!(app.session.plan().tasks[4].predecessors.is_empty());
    app.paste_gantt((6, 5), "3, 6; BOM[1.1, 3]");
    assert!(app.error.is_none(), "{:?}", app.error);
    settle_grid(&mut app, &ctx);
    let output = frame(&mut app, &ctx, vec![]);
    let palette = Palette::current(&ctx);
    for label in ["BOM[1.1, 3]", "3, 6; BOM[1.1, 3]"] {
        let job = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.job.text == label => Some(&t.galley.job),
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing predecessor label {label}"));
        let last = job.sections.last().unwrap();
        assert_eq!(&job.text[last.byte_range.clone()], "BOM[1.1, 3]");
        assert_eq!(last.format.color, palette.muted);
        if job.sections.len() > 1 {
            assert_eq!(job.sections[0].format.color, palette.accent);
        }
    }
    let before = app.session.plan().clone();
    assert!(app.start_edit(TaskId(7), column));
    assert_eq!(app.edit.as_ref().unwrap().text, "3, 6; BOM[1.1, 3]");
    app.edit.as_mut().unwrap().text = "3, 5; BOM[1.1, 99]".into();
    assert!(!app.finish_edit());
    assert_eq!(app.session.plan(), &before);
    assert!(app.error.take().unwrap().contains("99"));
    app.edit.as_mut().unwrap().text = "3, 5; BOM[3]".into();
    assert!(app.finish_edit());
    assert!(grid_label(&mut app, &ctx, "3, 5; BOM[3]").is_some());
    assert_eq!(
        app.session.plan().procurement.required_for(TaskId(7)),
        [ItemId(4)].into()
    );
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan(), &before);
    app.paste_gantt((6, 5), "3, 6");
    assert!(
        app.session
            .plan()
            .procurement
            .required_for(TaskId(7))
            .is_empty()
    );
    assert_eq!(app.cell_text(TaskId(7), column), "3, 6");
    assert!(app.start_edit(TaskId(5), column));
    app.edit.as_mut().unwrap().text.clear();
    assert!(app.finish_edit());
    assert!(
        app.session
            .plan()
            .procurement
            .required_for(TaskId(5))
            .is_empty()
    );
    assert!(app.cell_text(TaskId(5), column).is_empty());

    let id = app.session.next_task_id();
    let draft = crate::NewTaskRow {
        gap: None,
        name: "Final check".into(),
        duration: "1d".into(),
        predecessors: "7; BOM[1.1]".into(),
        focus: None,
    };
    app.new_task_row = Some(draft);
    assert!(app.finish_edit());
    assert_eq!(app.cell_text(id, column), "7; BOM[1.1]");
    assert!(app.command(Command::Undo));
    assert!(app.session.plan().index(id).is_none());
    assert!(app.session.plan().procurement.required_for(id).is_empty());
}

#[test]
fn procurement_keyboard_indents_and_editing_keeps_validation_errors_local() {
    let ctx = Context::default();
    configure(&ctx);
    ctx.enable_accesskit();
    let mut app = example_app();
    let dir = tempfile::tempdir().unwrap();
    let prefs = dir.path().join("procurement-columns.json");
    app.procurement_view.load_columns(prefs.clone());
    click_label(&mut app, &ctx, "Procurement");
    for name in ["Drive assembly", "Bearing"] {
        new_item_form(&mut app, &ctx);
        frame(&mut app, &ctx, vec![Event::Text(name.into())]);
        click_label(&mut app, &ctx, "Add item");
    }
    let before_indent = app.session.plan().clone();
    frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::ALT)]);
    assert_eq!(app.session.plan(), &before_indent);
    click_label(&mut app, &ctx, "Cancel");
    assert_eq!(app.session.plan(), &before_indent);
    frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::ALT)]);
    click_check(&mut app, &ctx, "Don’t show this again");
    click_label(&mut app, &ctx, "Confirm indent");
    settle_grid(&mut app, &ctx);
    let bold = jacaplan_formats::reports::design::ReportTextFace::Bold.name();
    assert!(frame(&mut app, &ctx, vec![]).shapes.iter().any(|shape| matches!(&shape.shape,
        Shape::Text(t) if t.galley.job.text == "Drive assembly" && t.galley.job.sections[0].format.font_id.family == egui::FontFamily::Name(bold.into()))));
    assert_eq!(app.session.plan().procurement.items()[1].depth, 1);
    frame(&mut app, &ctx, vec![key(Key::ArrowLeft, Modifiers::ALT)]);
    assert_eq!(app.session.plan().procurement.items()[1].depth, 0);
    app.procurement_view.load_columns(prefs);
    frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::ALT)]);
    assert_eq!(app.session.plan().procurement.items()[1].depth, 1);
    frame(&mut app, &ctx, vec![key(Key::ArrowLeft, Modifiers::ALT)]);
    let before = app.session.plan().clone();
    new_item_form(&mut app, &ctx);
    click_label(&mut app, &ctx, "Add item");
    assert!(app.procurement_view.editing());
    assert!(app.error.is_none());
    click_label(&mut app, &ctx, "Cancel");
    assert_eq!(app.session.plan(), &before);
    click_label(&mut app, &ctx, "Bearing");
    frame(&mut app, &ctx, vec![key(Key::Delete, Modifiers::NONE)]);
    click_label(&mut app, &ctx, "Delete item");
    assert_eq!(app.session.plan().procurement.items().len(), 1);
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan(), &before);
}

#[test]
fn procurement_border_insert_places_a_component_before_the_lower_item() {
    let mut app = example_app();
    let ctx = Context::default();
    configure(&ctx);
    click_label(&mut app, &ctx, "Procurement");
    click_label(&mut app, &ctx, "+ Add item");
    grid_text(&mut app, &ctx, "Gearbox", Key::Enter);
    right_click_label(&mut app, &ctx, "Gearbox");
    click_label(&mut app, &ctx, "Add component");
    grid_text(&mut app, &ctx, "Shaft", Key::Enter);
    let original = app.session.plan().clone();
    click_insert(&mut app, &ctx, "Gearbox", true, 32.0);
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert_eq!(app.session.plan(), &original);
    click_insert(&mut app, &ctx, "Shaft", false, 32.0);
    grid_text(&mut app, &ctx, "Seal", Key::Enter);
    let items = app.session.plan().procurement.items();
    assert_eq!(items.len(), 3);
    assert_eq!(items[1].details.name, "Seal");
    assert_eq!(items[1].depth, 1);
}

#[test]
fn add_below_uses_first_child_or_next_sibling_according_to_expansion() {
    let mut app = example_app();
    let ctx = Context::default();
    configure(&ctx);
    click_label(&mut app, &ctx, "Procurement");
    click_label(&mut app, &ctx, "+ Add item");
    grid_text(&mut app, &ctx, "Gearbox", Key::Enter);
    let add = |app: &mut App, action: &str, name: &str| {
        let pos = grid_label(app, &ctx, "Gearbox").unwrap();
        right_click_at(app, &ctx, pos);
        settle_grid(app, &ctx);
        click_label(app, &ctx, action);
        grid_text(app, &ctx, name, Key::Enter);
    };
    add(&mut app, "Add component", "Shaft");
    add(&mut app, "Add item below", "Seal");
    let outline = |app: &App| {
        app.session
            .plan()
            .procurement
            .items()
            .iter()
            .map(|row| (row.id.0, row.depth))
            .collect::<Vec<_>>()
    };
    assert_eq!(outline(&app), [(1, 0), (3, 1), (2, 1)]);
    let name = grid_label(&mut app, &ctx, "Gearbox").unwrap();
    let out = frame(&mut app, &ctx, vec![]);
    let mark = out
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            Shape::Path(path)
                if path.points.len() == 3 && path.fill == Palette::current(&ctx).muted =>
            {
                let center = egui::Rect::from_points(&path.points).center();
                (center.x < name.x && (center.y - name.y).abs() < 5.0).then_some(center)
            }
            _ => None,
        })
        .unwrap();
    frame(
        &mut app,
        &ctx,
        vec![Event::PointerMoved(mark), report_pointer_button(mark, true)],
    );
    frame(&mut app, &ctx, vec![report_pointer_button(mark, false)]);
    settle_grid(&mut app, &ctx);
    assert!(grid_label(&mut app, &ctx, "Seal").is_none());
    add(&mut app, "Add item below", "Coupling");
    assert_eq!(outline(&app), [(1, 0), (3, 1), (2, 1), (4, 0)]);
    assert!(grid_label(&mut app, &ctx, "Shaft").is_none());
    drag_table_rows(
        &mut app,
        &ctx,
        "Move procurement item Coupling",
        "Move procurement item Gearbox",
        true,
    );
    assert_eq!(outline(&app), [(1, 0), (4, 1), (3, 1), (2, 1)]);
    settle_grid(&mut app, &ctx);
    assert!(grid_label(&mut app, &ctx, "Shaft").is_some());
    assert!(app.command(Command::Undo));
    assert_eq!(outline(&app), [(1, 0), (3, 1), (2, 1), (4, 0)]);
}

#[test]
fn total_price_row_is_read_only_copyable_and_excluded_from_bom_numbering() {
    let mut app = example_app();
    let ctx = Context::default();
    configure(&ctx);
    click_label(&mut app, &ctx, "Procurement");
    show_all_columns(&mut app, &ctx);
    assert!(grid_label(&mut app, &ctx, "Total Price").is_some());
    assert!(app.session.plan().procurement.is_empty());
    click_label(&mut app, &ctx, "+ Add item");
    frame(
        &mut app,
        &ctx,
        vec![Event::Paste("Drive\t2\t75.00\nCable\t3\t4.50".into())],
    );
    settle_grid(&mut app, &ctx);
    let pos = grid_label(&mut app, &ctx, "Drive").unwrap();
    right_click_at(&mut app, &ctx, pos);
    settle_grid(&mut app, &ctx);
    click_label(&mut app, &ctx, "Add component");
    grid_text(&mut app, &ctx, "Bearing", Key::Tab);
    grid_text(&mut app, &ctx, "4", Key::Tab);
    grid_text(&mut app, &ctx, "3.00", Key::Enter);
    assert_eq!(app.session.schedule().procurement.total_price.cents, 3750);
    assert!(grid_label(&mut app, &ctx, "1.1").is_some());
    let plan = app.session.plan().clone();
    click_label(&mut app, &ctx, "Total Price");
    frame(&mut app, &ctx, vec![Event::Text("changed".into())]);
    frame(&mut app, &ctx, vec![Event::Paste("unexpected item".into())]);
    assert!(!app.procurement_view.inline_active());
    assert_eq!(app.session.plan(), &plan);
    frame(&mut app, &ctx, vec![key(Key::ArrowLeft, Modifiers::NONE)]);
    for _ in 0..4 {
        frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::SHIFT)]);
    }
    let copied = frame(&mut app, &ctx, vec![Event::Copy]);
    let expected = format!("\tTotal Price\t\t\t{} 37.50", plan.resources.currency);
    assert!(
        copied
            .platform_output
            .commands
            .iter()
            .any(|command| matches!(command,
                egui::OutputCommand::CopyText(text) if text==&expected
            )),
        "{:?}",
        copied.platform_output.commands
    );
    click_label(&mut app, &ctx, "Cable");
    frame(&mut app, &ctx, vec![Event::Paste("Lead\t2\t1.00".into())]);
    settle_grid(&mut app, &ctx);
    assert_eq!(
        app.session.plan().procurement.items()[2].details.name,
        "Lead"
    );
    assert_eq!(app.session.schedule().procurement.total_price.cents, 2600);
}

#[test]
fn available_marks_estimates_without_status_colours_across_themes() {
    use crate::theme::ThemeChoice;
    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    click_label(&mut app, &ctx, "Procurement");
    show_all_columns(&mut app, &ctx);
    click_label(&mut app, &ctx, "+ Add item");
    frame(
        &mut app,
        &ctx,
        vec![Event::Paste("Drive\nShaft\nCoupling\nNut".into())],
    );
    settle_grid(&mut app, &ctx);
    let items = app.session.plan().procurement.items();
    let mut shaft = items[1].details.clone();
    shaft.received_date = Some("2026-01-14".parse().unwrap());
    let mut nut = items[3].details.clone();
    nut.ordered_date = Some("2026-01-13".parse().unwrap());
    nut.lead_time.estimated = Some(true);
    let mut coupling = items[2].details.clone();
    coupling.ordered_date = Some("2026-01-13".parse().unwrap());
    use jacaplan_core::procurement::{Edit, Outline};
    assert!(app.command(Command::Procurement(Edit::Update {
        id: ItemId(4),
        details: nut,
    })));
    assert!(app.command(Command::Procurement(Edit::Update {
        id: ItemId(3),
        details: coupling,
    })));
    assert!(app.command(Command::Procurement(Edit::Update {
        id: ItemId(2),
        details: shaft
    })));
    assert!(app.command(Command::Procurement(Edit::Outline(
        ItemId(2),
        Outline::Indent
    ))));
    for choice in ThemeChoice::ALL {
        crate::theme::apply(&ctx, choice);
        settle_grid(&mut app, &ctx);
        let x = grid_label(&mut app, &ctx, "Available").unwrap().x;
        let calculated_x = grid_label(&mut app, &ctx, "Actual Lead Time").unwrap().x;
        let mut available_color = None;
        for (name, estimated) in [
            ("Drive", false),
            ("Shaft", false),
            ("Coupling", false),
            ("Nut", true),
        ] {
            let y = grid_label(&mut app, &ctx, name).unwrap().y;
            let point = egui::pos2(x, y);
            let out = frame(&mut app, &ctx, vec![]);
            let (text, color) = out
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    Shape::Text(t)
                        if shape.clip_rect.contains(point)
                            && (t.pos.y + t.galley.size().y * 0.5 - y).abs() < 6.0 =>
                    {
                        Some((&t.galley.job.text, t.galley.job.sections[0].format.color))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing Available text for {name} in {choice:?}"));
            // Available uses the same neutral background as other calculated cells.
            let fills = |x| {
                out.shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        Shape::Rect(r)
                            if r.rect.contains(egui::pos2(x, y))
                                && r.rect.height() <= crate::table::ROW_HEIGHT
                                && r.fill.a() > 0 =>
                        {
                            Some(r.fill)
                        }
                        _ => None,
                    })
                    .collect::<Vec<_>>()
            };
            assert_eq!(fills(x), fills(calculated_x), "{choice:?} {name}");
            assert_eq!(text.ends_with('?'), estimated, "{choice:?} {name} {text}");
            assert_eq!(
                *available_color.get_or_insert(color),
                color,
                "{choice:?} {name}"
            );
        }
    }
    crate::theme::apply(&ctx, ThemeChoice::System);
}

#[test]
fn procurement_defaults_to_entry_without_usable_preferences() {
    let mut app = example_app();
    let ctx = Context::default();
    configure(&ctx);
    click_label(&mut app, &ctx, "Procurement");
    assert!(grid_label(&mut app, &ctx, "Price risk class").is_some());
    assert!(grid_label(&mut app, &ctx, "Ordered date").is_none());

    let dir = tempfile::tempdir().unwrap();
    let prefs = dir.path().join("procurement-columns.json");
    show_all_columns(&mut app, &ctx);
    std::fs::write(&prefs, b"[").unwrap();
    app.procurement_view.load_columns(prefs);
    settle_grid(&mut app, &ctx);
    assert!(grid_label(&mut app, &ctx, "Price risk class").is_some());
    assert!(grid_label(&mut app, &ctx, "Ordered date").is_none());
}

#[test]
fn procurement_entry_preset_keeps_paste_order_after_reopening() {
    use jacaplan_core::schedule_risk::Class;

    let mut app = example_app();
    let dir = tempfile::tempdir().unwrap();
    let prefs = dir.path().join("procurement-columns.json");
    app.procurement_view.load_columns(prefs.clone());
    let ctx = Context::default();
    configure(&ctx);
    click_label(&mut app, &ctx, "Procurement");
    assert!(grid_label(&mut app, &ctx, "Price risk class").is_some());
    assert!(grid_label(&mut app, &ctx, "Total").is_none());

    show_all_columns(&mut app, &ctx);
    app.procurement_view = Default::default();
    app.procurement_view.load_columns(prefs.clone());
    settle_grid(&mut app, &ctx);
    assert!(grid_label(&mut app, &ctx, "Total").is_some());
    assert!(grid_label(&mut app, &ctx, "Ordered date").is_some());

    click_label(&mut app, &ctx, "Columns");
    let pos = grid_label(&mut app, &ctx, "Presaved").unwrap();
    frame(&mut app, &ctx, vec![Event::PointerMoved(pos)]);
    settle_grid(&mut app, &ctx);
    click_label(&mut app, &ctx, "Entry");
    egui::Popup::close_all(&ctx);

    app.procurement_view = Default::default();
    app.procurement_view.load_columns(prefs);
    settle_grid(&mut app, &ctx);
    assert!(grid_label(&mut app, &ctx, "BOM").is_some());
    assert!(grid_label(&mut app, &ctx, "Total").is_none());
    click_label(&mut app, &ctx, "+ Add item");
    let planned = "2026-01-14".parse().unwrap();
    let date = app.session.plan().localisation.input_date(planned);
    let row = format!("Motor\t2\t6.50\tHigh\t{date}\t3ed?\tLow\t2\t5\tM-01\tNorth Supply");
    frame(&mut app, &ctx, vec![Event::Paste(row)]);
    assert!(app.error.is_none(), "{:?}", app.error);
    let item = &app.session.plan().procurement.items()[0].details;
    assert_eq!(item.name, "Motor");
    assert_eq!(item.quantity, 2);
    assert_eq!(item.price_cents, 650);
    assert_eq!(item.planned_date, Some(planned));
    assert_eq!(
        item.lead_time
            .display_with_units(app.session.plan().work_time_units)
            .to_string(),
        "3ed?"
    );
    assert_eq!(item.predecessors, [TaskId(2)].into());
    assert_eq!(item.required_by, [TaskId(5)].into());
    assert_eq!(item.part_number, "M-01");
    assert_eq!(item.supplier, "North Supply");
    let risk = &app.session.plan().schedule_risk;
    assert_eq!(risk.prices[&ItemId(1)], Class::High);
    assert_eq!(risk.purchases[&ItemId(1)].class, Class::Low);
}

#[test]
fn procurement_presets_dates_and_progress_are_editable_and_persist() {
    let mut app = example_app();
    let dir = tempfile::tempdir().unwrap();
    let prefs = dir.path().join("procurement-columns.json");
    app.procurement_view.load_columns(prefs.clone());
    let ctx = Context::default();
    configure(&ctx);
    click_label(&mut app, &ctx, "Procurement");
    click_label(&mut app, &ctx, "+ Add item");
    grid_text(&mut app, &ctx, "Pumps", Key::Tab);
    grid_text(&mut app, &ctx, "2", Key::Tab);
    grid_text(&mut app, &ctx, "12", Key::Enter);
    let open_presets = |app: &mut App| {
        click_label(app, &ctx, "Columns");
        let pos = grid_label(app, &ctx, "Presaved").unwrap();
        frame(app, &ctx, vec![Event::PointerMoved(pos)]);
        settle_grid(app, &ctx);
    };
    open_presets(&mut app);
    click_label(&mut app, &ctx, "Scheduling");
    egui::Popup::close_all(&ctx);
    app.procurement_view = Default::default();
    app.procurement_view.load_columns(prefs.clone());
    settle_grid(&mut app, &ctx);
    assert!(grid_label(&mut app, &ctx, "Price").is_none());
    assert!(grid_label(&mut app, &ctx, "Ordered date").is_some());
    assert!(grid_label(&mut app, &ctx, "Planned procurement date").is_some());
    let day = "2026-01-14".parse().unwrap();
    let date = app.session.plan().localisation.input_date(day);
    click_label(&mut app, &ctx, "Pumps");
    frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
    grid_text(&mut app, &ctx, &date, Key::Tab);
    grid_text(&mut app, &ctx, &date, Key::Tab);
    frame(&mut app, &ctx, vec![key(Key::Tab, Modifiers::NONE)]);
    grid_text(&mut app, &ctx, "3ed?", Key::Enter);
    let item = &app.session.plan().procurement.items()[0];
    assert_eq!(item.details.planned_date, Some(day));
    assert_eq!(item.details.ordered_date, Some(day));
    assert_eq!(item.details.lead_time.estimated, Some(true));
    assert!(grid_label(&mut app, &ctx, "3ed?").is_some());
    assert!(app.command(Command::CaptureBaseline(day)));
    open_presets(&mut app);
    click_label(&mut app, &ctx, "Cost tracking");
    egui::Popup::close_all(&ctx);
    settle_grid(&mut app, &ctx);
    assert!(grid_label(&mut app, &ctx, "Committed cost").is_some());
    assert!(grid_label(&mut app, &ctx, "100%").is_some());
    assert!(grid_label(&mut app, &ctx, "0%").is_some());
    open_presets(&mut app);
    click_label(&mut app, &ctx, "Preset name");
    frame(&mut app, &ctx, vec![Event::Text("Weekly review".into())]);
    click_label(&mut app, &ctx, "Save current columns");
    egui::Popup::close_all(&ctx);
    app.procurement_view = Default::default();
    app.procurement_view.load_columns(prefs);
    settle_grid(&mut app, &ctx);
    assert!(grid_label(&mut app, &ctx, "Committed cost").is_some());
    open_presets(&mut app);
    assert!(grid_label(&mut app, &ctx, "Weekly review").is_some());
}

#[test]
fn purchase_risk_editor_and_saved_percentiles_follow_the_live_plan() {
    use jacaplan_core::schedule_risk::{self as risk, Distribution};
    let mut app = example_app();
    let ctx = Context::default();
    configure(&ctx);
    click_label(&mut app, &ctx, "Procurement");
    click_label(&mut app, &ctx, "+ Add item");
    grid_text(&mut app, &ctx, "Lead risk test", Key::Enter);
    let mut details = app.session.plan().procurement.items()[0].details.clone();
    details.lead_time = "5ed".parse().unwrap();
    assert!(app.command(Command::Procurement(
        jacaplan_core::procurement::Edit::Update {
            id: ItemId(1),
            details: details.clone()
        }
    )));
    right_click_label(&mut app, &ctx, "Lead risk test");
    click_label(&mut app, &ctx, "Lead time uncertainty…");
    // Entry also shows "None" in the risk cells underneath the modal.
    let none_labels = frame(&mut app, &ctx, vec![])
        .shapes
        .iter()
        .filter(|s| matches!(&s.shape, Shape::Text(t) if t.galley.job.text == "None"))
        .count();
    click_label_at(&mut app, &ctx, "None", none_labels - 1);
    click_label(&mut app, &ctx, "Low (-10%/+20%)");
    click_label(&mut app, &ctx, "PERT");
    click_label(&mut app, &ctx, "Save lead time uncertainty");
    assert_eq!(
        app.session.plan().schedule_risk.purchases[&ItemId(1)].distribution,
        Distribution::Pert
    );
    click_label(&mut app, &ctx, "Close");
    let simulation = risk::simulate(
        app.session.plan(),
        risk::Options {
            iterations: 24,
            seed: 2,
        },
        |_| true,
    )
    .unwrap();
    let p80 = app
        .session
        .plan()
        .localisation
        .date_time(simulation.purchases[&ItemId(1)].percentiles.p80);
    assert!(app.command(Command::ScheduleRisk(risk::Edit::Save(Box::new(
        risk::SavedRun {
            recorded: chrono::Utc::now(),
            simulation
        }
    )))));
    click_label(&mut app, &ctx, "Columns");
    let pos = grid_label(&mut app, &ctx, "Presaved").unwrap();
    frame(&mut app, &ctx, vec![Event::PointerMoved(pos)]);
    settle_grid(&mut app, &ctx);
    click_label(&mut app, &ctx, "Lead time risk");
    egui::Popup::close_all(&ctx);
    settle_grid(&mut app, &ctx);
    assert!(
        app.session
            .plan()
            .schedule_risk
            .current(app.session.plan())
            .is_some()
    );
    let output = frame(&mut app, &ctx, vec![]);
    let labels = output
        .shapes
        .iter()
        .filter_map(|shape| {
            if let Shape::Text(t) = &shape.shape {
                Some(t.galley.job.text.as_str())
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    assert!(
        labels.contains(&p80.as_str()),
        "Expected {p80} in {labels:?}"
    );
    details.lead_time = "7ed".parse().unwrap();
    assert!(app.command(Command::Procurement(
        jacaplan_core::procurement::Edit::Update {
            id: ItemId(1),
            details
        }
    )));
    settle_grid(&mut app, &ctx);
    assert!(grid_label(&mut app, &ctx, &p80).is_none());
}

#[test]
fn procurement_risk_dropdowns_edit_independently_and_support_grid_paste() {
    use jacaplan_core::schedule_risk::{Class, Distribution, Edit, Profile};
    let mut app = example_app();
    let ctx = Context::default();
    configure(&ctx);
    ctx.enable_accesskit();
    click_label(&mut app, &ctx, "Procurement");
    click_label(&mut app, &ctx, "Columns");
    let pos = grid_label(&mut app, &ctx, "Presaved").unwrap();
    frame(&mut app, &ctx, vec![Event::PointerMoved(pos)]);
    settle_grid(&mut app, &ctx);
    click_label(&mut app, &ctx, "Risk inputs");
    egui::Popup::close_all(&ctx);
    settle_grid(&mut app, &ctx);
    click_label(&mut app, &ctx, "+ Add item");
    frame(
        &mut app,
        &ctx,
        vec![Event::Paste(
            "Wheel\tLow\tHigh\t5d?\t21?\nMotor\tMedium\tLow\t2d\t100".into(),
        )],
    );
    settle_grid(&mut app, &ctx);
    assert!(app.error.is_none(), "{:?}", app.error);
    let id = ItemId(1);
    assert_eq!(app.session.plan().schedule_risk.prices[&id], Class::High);
    assert_eq!(
        app.session.plan().schedule_risk.purchases[&id].class,
        Class::Low
    );
    let profile = Profile {
        distribution: Distribution::Pert,
        ..Default::default()
    };
    assert!(app.command(Command::ScheduleRisk(Edit::Purchase {
        item: id,
        profile: Some(profile)
    })));
    let open = |app: &mut App, field: &str| {
        let label = format!("BOM 1 · {field} choices");
        let tree = frame(app, &ctx, vec![])
            .platform_output
            .accesskit_update
            .unwrap();
        let rect = tree
            .nodes
            .iter()
            .find(|(_, node)| node.label() == Some(label.as_str()))
            .unwrap_or_else(|| panic!("Missing {label}"))
            .1
            .bounds()
            .unwrap();
        let pos = egui::pos2(
            ((rect.x0 + rect.x1) / 2.0) as f32,
            ((rect.y0 + rect.y1) / 2.0) as f32,
        );
        let button = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(app, &ctx, vec![Event::PointerMoved(pos), button(true)]);
        frame(app, &ctx, vec![button(false)]);
        settle_grid(app, &ctx);
        assert!(egui::Popup::is_any_open(&ctx), "Failed to open {label}");
    };
    open(&mut app, "Lead time risk class");
    click_label(&mut app, &ctx, "Very high (-25%/+200%)");
    let risk = &app.session.plan().schedule_risk;
    assert_eq!(risk.purchases[&id].class, Class::VeryHigh);
    assert_eq!(risk.purchases[&id].distribution, Distribution::Pert);
    assert_eq!(risk.prices[&id], Class::High);
    open(&mut app, "Price risk class");
    click_label(&mut app, &ctx, "None");
    assert!(!app.session.plan().schedule_risk.prices.contains_key(&id));
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan().schedule_risk.prices[&id], Class::High);
    click_label(&mut app, &ctx, "Wheel");
    frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![key(Key::F2, Modifiers::NONE)]);
    grid_text(&mut app, &ctx, "med", Key::Tab);
    assert_eq!(
        app.session.plan().schedule_risk.purchases[&id].class,
        Class::Medium
    );
    grid_text(&mut app, &ctx, "very high", Key::Enter);
    assert_eq!(
        app.session.plan().schedule_risk.prices[&id],
        Class::VeryHigh
    );
    let plan = app.session.plan().clone();
    click_label(&mut app, &ctx, "Wheel");
    frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![Event::Paste("Low\tinvalid".into())]);
    assert_eq!(&plan, app.session.plan());
    assert!(app.error.is_some());
}

#[test]
fn reordered_procurement_columns_restore_current_and_presaved_paste_order() {
    let mut app = example_app();
    let dir = tempfile::tempdir().unwrap();
    let prefs = dir.path().join("procurement-columns.json");
    app.procurement_view.load_columns(prefs.clone());
    let ctx = Context::default();
    configure(&ctx);
    click_label(&mut app, &ctx, "Procurement");
    super::selection::drag_column_before(&mut app, &ctx, "Price", "Qty");
    let open_presets = |app: &mut App| {
        click_label(app, &ctx, "Columns");
        let pos = grid_label(app, &ctx, "Presaved").unwrap();
        frame(app, &ctx, vec![Event::PointerMoved(pos)]);
        settle_grid(app, &ctx);
    };
    open_presets(&mut app);
    click_label(&mut app, &ctx, "Preset name");
    frame(&mut app, &ctx, vec![Event::Text("Prices first".into())]);
    click_label(&mut app, &ctx, "Save current columns");
    egui::Popup::close_all(&ctx);
    app.procurement_view = Default::default();
    app.procurement_view.load_columns(prefs);
    settle_grid(&mut app, &ctx);
    let moved = |app: &mut App| {
        grid_label(app, &ctx, "Price").unwrap().x < grid_label(app, &ctx, "Qty").unwrap().x
    };
    assert!(moved(&mut app));
    for label in ["Entry", "Prices first"] {
        open_presets(&mut app);
        click_label(&mut app, &ctx, label);
        egui::Popup::close_all(&ctx);
        settle_grid(&mut app, &ctx);
        assert_eq!(moved(&mut app), label == "Prices first");
    }
    click_label(&mut app, &ctx, "+ Add item");
    frame(&mut app, &ctx, vec![Event::Paste("Motor\t12.50\t3".into())]);
    assert!(app.error.is_none(), "{:?}", app.error);
    let item = &app.session.plan().procurement.items()[0].details;
    assert_eq!((item.price_cents, item.quantity), (1250, 3));
}
