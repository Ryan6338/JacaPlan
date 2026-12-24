use crate::{locale, menu};
use chrono::{Datelike, Days, NaiveDate, NaiveDateTime, TimeDelta};
use eframe::egui::{TextEdit, Ui};
use jacaplan_core::{AssignmentTiming, DailyUsage, WorkDuration};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Scale {
    Hours,
    #[default]
    Days,
    Weeks,
    Months,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct UsageRange {
    pub scale: Scale,
    from: Option<NaiveDate>,
    through: Option<NaiveDate>,
    input_from: String,
    input_through: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Period {
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub scale: Scale,
    pub hour: Option<u8>,
}

impl Period {
    pub fn days(self) -> u64 {
        (self.end - self.start).num_days() as u64 + 1
    }

    pub fn contains(self, date: NaiveDate) -> bool {
        (self.start..=self.end).contains(&date)
    }

    pub fn contains_at(self, at: NaiveDateTime) -> bool {
        self.contains(at.date())
            && (self.scale != Scale::Hours
                || self
                    .hour_start()
                    .is_some_and(|from| (from..from + TimeDelta::hours(1)).contains(&at)))
    }

    pub fn hour_start(self) -> Option<NaiveDateTime> {
        self.start.and_hms_opt(u32::from(self.hour?), 0, 0)
    }

    pub fn label(self) -> String {
        match self.scale {
            Scale::Hours => self.hour.map_or_else(
                || format!("{}\nDate only", locale::get().short_date(self.start)),
                |hour| format!("{}\n{hour:02}:00", locale::get().short_date(self.start)),
            ),
            Scale::Days => format!(
                "{}\n{}",
                self.start.format("%a"),
                locale::get().short_date(self.start)
            ),
            Scale::Weeks => locale::get().short_date(self.start),
            Scale::Months => self.start.format("%b %Y").to_string(),
        }
    }

    pub fn planned_editable(self) -> bool {
        self.scale == Scale::Days || self.scale == Scale::Weeks && self.days() == 7
    }

    pub fn sum(self, row: &AssignmentTiming) -> DailyUsage {
        if self.scale == Scale::Hours {
            let day = row.daily.get(&self.start).copied().unwrap_or_default();
            if let Some(from) = self.hour_start() {
                let posted = row.actual_hours.get(&from).copied().unwrap_or_default();
                let actual = posted.regular.minutes() + posted.overtime.minutes();
                return DailyUsage {
                    work: WorkDuration::from_minutes(self.planned(row).minutes() + actual),
                    actual: WorkDuration::from_minutes(actual),
                    overtime: posted.overtime,
                    ..Default::default()
                };
            }
            let (actual, overtime) = row
                .actual_hours
                .range(
                    self.start.and_hms_opt(0, 0, 0).unwrap()
                        ..=self.start.and_hms_opt(23, 59, 59).unwrap(),
                )
                .fold((0, 0), |(actual, overtime), (_, work)| {
                    (
                        actual + work.regular.minutes() + work.overtime.minutes(),
                        overtime + work.overtime.minutes(),
                    )
                });
            return DailyUsage {
                work: WorkDuration::from_minutes(
                    day.work
                        .minutes()
                        .saturating_sub(actual + row.planned_regular_work(self.start, 1).minutes()),
                ),
                actual: WorkDuration::from_minutes(day.actual.minutes().saturating_sub(actual)),
                overtime: WorkDuration::from_minutes(
                    day.overtime.minutes().saturating_sub(overtime),
                ),
                ..day
            };
        }
        let mut total = DailyUsage::default();
        for (_, day) in row.daily.range(self.start..=self.end) {
            total.work = WorkDuration::from_minutes(total.work.minutes() + day.work.minutes());
            total.actual =
                WorkDuration::from_minutes(total.actual.minutes() + day.actual.minutes());
            total.overtime =
                WorkDuration::from_minutes(total.overtime.minutes() + day.overtime.minutes());
            total.cost += day.cost;
            total.actual_cost += day.actual_cost;
        }
        total
    }

    pub fn remaining(self, row: &AssignmentTiming) -> WorkDuration {
        if self.scale == Scale::Hours {
            let total = self.sum(row);
            return WorkDuration::from_minutes(
                total.work.minutes().saturating_sub(total.actual.minutes()),
            );
        }
        WorkDuration::from_minutes(
            row.daily
                .range(self.start..=self.end)
                .map(|(_, day)| day.work.minutes().saturating_sub(day.actual.minutes()))
                .sum(),
        )
    }

    pub fn planned(self, row: &AssignmentTiming) -> WorkDuration {
        if let Some(from) = self.hour_start() {
            row.planned_regular_between(from, from + TimeDelta::hours(1))
        } else if self.scale == Scale::Hours {
            WorkDuration::ZERO
        } else {
            row.planned_regular_work(self.start, self.days())
        }
    }

    pub fn posted(
        self,
        progress: Option<&jacaplan_core::AssignmentProgress>,
        overtime: bool,
    ) -> WorkDuration {
        if self.scale == Scale::Hours {
            let amount = progress.map_or_else(jacaplan_core::ActualWork::default, |details| {
                if let Some(hour) = self.hour_start() {
                    details.actual_hours.get(&hour).copied().unwrap_or_default()
                } else {
                    details.undated_time_of_day(self.start)
                }
            });
            return if overtime {
                amount.overtime
            } else {
                amount.regular
            };
        }
        WorkDuration::from_minutes(
            progress
                .into_iter()
                .flat_map(|entry| entry.actual.range(self.start..=self.end))
                .map(|(_, day)| {
                    if overtime {
                        day.overtime.minutes()
                    } else {
                        day.regular.minutes()
                    }
                })
                .sum(),
        )
    }
}

impl UsageRange {
    fn dates(&self, start: NaiveDate) -> (NaiveDate, NaiveDate) {
        let from = self.from.unwrap_or(start);
        let end = self.through.unwrap_or_else(|| {
            match self.scale {
                Scale::Hours => Some(from),
                Scale::Days => from.checked_add_days(Days::new(6)),
                Scale::Weeks => from.checked_add_days(Days::new(27)),
                Scale::Months => from
                    .with_day(1)
                    .and_then(|date| date.checked_add_months(chrono::Months::new(4)))
                    .and_then(|date| date.pred_opt()),
            }
            .unwrap_or_else(|| NaiveDate::from_ymd_opt(9999, 12, 31).unwrap())
            .min(NaiveDate::from_ymd_opt(9999, 12, 31).unwrap())
        });
        let end = if self.scale == Scale::Hours {
            end.min(from.checked_add_days(Days::new(6)).unwrap_or(from))
        } else {
            end
        };
        (from, end)
    }

    pub fn periods(&self, start: NaiveDate) -> Vec<Period> {
        let (mut from, through) = self.dates(start);
        let mut periods = Vec::new();
        if self.scale == Scale::Hours {
            while from <= through {
                periods.extend(
                    (0..24)
                        .map(Some)
                        .chain(std::iter::once(None))
                        .map(|hour| Period {
                            start: from,
                            end: from,
                            scale: self.scale,
                            hour,
                        }),
                );
                let Some(next) = from.succ_opt() else { break };
                from = next;
            }
            return periods;
        }
        while from <= through {
            let next = match self.scale {
                Scale::Hours => unreachable!(),
                Scale::Days => from.succ_opt(),
                Scale::Weeks if self.through.is_none() => from.checked_add_days(Days::new(7)),
                Scale::Weeks => from.checked_add_days(Days::new(
                    7 - u64::from(from.weekday().num_days_from_monday()),
                )),
                Scale::Months => from
                    .with_day(1)
                    .and_then(|date| date.checked_add_months(chrono::Months::new(1))),
            };
            let end = next
                .and_then(|date| date.pred_opt())
                .map_or(through, |end| end.min(through));
            periods.push(Period {
                start: from,
                end,
                scale: self.scale,
                hour: None,
            });
            let Some(next) = next else { break };
            from = next;
        }
        periods
    }

    pub fn controls(&mut self, ui: &mut Ui, start: NaiveDate, selected: Option<NaiveDate>) {
        let (from, end) = self.dates(start);
        let days = Days::new((end - from).num_days().max(0) as u64 + 1);
        for (label, forward) in [("Previous", false), ("Next", true)] {
            if menu::command(ui, label, true).clicked() {
                let shift = |date: NaiveDate| {
                    let next = if self.through.is_none() && self.scale == Scale::Months {
                        let months = chrono::Months::new(4);
                        if forward {
                            date.checked_add_months(months)
                        } else {
                            date.checked_sub_months(months)
                        }
                    } else if forward {
                        date.checked_add_days(days)
                    } else {
                        date.checked_sub_days(days)
                    };
                    next.filter(|date| (1..=9999).contains(&date.year()))
                };
                if let Some(date) = shift(from) {
                    let new_through = self.through.and_then(shift);
                    if self.through.is_none() || new_through.is_some() {
                        self.from = Some(date);
                        self.through = new_through;
                    }
                }
            }
        }
        for (label, target) in [("Project start", Some(start)), ("Selected work", selected)] {
            if menu::command(ui, label, target.is_some()).clicked() {
                self.from = target;
                self.through = None;
            }
        }
        for (scale, label) in [
            (Scale::Hours, "Hours"),
            (Scale::Days, "Days"),
            (Scale::Weeks, "Weeks"),
            (Scale::Months, "Months"),
        ] {
            if menu::toggle(ui, label, self.scale == scale).clicked() {
                self.scale = scale;
            }
        }
        if self.scale == Scale::Hours {
            ui.weak("Date only shows daily work and costs without an exact hour.");
        }
        let (from, end) = self.dates(start);
        menu::dropdown(
            ui,
            &format!("{} – {}", locale::get().date(from), locale::get().date(end)),
            238.0,
            false,
            |ui| {
                ui.label("Custom range");
                ui.add(TextEdit::singleline(&mut self.input_from).hint_text(from.to_string()));
                ui.add(TextEdit::singleline(&mut self.input_through).hint_text(end.to_string()));
                let parse = |input: &str, default| {
                    if input.trim().is_empty() {
                        Some(default)
                    } else {
                        locale::project_date(input)
                    }
                };
                let custom = parse(&self.input_from, from)
                    .zip(parse(&self.input_through, end))
                    .filter(|&(from, end)| {
                        (1..=9999).contains(&from.year())
                            && (1..=9999).contains(&end.year())
                            && from <= end
                            && (end - from).num_days() < 3660
                    });
                if custom.is_none() {
                    ui.label("Enter an ordered YYYY-MM-DD range of up to 3,660 days.");
                }
                if menu::command(ui, "Apply range", custom.is_some()).clicked()
                    && let Some((from, end)) = custom
                {
                    self.from = Some(from);
                    self.through = Some(end);
                    self.input_from.clear();
                    self.input_through.clear();
                    ui.close();
                }
            },
        );
    }

    pub fn layout_changed(&self, previous: &Self) -> bool {
        self.scale != previous.scale
            || self.from != previous.from
            || self.through != previous.through
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jacaplan_core::{
        AssignmentAmount, Command, Plan, Resource, ResourceId, ResourceKind, Session, TaskId,
    };

    #[test]
    fn daily_weekly_and_monthly_totals_share_partial_boundaries_and_exact_costs() {
        let parse = |text: &str| text.parse::<NaiveDate>().unwrap();
        let start = parse("2024-02-28");
        let end = parse("2024-03-05");
        let mut plan = Plan::new("Month-end", start);
        plan.calendar
            .holidays
            .insert(parse("2024-03-01"), "Holiday".into());
        let mut session = Session::new(plan).unwrap();
        let task = session
            .execute(Command::Add {
                after: None,
                name: "Inspection".into(),
                duration: WorkDuration::from_minutes(1440),
                predecessors: vec![],
            })
            .unwrap()
            .unwrap();
        let mut settings = session.plan().assignment_settings(task);
        for id in [ResourceId(1), ResourceId(2)] {
            let mut resource =
                Resource::new(ResourceId(0), format!("Worker {id}"), ResourceKind::Work);
            resource.standard_rate = 3917;
            session.execute(Command::SaveResource(resource)).unwrap();
            settings
                .assignments
                .insert(id, AssignmentAmount::WorkUnits(10_000));
        }
        session
            .execute(Command::SetTaskResources { id: task, settings })
            .unwrap();
        let rows = session.schedule().resources.assignments_by_task();
        let rows = &rows[&TaskId(1)];
        let amounts = |periods: &[Period]| {
            let mut amount = (0, 0, 0);
            for period in periods {
                for row in rows {
                    let total = period.sum(row);
                    amount.0 += total.work.minutes();
                    amount.1 += total.cost;
                    amount.2 += period.remaining(row).minutes();
                }
            }
            amount
        };
        let range = UsageRange {
            from: Some(start),
            through: Some(end),
            ..Default::default()
        };
        let daily = range.periods(start);
        let weeks = UsageRange {
            scale: Scale::Weeks,
            ..range.clone()
        }
        .periods(start);
        let months = UsageRange {
            scale: Scale::Months,
            ..range
        }
        .periods(start);
        assert_eq!(months.len(), 2);
        assert_eq!(months[0].end, parse("2024-02-29"));
        assert_eq!(months[1].end, end);
        assert!(!months[1].planned_editable());
        assert_eq!(amounts(&daily), amounts(&weeks));
        assert_eq!(amounts(&daily), amounts(&months));
        assert_eq!(amounts(&daily), (2880, 188_016, 2880));
        assert_eq!(amounts(&[daily[2]]).0, 0);
    }
}
