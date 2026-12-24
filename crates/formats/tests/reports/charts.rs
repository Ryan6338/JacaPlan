use super::*;

#[test]
fn chart_filters_keep_source_keys_colors_and_axes_through_rendering_and_reuse() {
    use jacaplan_core::report::{
        ReportChart, ReportChartCategoryKey, ReportContent, ReportField, ReportOrder,
        ReportPointKey, ReportSeriesKey, ReportTemplate,
    };
    use jacaplan_formats::report_layout::{ReportLayout, open_layout, save_layout};
    use reports::design::ReportData;

    let mut session = sample();
    let mut report = ReportTemplate::Chart.create("Progress review".into());
    let block = &mut report.pages[0].blocks[0];
    let ReportContent::DataChart { fields, style, .. } = &mut block.content else {
        panic!("chart template");
    };
    *fields = vec![ReportField::Duration, ReportField::Progress];
    *style = ReportChart::Combination;
    block.appearance.chart.data_table = true;
    let hidden_series = ReportSeriesKey::Field(ReportField::Duration);
    let shown_series = ReportSeriesKey::Field(ReportField::Progress);
    let hidden_point = ReportPointKey::Task(TaskId(1));
    let hidden_category = ReportChartCategoryKey::Point(hidden_point.clone());
    let data = ReportData::new(session.plan(), session.schedule());
    let original = data.block(block);
    let original_color = original
        .chart_points()
        .iter()
        .find(|point| point.key.series == shown_series)
        .unwrap()
        .color;
    block
        .appearance
        .chart_filter
        .hidden_series
        .insert(hidden_series);
    block
        .appearance
        .chart_filter
        .hidden_categories
        .insert(hidden_category.clone());
    let ReportContent::DataChart { query, .. } = &mut block.content else {
        unreachable!()
    };
    query.sort = Some(ReportOrder {
        field: ReportField::Name,
        descending: true,
    });
    let options = data.chart_filter_options(block, report.setup);
    assert!(options.series.contains(&(hidden_series, "Duration".into())));
    assert!(
        options
            .categories
            .contains(&(hidden_category.clone(), "Hardware".into()))
    );
    let filtered = data.block(block);
    assert!(!filtered.chart_points().is_empty());
    assert!(filtered.chart_points().iter().all(|point| {
        point.key.series == shown_series
            && point.key.point != hidden_point
            && point.color == original_color
    }));
    let text = dashboard_text(&data, block);
    assert!(text.contains(&"% complete (right axis)".into()), "{text:?}");
    assert!(!text.contains(&"Hardware".into()));
    assert!(!text.contains(&"Duration".into()));

    let mut circular = block.clone();
    let ReportContent::DataChart {
        fields,
        style,
        query,
        ..
    } = &mut circular.content
    else {
        unreachable!()
    };
    *fields = vec![ReportField::Duration, ReportField::RemainingDuration];
    *style = ReportChart::Doughnut;
    query.sort = None;
    circular.appearance.chart_filter = Default::default();
    let before = data.block(&circular);
    circular
        .appearance
        .chart_filter
        .hidden_categories
        .insert(hidden_category);
    let after = data.block(&circular);
    assert!(!after.chart_points().is_empty());
    assert!(after.chart_points().iter().all(|point| {
        point.key.point != hidden_point
            && before
                .chart_points()
                .iter()
                .any(|original| original.key == point.key && original.color == point.color)
    }));

    let temp = tempfile::tempdir().unwrap();
    let layout = temp.path().join("filtered.pcreport");
    save_layout(&layout, &ReportLayout::from_plan(&report, session.plan())).unwrap();
    let mut destination = parse_native(SAMPLE).unwrap();
    destination.tasks[0].id = TaskId(110);
    destination.next_id = 111;
    let (copy, missing) = open_layout(&layout).unwrap().instantiate(&destination);
    assert_eq!(missing, 0);
    let filter = &copy.pages[0].blocks[0].appearance.chart_filter;
    assert_eq!(filter.hidden_series, [hidden_series].into());
    assert_eq!(
        filter.hidden_categories,
        [ReportChartCategoryKey::Point(ReportPointKey::Task(TaskId(
            110
        )))]
        .into()
    );
    session
        .execute(Command::SaveReport {
            index: None,
            report: report.clone(),
        })
        .unwrap();
    let native = temp.path().join("filtered.jplan");
    save_native(&native, session.plan()).unwrap();
    assert_eq!(open_native(&native).unwrap().reports, [report]);
}

#[test]
fn summary_and_time_chart_filters_offer_hidden_categories_for_restoring() {
    use jacaplan_core::report::{
        ReportChart, ReportChartCategoryKey, ReportContent, ReportPageSetup, ReportPointKey,
        ReportSeries, ReportTemplate, ReportTimeScope,
    };
    use reports::design::ReportData;

    let session = sample();
    let data = ReportData::new(session.plan(), session.schedule());
    let mut summary = ReportTemplate::Chart
        .create("Status".into())
        .pages
        .remove(0)
        .blocks
        .remove(0);
    summary.content = ReportContent::chart(ReportSeries::TaskStatus);
    let key = ReportChartCategoryKey::Summary {
        series: ReportSeries::TaskStatus,
        index: 0,
    };
    summary
        .appearance
        .chart_filter
        .hidden_categories
        .insert(key.clone());
    let setup = ReportPageSetup::default();
    let options = data.chart_filter_options(&summary, setup);
    let name = &options
        .categories
        .iter()
        .find(|(category, _)| *category == key)
        .unwrap()
        .1;
    assert!(!dashboard_text(&data, &summary).contains(name));
    summary.content = ReportContent::chart(ReportSeries::MilestoneStatus);
    let milestone_name = data
        .chart_filter_options(&summary, setup)
        .categories
        .remove(0)
        .1;
    assert!(dashboard_text(&data, &summary).contains(&milestone_name));

    let mut cash = ReportTemplate::CashFlow
        .create("Forecast".into())
        .pages
        .remove(0)
        .blocks
        .remove(0);
    let ReportContent::TimeChart { chart } = &mut cash.content else {
        panic!("cash flow chart")
    };
    chart.scope = ReportTimeScope::CompareTasks(vec![TaskId(1), TaskId(4)]);
    chart.style = ReportChart::Column;
    chart.through = NaiveDate::from_ymd_opt(2026, 12, 31);
    let before = data.chart_filter_options(&cash, setup);
    assert_eq!(before.series.len(), 2);
    let hidden = before.series[0].0;
    let Some((month, label)) = before.categories.iter().find(|(key, _)| {
        matches!(
            key,
            ReportChartCategoryKey::Point(ReportPointKey::Period { .. })
        )
    }) else {
        panic!("date range for each time category")
    };
    cash.appearance.chart_filter.hidden_series.insert(hidden);
    cash.appearance
        .chart_filter
        .hidden_categories
        .insert(month.clone());
    let after = data.chart_filter_options(&cash, setup);
    assert_eq!(before.series, after.series);
    assert_eq!(&after.categories, &before.categories);
    let shown = dashboard_text(&data, &cash);
    assert!(!shown.contains(&before.series[0].1));
    assert!(shown.contains(&before.series[1].1));
    assert!(!shown.contains(label));
    cash.appearance
        .chart_filter
        .hidden_categories
        .extend(before.categories.into_iter().map(|(key, _)| key));
    assert!(dashboard_text(&data, &cash).contains(&"All chart categories are hidden".into()));
}

#[test]
fn field_chart_uses_live_project_fields_and_rejects_mixed_units() {
    use jacaplan_core::report::{ReportChart, ReportContent, ReportField, ReportTemplate};
    use reports::design::{Mark, ReportData};

    let mut session = sample();
    let mut report = ReportTemplate::Chart.create("Work review".into());
    let ReportContent::DataChart { style, .. } = &mut report.pages[0].blocks[0].content else {
        panic!("work chart");
    };
    *style = ReportChart::Line;
    let drawing =
        ReportData::new(session.plan(), session.schedule()).block(&report.pages[0].blocks[0]);
    for caption in [
        "Work",
        "Actual work",
        "Remaining work",
        "Hardware",
        "Field readiness",
        "0.5",
    ] {
        assert!(
            drawing
                .0
                .iter()
                .any(|mark| matches!(mark, Mark::Text { text, .. } if text == caption))
        );
    }
    // The axis and three series span the phase categories. Tick marks use thinner strokes.
    assert_eq!(
        drawing
            .0
            .iter()
            .filter(|mark| matches!(mark, Mark::Line { width, .. } if *width >= 1.0))
            .count(),
        7
    );

    let pdf = reports::designed_report_pdf(session.plan(), session.schedule(), &report).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    let ReportContent::DataChart { fields, .. } = &mut report.pages[0].blocks[0].content else {
        panic!("work chart");
    };
    fields.push(ReportField::ActualCost);
    assert!(
        session
            .execute(Command::SaveReport {
                index: None,
                report
            })
            .is_err()
    );
    assert!(session.plan().reports.is_empty());
}

