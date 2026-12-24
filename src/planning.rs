use crate::{
    resources::{decimal, rate_decimal},
    workspace::DialogHighlights,
};
use chrono::{Datelike, Month, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use eframe::egui::{self, Ui};
use jacaplan_core::{
    Accrual, ActualWork, AssignmentProgress, CalendarException, CapacityPeriod, Command,
    LevelOptions, LevelScope, MAX_MONEY, MAX_UNITS, MonthItem, MonthPosition, Plan, RateTable,
    Rates, Repeat, RepeatUnit, Resource, ResourceId, ResourceKind, Session, Shift,
    StatusReschedule, TaskId, TaskPlanning, WorkDuration, WorkingCalendar,
    scenarios::{Change, Comparison},
    server_api::PresenceResourceField,
};
use std::collections::{BTreeMap, BTreeSet};

fn date(text: &str) -> Result<NaiveDate, String> {
    crate::locale::project_date(text)
        .ok_or_else(|| format!("Use a date such as 25 Jan or YYYY-MM-DD ({text})."))
}

fn optional<T>(
    text: &str,
    parse: impl FnOnce(&str) -> Result<T, String>,
) -> Result<Option<T>, String> {
    if text.trim().is_empty() {
        Ok(None)
    } else {
        parse(text.trim()).map(Some)
    }
}

fn work_text(value: Option<WorkDuration>, units: jacaplan_core::WorkTimeUnits) -> String {
    value.map_or_else(String::new, |value| {
        value.display_with_units(units).to_string()
    })
}

fn actual_time(text: &str) -> Result<NaiveDateTime, String> {
    crate::parse_task_datetime(text)
}

fn effective_time(text: &str) -> Result<NaiveDateTime, String> {
    date(text)
        .map(|date| date.and_time(NaiveTime::MIN))
        .or_else(|_| actual_time(text))
}

fn time_text(time: Option<NaiveDateTime>) -> String {
    time.map_or_else(String::new, |time| {
        crate::locale::get().input_date_time(time)
    })
}

fn text(ui: &mut Ui, input: &mut String, hint: &str, width: f32) {
    ui.add(
        egui::TextEdit::singleline(input)
            .vertical_align(egui::Align::Center)
            .hint_text(hint)
            .desired_width(width),
    );
}

fn labelled_text(ui: &mut Ui, name: &str, input: &mut String, hint: &str, width: f32) {
    let label = ui.label(name);
    ui.add(
        egui::TextEdit::singleline(input)
            .vertical_align(egui::Align::Center)
            .hint_text(hint)
            .desired_width(width),
    )
    .labelled_by(label.id);
}

fn calendar_choice(
    ui: &mut Ui,
    id: &str,
    selection: &mut Option<String>,
    names: impl Iterator<Item = String>,
    default: &str,
) -> egui::Response {
    crate::menu::combo(id)
        .selected_text(selection.as_deref().unwrap_or(default))
        .show_ui(ui, |ui| {
            ui.selectable_value(selection, None, default);
            for name in names {
                ui.selectable_value(selection, Some(name.clone()), name);
            }
        })
        .response
}

fn table_choice(ui: &mut Ui, id: &str, table: &mut RateTable) {
    crate::menu::combo(id)
        .selected_text(format!("{table:?}"))
        .show_ui(ui, |ui| {
            for candidate in RateTable::ALL {
                ui.selectable_value(table, candidate, format!("{candidate:?}"));
            }
        });
}

fn shifts_text(shifts: &[Shift]) -> String {
    fn time(minute: u16) -> String {
        format!("{:02}:{:02}", minute / 60, minute % 60)
    }
    shifts
        .iter()
        .map(|slot| format!("{}-{}", time(slot.start), time(slot.finish)))
        .collect::<Vec<_>>()
        .join(", ")
}

fn shifts(value: &str) -> Result<Vec<Shift>, String> {
    fn minute(time: &str) -> Result<u16, String> {
        if time.trim() == "24:00" {
            return Ok(1440);
        }
        NaiveTime::parse_from_str(time.trim(), "%H:%M")
            .map(|time| (time.num_seconds_from_midnight() / 60) as u16)
            .map_err(|_| format!("Invalid shift time {time}. Use HH:MM."))
    }
    if value.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut shifts = value
        .split(',')
        .map(|span| {
            let (from, to) = span
                .split_once('-')
                .ok_or("Use a start and finish such as 08:00-12:00.")?;
            Ok(Shift {
                start: minute(from)?,
                finish: minute(to)?,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    shifts.sort_unstable();
    Ok(shifts)
}

#[derive(Default)]
struct ExceptionDraft {
    name: String,
    from: String,
    through: String,
    every: u16,
    unit: RepeatUnit,
    occurrences: Option<u32>,
    hours: String,
}

impl ExceptionDraft {
    fn repeat(&self) -> Option<Repeat> {
        (self.every > 0).then_some(Repeat {
            every: self.every,
            unit: self.unit,
            occurrences: self.occurrences,
        })
    }
}

fn month_position_fields(ui: &mut Ui, position: &mut MonthPosition, item: &mut MonthItem) {
    crate::menu::combo("exception-position")
        .selected_text(position.label())
        .show_ui(ui, |ui| {
            for value in MonthPosition::ALL {
                ui.selectable_value(position, value, value.label());
            }
        });
    crate::menu::combo("exception-day")
        .selected_text(item.label())
        .show_ui(ui, |ui| {
            for value in MonthItem::ALL {
                ui.selectable_value(item, value, value.label());
            }
        });
}

#[derive(Default)]
pub(super) struct CalendarDraft {
    week: [Option<String>; 7],
    exceptions: Vec<ExceptionDraft>,
}

impl CalendarDraft {
    pub(super) fn new(calendar: &WorkingCalendar) -> Self {
        Self {
            week: calendar
                .week
                .each_ref()
                .map(|slot| slot.as_deref().map(shifts_text)),
            exceptions: calendar
                .exceptions
                .iter()
                .map(|rule| ExceptionDraft {
                    name: rule.name.clone(),
                    from: rule.from.to_string(),
                    through: rule.through.to_string(),
                    every: rule.repeat.map_or(0, |repeat| repeat.every),
                    unit: rule.repeat.map_or(RepeatUnit::Days, |repeat| repeat.unit),
                    occurrences: rule.repeat.and_then(|repeat| repeat.occurrences),
                    hours: shifts_text(&rule.shifts),
                })
                .collect(),
        }
    }

    pub(super) fn value(&self) -> Result<WorkingCalendar, String> {
        let mut week = std::array::from_fn(|_| None);
        for (entry, value) in week.iter_mut().zip(&self.week) {
            *entry = value.as_deref().map(shifts).transpose()?;
        }
        let exceptions = self
            .exceptions
            .iter()
            .map(|rule| {
                let from = date(&rule.from)?;
                let repeat = rule.repeat();
                let through = if let Some(repeat) = repeat
                    && let Some(count) = repeat.occurrences
                {
                    repeat.occurrence_date(from, count).ok_or_else(|| {
                        format!(
                            "The occurrence count for {} exceeds the supported date range.",
                            rule.name
                        )
                    })?
                } else {
                    date(&rule.through)?
                };
                Ok(CalendarException {
                    name: rule.name.trim().to_owned(),
                    from,
                    through,
                    repeat,
                    shifts: shifts(&rule.hours)?,
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(WorkingCalendar { week, exceptions })
    }

    pub(super) fn show(&mut self, ui: &mut Ui) {
        ui.label("Override working hours using intervals such as 08:00-12:00, 13:00-17:00. Leave an overridden day blank to make it nonworking.");
        egui::Grid::new("working-week").show(ui, |ui| {
            for (day, value) in ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
                .into_iter()
                .zip(&mut self.week)
            {
                let mut overridden = value.is_some();
                if ui.checkbox(&mut overridden, day).changed() {
                    *value = overridden.then(|| "08:00-12:00, 13:00-17:00".into());
                }
                if let Some(value) = value {
                    text(ui, value, "Nonworking", 280.0);
                } else {
                    ui.label("Inherited");
                }
                ui.end_row();
            }
        });
        ui.label("Exceptions override regular working hours. Only dates within the specified range are affected.");
        let mut remove = None;
        for (index, rule) in self.exceptions.iter_mut().enumerate() {
            ui.push_id(index, |ui| {
                ui.horizontal_wrapped(|ui| {
                    text(ui, &mut rule.name, "Exception name", 130.0);
                    text(ui, &mut rule.from, "From YYYY-MM-DD", 112.0);
                    if rule.every == 0 || rule.occurrences.is_none() {
                        text(ui, &mut rule.through, "Through YYYY-MM-DD", 132.0);
                    }
                    if ui.button("Remove").clicked() {
                        remove = Some(index);
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    text(ui, &mut rule.hours, "Hours or blank for nonworking", 242.0);
                    ui.label("Repeat every");
                    ui.add(egui::DragValue::new(&mut rule.every).range(0..=u16::MAX))
                        .on_hover_text(
                            "0 applies to every date in the interval without recurrence.",
                        );
                    crate::menu::combo("repeat-unit")
                        .selected_text(rule.unit.label())
                        .show_ui(ui, |ui| {
                            for mut unit in RepeatUnit::ALL {
                                let selected = std::mem::discriminant(&unit)
                                    == std::mem::discriminant(&rule.unit);
                                if ui.selectable_label(selected, unit.label()).clicked()
                                    && !selected
                                {
                                    if let RepeatUnit::YearlyPosition { month, .. } = &mut unit
                                        && let Ok(start) = date(&rule.from)
                                    {
                                        *month = start.month() as u8;
                                    }
                                    rule.unit = unit;
                                    rule.every = rule.every.max(1);
                                }
                            }
                        });
                });
                if rule.every > 0 {
                    ui.horizontal_wrapped(|ui| {
                        let mut counted = rule.occurrences.is_some();
                        if ui.checkbox(&mut counted, "End after occurrences").changed() {
                            if counted {
                                rule.occurrences = Some(1);
                            } else {
                                if let Some(repeat) = rule.repeat()
                                    && let Some(count) = rule.occurrences
                                    && let Ok(from) = date(&rule.from)
                                    && let Some(through) = repeat.occurrence_date(from, count)
                                {
                                    rule.through = through.to_string();
                                }
                                rule.occurrences = None;
                            }
                        }
                        if let Some(count) = &mut rule.occurrences {
                            ui.add(egui::DragValue::new(count).range(1..=u32::MAX));
                        }
                    });
                    match &mut rule.unit {
                        RepeatUnit::MonthlyPosition { position, item } => {
                            ui.horizontal_wrapped(|ui| {
                                month_position_fields(ui, position, item);
                            });
                        }
                        RepeatUnit::YearlyPosition {
                            month,
                            position,
                            item,
                        } => {
                            ui.horizontal_wrapped(|ui| {
                                let selected = Month::try_from(*month)
                                    .map_or("Select month", |value| value.name());
                                crate::menu::combo("exception-month")
                                    .selected_text(selected)
                                    .show_ui(ui, |ui| {
                                        for number in 1..=12 {
                                            ui.selectable_value(
                                                month,
                                                number,
                                                Month::try_from(number).unwrap().name(),
                                            );
                                        }
                                    });
                                month_position_fields(ui, position, item);
                            });
                        }
                        _ => {}
                    }
                }
            });
        }
        if let Some(index) = remove {
            self.exceptions.remove(index);
        }
        if ui.button("+ Exception").clicked() {
            self.exceptions.push(ExceptionDraft::default());
        }
    }
}

pub(super) struct CalendarLibrary {
    calendars: Vec<(String, CalendarDraft)>,
    active: Option<String>,
}

impl CalendarLibrary {
    pub fn new(plan: &Plan) -> Self {
        Self {
            calendars: plan
                .resources
                .calendars
                .iter()
                .map(|(name, calendar)| (name.clone(), CalendarDraft::new(calendar)))
                .collect(),
            active: plan.resources.project_calendar.clone(),
        }
    }

    pub fn show(&mut self, ui: &mut Ui) -> Result<Command, String> {
        ui.heading("Base calendars");
        ui.horizontal(|ui| {
            ui.label("Project calendar");
            calendar_choice(
                ui,
                "active-calendar",
                &mut self.active,
                self.calendars
                    .iter()
                    .map(|(name, _)| name.trim().to_owned()),
                "Project working week",
            );
        });
        let mut remove = None;
        for (index, (name, calendar)) in self.calendars.iter_mut().enumerate() {
            ui.push_id(index, |ui| {
                egui::CollapsingHeader::new(if name.trim().is_empty() {
                    "New calendar"
                } else {
                    name.as_str()
                })
                .default_open(true)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let old = name.trim().to_owned();
                        text(ui, name, "Calendar name", 224.0);
                        if self.active.as_deref() == Some(old.as_str()) {
                            self.active = Some(name.trim().to_owned());
                        }
                        if ui.button("Remove").clicked() {
                            remove = Some(index);
                        }
                    });
                    calendar.show(ui);
                });
            });
        }
        if let Some(index) = remove {
            let (name, _) = self.calendars.remove(index);
            if self.active.as_deref() == Some(name.trim()) {
                self.active = None;
            }
        }
        if ui.button("+ Base calendar").clicked() {
            self.calendars
                .push((String::new(), CalendarDraft::default()));
        }
        let mut calendars = BTreeMap::new();
        for (name, calendar) in &self.calendars {
            if name.trim().is_empty() {
                return Err("Enter a name for the new calendar.".into());
            }
            if calendars
                .insert(name.trim().to_owned(), calendar.value()?)
                .is_some()
            {
                return Err(format!("Calendar {name} occurs twice."));
            }
        }
        Ok(Command::SetCalendars {
            calendars,
            active: self.active.clone(),
        })
    }
}

pub(super) struct StatusDraft {
    date: String,
    reschedule: StatusReschedule,
}

impl StatusDraft {
    pub fn new(plan: &Plan) -> Self {
        Self {
            date: plan
                .resources
                .status_date
                .map_or_else(String::new, |date| date.to_string()),
            reschedule: plan.resources.status_reschedule(),
        }
    }

    pub fn show(&mut self, ui: &mut Ui) -> Result<Command, String> {
        ui.heading("Status date");
        ui.label("Use the status date to move unfinished work forward. Posted work and actual dates stay fixed.");
        text(ui, &mut self.date, "YYYY-MM-DD", 160.0);
        for (mode, label) in [
            (StatusReschedule::KeepSchedule, "Keep current schedule"),
            (
                StatusReschedule::FromStatusDate,
                "Move remaining work from the status date",
            ),
            (
                StatusReschedule::AfterStatusDate,
                "Move remaining work after the status date",
            ),
        ] {
            ui.radio_value(&mut self.reschedule, mode, label);
        }
        Ok(Command::SetStatus {
            date: optional(&self.date, date)?,
            reschedule: self.reschedule,
        })
    }
}

pub(super) struct CapacityDraft {
    periods: Vec<(String, String, u32)>,
}

impl CapacityDraft {
    pub(super) fn new(periods: &[CapacityPeriod]) -> Self {
        Self {
            periods: periods
                .iter()
                .map(|row| (row.from.to_string(), row.through.to_string(), row.units))
                .collect(),
        }
    }

    pub(super) fn value(&self) -> Result<Vec<CapacityPeriod>, String> {
        let mut periods = self
            .periods
            .iter()
            .map(|(from, through, units)| {
                Ok(CapacityPeriod {
                    from: date(from)?,
                    through: date(through)?,
                    units: *units,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        periods.sort_unstable_by_key(|period| period.from);
        Ok(periods)
    }

    pub(super) fn show(&mut self, ui: &mut Ui, default_date: NaiveDate, default_units: u32) {
        ui.label("Dated capacity overrides max units for the specified dates.");
        let mut remove = None;
        for (index, (from, through, units)) in self.periods.iter_mut().enumerate() {
            ui.push_id(index, |ui| {
                ui.horizontal_wrapped(|ui| {
                    text(ui, from, "From YYYY-MM-DD", 120.0);
                    text(ui, through, "Through YYYY-MM-DD", 130.0);
                    let mut value = u64::from(*units);
                    decimal(ui, &mut value, 100, 2, 0, u64::from(MAX_UNITS), "%");
                    *units = value as u32;
                    if ui.button("Remove").clicked() {
                        remove = Some(index);
                    }
                })
            });
        }
        if let Some(index) = remove {
            self.periods.remove(index);
        }
        if ui.button("+ Capacity period").clicked() {
            let date = default_date.to_string();
            self.periods.push((date.clone(), date, default_units));
        }
    }
}

pub(super) struct ResourceDetails {
    calendar: CalendarDraft,
    capacity: CapacityDraft,
    rates: Vec<(RateTable, String, Rates)>,
}

impl ResourceDetails {
    pub fn new(resource: &Resource) -> Self {
        let planning = &resource.planning;
        Self {
            calendar: CalendarDraft::new(&planning.calendar),
            capacity: CapacityDraft::new(&planning.capacity),
            rates: planning
                .rates
                .iter()
                .flat_map(|(&table, rates)| {
                    rates.iter().map(move |(&at, &rate)| {
                        let date = if at.time() == NaiveTime::MIN {
                            at.date().to_string()
                        } else {
                            crate::locale::get().input_date_time(at)
                        };
                        (table, date, rate)
                    })
                })
                .collect(),
        }
    }

    pub fn apply(&self, resource: &mut Resource) -> Result<(), String> {
        let settings = &mut resource.planning;
        if resource.kind == ResourceKind::Work {
            settings.calendar = self.calendar.value()?;
            settings.capacity = self.capacity.value()?;
        }
        if resource.kind == ResourceKind::Cost {
            return Ok(());
        }
        settings.rates.clear();
        for (table, from, rates) in &self.rates {
            if settings
                .rates
                .entry(*table)
                .or_default()
                .insert(effective_time(from)?, *rates)
                .is_some()
            {
                return Err(format!(
                    "Table {table:?} has two rates effective on {from}."
                ));
            }
        }
        Ok(())
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        resource: &mut Resource,
        plan: &Plan,
        highlights: &mut DialogHighlights<'_, PresenceResourceField>,
    ) {
        use PresenceResourceField as Field;
        let settings = &mut resource.planning;
        if resource.kind == ResourceKind::Work {
            egui::CollapsingHeader::new("Shifts and dated capacity").show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Base calendar");
                    highlights.field(
                        Field::BaseCalendar,
                        calendar_choice(
                            ui,
                            "resource-base",
                            &mut settings.base_calendar,
                            plan.resources.calendars.keys().cloned(),
                            "Project calendar",
                        ),
                    );
                });
                self.calendar.show(ui);
                ui.separator();
                self.capacity.show(ui, plan.start, resource.max_units);
            });
        }
        egui::CollapsingHeader::new("Cost rates and accrual").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Accrue cost at");
                for (option, label) in [
                    (Accrual::Start, "Start"),
                    (Accrual::Prorated, "Prorated"),
                    (Accrual::Finish, "Finish"),
                ] {
                    highlights.field(
                        Field::Accrual,
                        ui.selectable_value(&mut settings.accrual, option, label),
                    );
                }
            });
            if resource.kind == ResourceKind::Cost {
                return;
            }
            if resource.kind == ResourceKind::Work {
                ui.horizontal(|ui| {
                    ui.label("Default overtime rate per hour");
                    highlights.field(
                        Field::OvertimeRate,
                        rate_decimal(
                            ui,
                            &mut settings.overtime_rate,
                            &mut settings.overtime_rate_detail,
                            "",
                        ),
                    );
                });
            }
            let mut remove = None;
            for (index, (table, date, row)) in self.rates.iter_mut().enumerate() {
                ui.push_id(index, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Table");
                        table_choice(ui, "effective-rate", table);
                        text(ui, date, "Effective YYYY-MM-DD [HH:MM]", 190.0);
                        if ui.button("Remove").clicked() {
                            remove = Some(index);
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Standard");
                        rate_decimal(ui, &mut row.standard, &mut row.standard_detail, "");
                        if resource.kind == ResourceKind::Work {
                            ui.label("Overtime");
                            rate_decimal(ui, &mut row.overtime, &mut row.overtime_detail, "");
                        }
                        ui.label("Per use");
                        decimal(ui, &mut row.per_use, 100, 2, 0, MAX_MONEY, "");
                    });
                });
            }
            if let Some(index) = remove {
                self.rates.remove(index);
            }
            if ui.button("+ Effective rate").clicked() {
                self.rates.push((
                    RateTable::A,
                    plan.start.to_string(),
                    Rates {
                        standard: resource.standard_rate,
                        overtime: settings.overtime_rate,
                        per_use: resource.cost_per_use,
                        standard_detail: settings.standard_rate_detail,
                        overtime_detail: settings.overtime_rate_detail,
                    },
                ));
            }
        });
    }
}

