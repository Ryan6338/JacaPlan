use super::*;

#[test]
fn retired_report_blocks_and_table_sources_cannot_be_loaded() {
    use jacaplan_core::report::{ProjectReportSource, ReportContent};
    use serde_json::{from_value, json};

    for kind in ["engineering_readiness", "build_costs"] {
        assert!(from_value::<ReportContent>(json!({"kind": kind, "skip": 0})).is_err());
    }
    for source in ["risks", "issues", "changes", "suppliers", "acceptance"] {
        assert!(from_value::<ProjectReportSource>(json!(source)).is_err());
    }
    assert_eq!(
        from_value::<ProjectReportSource>(json!("backlog_capacity")).unwrap(),
        ProjectReportSource::BacklogCapacity
    );
}

#[test]
fn report_organizer_copies_layouts_and_rebinds_custom_fields_across_projects() {
    use jacaplan_core::{
        CustomValue, FieldDefinition, FieldKind, FieldScope,
        report::{
            ReportContent, ReportField, ReportOrder, ReportOutline, ReportTableBorder,
            ReportTableBorders, ReportTableCellStyle, ReportTableCellTarget, ReportTableLine,
            ReportTableRowKey, ReportTemplate, ReportTextAlign,
        },
    };
    use jacaplan_formats::report_layout::{self, ReportLayout};

    let mut source = sample();
    let mut plan = parse_native(SAMPLE).unwrap();
    plan.tasks[0].id = TaskId(101);
    plan.next_id = 102;
    let mut destination = Session::new(plan).unwrap();
    let add_field = |session: &mut Session, name: &str| {
        let field = session
            .plan()
            .available_custom_field(FieldScope::Task, FieldKind::Number)
            .unwrap();
        session
            .execute(Command::SaveCustomField {
                field,
                definition: Some(FieldDefinition {
                    name: name.into(),
                    ..Default::default()
                }),
            })
            .unwrap();
        field
    };
    let source_field = add_field(&mut source, "Priority score");
    let unrelated = add_field(&mut destination, "Risk");
    let destination_field = add_field(&mut destination, "Priority score");
    assert_eq!(unrelated, source_field);
    assert_ne!(destination_field, source_field);
    let mut report = ReportTemplate::Table.create("Phase review".into());
    let ReportContent::Table { fields, .. } = &mut report.pages[0].blocks[0].content else {
        panic!("table");
    };
    *fields = vec![ReportField::Custom(source_field), ReportField::Name];
    report.pages[0].blocks[0]
        .appearance
        .table
        .set_column_width(ReportField::Custom(source_field), 175);
    source
        .execute(Command::SetCustomFieldValue {
            field: source_field,
            row: 1,
            value: Some(CustomValue::Number("42".into())),
        })
        .unwrap();
    let block = &mut report.pages[0].blocks[0];
    let ReportContent::Table { query, .. } = &mut block.content else {
        unreachable!()
    };
    query.outline = ReportOutline::ThroughLevel(1);

    let field = ReportField::Custom(source_field);
    let row = ReportTableRowKey::Task(TaskId(1));
    let table = &mut block.appearance.table;
    let border = ReportTableLine {
        weight: 25,
        color: [55, 110, 120],
    };
    let fill = [204, 231, 235];
    let ink = [24, 65, 105];
    let exact = ReportTableCellStyle {
        fill: Some(fill),
        text_size: Some(16),
        borders: ReportTableBorders {
            bottom: ReportTableBorder::Line(border),
            ..Default::default()
        },
        ..Default::default()
    };
    table.set_cell_style(
        ReportTableCellTarget::Column(field),
        ReportTableCellStyle {
            alignment: Some(ReportTextAlign::Center),
            borders: ReportTableBorders {
                top: ReportTableBorder::Hidden,
                ..Default::default()
            },
            ..Default::default()
        },
    );
    table.set_cell_style(
        ReportTableCellTarget::Row(row.clone()),
        ReportTableCellStyle {
            bold: Some(true),
            italic: Some(true),
            text_color: Some(ink),
            ..Default::default()
        },
    );
    table.set_cell_style(
        ReportTableCellTarget::Cell {
            row: row.clone(),
            field,
        },
        exact,
    );

    use reports::design::{Mark, ReportData, ReportTextFace};
    let data = ReportData::new(source.plan(), source.schedule());
    let before = data.block(block);
    let ReportContent::Table { fields, query, .. } = &mut block.content else {
        unreachable!()
    };
    fields.swap(0, 1);
    query.sort = Some(ReportOrder {
        field: ReportField::Name,
        descending: true,
    });
    let after = data.block(block);
    let find = |drawing: &reports::design::Drawing| {
        drawing
            .table_cells()
            .iter()
            .find(|cell| cell.row == row && cell.field == Some(field))
            .unwrap()
            .bounds
    };
    let old = find(&before);
    let new = find(&after);
    assert!(old.x < new.x && old.y < new.y);
    for (drawing, bounds) in [(&before, old), (&after, new)] {
        assert!(drawing.0.iter().any(|mark| matches!(mark, Mark::Fill(rect, color)
            if *color == fill && rect.x == bounds.x && rect.y == bounds.y && rect.height == bounds.height)));
        assert!(drawing.0.iter().any(|mark| matches!(mark, Mark::Text {
            x, size, color, face: ReportTextFace::BoldItalic, text, ..
        } if *x > bounds.x + 9.0 && *size == 16.0 && *color == ink && text == "42")));
        assert!(
            drawing
                .0
                .iter()
                .any(|mark| matches!(mark, Mark::Line { from, to, width, color }
            if from[0] == bounds.x && from[1] == bounds.y + bounds.height
                && to[1] == from[1] && *width == 2.5 && *color == border.color))
        );
    }
    let ReportContent::Table { fields, .. } = &mut block.content else {
        unreachable!()
    };
    fields.swap(0, 1);
    let layout = ReportLayout::from_plan(&report, source.plan());

    let directory = tempfile::tempdir().unwrap();
    let exported = directory.path().join("review.pcreport");
    let library = directory.path().join("app/report-library.json");
    report_layout::save_layout(&exported, &layout).unwrap();
    let layout = report_layout::open_layout(&exported).unwrap();
    let (without_field, missing) = layout.instantiate(parse_native(SAMPLE).as_ref().unwrap());
    assert_eq!(missing, 1);
    assert!(
        without_field.pages[0].blocks[0]
            .appearance
            .table
            .column_widths
            .is_empty()
    );
    let (copy, missing) = layout.instantiate(destination.plan());
    assert_eq!(missing, 0);
    assert!(matches!(
        &copy.pages[0].blocks[0].content,
        ReportContent::Table { fields, .. }
            if fields == &[ReportField::Custom(destination_field), ReportField::Name]
    ));
    assert_eq!(
        copy.pages[0].blocks[0]
            .appearance
            .table
            .column_width(ReportField::Custom(destination_field)),
        175
    );
    let table = &copy.pages[0].blocks[0].appearance.table;
    assert_eq!(
        table.cell_style(&ReportTableCellTarget::Cell {
            row: ReportTableRowKey::Task(TaskId(101)),
            field: ReportField::Custom(destination_field),
        }),
        exact
    );
    assert!(
        table
            .cell_style(&ReportTableCellTarget::Row(ReportTableRowKey::Task(
                TaskId(101)
            )))
            .bold
            == Some(true)
    );
    source
        .execute(Command::SaveReport {
            index: None,
            report: report.clone(),
        })
        .unwrap();
    let native = directory.path().join("review.jplan");
    save_native(&native, source.plan()).unwrap();
    assert_eq!(open_native(&native).unwrap().reports, [report]);
    let first = report_layout::copy_to_library(&library, layout.clone()).unwrap();
    let second = report_layout::copy_to_library(&library, layout).unwrap();
    assert_eq!(second[0], first[0]);
    assert_eq!(second[1].report.name, "Phase review 2");
    assert_eq!(report_layout::open_library(&library).unwrap(), second);
    assert_eq!(
        report_layout::remove_from_library(&library, &first[0]).unwrap(),
        [second[1].clone()]
    );
    assert!(report_layout::remove_from_library(&library, &first[0]).is_err());
}

