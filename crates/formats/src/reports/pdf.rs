mod calendar;
mod gantt_print;
mod network;
pub use calendar::{CalendarPdf, calendar_pdf};
pub use gantt_print::{
    GanttPrintColumn, GanttPrintDocument, GanttPrintOptions, GanttPrintPage, GanttPrintRow,
    PrintMark, gantt_print_document,
};
pub use network::{
    NetworkLegend, NetworkPaper, NetworkPdf, NetworkPdfPreview, NetworkPrintDocument, network_pdf,
    network_pdf_preview, network_print_document,
};

use super::design::ReportTextFace;
use crate::gantt_text::{GanttFont, ShapedText, needs_fallback};
use anyhow::{Result, ensure};
use chrono::{Days, NaiveDate, NaiveDateTime};
use jacaplan_core::{
    InterimDates, MAX_BASELINE_SLOT, MAX_INTERIM_SLOT, Plan, Schedule, TaskSplit, TimelineBar,
    TimelineColor, TimelineRange, Timing, baseline_name, interim_name, pack_timeline_rows,
};
use pdf_writer::{
    Content, Finish, Name, Pdf, Rect, Ref, Str, TextStr,
    types::{CidFontType, FontFlags, SystemInfo, UnicodeCmap},
};
use std::{collections::BTreeMap, io::Write};

pub(super) const WIDTH: f32 = 842.0;
pub(super) const HEIGHT: f32 = 595.0;
const LEFT: f32 = 34.0;
const RIGHT: f32 = WIDTH - LEFT;
const CHART: f32 = 326.0;
const TOP: f32 = 484.0;
const ROW: f32 = 19.0;
const ROWS: usize = 22;
const BASELINE_SPACING: f32 = 4.0;
const FONT: Name<'_> = Name(b"Report");
const INK: (f32, f32, f32) = (0.105, 0.16, 0.23);
const MUTED: (f32, f32, f32) = (0.30, 0.37, 0.46);
const LINE: (f32, f32, f32) = (0.86, 0.89, 0.93);
const TASK: (f32, f32, f32) = (0.05, 0.47, 0.48);
const CRITICAL: (f32, f32, f32) = (0.67, 0.25, 0.14);
const COMPLETE: (f32, f32, f32) = (0.10, 0.23, 0.39);
const STATUS: (f32, f32, f32) = (0.38, 0.25, 0.64);
const INTERIM: (f32, f32, f32) = (0.41, 0.37, 0.15);
type Color = (f32, f32, f32);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GanttPdf {
    pub from: NaiveDate,
    pub through: NaiveDate,
    pub baseline: bool,
}

struct DateBand {
    start: NaiveDateTime,
    finish: NaiveDateTime,
}

impl DateBand {
    fn x(&self, at: NaiveDateTime) -> f32 {
        let ratio = (at - self.start).num_minutes() as f64
            / (self.finish - self.start).num_minutes() as f64;
        CHART + (RIGHT - CHART) * ratio as f32
    }

    fn contains(&self, at: NaiveDateTime) -> bool {
        self.start <= at && at < self.finish
    }

    fn overlaps(&self, start: NaiveDateTime, finish: NaiveDateTime) -> bool {
        start < self.finish && finish >= self.start
    }

    fn includes_dates(&self, dates: InterimDates) -> bool {
        dates.range().map_or_else(
            || {
                [dates.start, dates.finish]
                    .into_iter()
                    .flatten()
                    .any(|at| self.contains(at))
            },
            |(start, finish)| self.overlaps(start, finish),
        )
    }
}

pub fn gantt_pdf(plan: &Plan, schedule: &Schedule, options: GanttPdf) -> Result<Vec<u8>> {
    gantt_pdf_for_baseline(plan, schedule, options, 0)
}

pub fn gantt_pdf_for_baseline(
    plan: &Plan,
    schedule: &Schedule,
    options: GanttPdf,
    slot: u8,
) -> Result<Vec<u8>> {
    gantt_pdf_for_baselines(plan, schedule, options, &[slot])
}

pub fn gantt_pdf_for_baselines(
    plan: &Plan,
    schedule: &Schedule,
    options: GanttPdf,
    slots: &[u8],
) -> Result<Vec<u8>> {
    gantt_pdf_for_comparisons(plan, schedule, options, slots, None)
}