struct AssignmentDraft {
    units: jacaplan_core::WorkTimeUnits,
    proposed: bool,
    confirmed_zero_work: bool,
    actual_costs: Option<jacaplan_core::AssignmentActualCosts>,
    completed_actual_cost: Option<jacaplan_core::CompletedActualCost>,
    table: RateTable,
    contour: jacaplan_core::WorkContour,
    work_profile: Option<jacaplan_core::PlannedWorkProfile>,
    remaining: String,
    overtime: String,
    actual_start: String,
    actual_stop: String,
    actual_finish: String,
    resume: String,
    start_delay_minutes: u64,
    splits: Vec<(String, String)>,
    leveling_delay_minutes: i64,
    leveling_splits: Vec<jacaplan_core::TaskSplit>,
    actual: Vec<(String, String, String)>,
    actual_hours: std::collections::BTreeMap<NaiveDateTime, jacaplan_core::ActualWork>,
}

impl AssignmentDraft {
    fn new(progress: &AssignmentProgress, units: jacaplan_core::WorkTimeUnits) -> Self {
        let date_text = |at: Option<NaiveDateTime>| {
            at.map(|at| crate::locale::get().input_date_time(at))
                .unwrap_or_default()
        };
        Self {
            confirmed_zero_work: progress.confirmed_zero_work,
            proposed: progress.proposed,
            actual_costs: progress.actual_costs.clone(),
            actual_hours: progress.actual_hours.clone(),
            completed_actual_cost: progress.completed_actual_cost.clone(),
            table: progress.rate_table,
            contour: progress.contour,
            work_profile: progress.work_profile.clone(),
            units,
            remaining: work_text(progress.remaining, units),
            overtime: work_text(
                (!progress.overtime.is_zero()).then_some(progress.overtime),
                units,
            ),
            actual_start: date_text(progress.actual_start),
            actual_stop: date_text(progress.actual_stop),
            actual_finish: date_text(progress.actual_finish),
            resume: date_text(progress.resume),
            start_delay_minutes: progress.start_delay_minutes,
            splits: progress
                .splits
                .iter()
                .map(|split| (date_text(Some(split.pause)), date_text(Some(split.resume))))
                .collect(),
            leveling_delay_minutes: progress.leveling_delay_minutes,
            leveling_splits: progress.leveling_splits.clone(),
            actual: progress
                .actual
                .iter()
                .map(|(date, actual)| {
                    (
                        date.to_string(),
                        actual.regular.display_with_units(units).to_string(),
                        actual.overtime.display_with_units(units).to_string(),
                    )
                })
                .collect(),
        }
    }

