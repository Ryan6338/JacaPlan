//! The project's date and time display settings for the frame being drawn.
//!
//! `App::draw` sets the current settings from the open plan at the start of
//! every frame, so drawing code can format dates without passing the plan
//! through every helper. Each thread has its own value, which keeps parallel
//! tests independent.

use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime};
use jacaplan_core::{Localisation, Plan, Timing};
use std::cell::Cell;

thread_local! {
    static CURRENT: Cell<(Localisation, Option<NaiveDate>)> = Cell::new((Localisation::default(), None));
}

pub(super) fn set(plan: &Plan) {
    CURRENT.set((plan.localisation, plan.resources.status_date));
}

pub(super) fn get() -> Localisation {
    CURRENT.get().0
}

/// Date editors outside a task row use the project's reporting date.
pub(super) fn project_reference() -> NaiveDate {
    CURRENT
        .get()
        .1
        .unwrap_or_else(|| chrono::Local::now().date_naive())
}

pub(super) fn project_date(input: &str) -> Option<NaiveDate> {
    get().parse_date_near(input, project_reference())
}

/// Use the original outline even when a grid is filtered, collapsed or being pasted into.
#[derive(Clone, Copy)]
pub(super) struct DateInput<'a> {
    plan: &'a Plan,
    rows: &'a [Timing],
    before_end: usize,
    after_start: usize,
}

impl<'a> DateInput<'a> {
    pub fn project(plan: &'a Plan) -> Self {
        Self::near(plan, &[], 0)
    }

    pub fn near(plan: &'a Plan, rows: &'a [Timing], row: usize) -> Self {
        Self {
            plan,
            rows,
            before_end: row,
            after_start: row + 1,
        }
    }

    pub fn insertion(plan: &'a Plan, rows: &'a [Timing], gap: usize) -> Self {
        Self {
            plan,
            rows,
            before_end: gap,
            after_start: gap,
        }
    }

    pub fn reference(self) -> NaiveDate {
        let eligible = |index: usize| {
            let timing = self.rows.get(index)?;
            if !timing.scheduled || self.plan.is_summary(index) {
                return None;
            }
            if let Some(manual) = self.plan.manual_schedule(timing.task) {
                manual.date(false)?;
                manual.date(true)?;
            }
            Some([timing.start.date, timing.finish.date])
        };
        let before = (0..self.before_end).rev().filter_map(eligible).take(2);
        let after = (self.after_start..self.rows.len())
            .filter_map(eligible)
            .take(2);
        let mut days: i32 = 0;
        let mut count = 0;
        for date in before.chain(after).flatten() {
            days += date.num_days_from_ce();
            count += 1;
        }
        days.checked_div(count)
            .and_then(NaiveDate::from_num_days_from_ce_opt)
            .or(self.plan.resources.status_date)
            .unwrap_or_else(|| chrono::Local::now().date_naive())
    }

    pub fn date(self, input: &str) -> Option<NaiveDate> {
        self.plan
            .localisation
            .parse_date_near(input, self.reference())
    }

    pub fn at(self, input: &str, time: NaiveTime) -> Option<NaiveDateTime> {
        let locale = self.plan.localisation;
        let reference = self.reference();
        locale
            .parse_date_near(input, reference)
            .map(|day| day.and_time(time))
            .or_else(|| locale.parse_date_time_near(input, reference))
    }

    pub fn gantt(self, input: &str, time: NaiveTime) -> Result<Option<NaiveDateTime>, String> {
        let input = input.trim();
        if input.is_empty() || input.eq_ignore_ascii_case("auto") {
            return Ok(None);
        }
        self.at(input, time).map(Some).ok_or_else(|| {
            format!(
                "Enter a date such as 25 Jan, {} or {}. Clear the cell to use the automatic date.",
                self.plan.localisation.date_hint(),
                self.plan.localisation.date_time_pattern()
            )
        })
    }

    pub fn custom_value(
        self,
        field: jacaplan_core::CustomFieldId,
        input: &str,
    ) -> Result<Option<jacaplan_core::CustomValue>, String> {
        use jacaplan_core::FieldKind;
        if matches!(
            field.spec().map(|spec| spec.kind),
            Some(FieldKind::Date | FieldKind::Start | FieldKind::Finish)
        ) {
            self.plan
                .parse_custom_value(field, &self.manual_text(input))
        } else {
            self.plan.parse_custom_value(field, input)
        }
    }

    // Manual schedules store ISO strings and also allow free-form planning notes.
    pub fn manual_text(self, input: &str) -> String {
        let locale = self.plan.localisation;
        let reference = self.reference();
        if let Some(date) = locale.parse_date_near(input, reference) {
            return date.to_string();
        }
        locale.parse_date_time_near(input, reference).map_or_else(
            || input.to_owned(),
            |at| at.format("%Y-%m-%d %H:%M").to_string(),
        )
    }
}

#[cfg(test)]
mod tests {
    use crate::{App, Column, configure, tests::frame};
    use eframe::egui::{self, Context, Event, Modifiers, PointerButton, Pos2, Shape};
    use jacaplan_core::{DateFormat, Localisation, TaskId, TimeFormat};

    fn texts(output: &egui::FullOutput) -> Vec<(String, Pos2)> {
        output
            .shapes
            .iter()
            .filter_map(|item| match &item.shape {
                Shape::Text(text) => Some((
                    text.galley.job.text.clone(),
                    text.pos + text.galley.size() * 0.5,
                )),
                _ => None,
            })
            .collect()
    }