pub fn gantt_pdf_for_comparisons(
    plan: &Plan,
    schedule: &Schedule,
    options: GanttPdf,
    slots: &[u8],
    interim_slot: Option<u8>,
) -> Result<Vec<u8>> {
    ensure!(
        slots.iter().all(|&slot| slot <= MAX_BASELINE_SLOT),
        "Choose baseline slots from 0 to {MAX_BASELINE_SLOT}",
    );
    ensure!(
        interim_slot.is_none_or(|slot| (1..=MAX_INTERIM_SLOT).contains(&slot)),
        "Choose an interim plan slot from 1 to {MAX_INTERIM_SLOT}"
    );
    ensure!(
        options.from <= options.through,
        "The PDF end date must be on or after its start date"
    );
    let days = (options.through - options.from).num_days() as u64 + 1;
    let days_per_page = if days <= 112 {
        28
    } else {
        days.div_ceil(4).max(28)
    };
    let midnight = |date: NaiveDate| date.and_hms_opt(0, 0, 0).unwrap();
    let mut bands = Vec::new();
    let mut start = options.from;
    for offset in (0..days).step_by(days_per_page as usize) {
        let end = start
            .checked_add_days(Days::new((days - offset).min(days_per_page)))
            .ok_or_else(|| anyhow::anyhow!("The PDF end date is outside the supported range"))?;
        bands.push(DateBand {
            start: midnight(start),
            finish: midnight(end),
        });
        start = end;
    }
    let baselines: Vec<_> = plan
        .baselines()
        .filter(|&(slot, _)| options.baseline && slots.contains(&slot))
        .map(|(slot, baseline)| {
            let (r, g, b) = super::BASELINE_COLORS[usize::from(slot)];
            let unit = |channel| f32::from(channel) / 255.0;
            (baseline, baseline_name(slot), (unit(r), unit(g), unit(b)))
        })
        .collect();
    let interim = interim_slot.and_then(|slot| {
        plan.interim_plans
            .get(&slot)
            .map(|saved| (saved, interim_name(slot)))
    });
    let lanes = baselines.len() + usize::from(interim.is_some());
    let extra_height = lanes.saturating_sub(1) as f32 * BASELINE_SPACING;
    let row_height = ROW + extra_height;
    let rows_per_page = (ROWS as f32 * ROW / row_height).floor() as usize;
    let mut pages = Vec::new();
    for band in &bands {
        let rows: Vec<_> = schedule
            .rows
            .iter()
            .enumerate()
            .filter_map(|(index, timing)| {
                (timing.scheduled
                    && band.overlaps(timing.start.datetime(), timing.finish.datetime())
                    || baselines.iter().any(|(baseline, _, _)| {
                        baseline
                            .tasks
                            .get(&timing.task)
                            .and_then(|row| row.dates())
                            .is_some_and(|(start, finish)| band.overlaps(start, finish))
                    })
                    || interim
                        .as_ref()
                        .and_then(|(saved, _)| saved.tasks.get(&timing.task))
                        .is_some_and(|&dates| band.includes_dates(dates)))
                .then_some(index)
            })
            .collect();
        if rows.is_empty() {
            pages.push((band, Vec::new()));
        } else {
            pages.extend(rows.chunks(rows_per_page).map(|rows| (band, rows.to_vec())));
        }
    }

    Ok(report_pdf(&plan.name, pages.len(), |index, font| {
        let (band, rows) = &pages[index];
        let mut drawing = Page {
            canvas: Canvas {
                content: Content::new(),
                font,
            },
            band,
        };
        drawing.header(plan, rows.len(), row_height, index + 1, pages.len());
        for (slot, &row) in rows.iter().enumerate() {
            let task = &plan.tasks[row];
            let timing = &schedule.rows[row];
            let bottom = TOP - (slot as f32 + 1.0) * row_height;
            drawing.row(task, timing, plan.is_summary(row), bottom, extra_height);
            if plan.is_summary(row) {
                for &date in plan
                    .milestone_rollups(schedule, row)
                    .keys()
                    .filter(|&&date| band.contains(date))
                {
                    drawing.milestone(date, bottom + extra_height + 9.0, 3.5, TASK);
                }
            }
            for (lane, (baseline, _, color)) in baselines.iter().enumerate() {
                if let Some(saved) = baseline.tasks.get(&task.id)
                    && let Some(range) = saved.dates()
                {
                    let y = bottom + extra_height + 2.0 - lane as f32 * BASELINE_SPACING;
                    drawing.saved_range(range, &saved.splits, y, *color);
                }
            }
            if let Some(&dates) = interim
                .as_ref()
                .and_then(|(saved, _)| saved.tasks.get(&task.id))
            {
                let y = bottom + extra_height + 2.0 - baselines.len() as f32 * BASELINE_SPACING;
                if let Some(range) = dates.range() {
                    drawing.saved_range(range, &[], y, INTERIM);
                } else {
                    for at in [dates.start, dates.finish]
                        .into_iter()
                        .flatten()
                        .filter(|&at| band.contains(at))
                    {
                        let x = band.x(at).clamp(CHART + 0.5, RIGHT - 0.5);
                        drawing.canvas.line((x, y), (x, y + 3.0), 1.0, INTERIM);
                    }
                }
            }
        }
        drawing.legend(
            baselines
                .iter()
                .map(|(_, label, color)| (label.as_str(), *color))
                .chain(interim.as_ref().map(|(_, label)| (label.as_str(), INTERIM))),
            plan.resources.status_date.is_some(),
        );
        drawing.canvas.content
    }))
}

