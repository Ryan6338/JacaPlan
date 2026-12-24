use crate::{
    CustomFieldId, FieldKind, FieldScope, MAX_BASELINE_SLOT, Plan, PlanError, ResourceId,
    ResourceKind,
};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

mod chart_filter;
mod combo;
mod project_tables;
mod templates;
mod text;
pub use chart_fills::{ReportChartFill, ReportChartFills, ReportGradient, ReportGradientStop};
pub use chart_filter::{ReportChartCategoryKey, ReportChartFilter};
pub use chart_presets::{ReportChartMarkEffect, ReportChartQuickLayout, ReportChartStylePreset};
pub use combo::{
    ReportComboAxis, ReportComboSeries, ReportSeriesKey, ResolvedComboSeries, resolve_combo,
};
pub use data_labels::{
    ReportChartPointKey, ReportDataLabelContent, ReportDataLabelFormat, ReportDataLabelKey,
    ReportDataLabelOffset, ReportDataLabelOverride, ReportDataLabelPosition, ReportLabelSeparator,
    ReportPointKey,
};
pub use point_style::{ReportPointFill, ReportPointFormat, ReportPointOutline, ReportPointStyle};
pub use project_tables::{ProjectReportColumn, ProjectReportSource, ProjectReportTable};
pub use series_style::{
    ReportChartPalette, ReportLinePattern, ReportMarker, ReportSeriesFormat, ReportSeriesPaint,
    ReportSeriesStyle, ReportSliceColors, ReportSliceFormat,
};
pub use table_style::{
    ReportTableBorder, ReportTableBorders, ReportTableCellStyle, ReportTableCellTarget,
    ReportTableLine, ReportTableRowKey, ReportTableStyle,
};
pub use text::{ReportTextSpan, ReportTextStyle, text_runs};

pub const REPORT_COLUMNS: u8 = 24;
pub const REPORT_ROWS: u8 = 17;
pub const MIN_BLOCK_WIDTH: u8 = 4;
pub const MIN_BLOCK_HEIGHT: u8 = 3;
pub const REPORT_PICTURE_EDGE: u16 = 1600;
const REPORT_PICTURE_BYTES: usize = usize::pow(REPORT_PICTURE_EDGE as usize, 2) * 3;

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportBudget {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work: Option<crate::WorkDuration>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<u64>,
    /// Assignments of budget resources to the project summary.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub assignments: BTreeMap<ResourceId, BudgetAssignment>,
}

impl ReportBudget {
    pub fn is_empty(&self) -> bool {
        self.work.is_none() && self.cost.is_none() && self.assignments.is_empty()
    }