    fn value(&self) -> Result<AssignmentProgress, String> {
        let work = |text: &str| crate::parse_duration(text, self.units);
        let mut actual = BTreeMap::new();
        for (day, regular, overtime) in &self.actual {
            let date = date(day)?;
            let row = ActualWork {
                regular: optional(regular, work)?.unwrap_or_default(),
                overtime: optional(overtime, work)?.unwrap_or_default(),
            };
            if row != ActualWork::default() && actual.insert(date, row).is_some() {
                return Err(format!("Actual work is entered twice for {date}."));
            }
        }
        let mut splits = self
            .splits
            .iter()
            .map(|(pause, resume)| {
                Ok(jacaplan_core::TaskSplit {
                    pause: actual_time(pause)?,
                    resume: actual_time(resume)?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        splits.sort_unstable();
        Ok(AssignmentProgress {
            confirmed_zero_work: self.confirmed_zero_work && actual.is_empty(),
            proposed: self.proposed,
            actual_costs: self.actual_costs.clone(),
            completed_actual_cost: self.completed_actual_cost.clone(),
            actual,
            actual_hours: self.actual_hours.clone(),
            actual_start: optional(&self.actual_start, actual_time)?,
            actual_stop: optional(&self.actual_stop, actual_time)?,
            actual_finish: optional(&self.actual_finish, actual_time)?,
            resume: optional(&self.resume, actual_time)?,
            rate_table: self.table,
            contour: self.contour,
            work_profile: self
                .work_profile
                .clone()
                .filter(|_| self.contour == jacaplan_core::WorkContour::Contoured),
            remaining: optional(&self.remaining, work)?,
            overtime: optional(&self.overtime, work)?.unwrap_or_default(),
            start_delay_minutes: self.start_delay_minutes,
            splits,
            leveling_delay_minutes: self.leveling_delay_minutes,
            leveling_splits: self.leveling_splits.clone(),
        })
    }

    fn show(&mut self, ui: &mut Ui, kind: ResourceKind, plan: &Plan) {
        if kind != ResourceKind::Cost {
            ui.horizontal(|ui| {
                ui.label("Cost rate table");
                table_choice(ui, "assignment-table", &mut self.table);
            });
        }
        if kind != ResourceKind::Work {
            return;
        }
        ui.checkbox(&mut self.proposed, "Proposed booking");
        ui.horizontal(|ui| {
            ui.label("Work contour");
            crate::menu::combo("assignment-contour")
                .selected_text(self.contour.to_string())
                .show_ui(ui, |ui| {
                    for contour in jacaplan_core::WorkContour::ALL {
                        let was_edited = self.contour == jacaplan_core::WorkContour::Contoured;
                        if ui
                            .selectable_value(&mut self.contour, contour, contour.to_string())
                            .changed()
                            && was_edited
                            && self.remaining.trim().is_empty()
                            && let Some(profile) = &self.work_profile
                        {
                            let posted = self
                                .actual
                                .iter()
                                .filter_map(|(_, regular, _)| {
                                    crate::parse_duration(regular, self.units).ok()
                                })
                                .map(WorkDuration::minutes)
                                .sum();
                            let regular: u64 = profile
                                .remaining(posted, None)
                                .iter()
                                .map(|row| row.work.minutes())
                                .sum();
                            let overtime = crate::parse_duration(&self.overtime, self.units)
                                .map(WorkDuration::minutes)
                                .unwrap_or_default();
                            self.remaining =
                                WorkDuration::from_minutes(regular + overtime).to_string();
                        }
                    }
                });
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("Remaining work");
            text(ui, &mut self.remaining, "Calculated", 85.0);
            ui.label("Includes overtime");
            text(ui, &mut self.overtime, "0h", 80.0);
        });
        ui.horizontal(|ui| {
            ui.label("Start delay (work minutes)");
            ui.add(egui::DragValue::new(&mut self.start_delay_minutes));
        });
        ui.horizontal(|ui| {
            ui.label("Leveling delay (work minutes)");
            let range = if plan.finish_anchor.is_some() {
                i64::MIN..=0
            } else {
                0..=i64::MAX
            };
            ui.add(egui::DragValue::new(&mut self.leveling_delay_minutes).range(range));
        });
        ui.collapsing("Assignment dates", |ui| {
            for (label, value) in [
                ("Actual start", &mut self.actual_start),
                ("Actual stop", &mut self.actual_stop),
                ("Actual finish", &mut self.actual_finish),
                ("Resume", &mut self.resume),
            ] {
                ui.horizontal(|ui| {
                    ui.label(label);
                    text(ui, value, "YYYY-MM-DD HH:MM", 145.0);
                });
            }
        });
        ui.collapsing("Assignment pauses", |ui| {
            let mut remove = None;
            for (index, (pause, resume)) in self.splits.iter_mut().enumerate() {
                ui.push_id(index, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Pause");
                        text(ui, pause, "YYYY-MM-DD HH:MM", 138.0);
                        ui.label("Resume");
                        text(ui, resume, "YYYY-MM-DD HH:MM", 138.0);
                        if ui.small_button("Remove").clicked() {
                            remove = Some(index);
                        }
                    });
                });
            }
            if let Some(index) = remove {
                self.splits.remove(index);
            }
            if ui.small_button("Add pause").clicked() {
                self.splits.push((String::new(), String::new()));
            }
        });
        let mut remove = None;
        for (index, (date, regular, overtime)) in self.actual.iter_mut().enumerate() {
            ui.push_id(index, |ui| {
                ui.horizontal_wrapped(|ui| {
                    text(ui, date, "YYYY-MM-DD", 100.0);
                    text(ui, regular, "Actual work", 100.0);
                    text(ui, overtime, "Actual overtime", 105.0);
                    if ui.button("Remove").clicked() {
                        remove = Some(index);
                    }
                })
            });
        }
        if let Some(index) = remove {
            self.actual.remove(index);
        }
        if self.actual.is_empty() {
            ui.checkbox(&mut self.confirmed_zero_work, "Confirm zero actual work");
        }
        if ui.button("+ Actual work entry").clicked() {
            self.confirmed_zero_work = false;
            self.actual.push((
                plan.resources.status_date.unwrap_or(plan.start).to_string(),
                String::new(),
                String::new(),
            ));
        }
    }
}

pub(super) struct TaskDetails {
    pub(super) units: jacaplan_core::WorkTimeUnits,
    start: String,
    finish: String,
    remaining: String,
    percent: String,
    planning: TaskPlanning,
    assignments: BTreeMap<ResourceId, AssignmentDraft>,
}

impl TaskDetails {
    pub fn new(planning: &TaskPlanning, units: jacaplan_core::WorkTimeUnits) -> Self {
        Self {
            start: time_text(planning.actual_start),
            finish: time_text(planning.actual_finish),
            units,
            remaining: work_text(planning.remaining_duration, units),
            percent: planning
                .percent_complete
                .map_or_else(String::new, |percent| percent.to_string()),
            planning: planning.clone(),
            assignments: planning
                .assignments
                .iter()
                .map(|(&id, progress)| (id, AssignmentDraft::new(progress, units)))
                .collect(),
        }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        plan: &Plan,
        assignments: impl Iterator<Item = ResourceId> + Clone,
        review_actuals: Option<ResourceId>,
    ) -> Result<TaskPlanning, String> {
        egui::CollapsingHeader::new("Task calendar, priority and progress").show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Task calendar");
                calendar_choice(
                    ui,
                    "task-calendar",
                    &mut self.planning.calendar,
                    plan.resources.calendars.keys().cloned(),
                    "Use project and resource calendars",
                );
                ui.checkbox(
                    &mut self.planning.ignore_resource_calendar,
                    "Ignore resource calendars",
                );
            });
            ui.horizontal(|ui| {
                ui.label("Leveling priority");
                ui.add(egui::DragValue::new(&mut self.planning.priority).range(0..=1000));
                ui.label("1000 protects this task");
            });
            ui.horizontal_wrapped(|ui| {
                labelled_text(
                    ui,
                    "Actual start",
                    &mut self.start,
                    "YYYY-MM-DD HH:MM",
                    140.0,
                );
                labelled_text(
                    ui,
                    "Actual finish",
                    &mut self.finish,
                    "YYYY-MM-DD HH:MM",
                    140.0,
                );
            });
            ui.horizontal(|ui| {
                labelled_text(
                    ui,
                    "Remaining duration",
                    &mut self.remaining,
                    "Calculated",
                    88.0,
                );
                labelled_text(
                    ui,
                    "Percent complete",
                    &mut self.percent,
                    "Calculated",
                    74.0,
                );
            });
        });
        for id in assignments.clone() {
            let Some(resource) = plan.resources.pool.get(&id) else {
                continue;
            };
            if resource.kind == ResourceKind::Cost {
                continue;
            }
            let draft = self.assignments.entry(id).or_insert_with(|| {
                AssignmentDraft::new(&AssignmentProgress::default(), self.units)
            });
            ui.push_id(id, |ui| {
                let review = review_actuals == Some(id);
                let details =
                    egui::CollapsingHeader::new(format!("Assignment details · {}", resource.name))
                        .open(review.then_some(true))
                        .show(ui, |ui| draft.show(ui, resource.kind, plan));
                if review {
                    details.header_response.scroll_to_me(Some(egui::Align::Min));
                }
            });
        }
        self.value(assignments)
    }

    pub fn value(
        &self,
        assignments: impl Iterator<Item = ResourceId>,
    ) -> Result<TaskPlanning, String> {
        let mut planning = self.planning.clone();
        planning.actual_start = optional(&self.start, actual_time)?;
        planning.actual_finish = optional(&self.finish, actual_time)?;
        planning.remaining_duration = optional(&self.remaining, |text| {
            crate::parse_duration(text, self.units)
        })?;
        planning.percent_complete = optional(&self.percent, |value| {
            value
                .trim_end_matches('%')
                .parse()
                .map_err(|_| "Percent complete must be a whole number from 0 to 100.".into())
        })?;
        planning.assignments.clear();
        for id in assignments {
            if let Some(draft) = self.assignments.get(&id) {
                let value = draft.value()?;
                if value != AssignmentProgress::default() {
                    planning.assignments.insert(id, value);
                }
            }
        }
        Ok(planning)
    }
}

