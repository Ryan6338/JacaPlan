use super::{ReportChart, ReportField, ReportSeries, ReportTimeMeasure};
use crate::{Plan, ResourceId, TaskId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportComboAxis {
    #[default]
    Automatic,
    Primary,
    Secondary,
}

impl ReportComboAxis {
    pub const ALL: &'static [Self] = &[Self::Automatic, Self::Primary, Self::Secondary];

    pub fn label(self) -> &'static str {
        match self {
            Self::Automatic => "Automatic",
            Self::Primary => "Left axis",
            Self::Secondary => "Right axis",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportSeriesKey {
    Summary(ReportSeries),
    Field(ReportField),
    Measure(ReportTimeMeasure),
    Task(TaskId),
    Resource(ResourceId),
}

impl ReportSeriesKey {
    pub fn name(self, plan: &Plan) -> &str {
        match self {
            Self::Summary(series) => series.label(),
            Self::Field(field) => field.name(plan),
            Self::Measure(measure) => measure.label(),
            Self::Task(id) => plan
                .index(id)
                .map_or("Missing task", |index| plan.tasks[index].name.as_str()),
            Self::Resource(id) => plan
                .resources
                .pool
                .get(&id)
                .map_or("Missing resource", |resource| resource.name.as_str()),
        }
    }

    pub fn time_unit(self, default: &str) -> &str {
        match self {
            Self::Measure(measure) => measure.capacity_unit().unwrap_or(default),
            _ => default,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportComboSeries {
    pub series: ReportSeriesKey,
    pub style: ReportChart,
    #[serde(default)]
    pub axis: ReportComboAxis,
}

impl ReportComboSeries {
    pub fn default_for(series: ReportSeriesKey, position: usize) -> Self {
        let style = match series {
            ReportSeriesKey::Measure(measure) if measure.capacity_unit() == Some("hours") => {
                ReportChart::Column
            }
            ReportSeriesKey::Measure(measure) if measure.capacity_unit() == Some("%") => {
                ReportChart::Line
            }
            _ if position == 0 => ReportChart::Column,
            _ => ReportChart::Line,
        };
        Self {
            series,
            style,
            axis: ReportComboAxis::Automatic,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResolvedComboSeries<'a> {
    pub style: ReportChart,
    pub secondary: bool,
    pub unit: &'a str,
}

pub fn resolve_combo<'a>(
    series: &[(ReportSeriesKey, &'a str)],
    overrides: &[ReportComboSeries],
) -> Vec<ResolvedComboSeries<'a>> {
    let prepared: Vec<_> = series
        .iter()
        .enumerate()
        .map(|(position, &(key, unit))| {
            let format = overrides
                .iter()
                .find(|format| format.series == key)
                .copied()
                .unwrap_or_else(|| ReportComboSeries::default_for(key, position));
            (format, if format.style.normalized() { "%" } else { unit })
        })
        .collect();
    let primary = prepared
        .iter()
        .find(|(format, _)| format.axis == ReportComboAxis::Primary)
        .or_else(|| {
            prepared
                .iter()
                .find(|(format, _)| format.axis == ReportComboAxis::Automatic)
        })
        .map(|&(_, unit)| unit);
    prepared
        .into_iter()
        .map(|(format, unit)| ResolvedComboSeries {
            style: format.style,
            secondary: match format.axis {
                ReportComboAxis::Automatic => primary.is_some_and(|primary| primary != unit),
                ReportComboAxis::Primary => false,
                ReportComboAxis::Secondary => true,
            },
            unit,
        })
        .collect()
}

pub(super) fn valid(overrides: &[ReportComboSeries]) -> bool {
    overrides.iter().enumerate().all(|(index, format)| {
        ReportChart::COMBINATION_STYLES.contains(&format.style)
            && overrides[..index]
                .iter()
                .all(|previous| previous.series != format.series)
    })
}
