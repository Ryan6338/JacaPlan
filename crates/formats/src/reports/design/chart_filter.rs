use super::{PageGeometry, ReportData, block_inner, charts, time};
use jacaplan_core::report::{
    ReportBlock, ReportChartCategoryKey, ReportContent, ReportPageSetup, ReportPointKey,
    ReportSeriesKey,
};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub struct ChartFilterOptions {
    pub series: Vec<(ReportSeriesKey, String)>,
    pub categories: Vec<(ReportChartCategoryKey, String)>,
}

impl ReportData<'_> {
    /// Return all available entries, including entries hidden by chart filters.
    pub fn chart_filter_options(
        &self,
        block: &ReportBlock,
        setup: ReportPageSetup,
    ) -> ChartFilterOptions {
        let mut options = match &block.content {
            ReportContent::Chart { series, .. } => ChartFilterOptions {
                series: vec![(ReportSeriesKey::Summary(*series), series.label().into())],
                categories: self
                    .summary_points(*series)
                    .into_iter()
                    .map(|(label, _, key)| {
                        (ReportChartCategoryKey::preset(*series, key), label.into())
                    })
                    .collect(),
            },
            ReportContent::DataChart {
                source,
                category,
                fields,
                query,
                style,
                aggregation,
            } => {
                let data = charts::ChartData {
                    source: *source,
                    category: *category,
                    fields,
                    query,
                    style: *style,
                    aggregation: *aggregation,
                    appearance: &block.appearance,
                };
                let (points, _, _) = self.data_points(data, &[], usize::MAX);
                ChartFilterOptions {
                    series: fields
                        .iter()
                        .map(|&field| (ReportSeriesKey::Field(field), field.name(self.plan).into()))
                        .collect(),
                    categories: point_categories(points),
                }
            }
            ReportContent::TimeChart { chart } => {
                let mut body = block_inner(PageGeometry::new(setup).block_rect(block.bounds));
                body.height -=
                    charts::titles::heading_space(&block.title, block.appearance.chart_heading);
                self.time_series(chart, time::chart_limit(chart.style, body))
                    .map(|series| ChartFilterOptions {
                        series: series.keys.into_iter().zip(series.legend).collect(),
                        categories: point_categories(series.points),
                    })
                    .unwrap_or_default()
            }
            _ => ChartFilterOptions::default(),
        };
        let mut counts = HashMap::new();
        for (_, label) in &options.categories {
            *counts.entry(label.as_str()).or_insert(0) += 1;
        }
        let duplicates: HashSet<_> = counts
            .into_iter()
            .filter(|&(_, count)| count > 1)
            .map(|(label, _)| label.to_owned())
            .collect();
        for (key, label) in &mut options.categories {
            if duplicates.contains(label) {
                match key {
                    ReportChartCategoryKey::Point(ReportPointKey::Task(id)) => {
                        label.push_str(&format!(" · Task {id}"));
                    }
                    ReportChartCategoryKey::Point(ReportPointKey::Resource(id)) => {
                        label.push_str(&format!(" · Resource {id}"));
                    }
                    _ => {}
                }
            }
        }
        options
    }
}

fn point_categories(points: Vec<charts::Point>) -> Vec<(ReportChartCategoryKey, String)> {
    points
        .into_iter()
        .filter_map(|point| Some((ReportChartCategoryKey::Point(point.key?), point.label)))
        .collect()
}