pub fn designed_report_pdf(
    plan: &Plan,
    schedule: &Schedule,
    report: &jacaplan_core::report::Report,
) -> Result<Vec<u8>> {
    use super::design::{Mark, PageGeometry, ReportData, ReportPaint};

    jacaplan_core::report::validate(std::iter::once(report))?;
    let data = ReportData::new(plan, schedule);
    let geometry = PageGeometry::new(report.setup);
    let pictures = pdf_pictures(report)?;
    Ok(report_pdf_with_size(
        &report.name,
        report.pages.len(),
        [geometry.width, geometry.height],
        &pictures,
        |page, fonts, shadings| {
            let mut canvas = Canvas {
                content: Content::new(),
                font: &mut fonts.regular,
            };
            let color = |[r, g, b]: [u8; 3]| {
                (
                    f32::from(r) / 255.0,
                    f32::from(g) / 255.0,
                    f32::from(b) / 255.0,
                )
            };
            for mark in data.page(report, page).0 {
                match mark {
                    Mark::Fill(rect, rgb) => {
                        canvas.rect(
                            rect.x,
                            geometry.height - rect.y - rect.height,
                            rect.width,
                            rect.height,
                            color(rgb),
                        );
                    }
                    Mark::Line {
                        from,
                        to,
                        width,
                        color: rgb,
                    } => {
                        canvas.line(
                            (from[0], geometry.height - from[1]),
                            (to[0], geometry.height - to[1]),
                            width,
                            color(rgb),
                        );
                    }
                    Mark::Polygon {
                        points,
                        fill,
                        stroke,
                        width,
                    } => {
                        if let Some((&[x, y], remaining)) = points.split_first() {
                            let (r, g, b) = color(stroke);
                            let content = &mut canvas.content;
                            content.set_line_width(width).set_stroke_rgb(r, g, b);
                            if let Some(fill) = fill {
                                let (r, g, b) = color(fill);
                                content.set_fill_rgb(r, g, b);
                            }
                            content.move_to(x, geometry.height - y);
                            for &[x, y] in remaining {
                                content.line_to(x, geometry.height - y);
                            }
                            if width == 0.0 {
                                content.close_path().fill_nonzero();
                            } else if fill.is_some() {
                                content.close_fill_nonzero_and_stroke();
                            } else {
                                content.close_and_stroke();
                            }
                        }
                    }
                    Mark::Slice { rim, color: rgb } => {
                        if let Some((first, rest)) = rim.split_first() {
                            let (r, g, b) = color(rgb);
                            let [x, y] = first[0];
                            let content = &mut canvas.content;
                            content
                                .set_fill_rgb(r, g, b)
                                .move_to(x, geometry.height - y);
                            for &[x, y] in rest
                                .iter()
                                .map(|point| &point[0])
                                .chain(rim.iter().rev().map(|point| &point[1]))
                            {
                                content.line_to(x, geometry.height - y);
                            }
                            content.close_path().fill_nonzero();
                        }
                    }
                    Mark::Painted { path, paint } => {
                        let contour = path.contour();
                        let Some((&[x, y], rest)) = contour.split_first() else {
                            continue;
                        };
                        canvas.content.save_state().move_to(x, geometry.height - y);
                        for &[x, y] in rest {
                            canvas.content.line_to(x, geometry.height - y);
                        }
                        canvas.content.close_path().clip_even_odd().end_path();
                        match paint {
                            ReportPaint::Gradient(gradient) => {
                                let index = shadings
                                    .iter()
                                    .position(|saved| saved == &gradient)
                                    .unwrap_or_else(|| {
                                        let next = shadings.len();
                                        shadings.push(gradient);
                                        next
                                    });
                                let name = gradient_name(index);
                                canvas.content.shading(Name(name.as_bytes()));
                            }
                            ReportPaint::Picture {
                                rect,
                                source,
                                picture,
                            } => {
                                draw_pdf_picture(
                                    &mut canvas.content,
                                    geometry.height,
                                    &pictures,
                                    rect,
                                    source,
                                    &picture,
                                );
                            }
                        }
                        canvas.content.restore_state();
                    }
                    Mark::Picture {
                        rect,
                        source,
                        picture,
                    } => {
                        draw_pdf_picture(
                            &mut canvas.content,
                            geometry.height,
                            &pictures,
                            rect,
                            source,
                            &picture,
                        );
                    }
                    Mark::Text {
                        x,
                        top,
                        size,
                        width,
                        color: rgb,
                        face,
                        rotation,
                        text,
                    } => {
                        let turns = f32::from(rotation.quarter_turns());
                        let (x, y) = if turns == 0.0 {
                            (x, geometry.height - top - size)
                        } else {
                            canvas.content.save_state().transform([
                                0.0,
                                -turns,
                                turns,
                                0.0,
                                x,
                                geometry.height - top,
                            ]);
                            (0.0, -size)
                        };
                        if face == ReportTextFace::Regular {
                            canvas.text(x, y, size, width, &text, color(rgb));
                        } else {
                            fonts
                                .emphasis
                                .entry(face)
                                .or_insert_with(|| ReportFont::with_face(face))
                                .draw(&mut canvas.content, [x, y, size, width], &text, color(rgb));
                        }
                        if turns != 0.0 {
                            canvas.content.restore_state();
                        }
                    }
                }
            }
            canvas.content
        },
    ))
}

pub(super) fn report_text_width(text: &str, size: f32) -> f32 {
    ReportTextFace::Regular.width(text, size)
}

pub(super) fn wrap_report_text(text: &str, width: f32, size: f32, rows: usize) -> Vec<String> {
    let font = ReportFont::new();
    let measure = |text: &str| text.chars().map(|ch| font.glyph(ch).1).sum::<f32>() * size;
    let mut lines = Vec::new();
    for paragraph in text.lines() {
        let mut line = String::new();
        let mut used = 0.0;
        for word in paragraph.split_whitespace() {
            let word_width = measure(word);
            let space = if line.is_empty() { 0.0 } else { measure(" ") };
            if used + space + word_width > width && !line.is_empty() {
                lines.push(std::mem::take(&mut line));
                used = 0.0;
            }
            if lines.len() == rows {
                break;
            }
            if !line.is_empty() {
                line.push(' ');
                used += space;
            }
            line.push_str(word);
            used += word_width;
        }
        lines.push(line);
        if lines.len() > rows {
            lines.truncate(rows);
            if let Some(last) = lines.last_mut() {
                last.push('…');
            }
            break;
        }
    }
    lines
}

fn report_pdf(
    title: &str,
    count: usize,
    mut draw: impl FnMut(usize, &mut ReportFont) -> Content,
) -> Vec<u8> {
    report_pdf_with_size(title, count, [WIDTH, HEIGHT], &[], |page, fonts, _| {
        draw(page, &mut fonts.regular)
    })
}

struct PdfPicture<'a> {
    picture: &'a jacaplan_core::report::ReportPicture,
    id: Ref,
    name: String,
}

fn pdf_pictures(report: &jacaplan_core::report::Report) -> Result<Vec<PdfPicture<'_>>> {
    let mut pictures: Vec<PdfPicture<'_>> = Vec::new();
    for picture in report
        .pages
        .iter()
        .flat_map(|page| &page.blocks)
        .flat_map(jacaplan_core::report::ReportBlock::pictures)
    {
        if !pictures
            .iter()
            .any(|entry| std::sync::Arc::ptr_eq(&entry.picture.jpeg, &picture.jpeg))
        {
            // Validate imported or edited native data before embedding its JPEG stream.
            super::design::report_picture_pixels(picture)?;
            let index = pictures.len();
            pictures.push(PdfPicture {
                picture,
                id: Ref::new(10 + 2 * report.pages.len() as i32 + index as i32),
                name: format!("Picture{index}"),
            });
        }
    }
    Ok(pictures)
}