#[test]
fn scoped_report_charts_round_trip_and_rebind_task_and_resource_references() {
    use jacaplan_core::report::{
        ReportAxisUnits, ReportChart, ReportComboAxis, ReportComboSeries, ReportContent,
        ReportMarker, ReportSeriesFormat, ReportSeriesKey, ReportTemplate, ReportTimeMeasure,
        ReportTimeScope, ReportValueAxis,
    };
    use jacaplan_formats::report_layout::{self, ReportLayout};

    let mut source = sample();
    source
        .execute(Command::SaveResource(Resource::new(
            ResourceId(0),
            "Bench crew",
            ResourceKind::Work,
        )))
        .unwrap();
    let mut report = ReportTemplate::CashFlow.create("Cost review".into());
    let ReportContent::TimeChart { chart } = &mut report.pages[0].blocks[0].content else {
        panic!("cash flow chart");
    };
    chart.scope = ReportTimeScope::CompareTasks(vec![TaskId(1)]);
    chart.style = ReportChart::Combination;
    report.pages[0].blocks[0]
        .appearance
        .combo_series
        .push(ReportComboSeries {
            series: ReportSeriesKey::Task(TaskId(1)),
            style: ReportChart::Area,
            axis: ReportComboAxis::Secondary,
        });
    report.pages[0].blocks[0].appearance.chart.data_table = true;
    let task_format = ReportSeriesFormat {
        marker: ReportMarker::Circle,
        color: Some([80, 27, 115]),
        ..Default::default()
    };
    report.pages[0].blocks[0]
        .appearance
        .set_series_format(ReportSeriesKey::Task(TaskId(1)), task_format);
    report.pages[0].blocks[0].appearance.chart.value_axis = ReportValueAxis {
        minimum: Some((-500.0).try_into().unwrap()),
        maximum: Some(2500.0.try_into().unwrap()),
        major_unit: Some(500.0.try_into().unwrap()),
        display_units: ReportAxisUnits::Thousands,
        decimals: Some(2),
        reverse: true,
        ..Default::default()
    };
    report.pages[0].blocks[0]
        .appearance
        .chart
        .table_format
        .legend_keys = false;
    let ReportContent::TimeChart { chart } = &mut report.pages[0].blocks[1].content else {
        panic!("cash flow chart");
    };
    chart.scope = ReportTimeScope::Resource(ResourceId(1));
    chart.measures = vec![ReportTimeMeasure::CumulativeBaselineCost];
    let mut resource_comparison = report.pages[0].blocks[1].clone();
    let ReportContent::TimeChart { chart } = &mut resource_comparison.content else {
        panic!("cash flow chart");
    };
    chart.scope = ReportTimeScope::CompareResources(vec![ResourceId(1)]);
    let resource_format = ReportSeriesFormat {
        marker: ReportMarker::None,
        color: Some([48, 123, 96]),
        ..Default::default()
    };
    resource_comparison
        .appearance
        .set_series_format(ReportSeriesKey::Resource(ResourceId(1)), resource_format);
    report.pages[0].blocks.push(resource_comparison);
    source
        .execute(Command::SaveReport {
            index: None,
            report: report.clone(),
        })
        .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("source.jplan");
    save_native(&path, source.plan()).unwrap();
    assert_eq!(open_native(&path).unwrap().reports, [report.clone()]);

    let mut plan = parse_native(SAMPLE).unwrap();
    plan.tasks[0].id = TaskId(101);
    plan.next_id = 102;
    let mut destination = Session::new(plan).unwrap();
    destination
        .execute(Command::SaveResource(Resource::new(
            ResourceId(0),
            "Bench crew",
            ResourceKind::Material,
        )))
        .unwrap();
    destination
        .execute(Command::SaveResource(Resource::new(
            ResourceId(0),
            "Bench crew",
            ResourceKind::Work,
        )))
        .unwrap();
    let layout_path = temp.path().join("scope.pcreport");
    report_layout::save_layout(
        &layout_path,
        &ReportLayout::from_plan(&report, source.plan()),
    )
    .unwrap();
    let layout = report_layout::open_layout(&layout_path).unwrap();
    let (copy, missing) = layout.instantiate(destination.plan());
    assert_eq!(missing, 0);
    assert!(matches!(
        &copy.pages[0].blocks[0].content,
        ReportContent::TimeChart { chart }
            if chart.scope == ReportTimeScope::CompareTasks(vec![TaskId(101)])
                && chart.style == ReportChart::Combination
    ));
    assert_eq!(
        copy.pages[0].blocks[0].appearance.combo_series,
        [ReportComboSeries {
            series: ReportSeriesKey::Task(TaskId(101)),
            style: ReportChart::Area,
            axis: ReportComboAxis::Secondary,
        }]
    );
    assert_eq!(
        copy.pages[0].blocks[0].appearance.chart,
        report.pages[0].blocks[0].appearance.chart
    );
    assert_eq!(
        copy.pages[0].blocks[0]
            .appearance
            .series_format(ReportSeriesKey::Task(TaskId(101))),
        task_format
    );
    assert_eq!(
        copy.pages[0].blocks[2]
            .appearance
            .series_format(ReportSeriesKey::Resource(ResourceId(2))),
        resource_format
    );
    assert!(matches!(
        &copy.pages[0].blocks[1].content,
        ReportContent::TimeChart { chart }
            if chart.scope == ReportTimeScope::Resource(ResourceId(2))
                && chart.measures() == [ReportTimeMeasure::CumulativeBaselineCost]
    ));
    let (copy, missing) = layout.instantiate(&parse_native(SAMPLE).unwrap());
    assert_eq!(missing, 1);
    assert!(copy.pages[0].blocks[2].appearance.series_styles.is_empty());
    assert!(matches!(
        &copy.pages[0].blocks[1].content,
        ReportContent::TimeChart { chart } if chart.scope == ReportTimeScope::CompareResources(vec![])
    ));
}