    pub(crate) fn valid(&self) -> bool {
        self.cost.is_none_or(|cost| cost <= crate::MAX_MONEY)
            && self.work.is_none_or(|work| {
                work.minutes() <= crate::work::MAX_WORK_DAYS * crate::MINUTES_PER_DAY
            })
            && self.assignments.values().all(BudgetAssignment::valid)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BudgetAssignment {
    pub kind: ResourceKind,
    /// Minutes for work, cents for cost, and thousandths of a unit for material.
    pub total: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dated: BTreeMap<NaiveDate, u64>,
}

impl BudgetAssignment {
    pub fn valid(&self) -> bool {
        let upper = match self.kind {
            ResourceKind::Work => crate::work::MAX_WORK_DAYS * crate::MINUTES_PER_DAY,
            ResourceKind::Cost => crate::MAX_MONEY,
            ResourceKind::Material => u64::from(u32::MAX),
        };
        self.total <= upper
            && self
                .dated
                .keys()
                .all(|&date| crate::planning::valid_date(date))
            && self
                .dated
                .values()
                .map(|&value| u128::from(value))
                .sum::<u128>()
                <= u128::from(self.total)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Report {
    pub name: String,
    pub pages: Vec<ReportPage>,
    #[serde(default, skip_serializing_if = "ReportPageSetup::is_default")]
    pub setup: ReportPageSetup,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportPage {
    pub blocks: Vec<ReportBlock>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportBlock {
    pub title: String,
    pub bounds: ReportBounds,
    pub accent: ReportAccent,
    pub content: ReportContent,
    #[serde(default, skip_serializing_if = "ReportAppearance::is_default")]
    pub appearance: ReportAppearance,
}

impl ReportBlock {
    pub fn pictures(&self) -> impl Iterator<Item = &ReportPicture> {
        let section = match &self.content {
            ReportContent::Picture { picture } => Some(picture),
            _ => None,
        };
        section
            .into_iter()
            .chain(self.appearance.chart_fills.area.picture())
            .chain(self.appearance.chart_fills.plot.picture())
            .chain(
                self.appearance
                    .series_styles
                    .iter()
                    .filter_map(|series| series.paint.fill.picture()),
            )
            .chain(
                self.appearance
                    .point_styles
                    .iter()
                    .filter_map(|point| point.format.fill.picture()),
            )
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportBounds {
    pub x: u8,
    pub y: u8,
    pub width: u8,
    pub height: u8,
}

impl ReportBounds {
    pub const fn new(x: u8, y: u8, width: u8, height: u8) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn moved(self, dx: i32, dy: i32) -> Self {
        Self {
            x: (i32::from(self.x).saturating_add(dx))
                .clamp(0, i32::from(REPORT_COLUMNS - self.width)) as u8,
            y: (i32::from(self.y).saturating_add(dy)).clamp(0, i32::from(REPORT_ROWS - self.height))
                as u8,
            ..self
        }
    }

    pub fn resized(self, dx: i32, dy: i32) -> Self {
        Self {
            width: (i32::from(self.width).saturating_add(dx)).clamp(
                i32::from(MIN_BLOCK_WIDTH),
                i32::from(REPORT_COLUMNS - self.x),
            ) as u8,
            height: (i32::from(self.height).saturating_add(dy))
                .clamp(i32::from(MIN_BLOCK_HEIGHT), i32::from(REPORT_ROWS - self.y))
                as u8,
            ..self
        }
    }

    fn valid(self) -> bool {
        self.width >= MIN_BLOCK_WIDTH
            && self.height >= MIN_BLOCK_HEIGHT
            && u16::from(self.x) + u16::from(self.width) <= u16::from(REPORT_COLUMNS)
            && u16::from(self.y) + u16::from(self.height) <= u16::from(REPORT_ROWS)
    }

    pub fn overlaps(self, other: Self) -> bool {
        self.x < other.x + other.width
            && other.x < self.x + self.width
            && self.y < other.y + other.height
            && other.y < self.y + self.height
    }
}

macro_rules! report_options {
    (
        $(#[$enum_attr:meta])* $name:ident {
            $($(#[$variant_attr:meta])* $variant:ident => $label:literal),+ $(,)?
            $(; $($custom:ident($kind:ty) => $custom_label:literal),+)?
        }
    ) => {
        #[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
        #[serde(rename_all = "snake_case")]
        $(#[$enum_attr])*
        pub enum $name { $($(#[$variant_attr])* $variant),+ $( $(, $custom($kind))+ )? }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            pub const fn label(self) -> &'static str {
                match self { $(Self::$variant => $label),+ $( $(, Self::$custom(_) => $custom_label)+ )? }
            }
        }
    };
}

mod chart_fills;
mod chart_presets;
mod data_labels;
mod point_style;
mod series_style;
mod table_style;

report_options!(ReportPaper {
    A4 => "A4",
    Letter => "Letter",
    Legal => "Legal",
    A3 => "A3",
});

report_options!(ReportOrientation {
    Portrait => "Portrait",
    Landscape => "Landscape",
});

report_options!(ReportTheme {
    Color => "Color",
    Grayscale => "Grayscale",
});

report_options!(ReportFrame {
    Card => "Accent border",
    Outline => "Outline",
    Plain => "Plain",
});

report_options!(ReportTextAlign {
    Left => "Left",
    Center => "Center",
    Right => "Right",
});

report_options!(ReportShape {
    Rectangle => "Rectangle",
    Ellipse => "Ellipse",
    Triangle => "Triangle",
    Line => "Line",
    Arrow => "Arrow",
});

report_options!(ReportPictureFit {
    Fit => "Fit",
    Fill => "Fill",
    Stretch => "Stretch",
});

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportPictureFormat {
    pub fit: ReportPictureFit,
    pub left: u8,
    pub right: u8,
    pub top: u8,
    pub bottom: u8,
}

impl Default for ReportPictureFormat {
    fn default() -> Self {
        Self {
            fit: ReportPictureFit::Fit,
            left: 0,
            right: 0,
            top: 0,
            bottom: 0,
        }
    }
}

impl ReportPictureFormat {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    fn valid(self) -> bool {
        u16::from(self.left) + u16::from(self.right) < 100
            && u16::from(self.top) + u16::from(self.bottom) < 100
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportAppearance {
    pub frame: ReportFrame,
    pub fill: Option<[u8; 3]>,
    pub ink: Option<[u8; 3]>,
    pub text_size: u8,
    pub text_align: ReportTextAlign,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub text_spans: Vec<ReportTextSpan>,
    pub chart: ReportChartElements,
    #[serde(skip_serializing_if = "ReportChartFilter::is_empty")]
    pub chart_filter: ReportChartFilter,
    #[serde(skip_serializing_if = "ReportChartFills::is_default")]
    pub chart_fills: ReportChartFills,
    #[serde(skip_serializing_if = "ReportAxisTitles::is_default")]
    pub axis_titles: ReportAxisTitles,
    #[serde(skip_serializing_if = "ReportChartHeading::is_default")]
    pub chart_heading: ReportChartHeading,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub data_label_overrides: Vec<ReportDataLabelOverride>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub point_styles: Vec<ReportPointStyle>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub combo_series: Vec<ReportComboSeries>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub series_styles: Vec<ReportSeriesStyle>,
    #[serde(skip_serializing_if = "ReportTableFormat::is_default")]
    pub table: ReportTableFormat,
    #[serde(skip_serializing_if = "ReportPictureFormat::is_default")]
    pub picture: ReportPictureFormat,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportAxisTitles {
    #[serde(skip_serializing_if = "ReportAxisTitle::is_default")]
    pub category: ReportAxisTitle,
    #[serde(skip_serializing_if = "ReportAxisTitle::is_default")]
    pub value: ReportAxisTitle,
    #[serde(skip_serializing_if = "ReportAxisTitle::is_default")]
    pub secondary_value: ReportAxisTitle,
    #[serde(skip_serializing_if = "ReportAxisTitle::is_default")]
    pub depth: ReportAxisTitle,
}

impl ReportAxisTitles {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    fn valid(&self) -> bool {
        [
            &self.category,
            &self.value,
            &self.secondary_value,
            &self.depth,
        ]
        .into_iter()
        .all(ReportAxisTitle::valid)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportAxisTitle {
    pub text: String,
    pub size: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<[u8; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<ReportTitlePosition>,
    #[serde(skip_serializing_if = "ReportTitleOrientation::is_automatic")]
    pub orientation: ReportTitleOrientation,
}

impl Default for ReportAxisTitle {
    fn default() -> Self {
        Self {
            text: String::new(),
            size: 10,
            color: None,
            position: None,
            orientation: ReportTitleOrientation::Automatic,
        }
    }
}

impl ReportAxisTitle {
    pub const SIZES: std::ops::RangeInclusive<u8> = 8..=24;

    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    fn valid(&self) -> bool {
        Self::SIZES.contains(&self.size) && self.position.is_none_or(ReportTitlePosition::valid)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportTitlePosition {
    pub x: u16,
    pub y: u16,
}

impl ReportTitlePosition {
    pub const SCALE: u16 = 1000;
    pub const CENTER: Self = Self {
        x: Self::SCALE / 2,
        y: Self::SCALE / 2,
    };

    pub fn from_fractions(x: f32, y: f32) -> Self {
        let unit = |value: f32| (value.clamp(0.0, 1.0) * f32::from(Self::SCALE)).round() as u16;
        Self {
            x: unit(x),
            y: unit(y),
        }
    }

    pub fn fractions(self) -> [f32; 2] {
        [self.x, self.y].map(|value| f32::from(value) / f32::from(Self::SCALE))
    }

    fn valid(self) -> bool {
        self.x <= Self::SCALE && self.y <= Self::SCALE
    }
}

report_options!(
    #[derive(Default)]
    ReportTitleOrientation {
        #[default]
        Automatic => "Follow axis",
        Horizontal => "Horizontal",
        Up => "Vertical up",
        Down => "Vertical down",
    }
);

impl ReportTitleOrientation {
    fn is_automatic(&self) -> bool {
        *self == Self::Automatic
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReportChartTitleKind {
    Heading,
    CategoryAxis,
    ValueAxis,
    SecondaryValueAxis,
    DepthAxis,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportChartHeading {
    pub visible: bool,
    pub size: u8,
    pub align: ReportTextAlign,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position: Option<ReportTitlePosition>,
}

impl Default for ReportChartHeading {
    fn default() -> Self {
        Self {
            visible: true,
            size: 13,
            align: ReportTextAlign::Left,
            position: None,
        }
    }
}

impl ReportChartHeading {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    fn valid(self) -> bool {
        ReportAxisTitle::SIZES.contains(&self.size)
            && self.position.is_none_or(ReportTitlePosition::valid)
    }
}

report_options!(
    #[derive(Default)]
    ReportTableHeader {
        #[default]
        Shaded => "Shaded",
        Accent => "Accent color",
        Plain => "Plain",
        Hidden => "Hide headings",
    }
);

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportTableColumnWidth {
    pub field: ReportField,
    pub percent: u16,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportTableFormat {
    pub header: ReportTableHeader,
    pub banded_rows: bool,
    pub banded_columns: bool,
    pub horizontal_borders: bool,
    pub vertical_borders: bool,
    pub outline: bool,
    pub align_numbers: bool,
    pub row_height: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_size: Option<u8>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub column_widths: Vec<ReportTableColumnWidth>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cell_styles: Vec<ReportTableStyle>,
}

impl Default for ReportTableFormat {
    fn default() -> Self {
        Self {
            header: ReportTableHeader::default(),
            banded_rows: false,
            banded_columns: false,
            horizontal_borders: true,
            vertical_borders: false,
            outline: false,
            align_numbers: false,
            row_height: 18,
            font_size: None,
            column_widths: Vec::new(),
            cell_styles: Vec::new(),
        }
    }
}

impl ReportTableFormat {
    pub const AUTO_WIDTH: u16 = 100;
    pub const COLUMN_WIDTHS: std::ops::RangeInclusive<u16> = 25..=400;
    pub const ROW_HEIGHTS: std::ops::RangeInclusive<u8> = 14..=48;
    pub const TEXT_SIZES: std::ops::RangeInclusive<u8> = 7..=18;

    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn column_width(&self, field: ReportField) -> u16 {
        self.column_widths
            .iter()
            .find(|width| width.field == field)
            .map_or(Self::AUTO_WIDTH, |width| width.percent)
    }

    pub fn set_column_width(&mut self, field: ReportField, percent: u16) {
        if let Some(index) = self
            .column_widths
            .iter()
            .position(|width| width.field == field)
        {
            if percent == Self::AUTO_WIDTH {
                self.column_widths.remove(index);
            } else {
                self.column_widths[index].percent = percent;
            }
        } else if percent != Self::AUTO_WIDTH {
            self.column_widths
                .push(ReportTableColumnWidth { field, percent });
        }
    }

    fn valid(&self, fields: &[ReportField]) -> bool {
        Self::ROW_HEIGHTS.contains(&self.row_height)
            && self
                .font_size
                .is_none_or(|size| Self::TEXT_SIZES.contains(&size))
            && self.column_widths.iter().enumerate().all(|(index, width)| {
                Self::COLUMN_WIDTHS.contains(&width.percent)
                    && fields.contains(&width.field)
                    && self.column_widths[..index]
                        .iter()
                        .all(|previous| previous.field != width.field)
            })
            && table_style::valid(&self.cell_styles)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportChartElements {
    pub legend: bool,
    pub axes: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub hide_axis_titles: bool,
    pub gridlines: bool,
    pub data_labels: bool,
    #[serde(skip_serializing_if = "ReportDataLabelFormat::is_default")]
    pub data_label_format: ReportDataLabelFormat,
    pub data_table: bool,
    #[serde(skip_serializing_if = "ReportChartPalette::is_default")]
    pub palette: ReportChartPalette,
    #[serde(skip_serializing_if = "ReportChartMarkEffect::is_default")]
    pub mark_effect: ReportChartMarkEffect,
    #[serde(skip_serializing_if = "ReportSliceFormat::is_default")]
    pub slices: ReportSliceFormat,
    #[serde(skip_serializing_if = "ReportChartTableFormat::is_default")]
    pub table_format: ReportChartTableFormat,
    #[serde(skip_serializing_if = "ReportValueAxis::is_default")]
    pub value_axis: ReportValueAxis,
    #[serde(skip_serializing_if = "ReportValueAxis::is_default")]
    pub share_axis: ReportValueAxis,
    #[serde(skip_serializing_if = "ReportValueAxis::is_default")]
    pub secondary_axis: ReportValueAxis,
    #[serde(skip_serializing_if = "ReportValueAxis::is_default")]
    pub secondary_share_axis: ReportValueAxis,
    #[serde(skip_serializing_if = "ReportChartDepth::is_default")]
    pub depth: ReportChartDepth,
    #[serde(skip_serializing_if = "ReportCategoryAxis::is_default")]
    pub category_axis: ReportCategoryAxis,
}

impl Default for ReportChartElements {
    fn default() -> Self {
        Self {
            legend: true,
            axes: true,
            hide_axis_titles: false,
            gridlines: false,
            data_labels: false,
            data_label_format: ReportDataLabelFormat::default(),
            data_table: false,
            palette: ReportChartPalette::default(),
            mark_effect: ReportChartMarkEffect::default(),
            slices: ReportSliceFormat::default(),
            table_format: ReportChartTableFormat::default(),
            value_axis: ReportValueAxis::default(),
            share_axis: ReportValueAxis::default(),
            secondary_axis: ReportValueAxis::default(),
            secondary_share_axis: ReportValueAxis::default(),
            depth: ReportChartDepth::default(),
            category_axis: ReportCategoryAxis::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportAxisCrossing<T> {
    #[default]
    Automatic,
    Minimum,
    Maximum,
    At(T),
}

impl<T> ReportAxisCrossing<T> {
    pub fn is_automatic(&self) -> bool {
        matches!(self, Self::Automatic)
    }
}

report_options!(
    #[derive(Default)]
    ReportCategoryLabels {
        #[default]
        Automatic => "Automatic",
        NearAxis => "Next to axis",
        Low => "Low edge",
        High => "High edge",
        Hidden => "Hide labels",
    }
);

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportCategoryAxis {
    pub axis_type: ReportCategoryAxisType,
    pub date_unit: ReportDateUnit,
    #[serde(skip_serializing_if = "ReportDateAxis::is_default")]
    pub date_axis: ReportDateAxis,
    pub labels: ReportCategoryLabels,
    pub label_interval: std::num::NonZeroU16,
    pub ticks: ReportTickMark,
    pub tick_interval: std::num::NonZeroU16,
    pub reverse: bool,
    pub value_crossing: ReportAxisCrossing<std::num::NonZeroU16>,
}

impl Default for ReportCategoryAxis {
    fn default() -> Self {
        Self {
            labels: ReportCategoryLabels::Automatic,
            axis_type: ReportCategoryAxisType::Text,
            date_unit: ReportDateUnit::Automatic,
            date_axis: ReportDateAxis::default(),
            label_interval: std::num::NonZeroU16::MIN,
            ticks: ReportTickMark::None,
            tick_interval: std::num::NonZeroU16::MIN,
            reverse: false,
            value_crossing: ReportAxisCrossing::Automatic,
        }
    }
}

report_options!(
    #[derive(Default)]
    ReportCategoryAxisType {
        #[default]
        Text => "Text axis",
        Automatic => "Automatic",
        Date => "Date axis",
    }
);

impl ReportCategoryAxisType {
    pub fn uses_dates(self, date_source: bool) -> bool {
        date_source && self != Self::Text
    }
}

report_options!(
    #[derive(Default)]
    ReportDateUnit {
        #[default]
        Automatic => "Automatic",
        Days => "Days",
        Months => "Months",
        Years => "Years",
    }
);

impl ReportCategoryAxis {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportDateAxis {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimum: Option<NaiveDate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub maximum: Option<NaiveDate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value_crossing: Option<ReportAxisCrossing<NaiveDate>>,
}

impl ReportDateAxis {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn bounded(self) -> bool {
        self.minimum.is_some() || self.maximum.is_some()
    }

    pub fn valid(self) -> bool {
        !matches!((self.minimum, self.maximum), (Some(min), Some(max)) if min > max)
    }
}

impl ReportChartElements {
    pub fn axis(&self, style: ReportChart) -> ReportValueAxis {
        self.axis_at(false, style.normalized())
    }

    pub fn set_axis(&mut self, style: ReportChart, axis: ReportValueAxis) {
        self.set_axis_at(false, style.normalized(), axis);
    }

    pub fn axis_at(&self, secondary: bool, percentage: bool) -> ReportValueAxis {
        match (secondary, percentage) {
            (false, false) => self.value_axis,
            (false, true) => self.share_axis,
            (true, false) => self.secondary_axis,
            (true, true) => self.secondary_share_axis,
        }
    }

    pub fn set_axis_at(&mut self, secondary: bool, percentage: bool, axis: ReportValueAxis) {
        match (secondary, percentage) {
            (false, false) => self.value_axis = axis,
            (false, true) => self.share_axis = axis,
            (true, false) => self.secondary_axis = axis,
            (true, true) => self.secondary_share_axis = axis,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportChartDepth {
    pub rotation: i8,
    pub elevation: u8,
    pub depth_percent: u8,
    pub reverse_series: bool,
}

impl Default for ReportChartDepth {
    fn default() -> Self {
        Self {
            rotation: 25,
            elevation: 18,
            depth_percent: 100,
            reverse_series: false,
        }
    }
}

impl ReportChartDepth {
    pub const ROTATIONS: std::ops::RangeInclusive<i8> = -60..=60;
    pub const ELEVATIONS: std::ops::RangeInclusive<u8> = 0..=60;
    pub const DEPTHS: std::ops::RangeInclusive<u8> = 25..=200;

    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    fn valid(self) -> bool {
        Self::ROTATIONS.contains(&self.rotation)
            && Self::ELEVATIONS.contains(&self.elevation)
            && Self::DEPTHS.contains(&self.depth_percent)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportChartTableFormat {
    pub legend_keys: bool,
    pub horizontal_borders: bool,
    pub vertical_borders: bool,
    pub outline: bool,
}

impl Default for ReportChartTableFormat {
    fn default() -> Self {
        Self {
            legend_keys: true,
            horizontal_borders: true,
            vertical_borders: true,
            outline: true,
        }
    }
}

impl ReportChartTableFormat {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// A finite value that fits the numeric scale of a report chart.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, PartialOrd, Serialize)]
#[serde(try_from = "f64", into = "f64")]
pub struct ReportAxisNumber(f64);

impl ReportAxisNumber {
    pub const LIMIT: f64 = 1e300;

    pub fn get(self) -> f64 {
        self.0
    }
}

// The private field and validated constructor exclude NaN, so equality is reflexive.
impl Eq for ReportAxisNumber {}

impl TryFrom<f64> for ReportAxisNumber {
    type Error = &'static str;

    fn try_from(value: f64) -> Result<Self, Self::Error> {
        (-Self::LIMIT..=Self::LIMIT)
            .contains(&value)
            .then_some(Self(value))
            .ok_or("Enter a number from -1e300 to 1e300.")
    }
}

impl From<ReportAxisNumber> for f64 {
    fn from(value: ReportAxisNumber) -> Self {
        value.get()
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportValueAxis {
    pub minimum: Option<ReportAxisNumber>,
    pub maximum: Option<ReportAxisNumber>,
    pub major_unit: Option<ReportAxisNumber>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minor_unit: Option<ReportAxisNumber>,
    #[serde(skip_serializing_if = "ReportTickMark::is_outside")]
    pub major_ticks: ReportTickMark,
    #[serde(skip_serializing_if = "ReportTickMark::is_none")]
    pub minor_ticks: ReportTickMark,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub log_base: Option<ReportAxisNumber>,
    #[serde(skip_serializing_if = "ReportAxisCrossing::is_automatic")]
    pub category_crossing: ReportAxisCrossing<ReportAxisNumber>,
    pub decimals: Option<u8>,
    pub display_units: ReportAxisUnits,
    pub reverse: bool,
}

report_options!(ReportTickMark {
    None => "None",
    Inside => "Inside",
    Outside => "Outside",
    Cross => "Cross",
});

impl ReportTickMark {
    fn is_none(&self) -> bool {
        *self == Self::None
    }

    fn is_outside(&self) -> bool {
        *self == Self::Outside
    }
}

impl Default for ReportValueAxis {
    fn default() -> Self {
        Self {
            minimum: None,
            maximum: None,
            major_unit: None,
            minor_unit: None,
            major_ticks: ReportTickMark::Outside,
            minor_ticks: ReportTickMark::None,
            log_base: None,
            category_crossing: ReportAxisCrossing::Automatic,
            decimals: None,
            display_units: ReportAxisUnits::AsMeasured,
            reverse: false,
        }
    }
}

impl ReportValueAxis {
    pub const MAX_DECIMALS: u8 = 12;
    pub const MIN_LOG_BASE: f64 = 2.0;

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn valid(self) -> bool {
        !matches!((self.minimum, self.maximum), (Some(min), Some(max)) if min >= max)
            && self.major_unit.is_none_or(|unit| unit.get() > 0.0)
            && self.minor_unit.is_none_or(|unit| unit.get() > 0.0)
            && self.log_base.is_none_or(|base| {
                base.get() >= Self::MIN_LOG_BASE
                    && self.minimum.is_none_or(|value| value.get() > 0.0)
                    && self.maximum.is_none_or(|value| value.get() > 0.0)
                    && !matches!(self.category_crossing, ReportAxisCrossing::At(value) if value.get() <= 0.0)
            })
            && self
                .decimals
                .is_none_or(|value| value <= Self::MAX_DECIMALS)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportPicture {
    pub width: u16,
    pub height: u16,
    pub jpeg: Arc<[u8]>,
}

impl ReportPicture {
    pub fn valid(&self) -> bool {
        (1..=REPORT_PICTURE_EDGE).contains(&self.width)
            && (1..=REPORT_PICTURE_EDGE).contains(&self.height)
            && (4..=REPORT_PICTURE_BYTES).contains(&self.jpeg.len())
            && self.jpeg.starts_with(&[0xff, 0xd8])
            && self.jpeg.ends_with(&[0xff, 0xd9])
    }
}

impl Default for ReportAppearance {
    fn default() -> Self {
        Self {
            frame: ReportFrame::Card,
            fill: None,
            ink: None,
            text_size: 12,
            text_align: ReportTextAlign::Left,
            text_spans: Vec::new(),
            chart: ReportChartElements::default(),
            chart_filter: ReportChartFilter::default(),
            chart_fills: ReportChartFills::default(),
            axis_titles: ReportAxisTitles::default(),
            chart_heading: ReportChartHeading::default(),
            data_label_overrides: Vec::new(),
            point_styles: Vec::new(),
            combo_series: Vec::new(),
            series_styles: Vec::new(),
            table: ReportTableFormat::default(),
            picture: ReportPictureFormat::default(),
        }
    }
}

impl ReportAppearance {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn set_chart_title_position(
        &mut self,
        kind: ReportChartTitleKind,
        position: Option<ReportTitlePosition>,
    ) {
        let target = match kind {
            ReportChartTitleKind::Heading => &mut self.chart_heading.position,
            ReportChartTitleKind::CategoryAxis => &mut self.axis_titles.category.position,
            ReportChartTitleKind::ValueAxis => &mut self.axis_titles.value.position,
            ReportChartTitleKind::SecondaryValueAxis => {
                &mut self.axis_titles.secondary_value.position
            }
            ReportChartTitleKind::DepthAxis => &mut self.axis_titles.depth.position,
        };
        *target = position;
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportMargins {
    pub top: u16,
    pub right: u16,
    pub bottom: u16,
    pub left: u16,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportPageSetup {
    pub paper: ReportPaper,
    pub orientation: ReportOrientation,
    pub margins: ReportMargins,
    pub heading: bool,
    pub page_numbers: bool,
    pub theme: ReportTheme,
}

impl Default for ReportPageSetup {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl ReportPageSetup {
    pub const DEFAULT: Self = Self {
        paper: ReportPaper::A4,
        orientation: ReportOrientation::Landscape,
        margins: ReportMargins {
            top: 32,
            right: 34,
            bottom: 25,
            left: 34,
        },
        heading: true,
        page_numbers: true,
        theme: ReportTheme::Color,
    };

    pub const fn size(self) -> [u16; 2] {
        let [width, height] = match self.paper {
            ReportPaper::A4 => [595, 842],
            ReportPaper::Letter => [612, 792],
            ReportPaper::Legal => [612, 1008],
            ReportPaper::A3 => [842, 1191],
        };
        match self.orientation {
            ReportOrientation::Portrait => [width, height],
            ReportOrientation::Landscape => [height, width],
        }
    }

    pub fn valid(self) -> bool {
        let [width, height] = self.size().map(u32::from);
        let ReportMargins {
            top,
            right,
            bottom,
            left,
        } = self.margins;
        u32::from(left) + u32::from(right) + 300 <= width
            && u32::from(top) + u32::from(bottom) + self.heading_space() + self.footer_space() + 400
                <= height
    }

    pub const fn heading_space(self) -> u32 {
        if self.heading { 70 } else { 0 }
    }

    pub const fn footer_space(self) -> u32 {
        if self.page_numbers { 20 } else { 0 }
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

report_options!(ReportAccent {
    Blue => "Blue",
    Teal => "Teal",
    Violet => "Violet",
    Amber => "Amber",
});

report_options!(ReportMetric {
    Tasks => "Scheduled tasks",
    Completed => "Completed tasks",
    ProjectCompletion => "Project complete",
    Critical => "Open critical tasks",
    OpenMilestones => "Open milestones",
    Finish => "Project finish",
    Work => "Scheduled work",
    Cost => "Scheduled cost",
    ActualCost => "Actual cost",
    RemainingCost => "Remaining cost",
    ProcurementForecast => "Procurement forecast",
    ProcurementScheduled => "Scheduled purchases",
    ProcurementCommitted => "Committed purchases",
    ProcurementActual => "Actual purchases",
    Purchased => "Purchased %",
    Received => "Received %",
    ProcurementBaseline => "Procurement baseline",
    ProcurementVariance => "Procurement variance",
    ProjectBudget => "Project baseline cost",
    ProjectVariance => "Project cost variance",
    Resources => "Resources",
    AssignedWorkResources => "Assigned work resources",
    Overallocated => "Overallocated resources",
});

report_options!(#[derive(Ord, PartialOrd)] ReportSeries {
    TaskStatus => "Task status",
    MilestoneStatus => "Milestone status",
    ProjectWork => "Project work",
    ProjectCost => "Project cost",
    ResourceWork => "Work by resource",
    ResourceCost => "Cost by resource",
    TaskCost => "Cost by task",
    PhaseProgress => "Progress by phase",
});

impl ReportSeries {
    pub fn summary_categories(self) -> &'static [&'static str] {
        match self {
            Self::TaskStatus => &["Complete", "In progress", "Not started"],
            Self::MilestoneStatus => &["Complete", "Late", "Due", "Upcoming"],
            Self::ProjectWork | Self::ProjectCost => &["Scheduled", "Actual", "Remaining"],
            _ => &[],
        }
    }
}

report_options!(ReportChart {
    Bar => "Horizontal bars",
    StackedBar => "Stacked bars",
    PercentStackedBar => "100% stacked bars",
    Column => "Columns",
    StackedColumn => "Stacked columns",
    PercentStackedColumn => "100% stacked columns",
    Line => "Line",
    StackedLine => "Stacked lines",
    PercentStackedLine => "100% stacked lines",
    Area => "Area",
    StackedArea => "Stacked area",
    PercentStackedArea => "100% stacked area",
    Combination => "Combination",
    Pie => "Pie",
    Doughnut => "Doughnut",
    ClusteredColumn3d => "3-D clustered columns",
    StackedColumn3d => "3-D stacked columns",
    PercentStackedColumn3d => "3-D 100% stacked columns",
    ClusteredBar3d => "3-D clustered bars",
    StackedBar3d => "3-D stacked bars",
    PercentStackedBar3d => "3-D 100% stacked bars",
    Column3d => "3-D columns with a depth axis",
    Line3d => "3-D line",
    Area3d => "3-D area",
    StackedArea3d => "3-D stacked area",
    PercentStackedArea3d => "3-D 100% stacked area",
    Pie3d => "3-D pie",
});

report_options!(
    #[derive(Default)]
    ReportAxisUnits {
        #[default]
        AsMeasured => "As measured",
        Thousands => "Thousands",
        Millions => "Millions",
        Billions => "Billions",
    }
);

impl ReportChart {
    pub const COMBINATION_STYLES: &'static [Self] = &[
        Self::Column,
        Self::StackedColumn,
        Self::PercentStackedColumn,
        Self::Line,
        Self::StackedLine,
        Self::PercentStackedLine,
        Self::Area,
        Self::StackedArea,
        Self::PercentStackedArea,
    ];

    pub fn circular(self) -> bool {
        self.pie() || self == Self::Doughnut
    }

    pub fn pie(self) -> bool {
        matches!(self, Self::Pie | Self::Pie3d)
    }

    pub fn stacked(self) -> bool {
        self.normalized()
            || matches!(
                self,
                Self::StackedBar
                    | Self::StackedColumn
                    | Self::StackedLine
                    | Self::StackedArea
                    | Self::StackedColumn3d
                    | Self::StackedBar3d
                    | Self::StackedArea3d
            )
    }

    pub fn normalized(self) -> bool {
        matches!(
            self,
            Self::PercentStackedBar
                | Self::PercentStackedColumn
                | Self::PercentStackedLine
                | Self::PercentStackedArea
                | Self::PercentStackedColumn3d
                | Self::PercentStackedBar3d
                | Self::PercentStackedArea3d
        )
    }

    pub fn horizontal(self) -> bool {
        matches!(
            self,
            Self::Bar
                | Self::StackedBar
                | Self::PercentStackedBar
                | Self::ClusteredBar3d
                | Self::StackedBar3d
                | Self::PercentStackedBar3d
        )
    }

    pub fn three_dimensional(self) -> bool {
        matches!(
            self,
            Self::ClusteredColumn3d
                | Self::StackedColumn3d
                | Self::PercentStackedColumn3d
                | Self::ClusteredBar3d
                | Self::StackedBar3d
                | Self::PercentStackedBar3d
                | Self::Column3d
                | Self::Line3d
                | Self::Area3d
                | Self::StackedArea3d
                | Self::PercentStackedArea3d
                | Self::Pie3d
        )
    }

    pub fn has_depth_axis(self) -> bool {
        matches!(self, Self::Column3d | Self::Line3d | Self::Area3d)
    }

    pub fn area(self) -> bool {
        matches!(
            self,
            Self::Area
                | Self::StackedArea
                | Self::PercentStackedArea
                | Self::Area3d
                | Self::StackedArea3d
                | Self::PercentStackedArea3d
        )
    }

    pub fn trend(self) -> bool {
        self.area()
            || matches!(
                self,
                Self::Line | Self::StackedLine | Self::PercentStackedLine | Self::Line3d
            )
    }

    pub fn supports_data_table(self) -> bool {
        !self.circular()
    }
}

report_options!(ReportSource {
    Tasks => "Scheduled tasks",
    AllTasks => "All tasks",
    CriticalTasks => "Open critical tasks",
    Critical => "Critical tasks",
    Milestones => "Milestones",
    OpenMilestones => "Open milestones",
    UpcomingMilestones => "Upcoming milestones",
    LateTasks => "Late tasks",
    SlippingTasks => "Slipping tasks",
    CurrentWeek => "This week's tasks",
    ActualWorkThisWeek => "Tasks with actual work this week",
    OpenDueTasks => "Open tasks due through status date",
    NextWeek => "Next week's starts",
    Resources => "Resources",
    WorkResources => "Work resources",
    AssignedWorkResources => "Assigned work resources",
    WorkAndMaterialResources => "Work and material resources",
    Overallocated => "Overallocated resources",
    TaskOverruns => "Tasks over baseline cost",
    ResourceOverruns => "Resources over baseline cost",
});

report_options!(#[derive(Ord, PartialOrd)] ReportField {
    Name => "Name",
    Id => "ID",
    Start => "Start",
    Finish => "Finish",
    Duration => "Duration",
    ActualDuration => "Actual duration",
    RemainingDuration => "Remaining duration",
    Progress => "% complete",
    Status => "Status",
    MilestoneStatus => "Milestone status",
    ActualStart => "Actual start",
    ActualFinish => "Actual finish",
    Deadline => "Deadline",
    Slack => "Total slack",
    Work => "Work",
    ActualWork => "Actual work",
    WorkThisWeek => "Work this week",
    ActualWorkThisWeek => "Actual work this week",
    WorkCompletion => "% work complete",
    RemainingWork => "Remaining work",
    Cost => "Cost",
    ActualCost => "Actual cost",
    RemainingCost => "Remaining cost",
    BaselineStart => "Baseline start",
    BaselineFinish => "Baseline finish",
    BaselineDuration => "Baseline duration",
    BaselineWork => "Baseline work",
    BaselineCost => "Baseline cost",
    WorkVariance => "Work variance",
    CostVariance => "Cost variance",
    ActualCostVariance => "Actual vs baseline",
    Critical => "Critical",
    ResourceNames => "Resource names",
    Kind => "Type",
    Group => "Group",
    Overallocated => "Overallocated"
    ; Custom(CustomFieldId) => "Custom field",
      BaselineStartAt(u8) => "Baseline start",
      BaselineFinishAt(u8) => "Baseline finish"
});

report_options!(ReportComparison {
    Equals => "Equals",
    NotEqual => "Does not equal",
    Contains => "Contains",
    NotContains => "Does not contain",
    Greater => "Greater than",
    AtLeast => "At least",
    Less => "Less than",
    AtMost => "At most",
    Blank => "Is blank",
    NotBlank => "Is not blank",
});

impl ReportComparison {
    pub fn needs_value(self) -> bool {
        !matches!(self, Self::Blank | Self::NotBlank)
    }
}

report_options!(ReportMatch {
    All => "All rules",
    Any => "Any rule",
});

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportRule {
    pub field: ReportField,
    pub comparison: ReportComparison,
    pub value: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportFilter {
    pub mode: ReportMatch,
    pub rules: Vec<ReportRule>,
}

impl Default for ReportFilter {
    fn default() -> Self {
        Self {
            mode: ReportMatch::All,
            rules: Vec::new(),
        }
    }
}

impl ReportFilter {
    fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    pub fn valid(&self, source: ReportSource) -> bool {
        self.rules.iter().all(|rule| {
            source.supports(rule.field)
                && (!rule.comparison.needs_value() || !rule.value.trim().is_empty())
        })
    }
}

impl ReportSource {
    pub const fn scope(self) -> FieldScope {
        match self {
            Self::Resources
            | Self::WorkResources
            | Self::AssignedWorkResources
            | Self::WorkAndMaterialResources
            | Self::Overallocated
            | Self::ResourceOverruns => FieldScope::Resource,
            _ => FieldScope::Task,
        }
    }

    pub const fn fields(self) -> &'static [ReportField] {
        use ReportField::*;
        match self.scope() {
            FieldScope::Task => &[
                Name,
                Id,
                Start,
                Finish,
                Duration,
                ActualDuration,
                RemainingDuration,
                Progress,
                Status,
                MilestoneStatus,
                ActualStart,
                ActualFinish,
                Deadline,
                Slack,
                Work,
                ActualWork,
                WorkThisWeek,
                ActualWorkThisWeek,
                WorkCompletion,
                RemainingWork,
                Cost,
                ActualCost,
                RemainingCost,
                BaselineStart,
                BaselineFinish,
                BaselineDuration,
                BaselineWork,
                BaselineCost,
                WorkVariance,
                CostVariance,
                ActualCostVariance,
                Critical,
                ResourceNames,
            ],
            FieldScope::Resource => &[
                Name,
                Id,
                Kind,
                Group,
                Work,
                ActualWork,
                WorkCompletion,
                RemainingWork,
                Cost,
                ActualCost,
                RemainingCost,
                BaselineWork,
                BaselineCost,
                WorkVariance,
                CostVariance,
                ActualCostVariance,
                Overallocated,
            ],
        }
    }

    pub const fn default_fields(self) -> &'static [ReportField] {
        use ReportField::*;
        match self {
            Self::Milestones | Self::OpenMilestones | Self::UpcomingMilestones => {
                &[Name, Finish, Progress, MilestoneStatus]
            }
            Self::Resources => &[Name, Kind, Work, Cost],
            Self::WorkResources | Self::Overallocated => &[Name, Work, ActualWork, RemainingWork],
            Self::AssignedWorkResources => &[Name, Work, ActualWork, RemainingWork, WorkCompletion],
            Self::ActualWorkThisWeek => &[Name, WorkThisWeek, ActualWorkThisWeek, Progress],
            Self::OpenDueTasks => &[
                Name,
                Finish,
                Progress,
                RemainingDuration,
                RemainingWork,
                Status,
            ],
            Self::NextWeek => &[Name, Start, Finish, Work, ResourceNames],
            Self::SlippingTasks => &[Name, BaselineFinish, Finish, Progress],
            Self::LateTasks => &[Name, Start, Finish, Progress, Status],
            Self::TaskOverruns | Self::ResourceOverruns => {
                &[Name, ActualCost, BaselineCost, ActualCostVariance]
            }
            _ => &[Name, Start, Finish, Progress],
        }
    }

    pub fn supports(self, field: ReportField) -> bool {
        match field {
            ReportField::Custom(id) => id.spec().is_some_and(|spec| spec.scope == self.scope()),
            ReportField::BaselineStartAt(slot) | ReportField::BaselineFinishAt(slot) => {
                self.scope() == FieldScope::Task && slot <= MAX_BASELINE_SLOT
            }
            _ => self.fields().contains(&field),
        }
    }
}

impl ReportField {
    pub fn is_date(self) -> bool {
        match self {
            Self::Start
            | Self::Finish
            | Self::ActualStart
            | Self::ActualFinish
            | Self::Deadline
            | Self::BaselineStart
            | Self::BaselineFinish
            | Self::BaselineStartAt(_)
            | Self::BaselineFinishAt(_) => true,
            Self::Custom(id) => id.spec().is_some_and(|spec| spec.kind == FieldKind::Date),
            _ => false,
        }
    }

    pub fn chart_currency(self, plan: &Plan, baseline: u8) -> &str {
        if self == Self::BaselineCost
            && let Some(saved) = plan.baseline_at(baseline)
        {
            &saved.currency
        } else {
            &plan.resources.currency
        }
    }

    pub fn name(self, plan: &Plan) -> &str {
        const START_NAMES: [&str; MAX_BASELINE_SLOT as usize + 1] = [
            "Baseline 0 start",
            "Baseline 1 start",
            "Baseline 2 start",
            "Baseline 3 start",
            "Baseline 4 start",
            "Baseline 5 start",
            "Baseline 6 start",
            "Baseline 7 start",
            "Baseline 8 start",
            "Baseline 9 start",
            "Baseline 10 start",
        ];
        const FINISH_NAMES: [&str; MAX_BASELINE_SLOT as usize + 1] = [
            "Baseline 0 finish",
            "Baseline 1 finish",
            "Baseline 2 finish",
            "Baseline 3 finish",
            "Baseline 4 finish",
            "Baseline 5 finish",
            "Baseline 6 finish",
            "Baseline 7 finish",
            "Baseline 8 finish",
            "Baseline 9 finish",
            "Baseline 10 finish",
        ];
        match self {
            Self::Custom(id) => plan
                .custom_fields
                .get(&id)
                .map_or("Removed custom field", |field| {
                    field.definition.name.as_str()
                }),
            Self::BaselineStartAt(slot) => START_NAMES
                .get(slot as usize)
                .copied()
                .unwrap_or(self.label()),
            Self::BaselineFinishAt(slot) => FINISH_NAMES
                .get(slot as usize)
                .copied()
                .unwrap_or(self.label()),
            _ => self.label(),
        }
    }

    pub fn pinned_baseline(self) -> Option<u8> {
        match self {
            Self::BaselineStartAt(slot) | Self::BaselineFinishAt(slot) => Some(slot),
            _ => None,
        }
    }

    pub fn unit(self) -> Option<ReportUnit> {
        use ReportField::*;
        Some(match self {
            Progress | WorkCompletion => ReportUnit::Percent,
            Duration | ActualDuration | RemainingDuration | BaselineDuration | Work
            | ActualWork | RemainingWork | BaselineWork | WorkVariance | Slack | WorkThisWeek
            | ActualWorkThisWeek => ReportUnit::Hours,
            Cost | ActualCost | RemainingCost | BaselineCost | CostVariance
            | ActualCostVariance => ReportUnit::Money,
            Custom(id) => match id.spec()?.kind {
                FieldKind::Number => ReportUnit::Number,
                FieldKind::Duration => ReportUnit::Hours,
                FieldKind::Cost => ReportUnit::Money,
                _ => return None,
            },
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReportUnit {
    Percent,
    Hours,
    Money,
    Number,
}

impl ReportUnit {
    pub fn label(self, currency: &str) -> &str {
        match self {
            Self::Percent => "%",
            Self::Hours => "hours",
            Self::Money => currency,
            Self::Number => "",
        }
    }
}

report_options!(ReportTimeData {
    WorkBurndown => "Work burndown",
    TaskBurndown => "Task burndown",
    CashFlow => "Cash flow",
    EarnedValue => "Earned value",
    EarnedVariance => "Earned value variances",
    EarnedIndices => "Earned value indices",
    ResourceCapacity => "Resource demand and capacity",
});

report_options!(ReportPeriod {
    Day => "Day",
    Week => "Week",
    Month => "Month",
    Quarter => "Quarter",
    Year => "Year",
});

report_options!(#[derive(Ord, PartialOrd)] ReportTimeMeasure {
    ScheduledWorkRemaining => "Scheduled remaining",
    ActualWorkRemaining => "Actual remaining",
    BaselineWorkRemaining => "Baseline remaining",
    ScheduledTasksRemaining => "Scheduled tasks remaining",
    ActualTasksRemaining => "Actual tasks remaining",
    BaselineTasksRemaining => "Baseline tasks remaining",
    ScheduledCost => "Scheduled cost",
    ActualCost => "Actual cost",
    RemainingCost => "Remaining cost",
    BaselineCost => "Baseline cost",
    CumulativeCost => "Cumulative cost",
    CumulativeActualCost => "Cumulative actual cost",
    CumulativeBaselineCost => "Cumulative baseline cost",
    PlannedValue => "Planned value",
    EarnedValue => "Earned value",
    ScheduleVariance => "Schedule variance",
    CostVariance => "Cost variance",
    SchedulePerformance => "Schedule performance",
    CostPerformance => "Cost performance",
    WorkDemand => "Work demand",
    WorkCapacity => "Work capacity",
    OverallocatedWork => "Overallocated work",
    PeakBooking => "Peak booking",
    PeakCapacity => "Peak capacity",
});

impl ReportTimeMeasure {
    pub fn capacity_unit(self) -> Option<&'static str> {
        match self {
            Self::WorkDemand | Self::WorkCapacity | Self::OverallocatedWork => Some("hours"),
            Self::PeakBooking | Self::PeakCapacity => Some("%"),
            _ => None,
        }
    }
}

impl ReportTimeData {
    pub fn unit_label(self, currency: &str) -> &str {
        match self {
            Self::WorkBurndown | Self::ResourceCapacity => "hours",
            Self::TaskBurndown => "tasks",
            Self::EarnedIndices => "",
            _ => currency,
        }
    }

    pub const fn default_measures(self) -> &'static [ReportTimeMeasure] {
        use ReportTimeMeasure::*;
        match self {
            Self::WorkBurndown => &[
                ScheduledWorkRemaining,
                ActualWorkRemaining,
                BaselineWorkRemaining,
            ],
            Self::TaskBurndown => &[
                ScheduledTasksRemaining,
                ActualTasksRemaining,
                BaselineTasksRemaining,
            ],
            Self::CashFlow => &[ScheduledCost, ActualCost, CumulativeCost],
            Self::EarnedValue => &[PlannedValue, EarnedValue, ActualCost],
            Self::EarnedVariance => &[ScheduleVariance, CostVariance],
            Self::EarnedIndices => &[SchedulePerformance, CostPerformance],
            Self::ResourceCapacity => &[
                WorkDemand,
                WorkCapacity,
                OverallocatedWork,
                PeakBooking,
                PeakCapacity,
            ],
        }
    }

    pub const fn available_measures(self) -> &'static [ReportTimeMeasure] {
        use ReportTimeMeasure::*;
        match self {
            Self::CashFlow => &[
                ScheduledCost,
                ActualCost,
                RemainingCost,
                BaselineCost,
                CumulativeCost,
                CumulativeActualCost,
                CumulativeBaselineCost,
            ],
            _ => self.default_measures(),
        }
    }

    pub const fn supports_resources(self) -> bool {
        matches!(
            self,
            Self::WorkBurndown | Self::CashFlow | Self::ResourceCapacity
        )
    }

    pub fn supports_scope(self, scope: &ReportTimeScope) -> bool {
        if self == Self::ResourceCapacity {
            matches!(
                scope,
                ReportTimeScope::Project | ReportTimeScope::Resource(_)
            )
        } else {
            !scope.resources() || self.supports_resources()
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportTimeScope {
    #[default]
    Project,
    Task(crate::TaskId),
    Resource(crate::ResourceId),
    TopLevelTasks,
    CompareTasks(Vec<crate::TaskId>),
    CompareResources(Vec<crate::ResourceId>),
}

impl ReportTimeScope {
    pub const fn compares(&self) -> bool {
        matches!(
            self,
            Self::TopLevelTasks | Self::CompareTasks(_) | Self::CompareResources(_)
        )
    }

    pub const fn resources(&self) -> bool {
        matches!(self, Self::Resource(_) | Self::CompareResources(_))
    }

    fn is_project(&self) -> bool {
        matches!(self, Self::Project)
    }
}

report_options!(#[derive(Default)] ReportCostScope {
    #[default]
    Combined => "Whole project",
    Procurement => "Procurement only",
    ExcludingProcurement => "Excluding procurement",
});

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportTimeChart {
    #[serde(default)]
    pub costs: ReportCostScope,
    pub data: ReportTimeData,
    pub period: ReportPeriod,
    pub baseline: u8,
    pub style: ReportChart,
    #[serde(default, skip_serializing_if = "ReportTimeScope::is_project")]
    pub scope: ReportTimeScope,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub measures: Vec<ReportTimeMeasure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<NaiveDate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through: Option<NaiveDate>,
}

impl ReportTimeChart {
    pub const STYLES: &'static [ReportChart] = &[
        ReportChart::Line,
        ReportChart::StackedLine,
        ReportChart::PercentStackedLine,
        ReportChart::Area,
        ReportChart::StackedArea,
        ReportChart::PercentStackedArea,
        ReportChart::Column,
        ReportChart::StackedColumn,
        ReportChart::PercentStackedColumn,
        ReportChart::Bar,
        ReportChart::StackedBar,
        ReportChart::PercentStackedBar,
        ReportChart::Combination,
        ReportChart::ClusteredColumn3d,
        ReportChart::StackedColumn3d,
        ReportChart::PercentStackedColumn3d,
        ReportChart::ClusteredBar3d,
        ReportChart::StackedBar3d,
        ReportChart::PercentStackedBar3d,
        ReportChart::Column3d,
        ReportChart::Line3d,
        ReportChart::Area3d,
        ReportChart::StackedArea3d,
        ReportChart::PercentStackedArea3d,
    ];

    pub fn new(data: ReportTimeData) -> Self {
        let period = match data {
            ReportTimeData::CashFlow => ReportPeriod::Quarter,
            _ => ReportPeriod::Week,
        };
        Self {
            costs: ReportCostScope::Combined,
            data,
            period,
            baseline: 0,
            style: if data == ReportTimeData::ResourceCapacity {
                ReportChart::Combination
            } else {
                ReportChart::Line
            },
            scope: ReportTimeScope::Project,
            measures: Vec::new(),
            from: None,
            through: None,
        }
    }

    pub fn measures(&self) -> &[ReportTimeMeasure] {
        let measures = if self.measures.is_empty() {
            self.data.default_measures()
        } else {
            &self.measures
        };
        if self.scope.compares() {
            &measures[..1]
        } else {
            measures
        }
    }

    pub fn valid(&self) -> bool {
        self.baseline <= MAX_BASELINE_SLOT
            && self.styles().contains(&self.style)
            && self.data.supports_scope(&self.scope)
            && self.measures.iter().enumerate().all(|(index, measure)| {
                self.data.available_measures().contains(measure)
                    && !self.measures[..index].contains(measure)
            })
            && self.from.is_none_or(crate::planning::valid_date)
            && self.through.is_none_or(crate::planning::valid_date)
            && self
                .from
                .zip(self.through)
                .is_none_or(|(from, through)| from <= through)
    }

    pub fn styles(&self) -> &'static [ReportChart] {
        if self.data == ReportTimeData::ResourceCapacity {
            &[ReportChart::Combination]
        } else {
            Self::STYLES
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportOutline {
    #[default]
    Detail,
    All,
    ThroughLevel(u8),
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportOrder {
    pub field: ReportField,
    #[serde(default)]
    pub descending: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportQuery {
    pub outline: ReportOutline,
    pub baseline: u8,
    pub sort: Option<ReportOrder>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<ReportField>,
    #[serde(skip_serializing_if = "ReportFilter::is_empty")]
    pub filter: ReportFilter,
}

impl ReportQuery {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }

    fn valid(&self, source: ReportSource) -> bool {
        self.baseline <= MAX_BASELINE_SLOT
            && match self.outline {
                ReportOutline::ThroughLevel(level) => {
                    source.scope() == FieldScope::Task
                        && (1..=crate::MAX_DEPTH + 1).contains(&usize::from(level))
                }
                _ => true,
            }
            && self.sort.is_none_or(|sort| source.supports(sort.field))
            && self.group.is_none_or(|field| source.supports(field))
            && self.filter.valid(source)
    }
}

report_options!(ReportAggregation {
    Rows => "Each row",
    Sum => "Sum by category",
    Average => "Average by category",
});

impl ReportAggregation {
    fn each_row() -> Self {
        Self::Rows
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReportContent {
    Text {
        body: String,
    },
    Metric {
        metric: ReportMetric,
        #[serde(default)]
        baseline: u8,
    },
    Chart {
        series: ReportSeries,
        style: ReportChart,
    },
    DataChart {
        source: ReportSource,
        category: ReportField,
        fields: Vec<ReportField>,
        query: ReportQuery,
        style: ReportChart,
        #[serde(default = "ReportAggregation::each_row")]
        aggregation: ReportAggregation,
    },
    TimeChart {
        #[serde(flatten)]
        chart: ReportTimeChart,
    },
    Shape {
        shape: ReportShape,
        filled: bool,
        stroke: u8,
    },
    Picture {
        picture: ReportPicture,
    },
    Table {
        source: ReportSource,
        fields: Vec<ReportField>,
        skip: u32,
        #[serde(default, skip_serializing_if = "ReportQuery::is_default")]
        query: ReportQuery,
    },
    ProjectTable {
        table: ProjectReportTable,
    },
    ScheduleRisk {
        section: ScheduleRiskSection,
    },
}

report_options!(ScheduleRiskSection {
    FinishCurve => "Schedule risk finish curve",
    Sensitivity => "Schedule risk sensitivity",
    Milestones => "Milestone confidence",
    Procurement => "Procurement availability",
});

impl ReportContent {
    pub fn chart_style(&self) -> Option<ReportChart> {
        match self {
            Self::Chart { style, .. } | Self::DataChart { style, .. } => Some(*style),
            Self::TimeChart { chart } => Some(chart.style),
            _ => None,
        }
    }

    pub fn table(source: ReportSource) -> Self {
        Self::Table {
            source,
            fields: source.default_fields().to_vec(),
            skip: 0,
            query: ReportQuery::default(),
        }
    }

    pub fn chart(series: ReportSeries) -> Self {
        Self::Chart {
            series,
            style: ReportChart::Bar,
        }
    }

    pub fn work_chart() -> Self {
        Self::DataChart {
            source: ReportSource::Tasks,
            category: ReportField::Name,
            fields: vec![
                ReportField::Work,
                ReportField::ActualWork,
                ReportField::RemainingWork,
            ],
            query: ReportQuery {
                outline: ReportOutline::ThroughLevel(1),
                ..ReportQuery::default()
            },
            style: ReportChart::Column,
            aggregation: ReportAggregation::Rows,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::Text { .. } => "Text",
            Self::Metric { .. } => "Metric",
            Self::Chart { .. } | Self::DataChart { .. } => "Chart",
            Self::TimeChart { .. } => "Chart over time",
            Self::Shape { .. } => "Shape",
            Self::Picture { .. } => "Picture",
            Self::Table { .. } => "Table",
            Self::ProjectTable { .. } => "Project data table",
            Self::ScheduleRisk { section } => section.label(),
        }
    }
}

report_options!(ReportTemplate {
    Burndown => "Burndown",
    Overview => "Project overview",
    Upcoming => "Upcoming tasks",
    WorkOverview => "Work overview",
    Cost => "Cost overview",
    Procurement => "Procurement overview",
    CashFlow => "Cash flow",
    CostOverruns => "Cost overruns",
    EarnedValue => "Earned value",
    ResourceCost => "Resource cost overview",
    TaskCost => "Task cost overview",
    Resources => "Resource overview",
    Overallocated => "Overallocated resources",
    Critical => "Critical tasks",
    Late => "Late tasks",
    Milestones => "Milestones",
    Slipping => "Slipping tasks",
    Blank => "Blank",
    Chart => "Chart",
    Table => "Table",
    Comparison => "Comparison",
});

pub fn validate<'a>(reports: impl IntoIterator<Item = &'a Report>) -> Result<(), PlanError> {
    let mut names = BTreeSet::new();
    for report in reports {
        let name = report.name.trim();
        if name.is_empty() || name != report.name || !names.insert(name.to_lowercase()) {
            return Err(PlanError::Invalid(
                "Enter a distinct name for each report.".into(),
            ));
        }
        if report.pages.is_empty() {
            return Err(PlanError::Invalid(
                "A report needs at least one page.".into(),
            ));
        }
        if !report.setup.valid() {
            return Err(PlanError::Invalid(
                "The report margins leave too little space for the page layout.".into(),
            ));
        }
        for block in report.pages.iter().flat_map(|page| &page.blocks) {
            if matches!(block.content, ReportContent::Metric { baseline, .. } if baseline > MAX_BASELINE_SLOT)
            {
                return Err(PlanError::Invalid(
                    "Choose a valid baseline slot for the metric.".into(),
                ));
            }
            if !block.bounds.valid() {
                return Err(PlanError::Invalid(
                    "A report section is outside its page.".into(),
                ));
            }
            if !(8..=24).contains(&block.appearance.text_size)
                || !block.appearance.axis_titles.valid()
                || !block.appearance.chart_heading.valid()
                || matches!(&block.content, ReportContent::Shape { stroke, .. } if !(1..=8).contains(stroke))
            {
                return Err(PlanError::Invalid(
                    "Use a supported report font size and stroke width.".into(),
                ));
            }
            if let ReportContent::Picture { picture } = &block.content
                && (!picture.valid() || !block.appearance.picture.valid())
            {
                return Err(PlanError::Invalid(
                    "The embedded report picture is invalid.".into(),
                ));
            }
            if let ReportContent::Text { body } = &block.content
                && !block.appearance.text_spans.is_empty()
                && !text::valid_spans(body, &block.appearance.text_spans)
            {
                return Err(PlanError::Invalid(
                    "A text box has invalid formatting ranges.".into(),
                ));
            }
            if [false, true].into_iter().any(|secondary| {
                [false, true]
                    .into_iter()
                    .any(|percent| !block.appearance.chart.axis_at(secondary, percent).valid())
            }) {
                return Err(PlanError::Invalid(
                    "Choose valid bounds, intervals, logarithmic base, and decimal places for the value axis."
                        .into(),
                ));
            }
            if !combo::valid(&block.appearance.combo_series) {
                return Err(PlanError::Invalid(
                    "Choose a supported combination style once for each series.".into(),
                ));
            }
            if !block.appearance.chart.slices.valid() {
                return Err(PlanError::Invalid(
                    "Choose a valid first-slice angle and doughnut hole size.".into(),
                ));
            }
            if !block.appearance.chart.data_label_format.valid() {
                return Err(PlanError::Invalid(
                    "Choose a supported data label size.".into(),
                ));
            }
            if !data_labels::valid_overrides(&block.appearance.data_label_overrides) {
                return Err(PlanError::Invalid(
                    "A chart has invalid individual data labels.".into(),
                ));
            }
            if !point_style::valid(&block.appearance.point_styles) {
                return Err(PlanError::Invalid(
                    "Choose a supported outline width and marker size once for each chart point."
                        .into(),
                ));
            }
            if !block.appearance.chart_fills.valid() {
                return Err(PlanError::Invalid(
                    "Choose a valid gradient or picture for the chart fill.".into(),
                ));
            }
            if !series_style::valid(&block.appearance.series_styles) {
                return Err(PlanError::Invalid(
                    "Choose valid style and fill settings once for each chart series.".into(),
                ));
            }
            if !block.appearance.chart.depth.valid() {
                return Err(PlanError::Invalid(
                    "Choose valid rotation, elevation, and depth for the 3-D chart.".into(),
                ));
            }
            if !block.appearance.chart.category_axis.date_axis.valid() {
                return Err(PlanError::Invalid(
                    "The latest date-axis bound must be on or after the earliest date.".into(),
                ));
            }
            if let ReportContent::TimeChart { chart } = &block.content
                && !chart.valid()
            {
                return Err(PlanError::Invalid(
                    "Choose a valid date range and baseline for the chart.".into(),
                ));
            }
            if let ReportContent::Table {
                source,
                fields,
                query,
                ..
            } = &block.content
                && (!query.valid(*source)
                    || fields.is_empty()
                    || !block.appearance.table.valid(fields)
                    || fields.iter().enumerate().any(|(index, field)| {
                        !source.supports(*field) || fields[..index].contains(field)
                    }))
            {
                return Err(PlanError::Invalid(
                    "Choose valid table options and distinct columns for the report data source."
                        .into(),
                ));
            }
            if let ReportContent::ProjectTable { table } = &block.content
                && !table.valid()
            {
                return Err(PlanError::Invalid(
                    "Choose distinct columns and a valid as-of date for the project table.".into(),
                ));
            }
            if let ReportContent::DataChart {
                source,
                category,
                fields,
                query,
                style,
                ..
            } = &block.content
            {
                let unit = fields.first().and_then(|field| field.unit());
                if !query.valid(*source)
                    || !source.supports(*category)
                    || unit.is_none()
                    || fields.iter().enumerate().any(|(index, field)| {
                        field.unit().is_none()
                            || (*style != ReportChart::Combination && field.unit() != unit)
                            || !source.supports(*field)
                            || fields[..index].contains(field)
                    })
                {
                    return Err(PlanError::Invalid(
                        "Choose distinct numeric measures and a valid category. Regular charts use one unit."
                            .into(),
                    ));
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn validate_plan(plan: &Plan) -> Result<(), PlanError> {
    validate(&plan.reports)?;
    if !plan.report_budget.valid() {
        return Err(PlanError::Invalid(
            "The report work or cost budget is out of range.".into(),
        ));
    }
    for (&id, assignment) in &plan.report_budget.assignments {
        if !plan
            .resources
            .pool
            .get(&id)
            .is_some_and(|resource| resource.budget && resource.kind == assignment.kind)
        {
            return Err(PlanError::Invalid(format!(
                "The budget assignment for resource #{id} needs a budget resource of the same type."
            )));
        }
    }
    Ok(())
}