fn draw_pdf_picture(
    content: &mut Content,
    height: f32,
    pictures: &[PdfPicture<'_>],
    rect: super::design::BoxRect,
    source: super::design::BoxRect,
    picture: &jacaplan_core::report::ReportPicture,
) {
    let Some(asset) = pictures
        .iter()
        .find(|entry| std::sync::Arc::ptr_eq(&entry.picture.jpeg, &picture.jpeg))
    else {
        return;
    };
    let width = rect.width / source.width;
    let drawn_height = rect.height / source.height;
    let left = rect.x - source.x * width;
    let top = rect.y - source.y * drawn_height;
    content.save_state();
    if source.x != 0.0 || source.y != 0.0 || source.width != 1.0 || source.height != 1.0 {
        content
            .rect(
                rect.x,
                height - rect.y - rect.height,
                rect.width,
                rect.height,
            )
            .clip_nonzero()
            .end_path();
    }
    content
        .transform([
            width,
            0.0,
            0.0,
            drawn_height,
            left,
            height - top - drawn_height,
        ])
        .x_object(Name(asset.name.as_bytes()))
        .restore_state();
}

fn gradient_name(index: usize) -> String {
    format!("Gradient{index}")
}

fn write_gradient(
    pdf: &mut Pdf,
    gradient: &super::design::AxialGradient,
    height: f32,
    next: &mut i32,
) -> Ref {
    let mut allocate = || {
        let id = Ref::new(*next);
        *next += 1;
        id
    };
    let stops = gradient.stops();
    let functions: Vec<_> = stops
        .windows(2)
        .map(|pair| {
            let id = allocate();
            pdf.exponential_function(id)
                .domain([0.0, 1.0])
                .c0(pair[0].color.map(|channel| f32::from(channel) / 255.0))
                .c1(pair[1].color.map(|channel| f32::from(channel) / 255.0))
                .n(1.0);
            id
        })
        .collect();
    let function = if let [function] = functions.as_slice() {
        *function
    } else {
        let count = functions.len();
        let id = allocate();
        pdf.stitching_function(id)
            .domain([0.0, 1.0])
            .functions(functions)
            .bounds(
                stops[1..stops.len() - 1]
                    .iter()
                    .map(|stop| f32::from(stop.position) / 100.0),
            )
            .encode((0..count).flat_map(|_| [0.0, 1.0]));
        id
    };
    let id = allocate();
    let [[x0, y0], [x1, y1]] = gradient.ends;
    let mut shading = pdf.function_shading(id);
    shading
        .shading_type(pdf_writer::types::FunctionShadingType::Axial)
        .coords([x0, height - y0, x1, height - y1])
        .function(function)
        .extend([true, true]);
    shading.color_space().device_rgb();
    id
}

fn report_pdf_with_size(
    title: &str,
    count: usize,
    size: [f32; 2],
    pictures: &[PdfPicture<'_>],
    mut draw: impl FnMut(usize, &mut ReportFonts, &mut Vec<super::design::AxialGradient>) -> Content,
) -> Vec<u8> {
    let mut pdf = Pdf::new();
    let tree = Ref::new(2);
    let font = Ref::new(3);
    pdf.catalog(Ref::new(1)).pages(tree);
    pdf.document_info(Ref::new(9))
        .title(TextStr(title))
        .creator(TextStr("JacaPlan"));
    let page_ids: Vec<_> = (0..count)
        .map(|index| Ref::new(10 + 2 * index as i32))
        .collect();
    pdf.pages(tree)
        .kids(page_ids.iter().copied())
        .count(count as i32);
    let mut fonts = ReportFonts {
        regular: ReportFont::new(),
        emphasis: BTreeMap::new(),
    };
    let emphasis_id = |face: ReportTextFace| {
        Ref::new(10 + 2 * count as i32 + pictures.len() as i32 + 6 * (face as i32 - 1))
    };
    let fallback_base =
        10 + 2 * count as i32 + pictures.len() as i32 + 6 * ReportTextFace::EMPHASIS.len() as i32;
    let fallback_id = |face: GanttFont| Ref::new(fallback_base + 6 * (face as i32 - 1));
    let mut next_shading = fallback_base + 6 * GanttFont::FALLBACKS.len() as i32;
    for (index, id) in page_ids.into_iter().enumerate() {
        let content_id = Ref::new(11 + 2 * index as i32);
        let mut shadings = Vec::new();
        let content = draw(index, &mut fonts, &mut shadings).finish();
        let gradient_ids: Vec<_> = shadings
            .iter()
            .map(|gradient| write_gradient(&mut pdf, gradient, size[1], &mut next_shading))
            .collect();
        let mut page = pdf.page(id);
        page.media_box(Rect::new(0.0, 0.0, size[0], size[1]))
            .parent(tree)
            .contents(content_id);
        {
            let mut resources = page.resources();
            let mut entries = resources.fonts();
            entries.pair(FONT, font);
            for (&face, styled) in &fonts.emphasis {
                entries.pair(styled.resource(), emphasis_id(face));
            }
            for (&face, fallback) in &fonts.regular.fallbacks {
                entries.pair(fallback.resource(), fallback_id(face));
            }
            entries.finish();
            if !gradient_ids.is_empty() {
                let mut shadings = resources.shadings();
                for (index, id) in gradient_ids.into_iter().enumerate() {
                    shadings.pair(Name(gradient_name(index).as_bytes()), id);
                }
            }
            if !pictures.is_empty() {
                let mut objects = resources.x_objects();
                for image in pictures {
                    objects.pair(Name(image.name.as_bytes()), image.id);
                }
            }
        }
        page.finish();
        pdf.stream(content_id, &content);
    }
    for image in pictures {
        let mut object = pdf.image_xobject(image.id, &image.picture.jpeg);
        object.filter(pdf_writer::Filter::DctDecode);
        object
            .width(i32::from(image.picture.width))
            .height(i32::from(image.picture.height))
            .bits_per_component(8)
            .color_space_name(Name(b"DeviceRGB"));
    }
    fonts.regular.write(&mut pdf, font);
    for (face, fallback) in fonts.regular.fallbacks {
        fallback.write(&mut pdf, fallback_id(face));
    }
    for (face, styled) in fonts.emphasis {
        styled.write(&mut pdf, emphasis_id(face));
    }
    pdf.finish()
}

struct Page<'a> {
    canvas: Canvas<'a>,
    band: &'a DateBand,
}

struct Canvas<'a> {
    content: Content,
    font: &'a mut ReportFont,
}

