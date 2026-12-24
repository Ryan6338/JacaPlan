use super::{CRITICAL, Canvas, Color, INK, LEFT, LINE, MUTED, RIGHT, TASK, report_pdf};
use anyhow::{Result, ensure};
use chrono::{Datelike, NaiveDate};
use jacaplan_core::{CALENDAR_DAY, Plan, ResourceId, Schedule, TaskId, calendar_weeks};
use pdf_writer::Content;
use std::collections::BTreeSet;

const TOP: f32 = 480.0;
const BOTTOM: f32 = 44.0;
const DATE_HEADER: f32 = 20.0;
const ROW: f32 = 16.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CalendarPdf {
    pub from: NaiveDate,
    pub through: NaiveDate,
    pub weeks_per_page: u8,
    pub resource: Option<ResourceId>,
}

pub fn calendar_pdf(
    plan: &Plan,
    schedule: &Schedule,
    options: CalendarPdf,
    tasks: Option<&BTreeSet<TaskId>>,
) -> Result<Vec<u8>> {
    ensure!(
        (1..=8).contains(&options.weeks_per_page),
        "Choose one to eight weeks per page"
    );
    let weeks = calendar_weeks(
        plan,
        schedule,
        options.from..=options.through,
        plan.calendar_style,
        |index| {
            let id = plan.tasks[index].id;
            tasks.is_none_or(|tasks| tasks.contains(&id))
                && options.resource.is_none_or(|resource| {
                    plan.resources
                        .tasks
                        .get(&id)
                        .is_some_and(|settings| settings.assignments.contains_key(&resource))
                })
        },
    )?;
    let mut pages = Vec::new();
    for weeks in weeks.chunks(usize::from(options.weeks_per_page)) {
        let height = (TOP - BOTTOM) / weeks.len() as f32;
        let lanes = ((height - DATE_HEADER - 2.0) / ROW).floor().max(1.0) as usize;
        let depth = weeks
            .iter()
            .map(|week| week.lanes)
            .max()
            .unwrap_or(0)
            .max(1);
        for offset in (0..depth).step_by(lanes) {
            pages.push((weeks, lanes, offset, height));
        }
    }

    Ok(report_pdf(&plan.name, pages.len(), |page, font| {
        let mut canvas = Canvas {
            content: Content::new(),
            font,
        };
        let (weeks, lanes, offset, height) = pages[page];
        let columns = weeks[0].days.len();
        let width = (RIGHT - LEFT) / columns as f32;
        canvas.text(LEFT, 553.0, 17.0, 670.0, &plan.name, INK);
        let first = weeks[0].days[0].max(options.from);
        let last = (*weeks[weeks.len() - 1].days.last().unwrap()).min(options.through);
        // A requested range can end on a hidden weekend.
        let shown_first = first.min(options.through);
        let shown_last = last.max(shown_first);
        let dates = format!(
            "{} - {}",
            shown_first.format("%d %b %Y"),
            shown_last.format("%d %b %Y")
        );
        let heading = if offset == 0 {
            dates
        } else {
            format!("{dates} (continued)")
        };
        canvas.text(LEFT, 526.0, 12.0, 700.0, &heading, MUTED);
        for (column, day) in weeks[0].days.iter().enumerate() {
            let x = LEFT + column as f32 * width;
            canvas.text(
                x + 7.0,
                TOP + 11.0,
                10.0,
                width - 10.0,
                &day.format("%A").to_string(),
                MUTED,
            );
        }
        for (index, week) in weeks.iter().enumerate() {
            let top = TOP - index as f32 * height;
            for (column, &date) in week.days.iter().enumerate() {
                let x = LEFT + column as f32 * width;
                let in_range = (options.from..=options.through).contains(&date);
                let working = options
                    .resource
                    .and_then(|id| plan.resource_shifts(id, date))
                    .map_or_else(
                        || plan.project_is_working(date),
                        |shifts| !shifts.is_empty(),
                    );
                let fill = if !in_range {
                    (0.96, 0.97, 0.98)
                } else if plan.calendar.holidays.contains_key(&date) {
                    (1.0, 0.95, 0.90)
                } else if !working {
                    (0.93, 0.95, 0.97)
                } else {
                    (1.0, 1.0, 1.0)
                };
                canvas.rect(x, top - height, width, height, fill);
                canvas.line((x, top), (x, top - height), 0.55, LINE);
                if in_range {
                    canvas.text(
                        x + 7.0,
                        top - 13.0,
                        10.0,
                        width - 10.0,
                        &format!("{} {}", date.day(), date.format("%b")),
                        INK,
                    );
                }
            }
            canvas.line((LEFT, top), (RIGHT, top), 0.55, LINE);
            canvas.line((RIGHT, top), (RIGHT, top - height), 0.55, LINE);
            canvas.line((LEFT, top - height), (RIGHT, top - height), 0.55, LINE);
            for bar in week
                .bars
                .iter()
                .filter(|bar| (offset..offset + lanes).contains(&bar.lane))
            {
                let timing = &schedule.rows[bar.task_index];
                let label = plan.calendar_style.label(plan, timing, bar.task_index);
                let label_measure = label
                    .chars()
                    .map(|ch| canvas.font.glyph(ch).1)
                    .sum::<f32>()
                    .max(0.1);
                let color = if plan.is_summary(bar.task_index) {
                    MUTED
                } else if timing.critical() {
                    CRITICAL
                } else {
                    TASK
                };
                let y = top - DATE_HEADER - ROW * (bar.lane - offset + 1) as f32 + 2.0;
                for span in &bar.spans {
                    let time_x =
                        |minute| LEFT + f32::from(minute) * width / f32::from(CALENDAR_DAY);
                    let x = time_x(span.from) + 3.0;
                    let span_width = (time_x(span.until) - x - 3.0).max(2.0);
                    let tinted = |channel: f32| 0.89 + 0.11 * channel;
                    canvas.rect(
                        x,
                        y,
                        span_width,
                        ROW - 3.0,
                        (tinted(color.0), tinted(color.1), tinted(color.2)),
                    );
                    let inset = if bar.milestone {
                        diamond(&mut canvas, x + 7.0, y + 6.5, color);
                        13.0
                    } else {
                        canvas.rect(x, y, 2.0, ROW - 3.0, color);
                        5.0
                    };
                    if span_width > inset + 7.0 {
                        let available = span_width - inset - 3.0;
                        let size = (available / (label_measure + 0.1)).clamp(7.5, 9.0);
                        canvas.text(x + inset, y + 3.2, size, available, &label, INK);
                    }
                }
            }
        }
        canvas.text(
            RIGHT - 55.0,
            25.0,
            10.0,
            55.0,
            &format!("{} / {}", page + 1, pages.len()),
            MUTED,
        );
        canvas.content
    }))
}

fn diamond(canvas: &mut Canvas<'_>, x: f32, y: f32, (red, green, blue): Color) {
    canvas
        .content
        .set_fill_rgb(red, green, blue)
        .move_to(x, y + 3.6)
        .line_to(x + 3.6, y)
        .line_to(x, y - 3.6)
        .line_to(x - 3.6, y)
        .close_path()
        .fill_nonzero();
}
