use super::*;

#[test]
fn saved_reports_start_at_the_first_entry_and_appear_in_the_organizer() {
    use jacaplan_core::{
        Command,
        report::{
            ProjectReportSource, ProjectReportTable, ReportAccent, ReportBlock, ReportBounds,
            ReportContent, ReportTemplate, ScheduleRiskSection,
        },
        server_api::PresenceTarget,
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let with_content = |name: &str, content| {
        let mut report = ReportTemplate::Blank.create(name.into());
        report.pages[0].blocks.push(ReportBlock {
            title: name.into(),
            bounds: ReportBounds::new(0, 0, 24, 12),
            accent: ReportAccent::Blue,
            content,
            appearance: Default::default(),
        });
        report
    };
    let rendered = |output: &egui::FullOutput, label: &str| {
        output.shapes.iter().any(
            |item| matches!(&item.shape, egui::Shape::Text(text) if text.galley.job.text == label),
        )
    };
    click_label(&mut app, &ctx, "Reports");
    let gallery = frame(&mut app, &ctx, vec![]);
    assert!(rendered(&gallery, "Project overview"));
    assert!(!rendered(&gallery, "Build and gate readiness"));
    assert!(!rendered(&gallery, "Prototype cost decisions"));
    assert!(
        app.report_designer
            .presence_target(app.session.plan())
            .is_none()
    );

    for (name, content) in [
        (
            "Current forecast",
            ReportContent::ScheduleRisk {
                section: ScheduleRiskSection::FinishCurve,
            },
        ),
        (
            "Current capacity",
            ReportContent::ProjectTable {
                table: ProjectReportTable::new(ProjectReportSource::BacklogCapacity),
            },
        ),
    ] {
        assert!(app.command(Command::SaveReport {
            index: None,
            report: with_content(name, content)
        }));
    }
    let plan = app.session.plan().clone();
    frame(&mut app, &ctx, vec![]);
    assert!(matches!(
        app.report_designer.presence_target(&plan),
        Some(PresenceTarget::Report { index: 0, .. })
    ));
    click_label_at(&mut app, &ctx, "Current forecast", 0);
    let saved = frame(&mut app, &ctx, vec![]);
    assert!(rendered(&saved, "Current capacity"));
    click_label(&mut app, &ctx, "Current capacity");
    click_label(&mut app, &ctx, "Organizer…");
    let organizer = frame(&mut app, &ctx, vec![]);
    assert!(rendered(&organizer, "Current forecast"));
    assert_eq!(app.session.plan(), &plan);
}

#[test]
fn read_only_report_selection_shares_highlights_without_editing_the_page() {
    use crate::{EditorConnection, EditorSnapshot, PresenceMode, PresenceTarget, ProjectAccess};
    use jacaplan_core::{
        Command,
        report::{
            ReportAccent, ReportBlock, ReportBounds, ReportContent, ReportPage, ReportTemplate,
        },
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let mut report = ReportTemplate::Blank.create("Read-only review".into());
    for (title, row) in [("First review section", 0), ("Second review section", 8)] {
        report.pages[0].blocks.push(ReportBlock {
            title: title.into(),
            bounds: ReportBounds::new(0, row, 18, 7),
            accent: ReportAccent::Teal,
            content: ReportContent::Text {
                body: "Read these notes".into(),
            },
            appearance: Default::default(),
        });
    }
    report.pages.push(ReportPage::default());
    assert!(app.command(Command::SaveReport {
        index: None,
        report
    }));
    app.saved = app.session.plan().clone();
    let mut access = ProjectAccess::OWNER;
    access.reports.edit = false;
    let original = app.saved.clone();
    app.open_workspace(
        &ctx,
        EditorConnection {
            server: crate::server_client::Server::offline_test(),
            project: "1".into(),
        },
        EditorSnapshot {
            access,
            revision: 1,
            plan: original.clone(),
        },
    );
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    click_label(&mut app, &ctx, "Reports");
    click_label(&mut app, &ctx, "First review section");
    let activity = app.workspace_activity(&ctx);
    assert_eq!(activity.mode, PresenceMode::Viewing);
    assert_eq!(
        activity.target,
        Some(PresenceTarget::Report {
            index: 0,
            page: Some(0),
            item: Some(0)
        })
    );
    let first_focus = ctx.memory(|memory| memory.focused()).unwrap();

    frame(&mut app, &ctx, vec![key(Key::Tab, Modifiers::NONE)]);
    let second_focus = ctx.memory(|memory| memory.focused()).unwrap();
    assert_ne!(second_focus, first_focus);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(
        app.workspace_activity(&ctx).target,
        Some(PresenceTarget::Report {
            index: 0,
            page: Some(0),
            item: Some(1),
        })
    );
    frame(&mut app, &ctx, vec![key(Key::Delete, Modifiers::NONE)]);
    click_label(&mut app, &ctx, "+ Page");
    assert_eq!(app.session.plan(), &original);
    assert!(!app.report_designer.has_dialog());
    click_label(&mut app, &ctx, "Next page");
    assert_eq!(
        app.workspace_activity(&ctx).target,
        Some(PresenceTarget::Report {
            index: 0,
            page: Some(1),
            item: None,
        })
    );
}

#[test]
fn report_designer_adds_capacity_and_baseline_comparisons_from_the_canvas() {
    use jacaplan_core::{
        Command, Resource, ResourceId, ResourceKind,
        report::{ReportContent, ReportField, ReportTemplate, ReportTimeData},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let start = app.session.plan().start;
    assert!(app.command(Command::CaptureBaseline(start)));
    assert!(app.command(Command::CaptureBaselineSlot {
        slot: 1,
        saved_on: start,
    }));
    assert!(app.command(Command::SaveResource(Resource::new(
        ResourceId(0),
        "Controls engineer",
        ResourceKind::Work,
    ))));
    assert!(app.command(Command::SaveReport {
        index: None,
        report: ReportTemplate::Table.create("Pilot verification".into()),
    }));
    click_label(&mut app, &ctx, "Reports");
    click_label_at(&mut app, &ctx, "Tasks", 1);
    scroll_to_report_control(&mut app, &ctx, "Baseline date columns");
    click_label(&mut app, &ctx, "Baseline date columns");
    for label in ["Baseline 0 finish", "Baseline 1 finish"] {
        scroll_to_report_control(&mut app, &ctx, label);
        click_label(&mut app, &ctx, label);
    }
    let ReportContent::Table { fields, .. } =
        &app.session.plan().reports[0].pages[0].blocks[0].content
    else {
        panic!("report table")
    };
    assert!(fields.ends_with(&[
        ReportField::BaselineFinishAt(0),
        ReportField::BaselineFinishAt(1)
    ]));

    click_label(&mut app, &ctx, "+ Page");
    click_label(&mut app, &ctx, "Add section");
    click_label(&mut app, &ctx, "Resource demand and capacity");
    assert!(matches!(
        &app.session.plan().reports[0].pages[1].blocks[0].content,
        ReportContent::TimeChart { chart } if chart.data == ReportTimeData::ResourceCapacity
    ));
    click_label(&mut app, &ctx, "Preview");
    assert!(frame(&mut app, &ctx, vec![]).shapes.iter().any(|item| {
        matches!(&item.shape, Shape::Text(shape) if shape.galley.job.text == "Resource demand and capacity")
    }));
}

#[test]
fn report_designer_creates_moves_resizes_and_reopens_a_report() {
    use eframe::egui::{Color32, Pos2, Vec2};
    use jacaplan_core::Command;
    use jacaplan_formats::reports::design::{GRID_CELL, PAGE_WIDTH, block_rect};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    click_label(&mut app, &ctx, "Reports");
    click_label(&mut app, &ctx, "New report…");
    click_label(&mut app, &ctx, "Create report");
    let block = 4;
    let initial = app.session.plan().reports[0].pages[0].blocks[block].bounds;

    let output = frame(&mut app, &ctx, vec![]);
    let paper = output
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Rect(shape)
                if shape.fill == Color32::WHITE
                    && shape.rect.width() > 400.0
                    && shape.rect.height() > 250.0 =>
            {
                Some(shape.rect)
            }
            _ => None,
        })
        .expect("report canvas");
    let scale = paper.width() / PAGE_WIDTH;
    let point = |x, y| paper.min + Vec2::new(x, y) * scale;
    let drag = |app: &mut App, from: Pos2, to: Pos2| {
        let button = |pos, pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(app, &ctx, vec![Event::PointerMoved(from)]);
        frame(app, &ctx, vec![button(from, true)]);
        frame(app, &ctx, vec![Event::PointerMoved(from.lerp(to, 0.5))]);
        frame(app, &ctx, vec![Event::PointerMoved(to)]);
        frame(app, &ctx, vec![button(to, false)]);
        frame(app, &ctx, vec![]);
    };
    let initial_rect = block_rect(initial);
    let start = point(initial_rect.x + 20.0, initial_rect.y + 12.0);
    drag(
        &mut app,
        start,
        start - Vec2::new(GRID_CELL[0], GRID_CELL[1]) * scale,
    );
    let moved = initial.moved(-1, -1);
    assert_eq!(
        app.session.plan().reports[0].pages[0].blocks[block].bounds,
        moved
    );

    let moved_rect = block_rect(moved);
    let corner = point(
        moved_rect.x + moved_rect.width,
        moved_rect.y + moved_rect.height,
    ) - Vec2::new(4.0, 4.0);
    drag(
        &mut app,
        corner,
        corner + Vec2::new(0.0, GRID_CELL[1]) * scale,
    );
    let resized = moved.resized(0, 1);
    assert_eq!(
        app.session.plan().reports[0].pages[0].blocks[block].bounds,
        resized
    );
    assert!(app.command(Command::Undo));
    assert_eq!(
        app.session.plan().reports[0].pages[0].blocks[block].bounds,
        moved
    );
    assert!(app.command(Command::Redo));
    click_label(&mut app, &ctx, "+ Page");
    assert_eq!(app.session.plan().reports[0].pages.len(), 2);
    click_label(&mut app, &ctx, "Add section");
    click_label(&mut app, &ctx, "Text");
    assert!(matches!(
        app.session.plan().reports[0].pages[1].blocks[0].content,
        jacaplan_core::report::ReportContent::Text { .. }
    ));
    click_label(&mut app, &ctx, "Preview");
    assert!(!frame(&mut app, &ctx, vec![]).shapes.iter().any(|item| {
        matches!(&item.shape, Shape::Text(shape) if shape.galley.job.text == "Sections")
    }));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("reports.jplan");
    app.path = Some(path.clone());
    assert!(app.save(false, None));
    let reports = app.session.plan().reports.clone();
    app.open(path);
    assert_eq!(app.session.plan().reports, reports);
    assert_eq!(
        app.session.plan().reports[0].pages[0].blocks[block].bounds,
        resized
    );
}

#[test]
fn report_designer_drags_chart_titles_without_moving_the_section() {
    use eframe::egui::vec2;
    use jacaplan_core::{
        Command, Session,
        report::{ReportTemplate, ReportTitleOrientation},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let plan =
        jacaplan_formats::parse_native(include_bytes!("../../examples/parallel-tracks.jplan"))
            .unwrap();
    app.session = Session::new(plan).unwrap();
    let mut report = ReportTemplate::Chart.create("Weekly review".into());
    let block = &mut report.pages[0].blocks[0];
    let initial = block.bounds;
    block.title = "Schedule progress".into();
    block.appearance.axis_titles.category.text = "Delivery phase".into();
    block.appearance.axis_titles.category.orientation = ReportTitleOrientation::Horizontal;
    assert!(app.command(Command::SaveReport {
        index: None,
        report
    }));
    click_label(&mut app, &ctx, "Reports");
    click_label_at(&mut app, &ctx, "Schedule progress", 1);

    let heading = report_canvas_text(&mut app, &ctx, "Schedule progress");
    let moved_heading = heading + vec2(110.0, 45.0);
    drag_report_item(&mut app, &ctx, heading, moved_heading);
    let actual_heading = report_canvas_text(&mut app, &ctx, "Schedule progress");
    assert!(
        actual_heading.distance(moved_heading) < 2.0,
        "Heading moved from {heading:?} to {actual_heading:?}, expected {moved_heading:?}"
    );

    let category = report_canvas_text(&mut app, &ctx, "Delivery phase");
    let moved_category = category - vec2(55.0, 45.0);
    drag_report_item(&mut app, &ctx, category, moved_category);
    assert!(report_canvas_text(&mut app, &ctx, "Delivery phase").distance(moved_category) < 2.0);
    let block = &app.session.plan().reports[0].pages[0].blocks[0];
    assert_eq!(block.bounds, initial);
    assert!(block.appearance.chart_heading.position.is_some());
    assert!(block.appearance.axis_titles.category.position.is_some());

    assert!(app.command(Command::Undo));
    let block = &app.session.plan().reports[0].pages[0].blocks[0];
    assert!(block.appearance.axis_titles.category.position.is_none());
    assert!(block.appearance.chart_heading.position.is_some());
    assert!(app.command(Command::Undo));
    assert!(
        app.session.plan().reports[0].pages[0].blocks[0]
            .appearance
            .chart_heading
            .position
            .is_none()
    );
}

#[test]
fn report_designer_drags_and_edits_an_individual_data_label() {
    use jacaplan_core::{
        Accrual, Command, FixedCost, Session, TaskId,
        report::{
            ReportContent, ReportDataLabelKey, ReportDataLabelPosition, ReportField,
            ReportPointKey, ReportSeriesKey, ReportTemplate,
        },
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let plan =
        jacaplan_formats::parse_native(include_bytes!("../../examples/parallel-tracks.jplan"))
            .unwrap();
    app.session = Session::new(plan).unwrap();
    assert!(app.command(Command::SetFixedCost {
        task: TaskId(2),
        cost: FixedCost {
            cents: 120_000,
            accrual: Accrual::Start
        },
    }));
    let mut report = ReportTemplate::Chart.create("Weekly cost".into());
    let block = &mut report.pages[0].blocks[0];
    block.title = "Cost by phase".into();
    block.appearance.chart.data_labels = true;
    block.appearance.chart.axes = false;
    block.appearance.chart.data_label_format.position = ReportDataLabelPosition::OutsideEnd;
    let ReportContent::DataChart { fields, .. } = &mut block.content else {
        panic!("Chart template");
    };
    *fields = vec![ReportField::Cost];
    let bounds = block.bounds;
    assert!(app.command(Command::SaveReport {
        index: None,
        report
    }));
    click_label(&mut app, &ctx, "Reports");
    click_label_at(&mut app, &ctx, "Cost by phase", 1);
    let start = report_canvas_text(&mut app, &ctx, "1200");
    let start_relative = start - report_canvas_text(&mut app, &ctx, "Cost by phase");
    // Leave room to replace the number with a longer caption without hitting the plot edge.
    let end = start + egui::vec2(50.0, 35.0);
    drag_report_item(&mut app, &ctx, start, end);
    let moved = report_canvas_text(&mut app, &ctx, "1200");
    assert!(moved.distance(end) < 2.0);
    let label_key = ReportDataLabelKey {
        series: ReportSeriesKey::Field(ReportField::Cost),
        point: ReportPointKey::Task(TaskId(1)),
    };
    let label_center = |app: &App| {
        use jacaplan_formats::reports::design::{PageGeometry, ReportData};

        let plan = app.session.plan();
        let report = &plan.reports[0];
        let block = &report.pages[0].blocks[0];
        let drawing = ReportData::new(plan, app.session.schedule())
            .block_on(block, PageGeometry::new(report.setup));
        let bounds = drawing
            .data_labels()
            .find(|label| label.key == label_key)
            .expect("chart data label")
            .bounds;
        egui::pos2(
            bounds.x + bounds.width * 0.5,
            bounds.y + bounds.height * 0.5,
        )
    };
    let moved_center = label_center(&app);
    let block = &app.session.plan().reports[0].pages[0].blocks[0];
    assert_eq!(block.bounds, bounds);
    let offset = block
        .appearance
        .data_label_override(&label_key)
        .unwrap()
        .offset;
    assert!(offset.is_some());

    let open_editor = |app: &mut App, at| {
        // Begin a new click sequence after the preceding chart or dialog interaction.
        for _ in 0..24 {
            frame(app, &ctx, vec![]);
        }
        frame(app, &ctx, vec![Event::PointerMoved(at)]);
        for _ in 0..2 {
            frame(app, &ctx, vec![report_pointer_button(at, true)]);
            frame(app, &ctx, vec![report_pointer_button(at, false)]);
        }
        frame(app, &ctx, vec![]);
        assert!(
            app.report_designer.has_dialog(),
            "The label editor opens on a double-click"
        );
    };
    open_editor(&mut app, moved);
    frame(
        &mut app,
        &ctx,
        vec![
            key(Key::A, Modifiers::COMMAND),
            Event::Text("Hardware allowance".into()),
        ],
    );
    frame(&mut app, &ctx, vec![key(Key::A, Modifiers::COMMAND)]);
    click_label(&mut app, &ctx, "Bold");
    click_label(&mut app, &ctx, "Apply");
    let edited = &app.session.plan().reports[0].pages[0].blocks[0].appearance;
    let saved = edited.data_label_override(&label_key).unwrap();
    assert_eq!(saved.text.as_deref(), Some("Hardware allowance"));
    assert_eq!(saved.offset, offset);
    assert_eq!(saved.text_spans.len(), 1);
    assert!(saved.text_spans[0].style.bold);
    let caption = report_canvas_text(&mut app, &ctx, "Hardware allowance");
    let caption_relative = caption - report_canvas_text(&mut app, &ctx, "Cost by phase");
    // The glyph bounds can change when the caption is edited; the chart label box should stay centered.
    assert!(label_center(&app).distance(moved_center) < 2.0);

    frame(
        &mut app,
        &ctx,
        vec![
            Event::PointerMoved(caption),
            report_pointer_button(caption, true),
        ],
    );
    frame(&mut app, &ctx, vec![report_pointer_button(caption, false)]);
    let hidden = frame(&mut app, &ctx, vec![key(Key::Delete, Modifiers::NONE)]);
    assert!(!hidden.shapes.iter().any(|item| matches!(&item.shape, Shape::Text(shape) if shape.galley.job.text == "Hardware allowance")));
    assert!(
        app.session.plan().reports[0].pages[0].blocks[0]
            .appearance
            .data_label_override(&label_key)
            .unwrap()
            .hidden
    );
    scroll_to_report_control(&mut app, &ctx, "Chart elements");
    click_label(&mut app, &ctx, "Chart elements");
    scroll_to_report_control(&mut app, &ctx, "Label options");
    click_label(&mut app, &ctx, "Label options");
    scroll_to_report_control(&mut app, &ctx, "Hidden labels");
    click_label(&mut app, &ctx, "Hidden labels");
    scroll_to_report_control(&mut app, &ctx, "Restore label");
    click_label(&mut app, &ctx, "Restore label");
    let restored = &app.session.plan().reports[0].pages[0].blocks[0].appearance;
    assert_eq!(
        restored.data_label_override(&label_key).unwrap().offset,
        offset
    );
    assert!(
        restored.data_label_override(&label_key).unwrap().text_spans[0]
            .style
            .bold
    );

    let restored_position = report_canvas_text(&mut app, &ctx, "Hardware allowance");
    open_editor(&mut app, restored_position);
    click_label(&mut app, &ctx, "Restore chart text");
    click_label(&mut app, &ctx, "Reset position");
    click_label(&mut app, &ctx, "Apply");
    let block = &app.session.plan().reports[0].pages[0].blocks[0];
    assert!(block.appearance.data_label_override(&label_key).is_none());
    let reset = report_canvas_text(&mut app, &ctx, "1200")
        - report_canvas_text(&mut app, &ctx, "Cost by phase");
    assert!((reset - start_relative).length() < 2.0);
    assert!(app.command(Command::Undo));
    let undone = report_canvas_text(&mut app, &ctx, "Hardware allowance")
        - report_canvas_text(&mut app, &ctx, "Cost by phase");
    assert!((undone - caption_relative).length() < 2.0);
}

#[test]
fn report_text_editor_formats_the_selection_and_undo_restores_plain_text() {
    use jacaplan_core::{
        Command,
        report::{ReportAccent, ReportBlock, ReportBounds, ReportContent, ReportTemplate},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let mut report = ReportTemplate::Blank.create("Status review".into());
    report.pages[0].blocks.push(ReportBlock {
        title: "Review notes".into(),
        bounds: ReportBounds::new(0, 0, 18, 7),
        accent: ReportAccent::Teal,
        content: ReportContent::Text {
            body: "Phase À approved".into(),
        },
        appearance: Default::default(),
    });
    assert!(app.command(Command::SaveReport {
        index: None,
        report
    }));
    click_label(&mut app, &ctx, "Reports");
    click_label_at(&mut app, &ctx, "Review notes", 1);
    click_label(&mut app, &ctx, "Edit title and text…");
    click_label_at(&mut app, &ctx, "Phase À approved", 1);
    frame(&mut app, &ctx, vec![key(Key::Home, Modifiers::NONE)]);
    for _ in 0..7 {
        frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::SHIFT)]);
    }
    click_label(&mut app, &ctx, "Bold");
    frame(&mut app, &ctx, vec![key(Key::U, Modifiers::COMMAND)]);
    click_label(&mut app, &ctx, "Apply");
    let block = &app.session.plan().reports[0].pages[0].blocks[0];
    assert!(matches!(&block.content, ReportContent::Text { body } if body == "Phase À approved"));
    let [span] = block.appearance.text_spans.as_slice() else {
        panic!("Expected one formatted span");
    };
    assert_eq!((span.start, span.end), (0, 7));
    assert!(span.style.bold && span.style.underline);
    assert!(app.command(Command::Undo));
    assert!(
        app.session.plan().reports[0].pages[0].blocks[0]
            .appearance
            .text_spans
            .is_empty()
    );
}

#[test]
fn report_inspector_edits_table_formatting() {
    use jacaplan_core::{
        Command,
        report::{ReportTableHeader, ReportTemplate},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    assert!(app.command(Command::SaveReport {
        index: None,
        report: ReportTemplate::Table.create("Task review".into()),
    }));
    click_label(&mut app, &ctx, "Reports");
    click_label_at(&mut app, &ctx, "Tasks", 1);
    click_label(&mut app, &ctx, "Table formatting");
    click_label(&mut app, &ctx, "Shaded");
    click_label(&mut app, &ctx, "Accent color");
    click_label(&mut app, &ctx, "Banded rows");
    let format = &app.session.plan().reports[0].pages[0].blocks[0]
        .appearance
        .table;
    assert_eq!(format.header, ReportTableHeader::Accent);
    assert!(format.banded_rows);
    assert!(app.command(Command::Undo));
    let format = &app.session.plan().reports[0].pages[0].blocks[0]
        .appearance
        .table;
    assert_eq!(format.header, ReportTableHeader::Accent);
    assert!(!format.banded_rows);
}

#[test]
fn report_canvas_formats_a_table_cell_and_column_in_one_undo_step() {
    use jacaplan_core::{
        Command, Session, TaskId,
        report::{ReportField, ReportTableCellTarget, ReportTableRowKey, ReportTemplate},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let plan =
        jacaplan_formats::parse_native(include_bytes!("../../examples/parallel-tracks.jplan"))
            .unwrap();
    app.session = Session::new(plan).unwrap();
    assert!(app.command(Command::SaveReport {
        index: None,
        report: ReportTemplate::Table.create("Task review".into()),
    }));
    click_label(&mut app, &ctx, "Reports");
    click_label_at(&mut app, &ctx, "Tasks", 1);
    let position = report_canvas_text(&mut app, &ctx, "Task A · Bench setup");
    for _ in 0..24 {
        frame(&mut app, &ctx, vec![]);
    }
    frame(&mut app, &ctx, vec![Event::PointerMoved(position)]);
    for _ in 0..2 {
        frame(&mut app, &ctx, vec![report_pointer_button(position, true)]);
        frame(&mut app, &ctx, vec![report_pointer_button(position, false)]);
    }
    frame(&mut app, &ctx, vec![]);
    click_label(&mut app, &ctx, "Cell fill");
    click_label(&mut app, &ctx, "Column");
    click_label(&mut app, &ctx, "Custom text size");
    click_label(&mut app, &ctx, "Apply");
    let format = &app.session.plan().reports[0].pages[0].blocks[0]
        .appearance
        .table;
    assert!(
        format
            .cell_style(&ReportTableCellTarget::Cell {
                row: ReportTableRowKey::Task(TaskId(2)),
                field: ReportField::Name,
            })
            .fill
            .is_some()
    );
    assert_eq!(
        format
            .cell_style(&ReportTableCellTarget::Column(ReportField::Name))
            .text_size,
        Some(10)
    );
    assert!(app.command(Command::Undo));
    assert!(
        app.session.plan().reports[0].pages[0].blocks[0]
            .appearance
            .table
            .cell_styles
            .is_empty()
    );
}

#[test]
fn report_canvas_formats_only_the_selected_column() {
    use jacaplan_core::{
        Accrual, Command, FixedCost, Session, TaskId,
        report::{
            ReportChart, ReportChartPointKey, ReportContent, ReportField, ReportPointFill,
            ReportPointKey, ReportSeriesFormat, ReportSeriesKey, ReportTemplate,
        },
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let plan =
        jacaplan_formats::parse_native(include_bytes!("../../examples/parallel-tracks.jplan"))
            .unwrap();
    app.session = Session::new(plan).unwrap();
    assert!(app.command(Command::SetFixedCost {
        task: TaskId(2),
        cost: FixedCost {
            cents: 120_000,
            accrual: Accrual::Start
        },
    }));
    let mut report = ReportTemplate::Chart.create("Cost review".into());
    let block = &mut report.pages[0].blocks[0];
    block.title = "Phase costs".into();
    let ReportContent::DataChart { style, fields, .. } = &mut block.content else {
        panic!("Chart template");
    };
    *style = ReportChart::Column;
    *fields = vec![ReportField::Cost];
    let series = ReportSeriesKey::Field(ReportField::Cost);
    let [r, g, b] = [151, 49, 128];
    block.appearance.set_series_format(
        series,
        ReportSeriesFormat {
            color: Some([r, g, b]),
            ..Default::default()
        },
    );
    assert!(app.command(Command::SaveReport {
        index: None,
        report
    }));
    click_label(&mut app, &ctx, "Reports");
    click_label_at(&mut app, &ctx, "Phase costs", 1);
    let position = frame(&mut app, &ctx, vec![])
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Rect(shape)
                if shape.fill == egui::Color32::from_rgb(r, g, b) && shape.rect.height() > 20.0 =>
            {
                Some(shape.rect.center())
            }
            _ => None,
        })
        .expect("A cost column is visible");
    for _ in 0..24 {
        frame(&mut app, &ctx, vec![]);
    }
    frame(&mut app, &ctx, vec![Event::PointerMoved(position)]);
    for _ in 0..2 {
        frame(&mut app, &ctx, vec![report_pointer_button(position, true)]);
        frame(&mut app, &ctx, vec![report_pointer_button(position, false)]);
    }
    frame(&mut app, &ctx, vec![]);
    click_label(&mut app, &ctx, "Custom outline");
    click_label(&mut app, &ctx, "Inherited color");
    click_label(&mut app, &ctx, "No fill");
    click_label(&mut app, &ctx, "Apply");

    let appearance = &app.session.plan().reports[0].pages[0].blocks[0].appearance;
    let key = ReportChartPointKey {
        series,
        point: ReportPointKey::Task(TaskId(1)),
    };
    assert_eq!(appearance.point_styles.len(), 1);
    assert_eq!(appearance.point_format(&key).fill, ReportPointFill::None);
    assert!(appearance.point_format(&key).outline.is_some());
    assert!(app.command(Command::Undo));
    assert!(
        app.session.plan().reports[0].pages[0].blocks[0]
            .appearance
            .point_styles
            .is_empty()
    );
}

#[test]
fn report_chart_fill_editor_applies_both_surfaces_in_one_undo_step() {
    use jacaplan_core::{
        Command,
        report::{ReportChartFill, ReportTemplate},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let report = ReportTemplate::Chart.create("Scheduled work".into());
    let title = report.pages[0].blocks[0].title.clone();
    assert!(app.command(Command::SaveReport {
        index: None,
        report
    }));
    click_label(&mut app, &ctx, "Reports");
    click_label_at(&mut app, &ctx, &title, 1);
    click_label(&mut app, &ctx, "Chart styles");
    click_label(&mut app, &ctx, "Fills…");
    click_label(&mut app, &ctx, "Automatic");
    click_label(&mut app, &ctx, "Gradient");
    click_label(&mut app, &ctx, "Add stop");
    click_label(&mut app, &ctx, "Plot area");
    click_label(&mut app, &ctx, "Automatic");
    click_label(&mut app, &ctx, "Solid color");
    click_label(&mut app, &ctx, "Apply");

    let block = &app.session.plan().reports[0].pages[0].blocks[0];
    let ReportChartFill::Gradient(gradient) = &block.appearance.chart_fills.area else {
        panic!("The chart's area has a gradient");
    };
    assert_eq!(gradient.stops.len(), 3);
    assert!(gradient.valid());
    let colors: Vec<_> = gradient
        .stops
        .iter()
        .map(|stop| {
            let [r, g, b] = stop.color;
            egui::Color32::from_rgb(r, g, b)
        })
        .collect();
    assert!(matches!(
        block.appearance.chart_fills.plot,
        ReportChartFill::Solid(_)
    ));
    assert!(frame(&mut app, &ctx, vec![]).shapes.iter().any(|item| {
        matches!(&item.shape, Shape::Mesh(mesh) if colors.iter().all(|color| {
            mesh.vertices.iter().any(|vertex| vertex.color == *color)
        }))
    }));
    assert!(app.command(Command::Undo));
    let block = &app.session.plan().reports[0].pages[0].blocks[0];
    assert!(block.appearance.chart_fills.area.is_inherited());
    assert!(block.appearance.chart_fills.plot.is_inherited());
}

#[test]
fn report_chart_filters_apply_together_and_support_cancel_and_undo() {
    use jacaplan_core::{Command, report::ReportTemplate};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let report = ReportTemplate::Chart.create("Chart filtering".into());
    let title = report.pages[0].blocks[0].title.clone();
    assert!(app.command(Command::SaveReport {
        index: None,
        report: report.clone()
    }));
    click_label(&mut app, &ctx, "Reports");
    click_label_at(&mut app, &ctx, &title, 1);
    scroll_to_report_control(&mut app, &ctx, "Chart filters…");
    click_label(&mut app, &ctx, "Chart filters…");
    click_label(&mut app, &ctx, "Hide all");
    click_label(&mut app, &ctx, "Cancel");
    assert_eq!(app.session.plan().reports[0], report);

    scroll_to_report_control(&mut app, &ctx, "Chart filters…");
    click_label(&mut app, &ctx, "Chart filters…");
    click_label(&mut app, &ctx, "Hide all");
    click_label(&mut app, &ctx, "Categories");
    click_label(&mut app, &ctx, "Hide all");
    click_label(&mut app, &ctx, "Apply");
    let block = &app.session.plan().reports[0].pages[0].blocks[0];
    assert_eq!(block.appearance.chart_filter.hidden_series.len(), 3);
    assert!(!block.appearance.chart_filter.hidden_categories.is_empty());
    assert_eq!(block.content, report.pages[0].blocks[0].content);
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan().reports[0], report);
}

#[test]
fn report_chart_series_fill_and_outline_apply_together() {
    use jacaplan_core::{
        Command,
        report::{ReportChartFill, ReportContent, ReportField, ReportSeriesKey, ReportTemplate},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let mut report = ReportTemplate::Chart.create("Scheduled work".into());
    let block = &mut report.pages[0].blocks[0];
    block.title = "Task length".into();
    let ReportContent::DataChart { fields, .. } = &mut block.content else {
        panic!("chart")
    };
    *fields = vec![ReportField::Duration];
    assert!(app.command(Command::SaveReport {
        index: None,
        report
    }));
    click_label(&mut app, &ctx, "Reports");
    click_label_at(&mut app, &ctx, "Task length", 1);
    click_label(&mut app, &ctx, "Chart styles");
    scroll_to_report_control(&mut app, &ctx, "Duration");
    click_label_at(&mut app, &ctx, "Duration", 1);
    scroll_to_report_control(&mut app, &ctx, "Series fill…");
    click_label(&mut app, &ctx, "Series fill…");
    click_label(&mut app, &ctx, "Inherited color");
    click_label(&mut app, &ctx, "Gradient");
    click_label(&mut app, &ctx, "Custom outline");
    click_label(&mut app, &ctx, "Apply");

    let key = ReportSeriesKey::Field(ReportField::Duration);
    let appearance = &app.session.plan().reports[0].pages[0].blocks[0].appearance;
    let paint = appearance
        .series_paint(key)
        .expect("Series formatting saved");
    assert!(matches!(paint.fill, ReportChartFill::Gradient(_)));
    assert!(paint.outline.is_some());
    assert!(appearance.point_styles.is_empty());
    assert!(app.command(Command::Undo));
    assert!(
        app.session.plan().reports[0].pages[0].blocks[0]
            .appearance
            .series_paint(key)
            .is_none()
    );
}

#[test]
fn report_chart_gallery_previews_and_applies_styles_and_layouts() {
    use jacaplan_core::{
        Command,
        report::{ReportChartMarkEffect, ReportFrame, ReportTemplate},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let report = ReportTemplate::Chart.create("Schedule review".into());
    let original = report.pages[0].blocks[0].clone();
    assert!(app.command(Command::SaveReport {
        index: None,
        report
    }));
    click_label(&mut app, &ctx, "Reports");
    click_label_at(&mut app, &ctx, &original.title, 1);
    click_label(&mut app, &ctx, "Chart styles");
    click_label(&mut app, &ctx, "Chart gallery…");
    click_label(&mut app, &ctx, "Soft Shadow");
    assert_eq!(app.session.plan().reports[0].pages[0].blocks[0], original);
    click_label(&mut app, &ctx, "Apply");
    let styled = app.session.plan().reports[0].pages[0].blocks[0].clone();
    assert_eq!(
        styled.appearance.chart.mark_effect,
        ReportChartMarkEffect::Shadow
    );
    assert_eq!(styled.appearance.frame, ReportFrame::Outline);
    assert_ne!(styled.appearance.fill, original.appearance.fill);
    assert_eq!(styled.content, original.content);

    click_label(&mut app, &ctx, "Chart gallery…");
    click_label(&mut app, &ctx, "Quick layouts");
    click_label(&mut app, &ctx, "Plot Only");
    click_label(&mut app, &ctx, "Apply");
    let plotted = &app.session.plan().reports[0].pages[0].blocks[0];
    assert_eq!(
        plotted.appearance.chart.mark_effect,
        ReportChartMarkEffect::Shadow
    );
    assert!(!plotted.appearance.chart.axes);
    assert!(!plotted.appearance.chart.legend);
    assert!(!plotted.appearance.chart_heading.visible);

    click_label(&mut app, &ctx, "Chart gallery…");
    click_label(&mut app, &ctx, "Clean");
    click_label(&mut app, &ctx, "Cancel");
    assert_eq!(
        app.session.plan().reports[0].pages[0].blocks[0]
            .appearance
            .chart
            .mark_effect,
        ReportChartMarkEffect::Shadow
    );
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan().reports[0].pages[0].blocks[0], styled);
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan().reports[0].pages[0].blocks[0], original);
}

#[test]
fn report_designer_formats_a_chart_series_and_undoes_the_change() {
    use jacaplan_core::{
        Command,
        report::{
            ReportChart, ReportChartPalette, ReportContent, ReportField, ReportLinePattern,
            ReportSeriesKey, ReportTemplate,
        },
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let mut report = ReportTemplate::Chart.create("Scheduled work".into());
    let block = &mut report.pages[0].blocks[0];
    block.title = "Work trend".into();
    let ReportContent::DataChart { style, fields, .. } = &mut block.content else {
        panic!("Chart template");
    };
    *style = ReportChart::Line;
    *fields = vec![ReportField::RemainingWork];
    assert!(app.command(Command::SaveReport {
        index: None,
        report
    }));
    click_label(&mut app, &ctx, "Reports");
    click_label_at(&mut app, &ctx, "Work trend", 1);
    click_label(&mut app, &ctx, "Chart styles");
    click_label(&mut app, &ctx, "Report accent");
    click_label(&mut app, &ctx, "Monochrome");
    scroll_to_report_control(&mut app, &ctx, "Remaining work");
    click_label_at(&mut app, &ctx, "Remaining work", 1);
    scroll_to_report_control(&mut app, &ctx, "Solid");
    click_label(&mut app, &ctx, "Solid");
    click_label(&mut app, &ctx, "Dashed");
    let series = ReportSeriesKey::Field(ReportField::RemainingWork);
    let appearance = &app.session.plan().reports[0].pages[0].blocks[0].appearance;
    assert_eq!(appearance.chart.palette, ReportChartPalette::Monochrome);
    assert_eq!(
        appearance.series_format(series).line_pattern,
        ReportLinePattern::Dashed
    );
    assert!(app.command(Command::Undo));
    let appearance = &app.session.plan().reports[0].pages[0].blocks[0].appearance;
    assert_eq!(appearance.chart.palette, ReportChartPalette::Monochrome);
    assert!(appearance.series_styles.is_empty());
}

#[test]
fn report_designer_assigns_a_combination_series_to_the_right_axis() {
    use jacaplan_core::{
        Command,
        report::{
            ReportChart, ReportComboAxis, ReportContent, ReportField, ReportSeriesKey,
            ReportTemplate,
        },
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let mut report = ReportTemplate::Chart.create("Review measures".into());
    let ReportContent::DataChart { style, fields, .. } = &mut report.pages[0].blocks[0].content
    else {
        panic!("Chart template");
    };
    *style = ReportChart::Combination;
    *fields = vec![ReportField::Work, ReportField::ActualWork];
    let title = report.pages[0].blocks[0].title.clone();
    assert!(app.command(Command::SaveReport {
        index: None,
        report
    }));
    click_label(&mut app, &ctx, "Reports");
    click_label_at(&mut app, &ctx, &title, 1);
    click_label(&mut app, &ctx, "Combination series");
    click_label(&mut app, &ctx, "Automatic");
    click_label(&mut app, &ctx, "Right axis");
    let [series] = app.session.plan().reports[0].pages[0].blocks[0]
        .appearance
        .combo_series
        .as_slice()
    else {
        panic!("Expected one series override");
    };
    assert_eq!(series.series, ReportSeriesKey::Field(ReportField::Work));
    assert_eq!(series.axis, ReportComboAxis::Secondary);
    assert!(app.command(Command::Undo));
    assert!(
        app.session.plan().reports[0].pages[0].blocks[0]
            .appearance
            .combo_series
            .is_empty()
    );
}

#[test]
fn report_designer_edits_data_label_content_and_position() {
    use jacaplan_core::{
        Command,
        report::{
            ReportAccent, ReportBlock, ReportBounds, ReportChart, ReportContent,
            ReportDataLabelPosition, ReportSeries, ReportTemplate,
        },
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let mut report = ReportTemplate::Blank.create("Task status briefing".into());
    report.pages[0].blocks.push(ReportBlock {
        title: "Completion mix".into(),
        bounds: ReportBounds::new(0, 0, 20, 12),
        accent: ReportAccent::Teal,
        content: ReportContent::Chart {
            series: ReportSeries::TaskStatus,
            style: ReportChart::Bar,
        },
        appearance: Default::default(),
    });
    assert!(app.command(Command::SaveReport {
        index: None,
        report
    }));
    click_label(&mut app, &ctx, "Reports");
    click_label_at(&mut app, &ctx, "Completion mix", 1);
    scroll_to_report_control(&mut app, &ctx, "Chart elements");
    click_label(&mut app, &ctx, "Chart elements");
    scroll_to_report_control(&mut app, &ctx, "Data labels");
    click_label(&mut app, &ctx, "Data labels");
    scroll_to_report_control(&mut app, &ctx, "Label options");
    click_label(&mut app, &ctx, "Label options");
    scroll_to_report_control(&mut app, &ctx, "Automatic");
    click_label(&mut app, &ctx, "Automatic");
    click_label(&mut app, &ctx, "Outside end");
    scroll_to_report_control(&mut app, &ctx, "Category name");
    click_label(&mut app, &ctx, "Category name");

    let chart = app.session.plan().reports[0].pages[0].blocks[0]
        .appearance
        .chart;
    assert!(chart.data_labels);
    assert_eq!(
        chart.data_label_format.position,
        ReportDataLabelPosition::OutsideEnd
    );
    assert!(
        chart
            .data_label_format
            .content_for(ReportChart::Bar)
            .category
    );
    assert!(app.command(Command::Undo));
    let chart = app.session.plan().reports[0].pages[0].blocks[0]
        .appearance
        .chart;
    assert_eq!(
        chart.data_label_format.position,
        ReportDataLabelPosition::OutsideEnd
    );
    assert!(
        !chart
            .data_label_format
            .content_for(ReportChart::Bar)
            .category
    );
}

#[test]
fn report_designer_edits_axis_titles_and_ticks() {
    use jacaplan_core::{
        Command,
        report::{
            ReportAccent, ReportAxisCrossing, ReportBlock, ReportBounds, ReportContent,
            ReportSeries, ReportTemplate, ReportTickMark, ReportTitleOrientation,
        },
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let mut report = ReportTemplate::Blank.create("Review axes".into());
    let title = ReportSeries::TaskStatus.label();
    report.pages[0].blocks.push(ReportBlock {
        title: title.into(),
        bounds: ReportBounds::new(0, 0, 20, 8),
        accent: ReportAccent::Teal,
        content: ReportContent::chart(ReportSeries::TaskStatus),
        appearance: Default::default(),
    });
    assert!(app.command(Command::SaveReport {
        index: None,
        report
    }));
    click_label(&mut app, &ctx, "Reports");
    click_label_at(&mut app, &ctx, title, 1);
    scroll_to_report_control(&mut app, &ctx, "Chart elements");
    click_label(&mut app, &ctx, "Chart elements");
    scroll_to_report_control(&mut app, &ctx, "Axis titles");
    click_label(&mut app, &ctx, "Axis titles");
    scroll_to_report_control(&mut app, &ctx, "Title");
    click_label(&mut app, &ctx, "Title");
    frame(&mut app, &ctx, vec![Event::Text("Delivery phase".into())]);
    scroll_to_report_control(&mut app, &ctx, "Follow axis");
    click_label(&mut app, &ctx, "Follow axis");
    click_label(&mut app, &ctx, "Vertical down");
    scroll_to_report_control(&mut app, &ctx, "Value axis…");
    click_label(&mut app, &ctx, "Value axis…");
    click_label(&mut app, &ctx, "Logarithmic scale");
    click_label(&mut app, &ctx, "None");
    click_label(&mut app, &ctx, "Cross");
    click_label(&mut app, &ctx, "Axis crossing");
    click_label(&mut app, &ctx, "Automatic crossing");
    click_label(&mut app, &ctx, "At maximum");
    click_label(&mut app, &ctx, "Apply");
    let appearance = &app.session.plan().reports[0].pages[0].blocks[0].appearance;
    assert_eq!(appearance.axis_titles.category.text, "Delivery phase");
    assert_eq!(
        appearance.axis_titles.category.orientation,
        ReportTitleOrientation::Down
    );
    assert_eq!(appearance.chart.value_axis.log_base.unwrap().get(), 10.0);
    assert_eq!(
        appearance.chart.value_axis.category_crossing,
        ReportAxisCrossing::Maximum
    );
    assert_eq!(
        appearance.chart.value_axis.minor_ticks,
        ReportTickMark::Cross
    );
    assert!(app.command(Command::Undo));
    let appearance = &app.session.plan().reports[0].pages[0].blocks[0].appearance;
    assert_eq!(appearance.axis_titles.category.text, "Delivery phase");
    assert_eq!(appearance.chart.value_axis.log_base, None);
    assert_eq!(
        appearance.chart.value_axis.category_crossing,
        ReportAxisCrossing::Automatic
    );
    assert_eq!(
        appearance.chart.value_axis.minor_ticks,
        ReportTickMark::None
    );
}

#[test]
fn cash_flow_template_chart_style_and_scope_are_editable() {
    use jacaplan_core::report::{ReportChart, ReportContent, ReportTimeScope};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    click_label(&mut app, &ctx, "Reports");
    click_label(&mut app, &ctx, "New report…");
    // The gallery and the name input repeat the default template label.
    click_label_at(&mut app, &ctx, "Project overview", 1);
    // The gallery can also show Cash flow behind the template popup.
    let choices = frame(&mut app, &ctx, vec![])
        .shapes
        .iter()
        .filter(
            |item| matches!(&item.shape, Shape::Text(text) if text.galley.job.text == "Cash flow"),
        )
        .count();
    assert!(choices > 0);
    click_label_at(&mut app, &ctx, "Cash flow", choices - 1);
    click_label(&mut app, &ctx, "Create report");
    assert!(matches!(
        app.session.plan().reports[0].pages[0].blocks[0].content,
        ReportContent::TimeChart { .. }
    ));
    click_report_canvas_text(&mut app, &ctx, "Scheduled cost by phase");
    click_label(&mut app, &ctx, "Columns");
    click_label(&mut app, &ctx, "100% stacked area");
    scroll_to_report_control(&mut app, &ctx, "Top-level tasks");
    click_label(&mut app, &ctx, "Top-level tasks");
    click_label(&mut app, &ctx, "Whole project");

    assert!(matches!(
        &app.session.plan().reports[0].pages[0].blocks[0].content,
        ReportContent::TimeChart { chart }
            if chart.style == ReportChart::PercentStackedArea && chart.scope == ReportTimeScope::Project
    ));
    assert!(app.command(jacaplan_core::Command::Undo));
    assert!(matches!(
        &app.session.plan().reports[0].pages[0].blocks[0].content,
        ReportContent::TimeChart { chart } if chart.scope == ReportTimeScope::TopLevelTasks
    ));
    scroll_report_inspector(&mut app, &ctx, 260.0);
    click_report_canvas_text(&mut app, &ctx, "Scheduled cost by phase");
    scroll_to_report_control(&mut app, &ctx, "Chart elements");
    click_label(&mut app, &ctx, "Chart elements");
    scroll_to_report_control(&mut app, &ctx, "Data table");
    click_label(&mut app, &ctx, "Data table");
    assert!(
        app.session.plan().reports[0].pages[0].blocks[0]
            .appearance
            .chart
            .data_table
    );
    scroll_to_report_control(&mut app, &ctx, "Table legend keys");
    click_label(&mut app, &ctx, "Table legend keys");
    assert!(
        !app.session.plan().reports[0].pages[0].blocks[0]
            .appearance
            .chart
            .table_format
            .legend_keys
    );
    scroll_to_report_control(&mut app, &ctx, "Value axis…");
    click_label(&mut app, &ctx, "Value axis…");
    click_label_at(&mut app, &ctx, "Automatic", 0);
    frame(&mut app, &ctx, vec![Event::Text("10".into())]);
    click_label_at(&mut app, &ctx, "Automatic", 0);
    frame(&mut app, &ctx, vec![Event::Text("90".into())]);
    click_label(&mut app, &ctx, "Reverse value order");
    click_label(&mut app, &ctx, "Apply");
    let format = app.session.plan().reports[0].pages[0].blocks[0]
        .appearance
        .chart;
    assert!(format.value_axis.is_default());
    let axis = format.axis(ReportChart::PercentStackedArea);
    assert_eq!(axis.minimum.unwrap().get(), 10.0);
    assert_eq!(axis.maximum.unwrap().get(), 90.0);
    assert!(axis.reverse);
    assert!(app.command(jacaplan_core::Command::Undo));
    assert!(
        app.session.plan().reports[0].pages[0].blocks[0]
            .appearance
            .chart
            .axis(ReportChart::PercentStackedArea)
            .is_default()
    );
    assert!(app.command(jacaplan_core::Command::Undo));
    assert!(
        app.session.plan().reports[0].pages[0].blocks[0]
            .appearance
            .chart
            .table_format
            .legend_keys
    );
}

#[test]
fn cash_flow_date_axis_bounds_are_independent_from_the_report_dates() {
    use jacaplan_core::{
        Command,
        report::{ReportAxisCrossing, ReportCategoryAxisType, ReportContent, ReportTemplate},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let mut report = ReportTemplate::CashFlow.create("Bounded cash flow".into());
    report.pages[0].blocks[0]
        .appearance
        .chart
        .category_axis
        .axis_type = ReportCategoryAxisType::Date;
    assert!(app.command(Command::SaveReport {
        index: None,
        report
    }));
    click_label(&mut app, &ctx, "Reports");
    click_label_at(&mut app, &ctx, "Scheduled cost by phase", 1);
    frame(
        &mut app,
        &ctx,
        vec![Event::PointerMoved(egui::pos2(1160.0, 600.0))],
    );
    for _ in 0..4 {
        let output = frame(
            &mut app,
            &ctx,
            vec![Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -180.0),
                modifiers: Modifiers::NONE,
            }],
        );
        if output.shapes.iter().any(|item| {
            matches!(&item.shape, Shape::Text(shape)
            if shape.galley.job.text == "Date axis bounds…"
                && item.clip_rect.contains(shape.pos + shape.galley.size() * 0.5))
        }) {
            break;
        }
        for _ in 0..8 {
            frame(&mut app, &ctx, vec![]);
        }
    }
    click_label(&mut app, &ctx, "Date axis bounds…");
    click_label_at(&mut app, &ctx, "Automatic · YYYY-MM-DD", 0);
    frame(&mut app, &ctx, vec![Event::Text("2026-01-05".into())]);
    click_label_at(&mut app, &ctx, "Automatic · YYYY-MM-DD", 0);
    frame(&mut app, &ctx, vec![Event::Text("2026-01-20".into())]);
    click_label(&mut app, &ctx, "Automatic crossing");
    click_label(&mut app, &ctx, "At specified position");
    click_label(&mut app, &ctx, "YYYY-MM-DD");
    frame(&mut app, &ctx, vec![Event::Text("2026-01-07".into())]);
    click_label(&mut app, &ctx, "Apply");
    let block = &app.session.plan().reports[0].pages[0].blocks[0];
    let axis = block.appearance.chart.category_axis;
    assert_eq!(axis.axis_type, ReportCategoryAxisType::Date);
    assert_eq!(axis.date_axis.minimum, Some("2026-01-05".parse().unwrap()));
    assert_eq!(axis.date_axis.maximum, Some("2026-01-20".parse().unwrap()));
    assert_eq!(
        axis.date_axis.value_crossing,
        Some(ReportAxisCrossing::At("2026-01-07".parse().unwrap()))
    );
    assert!(
        matches!(&block.content, ReportContent::TimeChart { chart } if chart.from.is_none() && chart.through.is_none())
    );
}

#[test]
fn project_budget_dialog_saves_a_dated_budget_assignment() {
    use chrono::NaiveDate;
    use jacaplan_core::{Command, Resource, ResourceId, ResourceKind};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let mut staffing = Resource::new(ResourceId(0), "Staffing budget", ResourceKind::Work);
    staffing.budget = true;
    assert!(app.command(Command::SaveResource(staffing)));
    click_label(&mut app, &ctx, "Resources");
    click_label(&mut app, &ctx, "Planning");
    click_label(&mut app, &ctx, "Edit project budget…");
    click_label(&mut app, &ctx, "2026-01-12 8h");
    frame(&mut app, &ctx, vec![Event::Text("2026-01-09 12h".into())]);
    click_label(&mut app, &ctx, "Save budget");

    let assignment = &app.session.plan().report_budget.assignments[&ResourceId(1)];
    assert_eq!(assignment.total, 720);
    assert_eq!(
        assignment.dated[&NaiveDate::from_ymd_opt(2026, 1, 9).unwrap()],
        720
    );
}

#[test]
fn report_template_cards_pack_evenly_and_wrap_to_the_available_width() {
    for (width, first_row_count, theme, palette) in [
        (1260.0, 5, egui::Theme::Light, &Palette::LIGHT),
        (740.0, 3, egui::Theme::Dark, &Palette::DARK),
        (640.0, 2, egui::Theme::Light, &Palette::LIGHT),
    ] {
        let ctx = Context::default();
        configure(&ctx);
        ctx.set_theme(theme);
        let mut app = App::new();
        app.view = ScheduleView::Reports;
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 760.0),
                )),
                ..Default::default()
            },
            |ctx| app.draw(ctx, None),
        );
        let cards: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|item| match &item.shape {
                Shape::Rect(shape)
                    if shape.fill == palette.panel
                        && shape.stroke.color == palette.line
                        && (197.0..=203.0).contains(&shape.rect.width()) =>
                {
                    Some(shape.rect)
                }
                _ => None,
            })
            .collect();
        let first = cards.first().expect("template cards are painted");
        let row: Vec<_> = cards
            .iter()
            .take_while(|card| card.top() == first.top())
            .collect();
        assert_eq!(row.len(), first_row_count);
        for pair in row.windows(2) {
            assert!((0.0..=9.0).contains(&(pair[1].left() - pair[0].right())));
        }
        assert!(row.last().unwrap().right() < width);
        let buttons: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|item| match &item.shape {
                Shape::Rect(shape)
                    if shape.fill == palette.selected && shape.stroke.color == palette.accent =>
                {
                    Some(shape.rect)
                }
                _ => None,
            })
            .collect();
        assert_ne!(palette.selected, palette.panel);
        let mut row_start = 0;
        while row_start < cards.len() {
            let first = cards[row_start];
            let row_len = cards[row_start..]
                .iter()
                .take_while(|card| card.top() == first.top())
                .count();
            for card in &cards[row_start..row_start + row_len] {
                assert!((card.bottom() - first.bottom()).abs() < 0.5);
            }
            row_start += row_len;
        }
        let first_row_buttons: Vec<_> = row
            .iter()
            .map(|card| {
                buttons
                    .iter()
                    .find(|button| card.contains_rect(**button))
                    .expect("each template has a tinted use button")
            })
            .collect();
        for pair in first_row_buttons.windows(2) {
            assert!((pair[0].top() - pair[1].top()).abs() < 0.5);
        }
        let template = jacaplan_core::report::ReportTemplate::Overview;
        let find_label = |label: &str| {
            output
                .shapes
                .iter()
                .find_map(|item| match &item.shape {
                    Shape::Text(text) if text.galley.job.text == label => Some(text),
                    _ => None,
                })
                .expect("template label is painted")
        };
        let title = find_label(template.label());
        let description = find_label(template.description());
        assert_eq!(description.galley.job.halign, egui::Align::Min);
        assert!(!description.galley.job.justify);
        assert!((title.pos.x - description.pos.x).abs() < 0.01);
    }
}