impl Canvas<'_> {
    fn text(&mut self, x: f32, y: f32, size: f32, max_width: f32, text: &str, color: Color) {
        self.font
            .draw(&mut self.content, [x, y, size, max_width], text, color);
    }

    fn rect(&mut self, x: f32, y: f32, width: f32, height: f32, c: Color) {
        self.content
            .set_fill_rgb(c.0, c.1, c.2)
            .rect(x, y, width, height)
            .fill_nonzero();
    }

    fn line(&mut self, (x1, y1): (f32, f32), (x2, y2): (f32, f32), width: f32, color: Color) {
        self.content
            .set_line_width(width)
            .set_stroke_rgb(color.0, color.1, color.2)
            .move_to(x1, y1)
            .line_to(x2, y2)
            .stroke();
    }
}

impl Page<'_> {
    fn header(&mut self, plan: &Plan, rows: usize, row_height: f32, page: usize, count: usize) {
        self.canvas.rect(LEFT, 551.0, 4.0, 18.0, TASK);
        self.canvas
            .text(LEFT + 12.0, 553.0, 19.0, 620.0, &plan.name, INK);
        let time = (self.band.finish - chrono::Duration::days(1)).date();
        self.canvas.text(
            LEFT,
            527.0,
            11.0,
            600.0,
            &format!(
                "Schedule   |   {} - {}",
                self.band.start.format("%d %b %Y"),
                time.format("%d %b %Y")
            ),
            MUTED,
        );
        self.canvas
            .rect(LEFT, TOP, RIGHT - LEFT, 26.0, (0.91, 0.94, 0.96));
        self.canvas
            .text(LEFT + 7.0, TOP + 9.0, 10.0, 150.0, "Task", INK);
        self.canvas.text(201.0, TOP + 9.0, 9.0, 59.0, "Start", INK);
        self.canvas.text(265.0, TOP + 9.0, 9.0, 56.0, "Finish", INK);
        let bottom = TOP - rows as f32 * row_height;
        let span = (self.band.finish - self.band.start).num_days();
        let step = (span as u64).div_ceil(5);
        if span <= 31 {
            for offset in 0..span {
                let date = self.band.start.date() + chrono::Duration::days(offset);
                if !plan.project_is_working(date) {
                    let x = self.band.x(date.and_hms_opt(0, 0, 0).unwrap());
                    self.canvas.rect(
                        x,
                        bottom,
                        (RIGHT - CHART) / span as f32,
                        TOP - bottom,
                        (0.96, 0.97, 0.98),
                    );
                }
            }
        }
        for offset in (0..span).step_by(step as usize) {
            let at = self.band.start + chrono::Duration::days(offset);
            let x = self.band.x(at);
            self.canvas.line((x, bottom), (x, TOP + 26.0), 0.45, LINE);
            self.canvas.text(
                x + 5.0,
                TOP + 9.0,
                9.0,
                (RIGHT - x - 7.0).max(0.0),
                &at.format("%d %b").to_string(),
                INK,
            );
        }
        if let Some(date) = plan.resources.status_date {
            let at = date.and_hms_opt(0, 0, 0).unwrap();
            if self.band.contains(at) {
                let x = self.band.x(at);
                self.canvas.line((x, bottom), (x, TOP), 0.85, STATUS);
            }
        }
        self.canvas.line((LEFT, 47.0), (RIGHT, 47.0), 0.6, LINE);
        self.canvas.text(
            RIGHT - 90.0,
            31.0,
            9.0,
            90.0,
            &format!("Page {page} of {count}"),
            MUTED,
        );
        if rows == 0 {
            self.canvas.text(
                LEFT + 7.0,
                TOP - 24.0,
                11.0,
                270.0,
                "No tasks in this date range",
                MUTED,
            );
        }
    }

    fn row(
        &mut self,
        task: &jacaplan_core::Task,
        timing: &Timing,
        summary: bool,
        bottom: f32,
        extra_height: f32,
    ) {
        let y = bottom + extra_height;
        let indent = (task.depth.min(6) as f32) * 7.0;
        let name = format!("{}  {}", task.id, task.name);
        self.canvas.text(
            LEFT + 7.0 + indent,
            y + 6.0,
            9.5,
            151.0 - indent,
            &name,
            INK,
        );
        self.canvas.line((LEFT, bottom), (RIGHT, bottom), 0.4, LINE);
        if !timing.scheduled {
            return;
        }
        for (x, point) in [(201.0, timing.start), (265.0, timing.finish)] {
            self.canvas.text(
                x,
                y + 6.0,
                8.5,
                57.0,
                &point.date.format("%d %b %y").to_string(),
                MUTED,
            );
        }
        let color = if timing.critical() {
            CRITICAL
        } else if summary {
            MUTED
        } else {
            TASK
        };
        if timing.start == timing.finish && self.band.contains(timing.start.datetime()) {
            let color = if timing.percent_complete == 100 {
                COMPLETE
            } else {
                color
            };
            self.milestone(timing.start.datetime(), y + 9.0, 4.0, color);
        } else {
            let complete = if timing.percent_complete == 100 {
                Some(timing.finish.datetime())
            } else {
                timing.progress_edge()
            };
            for (from, to) in timing.bar_segments() {
                self.bar(
                    from.datetime(),
                    to.datetime(),
                    y + 6.0,
                    if summary { 4.0 } else { 7.0 },
                    color,
                );
                if let Some(edge) = complete {
                    self.bar(
                        from.datetime(),
                        to.datetime().min(edge),
                        y + 6.0,
                        3.0,
                        COMPLETE,
                    );
                }
            }
        }
    }

    fn milestone(&mut self, at: NaiveDateTime, y: f32, radius: f32, color: Color) {
        let x = self.band.x(at).clamp(CHART + radius, RIGHT - radius);
        self.canvas
            .content
            .set_fill_rgb(color.0, color.1, color.2)
            .move_to(x - radius, y)
            .line_to(x, y + radius)
            .line_to(x + radius, y)
            .line_to(x, y - radius)
            .close_path()
            .fill_nonzero();
    }

    fn bar(
        &mut self,
        start: NaiveDateTime,
        finish: NaiveDateTime,
        y: f32,
        height: f32,
        color: Color,
    ) {
        if finish < start || !self.band.overlaps(start, finish) {
            return;
        }
        let left = self.band.x(start.max(self.band.start)).min(RIGHT - 1.0);
        let right = self.band.x(finish.min(self.band.finish)).max(left + 1.0);
        self.canvas.rect(left, y, right - left, height, color);
    }

    fn saved_range(
        &mut self,
        (mut from, finish): (NaiveDateTime, NaiveDateTime),
        splits: &[TaskSplit],
        y: f32,
        color: Color,
    ) {
        if from == finish && self.band.contains(from) {
            self.milestone(from, y + 1.0, 1.75, color);
            return;
        }
        for split in splits {
            self.bar(from, split.pause, y, 2.0, color);
            from = split.resume;
        }
        self.bar(from, finish, y, 2.0, color);
    }

    fn legend<'a>(&mut self, baselines: impl Iterator<Item = (&'a str, Color)>, status: bool) {
        let items = [
            ("Task", TASK),
            ("Critical", CRITICAL),
            ("Complete", COMPLETE),
        ]
        .into_iter()
        .chain(baselines)
        .chain(status.then_some(("Status date", STATUS)));
        for (index, (label, color)) in items.enumerate() {
            let x = LEFT + (index % 8) as f32 * 83.0;
            let y = 30.0 - (index / 8) as f32 * 13.0;
            self.canvas.rect(x, y + 1.5, 9.0, 5.0, color);
            self.canvas.text(x + 14.0, y, 9.0, 69.0, label, MUTED);
        }
    }
}

