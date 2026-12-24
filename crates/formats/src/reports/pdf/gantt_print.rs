use super::{
    COMPLETE, CRITICAL, Canvas, INK, INTERIM, LINE, MUTED, STATUS, TASK, report_pdf_with_size,
};
use anyhow::{Context, Result, ensure};
use chrono::{Days, NaiveDate, NaiveDateTime};
use jacaplan_core::{Plan, Schedule, TaskId, report::ReportPageSetup};
use pdf_writer::Content;

type Color = (f32, f32, f32);

pub struct GanttPrintColumn {
    pub label: String,
    pub width: f32,
}

pub struct GanttPrintRow {
    pub task: Option<usize>,
    pub cells: Vec<String>,
    pub group: Option<String>,
    pub collapsed_summary: bool,
}

#[derive(Clone, Debug)]
pub struct GanttPrintOptions {
    pub from: NaiveDate,
    pub through: NaiveDate,
    pub setup: ReportPageSetup,
    pub fit_wide: u8,
    pub pages: Option<(usize, usize)>,
    pub legend: bool,
    pub baselines: Vec<u8>,
    pub interim: Option<u8>,
}

pub enum PrintMark {
    Text {
        at: [f32; 2],
        width: f32,
        size: f32,
        text: String,
        color: Color,
    },
    Line {
        from: [f32; 2],
        to: [f32; 2],
        color: Color,
    },
    Rect {
        at: [f32; 2],
        size: [f32; 2],
        color: Color,
    },
    Diamond {
        at: [f32; 2],
        radius: f32,
        color: Color,
    },
}

pub struct GanttPrintPage {
    pub number: usize,
    pub tasks: Vec<TaskId>,
    pub marks: Vec<PrintMark>,
}

pub struct GanttPrintDocument {
    pub size: [f32; 2],
    pub total_pages: usize,
    pub pages: Vec<GanttPrintPage>,
}

impl GanttPrintDocument {
    pub fn save(&self, path: &std::path::Path, title: &str) -> Result<()> {
        super::super::super::write_file(path, &self.pdf(title))
    }

    pub fn pdf(&self, title: &str) -> Vec<u8> {
        let height = self.size[1];
        report_pdf_with_size(title, self.pages.len(), self.size, &[], |page, fonts, _| {
            let mut canvas = Canvas {
                content: Content::new(),
                font: &mut fonts.regular,
            };
            for mark in &self.pages[page].marks {
                match mark {
                    PrintMark::Text {
                        at: [x, y],
                        width,
                        size,
                        text,
                        color,
                    } => canvas.text(*x, height - y - size, *size, *width, text, *color),
                    PrintMark::Line {
                        from: [x1, y1],
                        to: [x2, y2],
                        color,
                    } => canvas.line((*x1, height - y1), (*x2, height - y2), 0.75, *color),
                    PrintMark::Rect {
                        at: [x, y],
                        size: [w, h],
                        color,
                    } => canvas.rect(*x, height - y - h, *w, *h, *color),
                    PrintMark::Diamond {
                        at: [x, y],
                        radius,
                        color,
                    } => {
                        let y = height - y;
                        let (r, g, b) = *color;
                        canvas
                            .content
                            .set_fill_rgb(r, g, b)
                            .move_to(*x, y + radius)
                            .line_to(x + radius, y)
                            .line_to(*x, y - radius)
                            .line_to(x - radius, y)
                            .close_path()
                            .fill_nonzero();
                    }
                }
            }
            canvas.content
        })
    }
}

