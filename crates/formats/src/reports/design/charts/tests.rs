use super::*;
use jacaplan_core::report::{ReportAxisNumber, ReportAxisUnits, ReportChartTableFormat};

fn number(x: f64) -> Option<ReportAxisNumber> {
    Some(ReportAxisNumber::try_from(x).unwrap())
}

#[test]
fn fixed_reversed_scale_has_independent_tick_and_label_units() {
    let axis = ReportValueAxis {
        minimum: number(-4000.),
        maximum: number(8000.),
        major_unit: number(4000.),
        minor_ticks: ReportTickMark::Outside,
        minor_unit: number(2000.),
        reverse: true,
        display_units: ReportAxisUnits::Thousands,
        decimals: Some(1),
        ..Default::default()
    };
    let scale = Scale::for_axis(-9000., 9000., 6, axis);
    assert_eq!(
        scale.ticks(6).collect::<Vec<_>>(),
        [-4000., 0., 4000., 8000.]
    );
    assert_eq!(
        scale.minor_ticks(axis, 6, 12).collect::<Vec<_>>(),
        [-2000., 2000., 6000.]
    );
    assert_eq!(scale.label(4000., axis), "4.0k");
    assert_eq!(scale.position(8000.), 0.);
    assert_eq!(scale.position(-4000.), 1.);
    assert_eq!(
        scale.clip_segment(14000., -10000.),
        Some([(0.25, 8000.), (0.75, -4000.)])
    );
    assert_eq!(scale.clip_segment(8100., 8200.), None);
}

#[test]
fn adaptive_ticks_bound_the_domain_and_limit_label_count() {
    for (low, high) in [
        (-24., 1.1),
        (0., 0.),
        (0.000002, 0.0000032),
        (-3e160, 9e160),
    ] {
        let scale = Scale::cover(low, high, 5);
        assert!(scale.contains(low) && scale.contains(high));
        let values: Vec<_> = scale.ticks(5).collect();
        assert!((2..=6).contains(&values.len()));
        assert!(values.windows(2).all(|w| w[0] < w[1]));
        assert!(values.iter().all(|&v| v.is_finite() && scale.contains(v)));
    }
}

#[test]
fn tiny_manual_interval_is_decimated_on_wide_axes() {
    let axis = ReportValueAxis {
        major_unit: number(1e-12),
        ..Default::default()
    };
    let scale = Scale::for_axis(0., 8e10, 4, axis);
    let ticks: Vec<_> = scale.ticks(4).collect();
    assert!((2..=5).contains(&ticks.len()));
    assert!(ticks[1] >= 1e10);
}

#[test]
fn logarithmic_clip_interpolates_in_display_space() {
    let axis = ReportValueAxis {
        minimum: number(2.),
        maximum: number(32.),
        log_base: number(2.),
        ..Default::default()
    };
    let scale = Scale::for_plot(-4., 75., 5, axis, Some([2., 64.]));
    assert!((scale.position(8.) - 0.5).abs() < 1e-6);
    assert_eq!(scale.clip_segment(0., 8.), None);
    let [start, end] = scale.clip_segment(1., 64.).unwrap();
    assert_eq!([start.1, end.1], [2., 32.]);
    assert!((start.0 - 1. / 6.).abs() < 1e-6);
    assert!((end.0 - 5. / 6.).abs() < 1e-6);
}

#[test]
fn stacked_columns_diverge_while_trends_accumulate_across_gaps() {
    let values = [Some(7.), Some(-3.), None, Some(5.), Some(-4.)];
    let ends = |kind| {
        stack::bands(&values, kind)
            .into_iter()
            .map(|b| b.map(|v| v.tip))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        ends(ReportChart::StackedColumn),
        [Some(7.), Some(-3.), None, Some(12.), Some(-7.)]
    );
    assert_eq!(
        ends(ReportChart::StackedLine),
        [Some(7.), Some(4.), None, Some(9.), Some(5.)]
    );
    assert_eq!(ends(ReportChart::Area), values);
}

#[test]
fn percentage_normalization_handles_large_magnitudes_and_zero_rows() {
    let style = ReportChart::PercentStackedColumn;
    let row = stack::bands(&[Some(f64::MAX), Some(-f64::MAX), None], style);
    assert_eq!(row[0].unwrap().contribution, 50.);
    assert_eq!(row[1].unwrap().tip, -50.);
    assert!(row[2].is_none());
    let zero = stack::bands(&[Some(0.)], style);
    assert_eq!(zero[0].unwrap().tip, 0.);
}

#[test]
fn log_summary_accumulates_across_plot_groups() {
    let mut log = stack::LogData::default();
    for v in [0., 18., 3., -6., 9.] {
        let points = [Point::named("Team", vec![Some(v)])];
        log.add(&stack::rows(&points, ReportChart::Column));
    }
    assert_eq!(log.positive, Some([3., 18.]));
    assert!(log.caption(2.).contains("Nonpositive"));
    assert!(
        stack::LogData::default()
            .caption(2.)
            .contains("No positive")
    );
}

