use crate::{
    DurationBasis, MINUTES_PER_DAY, Plan, PlanError, Shift, TaskDuration, WorkDuration,
    WorkingCalendar, planning::standard_shifts, rules::valid_minute, timetable::Timetable,
    work::MAX_WORK_DAYS,
};
use chrono::{NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskMode {
    #[default]
    Automatic,
    Manual,
    Placeholder,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ManualSchedule {
    pub start: String,
    pub finish: String,
    pub duration: String,
}

impl ManualSchedule {
    pub fn date(&self, finish: bool) -> Option<NaiveDateTime> {
        let value = if finish { &self.finish } else { &self.start }.trim();
        value
            .parse::<NaiveDateTime>()
            .ok()
            .or_else(|| NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M").ok())
            .or_else(|| NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M").ok())
            .or_else(|| {
                value
                    .parse::<NaiveDate>()
                    .ok()?
                    .and_hms_opt(if finish { 17 } else { 8 }, 0, 0)
            })
            .filter(|&date| valid_minute(date))
    }

    pub fn task_duration(&self) -> Option<TaskDuration> {
        self.duration.parse().ok()
    }

    pub fn set_date(&mut self, finish: bool, date: Option<NaiveDateTime>) {
        let field = if finish {
            &mut self.finish
        } else {
            &mut self.start
        };
        *field = date.map_or_else(String::new, |at| at.format("%Y-%m-%d %H:%M").to_string());
    }

    /// Place an undated manual task using the same nominal calendar as manual scheduling.
    pub fn place(&self, start: NaiveDateTime, fallback: WorkDuration) -> Result<Self, PlanError> {
        if !valid_minute(start) {
            return Err(PlanError::DateRange);
        }
        let mut placed = self.clone();
        placed.set_date(false, Some(start));
        placed.set_date(true, None);
        let mut preview = placed.clone();
        if preview.task_duration().is_none() {
            preview.duration = TaskDuration::from(fallback).to_string();
        }
        let nominal_plan = Plan::new("Manual work hours", start.date());
        let nominal = Timetable::from_epoch(&nominal_plan, start.date());
        let resolved = preview.resolve(&nominal)?.ok_or(PlanError::DateRange)?;
        placed.set_date(true, Some(resolved.finish));
        Ok(placed)
    }

    pub fn from_timing(timing: &crate::Timing) -> Self {
        let mut input = Self {
            duration: TaskDuration {
                estimated: None,
                ..timing.duration_input()
            }
            .to_string(),
            ..Self::default()
        };
        if timing.scheduled {
            input.set_date(false, Some(timing.start.datetime()));
            input.set_date(true, Some(timing.finish.datetime()));
        }
        input
    }

    fn resolve(&self, nominal: &Timetable<'_>) -> Result<Option<Resolved>, PlanError> {
        let input = self.task_duration();
        let basis = input.map_or(DurationBasis::Working, |duration| duration.basis);
        let duration = input.map(|duration| duration.length.minutes());
        if duration.is_some_and(|minutes| minutes > MAX_WORK_DAYS * MINUTES_PER_DAY) {
            return Err(PlanError::Invalid(
                "Manual duration exceeds the supported minute range".into(),
            ));
        }
        let endpoints = match (self.date(false), self.date(true), duration) {
            (Some(start), Some(finish), _) => (nominal.minute(start), nominal.minute(finish)),
            (Some(start), None, Some(duration)) => {
                let start = nominal.minute(start);
                let finish = if basis.is_working() {
                    nominal.shift(start, duration as i64)?
                } else {
                    start + duration
                };
                (start, finish)
            }
            (None, Some(finish), Some(duration)) => {
                let finish = nominal.minute(finish);
                let start = if basis.is_working() {
                    let start = nominal.shift(finish, -(duration as i64))?;
                    if nominal.work_between(start, finish, None)? < duration {
                        return Err(PlanError::DateRange);
                    }
                    start
                } else {
                    finish.checked_sub(duration).ok_or(PlanError::DateRange)?
                };
                (start, finish)
            }
            _ => return Ok(None),
        };
        let (start, finish) = endpoints;
        if finish < start {
            return Err(PlanError::Invalid(
                "The manual finish must be on or after the manual start".into(),
            ));
        }
        let length = if basis.is_working() {
            nominal.work_between(start, finish, None)?
        } else {
            finish - start
        };
        let continuous = !basis.is_working() || length == 0 && start != finish;
        let duration = if continuous { finish - start } else { length };
        if duration > MAX_WORK_DAYS * MINUTES_PER_DAY {
            return Err(PlanError::Invalid(
                "Manual duration exceeds the supported minute range".into(),
            ));
        }
        Ok(Some(Resolved {
            start: nominal.point(start)?.datetime(),
            finish: nominal.point(finish)?.datetime(),
            duration: TaskDuration {
                estimated: None,
                length: WorkDuration::from_minutes(duration),
                basis,
            },
            continuous,
        }))
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Resolved {
    pub start: NaiveDateTime,
    pub finish: NaiveDateTime,
    pub duration: TaskDuration,
    continuous: bool,
}

pub(crate) struct Projection<'a> {
    pub plan: Cow<'a, Plan>,
    pub modes: Vec<TaskMode>,
    pub summary: Vec<Option<Resolved>>,
}

fn calendar_name(plan: &Plan, name: &str) -> String {
    if !plan.resources.calendars.contains_key(name) {
        return name.into();
    }
    (1..)
        .map(|index| format!("{name} {index}"))
        .find(|candidate| !plan.resources.calendars.contains_key(candidate))
        .expect("a finite calendar library leaves another name available")
}

fn install_calendar(plan: &mut Plan, name: &str, continuous: bool) {
    plan.resources
        .calendars
        .entry(name.to_owned())
        .or_insert_with(|| WorkingCalendar {
            week: std::array::from_fn(|day| {
                Some(if continuous {
                    vec![Shift {
                        start: 0,
                        finish: 1440,
                    }]
                } else if day < 5 {
                    standard_shifts().to_vec()
                } else {
                    Vec::new()
                })
            }),
            exceptions: Vec::new(),
        });
}

fn has_milestone_owner(plan: &Plan, task: &crate::Task) -> bool {
    task.duration.is_zero()
        && plan
            .resources
            .tasks
            .get(&task.id)
            .is_some_and(|settings| settings.work_resources().next().is_some())
}

/// Resolve manual inputs and give elapsed tasks a continuous calendar for scheduling.
pub(crate) fn project_inputs(plan: &Plan) -> Result<Projection<'_>, PlanError> {
    let mut modes = vec![TaskMode::Automatic; plan.tasks.len()];
    let mut summary = vec![None; plan.tasks.len()];
    if !plan.task_rules.values().any(|rules| rules.manual.is_some())
        && plan
            .tasks
            .iter()
            .all(|task| task.duration_basis.is_working() && !has_milestone_owner(plan, task))
    {
        return Ok(Projection {
            plan: Cow::Borrowed(plan),
            modes,
            summary,
        });
    }
    let mut effective = plan.clone();
    let origin = NaiveDate::from_ymd_opt(1, 1, 1).unwrap();
    let default_plan = Plan::new("Manual work hours", origin);
    let nominal = Timetable::new(&default_plan);
    let nominal_name = calendar_name(plan, "Manual work hours");
    let continuous_name = calendar_name(plan, "Continuous task hours");
    for (index, task) in plan.tasks.iter().enumerate() {
        let id = task.id;
        if has_milestone_owner(plan, task) {
            effective
                .resources
                .tasks
                .get_mut(&id)
                .unwrap()
                .planning
                .ignore_resource_calendar = true;
        }
        let Some(input) = plan.manual_schedule(id) else {
            if !task.duration_basis.is_working() && !plan.is_summary(index) {
                install_calendar(&mut effective, &continuous_name, true);
                let settings = effective.resources.tasks.entry(id).or_default();
                settings.planning.calendar = Some(continuous_name.clone());
                settings.planning.ignore_resource_calendar = true;
            }
            continue;
        };
        let Some(resolved) = input.resolve(&nominal)? else {
            modes[index] = TaskMode::Placeholder;
            continue;
        };
        modes[index] = TaskMode::Manual;
        if plan.is_summary(index) {
            summary[index] = Some(resolved);
            continue;
        }
        let calendar_name = if resolved.continuous {
            &continuous_name
        } else {
            &nominal_name
        };
        install_calendar(&mut effective, calendar_name, resolved.continuous);
        effective.tasks[index].duration = resolved.duration.length;
        effective.tasks[index].duration_basis = resolved.duration.basis;
        effective
            .task_rules
            .get_mut(&id)
            .expect("manual task rules")
            .constraint = None;
        let settings = effective.resources.tasks.entry(id).or_default();
        settings.planning.calendar = Some(calendar_name.clone());
        settings.planning.ignore_resource_calendar = true;
        settings.planning.manual_start = Some(resolved.start);
        settings.planning.manual_finish = Some(resolved.finish);
    }
    Ok(Projection {
        plan: Cow::Owned(effective),
        modes,
        summary,
    })
}
