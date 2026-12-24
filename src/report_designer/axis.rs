use super::{Palette, option_picker};
use chrono::NaiveDate;
use eframe::egui::{TextEdit, Ui};
use jacaplan_core::report::{
    ReportAxisCrossing, ReportAxisNumber, ReportAxisUnits, ReportCategoryAxis,
    ReportCategoryAxisType, ReportCategoryLabels, ReportDateAxis, ReportDateUnit, ReportTickMark,
    ReportValueAxis,
};
use std::num::NonZeroU16;

#[derive(Clone, Copy, PartialEq)]
enum Crossing {
    Automatic,
    Minimum,
    Maximum,
    Custom,
}

impl Crossing {
    const ALL: &'static [Self] = &[Self::Automatic, Self::Minimum, Self::Maximum, Self::Custom];

    fn label(self) -> &'static str {
        match self {
            Self::Automatic => "Automatic crossing",
            Self::Minimum => "At minimum",
            Self::Maximum => "At maximum",
            Self::Custom => "At specified position",
        }
    }

    fn from_axis<T>(crossing: ReportAxisCrossing<T>) -> Self {
        match crossing {
            ReportAxisCrossing::Automatic => Self::Automatic,
            ReportAxisCrossing::Minimum => Self::Minimum,
            ReportAxisCrossing::Maximum => Self::Maximum,
            ReportAxisCrossing::At(_) => Self::Custom,
        }
    }

    fn with<T>(self, value: impl FnOnce() -> T) -> ReportAxisCrossing<T> {
        match self {
            Self::Automatic => ReportAxisCrossing::Automatic,
            Self::Minimum => ReportAxisCrossing::Minimum,
            Self::Maximum => ReportAxisCrossing::Maximum,
            Self::Custom => ReportAxisCrossing::At(value()),
        }
    }
}

pub(super) fn category(
    ui: &mut Ui,
    axis: &mut ReportCategoryAxis,
    three_dimensional: bool,
    date_source: bool,
) {
    if date_source {
        option_picker(
            ui,
            "Axis type",
            &mut axis.axis_type,
            ReportCategoryAxisType::ALL,
            ReportCategoryAxisType::label,
        );
        if axis.axis_type.uses_dates(true) {
            option_picker(
                ui,
                "Date base unit",
                &mut axis.date_unit,
                ReportDateUnit::ALL,
                ReportDateUnit::label,
            );
        }
    }
    option_picker(
        ui,
        "Category labels",
        &mut axis.labels,
        ReportCategoryLabels::ALL,
        ReportCategoryLabels::label,
    );
    if axis.labels != ReportCategoryLabels::Hidden {
        interval(ui, "Label every", &mut axis.label_interval);
    }
    option_picker(
        ui,
        "Category tick marks",
        &mut axis.ticks,
        ReportTickMark::ALL,
        ReportTickMark::label,
    );
    if axis.ticks != ReportTickMark::None {
        interval(ui, "Tick every", &mut axis.tick_interval);
    }
    ui.checkbox(&mut axis.reverse, "Reverse category order");
    if !three_dimensional && !axis.axis_type.uses_dates(date_source) {
        let mut mode = Crossing::from_axis(axis.value_crossing);
        option_picker(
            ui,
            "Value axis crosses",
            &mut mode,
            Crossing::ALL,
            Crossing::label,
        );
        axis.value_crossing = mode.with(|| {
            let mut position = match axis.value_crossing {
                ReportAxisCrossing::At(value) => value,
                _ => NonZeroU16::MIN,
            };
            interval(ui, "Category number", &mut position);
            position
        });
    }
}

pub(super) fn optional_date(text: &str) -> Option<Option<NaiveDate>> {
    let text = text.trim();
    if text.is_empty() {
        Some(None)
    } else {
        text.parse().ok().map(Some)
    }
}

pub(super) struct DateEditor {
    minimum: String,
    maximum: String,
    crossing: Crossing,
    crossing_date: String,
    crossing_configured: bool,
    supports_crossing: bool,
}

impl DateEditor {
    pub fn new(axis: ReportDateAxis, supports_crossing: bool) -> Self {
        let text =
            |value: Option<NaiveDate>| value.map_or_else(String::new, |date| date.to_string());
        Self {
            minimum: text(axis.minimum),
            maximum: text(axis.maximum),
            crossing: Crossing::from_axis(axis.value_crossing.unwrap_or_default()),
            crossing_date: match axis.value_crossing {
                Some(ReportAxisCrossing::At(date)) => date.to_string(),
                _ => String::new(),
            },
            supports_crossing,
            crossing_configured: axis.value_crossing.is_some(),
        }
    }