fn sections(points: &[Point], index: usize, scale: Scale) -> Vec<([f32; 2], [[f64; 2]; 2])> {
    let layout = CategoryGeometry::new(points, Default::default());
    let rows = stack::rows(points, ReportChart::StackedArea);
    let mut result = Vec::new();
    area::band_sections(&rows, index, &layout, &scale, 20., 100., |x, edges| {
        result.push((x, edges))
    });
    result
}

#[test]
fn area_keeps_one_category_but_does_not_bridge_a_missing_value() {
    let scale = Scale::cover(0., 10., 5);
    let points = [
        Point::named("July", vec![Some(8.)]),
        Point::named("August", vec![None]),
        Point::named("September", vec![Some(6.)]),
    ];
    let single = sections(&points[..1], 0, scale);
    assert_eq!(single.len(), 1);
    assert_eq!(single[0].1, [[0., 8.]; 2]);
    assert!(single[0].0[0] < 70. && single[0].0[1] > 70.);
    assert!(sections(&points, 0, scale).is_empty());
}

#[test]
fn stacked_area_splits_at_crossings_and_clip_edges() {
    let scale = Scale::cover(0., 10., 5);
    let points = [
        Point::named("Start", vec![Some(5.), Some(-10.)]),
        Point::named("End", vec![Some(5.), Some(10.)]),
    ];
    let parts = sections(&points, 1, scale);
    assert_eq!(parts.len(), 4);
    assert_eq!(parts[0].1, [[5., 0.]; 2]);
    assert_eq!(parts[1].1[1], [5., 5.]);
    assert_eq!(parts[3].1, [[5., 10.]; 2]);
    assert!(parts.windows(2).all(|p| p[0].0[1] == p[1].0[0]));
}

fn frame(width: f32, height: f32) -> BoxRect {
    BoxRect {
        x: 10.,
        y: 4.,
        width,
        height,
    }
}

#[test]
fn data_grid_reserves_a_stub_and_declines_crowded_plots() {
    let points = vec![Point::named("Work", vec![Some(2.), Some(1.)]); 6];
    let layout = |w, h| {
        table::Layout::for_chart(
            frame(w, h),
            &points,
            &["Budget", "Work"],
            ReportChartTableFormat::default(),
        )
    };
    let fit = layout(460., 220.).unwrap();
    assert!(fit.stub > 0. && fit.height > 0.);
    assert!(layout(110., 220.).is_none());
    assert!(layout(460., 70.).is_none());
}

#[test]
fn combination_chart_keeps_same_axis_series_distinct_and_draws_each_once() {
    let spec = |unit, secondary| ResolvedComboSeries {
        style: ReportChart::Column,
        secondary,
        unit,
    };
    let specs = [spec("days", false), spec("hours", false), spec("%", true)];
    assert_eq!(
        combo::axis_caption(&specs),
        "Left: days, hours  ·  Right: %"
    );
    assert_eq!(
        combo::legend_name("Done", Some(&specs), 2),
        "Done (right axis)"
    );
    let keys = [1, 2, 3].map(|n| ReportSeriesKey::Task(jacaplan_core::TaskId(n)));
    let points = [Point::named("Phase", vec![Some(2.), Some(8.), Some(20.)])
        .with_key(ReportPointKey::Summary(0))];
    let mut out = Drawing::default();
    cartesian_chart(
        &mut out,
        frame(400., 260.),
        CartesianChart {
            points: &points,
            colors: &[[12, 34, 56]; 3],
            formats: &[ReportSeriesFormat::default(); 3],
            names: &["Days", "Effort", "Done"],
            keys: &keys,
            percentage_source: false,
            style: ReportChart::Combination,
            elements: Default::default(),
            axis_titles: &Default::default(),
            combo: Some(&specs),
        },
    );
    assert_eq!(out.chart_points().len(), 3);
}

#[test]
fn doughnut_filter_removes_the_same_category_from_each_ring() {
    let mut appearance = ReportAppearance::default();
    let keys = [1, 2].map(|n| ReportSeriesKey::Task(jacaplan_core::TaskId(n)));
    let points = [0, 1, 2].map(|i| {
        Point::named(format!("Week {i}"), vec![Some(2.), Some(3.)])
            .with_key(ReportPointKey::Summary(i))
    });
    appearance
        .chart_filter
        .hidden_categories
        .insert(ReportChartCategoryKey::Point(ReportPointKey::Summary(1)));
    let mut out = Drawing::default();
    slices::draw(
        &mut out,
        frame(420., 215.),
        &points,
        &[(keys[0], "Plan", 0), (keys[1], "Actual", 1)],
        [25, 50, 75],
        ReportChart::Doughnut,
        &appearance,
    );
    let visible = out.chart_points();
    assert_eq!(visible.len(), 4);
    assert!(visible.iter().all(|p| !p.caption.contains("Week 1")));
}