    fn click(app: &mut App, ctx: &Context, label: &str) {
        let output = frame(app, ctx, vec![]);
        let pos = texts(&output)
            .into_iter()
            .find_map(|(text, pos)| (text == label).then_some(pos))
            .unwrap_or_else(|| panic!("{label} is visible"));
        let press = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(app, ctx, vec![Event::PointerMoved(pos), press(true)]);
        frame(app, ctx, vec![press(false)]);
        for _ in 0..6 {
            frame(app, ctx, vec![]);
        }
    }

    #[test]
    fn yearless_dates_use_nearby_complete_leaf_ranges_and_roll_across_new_year() {
        use super::DateInput;
        use chrono::NaiveDate;
        let app = crate::tests::example_app();
        let mut plan = app.session.plan().clone();
        let mut rows = app.session.schedule().rows.clone();
        let day = |s: &str| s.parse::<NaiveDate>().unwrap();
        plan.resources.status_date = Some(day("2035-01-01"));
        // Task 3 is being edited. Ignore its original dates, both summaries,
        // the partially dated manual task and the unscheduled row.
        plan.task_rules.entry(TaskId(5)).or_default().manual =
            Some(jacaplan_core::ManualSchedule {
                start: "2026-01-10".into(),
                duration: "1d".into(),
                ..Default::default()
            });
        rows[5].scheduled = false;
        rows[1].start.date = day("2029-12-01");
        rows[1].finish.date = day("2029-12-11");
        rows[6].start.date = day("2029-12-21");
        rows[6].finish.date = day("2029-12-31");
        let input = DateInput::near(&plan, &rows, 2);
        assert_eq!(input.reference(), day("2029-12-16"));
        assert_eq!(input.date("Jan 1"), Some(day("2030-01-01")));
        assert_eq!(input.date("25 Jan 2026"), Some(day("2026-01-25")));
        assert_eq!(input.manual_text("25-01"), "2030-01-25");
        assert_eq!(input.manual_text("Awaiting approval"), "Awaiting approval");
    }

    #[test]
    fn a_new_plan_uses_the_status_date_then_today_without_using_the_project_start() {
        let mut plan = jacaplan_core::Plan::new("New", "2012-05-01".parse().unwrap());
        assert_eq!(
            super::DateInput::project(&plan).reference(),
            chrono::Local::now().date_naive()
        );
        plan.resources.status_date = Some("2026-12-01".parse().unwrap());
        let input = super::DateInput::near(&plan, &[], 0);
        assert_eq!(input.date("1 Jan"), "2027-01-01".parse().ok());
        assert_eq!(input.date("25-01"), "2027-01-25".parse().ok());
    }

    #[test]
    fn project_date_format_changes_every_screen_and_typed_dates() {
        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        let shown = |app: &mut App| {
            texts(&frame(app, &ctx, vec![]))
                .into_iter()
                .map(|(text, _)| text)
                .collect::<Vec<_>>()
        };
        let before = shown(&mut app);
        assert!(before.iter().any(|text| text == "13 Jan"));
        crate::tests::open_project_menu(&mut app, &ctx);
        click(&mut app, &ctx, "Configure Project");
        assert!(
            shown(&mut app)
                .iter()
                .any(|text| text.contains("Fri, 09 Jan 2026 17:00"))
        );
        click(&mut app, &ctx, DateFormat::DayMonthName.label());
        click(&mut app, &ctx, DateFormat::DayMonthYear.label());
        click(&mut app, &ctx, "Follow date format");
        click(&mut app, &ctx, "MM-DD (01-25)");
        click(&mut app, &ctx, TimeFormat::TwentyFourHour.label());
        click(&mut app, &ctx, TimeFormat::TwelveHour.label());
        let dialog = shown(&mut app);
        // The project start retypes itself in the new order.
        assert!(dialog.iter().any(|text| text == "09/01/2026"), "{dialog:?}");
        assert!(
            dialog
                .iter()
                .any(|text| text.contains("Fri, 09/01/2026 5:00 PM"))
        );
        click(&mut app, &ctx, "Apply changes");
        assert!(app.settings.is_none());
        let chosen = Localisation {
            date_format: DateFormat::DayMonthYear,
            time_format: TimeFormat::TwelveHour,
            short_date_order: Some(jacaplan_core::ShortDateOrder::MonthDay),
        };
        assert_eq!(app.session.plan().localisation, chosen);
        assert_eq!(app.session.plan().start, "2026-01-09".parse().unwrap());

        let after = shown(&mut app);
        assert!(after.iter().any(|text| text == "13/01"), "{after:?}");
        assert!(after.iter().any(|text| text == "8:00 AM"));
        assert!(!after.iter().any(|text| text == "13 Jan"));

        // Grid cells are edited in the chosen order, and ISO still works.
        let task = TaskId(3);
        let plan = app.session.plan();
        let index = plan.index(task).unwrap();
        let timing = &app.session.schedule().rows[index];
        assert_eq!(
            crate::task_cell_text(plan, &plan.tasks[index], timing, Column::Start),
            "13/01/2026 8:00 AM"
        );
        let time = timing.start.time;
        let dates = super::DateInput::near(plan, &app.session.schedule().rows, index);
        for typed in [
            "14/01/2026",
            "2026-01-14",
            "14/01/2026 8:00 am",
            "01-14",
            "Jan 14",
            "14 Jan",
        ] {
            assert_eq!(
                dates.gantt(typed, time).unwrap(),
                Some("2026-01-14T08:00:00".parse().unwrap()),
                "{typed}"
            );
        }
        let error = dates.gantt("2026/14/01", time).unwrap_err();
        assert!(error.contains("DD/MM/YYYY"), "{error}");

        app.command(jacaplan_core::Command::Undo);
        assert!(app.session.plan().localisation.is_default());
        assert!(shown(&mut app).iter().any(|text| text == "13 Jan"));
    }
}