#[test]
fn read_only_earned_value_updates_while_the_report_is_open() {
    use crate::{EditorSnapshot, ProjectAccess};
    use jacaplan_core::{Command, Session, TaskId, WorkDuration};
    use std::{
        thread,
        time::{Duration, Instant},
    };

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let mut access = ProjectAccess::OWNER;
    access.settings.edit = false;
    let snapshot = EditorSnapshot {
        access,
        revision: 1,
        plan: app.saved.clone(),
    };
    let mut remote = Session::new(snapshot.plan.clone()).unwrap();
    let added = remote
        .execute(Command::Add {
            after: Some(TaskId(2)),
            name: "Peer earned value task".into(),
            duration: WorkDuration::DAY,
            predecessors: vec![],
        })
        .unwrap()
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
    app.open_earned_value();
    frame(&mut app, &ctx, vec![]);
    assert!(app.earned_value.is_some());

    app.workspace.as_mut().unwrap().resume_test_heartbeat();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.session.plan().index(added).is_none() {
        assert!(
            Instant::now() < deadline,
            "The new task never reached the open Earned Value report"
        );
        frame(&mut app, &ctx, vec![]);
        thread::sleep(Duration::from_millis(10));
    }
    server.join().unwrap();
    app.workspace.as_mut().unwrap().defer_test_heartbeat();
    let output = frame(&mut app, &ctx, vec![]);
    assert!(app.earned_value.is_some());
    assert!(output.shapes.iter().any(|item| matches!(&item.shape,
        Shape::Text(shape) if shape.galley.job.text == "Peer earned value task"
    )));
}

