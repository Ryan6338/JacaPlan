use super::{
    ReportAppearance, ReportChart, ReportField, ReportSeriesKey, ReportTextSpan, text::valid_spans,
};
use crate::{ResourceId, TaskId};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

report_options!(
    #[derive(Default)]
    ReportDataLabelPosition {
        #[default]
        Automatic => "Automatic",
        Center => "Center",
        InsideEnd => "Inside end",
        InsideBase => "Inside base",
        OutsideEnd => "Outside end",
        Above => "Above",
        Below => "Below",
        Left => "Left",
        Right => "Right",
        Callout => "Callout",
    }
);

impl ReportDataLabelPosition {
    pub fn choices(style: ReportChart) -> &'static [Self] {
        use ReportDataLabelPosition::*;
        if style.circular() {
            &[Automatic, Center, OutsideEnd, Callout]
        } else if style.trend() {
            &[Automatic, Center, Above, Below, Left, Right]
        } else {
            &[Automatic, Center, InsideEnd, InsideBase, OutsideEnd]
        }
    }

    pub fn for_style(self, style: ReportChart) -> Self {
        if Self::choices(style).contains(&self) {
            self
        } else if style.trend() && self == Self::OutsideEnd {
            Self::Above
        } else {
            Self::Automatic
        }
    }
}

report_options!(
    #[derive(Default)]
    ReportLabelSeparator {
        #[default]
        Comma => "Comma",
        Space => "Space",
        Bullet => "Bullet",
        NewLine => "New line",
    }
);

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportDataLabelContent {
    pub value: bool,
    pub category: bool,
    pub series: bool,
    pub percentage: bool,
}

impl ReportDataLabelContent {
    pub fn for_style(style: ReportChart) -> Self {
        Self {
            value: !style.circular(),
            category: false,
            series: false,
            percentage: style.circular(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportDataLabelFormat {
    pub position: ReportDataLabelPosition,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<ReportDataLabelContent>,
    pub separator: ReportLabelSeparator,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<[u8; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background: Option<[u8; 3]>,
}

impl ReportDataLabelFormat {
    pub const SIZES: std::ops::RangeInclusive<u8> = 7..=24;

    pub fn content_for(self, style: ReportChart) -> ReportDataLabelContent {
        self.content
            .unwrap_or_else(|| ReportDataLabelContent::for_style(style))
    }

    pub fn font_size(self, style: ReportChart) -> u8 {
        self.size.unwrap_or(if style.circular() { 9 } else { 8 })
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub(super) fn valid(self) -> bool {
        self.size.is_none_or(|size| Self::SIZES.contains(&size))
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportPointKey {
    Task(TaskId),
    Resource(ResourceId),
    Group { field: ReportField, label: String },
    Period { from: NaiveDate, through: NaiveDate },
    Summary(u8),
    Other,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportChartPointKey {
    pub series: ReportSeriesKey,
    pub point: ReportPointKey,
}

pub type ReportDataLabelKey = ReportChartPointKey;

/// Signed thousandths of the chart frame, measured from the plotted point.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportDataLabelOffset {
    pub x: i16,
    pub y: i16,
}

impl ReportDataLabelOffset {
    const SCALE: i16 = 1000;

    pub fn from_fractions(x: f32, y: f32) -> Self {
        let component =
            |value: f32| (value.clamp(-1.0, 1.0) * f32::from(Self::SCALE)).round() as i16;
        Self {
            x: component(x),
            y: component(y),
        }
    }

    pub fn fractions(self) -> [f32; 2] {
        [self.x, self.y].map(|coordinate| f32::from(coordinate) / f32::from(Self::SCALE))
    }

    fn valid(self) -> bool {
        let range = -Self::SCALE..=Self::SCALE;
        range.contains(&self.x) && range.contains(&self.y)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportDataLabelOverride {
    pub key: ReportDataLabelKey,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<ReportDataLabelOffset>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub text_spans: Vec<ReportTextSpan>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
}

impl ReportAppearance {
    pub fn data_label_override(
        &self,
        key: &ReportDataLabelKey,
    ) -> Option<&ReportDataLabelOverride> {
        self.data_label_overrides
            .iter()
            .find(|entry| &entry.key == key)
    }

    pub fn set_data_label_override(
        &mut self,
        key: ReportDataLabelKey,
        text: Option<String>,
        offset: Option<ReportDataLabelOffset>,
    ) {
        self.edit_data_label(key, |entry| {
            if entry.text != text {
                entry.text_spans.clear();
            }
            entry.text = text;
            entry.offset = offset;
        });
    }

    pub fn edit_data_label(
        &mut self,
        key: ReportDataLabelKey,
        edit: impl FnOnce(&mut ReportDataLabelOverride),
    ) {
        let index = self
            .data_label_overrides
            .iter()
            .position(|entry| entry.key == key);
        let mut label = index.map_or(
            ReportDataLabelOverride {
                key,
                text: None,
                offset: None,
                text_spans: Vec::new(),
                hidden: false,
            },
            |index| self.data_label_overrides[index].clone(),
        );
        edit(&mut label);
        if label
            .text
            .as_ref()
            .is_some_and(|text| text.trim().is_empty())
        {
            label.text = None;
        }
        if label.text.is_none() {
            label.text_spans.clear();
        }
        if label.text.is_none() && label.offset.is_none() && !label.hidden {
            if let Some(index) = index {
                self.data_label_overrides.remove(index);
            }
        } else if let Some(index) = index {
            self.data_label_overrides[index] = label;
        } else {
            self.data_label_overrides.push(label);
        }
    }
}

pub(super) fn valid_overrides(entries: &[ReportDataLabelOverride]) -> bool {
    entries.iter().enumerate().all(|(index, entry)| {
        (entry.text.is_some() || entry.offset.is_some() || entry.hidden)
            && entry.offset.is_none_or(ReportDataLabelOffset::valid)
            && entry
                .text
                .as_deref()
                .map_or(entry.text_spans.is_empty(), |text| {
                    valid_spans(text, &entry.text_spans)
                })
            && entries[..index].iter().all(|other| other.key != entry.key)
    })
}