struct ReportFonts {
    regular: ReportFont,
    emphasis: BTreeMap<ReportTextFace, ReportFont>,
}

struct ReportFont {
    face: ReportTextFace,
    fallback_face: Option<GanttFont>,
    fallbacks: BTreeMap<GanttFont, ReportFont>,
    chars: BTreeMap<(char, u16), u16>,
    glyphs: Vec<(char, u16, f32)>,
}

impl ReportFont {
    fn new() -> Self {
        Self::with_face(ReportTextFace::Regular)
    }

    fn with_face(face: ReportTextFace) -> Self {
        Self {
            face,
            fallback_face: None,
            fallbacks: BTreeMap::new(),
            chars: BTreeMap::new(),
            glyphs: vec![(' ', 0, 0.0)],
        }
    }

    fn glyph(&self, ch: char) -> (u16, f32) {
        self.face.glyph(ch)
    }

    fn resource(&self) -> Name<'static> {
        if let Some(face) = self.fallback_face {
            Name(face.name().as_bytes())
        } else if self.face == ReportTextFace::Regular {
            FONT
        } else {
            Name(self.face.name().as_bytes())
        }
    }

    fn draw(
        &mut self,
        content: &mut Content,
        [x, y, size, max_width]: [f32; 4],
        text: &str,
        color: Color,
    ) {
        if self.face == ReportTextFace::Regular && needs_fallback(text) {
            self.draw_shaped(
                content,
                [x, y, size],
                ShapedText::fit(text, max_width / size),
                color,
            );
            return;
        }
        let encoded = self.encode(text, max_width / size);
        content
            .set_fill_rgb(color.0, color.1, color.2)
            .begin_text()
            .set_font(self.resource(), size)
            .next_line(x, y)
            .show(Str(&encoded))
            .end_text();
    }

    fn draw_shaped(
        &mut self,
        content: &mut Content,
        [x, y, size]: [f32; 3],
        shaped: ShapedText<'_>,
        color: Color,
    ) {
        if shaped.glyphs.is_empty() {
            return;
        }
        content
            .begin_marked_content_with_properties(Name(b"Span"))
            .properties()
            .actual_text(TextStr(&shaped.text));
        content.set_fill_rgb(color.0, color.1, color.2).begin_text();
        let mut previous = None;
        // Keep the regular face in the same resource used by other text on the page.
        let mut fallbacks = std::mem::take(&mut self.fallbacks);
        for glyph in &shaped.glyphs {
            let font = if glyph.font == GanttFont::Regular {
                &mut *self
            } else {
                fallbacks.entry(glyph.font).or_insert_with(|| Self {
                    fallback_face: Some(glyph.font),
                    ..Self::new()
                })
            };
            if previous != Some(glyph.font) {
                content.set_font(font.resource(), size);
                previous = Some(glyph.font);
            }
            let metrics = font.metrics();
            let advance = metrics
                .glyph_hor_advance(ttf_parser::GlyphId(glyph.id))
                .unwrap_or_default();
            let width = f32::from(advance) / f32::from(metrics.units_per_em());
            let code = font.code(shaped.character(glyph), glyph.id, width);
            content
                .set_text_matrix([
                    1.0,
                    0.0,
                    0.0,
                    1.0,
                    x + glyph.offset[0] * size,
                    y + glyph.offset[1] * size,
                ])
                .show(Str(&code.to_be_bytes()));
        }
        self.fallbacks = fallbacks;
        content.end_text().end_marked_content();
    }

    fn code(&mut self, ch: char, glyph: u16, width: f32) -> u16 {
        *self.chars.entry((ch, glyph)).or_insert_with(|| {
            let Ok(cid) = u16::try_from(self.glyphs.len()) else {
                return 0;
            };
            self.glyphs.push((ch, glyph, width));
            cid
        })
    }

    fn encode(&mut self, text: &str, max_width: f32) -> Vec<u8> {
        let text: Vec<_> = text
            .chars()
            .map(|ch| if ch.is_control() { ' ' } else { ch })
            .collect();
        let ellipsis = '…';
        let clipped = text.iter().map(|&ch| self.glyph(ch).1).sum::<f32>() > max_width;
        let margin = if clipped { self.glyph(ellipsis).1 } else { 0.0 };
        let mut width = 0.0;
        let visible = text
            .into_iter()
            .take_while(|&ch| {
                width += self.glyph(ch).1;
                width <= max_width - margin
            })
            .collect::<Vec<_>>();
        let ending = (clipped && margin <= max_width).then_some(ellipsis);
        let mut out = Vec::new();
        for ch in visible.into_iter().chain(ending) {
            let (glyph, width) = self.glyph(ch);
            let cid = self.code(ch, glyph, width);
            out.extend(cid.to_be_bytes());
        }
        out
    }

    fn metrics(&self) -> &ttf_parser::Face<'static> {
        self.fallback_face
            .map_or_else(|| self.face.metrics(), |face| face.face())
    }

    fn write(&self, pdf: &mut Pdf, font: Ref) {
        let cid = Ref::new(font.get() + 1);
        let descriptor = Ref::new(font.get() + 2);
        let data = Ref::new(font.get() + 3);
        let cmap = Ref::new(font.get() + 4);
        let glyph_map = Ref::new(font.get() + 5);
        let name = self.fallback_face.map_or(self.face.name(), GanttFont::name);
        let typeface = Name(name.as_bytes());
        let metrics = self.metrics();
        let info = SystemInfo {
            registry: Str(b"Adobe"),
            ordering: Str(b"Identity"),
            supplement: 0,
        };
        pdf.type0_font(font)
            .base_font(typeface)
            .encoding_predefined(Name(b"Identity-H"))
            .descendant_font(cid)
            .to_unicode(cmap);
        let mut widths = pdf.cid_font(cid);
        widths
            .subtype(CidFontType::Type2)
            .base_font(typeface)
            .system_info(info)
            .font_descriptor(descriptor)
            .cid_to_gid_map_stream(glyph_map);
        widths
            .widths()
            .consecutive(0, self.glyphs.iter().map(|&(_, _, width)| width * 1000.0));
        widths.finish();
        let bbox = metrics.global_bounding_box();
        let scale = |value: i16| f32::from(value) * 1000.0 / f32::from(metrics.units_per_em());
        let mut flags = FontFlags::SYMBOLIC;
        if metrics.is_italic() {
            flags |= FontFlags::ITALIC;
        }
        pdf.font_descriptor(descriptor)
            .name(typeface)
            .flags(flags)
            .bbox(Rect::new(
                scale(bbox.x_min),
                scale(bbox.y_min),
                scale(bbox.x_max),
                scale(bbox.y_max),
            ))
            .italic_angle(metrics.italic_angle())
            .ascent(scale(metrics.ascender()))
            .descent(scale(metrics.descender()))
            .cap_height(scale(metrics.capital_height().unwrap_or(700)))
            .stem_v(70.0)
            .font_file2(data);
        if let Some(face) = self.fallback_face {
            let bytes = face.bytes();
            let mut compressed =
                flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
            compressed.write_all(bytes).unwrap();
            let compressed = compressed.finish().unwrap();
            pdf.stream(data, &compressed)
                .filter(pdf_writer::Filter::FlateDecode)
                .pair(Name(b"Length1"), bytes.len() as i32);
        } else {
            let bytes = self.face.bytes();
            pdf.stream(data, bytes)
                .pair(Name(b"Length1"), bytes.len() as i32);
        }
        let map_name = format!("{name}-Unicode");
        let mut unicode = UnicodeCmap::new(Name(map_name.as_bytes()), info);
        for (&(ch, _), &code) in &self.chars {
            unicode.pair(code, ch);
        }
        let unicode = unicode.finish();
        pdf.stream(cmap, &unicode);
        let map: Vec<_> = self
            .glyphs
            .iter()
            .flat_map(|&(_, glyph, _)| glyph.to_be_bytes())
            .collect();
        pdf.stream(glyph_map, &map);
    }
}