pub fn gantt_print_document(
    plan: &Plan,
    schedule: &Schedule,
    columns: &[GanttPrintColumn],
    rows: &[GanttPrintRow],
    options: &GanttPrintOptions,
) -> Result<GanttPrintDocument> {
    ensure!(
        options.from <= options.through,
        "The end date must be on or after the start date."
    );
    ensure!(
        (1..=8).contains(&options.fit_wide),
        "Choose between one and eight pages across."
    );
    let size = options.setup.size().map(f32::from);
    let [page_width, page_height] = size;
    let left = f32::from(options.setup.margins.left);
    let right = page_width - f32::from(options.setup.margins.right);
    let top = f32::from(options.setup.margins.top);
    let bottom = page_height - f32::from(options.setup.margins.bottom);
    let chart_x = if columns.is_empty() {
        left
    } else {
        left + (right - left) * 0.49
    };
    let total_width: f32 = columns.iter().map(|column| column.width.max(20.0)).sum();
    let column_widths: Vec<_> = columns
        .iter()
        .map(|column| (chart_x - left) * column.width.max(20.0) / total_width)
        .collect();
    let chart_header = top + if options.setup.heading { 25.0 } else { 0.0 };
    let first_row = chart_header + 21.0;
    let row_height = (14.0
        + options.baselines.len() as f32 * 2.0
        + if options.interim.is_some() { 2.0 } else { 0.0 })
    .min(38.0);
    let end_rows = bottom
        - if options.legend { 18.0 } else { 0.0 }
        - if options.setup.page_numbers {
            12.0
        } else {
            0.0
        };
    ensure!(
        end_rows - first_row >= row_height && right - left >= 100.0,
        "The print margins leave no room for the schedule."
    );
    let rows_per_page = ((end_rows - first_row) / row_height) as usize;
    let days = (options.through - options.from).num_days() as u64 + 1;
    let bands = usize::from(options.fit_wide).min(days as usize);
    let row_bands = rows.len().div_ceil(rows_per_page).max(1);
    let total_pages = bands * row_bands;
    let (first, last) = options.pages.unwrap_or((1, total_pages));
    ensure!(
        first > 0 && first <= last && last <= total_pages,
        "Choose a page range from 1 to {total_pages}."
    );
    let midnight = |date: NaiveDate| date.and_hms_opt(0, 0, 0).unwrap();
    let mut pages = Vec::with_capacity(last - first + 1);
    for number in first..=last {
        let row_band = (number - 1) / bands;
        let band = (number - 1) % bands;
        let from = midnight(
            options
                .from
                .checked_add_days(Days::new(days * band as u64 / bands as u64))
                .context("Invalid print start date")?,
        );
        let through = midnight(
            options
                .from
                .checked_add_days(Days::new(days * (band as u64 + 1) / bands as u64))
                .context("Invalid print end date")?,
        );
        let span = (through - from).num_minutes() as f32;
        let x = |date: NaiveDateTime| {
            chart_x
                + (right - chart_x) * ((date - from).num_minutes() as f32 / span).clamp(0.0, 1.0)
        };
        let mut marks = Vec::new();
        let mut tasks = Vec::new();
        if options.setup.heading {
            text(
                &mut marks,
                [left, top],
                right - left,
                13.0,
                plan.name.clone(),
                INK,
            );
        }
        marks.push(PrintMark::Rect {
            at: [left, chart_header],
            size: [right - left, 19.0],
            color: (0.94, 0.96, 0.98),
        });
        let mut cursor = left;
        for (column, &width) in columns.iter().zip(&column_widths) {
            text(
                &mut marks,
                [cursor + 3.0, chart_header + 4.0],
                width - 6.0,
                8.0,
                column.label.clone(),
                INK,
            );
            cursor += width;
        }
        let band_days = (through - from).num_days();
        let ticks = band_days.min(4);
        let row_start = row_band * rows_per_page;
        let page_rows =
            &rows[row_start.min(rows.len())..(row_start + rows_per_page).min(rows.len())];
        for tick in 0..ticks {
            let date = from + chrono::Duration::days(band_days * tick / ticks);
            text(
                &mut marks,
                [x(date) + 2.0, chart_header + 4.0],
                (right - chart_x) / ticks as f32 - 4.0,
                8.0,
                plan.localisation.short_date(date.date()),
                INK,
            );
            marks.push(PrintMark::Line {
                from: [x(date), first_row],
                to: [x(date), first_row + row_height * page_rows.len() as f32],
                color: LINE,
            });
        }
        for (line, row) in page_rows.iter().enumerate() {
            let y = first_row + line as f32 * row_height;
            if let Some(label) = &row.group {
                marks.push(PrintMark::Rect {
                    at: [left, y],
                    size: [right - left, row_height],
                    color: (0.94, 0.96, 0.98),
                });
                text(
                    &mut marks,
                    [left + 4.0, y + 3.0],
                    right - left - 8.0,
                    8.0,
                    label.clone(),
                    INK,
                );
            } else if let Some(index) = row.task {
                let timing = schedule
                    .rows
                    .get(index)
                    .context("A visible task no longer exists.")?;
                tasks.push(timing.task);
                let mut cursor = left;
                for (value, &width) in row.cells.iter().zip(&column_widths) {
                    text(
                        &mut marks,
                        [cursor + 3.0, y + 3.0],
                        width - 6.0,
                        8.0,
                        value.clone(),
                        INK,
                    );
                    cursor += width;
                }
                if timing.scheduled {
                    let color = if timing.critical() {
                        CRITICAL
                    } else if timing.percent_complete == 100 {
                        COMPLETE
                    } else {
                        TASK
                    };
                    if timing.milestone && (from..through).contains(&timing.finish.datetime()) {
                        marks.push(PrintMark::Diamond {
                            at: [x(timing.finish.datetime()), y + 6.0],
                            radius: 3.5,
                            color,
                        });
                    } else if !timing.milestone {
                        for &(start, finish) in &timing.work_segments {
                            bar(
                                &mut marks,
                                y + 4.0,
                                (start.datetime(), finish.datetime()),
                                (from, through),
                                &x,
                                color,
                                4.0,
                            );
                        }
                        if timing.work_segments.is_empty() {
                            bar(
                                &mut marks,
                                y + 4.0,
                                (timing.start.datetime(), timing.finish.datetime()),
                                (from, through),
                                &x,
                                color,
                                4.0,
                            );
                        }
                    }
                }
                if row.collapsed_summary && plan.is_summary(index) {
                    for &date in plan
                        .milestone_rollups(schedule, index)
                        .keys()
                        .filter(|&&date| (from..through).contains(&date))
                    {
                        marks.push(PrintMark::Diamond {
                            at: [x(date), y + 6.0],
                            radius: 3.5,
                            color: TASK,
                        });
                    }
                }
                for (lane, &slot) in options.baselines.iter().enumerate() {
                    let Some((start, finish)) = plan
                        .baseline_at(slot)
                        .and_then(|baseline| baseline.tasks.get(&timing.task))
                        .and_then(|task| task.dates())
                    else {
                        continue;
                    };
                    let color = super::super::BASELINE_COLORS[usize::from(slot)];
                    bar(
                        &mut marks,
                        y + 10.0 + 2.0 * lane as f32,
                        (start, finish),
                        (from, through),
                        &x,
                        (
                            f32::from(color.0) / 255.0,
                            f32::from(color.1) / 255.0,
                            f32::from(color.2) / 255.0,
                        ),
                        1.5,
                    );
                }
                if let Some(range) = options
                    .interim
                    .and_then(|id| plan.interim_plans.get(&id))
                    .and_then(|saved| saved.tasks.get(&timing.task))
                    .and_then(|dates| dates.range())
                {
                    bar(
                        &mut marks,
                        y + 10.0 + 2.0 * options.baselines.len() as f32,
                        range,
                        (from, through),
                        &x,
                        INTERIM,
                        1.5,
                    );
                }
            }
            marks.push(PrintMark::Line {
                from: [left, y + row_height],
                to: [right, y + row_height],
                color: LINE,
            });
        }
        if let Some(status) = plan
            .resources
            .status_date
            .map(midnight)
            .filter(|status| (from..through).contains(status))
        {
            marks.push(PrintMark::Line {
                from: [x(status), first_row],
                to: [x(status), first_row + row_height * page_rows.len() as f32],
                color: STATUS,
            });
        }
        if options.legend {
            text(
                &mut marks,
                [left, end_rows + 3.0],
                right - left,
                8.0,
                "Task · Critical · Complete · Milestone · Saved comparisons".into(),
                MUTED,
            );
        }
        if options.setup.page_numbers {
            text(
                &mut marks,
                [left, bottom - 10.0],
                right - left,
                8.0,
                format!("Page {number} of {total_pages}"),
                MUTED,
            );
        }
        pages.push(GanttPrintPage {
            number,
            tasks,
            marks,
        });
    }
    Ok(GanttPrintDocument {
        size,
        total_pages,
        pages,
    })
}

fn text(
    marks: &mut Vec<PrintMark>,
    at: [f32; 2],
    width: f32,
    size: f32,
    text: String,
    color: Color,
) {
    if width > 0.0 {
        marks.push(PrintMark::Text {
            at,
            width,
            size,
            text,
            color,
        });
    }
}

fn bar(
    marks: &mut Vec<PrintMark>,
    y: f32,
    (start, end): (NaiveDateTime, NaiveDateTime),
    (from, through): (NaiveDateTime, NaiveDateTime),
    x: &impl Fn(NaiveDateTime) -> f32,
    color: Color,
    height: f32,
) {
    if start < through && end >= from {
        marks.push(PrintMark::Rect {
            at: [x(start), y],
            size: [(x(end) - x(start)).max(1.0), height],
            color,
        });
    }
}