fn double_click_report_item(app: &mut App, ctx: &Context, at: egui::Pos2) {
    for _ in 0..24 {
        frame(app, ctx, vec![]);
    }
    for _ in 0..2 {
        click_at(app, ctx, at, egui::PointerButton::Primary, 2);
    }
    assert!(app.report_designer.has_dialog());
}

// The inspector and the properties window deliberately share control labels.
fn click_report_popup(app: &mut App, ctx: &Context, label: &str) {
    let output = frame(app, ctx, vec![]);
    let at = output
        .shapes
        .iter()
        .rev()
        .find_map(|item| match &item.shape {
            Shape::Text(text) if text.galley.job.text == label => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("Missing popup control {label}"));
    click_at(app, ctx, at, egui::PointerButton::Primary, 8);
}

#[test]
fn report_context_menu_places_sections_and_targets_the_clicked_block() {
    use jacaplan_core::{
        Command,
        report::{ReportContent, ReportTemplate},
    };
    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    assert!(app.command(Command::SaveReport {
        index: None,
        report: ReportTemplate::Blank.create("Context menu".into()),
    }));
    click_label(&mut app, &ctx, "Reports");
    let center = report_canvas_text(&mut app, &ctx, "Right-click to add a section");
    right_click_at(&mut app, &ctx, center);
    click_report_popup(&mut app, &ctx, "Text");
    let first = app.session.plan().reports[0].pages[0].blocks[0].clone();
    assert!(matches!(first.content, ReportContent::Text { .. }));
    assert!((11..=12).contains(&first.bounds.x));
    assert!((6..=9).contains(&first.bounds.y));

    let notes = report_canvas_text(&mut app, &ctx, "Notes");
    right_click_at(&mut app, &ctx, notes);
    click_report_popup(&mut app, &ctx, "Duplicate section");
    let blocks = &app.session.plan().reports[0].pages[0].blocks;
    assert_eq!(blocks.len(), 2);
    assert!(!blocks[1].bounds.overlaps(first.bounds));
    let copy = blocks[1].clone();
    right_click_at(&mut app, &ctx, notes);
    click_report_popup(&mut app, &ctx, "Bring to front");
    assert_eq!(
        app.session.plan().reports[0].pages[0].blocks,
        [copy.clone(), first]
    );
    right_click_at(&mut app, &ctx, notes);
    click_report_popup(&mut app, &ctx, "Remove section");
    assert_eq!(app.session.plan().reports[0].pages[0].blocks, [copy]);
    assert!(app.command(Command::Undo));
    let layers = app.session.plan().reports[0].pages[0].blocks.clone();
    assert_eq!(layers.len(), 2);
    double_click_report_item(&mut app, &ctx, notes);
    click_report_popup(&mut app, &ctx, "Layout");
    click_report_popup(&mut app, &ctx, "Send to back");
    assert_eq!(app.session.plan().reports[0].pages[0].blocks, layers);
    click_report_popup(&mut app, &ctx, "Apply");
    assert_eq!(app.session.plan().reports[0].pages[0].blocks[0], layers[1]);
    click_label(&mut app, &ctx, "Preview");
    let notes = report_canvas_text(&mut app, &ctx, "Notes");
    right_click_at(&mut app, &ctx, notes);
    assert!(!egui::Popup::is_any_open(&ctx));
}

#[test]
fn report_properties_stage_nested_edits_and_undo_together() {
    use jacaplan_core::{
        Command,
        report::{ReportChartFill, ReportTemplate},
    };
    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let report = ReportTemplate::Chart.create("Chart settings".into());
    let title = &report.pages[0].blocks[0].title;
    assert!(app.command(Command::SaveReport {
        index: None,
        report: report.clone()
    }));
    click_label(&mut app, &ctx, "Reports");
    let position = report_canvas_text(&mut app, &ctx, title);
    for cancel in [true, false] {
        double_click_report_item(&mut app, &ctx, position);
        click_report_popup(&mut app, &ctx, title);
        frame(
            &mut app,
            &ctx,
            vec![
                key(Key::A, Modifiers::COMMAND),
                Event::Text("Edited chart".into()),
            ],
        );
        click_report_popup(&mut app, &ctx, "Appearance");
        if cancel {
            // egui remembers expanded groups when the dialog reopens.
            click_report_popup(&mut app, &ctx, "Chart styles");
        }
        click_report_popup(&mut app, &ctx, "Fills…");
        click_report_popup(&mut app, &ctx, "Automatic");
        click_report_popup(&mut app, &ctx, "Solid color");
        click_report_popup(&mut app, &ctx, "Apply");
        assert_eq!(app.session.plan().reports[0], report);
        click_report_popup(&mut app, &ctx, "Layout");
        click_report_popup(&mut app, &ctx, if cancel { "Cancel" } else { "Apply" });
        assert!(!app.report_designer.has_dialog());
        if cancel {
            assert_eq!(app.session.plan().reports[0], report);
        }
    }
    let block = &app.session.plan().reports[0].pages[0].blocks[0];
    assert_eq!(block.title, "Edited chart");
    assert!(matches!(
        block.appearance.chart_fills.area,
        ReportChartFill::Solid(_)
    ));
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan().reports[0], report);
}