const TIMELINE_ROW: f32 = 39.0;
const TIMELINE_ROWS_PER_PAGE: usize = 11;
const TIMELINE_TOP: f32 = 480.0;

struct TimelinePrint<'a> {
    bar: &'a TimelineBar,
    range: TimelineRange,
    items: Vec<TimelinePrintItem<'a>>,
    rows: usize,
}

struct TimelinePrintItem<'a> {
    name: &'a str,
    dates: String,
    start: f32,
    finish: f32,
    completed: Option<f32>,
    label: f32,
    label_width: f32,
    row: usize,
    callout: bool,
    milestone: bool,
    color: Color,
}

pub fn timeline_pdf(plan: &Plan, schedule: &Schedule) -> Result<Vec<u8>> {
    ensure!(
        !plan.timeline.is_empty(),
        "Add a timeline before exporting it"
    );
    let font = ReportFont::new();
    let sections = plan
        .timeline
        .iter()
        .map(|bar| TimelinePrint::new(plan, schedule, bar, &font))
        .collect::<Vec<_>>();
    let pages = sections
        .iter()
        .flat_map(|section| {
            (0..section.rows.max(1))
                .step_by(TIMELINE_ROWS_PER_PAGE)
                .map(move |offset| (section, offset))
        })
        .collect::<Vec<_>>();
    Ok(report_pdf(&plan.name, pages.len(), |index, font| {
        let (section, offset) = pages[index];
        let mut canvas = Canvas {
            content: Content::new(),
            font,
        };
        section.draw(&mut canvas, plan, offset, index + 1, pages.len());
        canvas.content
    }))
}