pub(super) struct LevelDraft {
    options: LevelOptions,
    from: String,
    through: String,
    revision: Option<u64>,
    scenarios: Vec<LevelScenario>,
    error: Option<String>,
}

impl LevelDraft {
    pub fn new(plan: &Plan) -> Self {
        Self {
            options: plan.resources.leveling.clone(),
            from: plan
                .resources
                .leveling
                .from
                .map_or_else(String::new, |date| date.to_string()),
            through: plan
                .resources
                .leveling
                .through
                .map_or_else(String::new, |date| date.to_string()),
            revision: None,
            scenarios: Vec::new(),
            error: None,
        }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        session: &Session,
        selected_task: Option<TaskId>,
        selected_resource: Option<ResourceId>,
    ) -> Result<Command, String> {
        let plan = session.plan();
        if self.revision != Some(session.revision()) {
            if self.revision.is_some() {
                self.error = Some(
                    "The schedule changed. Run a new leveling preview before applying.".into(),
                );
            }
            self.revision = Some(session.revision());
            self.scenarios.clear();
        }
        ui.heading("Resource leveling");
        if plan.finish_anchor.is_some() {
            ui.label("Moves work earlier to preserve the project finish date.");
        }
        show_leveling_options(
            ui,
            plan,
            &mut self.options,
            selected_task,
            selected_resource,
        );
        ui.horizontal(|ui| {
            ui.label("From");
            ui.add(
                egui::TextEdit::singleline(&mut self.from)
                    .hint_text("YYYY-MM-DD")
                    .desired_width(96.0),
            );
            ui.label("Through");
            ui.add(
                egui::TextEdit::singleline(&mut self.through)
                    .hint_text("YYYY-MM-DD")
                    .desired_width(96.0),
            );
        });
        let dates = optional(&self.from, date)
            .and_then(|from| optional(&self.through, date).map(|through| (from, through)));
        let valid = match dates {
            Ok((from, through)) => {
                self.options.from = from;
                self.options.through = through;
                self.options.valid_range()
            }
            Err(error) => {
                ui.colored_label(ui.visuals().warn_fg_color, error);
                false
            }
        };
        if ui
            .add_enabled(valid, egui::Button::new("Preview leveling"))
            .clicked()
        {
            let command = Command::ApplyLeveling(self.options.clone());
            match session.preview(command) {
                Ok((proposed_plan, proposed)) => {
                    self.error = None;
                    self.scenarios
                        .retain(|scenario| scenario.options != self.options);
                    let comparison =
                        Comparison::between(plan, session.schedule(), &proposed_plan, &proposed);
                    let moves = session
                        .schedule()
                        .rows
                        .iter()
                        .zip(&proposed.rows)
                        .filter_map(|(old, new)| {
                            (old.start != new.start || old.finish != new.finish).then_some((
                                new.task,
                                new.leveling_delay,
                                new.start.date,
                                new.finish.date,
                            ))
                        })
                        .collect();
                    let protected_conflicts = proposed
                        .resources
                        .overallocations
                        .iter()
                        .flat_map(|(&resource, conflicts)| {
                            conflicts.iter().flat_map(move |conflict| {
                                conflict.tasks.iter().map(move |&task| (task, resource))
                            })
                        })
                        .filter(|(task, _)| {
                            plan.task_rules
                                .get(task)
                                .is_some_and(|rules| rules.prevent_leveling_split)
                        })
                        .collect();
                    self.scenarios.push(LevelScenario {
                        options: self.options.clone(),
                        comparison,
                        moves,
                        protected_conflicts,
                    });
                }
                Err(error) => self.error = Some(error.to_string()),
            }
        }
        if let Some(error) = &self.error {
            ui.colored_label(ui.visuals().warn_fg_color, error);
        }
        for (index, scenario) in self.scenarios.iter().enumerate() {
            ui.push_id(index, |ui| {
                ui.separator();
                if ui
                    .selectable_label(self.options == scenario.options, scenario.title())
                    .clicked()
                {
                    self.options.clone_from(&scenario.options);
                    self.from = scenario
                        .options
                        .from
                        .map_or_else(String::new, |date| date.to_string());
                    self.through = scenario
                        .options
                        .through
                        .map_or_else(String::new, |date| date.to_string());
                }
                show_scenario_comparison(
                    ui,
                    plan,
                    &scenario.comparison,
                    plan.finish_anchor.is_some(),
                );
                if scenario.options.split {
                    for &(task, resource) in &scenario.protected_conflicts {
                        let name = plan
                            .index(task)
                            .map_or("Task", |index| &plan.tasks[index].name);
                        let worker = &plan.resources.pool[&resource].name;
                        ui.label(format!(
                            "Unresolved overload for {worker} · {name} is protected from splitting"
                        ));
                    }
                }
                for direct in [true, false] {
                    let title = if direct {
                        "Direct leveling moves"
                    } else {
                        "Downstream changes"
                    };
                    ui.strong(title);
                    for &(id, _, start, finish) in
                        scenario.moves.iter().filter(|entry| entry.1 == direct)
                    {
                        if let Some(index) = plan.index(id) {
                            ui.label(format!("{} · {}–{}", plan.tasks[index].name, start, finish));
                        }
                    }
                }
            });
        }
        (valid
            && self
                .scenarios
                .iter()
                .any(|scenario| scenario.options == self.options))
        .then(|| Command::ApplyLeveling(self.options.clone()))
        .ok_or_else(|| "Preview these options before applying leveling.".into())
    }
}

