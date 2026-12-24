use super::{ReportPointKey, ReportSeries, ReportSeriesKey};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportChartCategoryKey {
    Point(ReportPointKey),
    Summary { series: ReportSeries, index: u8 },
}

impl ReportChartCategoryKey {
    pub fn preset(series: ReportSeries, point: ReportPointKey) -> Self {
        match point {
            ReportPointKey::Summary(index) => Self::Summary { series, index },
            point => Self::Point(point),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportChartFilter {
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub hidden_series: BTreeSet<ReportSeriesKey>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub hidden_categories: BTreeSet<ReportChartCategoryKey>,
}

impl ReportChartFilter {
    pub fn is_empty(&self) -> bool {
        self.hidden_series.is_empty() && self.hidden_categories.is_empty()
    }
}