    pub fn show(&mut self, ui: &mut Ui) -> bool {
        ui.heading("Date axis bounds");
        for (label, text) in [
            ("Earliest date", &mut self.minimum),
            ("Latest date", &mut self.maximum),
        ] {
            let label = ui.label(label);
            ui.add(TextEdit::singleline(text).hint_text("Automatic · YYYY-MM-DD"))
                .labelled_by(label.id);
        }
        if self.supports_crossing {
            let previous = self.crossing;
            option_picker(
                ui,
                "Value axis crosses",
                &mut self.crossing,
                Crossing::ALL,
                Crossing::label,
            );
            self.crossing_configured |= previous != self.crossing;
            if self.crossing == Crossing::Custom {
                let label = ui.label("Crossing date");
                ui.add(TextEdit::singleline(&mut self.crossing_date).hint_text("YYYY-MM-DD"))
                    .labelled_by(label.id);
            }
        }
        if ui.button("Reset to automatic").clicked() {
            self.minimum.clear();
            self.maximum.clear();
            if self.supports_crossing {
                self.crossing = Crossing::Automatic;
                self.crossing_configured = true;
                self.crossing_date.clear();
            }
        }
        match self.value() {
            Ok(_) => true,
            Err(error) => {
                ui.colored_label(Palette::ui(ui).critical_text, error);
                false
            }
        }
    }

    pub fn value(&self) -> Result<ReportDateAxis, &'static str> {
        let minimum =
            optional_date(&self.minimum).ok_or("Use YYYY-MM-DD for the earliest date.")?;
        let maximum = optional_date(&self.maximum).ok_or("Use YYYY-MM-DD for the latest date.")?;
        let value_crossing = if !self.crossing_configured {
            None
        } else if self.crossing == Crossing::Custom {
            Some(ReportAxisCrossing::At(
                optional_date(&self.crossing_date)
                    .flatten()
                    .ok_or("Enter a crossing date as YYYY-MM-DD.")?,
            ))
        } else {
            Some(self.crossing.with(|| unreachable!()))
        };
        let axis = ReportDateAxis {
            minimum,
            maximum,
            value_crossing,
        };
        axis.valid()
            .then_some(axis)
            .ok_or("The latest date must be on or after the earliest date.")
    }
}

fn interval(ui: &mut Ui, label: &str, interval: &mut NonZeroU16) {
    ui.horizontal(|ui| {
        let label = ui.label(label);
        let mut value = interval.get();
        if ui
            .add(eframe::egui::DragValue::new(&mut value).range(1..=u16::MAX))
            .labelled_by(label.id)
            .changed()
            && let Some(value) = NonZeroU16::new(value)
        {
            *interval = value;
        }
    });
}

pub(super) struct Editor {
    minimum: String,
    maximum: String,
    major_unit: String,
    minor_unit: String,
    major_ticks: ReportTickMark,
    minor_ticks: ReportTickMark,
    logarithmic: bool,
    log_base: String,
    crossing: Crossing,
    crossing_value: String,
    decimals: String,
    display_units: ReportAxisUnits,
    reverse: bool,
}

impl Default for Editor {
    fn default() -> Self {
        Self::from(ReportValueAxis::default())
    }
}

impl From<ReportValueAxis> for Editor {
    fn from(axis: ReportValueAxis) -> Self {
        let input = |bound: Option<ReportAxisNumber>| {
            bound.map_or_else(String::new, |value| value.get().to_string())
        };
        Self {
            minimum: input(axis.minimum),
            maximum: input(axis.maximum),
            major_unit: input(axis.major_unit),
            minor_unit: input(axis.minor_unit),
            major_ticks: axis.major_ticks,
            minor_ticks: axis.minor_ticks,
            logarithmic: axis.log_base.is_some(),
            log_base: input(axis.log_base),
            crossing: Crossing::from_axis(axis.category_crossing),
            crossing_value: match axis.category_crossing {
                ReportAxisCrossing::At(value) => value.get().to_string(),
                _ => String::new(),
            },
            decimals: axis
                .decimals
                .map_or_else(String::new, |value| value.to_string()),
            display_units: axis.display_units,
            reverse: axis.reverse,
        }
    }
}