pub(super) fn show_leveling_options(
    ui: &mut Ui,
    plan: &Plan,
    options: &mut LevelOptions,
    selected_task: Option<TaskId>,
    selected_resource: Option<ResourceId>,
) {
    let current_tasks =
        selected_task.filter(|&id| plan.index(id).is_some_and(|index| !plan.is_summary(index)));
    let current_resources = selected_resource.filter(|id| {
        plan.resources
            .pool
            .get(id)
            .is_some_and(|row| row.kind == ResourceKind::Work)
    });
    ui.horizontal_wrapped(|ui| {
        if ui
            .selectable_label(options.scope == LevelScope::All, "All resources")
            .clicked()
        {
            options.scope = LevelScope::All;
        }
        if ui
            .selectable_label(
                matches!(options.scope, LevelScope::Resources(_)),
                "Choose resources",
            )
            .clicked()
            && !matches!(options.scope, LevelScope::Resources(_))
        {
            options.scope = LevelScope::Resources(current_resources.into_iter().collect());
        }
        if ui
            .selectable_label(
                matches!(options.scope, LevelScope::Tasks(_)),
                "Choose tasks",
            )
            .clicked()
            && !matches!(options.scope, LevelScope::Tasks(_))
        {
            options.scope = LevelScope::Tasks(current_tasks.into_iter().collect());
        }
    });
    fn toggle<T: Copy + Ord>(ui: &mut Ui, set: &mut BTreeSet<T>, id: T, label: &str) {
        let mut enabled = set.contains(&id);
        if ui.checkbox(&mut enabled, label).changed() {
            if enabled {
                set.insert(id);
            } else {
                set.remove(&id);
            }
        }
    }
    if !matches!(options.scope, LevelScope::All) {
        egui::ScrollArea::vertical()
            .id_salt("leveling-selection")
            .max_height(156.0)
            .show(ui, |ui| match &mut options.scope {
                LevelScope::Resources(ids) => {
                    for resource in plan
                        .resources
                        .pool
                        .values()
                        .filter(|resource| resource.kind == ResourceKind::Work)
                    {
                        ui.push_id(resource.id, |ui| {
                            toggle(ui, ids, resource.id, &resource.name)
                        });
                    }
                }
                LevelScope::Tasks(ids) => {
                    for (index, task) in plan
                        .tasks
                        .iter()
                        .enumerate()
                        .filter(|(index, _)| !plan.is_summary(*index))
                    {
                        ui.push_id(index, |ui| toggle(ui, ids, task.id, &task.name));
                    }
                }
                LevelScope::All => {}
            });
    }
    ui.checkbox(
        &mut options.within_slack,
        "Level only within available slack",
    );
    ui.checkbox(&mut options.split, "Allow splits in remaining work");
    ui.checkbox(
        &mut options.independent,
        "Level individual assignments separately",
    );
    ui.checkbox(&mut options.include_proposed, "Include proposed bookings");
    ui.horizontal(|ui| {
        ui.label("Conflict interval");
        crate::menu::combo("level-conflict-interval")
            .selected_text(options.interval.label())
            .show_ui(ui, |ui| {
                for interval in jacaplan_core::ConflictInterval::ALL {
                    ui.selectable_value(&mut options.interval, interval, interval.label());
                }
            });
        ui.label("Order");
        crate::menu::combo("level-order")
            .selected_text(options.order.label())
            .show_ui(ui, |ui| {
                for order in jacaplan_core::LevelOrder::ALL {
                    ui.selectable_value(&mut options.order, order, order.label());
                }
            });
    });
}