#[test]
fn report_cell_context_menu_opens_detail_and_section_settings_on_first_click() {
    use jacaplan_core::{Command, report::ReportTemplate};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = example_app();
    let report = ReportTemplate::Table.create("Task review".into());
    assert!(app.command(Command::SaveReport {
        index: None,
        report: report.clone(),
    }));
    click_label(&mut app, &ctx, "Reports");
    let cell = report_canvas_text(&mut app, &ctx, "Task A · Bench setup");
    right_click_at(&mut app, &ctx, cell);
    click_report_popup(&mut app, &ctx, "Format table cell…");
    click_report_popup(&mut app, &ctx, "Cell fill");
    click_report_popup(&mut app, &ctx, "Content");
    click_report_popup(&mut app, &ctx, "Tasks");
    frame(
        &mut app,
        &ctx,
        vec![
            key(Key::A, Modifiers::COMMAND),
            Event::Text("Review items".into()),
        ],
    );
    click_report_popup(&mut app, &ctx, "Apply");
    let block = &app.session.plan().reports[0].pages[0].blocks[0];
    assert_eq!(block.title, "Review items");
    assert_eq!(block.appearance.table.cell_styles.len(), 1);
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan().reports[0], report);
}

#[test]
fn full_report_page_keeps_new_sections_on_top() {
    use jacaplan_core::{
        Command,
        report::{ReportBounds, ReportTemplate},
        server_api::PresenceTarget,
    };
    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let original = ReportTemplate::Table.create("Full page".into());
    assert!(app.command(Command::SaveReport {
        index: None,
        report: original.clone()
    }));
    click_label(&mut app, &ctx, "Reports");
    click_label(&mut app, &ctx, "Add section");
    click_label(&mut app, &ctx, "Text");
    let report = &app.session.plan().reports[0];
    assert_eq!(report.pages.len(), 1);
    let [table, notes] = report.pages[0].blocks.as_slice() else {
        panic!("Expected an overlay on the table")
    };
    assert_eq!(table, &original.pages[0].blocks[0]);
    assert_eq!(notes.bounds, ReportBounds::new(0, 0, 8, 5));
    assert!(matches!(
        app.report_designer.presence_target(app.session.plan()),
        Some(PresenceTarget::Report {
            page: Some(0),
            item: Some(1),
            ..
        })
    ));
    let at = report_canvas_text(&mut app, &ctx, "Notes");
    right_click_at(&mut app, &ctx, at);
    click_report_popup(&mut app, &ctx, "Edit text…");
    assert!(app.report_designer.has_dialog());
    click_report_popup(&mut app, &ctx, "Cancel");
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan().reports[0], original);

    // The table occupies the whole page. Insert through its submenu near the
    // bottom-right corner and check that the new layer stays inside the grid.
    let paper = frame(&mut app, &ctx, vec![])
        .shapes
        .into_iter()
        .find_map(|item| match item.shape {
            Shape::Rect(rect)
                if rect.fill == egui::Color32::WHITE
                    && rect.rect.width() > 400.0
                    && rect.rect.height() > 250.0 =>
            {
                Some(rect.rect)
            }
            _ => None,
        })
        .expect("report canvas");
    let geometry = jacaplan_formats::reports::design::PageGeometry::new(original.setup);
    let bounds = geometry.block_rect(original.pages[0].blocks[0].bounds);
    let corner = egui::vec2(
        bounds.x + bounds.width - 12.0,
        bounds.y + bounds.height - 12.0,
    );
    right_click_at(
        &mut app,
        &ctx,
        paper.min + corner * (paper.width() / geometry.width),
    );
    click_report_popup(&mut app, &ctx, "Add section");
    click_report_popup(&mut app, &ctx, "Text");
    let report = &app.session.plan().reports[0];
    assert_eq!(report.pages.len(), 1);
    assert_eq!(
        report.pages[0].blocks[1].bounds,
        ReportBounds::new(16, 12, 8, 5)
    );
}