#[test]
fn combination_charts_plot_independent_axes_and_rebind_series_overrides() {
    use jacaplan_core::{
        Accrual, CustomValue, FieldDefinition, FieldKind, FieldScope, FixedCost,
        report::{
            ReportAccent, ReportAxisTitle, ReportChart, ReportChartPalette, ReportComboAxis,
            ReportComboSeries, ReportContent, ReportField, ReportLinePattern, ReportMarker,
            ReportSeriesFormat, ReportSeriesKey, ReportTemplate, ReportTickMark, ReportValueAxis,
        },
    };
    use jacaplan_formats::report_layout::{ReportLayout, open_layout, save_layout};
    use reports::design::{Mark, ReportData, TextRotation, report_page_image};

    let mut session = sample();
    let add_field = |session: &mut Session, name: &str| {
        let id = session
            .plan()
            .available_custom_field(FieldScope::Task, FieldKind::Duration)
            .unwrap();
        session
            .execute(Command::SaveCustomField {
                field: id,
                definition: Some(FieldDefinition {
                    name: name.into(),
                    ..Default::default()
                }),
            })
            .unwrap();
        id
    };
    let duration = add_field(&mut session, "Review time");
    for (row, time) in [(1, "4h"), (4, "11h"), (7, "2h")] {
        session
            .execute(Command::SetCustomFieldValue {
                field: duration,
                row,
                value: Some(CustomValue::Duration(time.parse().unwrap())),
            })
            .unwrap();
    }
    for (task, cents) in [(TaskId(2), 120_000), (TaskId(5), 80_000)] {
        session
            .execute(Command::SetFixedCost {
                task,
                cost: FixedCost {
                    cents,
                    accrual: Accrual::Start,
                },
            })
            .unwrap();
    }

    let mut report = ReportTemplate::Chart.create("Cost and review time".into());
    let block = &mut report.pages[0].blocks[0];
    block.accent = ReportAccent::Teal;
    let ReportContent::DataChart { fields, style, .. } = &mut block.content else {
        panic!("Chart template");
    };
    *style = ReportChart::Combination;
    *fields = vec![ReportField::Cost, ReportField::Custom(duration)];
    block.appearance.chart.data_table = true;
    block.appearance.chart.value_axis = ReportValueAxis {
        maximum: Some(2000.0.try_into().unwrap()),
        major_unit: Some(1000.0.try_into().unwrap()),
        ..Default::default()
    };
    block.appearance.chart.secondary_axis = ReportValueAxis {
        maximum: Some(24.0.try_into().unwrap()),
        major_unit: Some(6.0.try_into().unwrap()),
        minor_unit: Some(3.0.try_into().unwrap()),
        minor_ticks: ReportTickMark::Cross,
        ..Default::default()
    };
    block.appearance.axis_titles.category.text = "Delivery phase".into();
    block.appearance.axis_titles.value.text = "Scheduled spend (USD)".into();
    let title_color = [140, 32, 71];
    block.appearance.axis_titles.secondary_value = ReportAxisTitle {
        text: "Review effort (hours)".into(),
        size: 12,
        color: Some(title_color),
        ..Default::default()
    };
    block.appearance.combo_series.push(ReportComboSeries {
        series: ReportSeriesKey::Field(ReportField::Custom(duration)),
        style: ReportChart::Line,
        axis: ReportComboAxis::Secondary,
    });
    let drawing = ReportData::new(session.plan(), session.schedule()).block(block);
    let label_x = |expected: &str| {
        drawing
            .0
            .iter()
            .find_map(|mark| match mark {
                Mark::Text { x, text, .. } if text == expected => Some(*x),
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing label {expected}"))
    };
    assert!(label_x("24") > label_x("2000") + 300.0);
    for (expected, turn) in [
        ("Delivery phase", TextRotation::None),
        ("Scheduled spend (USD)", TextRotation::Counterclockwise),
        ("Review effort (hours)", TextRotation::Clockwise),
    ] {
        assert!(drawing.0.iter().any(|mark| matches!(mark, Mark::Text {
            text, rotation, ..
        } if text == expected && *rotation == turn)));
    }
    assert!(label_x("Review effort (hours)") > label_x("24"));
    let right_major_x = label_x("24") - 5.0;
    assert_eq!(
        drawing
            .0
            .iter()
            .filter(|mark| matches!(mark, Mark::Line {
            from: [left, y1], to: [right, y2], width: 0.5, ..
        } if *left == right_major_x - 1.5 && *right == right_major_x + 1.5 && y1 == y2))
            .count(),
        4
    );
    assert!(
        drawing
            .0
            .iter()
            .any(|mark| matches!(mark, Mark::Fill(rect, [8, 119, 122]) if rect.height > 12.0))
    );
    assert!(
        drawing
            .0
            .iter()
            .any(|mark| matches!(mark, Mark::Line { width, .. } if *width == 1.3))
    );
    assert!(
        drawing
            .0
            .iter()
            .any(|mark| matches!(mark, Mark::Text { text, .. } if text == "1200"))
    );
    assert!(
        drawing
            .0
            .iter()
            .any(|mark| matches!(mark, Mark::Text { text, .. } if text == "11"))
    );

    let raster = report_page_image(session.plan(), session.schedule(), &report, 0).unwrap();
    let (mut low, mut high) = ([usize::MAX; 2], [0; 2]);
    for (index, pixel) in raster.rgba.as_chunks::<4>().0.iter().enumerate() {
        if pixel[..3] == title_color {
            let point = [index % raster.size[0], index / raster.size[0]];
            for axis in 0..2 {
                low[axis] = low[axis].min(point[axis]);
                high[axis] = high[axis].max(point[axis]);
            }
        }
    }
    assert!(high[1].saturating_sub(low[1]) > high[0].saturating_sub(low[0]) * 3);

    let block = &mut report.pages[0].blocks[0];
    let review = ReportSeriesKey::Field(ReportField::Custom(duration));
    let review_color = [130, 33, 99];
    let format = ReportSeriesFormat {
        color: Some(review_color),
        data_labels: None,
        line_pattern: ReportLinePattern::Dashed,
        line_width: 22,
        marker: ReportMarker::Diamond,
        marker_size: 80,
    };
    block.appearance.chart.palette = ReportChartPalette::Cool;
    block.appearance.set_series_format(review, format);
    let styled = ReportData::new(session.plan(), session.schedule()).block(block);
    let cost_color =
        reports::design::report_series_color(ReportAccent::Teal, ReportChartPalette::Cool, 0);
    assert!(
        styled
            .0
            .iter()
            .any(|mark| matches!(mark, Mark::Fill(rect, color)
        if *color == cost_color && rect.height > 12.0))
    );
    assert!(
        styled
            .0
            .iter()
            .any(|mark| matches!(mark, Mark::Fill(rect, color)
        if *color == cost_color && rect.width == 6.0 && rect.height == 6.0))
    );
    let mut dashes = 0;
    for mark in &styled.0 {
        if let Mark::Line {
            from,
            to,
            width,
            color,
        } = mark
            && *color == review_color
        {
            assert_eq!(*width, 2.2);
            assert!((to[0] - from[0]).hypot(to[1] - from[1]) < 8.81);
            dashes += 1;
        }
    }
    assert!(dashes > 5);
    assert!(styled.0.iter().any(
        |mark| matches!(mark, Mark::Polygon { points, fill: Some(color), .. }
        if *color == review_color && points.len() == 4 && points[1][0] - points[3][0] == 8.0)
    ));
    assert!(styled.0.iter().any(
        |mark| matches!(mark, Mark::Polygon { points, fill: Some(color), .. }
        if *color == review_color && points.len() == 4 && (points[1][0] - points[3][0] - 5.4).abs() < 0.01)
    ));
    let raster = report_page_image(session.plan(), session.schedule(), &report, 0).unwrap();
    assert!(
        raster
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[..3] == review_color)
    );

    session
        .execute(Command::SaveReport {
            index: None,
            report: report.clone(),
        })
        .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let native = directory.path().join("combination.jplan");
    save_native(&native, session.plan()).unwrap();
    assert_eq!(open_native(&native).unwrap().reports, [report.clone()]);
    let layout = directory.path().join("combination.pcreport");
    save_layout(&layout, &ReportLayout::from_plan(&report, session.plan())).unwrap();
    let mut destination = sample();
    add_field(&mut destination, "Other duration");
    let rebound = add_field(&mut destination, "Review time");
    assert_ne!(rebound, duration);
    let (copied, missing) = open_layout(&layout)
        .unwrap()
        .instantiate(destination.plan());
    assert_eq!(missing, 0);
    assert_eq!(
        copied.pages[0].blocks[0].appearance.axis_titles,
        report.pages[0].blocks[0].appearance.axis_titles
    );
    assert_eq!(
        copied.pages[0].blocks[0].appearance.combo_series[0].series,
        ReportSeriesKey::Field(ReportField::Custom(rebound))
    );
    assert_eq!(
        copied.pages[0].blocks[0]
            .appearance
            .series_format(ReportSeriesKey::Field(ReportField::Custom(rebound))),
        format
    );
    assert_eq!(
        copied.pages[0].blocks[0]
            .appearance
            .chart
            .secondary_axis
            .maximum
            .unwrap()
            .get(),
        24.0
    );
}

#[test]
fn data_label_positions_and_series_overrides_survive_report_reuse() {
    use jacaplan_core::report::{
        ReportChart, ReportContent, ReportDataLabelContent, ReportDataLabelFormat,
        ReportDataLabelPosition, ReportField, ReportLabelSeparator, ReportSeriesFormat,
        ReportSeriesKey, ReportTemplate,
    };
    use jacaplan_core::{Accrual, FixedCost};
    use jacaplan_formats::report_layout::{ReportLayout, open_layout, save_layout};
    use reports::design::{Mark, ReportData};

    let plan = parse_native(SAMPLE).unwrap();
    let mut session = Session::new(plan).unwrap();
    for (task, cents) in [(TaskId(2), 120_000), (TaskId(5), 80_000)] {
        session
            .execute(Command::SetFixedCost {
                task,
                cost: FixedCost {
                    cents,
                    accrual: Accrual::Start,
                },
            })
            .unwrap();
    }
    let mut report = ReportTemplate::Chart.create("Cost annotations".into());
    let block = &mut report.pages[0].blocks[0];
    let cost = ReportSeriesKey::Field(ReportField::Cost);
    let remaining = ReportSeriesKey::Field(ReportField::RemainingCost);
    let label_color = [76, 33, 100];
    block.appearance.chart.axes = false;
    block.appearance.chart.legend = false;
    block.appearance.chart.data_label_format = ReportDataLabelFormat {
        content: Some(ReportDataLabelContent {
            series: true,
            ..ReportDataLabelContent::for_style(ReportChart::Column)
        }),
        position: ReportDataLabelPosition::OutsideEnd,
        separator: ReportLabelSeparator::Bullet,
        color: Some(label_color),
        size: Some(12),
        ..Default::default()
    };
    block.appearance.set_series_format(
        cost,
        ReportSeriesFormat {
            data_labels: Some(true),
            ..Default::default()
        },
    );
    block.appearance.set_series_format(
        remaining,
        ReportSeriesFormat {
            data_labels: Some(false),
            ..Default::default()
        },
    );
    let ReportContent::DataChart { fields, style, .. } = &mut block.content else {
        panic!("Chart template")
    };
    *fields = vec![ReportField::Cost, ReportField::RemainingCost];
    *style = ReportChart::Column;

    let data = ReportData::new(session.plan(), session.schedule());
    let drawing = data.block(block);
    let labels: Vec<_> = drawing
        .0
        .iter()
        .filter_map(|mark| match mark {
            Mark::Text {
                color,
                x,
                top,
                width,
                size,
                text,
                ..
            } if *color == label_color => {
                assert!(text.starts_with("Cost · "));
                assert_eq!(*size, 12.0);
                Some([x + width * 0.5, top + size])
            }
            _ => None,
        })
        .collect();
    assert!(labels.len() >= 2);
    for [x, bottom] in labels {
        assert!(drawing.0.iter().any(|mark| matches!(mark, Mark::Fill(rect, [8, 119, 122])
            if x >= rect.x && x <= rect.x + rect.width && rect.y - bottom >= 1.0 && rect.y - bottom <= 3.0)));
    }

    let ReportContent::DataChart { fields, style, .. } = &mut block.content else {
        unreachable!()
    };
    fields.reverse();
    *style = ReportChart::Bar;
    block.appearance.chart.data_labels = true;
    let drawing = data.block(block);
    let labels: Vec<_> = drawing
        .0
        .iter()
        .filter_map(|mark| match mark {
            Mark::Text {
                color,
                x,
                top,
                size,
                text,
                ..
            } if *color == label_color => {
                assert!(text.starts_with("Cost · "));
                Some([*x, top + size * 0.5])
            }
            _ => None,
        })
        .collect();
    assert!(!labels.is_empty());
    for [x, y] in labels {
        assert!(
            drawing
                .0
                .iter()
                .any(|mark| matches!(mark, Mark::Fill(rect, [103, 70, 164])
            if y >= rect.y && y <= rect.y + rect.height && x - (rect.x + rect.width) >= 1.0
                && x - (rect.x + rect.width) <= 3.0))
        );
    }

    session
        .execute(Command::SaveReport {
            index: None,
            report: report.clone(),
        })
        .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("labels.jplan");
    save_native(&path, session.plan()).unwrap();
    assert_eq!(open_native(&path).unwrap().reports, [report.clone()]);
    let layout = temp.path().join("labels.pcreport");
    save_layout(&layout, &ReportLayout::from_plan(&report, session.plan())).unwrap();
    let (copy, missing) = open_layout(&layout)
        .unwrap()
        .instantiate(&parse_native(SAMPLE).unwrap());
    assert_eq!(missing, 0);
    assert_eq!(copy, report);
}

#[test]
fn individual_data_labels_follow_live_rows_through_sorting_and_project_copy() {
    use jacaplan_core::{
        Accrual, FixedCost,
        report::{
            ReportContent, ReportDataLabelKey, ReportDataLabelOffset, ReportDataLabelPosition,
            ReportField, ReportOrder, ReportPointKey, ReportSeriesKey, ReportTemplate,
            ReportTextSpan, ReportTextStyle,
        },
    };
    use jacaplan_formats::report_layout::{ReportLayout, open_layout, save_layout};
    use reports::design::{Mark, ReportData, ReportTextFace};

    let mut session = sample();
    let cost = |id, cents| Command::SetFixedCost {
        task: TaskId(id),
        cost: FixedCost {
            cents,
            accrual: Accrual::Start,
        },
    };
    session.execute(cost(2, 120_000)).unwrap();
    session.execute(cost(5, 80_000)).unwrap();
    let mut report = ReportTemplate::Chart.create("Cost review".into());
    let block = &mut report.pages[0].blocks[0];
    let ReportContent::DataChart { fields, .. } = &mut block.content else {
        panic!("Chart template");
    };
    *fields = vec![ReportField::Cost];
    block.appearance.chart.data_labels = true;
    block.appearance.chart.axes = false;
    block.appearance.chart.data_label_format.position = ReportDataLabelPosition::OutsideEnd;
    let key = ReportDataLabelKey {
        series: ReportSeriesKey::Field(ReportField::Cost),
        point: ReportPointKey::Task(TaskId(1)),
    };
    let offset = ReportDataLabelOffset::from_fractions(0.1, 0.06);

    let old = ReportData::new(session.plan(), session.schedule()).block(block);
    let initial = old.data_labels().find(|label| label.key == key).unwrap();
    assert_eq!(initial.text, "1200");
    block
        .appearance
        .set_data_label_override(key.clone(), None, Some(offset));
    let ReportContent::DataChart { query, .. } = &mut block.content else {
        unreachable!()
    };
    query.sort = Some(ReportOrder {
        field: ReportField::Cost,
        descending: false,
    });
    session.execute(cost(2, 160_000)).unwrap();
    let drawing = ReportData::new(session.plan(), session.schedule()).block(block);
    let after = drawing
        .data_labels()
        .find(|label| label.key == key)
        .unwrap();
    assert_eq!(after.text, "1600");
    assert!(after.anchor[0] > initial.anchor[0] + 50.0);
    let center = after.bounds.x + 0.5 * after.bounds.width;
    assert!((center - after.anchor[0] - 0.1 * after.frame.width).abs() < 0.01);

    let style = ReportTextStyle {
        bold: true,
        underline: true,
        size: Some(14),
        color: Some([137, 37, 33]),
        ..Default::default()
    };
    let span = ReportTextSpan {
        start: 0,
        end: 8,
        style,
    };
    block.appearance.edit_data_label(key.clone(), |label| {
        label.text = Some("Hårdware allowance".into());
        label.text_spans = vec![span];
    });
    let drawing = ReportData::new(session.plan(), session.schedule()).block(block);
    let edited = drawing
        .data_labels()
        .find(|label| label.key == key)
        .unwrap();
    assert_eq!(edited.text, "Hårdware allowance");
    assert_eq!(edited.chart_text, "1600");
    assert!(
        drawing
            .0
            .iter()
            .any(|mark| matches!(mark, Mark::Text { text, x, top, face: ReportTextFace::Bold, size: 14.0, color: [137, 37, 33], .. }
        if text == "Hårdware" && *x == edited.bounds.x && *top == edited.bounds.y))
    );
    assert!(drawing.0.iter().any(|mark| matches!(
        mark,
        Mark::Line {
            color: [137, 37, 33],
            ..
        }
    )));

    block
        .appearance
        .edit_data_label(key.clone(), |label| label.hidden = true);
    let drawing = ReportData::new(session.plan(), session.schedule()).block(block);
    assert!(drawing.data_labels().all(|label| label.key != key));
    assert!(
        !drawing
            .0
            .iter()
            .any(|mark| matches!(mark, Mark::Text { text, .. } if text == "Hårdware"))
    );

    let mut destination = session.plan().clone();
    destination.tasks[0].id = TaskId(101);
    destination.next_id = 102;
    session
        .execute(Command::SaveReport {
            index: None,
            report: report.clone(),
        })
        .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("review.jplan");
    save_native(&path, session.plan()).unwrap();
    assert_eq!(open_native(&path).unwrap().reports, [report.clone()]);

    let path = directory.path().join("review.pcreport");
    save_layout(&path, &ReportLayout::from_plan(&report, session.plan())).unwrap();
    let destination = Session::new(destination).unwrap();
    let (mut copy, missing) = open_layout(&path).unwrap().instantiate(destination.plan());
    assert_eq!(missing, 0);
    let remapped = ReportDataLabelKey {
        point: ReportPointKey::Task(TaskId(101)),
        ..key
    };
    let block = &mut copy.pages[0].blocks[0];
    let saved = block.appearance.data_label_override(&remapped).unwrap();
    assert_eq!(saved.offset, Some(offset));
    assert_eq!(saved.text_spans, [span]);
    assert!(saved.hidden);
    block
        .appearance
        .edit_data_label(remapped.clone(), |label| label.hidden = false);
    let drawing = ReportData::new(destination.plan(), destination.schedule()).block(block);
    assert_eq!(
        drawing
            .data_labels()
            .find(|label| label.key == remapped)
            .unwrap()
            .text,
        "Hårdware allowance"
    );
    assert!(drawing.0.iter().any(|mark| matches!(mark, Mark::Text { text, face: ReportTextFace::Bold, .. } if text == "Hårdware")));
    block
        .appearance
        .set_data_label_override(remapped.clone(), None, Some(offset));
    let restored = block.appearance.data_label_override(&remapped).unwrap();
    assert!(restored.text_spans.is_empty());
    assert_eq!(restored.offset, Some(offset));
}

#[test]
fn doughnut_palette_rotation_and_hole_are_saved_as_continuous_slices() {
    use jacaplan_core::{
        TaskProgressEdit,
        report::{
            ReportAccent, ReportBlock, ReportBounds, ReportChart, ReportChartPalette,
            ReportContent, ReportDataLabelContent, ReportDataLabelFormat, ReportDataLabelPosition,
            ReportSeries, ReportSliceFormat, ReportTemplate,
        },
    };
    use reports::design::{Mark, ReportData, report_series_color};

    let mut session = sample();
    session
        .execute(Command::SetTaskProgress {
            id: TaskId(2),
            edit: TaskProgressEdit::Percent(Some(100)),
        })
        .unwrap();
    let mut report = ReportTemplate::Blank.create("Completion mix".into());
    let mut block = ReportBlock {
        title: "Task status".into(),
        bounds: ReportBounds::new(0, 0, 19, 12),
        accent: ReportAccent::Teal,
        content: ReportContent::Chart {
            series: ReportSeries::TaskStatus,
            style: ReportChart::Doughnut,
        },
        appearance: Default::default(),
    };
    let palette = ReportChartPalette::Warm;
    block.appearance.chart.palette = palette;
    block.appearance.chart.data_labels = true;
    block.appearance.chart.legend = false;
    block.appearance.chart.data_label_format = ReportDataLabelFormat {
        position: ReportDataLabelPosition::Callout,
        content: Some(ReportDataLabelContent {
            category: true,
            ..ReportDataLabelContent::for_style(ReportChart::Doughnut)
        }),
        ..Default::default()
    };
    block.appearance.chart.slices = ReportSliceFormat {
        first_angle: 90,
        hole_percent: 72,
        ..Default::default()
    };
    let drawing = ReportData::new(session.plan(), session.schedule()).block(&block);
    let slices: Vec<_> = drawing
        .0
        .iter()
        .filter_map(|mark| match mark {
            Mark::Slice { rim, color } => Some((rim, *color)),
            _ => None,
        })
        .collect();
    assert!(slices.len() >= 2);
    let first = slices[0].0;
    let [outer, inner] = first[0];
    assert_eq!(outer[1], inner[1]);
    assert!(outer[0] > inner[0]);
    assert!((first[1][1][1] - inner[1] - 0.72 * (first[1][0][1] - outer[1])).abs() < 0.001);
    for (index, (_, color)) in slices.iter().enumerate() {
        assert_eq!(*color, report_series_color(block.accent, palette, index));
    }
    for pair in slices.windows(2) {
        assert_eq!(pair[0].0.last(), pair[1].0.first());
    }
    assert_eq!(slices.last().unwrap().0.last(), first.first());
    let annotations: Vec<_> = drawing
        .0
        .iter()
        .filter_map(|mark| match mark {
            Mark::Text { text, .. } if text.contains('%') => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(annotations.len(), slices.len());
    assert!(
        annotations
            .iter()
            .any(|label| label.starts_with("Complete, "))
    );
    assert_eq!(
        drawing
            .0
            .iter()
            .filter(|mark| matches!(mark, Mark::Line { width: 0.65, .. }))
            .count(),
        2 * slices.len()
    );
    report.pages[0].blocks.push(block);
    session
        .execute(Command::SaveReport {
            index: None,
            report: report.clone(),
        })
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("doughnut.jplan");
    save_native(&path, session.plan()).unwrap();
    assert_eq!(open_native(&path).unwrap().reports, [report]);
}

#[test]
fn doughnut_rings_share_category_colors_and_keep_independent_label_keys() {
    use jacaplan_core::{
        CustomValue, FieldDefinition, FieldKind, FieldScope,
        report::{
            ReportChart, ReportChartFill, ReportContent, ReportDataLabelContent,
            ReportDataLabelPosition, ReportField, ReportPointKey, ReportSeriesKey,
            ReportSeriesPaint, ReportSliceColors, ReportTemplate,
        },
    };
    use reports::design::{Mark, ReportData, report_series_color};

    let mut session = sample();
    let mut measures = Vec::new();
    for (name, values) in [
        ("Planned", [1, 3, 0]),
        ("Delivered", [0, 6, 4]),
        ("Empty", [0, 0, 0]),
    ] {
        let id = session
            .plan()
            .available_custom_field(FieldScope::Task, FieldKind::Number)
            .unwrap();
        session
            .execute(Command::SaveCustomField {
                field: id,
                definition: Some(FieldDefinition {
                    name: name.into(),
                    ..Default::default()
                }),
            })
            .unwrap();
        for (row, value) in [1, 4, 7].into_iter().zip(values) {
            session
                .execute(Command::SetCustomFieldValue {
                    field: id,
                    row,
                    value: Some(CustomValue::Number(value.to_string())),
                })
                .unwrap();
        }
        measures.push(ReportField::Custom(id));
    }
    let mut report = ReportTemplate::Chart.create("Delivery mix".into());
    let block = &mut report.pages[0].blocks[0];
    let ReportContent::DataChart { fields, style, .. } = &mut block.content else {
        panic!("Chart template");
    };
    *fields = measures.clone();
    *style = ReportChart::Doughnut;
    block.appearance.chart.slices.first_angle = 90;
    block.appearance.chart.legend = true;
    block.appearance.chart.data_labels = true;
    block.appearance.chart.data_label_format.position = ReportDataLabelPosition::Callout;
    block.appearance.chart.data_label_format.content = Some(ReportDataLabelContent {
        series: true,
        ..ReportDataLabelContent::for_style(ReportChart::Doughnut)
    });

    let data = ReportData::new(session.plan(), session.schedule());
    let drawing = data.block(block);
    let slices: Vec<_> = drawing
        .0
        .iter()
        .filter_map(|mark| match mark {
            Mark::Slice { rim, color } => Some((rim, *color)),
            _ => None,
        })
        .collect();
    // The zero in each series doesn't change any category color.
    assert_eq!(slices.len(), 4);
    for ((_, color), index) in slices.iter().zip([0, 1, 1, 2]) {
        assert_eq!(
            *color,
            report_series_color(block.accent, block.appearance.chart.palette, index)
        );
    }
    let (inner, outer) = (slices[0].0, slices[2].0);
    assert!(inner[0][0][0] < outer[0][0][0]);
    assert!((outer[0][1][0] - inner[0][0][0] - 1.0).abs() < 0.001);
    assert_eq!(inner[0][0][1], outer[0][1][1]);
    for pair in [slices[0..2].as_ref(), slices[2..4].as_ref()] {
        assert_eq!(pair[0].0.last(), pair[1].0.first());
        assert_eq!(pair[1].0.last(), pair[0].0.first());
    }
    for (row, series, text) in [
        (TaskId(1), measures[0], "Planned, 25%"),
        (TaskId(4), measures[0], "Planned, 75%"),
        (TaskId(4), measures[1], "Delivered, 60%"),
        (TaskId(7), measures[1], "Delivered, 40%"),
    ] {
        assert!(
            drawing.data_labels().any(|label| {
                label.key.series == ReportSeriesKey::Field(series)
                    && label.key.point == ReportPointKey::Task(row)
                    && label.text == text
            }),
            "Expected {text} on task {row:?}"
        );
    }
    assert!(drawing.0.iter().any(|mark| matches!(mark,
        Mark::Text { text, .. } if text == "Rings from the center · Planned · Delivered · Empty"
    )));
    let mut pie = block.clone();
    let ReportContent::DataChart { style, .. } = &mut pie.content else {
        unreachable!()
    };
    *style = ReportChart::Pie;
    let pie = data.block(&pie);
    assert_eq!(
        pie.0
            .iter()
            .filter(|mark| matches!(mark, Mark::Slice { .. }))
            .count(),
        2
    );
    assert!(
        pie.data_labels()
            .all(|label| label.key.series == ReportSeriesKey::Field(measures[0]))
    );

    let outer_color = [198, 106, 44];
    block.appearance.chart.slices.colors = ReportSliceColors::Series;
    block.appearance.set_series_paint(
        ReportSeriesKey::Field(measures[1]),
        ReportSeriesPaint {
            fill: ReportChartFill::Solid(outer_color),
            ..Default::default()
        },
    );
    let drawing = data.block(block);
    let inside = report_series_color(block.accent, block.appearance.chart.palette, 0);
    let colors: Vec<_> = drawing
        .0
        .iter()
        .filter_map(|mark| match mark {
            Mark::Slice { color, .. } => Some(*color),
            _ => None,
        })
        .collect();
    assert_eq!(colors, [inside, inside, outer_color, outer_color]);
    assert!(drawing.0.iter().any(|mark| matches!(mark,
        Mark::Text { text, .. } if text == "Delivered"
    )));
    assert!(drawing.0.iter().any(|mark| matches!(mark,
        Mark::Fill(rect, color) if rect.width == 7.0 && *color == outer_color
    )));
    assert!(!drawing.0.iter().any(|mark| matches!(mark,
        Mark::Text { text, .. } if text == "Hardware"
    )));

    session
        .execute(Command::SaveReport {
            index: None,
            report: report.clone(),
        })
        .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("rings.jplan");
    save_native(&path, session.plan()).unwrap();
    assert_eq!(open_native(&path).unwrap().reports, [report]);
}

#[test]
fn individual_chart_points_keep_their_style_across_charts_and_organizer_copies() {
    use jacaplan_core::{
        CustomValue, FieldDefinition, FieldKind, FieldScope,
        report::{
            ReportChart, ReportChartPointKey, ReportContent, ReportField, ReportMarker,
            ReportOrder, ReportPointFill, ReportPointFormat, ReportPointKey, ReportPointOutline,
            ReportSeriesKey, ReportTemplate,
        },
    };
    use jacaplan_formats::report_layout::{ReportLayout, open_layout, save_layout};
    use reports::design::{Mark, ReportData};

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
    let mut session = sample();
    let measures = [
        add_field(&mut session, "Delivered"),
        add_field(&mut session, "Remaining"),
    ];
    for (measure, values) in measures.into_iter().zip([[11, 23, 7], [13, 8, 19]]) {
        for (row, value) in [1, 4, 7].into_iter().zip(values) {
            session
                .execute(Command::SetCustomFieldValue {
                    field: measure,
                    row,
                    value: Some(CustomValue::Number(value.to_string())),
                })
                .unwrap();
        }
    }

    let mut report = ReportTemplate::Chart.create("Delivery mix".into());
    let block = &mut report.pages[0].blocks[0];
    let ReportContent::DataChart { fields, query, .. } = &mut block.content else {
        panic!("Chart template");
    };
    *fields = measures.map(ReportField::Custom).to_vec();
    let key = ReportChartPointKey {
        series: ReportSeriesKey::Field(fields[0]),
        point: ReportPointKey::Task(TaskId(1)),
    };
    let other = ReportChartPointKey {
        series: ReportSeriesKey::Field(fields[1]),
        point: key.point.clone(),
    };
    let color = [198, 106, 44];
    let outline = [61, 44, 82];
    let format = ReportPointFormat {
        fill: ReportPointFill::Solid(color),
        outline: Some(ReportPointOutline {
            color: outline,
            width: 22,
        }),
        marker: Some(ReportMarker::Diamond),
        marker_size: Some(110),
        ..Default::default()
    };
    block
        .appearance
        .set_point_format(key.clone(), format.clone());
    fields.swap(0, 1);
    query.sort = Some(ReportOrder {
        field: ReportField::Name,
        descending: true,
    });

    let data = ReportData::new(session.plan(), session.schedule());
    for chart in [
        ReportChart::Bar,
        ReportChart::StackedBar,
        ReportChart::PercentStackedBar,
        ReportChart::Column,
        ReportChart::StackedColumn,
        ReportChart::PercentStackedColumn,
        ReportChart::Line,
        ReportChart::Area,
        ReportChart::Combination,
        ReportChart::ClusteredBar3d,
        ReportChart::Column3d,
        ReportChart::Doughnut,
        ReportChart::Pie,
    ] {
        let mut block = block.clone();
        let ReportContent::DataChart { style, fields, .. } = &mut block.content else {
            unreachable!()
        };
        if chart == ReportChart::Pie {
            fields.swap(0, 1);
        }
        *style = chart;
        let drawing = data.block(&block);
        let matching: Vec<_> = drawing
            .chart_points()
            .iter()
            .filter(|point| point.key == key)
            .collect();
        assert_eq!(matching.len(), 1, "{chart:?}");
        let selected = matching[0];
        assert_ne!(
            selected.color, color,
            "The series default is available when editing"
        );
        assert_eq!(
            drawing
                .chart_points()
                .iter()
                .any(|point| point.key == other),
            chart != ReportChart::Pie
        );
        assert!(
            drawing.0.iter().any(|mark| matches!(mark,
                Mark::Polygon { stroke, width, .. } if *stroke == outline && *width == 2.2
            )),
            "Expected the styled outline in {chart:?}"
        );
        assert!(drawing.0.iter().any(|mark| matches!(mark,
            Mark::Polygon { fill: Some(rgb), .. } | Mark::Slice { color: rgb, .. } if *rgb == color
        )), "Expected the styled fill in {chart:?}");
        if !chart.circular() {
            let path = selected.paths.last().unwrap();
            let [x, y] = path
                .iter()
                .fold([0.0, 0.0], |[x, y], point| [x + point[0], y + point[1]]);
            assert!(selected.contains([x / path.len() as f32, y / path.len() as f32]));
        }
    }
    let mut empty = block.clone();
    empty.appearance.set_point_format(
        key.clone(),
        ReportPointFormat {
            fill: ReportPointFill::None,
            ..format.clone()
        },
    );
    assert!(data.block(&empty).0.iter().any(|mark| matches!(mark,
        Mark::Polygon { fill: None, stroke, width, .. } if *stroke == outline && *width == 2.2
    )));
    empty
        .appearance
        .set_point_format(key.clone(), ReportPointFormat::default());
    assert!(empty.appearance.point_styles.is_empty());

    session
        .execute(Command::SaveReport {
            index: None,
            report: report.clone(),
        })
        .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let native = directory.path().join("points.jplan");
    save_native(&native, session.plan()).unwrap();
    assert_eq!(open_native(&native).unwrap().reports, [report.clone()]);

    let mut plan = parse_native(SAMPLE).unwrap();
    plan.tasks[0].id = TaskId(101);
    plan.next_id = 102;
    let mut destination = Session::new(plan).unwrap();
    add_field(&mut destination, "Risk");
    let delivered = add_field(&mut destination, "Delivered");
    add_field(&mut destination, "Remaining");
    let portable = directory.path().join("points.pcreport");
    save_layout(&portable, &ReportLayout::from_plan(&report, session.plan())).unwrap();
    let (rebound, missing) = open_layout(&portable)
        .unwrap()
        .instantiate(destination.plan());
    assert_eq!(missing, 0);
    let rebound_key = ReportChartPointKey {
        series: ReportSeriesKey::Field(ReportField::Custom(delivered)),
        point: ReportPointKey::Task(TaskId(101)),
    };
    assert_eq!(
        rebound.pages[0].blocks[0]
            .appearance
            .point_format(&rebound_key),
        format
    );
}

#[test]
fn chart_presets_render_effects_and_quick_layouts_preserve_chart_inputs() {
    use jacaplan_core::report::{
        ReportChart, ReportChartMarkEffect, ReportChartPointKey, ReportChartQuickLayout,
        ReportChartStylePreset, ReportContent, ReportField, ReportPointFormat, ReportPointKey,
        ReportPointOutline, ReportSeriesFormat, ReportSeriesKey, ReportTemplate,
    };
    use jacaplan_formats::report_layout::{ReportLayout, open_layout, save_layout};
    use reports::design::{Mark, ReportData};

    let mut session = sample();
    let mut report = ReportTemplate::Chart.create("Delivery review".into());
    let block = &mut report.pages[0].blocks[0];
    let ReportContent::DataChart { fields, style, .. } = &mut block.content else {
        panic!("Chart template")
    };
    *fields = vec![ReportField::Duration];
    *style = ReportChart::Column;
    let color = [68, 125, 110];
    let series = ReportSeriesKey::Field(ReportField::Duration);
    let format = ReportSeriesFormat {
        color: Some(color),
        data_labels: Some(true),
        ..Default::default()
    };
    block.appearance.set_series_format(series, format);
    block.appearance.axis_titles.value.text = "Scheduled duration".into();
    let key = ReportChartPointKey {
        series,
        point: ReportPointKey::Task(TaskId(1)),
    };
    let exact = ReportPointFormat {
        outline: Some(ReportPointOutline {
            color: [91, 58, 130],
            width: 16,
        }),
        ..Default::default()
    };
    block
        .appearance
        .set_point_format(key.clone(), exact.clone());
    let content = block.content.clone();

    let data = ReportData::new(session.plan(), session.schedule());
    ReportChartStylePreset::SoftShadow.apply(&mut block.appearance);
    assert_eq!(
        block.appearance.chart.mark_effect,
        ReportChartMarkEffect::Shadow
    );
    assert_eq!(block.appearance.series_format(series), format);
    let shadowed = data.block(block);
    let (index, bar) = shadowed
        .0
        .iter()
        .enumerate()
        .find_map(|(index, mark)| match mark {
            Mark::Fill(bounds, rgb) if *rgb == color && bounds.height > 12.0 => {
                Some((index, bounds))
            }
            _ => None,
        })
        .expect("A bar still uses its saved series color");
    assert!(shadowed.0[..index].iter().any(
        |mark| matches!(mark, Mark::Fill(rect, [205, 214, 224])
        if rect.width == bar.width && rect.height == bar.height
            && (rect.x - bar.x - 2.8).abs() < 0.001 && (rect.y - bar.y - 2.8).abs() < 0.001)
    ));

    ReportChartStylePreset::Outlined.apply(&mut block.appearance);
    let outlined = data.block(block);
    for (stroke, width) in [([91, 58, 130], 1.6), ([45, 83, 73], 0.8)] {
        assert!(outlined.0.iter().any(|mark| matches!(mark,
            Mark::Polygon { stroke: rgb, width: w, fill: Some(fill), .. }
                if *rgb == stroke && *w == width && *fill == color
        )));
    }

    let original_title = block.title.clone();
    ReportChartQuickLayout::PlotOnly.apply(&mut block.appearance, ReportChart::Column);
    let plot = data.block(block);
    assert!(plot.chart_titles().is_empty());
    assert_eq!(plot.data_labels().count(), 0);
    assert_eq!(
        block.appearance.axis_titles.value.text,
        "Scheduled duration"
    );
    assert_eq!(block.title, original_title);
    assert_eq!(block.appearance.series_format(series).color, Some(color));

    ReportChartQuickLayout::WithTable.apply(&mut block.appearance, ReportChart::Column);
    assert!(block.appearance.chart.data_table);
    let table = data.block(block);
    assert!(!table.chart_titles().is_empty());
    assert!(
        table
            .0
            .iter()
            .any(|mark| matches!(mark, Mark::Text { text, .. } if text == "Duration"))
    );
    let applied = block.appearance.clone();
    ReportChartQuickLayout::WithTable.apply(&mut block.appearance, ReportChart::Pie);
    assert_eq!(block.appearance, applied);
    assert_eq!(block.appearance.point_format(&key), exact);
    assert_eq!(block.content, content);

    session
        .execute(Command::SaveReport {
            index: None,
            report: report.clone(),
        })
        .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let native = directory.path().join("styled.jplan");
    save_native(&native, session.plan()).unwrap();
    assert_eq!(open_native(&native).unwrap().reports, [report.clone()]);
    let portable = directory.path().join("styled.pcreport");
    save_layout(&portable, &ReportLayout::from_plan(&report, session.plan())).unwrap();
    let (copy, missing) = open_layout(&portable)
        .unwrap()
        .instantiate(&parse_native(SAMPLE).unwrap());
    assert_eq!(missing, 0);
    assert_eq!(copy, report);
}

#[test]
fn chart_fills_preserve_gradient_stops_and_clip_pictures_inside_doughnut_slices() {
    use jacaplan_core::report::{
        ReportBounds, ReportChart, ReportChartFill, ReportChartPointKey, ReportContent,
        ReportField, ReportGradient, ReportGradientStop, ReportPictureFit, ReportPictureFormat,
        ReportPointFormat, ReportPointKey, ReportSeriesKey, ReportTemplate,
    };
    use jacaplan_formats::report_layout::{ReportLayout, open_layout, save_layout};
    use reports::design::{
        FillPath, Mark, ReportData, ReportPaint, open_report_picture, report_page_image,
    };

    let directory = tempfile::tempdir().unwrap();
    let image_path = directory.path().join("fill.png");
    image::RgbImage::from_fn(28, 18, |x, _| {
        image::Rgb(if x < 14 {
            [250, 162, 30]
        } else {
            [227, 17, 74]
        })
    })
    .save(&image_path)
    .unwrap();
    let picture = open_report_picture(&image_path).unwrap();
    let mut session = sample();
    let mut report = ReportTemplate::Chart.create("Delivery review".into());
    let block = &mut report.pages[0].blocks[0];
    let ReportContent::DataChart { fields, style, .. } = &mut block.content else {
        panic!("Chart template");
    };
    *fields = vec![ReportField::Duration];
    *style = ReportChart::Doughnut;
    block.bounds = ReportBounds::new(0, 0, 12, 10);
    let key = ReportChartPointKey {
        series: ReportSeriesKey::Field(ReportField::Duration),
        point: ReportPointKey::Task(TaskId(1)),
    };
    let gradient = ReportGradient {
        angle: 0,
        stops: vec![
            ReportGradientStop {
                position: 10,
                color: [210, 213, 250],
            },
            ReportGradientStop {
                position: 45,
                color: [255, 255, 255],
            },
            ReportGradientStop {
                position: 90,
                color: [217, 247, 225],
            },
        ],
    };
    let plot_color = [232, 241, 247];
    block.appearance.chart_fills.area = ReportChartFill::Gradient(gradient.clone());
    block.appearance.chart_fills.plot = ReportChartFill::Solid(plot_color);
    block.appearance.set_point_format(
        key.clone(),
        ReportPointFormat {
            fill: ReportChartFill::Picture {
                picture: picture.clone(),
                format: ReportPictureFormat {
                    fit: ReportPictureFit::Fill,
                    ..Default::default()
                },
            },
            ..Default::default()
        },
    );

    let mut bar = block.clone();
    bar.title = "Duration across phases".into();
    bar.bounds.x = 12;
    let ReportContent::DataChart { style, .. } = &mut bar.content else {
        unreachable!()
    };
    *style = ReportChart::Column;
    bar.appearance.chart_fills.area = ReportChartFill::Inherit;
    bar.appearance.chart_fills.plot = ReportChartFill::Picture {
        picture,
        format: ReportPictureFormat {
            fit: ReportPictureFit::Stretch,
            left: 10,
            ..Default::default()
        },
    };
    bar.appearance.set_point_format(
        key.clone(),
        ReportPointFormat {
            fill: ReportChartFill::Gradient(gradient.clone()),
            ..Default::default()
        },
    );
    report.pages[0].blocks.push(bar);

    let data = ReportData::new(session.plan(), session.schedule());
    let doughnut = data.block(&report.pages[0].blocks[0]);
    let clip = doughnut
        .0
        .iter()
        .find_map(|mark| match mark {
            Mark::Painted {
                path: FillPath::Slice(rim),
                paint: ReportPaint::Picture { .. },
            } => Some(rim),
            _ => None,
        })
        .expect("The data point has a picture clipped to a doughnut slice");
    let bounds = doughnut
        .0
        .iter()
        .find_map(|mark| match mark {
            Mark::Fill(rect, rgb) if *rgb == plot_color => Some(rect),
            _ => None,
        })
        .expect("The plot fill is visible behind the doughnut");
    let [outer, inner] = clip[clip.len() / 2];
    let slice_center = [(outer[0] + inner[0]) * 0.5, (outer[1] + inner[1]) * 0.5];
    let circle_center = [
        bounds.x + bounds.width * 0.5,
        bounds.y + bounds.height * 0.5,
    ];
    let raster = report_page_image(session.plan(), session.schedule(), &report, 0).unwrap();
    let pixel = |[x, y]: [f32; 2]| {
        let index = ((y * 2.0) as usize * raster.size[0] + (x * 2.0) as usize) * 4;
        &raster.rgba[index..index + 3]
    };
    assert_eq!(pixel(circle_center), plot_color);
    assert!(pixel(slice_center)[0] > 195 && pixel(slice_center)[2] < 110);

    let columns = data.block(&report.pages[0].blocks[1]);
    assert!(columns.0.iter().any(|mark| matches!(mark, Mark::Painted {
        path: FillPath::Rect(_), paint: ReportPaint::Gradient(fill)
    } if fill.gradient == gradient)));
    let pdf = reports::designed_report_pdf(session.plan(), session.schedule(), &report).unwrap();
    for token in [
        b"/ShadingType 2".as_slice(),
        b"/FunctionType 3",
        b"/Subtype /Image",
        b"W*",
    ] {
        assert!(pdf.windows(token.len()).any(|bytes| bytes == token));
    }

    session
        .execute(Command::SaveReport {
            index: None,
            report: report.clone(),
        })
        .unwrap();
    let file = directory.path().join("fills.jplan");
    save_native(&file, session.plan()).unwrap();
    assert_eq!(open_native(&file).unwrap().reports, [report.clone()]);
    let file = directory.path().join("fills.pcreport");
    save_layout(&file, &ReportLayout::from_plan(&report, session.plan())).unwrap();
    let (rebound, missing) = open_layout(&file)
        .unwrap()
        .instantiate(&parse_native(SAMPLE).unwrap());
    assert_eq!(missing, 0);
    assert_eq!(rebound, report);

    let ReportChartFill::Gradient(gradient) =
        &mut report.pages[0].blocks[0].appearance.chart_fills.area
    else {
        unreachable!()
    };
    gradient.stops[1].position = gradient.stops[0].position;
    assert!(reports::designed_report_pdf(session.plan(), session.schedule(), &report).is_err());
}

#[test]
fn series_paint_spans_area_bands_and_follows_the_series_when_rebound() {
    use jacaplan_core::{
        CustomValue, FieldDefinition, FieldKind, FieldScope,
        report::{
            ReportChart, ReportChartFill, ReportChartPointKey, ReportChartQuickLayout,
            ReportContent, ReportField, ReportGradient, ReportPointFormat, ReportPointKey,
            ReportPointOutline, ReportSeriesFormat, ReportSeriesKey, ReportSeriesPaint,
            ReportTemplate,
        },
    };
    use jacaplan_formats::report_layout::{ReportLayout, open_layout, save_layout};
    use reports::design::{FillPath, Mark, ReportData, ReportPaint};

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
    let mut session = sample();
    let hours = add_field(&mut session, "Delivery score");
    for (row, value) in [(1, 14), (4, 22), (7, 12)] {
        session
            .execute(Command::SetCustomFieldValue {
                field: hours,
                row,
                value: Some(CustomValue::Number(value.to_string())),
            })
            .unwrap();
    }
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("series.png");
    image::RgbImage::from_pixel(20, 20, image::Rgb([141, 74, 184]))
        .save(&path)
        .unwrap();
    let picture = reports::design::open_report_picture(&path).unwrap();

    let mut report = ReportTemplate::Chart.create("Delivery mix".into());
    let block = &mut report.pages[0].blocks[0];
    let ReportContent::DataChart { fields, style, .. } = &mut block.content else {
        panic!("chart")
    };
    *fields = vec![ReportField::Custom(hours)];
    *style = ReportChart::Area;
    let key = ReportSeriesKey::Field(fields[0]);
    let gradient = ReportGradient::between([253, 222, 166], [197, 110, 51], 0);
    let series_paint = ReportSeriesPaint {
        fill: ReportChartFill::Gradient(gradient.clone()),
        outline: Some(ReportPointOutline {
            color: [136, 74, 38],
            width: 18,
        }),
        ..Default::default()
    };
    block.appearance.set_series_paint(key, series_paint.clone());
    block.appearance.set_series_format(
        key,
        ReportSeriesFormat {
            data_labels: Some(true),
            ..Default::default()
        },
    );
    ReportChartQuickLayout::WithTable.apply(&mut block.appearance, ReportChart::Area);
    assert_eq!(block.appearance.series_paint(key), Some(&series_paint));
    let override_key = ReportChartPointKey {
        series: key,
        point: ReportPointKey::Task(TaskId(4)),
    };
    let point_outline = ReportPointOutline {
        color: [48, 34, 117],
        width: 23,
    };
    block.appearance.set_point_format(
        override_key.clone(),
        ReportPointFormat {
            fill: ReportChartFill::Picture {
                picture: picture.clone(),
                format: Default::default(),
            },
            outline: Some(point_outline),
            ..Default::default()
        },
    );

    let data = ReportData::new(session.plan(), session.schedule());
    let area = data.block(block);
    let bands: Vec<_> = area
        .0
        .iter()
        .filter_map(|mark| match mark {
            Mark::Painted {
                path: path @ FillPath::Polygon(_),
                paint: ReportPaint::Gradient(paint),
            } if path.bounds().width > 24.0 => Some(paint),
            _ => None,
        })
        .collect();
    assert!(bands.len() >= 2);
    assert!(
        bands
            .iter()
            .all(|band| band.ends == bands[0].ends && band.gradient == gradient)
    );
    for size in [6.0, 8.0] {
        assert!(
            area.0.iter().any(|mark| matches!(mark,
                Mark::Painted { path: FillPath::Rect(rect), paint: ReportPaint::Gradient(fill) }
                    if rect.width == size && rect.height == size && fill.gradient == gradient
            )),
            "Expected the gradient in the legend and chart data table"
        );
    }
    let ReportContent::DataChart { style, .. } = &mut block.content else {
        unreachable!()
    };
    *style = ReportChart::Column;
    let columns = data.block(block);
    assert!(columns.0.iter().any(|mark| matches!(mark, Mark::Painted {
        path: FillPath::Rect(rect), paint: ReportPaint::Picture { picture: image, .. }
    } if rect.width > 20.0 && image == &picture)));
    assert!(
        columns
            .0
            .iter()
            .any(|mark| matches!(mark, Mark::Polygon { stroke, width, .. }
        if *stroke == point_outline.color && *width == 2.3))
    );
    assert!(
        columns
            .0
            .iter()
            .any(|mark| matches!(mark, Mark::Polygon { stroke, width, .. }
        if *stroke == [136, 74, 38] && *width == 1.8))
    );

    let outline_count = |drawing: &reports::design::Drawing| {
        drawing
            .0
            .iter()
            .filter(|mark| {
                matches!(mark, Mark::Polygon { stroke, width, .. }
            if *stroke == [136, 74, 38] && *width == 1.8)
            })
            .count()
    };
    let old_outlines = outline_count(&columns);
    let mut hidden = block.clone();
    let hidden_key = ReportChartPointKey {
        series: key,
        point: ReportPointKey::Task(TaskId(1)),
    };
    hidden.appearance.set_point_format(
        hidden_key,
        ReportPointFormat {
            hide_outline: true,
            ..Default::default()
        },
    );
    assert_eq!(old_outlines, outline_count(&data.block(&hidden)) + 1);

    let mut photo = report.clone();
    let block = &mut photo.pages[0].blocks[0];
    block.appearance.point_styles.clear();
    block.appearance.set_series_paint(
        key,
        ReportSeriesPaint {
            fill: ReportChartFill::Picture {
                picture: picture.clone(),
                format: Default::default(),
            },
            ..Default::default()
        },
    );
    let columns = data.block(block);
    let painted_columns = columns
        .0
        .iter()
        .filter(|mark| {
            matches!(mark, Mark::Painted {
        path: FillPath::Rect(rect), paint: ReportPaint::Picture { .. }
    } if rect.width > 20.0)
        })
        .count();
    assert_eq!(painted_columns, 3);
    let pdf = reports::designed_report_pdf(session.plan(), session.schedule(), &photo).unwrap();
    let image_type = b"/Subtype /Image";
    assert_eq!(
        pdf.windows(image_type.len())
            .filter(|bytes| *bytes == image_type)
            .count(),
        1
    );
    assert!(pdf.windows(12).any(|bytes| bytes == b"/Picture0 Do"));

    let file = folder.path().join("styled.pcreport");
    save_layout(&file, &ReportLayout::from_plan(&report, session.plan())).unwrap();
    let mut destination = sample();
    add_field(&mut destination, "An unrelated number");
    let rebound = add_field(&mut destination, "Delivery score");
    assert_ne!(hours, rebound);
    let (copy, missing) = open_layout(&file).unwrap().instantiate(destination.plan());
    assert_eq!(missing, 0);
    let rebound_key = ReportSeriesKey::Field(ReportField::Custom(rebound));
    assert_eq!(
        copy.pages[0].blocks[0].appearance.series_paint(rebound_key),
        Some(&series_paint)
    );

    session
        .execute(Command::SaveReport {
            index: None,
            report: report.clone(),
        })
        .unwrap();
    let file = folder.path().join("styled.jplan");
    save_native(&file, session.plan()).unwrap();
    assert_eq!(open_native(&file).unwrap().reports, [report.clone()]);

    let appearance = &mut report.pages[0].blocks[0].appearance;
    appearance.reset_series_style(key);
    assert!(appearance.series_paint(key).is_none());
    assert_eq!(
        appearance.point_format(&override_key).fill.picture(),
        Some(&picture)
    );
}

#[test]
fn chart_title_positions_follow_the_section_and_survive_reuse() {
    use jacaplan_core::report::{
        ReportChartTitleKind::{CategoryAxis, Heading, ValueAxis},
        ReportTemplate, ReportTextAlign, ReportTitleOrientation, ReportTitlePosition,
    };
    use jacaplan_formats::report_layout::{ReportLayout, open_layout, save_layout};
    use reports::design::{Mark, ReportData, TextRotation};

    let mut session = sample();
    let mut report = ReportTemplate::Chart.create("Delivery review".into());
    let block = &mut report.pages[0].blocks[0];
    block.title = "Review by phase".into();
    let heading = &mut block.appearance.chart_heading;
    heading.align = ReportTextAlign::Center;
    heading.size = 18;
    block.appearance.axis_titles.category.text = "Delivery phase".into();
    block.appearance.axis_titles.value.text = "Effort (hours)".into();
    block.appearance.axis_titles.value.orientation = ReportTitleOrientation::Down;

    let data = ReportData::new(session.plan(), session.schedule());
    let docked = data.block(block);
    let heading = docked
        .chart_titles()
        .iter()
        .find(|title| title.kind == Heading)
        .unwrap();
    assert!(
        (heading.bounds.x + heading.bounds.width * 0.5
            - (heading.frame.x + heading.frame.width * 0.5))
            .abs()
            < 0.01
    );
    assert_eq!(heading.bounds.y, heading.frame.y);
    assert!(
        docked
            .0
            .iter()
            .any(|mark| matches!(mark, Mark::Text { size, text, .. }
        if text == "Review by phase" && *size == 18.0))
    );

    let placed = [
        (Heading, 0.34, 0.22),
        (CategoryAxis, 0.88, 1.0),
        (ValueAxis, 0.0, 0.40),
    ];
    for (kind, x, y) in placed {
        block
            .appearance
            .set_chart_title_position(kind, Some(ReportTitlePosition::from_fractions(x, y)));
    }
    for bounds in [block.bounds, block.bounds.resized(-5, -5)] {
        block.bounds = bounds;
        let drawing = data.block(block);
        assert_eq!(drawing.chart_titles().len(), placed.len());
        for (kind, x, y) in placed {
            let title = drawing
                .chart_titles()
                .iter()
                .find(|title| title.kind == kind)
                .unwrap();
            assert!(
                (title.bounds.x - title.frame.x - x * (title.frame.width - title.bounds.width))
                    .abs()
                    < 0.01
            );
            assert!(
                (title.bounds.y - title.frame.y - y * (title.frame.height - title.bounds.height))
                    .abs()
                    < 0.01
            );
        }
        assert!(drawing.0.iter().any(
            |mark| matches!(mark, Mark::Text { text, rotation: TextRotation::Clockwise, .. }
            if text == "Effort (hours)")
        ));
    }
    block.appearance.chart_heading.visible = false;
    let hidden = data.block(block);
    assert!(
        !hidden
            .chart_titles()
            .iter()
            .any(|title| title.kind == Heading)
    );
    assert!(
        !hidden
            .0
            .iter()
            .any(|mark| matches!(mark, Mark::Text { text, .. } if text == "Review by phase"))
    );

    session
        .execute(Command::SaveReport {
            index: None,
            report: report.clone(),
        })
        .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("title-layout.jplan");
    save_native(&path, session.plan()).unwrap();
    assert_eq!(open_native(&path).unwrap().reports, [report.clone()]);
    let path = directory.path().join("title-layout.pcreport");
    save_layout(&path, &ReportLayout::from_plan(&report, session.plan())).unwrap();
    let destination = parse_native(SAMPLE).unwrap();
    assert_eq!(
        open_layout(&path).unwrap().instantiate(&destination),
        (report, 0)
    );
}

#[test]
fn date_axis_sorts_dated_rows_and_preserves_unequal_gaps() {
    use jacaplan_core::{
        CustomValue, FieldDefinition, FieldKind, FieldScope,
        report::{
            ReportAccent, ReportAxisCrossing, ReportCategoryAxisType, ReportChart, ReportContent,
            ReportDateAxis, ReportDateUnit, ReportField, ReportTemplate,
        },
    };
    use jacaplan_formats::report_layout::{ReportLayout, open_layout, save_layout};
    use reports::design::{Mark, ReportData};

    let mut session = sample();
    let field = session
        .plan()
        .available_custom_field(FieldScope::Task, FieldKind::Date)
        .unwrap();
    session
        .execute(Command::SaveCustomField {
            field,
            definition: Some(FieldDefinition {
                name: "Review date".into(),
                ..Default::default()
            }),
        })
        .unwrap();
    for (row, day) in [(1, 20), (4, 1), (7, 3)] {
        let date = NaiveDate::from_ymd_opt(2026, 2, day)
            .unwrap()
            .and_hms_opt(9, 30, 0)
            .unwrap();
        session
            .execute(Command::SetCustomFieldValue {
                row,
                field,
                value: Some(CustomValue::Date(date)),
            })
            .unwrap();
    }
    let mut report = ReportTemplate::Chart.create("Dated reviews".into());
    let block = &mut report.pages[0].blocks[0];
    block.accent = ReportAccent::Teal;
    let ReportContent::DataChart {
        category,
        fields,
        style,
        ..
    } = &mut block.content
    else {
        panic!("Chart template");
    };
    *category = ReportField::Custom(field);
    *fields = vec![ReportField::Duration];
    *style = ReportChart::Line;
    let axis = &mut block.appearance.chart.category_axis;
    axis.axis_type = ReportCategoryAxisType::Date;
    axis.date_unit = ReportDateUnit::Days;
    block.appearance.chart.data_table = true;

    let data = ReportData::new(session.plan(), session.schedule());
    let drawing = data.block(block);
    let centers: Vec<_> = drawing
        .0
        .iter()
        .filter_map(|mark| match mark {
            Mark::Fill(rect, [8, 119, 122]) if rect.width == 3.2 => Some(rect.x + rect.width * 0.5),
            _ => None,
        })
        .collect();
    assert_eq!(centers.len(), 3);
    assert!(((centers[2] - centers[1]) / (centers[1] - centers[0]) - 17.0 / 2.0).abs() < 1e-4);
    let dates: Vec<_> = drawing
        .0
        .iter()
        .filter_map(|mark| match mark {
            Mark::Text { text, .. } if text.starts_with("2026-02-") => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        dates,
        ["2026-02-01 09:30", "2026-02-03 09:30", "2026-02-20 09:30"]
    );
    assert!(
        drawing
            .0
            .iter()
            .any(|mark| matches!(mark, Mark::Text { text, .. } if text == "01 Feb '26"))
    );

    let date = |day| NaiveDate::from_ymd_opt(2026, 2, day).unwrap();
    block.appearance.chart.category_axis.date_axis = ReportDateAxis {
        minimum: Some(date(2)),
        maximum: Some(date(10)),
        value_crossing: Some(ReportAxisCrossing::At(date(5))),
    };
    let check_window = |block: &jacaplan_core::report::ReportBlock, reversed: bool| {
        let drawing = data.block(block);
        let segments: Vec<_> = drawing
            .0
            .iter()
            .filter_map(|mark| match mark {
                Mark::Line {
                    from,
                    to,
                    width: 1.3,
                    color: [8, 119, 122],
                } => Some((from[0], to[0])),
                _ => None,
            })
            .collect();
        assert_eq!(segments.len(), 2);
        assert!((segments[0].1 - segments[1].0).abs() < 0.01);
        let left = segments[0].0;
        let width = segments[1].1 - left;
        let marker = (segments[0].1 - left) / width;
        let crossing = drawing
            .0
            .iter()
            .find_map(|mark| match mark {
                Mark::Line {
                    from,
                    to,
                    width: 1.0,
                    color: [125, 141, 163],
                } if from[0] == to[0] => Some(from[0]),
                _ => None,
            })
            .unwrap();
        let crossing = (crossing - left) / width;
        assert!((marker - if reversed { 7.0 / 8.0 } else { 1.0 / 8.0 }).abs() < 1e-4);
        assert!((crossing - if reversed { 5.0 / 8.0 } else { 3.0 / 8.0 }).abs() < 1e-4);
        assert_eq!(
            drawing
                .0
                .iter()
                .filter(|mark| matches!(mark,
                    Mark::Fill(rect, [8, 119, 122]) if (rect.width - 3.2).abs() < 0.001
                ))
                .count(),
            1
        );
        assert_eq!(
            drawing
                .0
                .iter()
                .filter(|mark| matches!(mark,
                    Mark::Text { text, .. } if text.starts_with("2026-02-")
                ))
                .count(),
            3
        );
        [left, left + width]
    };
    let bounds = check_window(block, false);
    let mut reversed = block.clone();
    reversed.appearance.chart.category_axis.reverse = true;
    check_window(&reversed, true);
    let mut area = block.clone();
    if let ReportContent::DataChart { style, .. } = &mut area.content {
        *style = ReportChart::Area;
    }
    let area = data.block(&area);
    let edges: Vec<_> = area
        .0
        .iter()
        .filter_map(|mark| match mark {
            Mark::Polygon { points, .. } => Some(points.iter().map(|point| point[0])),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(edges.iter().any(|x| (x - bounds[0]).abs() < 0.01));
    assert!(edges.iter().any(|x| (x - bounds[1]).abs() < 0.01));
    assert!(
        edges
            .iter()
            .all(|x| (bounds[0] - 0.01..=bounds[1] + 0.01).contains(x))
    );

    session
        .execute(Command::SaveReport {
            index: None,
            report: report.clone(),
        })
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("dated.jplan");
    save_native(&project, session.plan()).unwrap();
    assert_eq!(open_native(&project).unwrap().reports, [report.clone()]);
    let layout = dir.path().join("dated.pcreport");
    save_layout(&layout, &ReportLayout::from_plan(&report, session.plan())).unwrap();
    let (copy, missing) = open_layout(&layout).unwrap().instantiate(session.plan());
    assert_eq!(missing, 0);
    assert_eq!(copy.pages, report.pages);

    session
        .execute(Command::SetCustomFieldValue {
            row: 7,
            field,
            value: None,
        })
        .unwrap();
    let data = ReportData::new(session.plan(), session.schedule());
    let labels = dashboard_text(&data, &report.pages[0].blocks[0]);
    assert!(labels.iter().any(|label| label == "Omitted 1 undated row"));
}

#[test]
fn chart_crossings_and_category_order_survive_the_report_layout() {
    use jacaplan_core::report::{
        ReportAxisCrossing, ReportChart, ReportContent, ReportField, ReportTemplate, ReportTickMark,
    };
    use jacaplan_formats::report_layout::{ReportLayout, open_layout, save_layout};
    use reports::design::{Mark, ReportData};
    use std::num::NonZeroU16;

    let mut session = sample();
    let mut report = ReportTemplate::Chart.create("Crossing review".into());
    let block = &mut report.pages[0].blocks[0];
    let ReportContent::DataChart { fields, style, .. } = &mut block.content else {
        panic!("Chart template");
    };
    *fields = vec![ReportField::Duration];
    *style = ReportChart::Column;
    let chart = &mut block.appearance.chart;
    chart.value_axis.minimum = Some((-50.0).try_into().unwrap());
    chart.value_axis.maximum = Some(50.0.try_into().unwrap());
    chart.value_axis.major_unit = Some(25.0.try_into().unwrap());
    chart.value_axis.category_crossing = ReportAxisCrossing::At(25.0.try_into().unwrap());
    chart.category_axis.value_crossing = ReportAxisCrossing::At(NonZeroU16::new(2).unwrap());
    chart.category_axis.label_interval = NonZeroU16::new(2).unwrap();
    chart.category_axis.ticks = ReportTickMark::Outside;
    chart.category_axis.reverse = true;

    let data = ReportData::new(session.plan(), session.schedule());
    let drawing = data.block(block);
    let mut crossings = drawing.0.iter().filter_map(|mark| match mark {
        Mark::Line {
            from,
            to,
            width: 1.0,
            color: [125, 141, 163],
        } => Some((*from, *to)),
        _ => None,
    });
    let (across, down) = (crossings.next().unwrap(), crossings.next().unwrap());
    assert_eq!(crossings.next(), None);
    let ([left, y], [right, _]) = across;
    let ([x, top], [_, bottom]) = down;
    assert!((x - (left + right) * 0.5).abs() < 0.01);
    assert!((y - (top + (bottom - top) * 0.25)).abs() < 0.01);

    let label_positions = |block: &jacaplan_core::report::ReportBlock| {
        data.block(block)
            .0
            .into_iter()
            .filter_map(|mark| match mark {
                Mark::Text { x, text, .. }
                    if matches!(
                        text.as_str(),
                        "Hardware" | "Field readiness" | "Release to field"
                    ) =>
                {
                    Some((text, x))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let labels = label_positions(block);
    assert_eq!(labels.len(), 2);
    assert_eq!(
        (labels[0].0.as_str(), labels[1].0.as_str()),
        ("Release to field", "Hardware")
    );
    assert!(labels[0].1 < labels[1].1);

    let mut dense = block.clone();
    dense.appearance.chart.category_axis.label_interval = NonZeroU16::MIN;
    let drawing = data.block(&dense);
    let bounds = |expected| {
        drawing
            .0
            .iter()
            .find_map(|mark| match mark {
                Mark::Text {
                    x,
                    top,
                    width,
                    size,
                    text,
                    ..
                } if text == expected => Some([*x, *top, x + width, top + size]),
                _ => None,
            })
            .unwrap()
    };
    let [left, top, right, bottom] = bounds("Field readiness");
    let [value_left, value_top, value_right, value_bottom] = bounds("25");
    assert!(
        right <= value_left || value_right <= left || bottom <= value_top || value_bottom <= top
    );

    block.appearance.chart.data_table = true;
    let labels = label_positions(block);
    assert_eq!(
        labels
            .iter()
            .map(|label| label.0.as_str())
            .collect::<Vec<_>>(),
        ["Release to field", "Field readiness", "Hardware"]
    );
    assert!(labels.windows(2).all(|pair| pair[0].1 < pair[1].1));

    let mut projected = block.clone();
    if let ReportContent::DataChart { style, .. } = &mut projected.content {
        *style = ReportChart::Column3d;
    }
    let floor = |block: &jacaplan_core::report::ReportBlock| {
        data.block(block)
            .0
            .into_iter()
            .find_map(|mark| match mark {
                Mark::Polygon {
                    points,
                    fill: Some([232, 239, 243]),
                    ..
                } => points
                    .into_iter()
                    .map(|point| point[1])
                    .max_by(f32::total_cmp),
                _ => None,
            })
            .unwrap()
    };
    let custom = floor(&projected);
    projected.appearance.chart.value_axis.category_crossing = ReportAxisCrossing::Automatic;
    assert!(custom < floor(&projected) - 10.0);

    session
        .execute(Command::SaveReport {
            index: None,
            report: report.clone(),
        })
        .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let native = directory.path().join("crossing.jplan");
    save_native(&native, session.plan()).unwrap();
    assert_eq!(open_native(&native).unwrap().reports, [report.clone()]);
    let layout = directory.path().join("crossing.pcreport");
    save_layout(&layout, &ReportLayout::from_plan(&report, session.plan())).unwrap();
    let (reopened, missing) = open_layout(&layout).unwrap().instantiate(session.plan());
    assert_eq!(missing, 0);
    assert_eq!(reopened.pages, report.pages);
}

#[test]
fn projected_charts_render_depth_while_retaining_source_values() {
    use jacaplan_core::{
        CustomValue, FieldDefinition, FieldKind, FieldScope,
        report::{
            ReportChart, ReportChartFill, ReportChartTitleKind, ReportContent, ReportField,
            ReportGradient, ReportPage, ReportPointKey, ReportSeriesKey, ReportSeriesPaint,
            ReportTemplate,
        },
    };
    use jacaplan_formats::report_layout::{ReportLayout, open_layout, save_layout};
    use reports::design::{FillPath, Mark, ReportData, ReportPaint};

    let mut session = sample();
    let mut measures = Vec::new();
    for (name, values) in [
        ("Planned units", [11, 23, 7]),
        ("Completed units", [19, -4, 10]),
    ] {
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
        for (row, value) in [1, 4, 7].into_iter().zip(values) {
            session
                .execute(Command::SetCustomFieldValue {
                    field,
                    row,
                    value: Some(CustomValue::Number(value.to_string())),
                })
                .unwrap();
        }
        measures.push(ReportField::Custom(field));
    }
    let mut report = ReportTemplate::Chart.create("Projected trend charts".into());
    let mut template = report.pages.remove(0).blocks.remove(0);
    let ReportContent::DataChart { fields, .. } = &mut template.content else {
        unreachable!()
    };
    *fields = measures.clone();
    let planned = ReportSeriesKey::Field(measures[0]);
    template.appearance.set_series_paint(
        planned,
        ReportSeriesPaint {
            fill: ReportChartFill::Gradient(ReportGradient::between(
                [10, 30, 100],
                [90, 150, 200],
                30,
            )),
            ..Default::default()
        },
    );
    template.appearance.chart.data_table = true;
    template.appearance.axis_titles.depth.text = "Measure".into();
    let data = ReportData::new(session.plan(), session.schedule());
    for kind in [
        ReportChart::Line3d,
        ReportChart::Area3d,
        ReportChart::StackedArea3d,
        ReportChart::PercentStackedArea3d,
    ] {
        let mut block = template.clone();
        let ReportContent::DataChart { style, .. } = &mut block.content else {
            unreachable!()
        };
        *style = kind;
        let plot = data.block(&block);
        assert_eq!(
            plot.chart_titles()
                .iter()
                .any(|title| title.kind == ReportChartTitleKind::DepthAxis),
            kind.has_depth_axis()
        );
        let faces = plot
            .0
            .iter()
            .filter(|mark| {
                matches!(
                    mark,
                    Mark::Painted {
                        paint: ReportPaint::Gradient(_),
                        ..
                    }
                )
            })
            .count();
        assert!(faces >= 2, "{kind:?} draws projected gradient faces");
        if kind.area() {
            assert!(plot.0.iter().any(|mark| matches!(mark, Mark::Painted {
                path: FillPath::Slice(strip), paint: ReportPaint::Gradient(_)
            } if strip.len() >= 3)));
        }
        let source_text = dashboard_text(&data, &block);
        for value in ["11", "23", "7", "19", "-4", "10"] {
            assert!(
                source_text.iter().any(|label| label == value),
                "{kind:?}: {source_text:?}"
            );
        }
        if kind.normalized() {
            assert!(source_text.iter().any(|label| label == "100%"));
        }
        if kind.has_depth_axis() {
            let point = |drawing: &reports::design::Drawing| {
                drawing
                    .chart_points()
                    .iter()
                    .find(|point| {
                        point.key.series == planned
                            && point.key.point == ReportPointKey::Task(TaskId(4))
                    })
                    .unwrap()
                    .paths[0][0]
            };
            block.appearance.chart.depth.reverse_series = true;
            let reversed = data.block(&block);
            assert!(point(&reversed)[1] < point(&plot)[1]);
        }
        report.pages.push(ReportPage {
            blocks: vec![block],
        });
    }

    let mut pie = template;
    let ReportContent::DataChart { style, .. } = &mut pie.content else {
        unreachable!()
    };
    *style = ReportChart::Pie3d;
    let wall_height = |drawing: &reports::design::Drawing| {
        drawing
            .chart_points()
            .iter()
            .flat_map(|point| &point.paths[1..])
            .map(|wall| {
                let first = wall.first().unwrap();
                let last = wall.last().unwrap();
                assert_eq!(first[0], last[0]);
                last[1] - first[1]
            })
            .max_by(f32::total_cmp)
            .unwrap()
    };
    pie.appearance.chart.depth.depth_percent = 25;
    let shallow = data.block(&pie);
    assert_eq!(shallow.chart_points().len(), 3);
    assert!(
        shallow
            .chart_points()
            .iter()
            .all(|point| point.key.series == planned)
    );
    pie.appearance.chart.depth.depth_percent = 200;
    let deep = data.block(&pie);
    assert!(wall_height(&deep) > wall_height(&shallow) * 3.0);
    assert!(
        deep.chart_titles()
            .iter()
            .all(|title| title.kind != ReportChartTitleKind::DepthAxis)
    );
    report.pages.push(ReportPage { blocks: vec![pie] });

    let mut time = ReportTemplate::CashFlow
        .create("3-D forecast".into())
        .pages
        .remove(0)
        .blocks
        .remove(0);
    let ReportContent::TimeChart { chart } = &mut time.content else {
        unreachable!()
    };
    chart.style = ReportChart::Line3d;
    chart.through = NaiveDate::from_ymd_opt(2026, 12, 31);
    assert!(chart.valid());
    assert!(
        data.block(&time)
            .chart_points()
            .iter()
            .any(|point| matches!(point.key.point, ReportPointKey::Period { .. }))
    );
    report.pages.push(ReportPage { blocks: vec![time] });
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("projected.pcreport");
    save_layout(&file, &ReportLayout::from_plan(&report, session.plan())).unwrap();
    let (copy, missing) = open_layout(&file).unwrap().instantiate(session.plan());
    assert_eq!(missing, 0);
    assert_eq!(copy, report);
    session
        .execute(Command::SaveReport {
            index: None,
            report: report.clone(),
        })
        .unwrap();
    let native = temp.path().join("projected.jplan");
    save_native(&native, session.plan()).unwrap();
    assert_eq!(open_native(&native).unwrap().reports, [report]);
}

#[test]
fn logarithmic_reports_keep_nonpositive_values_in_the_source_table() {
    use jacaplan_core::{
        CustomValue, FieldDefinition, FieldKind, FieldScope,
        report::{ReportAccent, ReportChart, ReportContent, ReportField, ReportTemplate},
    };
    use jacaplan_formats::report_layout::{ReportLayout, open_layout, save_layout};
    use reports::design::{Mark, ReportData};

    let mut session = sample();
    let field = session
        .plan()
        .available_custom_field(FieldScope::Task, FieldKind::Number)
        .unwrap();
    session
        .execute(Command::SaveCustomField {
            field,
            definition: Some(FieldDefinition {
                name: "Phase count".into(),
                ..Default::default()
            }),
        })
        .unwrap();
    for (row, value) in [(1, "1"), (4, "-2"), (7, "1000")] {
        session
            .execute(Command::SetCustomFieldValue {
                row,
                field,
                value: Some(CustomValue::Number(value.into())),
            })
            .unwrap();
    }

    let mut report = ReportTemplate::Chart.create("Logarithmic phase counts".into());
    let block = &mut report.pages[0].blocks[0];
    block.accent = ReportAccent::Teal;
    let ReportContent::DataChart { fields, style, .. } = &mut block.content else {
        panic!("Chart template");
    };
    *fields = vec![ReportField::Custom(field)];
    *style = ReportChart::Area;
    block.appearance.chart.value_axis.log_base = Some(10.0.try_into().unwrap());
    block.appearance.chart.data_table = true;
    let data = ReportData::new(session.plan(), session.schedule());
    let labels = dashboard_text(&data, block);
    assert!(
        labels
            .iter()
            .any(|label| label == "Log base 10 · Nonpositive values omitted")
    );
    assert!(labels.iter().any(|label| label == "-2"));
    assert!(labels.iter().any(|label| label == "1000"));
    let drawing = data.block(block);
    assert!(
        !drawing
            .0
            .iter()
            .any(|mark| matches!(mark, Mark::Polygon { .. } | Mark::Line { width: 1.3, .. }))
    );

    if let ReportContent::DataChart { style, .. } = &mut block.content {
        *style = ReportChart::ClusteredColumn3d;
    }
    let drawing = data.block(block);
    assert_eq!(
        drawing
            .0
            .iter()
            .filter(|mark| matches!(
                mark,
                Mark::Polygon {
                    fill: Some([8, 119, 122]),
                    ..
                }
            ))
            .count(),
        2
    );

    session
        .execute(Command::SaveReport {
            index: None,
            report: report.clone(),
        })
        .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let native = temp.path().join("log.jplan");
    save_native(&native, session.plan()).unwrap();
    assert_eq!(open_native(&native).unwrap().reports, [report.clone()]);
    let layout = temp.path().join("log.pcreport");
    save_layout(&layout, &ReportLayout::from_plan(&report, session.plan())).unwrap();
    let (rebound, missing) = open_layout(&layout).unwrap().instantiate(session.plan());
    assert_eq!(missing, 0);
    assert_eq!(rebound.pages, report.pages);
}

#[test]
fn percentage_charts_plot_shares_and_keep_source_values_in_the_table() {
    use jacaplan_core::{
        CustomValue, FieldDefinition, FieldKind, FieldScope,
        report::{
            ReportAxisUnits, ReportChart, ReportChartDepth, ReportContent, ReportField,
            ReportTemplate, ReportValueAxis,
        },
    };
    use reports::design::ReportData;

    let mut session = sample();
    let mut fields = Vec::new();
    for (name, values) in [("Delivered", [30, 30, -30]), ("Remaining", [70, -20, -70])] {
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
        for (row, value) in [1, 4, 7].into_iter().zip(values) {
            session
                .execute(Command::SetCustomFieldValue {
                    field,
                    row,
                    value: Some(CustomValue::Number(value.to_string())),
                })
                .unwrap();
        }
        fields.push(ReportField::Custom(field));
    }

    let mut report = ReportTemplate::Chart.create("Share review".into());
    let block = &mut report.pages[0].blocks[0];
    let ReportContent::DataChart {
        fields: selected, ..
    } = &mut block.content
    else {
        panic!("Chart template");
    };
    *selected = fields.clone();
    let chart = &mut block.appearance.chart;
    chart.data_table = true;
    chart.data_labels = true;
    chart.value_axis = ReportValueAxis {
        minimum: Some(400.0.try_into().unwrap()),
        maximum: Some(500.0.try_into().unwrap()),
        major_unit: Some(100.0.try_into().unwrap()),
        display_units: ReportAxisUnits::Thousands,
        ..Default::default()
    };
    chart.share_axis.major_unit = Some(100.0.try_into().unwrap());
    chart.depth = ReportChartDepth {
        rotation: -12,
        elevation: 24,
        depth_percent: 140,
        reverse_series: true,
    };
    let data = ReportData::new(session.plan(), session.schedule());
    for style in [
        ReportChart::PercentStackedBar,
        ReportChart::PercentStackedColumn,
        ReportChart::PercentStackedLine,
        ReportChart::PercentStackedArea,
        ReportChart::PercentStackedBar3d,
        ReportChart::PercentStackedColumn3d,
    ] {
        if let ReportContent::DataChart { style: current, .. } = &mut block.content {
            *current = style;
        }
        let labels = dashboard_text(&data, block);
        for expected in ["100%", "-100%", "30%", "30", "-20", "70"] {
            assert!(
                labels.iter().any(|label| label == expected),
                "{style:?}: missing {expected}: {labels:?}"
            );
        }
        assert!(!labels.iter().any(|label| label == "0.4k"));
    }
    session
        .execute(Command::SaveReport {
            index: None,
            report: report.clone(),
        })
        .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let native = temp.path().join("shares.jplan");
    save_native(&native, session.plan()).unwrap();
    assert_eq!(open_native(&native).unwrap().reports, [report.clone()]);
    use jacaplan_formats::report_layout::{self, ReportLayout};
    let layout_file = temp.path().join("shares.pcreport");
    report_layout::save_layout(
        &layout_file,
        &ReportLayout::from_plan(&report, session.plan()),
    )
    .unwrap();
    let (copy, missing) = report_layout::open_layout(&layout_file)
        .unwrap()
        .instantiate(session.plan());
    assert_eq!(copy.pages, report.pages);
    assert_eq!(missing, 0);

    let ReportField::Custom(delivered) = fields[0] else {
        unreachable!()
    };
    session
        .execute(Command::SetCustomFieldValue {
            field: delivered,
            row: 1,
            value: Some(CustomValue::Number("10".into())),
        })
        .unwrap();
    let live = ReportData::new(session.plan(), session.schedule());
    let labels = dashboard_text(&live, &session.plan().reports[0].pages[0].blocks[0]);
    assert!(labels.iter().any(|label| label == "12.5%"));
}

#[test]
fn horizontal_chart_table_retains_categories_and_formats_borders_and_keys() {
    use jacaplan_core::report::{ReportChart, ReportContent, ReportTemplate, ReportValueAxis};
    use reports::design::{Mark, ReportData};

    let session = sample();
    let mut report = ReportTemplate::Chart.create("Work review".into());
    let block = &mut report.pages[0].blocks[0];
    let ReportContent::DataChart { style, .. } = &mut block.content else {
        panic!("work chart");
    };
    *style = ReportChart::Bar;
    block.appearance.chart.legend = false;
    block.appearance.chart.data_table = true;
    block.appearance.chart.value_axis = ReportValueAxis {
        minimum: Some(5.0.try_into().unwrap()),
        maximum: Some(15.0.try_into().unwrap()),
        major_unit: Some(5.0.try_into().unwrap()),
        decimals: Some(1),
        ..Default::default()
    };
    let data = ReportData::new(session.plan(), session.schedule());
    let bordered = data.block(block);
    let format = &mut block.appearance.chart.table_format;
    format.legend_keys = false;
    format.horizontal_borders = false;
    format.vertical_borders = false;
    format.outline = false;
    let plain = data.block(block);
    for drawing in [&bordered, &plain] {
        assert_eq!(
            drawing
                .0
                .iter()
                .filter(|mark| matches!(mark, Mark::Text { text, .. } if text == "Hardware"))
                .count(),
            2
        );
        assert!(drawing.0.iter().any(|mark| matches!(
            mark, Mark::Text { text, .. } if text == "Actual work"
        )));
        for text in ["5.0", "10.0", "15.0", "0"] {
            assert!(drawing.0.iter().any(|mark| matches!(
                mark, Mark::Text { text: label, .. } if label == text
            )));
        }
    }
    let line_count = |drawing: &reports::design::Drawing| {
        drawing
            .0
            .iter()
            .filter(|mark| matches!(mark, Mark::Line { .. }))
            .count()
    };
    let keys = |drawing: &reports::design::Drawing| {
        drawing
            .0
            .iter()
            .filter(|mark| {
                matches!(
                    mark, Mark::Fill(rect, _) if rect.width == 6.0 && rect.height == 6.0
                )
            })
            .count()
    };
    assert_eq!(line_count(&bordered) - line_count(&plain), 10);
    assert_eq!(keys(&bordered), 3);
    assert_eq!(keys(&plain), 0);
}