struct LevelScenario {
    protected_conflicts: std::collections::BTreeSet<(TaskId, ResourceId)>,
    options: LevelOptions,
    comparison: Comparison,
    moves: Vec<(TaskId, bool, NaiveDate, NaiveDate)>,
}

impl LevelScenario {
    fn title(&self) -> String {
        let limit = if self.options.within_slack {
            "Within slack"
        } else {
            "Unrestricted"
        };
        let scope = match &self.options.scope {
            LevelScope::All => "all resources".to_owned(),
            LevelScope::Resources(ids) => format!("{} selected resources", ids.len()),
            LevelScope::Tasks(ids) => format!("{} selected tasks", ids.len()),
        };
        let split = if self.options.split {
            " · allow splits"
        } else {
            ""
        };
        let independent = if self.options.independent {
            " · level assignments separately"
        } else {
            ""
        };
        format!(
            "{limit} · {scope}{split}{independent} · {} · {}",
            self.options.interval.label(),
            self.options.order.label()
        )
    }
}

pub(super) fn show_scenario_comparison(
    ui: &mut Ui,
    plan: &Plan,
    comparison: &Comparison,
    show_start: bool,
) {
    let compare_date = |label: &str, change: &Change<Option<NaiveDateTime>>| {
        let formatted = |point: Option<NaiveDateTime>| {
            point.map_or_else(|| "Unscheduled".into(), |point| time_text(Some(point)))
        };
        let delta = change
            .before
            .zip(change.after)
            .map_or(String::new(), |(before, after)| {
                format!(" ({:+} elapsed minutes)", (after - before).num_minutes())
            });
        format!(
            "{label} {} → {}{delta}",
            formatted(change.before),
            formatted(change.after)
        )
    };
    if show_start {
        ui.label(compare_date("Start", &comparison.start));
    }
    ui.label(compare_date("Finish", &comparison.finish));
    let old_cost = &comparison.forecast_cost.before;
    let new_cost = &comparison.forecast_cost.after;
    let cost_inputs = plan.resources.project_fixed_cost.cents > 0
        || plan
            .tasks
            .iter()
            .any(|task| plan.fixed_cost(task.id).cents > 0)
        || plan
            .resources
            .pool
            .values()
            .any(|r| r.standard_rate > 0 || r.cost_per_use > 0)
        || old_cost.cents != "0"
        || new_cost.cents != "0"
        || plan.resources.tasks.values().any(|t| {
            t.assignments
                .values()
                .any(|a| matches!(a, jacaplan_core::AssignmentAmount::Cost(_)))
        });
    if !cost_inputs {
        ui.label("Forecast cost unavailable · No priced inputs");
    } else if let (Ok(before), Ok(after)) = (
        old_cost.cents.parse::<u128>(),
        new_cost.cents.parse::<u128>(),
    ) {
        let old_display = crate::resources::money(before, &old_cost.currency);
        let new_display = crate::resources::money(after, &new_cost.currency);
        let delta = if old_cost.currency == new_cost.currency {
            let sign = if after < before { "−" } else { "+" };
            format!(
                " ({sign}{})",
                crate::resources::money(after.abs_diff(before), &old_cost.currency)
            )
        } else {
            String::from(" (currency changed)")
        };
        ui.label(format!(
            "Forecast cost {old_display} → {new_display}{delta}"
        ));
    }
    let (before, after) = comparison
        .overloads
        .iter()
        .fold((0, 0), |(before, after), row| {
            (before + row.conflicts.before, after + row.conflicts.after)
        });
    if plan
        .resources
        .tasks
        .values()
        .any(|t| t.work_resources().next().is_some())
    {
        ui.label(format!("Overload entries {before} → {after}"));
    } else {
        ui.label("Resource conflicts unavailable · No assigned work capacity");
    }
    ui.collapsing("Overloads by resource", |ui| {
        for row in &comparison.overloads {
            ui.label(format!(
                "{} · {} → {}",
                row.name, row.conflicts.before, row.conflicts.after
            ));
            if !row.affected_tasks.is_empty() {
                let tasks = row
                    .affected_tasks
                    .iter()
                    .map(|id| format!("#{id}"))
                    .collect::<Vec<_>>();
                ui.label(format!("Affected tasks · {}", tasks.join(", ")));
            }
        }
    });
    ui.collapsing("Milestone changes", |ui| {
        let minutes = |value: Option<i64>| {
            value.map_or_else(|| "Unavailable".into(), |value| format!("{value:+} min"))
        };
        let critical = |value: Option<bool>| {
            value.map_or("Unavailable", |value| {
                if value { "Critical" } else { "Not critical" }
            })
        };
        for row in &comparison.milestones {
            let Change { before, after } = &row.timing;
            ui.label(format!(
                "{} · {} · {} → {}",
                row.name,
                compare_date(
                    "Finish",
                    &Change {
                        before: before.finish,
                        after: after.finish
                    }
                ),
                critical(before.critical),
                critical(after.critical)
            ));
            ui.label(format!(
                "Slack {} → {} · Deadline margin {} → {}",
                minutes(before.slack_minutes),
                minutes(after.slack_minutes),
                minutes(before.deadline_margin_minutes),
                minutes(after.deadline_margin_minutes)
            ));
        }
        if comparison.milestones.is_empty() {
            ui.label("No milestone dates or criticalities changed.");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_a_counted_exception_recalculates_its_last_date() {
        let mut calendar = CalendarDraft {
            exceptions: vec![ExceptionDraft {
                name: "Calibration".into(),
                from: "2026-01-03".into(),
                every: 3,
                unit: RepeatUnit::Weekdays,
                occurrences: Some(3),
                ..Default::default()
            }],
            ..Default::default()
        };
        let saved = calendar.value().unwrap();
        assert_eq!(saved.exceptions[0].through, date("2026-01-13").unwrap());
        calendar = CalendarDraft::new(&saved);
        calendar.exceptions[0].from = "2026-01-10".into();
        calendar.exceptions[0].occurrences = Some(2);
        let edited = calendar.value().unwrap();
        assert_eq!(edited.exceptions[0].through, date("2026-01-15").unwrap());
        assert_eq!(edited.exceptions[0].repeat.unwrap().occurrences, Some(2));
    }
}
