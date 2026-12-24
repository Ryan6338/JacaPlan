use super::{ReportAppearance, ReportChartFill, ReportPointOutline, ReportSeriesKey};
use serde::{Deserialize, Serialize};

report_options!(
    #[derive(Default)]
    ReportChartPalette {
        #[default]
        ReportAccent => "Report accent",
        Cool => "Cool",
        Warm => "Warm",
        Monochrome => "Monochrome",
    }
);

impl ReportChartPalette {
    pub(super) fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

report_options!(
    #[derive(Default)]
    ReportSliceColors {
        #[default]
        Category => "By category",
        Series => "By series",
    }
);

impl ReportSliceColors {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportSliceFormat {
    pub first_angle: u16,
    pub hole_percent: u8,
    #[serde(skip_serializing_if = "ReportSliceColors::is_default")]
    pub colors: ReportSliceColors,
}

impl Default for ReportSliceFormat {
    fn default() -> Self {
        Self {
            first_angle: 0,
            hole_percent: 54,
            colors: ReportSliceColors::default(),
        }
    }
}

impl ReportSliceFormat {
    pub const ANGLES: std::ops::RangeInclusive<u16> = 0..=359;
    pub const HOLE_SIZES: std::ops::RangeInclusive<u8> = 10..=90;

    pub(super) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub(super) fn valid(self) -> bool {
        Self::ANGLES.contains(&self.first_angle) && Self::HOLE_SIZES.contains(&self.hole_percent)
    }
}

report_options!(
    #[derive(Default)]
    ReportLinePattern {
        #[default]
        Solid => "Solid",
        Dashed => "Dashed",
        Dotted => "Dotted",
    }
);

report_options!(
    #[derive(Default)]
    ReportMarker {
        #[default]
        Square => "Square",
        Circle => "Circle",
        Diamond => "Diamond",
        Triangle => "Triangle",
        None => "No marker",
    }
);

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportSeriesFormat {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<[u8; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_labels: Option<bool>,
    pub line_pattern: ReportLinePattern,
    /// Width in tenths of a point.
    pub line_width: u8,
    pub marker: ReportMarker,
    /// Marker diameter in tenths of a point.
    pub marker_size: u8,
}

impl Default for ReportSeriesFormat {
    fn default() -> Self {
        Self {
            color: None,
            data_labels: None,
            line_pattern: ReportLinePattern::default(),
            line_width: 13,
            marker: ReportMarker::default(),
            marker_size: 32,
        }
    }
}

impl ReportSeriesFormat {
    pub const LINE_WIDTHS: std::ops::RangeInclusive<u8> = 5..=60;
    pub const MARKER_SIZES: std::ops::RangeInclusive<u8> = 20..=120;

    pub fn shows_data_labels(self, chart: bool) -> bool {
        self.data_labels.unwrap_or(chart)
    }

    fn valid(self) -> bool {
        Self::LINE_WIDTHS.contains(&self.line_width)
            && Self::MARKER_SIZES.contains(&self.marker_size)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportSeriesPaint {
    #[serde(skip_serializing_if = "ReportChartFill::is_inherited")]
    pub fill: ReportChartFill,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outline: Option<ReportPointOutline>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_outline: bool,
}

impl ReportSeriesPaint {
    pub fn is_default(&self) -> bool {
        self.fill.is_inherited() && self.outline.is_none() && !self.hide_outline
    }

    fn valid(&self) -> bool {
        self.fill.valid()
            && (!self.hide_outline || self.outline.is_none())
            && self
                .outline
                .is_none_or(|outline| ReportSeriesFormat::LINE_WIDTHS.contains(&outline.width))
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportSeriesStyle {
    pub series: ReportSeriesKey,
    pub format: ReportSeriesFormat,
    #[serde(default, skip_serializing_if = "ReportSeriesPaint::is_default")]
    pub paint: ReportSeriesPaint,
}

impl ReportSeriesStyle {
    pub fn is_default(&self) -> bool {
        self.format == ReportSeriesFormat::default() && self.paint.is_default()
    }
}

impl ReportAppearance {
    pub fn series_format(&self, series: ReportSeriesKey) -> ReportSeriesFormat {
        self.series_styles
            .iter()
            .find(|style| style.series == series)
            .map_or_else(ReportSeriesFormat::default, |style| style.format)
    }

    pub fn series_paint(&self, series: ReportSeriesKey) -> Option<&ReportSeriesPaint> {
        self.series_styles
            .iter()
            .find(|style| style.series == series)
            .map(|style| &style.paint)
    }

    pub fn set_series_format(&mut self, series: ReportSeriesKey, format: ReportSeriesFormat) {
        self.edit_series_style(series, |style| style.format = format);
    }

    pub fn set_series_paint(&mut self, series: ReportSeriesKey, paint: ReportSeriesPaint) {
        self.edit_series_style(series, |style| style.paint = paint);
    }

    pub fn reset_series_style(&mut self, series: ReportSeriesKey) {
        self.series_styles.retain(|style| style.series != series);
    }

    fn edit_series_style(
        &mut self,
        series: ReportSeriesKey,
        edit: impl FnOnce(&mut ReportSeriesStyle),
    ) {
        if let Some(index) = self
            .series_styles
            .iter()
            .position(|style| style.series == series)
        {
            edit(&mut self.series_styles[index]);
            if self.series_styles[index].is_default() {
                self.series_styles.remove(index);
            }
        } else {
            let mut style = ReportSeriesStyle {
                series,
                format: ReportSeriesFormat::default(),
                paint: ReportSeriesPaint::default(),
            };
            edit(&mut style);
            if !style.is_default() {
                self.series_styles.push(style);
            }
        }
    }
}

pub(super) fn valid(styles: &[ReportSeriesStyle]) -> bool {
    styles.iter().enumerate().all(|(index, style)| {
        style.format.valid()
            && style.paint.valid()
            && styles[..index]
                .iter()
                .all(|previous| previous.series != style.series)
    })
}