impl<'a> TimelinePrint<'a> {
    fn new(
        plan: &'a Plan,
        schedule: &'a Schedule,
        bar: &'a TimelineBar,
        font: &ReportFont,
    ) -> Self {
        let range = bar.visible_range(plan, schedule);
        let x = |at| LEFT + 5.0 + range.fraction(at).clamp(0.0, 1.0) * (RIGHT - LEFT - 10.0);
        let text_width =
            |text: &str, size| text.chars().map(|ch| font.glyph(ch).1 * size).sum::<f32>();
        let mut spans = Vec::new();
        let mut items = Vec::new();
        for (task, timing, entry) in bar
            .tasks(plan, schedule)
            .filter(|(_, timing, _)| range.includes(timing))
        {
            let start = x(timing.start.datetime());
            let finish = x(timing.finish.datetime()).max(start + 1.5);
            let dates = bar.dates.task_label(timing).replace('–', "-");
            let label_width = text_width(&task.name, 11.0)
                .max(text_width(&dates, 9.0))
                .ceil()
                .clamp(18.0, 260.0)
                + 13.0;
            let label = if entry.callout {
                (start + finish - label_width) * 0.5
            } else {
                start
            };
            let label = label.clamp(LEFT, RIGHT - label_width);
            let color = match entry.color {
                TimelineColor::Automatic if timing.critical() => CRITICAL,
                TimelineColor::Automatic | TimelineColor::Green => TASK,
                TimelineColor::Blue => (0.18, 0.33, 0.78),
                TimelineColor::Violet => (0.42, 0.18, 0.59),
                TimelineColor::Orange => (0.71, 0.36, 0.14),
                TimelineColor::Gray => MUTED,
            };
            spans.push((
                (start.min(label) - 6.0).floor() as i32,
                (finish.max(label + label_width) + 6.0).ceil() as i32,
                entry.row,
            ));
            items.push(TimelinePrintItem {
                name: &task.name,
                dates,
                start,
                finish,
                completed: timing
                    .progress_edge()
                    .map(x)
                    .filter(|&complete| complete > start),
                label,
                label_width,
                row: 0,
                callout: entry.callout,
                milestone: timing.start == timing.finish,
                color,
            });
        }
        let (assigned, rows) = pack_timeline_rows(&spans);
        for (item, row) in items.iter_mut().zip(assigned) {
            item.row = row;
        }
        Self {
            bar,
            range,
            items,
            rows,
        }
    }

    fn draw(&self, canvas: &mut Canvas<'_>, plan: &Plan, offset: usize, page: usize, count: usize) {
        canvas.text(LEFT, 555.0, 12.0, 710.0, &plan.name, MUTED);
        canvas.text(LEFT, 526.0, 20.0, 710.0, &self.bar.name, INK);
        let page_end = (offset + TIMELINE_ROWS_PER_PAGE).min(self.rows.max(1));
        let bottom = TIMELINE_TOP - (page_end - offset) as f32 * TIMELINE_ROW;
        canvas.rect(
            LEFT,
            bottom,
            RIGHT - LEFT,
            TIMELINE_TOP - bottom,
            (0.96, 0.97, 0.98),
        );
        let start = self.range.from.to_string();
        let finish = self.range.through.to_string();
        canvas.text(LEFT, 493.0, 10.0, 140.0, &start, MUTED);
        if self.range.days() > 1 {
            canvas.text(RIGHT - 59.0, 493.0, 10.0, 59.0, &finish, MUTED);
            let last = self.range.days() - 1;
            let ticks = last.min(6);
            for tick in 1..ticks {
                let offset = (last * tick + ticks / 2) / ticks;
                let date = self.range.from + chrono::Duration::days(offset);
                let fraction = offset as f32 / self.range.days() as f32;
                let x = LEFT + 5.0 + fraction * (RIGHT - LEFT - 10.0);
                canvas.line((x, bottom), (x, TIMELINE_TOP), 0.6, LINE);
                canvas.text(
                    x - 21.0,
                    493.0,
                    9.0,
                    58.0,
                    &self.bar.dates.label(date),
                    MUTED,
                );
            }
        }
        for row in offset..=page_end {
            let y = TIMELINE_TOP - (row - offset) as f32 * TIMELINE_ROW;
            canvas.line((LEFT, y), (RIGHT, y), 0.65, LINE);
        }
        if self.items.is_empty() {
            canvas.text(
                LEFT + 12.0,
                TIMELINE_TOP - 22.0,
                11.0,
                630.0,
                "No scheduled tasks in this date range.",
                MUTED,
            );
        }
        for item in self
            .items
            .iter()
            .filter(|item| (offset..page_end).contains(&item.row))
        {
            let y = TIMELINE_TOP - (item.row - offset) as f32 * TIMELINE_ROW;
            let bar_y = if item.callout { y - 32.0 } else { y - 8.0 };
            let label_y = if item.callout { y - 15.0 } else { y - 22.0 };
            if item.callout {
                let anchor = if item.milestone {
                    item.start
                } else {
                    (item.start + item.finish) * 0.5
                };
                canvas.line(
                    (item.label + item.label_width * 0.5, label_y - 11.0),
                    (anchor, bar_y),
                    0.9,
                    item.color,
                );
                canvas.rect(
                    item.label,
                    label_y - 11.0,
                    item.label_width,
                    25.0,
                    (1.0, 1.0, 1.0),
                );
                canvas.rect(item.label, label_y - 11.0, 2.0, 25.0, item.color);
            }
            if item.milestone {
                let x = item.start;
                let (red, green, blue) = item.color;
                canvas
                    .content
                    .set_fill_rgb(red, green, blue)
                    .move_to(x, bar_y + 4.5)
                    .line_to(x + 4.5, bar_y)
                    .line_to(x, bar_y - 4.5)
                    .line_to(x - 4.5, bar_y)
                    .close_path()
                    .fill_nonzero();
            } else {
                canvas.rect(
                    item.start,
                    bar_y - 2.5,
                    item.finish - item.start,
                    5.0,
                    item.color,
                );
                if let Some(complete) = item.completed {
                    canvas.line(
                        (item.start, bar_y),
                        (complete.min(item.finish), bar_y),
                        1.5,
                        COMPLETE,
                    );
                }
            }
            canvas.text(
                item.label + 6.0,
                label_y,
                11.0,
                item.label_width - 12.0,
                item.name,
                INK,
            );
            canvas.text(
                item.label + 6.0,
                label_y - 10.0,
                9.0,
                item.label_width - 12.0,
                &item.dates,
                MUTED,
            );
        }
        canvas.text(
            RIGHT - 62.0,
            30.0,
            10.0,
            62.0,
            &format!("{page} / {count}"),
            MUTED,
        );
    }
}
