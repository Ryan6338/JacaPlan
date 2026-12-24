use super::{ReportAppearance, ReportChartPointKey, ReportMarker, ReportSeriesFormat};
use serde::{Deserialize, Serialize};

pub type ReportPointFill = super::ReportChartFill;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportPointOutline {
    pub color: [u8; 3],
    /// Width in tenths of a point.
    pub width: u8,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportPointFormat {
    #[serde(skip_serializing_if = "ReportPointFill::is_inherited")]
    pub fill: ReportPointFill,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outline: Option<ReportPointOutline>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_outline: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marker: Option<ReportMarker>,
    /// Diameter in tenths of a point.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marker_size: Option<u8>,
}

impl ReportPointFormat {
    pub fn fill_color(&self, series_color: [u8; 3]) -> Option<[u8; 3]> {
        self.fill.representative_color(series_color)
    }

    fn valid(&self) -> bool {
        self.fill.valid()
            && (!self.hide_outline || self.outline.is_none())
            && self
                .outline
                .is_none_or(|outline| ReportSeriesFormat::LINE_WIDTHS.contains(&outline.width))
            && self
                .marker_size
                .is_none_or(|size| ReportSeriesFormat::MARKER_SIZES.contains(&size))
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportPointStyle {
    pub key: ReportChartPointKey,
    pub format: ReportPointFormat,
}

impl ReportAppearance {
    pub fn point_format(&self, key: &ReportChartPointKey) -> ReportPointFormat {
        self.point_styles
            .iter()
            .find(|style| &style.key == key)
            .map_or_else(ReportPointFormat::default, |style| style.format.clone())
    }

    pub fn set_point_format(&mut self, key: ReportChartPointKey, format: ReportPointFormat) {
        let index = self.point_styles.iter().position(|style| style.key == key);
        match (index, format == ReportPointFormat::default()) {
            (Some(index), true) => {
                self.point_styles.remove(index);
            }
            (Some(index), false) => self.point_styles[index].format = format,
            (None, false) => self.point_styles.push(ReportPointStyle { key, format }),
            (None, true) => {}
        }
    }
}

pub(super) fn valid(styles: &[ReportPointStyle]) -> bool {
    styles.iter().enumerate().all(|(index, style)| {
        style.format != ReportPointFormat::default()
            && style.format.valid()
            && styles[..index]
                .iter()
                .all(|previous| previous.key != style.key)
    })
}