impl Editor {
    pub fn show(&mut self, ui: &mut Ui, secondary: bool, percentage: bool) -> bool {
        ui.heading(if secondary {
            "Right value axis"
        } else {
            "Value axis"
        });
        ui.label(if self.logarithmic && percentage {
            "Enter positive bounds in percentage points."
        } else if self.logarithmic {
            "Enter positive bounds in the chart’s original units."
        } else if percentage {
            "Enter bounds and intervals in percentage points."
        } else {
            "Enter bounds and intervals in the chart’s original units."
        });
        ui.checkbox(&mut self.logarithmic, "Logarithmic scale");
        if self.logarithmic {
            let label = ui.label("Logarithm base");
            ui.add(TextEdit::singleline(&mut self.log_base).hint_text("10"))
                .labelled_by(label.id);
        }
        for (label, value, available) in [
            ("Minimum", &mut self.minimum, true),
            ("Maximum", &mut self.maximum, true),
            ("Major interval", &mut self.major_unit, !self.logarithmic),
            ("Decimal places", &mut self.decimals, true),
        ] {
            if !available {
                continue;
            }
            let label = ui.label(label);
            ui.add(TextEdit::singleline(value).hint_text("Automatic"))
                .labelled_by(label.id);
        }
        if !percentage {
            option_picker(
                ui,
                "Display units",
                &mut self.display_units,
                ReportAxisUnits::ALL,
                ReportAxisUnits::label,
            );
        }
        option_picker(
            ui,
            "Major tick marks",
            &mut self.major_ticks,
            ReportTickMark::ALL,
            ReportTickMark::label,
        );
        option_picker(
            ui,
            "Minor tick marks",
            &mut self.minor_ticks,
            ReportTickMark::ALL,
            ReportTickMark::label,
        );
        if !self.logarithmic
            && (self.minor_ticks != ReportTickMark::None || !self.minor_unit.trim().is_empty())
        {
            let label = ui.label("Minor interval");
            ui.add(TextEdit::singleline(&mut self.minor_unit).hint_text("Automatic"))
                .labelled_by(label.id);
        }
        ui.checkbox(&mut self.reverse, "Reverse value order");
        ui.collapsing("Axis crossing", |ui| {
            option_picker(
                ui,
                "Category axis crosses",
                &mut self.crossing,
                Crossing::ALL,
                Crossing::label,
            );
            if self.crossing == Crossing::Custom {
                let label = ui.label("Crossing value");
                ui.add(TextEdit::singleline(&mut self.crossing_value))
                    .labelled_by(label.id);
            }
        });
        if ui.button("Reset to automatic").clicked() {
            *self = Self::default();
        }
        match self.value() {
            Ok(_) => true,
            Err(error) => {
                ui.colored_label(Palette::ui(ui).critical_text, error);
                false
            }
        }
    }

    pub fn value(&self) -> Result<ReportValueAxis, &'static str> {
        let bound = |input: &str| {
            let input = input.trim();
            if input.is_empty() {
                Ok(None)
            } else {
                let value = input
                    .parse::<f64>()
                    .map_err(|_| "Enter numbers or leave fields blank for automatic values.")?;
                ReportAxisNumber::try_from(value).map(Some)
            }
        };
        let minimum = bound(&self.minimum)?;
        let maximum = bound(&self.maximum)?;
        let log_base = if self.logarithmic {
            if [minimum, maximum]
                .into_iter()
                .flatten()
                .any(|value| value.get() <= 0.0)
            {
                return Err("A logarithmic scale requires positive bounds.");
            }
            let base =
                bound(&self.log_base)?.unwrap_or_else(|| ReportAxisNumber::try_from(10.0).unwrap());
            if base.get() < ReportValueAxis::MIN_LOG_BASE {
                return Err("The logarithm base must be at least 2.");
            }
            Some(base)
        } else {
            None
        };
        if matches!((minimum, maximum), (Some(minimum), Some(maximum)) if minimum >= maximum) {
            return Err("Maximum must be greater than minimum.");
        }
        let interval = |input: &str, error| {
            if self.logarithmic {
                return Ok(bound(input).ok().flatten().filter(|unit| unit.get() > 0.0));
            }
            let value = bound(input)?;
            if value.is_some_and(|unit| unit.get() <= 0.0) {
                Err(error)
            } else {
                Ok(value)
            }
        };
        let major_unit = interval(&self.major_unit, "The major interval must be positive.")?;
        let minor_unit = interval(&self.minor_unit, "The minor interval must be positive.")?;
        let decimal_input = self.decimals.trim();
        let decimals = if decimal_input.is_empty() {
            None
        } else {
            Some(
                decimal_input
                    .parse::<u8>()
                    .ok()
                    .filter(|&value| value <= ReportValueAxis::MAX_DECIMALS)
                    .ok_or("Enter 0 to 12 decimal places, or leave the field blank.")?,
            )
        };
        let crossing_value = if self.crossing == Crossing::Custom {
            let value = bound(&self.crossing_value)?.ok_or("Enter a crossing value.")?;
            if log_base.is_some() && value.get() <= 0.0 {
                return Err("A logarithmic crossing requires a positive value.");
            }
            Some(value)
        } else {
            None
        };
        Ok(ReportValueAxis {
            minimum,
            maximum,
            major_unit,
            minor_unit,
            major_ticks: self.major_ticks,
            minor_ticks: self.minor_ticks,
            log_base,
            category_crossing: self.crossing.with(|| crossing_value.unwrap()),
            decimals,
            display_units: self.display_units,
            reverse: self.reverse,
        })
    }
}