#[test]
fn report_properties_use_a_native_window_and_protect_the_draft_on_close() {
    use egui::{ViewportCommand, ViewportEvent, ViewportId};
    use jacaplan_core::{Command, report::ReportTemplate};
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    let ctx = Context::default();
    configure(&ctx);
    ctx.set_embed_viewports(false);
    let id = crate::popup::REPORT_PROPERTIES.id();
    let size = Rc::new(Cell::new(egui::vec2(740.0, 660.0)));
    let closing = Rc::new(Cell::new(false));
    let events = Rc::new(RefCell::new(Vec::new()));
    let controls = Rc::new(RefCell::new(std::collections::HashMap::new()));
    let (child_size, child_close, child_events, child_controls) = (
        size.clone(),
        closing.clone(),
        events.clone(),
        controls.clone(),
    );
    Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        assert_eq!(viewport.ids.parent, ViewportId::ROOT);
        assert_eq!(viewport.ids.this, id);
        assert_eq!(viewport.builder.decorations, Some(true));
        assert_ne!(viewport.builder.resizable, Some(false));
        let mut input = egui::RawInput {
            viewport_id: id,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                child_size.get(),
            )),
            events: child_events.take(),
            ..Default::default()
        };
        let window = input.viewports.entry(id).or_default();
        window.parent = Some(ViewportId::ROOT);
        if child_close.get() {
            window.events.push(ViewportEvent::Close);
        }
        let output = ctx.run(input, |ctx| (viewport.viewport_ui_cb)(ctx));
        child_controls.replace(
            output
                .shapes
                .iter()
                .filter_map(|item| match &item.shape {
                    Shape::Text(text) => Some((
                        text.galley.job.text.clone(),
                        egui::Rect::from_min_size(text.pos, text.galley.size()),
                    )),
                    _ => None,
                })
                .collect(),
        );
    });

    let mut app = App::new();
    let report = ReportTemplate::Chart.create("Window test".into());
    let title = &report.pages[0].blocks[0].title;
    assert!(app.command(Command::SaveReport {
        index: None,
        report: report.clone()
    }));
    click_label(&mut app, &ctx, "Reports");
    let at = report_canvas_text(&mut app, &ctx, title);
    double_click_report_item(&mut app, &ctx, at);
    for dimensions in [egui::vec2(740.0, 660.0), egui::vec2(460.0, 400.0)] {
        size.set(dimensions);
        let root = frame(&mut app, &ctx, vec![]);
        assert!(!root.shapes.iter().any(|item| matches!(&item.shape, Shape::Text(text) if text.galley.job.text == "Chart properties")));
        let controls = controls.borrow();
        for label in [
            "Chart properties",
            "Content",
            "Appearance",
            "Layout",
            "Apply",
            "Cancel",
        ] {
            let rect = controls[label];
            assert!(
                rect.bottom() <= dimensions.y && rect.right() <= dimensions.x,
                "{label} is clipped at {dimensions:?}"
            );
        }
    }

    // A title bar drag can activate the planner before the press arrives.
    let caption = egui::pos2(630.0, 15.0);
    for (events, moving) in [
        (vec![Event::WindowFocused(true)], false),
        (
            vec![
                Event::PointerMoved(caption),
                report_pointer_button(caption, true),
            ],
            true,
        ),
    ] {
        let mut input = egui::RawInput {
            events,
            ..Default::default()
        };
        eframe::App::raw_input_hook(&mut app, &ctx, &mut input);
        let output = ctx.run(input, |ctx| app.draw(ctx, None));
        assert_eq!(
            output.viewport_output[&ViewportId::ROOT]
                .commands
                .contains(&ViewportCommand::StartDrag),
            moving
        );
        assert!(
            !output.viewport_output[&id]
                .commands
                .contains(&ViewportCommand::Focus)
        );
        assert!(app.report_designer.properties_open());
    }

    let mut main_click = egui::RawInput {
        events: vec![report_pointer_button(at, true)],
        ..Default::default()
    };
    app.route_popup_input(&ctx, &mut main_click);
    assert!(matches!(main_click.events.as_slice(), [Event::PointerGone]));
    let title_pos = controls.borrow()[title].center();
    events.replace(vec![
        Event::PointerMoved(title_pos),
        report_pointer_button(title_pos, true),
    ]);
    frame(&mut app, &ctx, vec![]);
    events.replace(vec![report_pointer_button(title_pos, false)]);
    frame(&mut app, &ctx, vec![]);
    events.replace(vec![
        key(Key::A, Modifiers::COMMAND),
        Event::Text("Changed title".into()),
    ]);
    frame(&mut app, &ctx, vec![]);
    assert_eq!(app.session.plan().reports[0], report);
    closing.set(true);
    let output = frame(&mut app, &ctx, vec![]);
    assert!(
        output.viewport_output[&id]
            .commands
            .contains(&ViewportCommand::CancelClose)
    );
    assert!(app.report_designer.has_dialog());
    closing.set(false);
    frame(&mut app, &ctx, vec![]);
    assert!(controls.borrow().contains_key("Save Changes?"));
    events.replace(vec![key(Key::S, Modifiers::COMMAND)]);
    frame(&mut app, &ctx, vec![]);
    assert!(!app.report_designer.has_dialog());
    assert_eq!(
        app.session.plan().reports[0].pages[0].blocks[0].title,
        "Changed title"
    );
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan().reports[0], report);
}
