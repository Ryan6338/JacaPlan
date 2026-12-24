use super::{ReportField, ReportTableFormat, ReportTextAlign};
use crate::{ResourceId, TaskId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportTableRowKey {
    Heading,
    Task(TaskId),
    Resource(ResourceId),
    Group { field: ReportField, label: String },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportTableCellTarget {
    Cell {
        row: ReportTableRowKey,
        field: ReportField,
    },
    Row(ReportTableRowKey),
    Column(ReportField),
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportTableLine {
    pub color: [u8; 3],
    /// Line weight in tenths of a point.
    pub weight: u8,
}

impl ReportTableLine {
    pub const WEIGHTS: std::ops::RangeInclusive<u8> = 5..=40;
}

impl Default for ReportTableLine {
    fn default() -> Self {
        Self {
            color: [90, 112, 142],
            weight: 10,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportTableBorder {
    #[default]
    Inherit,
    Hidden,
    Line(ReportTableLine),
}

impl ReportTableBorder {
    fn over(self, base: Self) -> Self {
        if self == Self::Inherit { base } else { self }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportTableBorders {
    pub top: ReportTableBorder,
    pub right: ReportTableBorder,
    pub bottom: ReportTableBorder,
    pub left: ReportTableBorder,
}

impl ReportTableBorders {
    fn over(self, base: Self) -> Self {
        Self {
            top: self.top.over(base.top),
            right: self.right.over(base.right),
            bottom: self.bottom.over(base.bottom),
            left: self.left.over(base.left),
        }
    }

    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportTableCellStyle {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<[u8; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_color: Option<[u8; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_size: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alignment: Option<ReportTextAlign>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(skip_serializing_if = "ReportTableBorders::is_default")]
    pub borders: ReportTableBorders,
}

impl ReportTableCellStyle {
    pub fn over(self, base: Self) -> Self {
        Self {
            fill: self.fill.or(base.fill),
            text_color: self.text_color.or(base.text_color),
            text_size: self.text_size.or(base.text_size),
            alignment: self.alignment.or(base.alignment),
            bold: self.bold.or(base.bold),
            italic: self.italic.or(base.italic),
            borders: self.borders.over(base.borders),
        }
    }

    fn valid(self) -> bool {
        self.text_size
            .is_none_or(|size| ReportTableFormat::TEXT_SIZES.contains(&size))
            && [
                self.borders.top,
                self.borders.right,
                self.borders.bottom,
                self.borders.left,
            ]
            .into_iter()
            .all(|border| match border {
                ReportTableBorder::Line(line) => ReportTableLine::WEIGHTS.contains(&line.weight),
                _ => true,
            })
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportTableStyle {
    pub target: ReportTableCellTarget,
    pub style: ReportTableCellStyle,
}

impl ReportTableFormat {
    pub fn cell_style(&self, target: &ReportTableCellTarget) -> ReportTableCellStyle {
        self.cell_styles
            .iter()
            .find(|entry| &entry.target == target)
            .map_or_else(ReportTableCellStyle::default, |entry| entry.style)
    }

    pub fn set_cell_style(&mut self, target: ReportTableCellTarget, style: ReportTableCellStyle) {
        let index = self
            .cell_styles
            .iter()
            .position(|entry| entry.target == target);
        match (index, style == ReportTableCellStyle::default()) {
            (Some(index), false) => self.cell_styles[index].style = style,
            (Some(index), true) => {
                self.cell_styles.remove(index);
            }
            (None, false) => self.cell_styles.push(ReportTableStyle { target, style }),
            (None, true) => {}
        }
    }
}

pub(super) fn valid(styles: &[ReportTableStyle]) -> bool {
    styles.iter().enumerate().all(|(index, entry)| {
        !matches!(
            &entry.target,
            ReportTableCellTarget::Cell {
                row: ReportTableRowKey::Group { .. },
                ..
            }
        ) && entry.style.valid()
            && styles[..index]
                .iter()
                .all(|previous| previous.target != entry.target)
    })
}
