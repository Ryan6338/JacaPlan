mod chart_filter;
mod charts;
mod paint;
mod pictures;
mod raster;
mod rows;
mod shapes;
mod tables;
mod text;
mod time;
mod week;

pub use chart_filter::ChartFilterOptions;
pub use charts::labels::ChartDataLabelRegion;
pub use charts::points::ChartPointRegion;
pub use charts::style::report_series_color;
pub use charts::titles::ChartTitleRegion;
pub use paint::{AxialGradient, FillPath, ReportPaint, clip_fill_polygon};
pub use pictures::{open_report_picture, report_picture_pixels};
pub use raster::{ReportImage, report_page_image};
pub use tables::TableCellRegion;
pub use text::ReportTextFace;

use super::pdf::{report_text_width, wrap_report_text};
use chrono::{Local, NaiveDate};
use jacaplan_core::{
    AssignmentsByTask, Plan, ResourceId, ResourceKind, Schedule,
    report::{
        REPORT_COLUMNS, REPORT_ROWS, Report, ReportAccent, ReportAppearance, ReportBlock,
        ReportBounds, ReportChart, ReportChartCategoryKey, ReportChartFill, ReportContent,
        ReportFrame, ReportMetric, ReportPageSetup, ReportPicture, ReportPictureFit,
        ReportPictureFormat, ReportPointKey, ReportSeries, ReportSeriesKey, ReportTextAlign,
        ReportTheme,
    },
};
use std::{cell::OnceCell, cmp::Reverse};
use week::{ReportingWeek, WeeklyWork};

type Rgb = [u8; 3];
const INK: Rgb = [30, 40, 60];
const MUTED: Rgb = [79, 94, 116];
const LINE: Rgb = [219, 226, 236];
const WHITE: Rgb = [255, 255, 255];
const SHADE: Rgb = [241, 245, 250];

const DEFAULT_GEOMETRY: PageGeometry = PageGeometry::new(ReportPageSetup::DEFAULT);
pub const PAGE_WIDTH: f32 = DEFAULT_GEOMETRY.width;
pub const PAGE_HEIGHT: f32 = DEFAULT_GEOMETRY.height;
pub const GRID_CELL: [f32; 2] = DEFAULT_GEOMETRY.cell;

#[derive(Clone, Copy)]
pub struct PageGeometry {
    pub width: f32,
    pub height: f32,
    pub cell: [f32; 2],
    origin: [f32; 2],
    content_width: f32,
    theme: ReportTheme,
}

impl PageGeometry {
    pub const fn new(setup: ReportPageSetup) -> Self {
        let [width, height] = setup.size();
        let width = width as f32;
        let height = height as f32;
        let x = setup.margins.left as f32;
        let y = (setup.margins.top as u32 + setup.heading_space()) as f32;
        let content_width = width - x - setup.margins.right as f32;
        let content_height = height - y - setup.margins.bottom as f32 - setup.footer_space() as f32;
        Self {
            width,
            height,
            content_width,
            theme: setup.theme,
            origin: [x, y],
            cell: [
                content_width / REPORT_COLUMNS as f32,
                content_height / REPORT_ROWS as f32,
            ],
        }
    }

    pub fn block_rect(self, bounds: ReportBounds) -> BoxRect {
        BoxRect {
            x: self.origin[0] + f32::from(bounds.x) * self.cell[0],
            y: self.origin[1] + f32::from(bounds.y) * self.cell[1],
            width: f32::from(bounds.width) * self.cell[0] - 6.0,
            height: f32::from(bounds.height) * self.cell[1] - 6.0,
        }
    }
}

#[derive(Clone, Copy)]
pub struct BoxRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

pub fn block_rect(bounds: ReportBounds) -> BoxRect {
    DEFAULT_GEOMETRY.block_rect(bounds)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextRotation {
    None,
    Counterclockwise,
    Clockwise,
}

impl TextRotation {
    pub fn quarter_turns(self) -> i8 {
        match self {
            Self::None => 0,
            Self::Counterclockwise => -1,
            Self::Clockwise => 1,
        }
    }
}

pub enum Mark {
    Fill(BoxRect, Rgb),
    Line {
        from: [f32; 2],
        to: [f32; 2],
        width: f32,
        color: Rgb,
    },
    Polygon {
        points: Vec<[f32; 2]>,
        fill: Option<Rgb>,
        stroke: Rgb,
        width: f32,
    },
    Slice {
        /// Outer and inner points at each step along the sector's arc.
        rim: Vec<[[f32; 2]; 2]>,
        color: Rgb,
    },
    Painted {
        path: FillPath,
        paint: ReportPaint,
    },
    Picture {
        rect: BoxRect,
        source: BoxRect,
        picture: ReportPicture,
    },
    Text {
        x: f32,
        top: f32,
        size: f32,
        width: f32,
        color: Rgb,
        face: ReportTextFace,
        rotation: TextRotation,
        text: String,
    },
}

#[derive(Default)]
pub struct Drawing(
    pub Vec<Mark>,
    charts::titles::TitleLayer,
    charts::labels::Layer,
    Vec<TableCellRegion>,
    charts::points::Layer,
);

impl Drawing {
    pub fn table_cells(&self) -> &[TableCellRegion] {
        &self.3
    }
    pub fn chart_titles(&self) -> &[ChartTitleRegion] {
        self.1.regions()
    }

    pub fn chart_points(&self) -> &[ChartPointRegion] {
        &self.4.regions
    }

    pub fn data_labels(&self) -> impl DoubleEndedIterator<Item = &ChartDataLabelRegion> {
        self.2.regions()
    }

    fn themed(mut self, theme: ReportTheme) -> Self {
        if theme == ReportTheme::Grayscale {
            fn gray([r, g, b]: Rgb) -> Rgb {
                let level = (u16::from(r) * 21 + u16::from(g) * 72 + u16::from(b) * 7) / 100;
                [level as u8; 3]
            }
            for mark in &mut self.0 {
                match mark {
                    Mark::Fill(_, color)
                    | Mark::Line { color, .. }
                    | Mark::Slice { color, .. }
                    | Mark::Text { color, .. } => {
                        *color = gray(*color);
                    }
                    Mark::Polygon { fill, stroke, .. } => {
                        *fill = fill.map(gray);
                        *stroke = gray(*stroke);
                    }
                    Mark::Painted {
                        paint: ReportPaint::Gradient(gradient),
                        ..
                    } => {
                        for stop in &mut gradient.gradient.stops {
                            stop.color = gray(stop.color);
                        }
                    }
                    Mark::Picture { .. } | Mark::Painted { .. } => {}
                }
            }
        }
        self
    }

    fn paint(
        &mut self,
        path: FillPath,
        fill: &jacaplan_core::report::ReportChartFill,
        fallback: Option<Rgb>,
    ) {
        self.0.extend(paint::fill(path, fill, fallback));
    }

    fn plot_fill(&mut self, path: FillPath, fallback: Option<Rgb>) {
        self.0
            .extend(paint::fill(path, &self.4.plot_fill, fallback));
    }

    fn fill(&mut self, x: f32, y: f32, width: f32, height: f32, color: Rgb) {
        self.0.push(Mark::Fill(
            BoxRect {
                x,
                y,
                width,
                height,
            },
            color,
        ));
    }

    fn line(&mut self, from: [f32; 2], to: [f32; 2], width: f32, color: Rgb) {
        self.0.push(Mark::Line {
            from,
            to,
            width,
            color,
        });
    }

    fn text(
        &mut self,
        x: f32,
        top: f32,
        width: f32,
        size: f32,
        color: Rgb,
        text: impl Into<String>,
    ) {
        self.0.push(Mark::Text {
            x,
            top,
            size,
            width,
            color,
            face: ReportTextFace::Regular,
            rotation: TextRotation::None,
            text: text.into(),
        });
    }
}

struct ResourceRow<'a> {
    id: ResourceId,
    name: &'a str,
    group: &'a str,
    kind: ResourceKind,
    work: u128,
    actual_work: u128,
    remaining_work: u128,
    overallocated: bool,
    assigned: bool,
    cost: u128,
    actual_cost: u128,
}

fn block_inner(rect: BoxRect) -> BoxRect {
    BoxRect {
        x: rect.x + 11.0,
        y: rect.y + 11.0,
        width: rect.width - 22.0,
        height: rect.height - 20.0,
    }
}

pub struct ReportData<'a> {
    plan: &'a Plan,
    schedule: &'a Schedule,
    status_date: NaiveDate,
    resources: Vec<ResourceRow<'a>>,
    task_status: [u128; 3],
    milestone_status: [u128; 4],
    critical: usize,
    work: [u128; 2],
    week: ReportingWeek,
    weekly_work: OnceCell<Vec<WeeklyWork>>,
    assignments_by_task: OnceCell<AssignmentsByTask<'a>>,
    current_risk: OnceCell<Option<&'a jacaplan_core::schedule_risk::SavedRun>>,
}

impl<'a> ReportData<'a> {
    pub fn new(plan: &'a Plan, schedule: &'a Schedule) -> Self {
        Self::at(plan, schedule, Local::now().date_naive())
    }

    pub fn at(plan: &'a Plan, schedule: &'a Schedule, today: NaiveDate) -> Self {
        let mut task_status = [0; 3];
        let status_date = plan.resources.status_date.unwrap_or(today);
        let mut milestone_status = [0; 4];
        let mut critical = 0;
        for (_, row) in schedule
            .rows
            .iter()
            .enumerate()
            .filter(|(index, row)| row.active && row.scheduled && !plan.is_summary(*index))
        {
            let status = match row.percent_complete {
                100 => 0,
                0 => 2,
                _ => 1,
            };
            task_status[status] += 1;
            if row.milestone {
                milestone_status[rows::milestone_status(row, status_date)] += 1;
            }
            if status != 0 && row.critical() {
                critical += 1;
            }
        }
        let mut work = [0; 2];
        let resources = plan
            .resources
            .pool
            .iter()
            .filter(|(_, resource)| !resource.budget)
            .map(|(id, resource)| {
                let mut row = ResourceRow {
                    id: *id,
                    name: &resource.name,
                    group: &resource.group,
                    kind: resource.kind,
                    work: 0,
                    actual_work: 0,
                    remaining_work: 0,
                    overallocated: schedule
                        .resources
                        .overallocations
                        .get(id)
                        .is_some_and(|spans| !spans.is_empty()),
                    assigned: schedule
                        .resources
                        .assignments
                        .get(id)
                        .is_some_and(|assignments| !assignments.is_empty()),
                    cost: 0,
                    actual_cost: 0,
                };
                for assignment in schedule.resources.assignments.get(id).into_iter().flatten() {
                    row.actual_work += u128::from(assignment.actual_work.minutes());
                    row.remaining_work += u128::from(assignment.remaining_work.minutes());
                    row.work += u128::from(assignment.work.minutes());
                    row.cost += assignment.cost;
                    row.actual_cost += assignment.actual_cost;
                }
                work[0] += row.actual_work;
                work[1] += row.remaining_work;
                row
            })
            .collect();
        Self {
            plan,
            schedule,
            status_date,
            resources,
            task_status,
            milestone_status,
            critical,
            work,
            week: ReportingWeek::at(status_date, plan.report_week_start),
            weekly_work: OnceCell::new(),
            assignments_by_task: OnceCell::new(),
            current_risk: OnceCell::new(),
        }
    }

    fn weekly_work(&self, index: usize) -> WeeklyWork {
        self.weekly_work
            .get_or_init(|| self.week.work(self.plan, self.schedule, self.status_date))[index]
    }

    pub fn header(&self, report: &Report, page: usize) -> Drawing {
        let mut out = Drawing::default();
        let setup = report.setup;
        let geometry = PageGeometry::new(setup);
        let left = f32::from(setup.margins.left);
        let top = f32::from(setup.margins.top);
        let width = geometry.content_width;
        if setup.heading {
            out.fill(left, top, 4.0, 52.0, accent(ReportAccent::Blue));
            out.text(left + 15.0, top, width - 15.0, 25.0, INK, &report.name);
            let mut subtitle = self.plan.name.clone();
            if let Some(date) = self.plan.resources.status_date {
                subtitle.push_str(&format!("  ·  Status date {}", date.format("%d %b %Y")));
            }
            out.text(left + 15.0, top + 34.0, width - 15.0, 12.0, MUTED, subtitle);
            out.fill(left, top + 59.0, width, 1.0, LINE);
        }
        if setup.page_numbers {
            out.text(
                left,
                geometry.height - f32::from(setup.margins.bottom) - 12.0,
                width,
                10.0,
                MUTED,
                format!("Page {} of {}", page + 1, report.pages.len()),
            );
        }
        out.themed(setup.theme)
    }

    pub fn block(&self, block: &ReportBlock) -> Drawing {
        self.block_on(block, DEFAULT_GEOMETRY)
    }

    pub fn page(&self, report: &Report, page: usize) -> Drawing {
        let geometry = PageGeometry::new(report.setup);
        let mut drawing = self.header(report, page);
        for block in &report.pages[page].blocks {
            drawing.0.extend(self.block_on(block, geometry).0);
        }
        drawing
    }

    pub fn block_on(&self, block: &ReportBlock, geometry: PageGeometry) -> Drawing {
        let rect = geometry.block_rect(block.bounds);
        let color = accent(block.accent);
        let mut out = Drawing::default();
        let ink = block.appearance.ink.unwrap_or(INK);
        if let ReportContent::Shape {
            shape,
            filled,
            stroke,
        } = &block.content
        {
            let fill = filled.then_some(block.appearance.fill.unwrap_or(color));
            shapes::shape(
                &mut out,
                rect,
                *shape,
                fill,
                block.appearance.ink.unwrap_or(color),
                f32::from(*stroke),
            );
            return out.themed(geometry.theme);
        }
        let chart = block.content.chart_style().is_some();
        let area_fill = if chart {
            &block.appearance.chart_fills.area
        } else {
            &ReportChartFill::Inherit
        };
        let (background, fallback) = match block.appearance.frame {
            ReportFrame::Card | ReportFrame::Outline => {
                if *area_fill == ReportChartFill::None {
                    out.0.push(Mark::Polygon {
                        points: paint::corners(rect).into(),
                        fill: None,
                        stroke: LINE,
                        width: 1.0,
                    });
                } else {
                    out.fill(rect.x, rect.y, rect.width, rect.height, LINE);
                }
                (
                    BoxRect {
                        x: rect.x + 1.0,
                        y: rect.y + 1.0,
                        width: rect.width - 2.0,
                        height: rect.height - 2.0,
                    },
                    Some(block.appearance.fill.unwrap_or(WHITE)),
                )
            }
            ReportFrame::Plain => (rect, block.appearance.fill),
        };
        if let ReportChartFill::Picture { format, .. } = area_fill
            && format.fit == ReportPictureFit::Fit
            && let Some(color) = fallback
        {
            out.0.push(Mark::Fill(background, color));
        }
        out.paint(FillPath::Rect(background), area_fill, fallback);
        if block.appearance.frame == ReportFrame::Card {
            out.fill(rect.x, rect.y, rect.width, 3.0, color);
        }
        let inner = block_inner(rect);
        out.2 = charts::labels::Layer::new(inner, &block.appearance.data_label_overrides);
        out.4.styles.clone_from(&block.appearance.point_styles);
        out.4
            .series_styles
            .clone_from(&block.appearance.series_styles);
        out.4.effect = block.appearance.chart.mark_effect;
        out.4.plot_fill = block.appearance.chart_fills.plot.clone();
        let top = if block.content.chart_style().is_some() {
            charts::titles::heading(
                &mut out,
                inner,
                &block.title,
                block.appearance.chart_heading,
                ink,
            )
        } else if !block.title.is_empty() {
            out.text(inner.x, inner.y, inner.width, 13.0, ink, &block.title);
            21.0
        } else {
            0.0
        };
        let body = BoxRect {
            y: inner.y + top,
            height: inner.height - top,
            ..inner
        };
        match &block.content {
            ReportContent::Text { body: text } if !block.appearance.text_spans.is_empty() => {
                text::draw(&mut out, body, text, &block.appearance, ink);
            }
            ReportContent::Text { body: text } => {
                let size = f32::from(block.appearance.text_size);
                let line_height = size + 4.0;
                for (row, line) in
                    wrap_report_text(text, body.width, size, (body.height / line_height) as usize)
                        .into_iter()
                        .enumerate()
                {
                    let offset = match block.appearance.text_align {
                        ReportTextAlign::Left => 0.0,
                        ReportTextAlign::Center => {
                            (body.width - report_text_width(&line, size)).max(0.0) * 0.5
                        }
                        ReportTextAlign::Right => {
                            (body.width - report_text_width(&line, size)).max(0.0)
                        }
                    };
                    out.text(
                        body.x + offset,
                        body.y + row as f32 * line_height,
                        body.width - offset,
                        size,
                        ink,
                        line,
                    );
                }
            }
            ReportContent::Metric { metric, baseline } => {
                out.text(
                    body.x,
                    body.y,
                    body.width,
                    23.0,
                    block.appearance.ink.unwrap_or(color),
                    self.metric(*metric, *baseline),
                );
            }
            ReportContent::Chart { series, style } => {
                self.chart(&mut out, body, color, *series, *style, &block.appearance)
            }
            ReportContent::DataChart {
                source,
                category,
                fields,
                query,
                style,
                aggregation,
            } => {
                self.data_chart(
                    &mut out,
                    body,
                    color,
                    charts::ChartData {
                        source: *source,
                        category: *category,
                        fields,
                        query,
                        style: *style,
                        aggregation: *aggregation,
                        appearance: &block.appearance,
                    },
                );
            }
            ReportContent::TimeChart { chart } => {
                self.time_chart(&mut out, body, color, chart, &block.appearance)
            }
            ReportContent::Shape { .. } => unreachable!("Shapes are drawn directly on the page"),
            ReportContent::Picture { picture } => {
                if body.width > 0.0 && body.height > 0.0 {
                    out.0
                        .push(place_picture(body, picture, block.appearance.picture));
                }
            }
            ReportContent::Table { .. } => {
                self.table(&mut out, body, color, block);
            }
            ReportContent::ProjectTable { table } => {
                self.project_table(&mut out, body, color, block, table);
            }
            ReportContent::ScheduleRisk { section } => {
                self.schedule_risk(&mut out, body, ink, *section);
            }
        }
        out.4.finish(&mut out.0);
        out.2.finish(&mut out.0);
        out.1.finish(&mut out.0, inner);
        out.themed(geometry.theme)
    }

    fn schedule_risk(
        &self,
        out: &mut Drawing,
        body: BoxRect,
        ink: Rgb,
        section: jacaplan_core::report::ScheduleRiskSection,
    ) {
        use jacaplan_core::report::ScheduleRiskSection;

        // The plan borrowed by this report is immutable. A draft can share a
        // revision with its parent, so cache neither result across reports.
        let Some(saved) = self
            .current_risk
            .get_or_init(|| self.plan.schedule_risk.current(self.plan))
        else {
            let message = if self.plan.schedule_risk.saved.is_some() {
                "Saved schedule risk result is stale. Run and save a current simulation."
            } else {
                "No saved schedule risk simulation."
            };
            out.text(body.x, body.y, body.width, 10.0, ink, message);
            return;
        };
        let run = &saved.simulation;
        out.text(
            body.x,
            body.y,
            body.width,
            9.0,
            ink,
            format!(
                "{} of {} samples finished · seed {} · independent duration estimates",
                run.finish.completed, run.options.iterations, run.options.seed
            ),
        );
        out.text(
            body.x,
            body.y + 12.0,
            body.width,
            9.0,
            ink,
            format!(
                "{} failed samples · {} schedules with conflicts · {} skipped assumptions",
                run.failed,
                run.constraint_conflicts,
                run.skipped_profiles.len() + run.skipped_purchases.len()
            ),
        );
        match section {
            ScheduleRiskSection::FinishCurve => {
                let forecast = &run.finish;
                let values = forecast.percentiles;
                out.text(
                    body.x,
                    body.y + 25.0,
                    body.width,
                    9.0,
                    ink,
                    format!(
                        "P50 {} · P80 {} · P90 {}",
                        values.p50, values.p80, values.p90
                    ),
                );
                out.text(
                    body.x,
                    body.y + 38.0,
                    body.width,
                    9.0,
                    ink,
                    format!(
                        "Deterministic {} · Baseline {}",
                        forecast.deterministic,
                        forecast
                            .baseline
                            .map_or_else(|| "no baseline".into(), |date| date.to_string())
                    ),
                );
                let Some(first) = forecast.bins.first() else {
                    return;
                };
                let Some(last) = forecast.bins.last() else {
                    return;
                };
                let top = body.y + 60.0;
                let axis = body.y + body.height - 16.0;
                if axis <= top {
                    return;
                }
                let width = body.width - 24.0;
                if width <= 0.0 {
                    return;
                }
                let left = body.x + 16.0;
                let span = last
                    .through
                    .signed_duration_since(first.from)
                    .num_minutes()
                    .max(1) as f32;
                let x = |end: chrono::NaiveDateTime| {
                    left + width * end.signed_duration_since(first.from).num_minutes() as f32 / span
                };
                out.line([left, top], [left, axis], 0.6, ink);
                out.line([left, axis], [left + width, axis], 0.6, ink);
                let mut previous = [left, axis];
                for bin in &forecast.bins {
                    let y = axis - (axis - top) * bin.cumulative as f32 / forecast.completed as f32;
                    let next = [x(bin.through), y];
                    out.line(previous, [next[0], previous[1]], 1.3, ink);
                    out.line([next[0], previous[1]], next, 1.3, ink);
                    previous = next;
                }
                out.text(
                    body.x,
                    axis + 3.0,
                    body.width / 2.0,
                    8.0,
                    ink,
                    first.from.date().to_string(),
                );
                if first.from.date() != last.through.date() {
                    out.text(
                        body.x + body.width * 0.55,
                        axis + 3.0,
                        body.width * 0.45,
                        8.0,
                        ink,
                        last.through.date().to_string(),
                    );
                }
            }
            ScheduleRiskSection::Sensitivity => {
                let rows = ((body.height - 27.0) / 14.0).max(0.0) as usize;
                if run.drivers.is_empty() {
                    out.text(
                        body.x,
                        body.y + 26.0,
                        body.width,
                        10.0,
                        ink,
                        "No sampled input had measurable correlation with project finish.",
                    );
                }
                for (row, driver) in run.drivers.iter().take(rows).enumerate() {
                    let id = driver.task;
                    let name = self.plan.index(id).map_or_else(
                        || format!("Task #{id}"),
                        |index| self.plan.tasks[index].name.clone(),
                    );
                    let correlation = f32::from(driver.correlation) / 10_000.0;
                    let y = body.y + 26.0 + row as f32 * 14.0;
                    out.text(
                        body.x,
                        y,
                        body.width * 0.47,
                        9.0,
                        ink,
                        format!("{name} {correlation:+.2}"),
                    );
                    let center = body.x + body.width * 0.73;
                    let endpoint = center + body.width * 0.23 * correlation;
                    out.line([center, y + 2.0], [center, y + 11.0], 0.6, ink);
                    out.fill(
                        center.min(endpoint),
                        y + 4.0,
                        (center - endpoint).abs(),
                        5.0,
                        ink,
                    );
                }
            }
            ScheduleRiskSection::Procurement => {
                let width = body.width / 5.0;
                let draw = |out: &mut Drawing, line: usize, fields: [String; 4]| {
                    for (index, text) in fields.into_iter().enumerate() {
                        let offset = if index == 0 {
                            0.0
                        } else {
                            (index + 1) as f32 * width
                        };
                        let span = if index == 0 { 2.0 * width } else { width };
                        out.text(
                            body.x + offset,
                            body.y + 26.0 + line as f32 * 14.0,
                            span - 2.0,
                            9.0,
                            ink,
                            text,
                        );
                    }
                };
                draw(
                    out,
                    0,
                    ["Procurement item", "P50", "P80", "P90"].map(String::from),
                );
                let available = ((body.height - 41.0) / 14.0).max(0.0) as usize;
                let rows =
                    self.plan
                        .procurement
                        .items()
                        .iter()
                        .enumerate()
                        .filter_map(|(row, item)| {
                            let forecast = run.purchases.get(&item.id)?;
                            Some((row, item, forecast.percentiles))
                        });
                for (line, (row, item, values)) in rows.take(available).enumerate() {
                    let date = |at: chrono::NaiveDateTime| self.plan.localisation.date_time(at);
                    draw(
                        out,
                        line + 1,
                        [
                            format!(
                                "{} · {}",
                                self.schedule.procurement.bom_numbers[row], item.details.name
                            ),
                            date(values.p50),
                            date(values.p80),
                            date(values.p90),
                        ],
                    );
                }
            }
            ScheduleRiskSection::Milestones => {
                let widths = [0.33, 0.17, 0.17, 0.17, 0.16];
                let row = |out: &mut Drawing, line: usize, values: [String; 5]| {
                    let mut x = body.x;
                    for (value, width) in values.into_iter().zip(widths) {
                        let width = width * body.width;
                        out.text(
                            x,
                            body.y + 26.0 + line as f32 * 14.0,
                            width - 2.0,
                            9.0,
                            ink,
                            value,
                        );
                        x += width;
                    }
                };
                row(
                    out,
                    0,
                    ["Milestone", "P50", "P80", "P90", "By deadline"].map(String::from),
                );
                let rows = ((body.height - 41.0) / 14.0).max(0.0) as usize;
                for (line, (&id, forecast)) in run.milestones.iter().take(rows).enumerate() {
                    let name = self.plan.index(id).map_or_else(
                        || format!("Task #{id}"),
                        |index| self.plan.tasks[index].name.clone(),
                    );
                    let values = forecast.percentiles;
                    let chance = forecast.on_time.map_or_else(
                        || "—".into(),
                        |count| {
                            format!(
                                "{:.1}%",
                                100.0 * f64::from(count) / f64::from(forecast.completed)
                            )
                        },
                    );
                    row(
                        out,
                        line + 1,
                        [
                            name,
                            values.p50.date().to_string(),
                            values.p80.date().to_string(),
                            values.p90.date().to_string(),
                            chance,
                        ],
                    );
                }
            }
        }
    }

    fn project_costs(&self) -> [u128; 3] {
        let purchases = self.schedule.procurement.total_costs;
        let total = self.schedule.resources.total_cost + purchases.forecast().cents;
        let actual = self.schedule.resources.actual_cost + purchases.actual.cents;
        [total, actual, total.saturating_sub(actual)]
    }

    fn metric(&self, metric: ReportMetric, slot: u8) -> String {
        let costs = self.schedule.procurement.total_costs;
        let [total, actual, remaining] = self.project_costs();
        let money = |price: jacaplan_core::procurement::Price| {
            let mut text = self.money(price.cents);
            if price.estimated {
                text.push('?');
            }
            text
        };
        match metric {
            ReportMetric::Tasks => self.task_status.iter().sum::<u128>().to_string(),
            ReportMetric::Completed => self.task_status[0].to_string(),
            ReportMetric::ProjectCompletion => self
                .schedule
                .project_percent_complete
                .map_or_else(|| "—".into(), |value| format!("{value}%")),
            ReportMetric::Critical => self.critical.to_string(),
            ReportMetric::OpenMilestones => {
                self.milestone_status[1..].iter().sum::<u128>().to_string()
            }
            ReportMetric::Finish => self
                .schedule
                .finish
                .map_or("—".into(), |at| at.date.format("%d %b %Y").to_string()),
            ReportMetric::Work => hours(self.work.iter().sum()),
            ReportMetric::Cost => self.money(total),
            ReportMetric::ActualCost => self.money(actual),
            ReportMetric::RemainingCost => self.money(remaining),
            ReportMetric::ProcurementForecast => money(costs.forecast()),
            ReportMetric::ProcurementScheduled => money(costs.scheduled),
            ReportMetric::ProcurementCommitted => money(costs.committed),
            ReportMetric::ProcurementActual => money(costs.actual),
            ReportMetric::Purchased => costs.progress(false),
            ReportMetric::Received => costs.progress(true),
            ReportMetric::ProcurementBaseline
            | ReportMetric::ProcurementVariance
            | ReportMetric::ProjectBudget
            | ReportMetric::ProjectVariance => {
                let Some(saved) = self.plan.baseline_at(slot) else {
                    return "—".into();
                };
                let project = matches!(
                    metric,
                    ReportMetric::ProjectBudget | ReportMetric::ProjectVariance
                );
                if !project && saved.procurement.is_none() {
                    return "—".into();
                }
                let budget = saved.procurement.as_ref().map_or(0, |b| b.total.cents)
                    + if project { saved.usage.cost } else { 0 };
                if matches!(
                    metric,
                    ReportMetric::ProjectBudget | ReportMetric::ProcurementBaseline
                ) {
                    return format!(
                        "{} {}",
                        saved.currency,
                        jacaplan_core::display_minor_units(budget)
                    );
                }
                if saved.currency != self.plan.resources.currency {
                    return "—".into();
                }
                let current = if project {
                    total
                } else {
                    costs.forecast().cents
                };
                let sign = if current < budget { "-" } else { "" };
                format!("{sign}{}", self.money(current.abs_diff(budget)))
            }
            ReportMetric::Resources => self.resources.len().to_string(),
            ReportMetric::AssignedWorkResources => self
                .resources
                .iter()
                .filter(|row| row.kind == ResourceKind::Work && row.assigned)
                .count()
                .to_string(),
            ReportMetric::Overallocated => self
                .schedule
                .resources
                .overallocations
                .values()
                .filter(|periods| !periods.is_empty())
                .count()
                .to_string(),
        }
    }

    fn summary_points(&self, series: ReportSeries) -> Vec<(&str, u128, ReportPointKey)> {
        let summary = |values: &[u128]| {
            series
                .summary_categories()
                .iter()
                .copied()
                .zip(values.iter().copied())
                .enumerate()
                .map(|(index, (name, value))| (name, value, ReportPointKey::Summary(index as u8)))
                .collect()
        };
        match series {
            ReportSeries::TaskStatus => summary(&self.task_status),
            ReportSeries::MilestoneStatus => summary(&self.milestone_status),
            ReportSeries::ProjectWork => {
                summary(&[self.work.iter().sum(), self.work[0], self.work[1]])
            }
            ReportSeries::ProjectCost => summary(&self.project_costs()),
            ReportSeries::ResourceWork | ReportSeries::ResourceCost => {
                let mut values: Vec<_> = self
                    .resources
                    .iter()
                    .map(|row| {
                        (
                            row.name,
                            if series == ReportSeries::ResourceWork {
                                row.work
                            } else {
                                row.cost
                            },
                            ReportPointKey::Resource(row.id),
                        )
                    })
                    .collect();
                values.sort_by_key(|(_, value, _)| Reverse(*value));
                values
            }
            ReportSeries::PhaseProgress | ReportSeries::TaskCost => {
                let mut values: Vec<_> = self
                    .plan
                    .tasks
                    .iter()
                    .zip(&self.schedule.rows)
                    .filter(|(task, timing)| task.depth == 0 && timing.active && timing.scheduled)
                    .map(|(task, timing)| {
                        let value = if series == ReportSeries::PhaseProgress {
                            u128::from(timing.percent_complete)
                        } else {
                            self.schedule
                                .resources
                                .task_totals
                                .get(&task.id)
                                .map_or(0, |totals| totals.1)
                        };
                        (task.name.as_str(), value, ReportPointKey::Task(task.id))
                    })
                    .collect();
                if series == ReportSeries::TaskCost {
                    values.sort_by_key(|(_, value, _)| Reverse(*value));
                }
                values
            }
        }
    }

    fn chart(
        &self,
        out: &mut Drawing,
        body: BoxRect,
        color: Rgb,
        series: ReportSeries,
        style: ReportChart,
        appearance: &ReportAppearance,
    ) {
        let elements = appearance.chart;
        let filter = &appearance.chart_filter;
        let series_key = ReportSeriesKey::Summary(series);
        if filter.hidden_series.contains(&series_key) {
            out.text(
                body.x,
                body.y,
                body.width,
                11.0,
                MUTED,
                "All chart series are hidden",
            );
            return;
        }
        let mut values = self.summary_points(series);
        let has_data = !values.is_empty();
        if !style.circular() && !filter.hidden_categories.is_empty() {
            values.retain(|(_, _, key)| {
                !filter
                    .hidden_categories
                    .contains(&ReportChartCategoryKey::preset(series, key.clone()))
            });
        }
        if values.is_empty() {
            let message = if has_data {
                "All chart categories are hidden"
            } else {
                "No data to chart"
            };
            out.text(body.x, body.y, body.width, 11.0, MUTED, message);
            return;
        }
        if body.height < 50.0 {
            out.text(
                body.x,
                body.y,
                body.width,
                11.0,
                MUTED,
                "Chart needs more height",
            );
            return;
        }
        let (divisor, unit) = match series {
            ReportSeries::ProjectCost | ReportSeries::ResourceCost | ReportSeries::TaskCost => {
                (100.0, self.plan.resources.currency.as_str())
            }
            ReportSeries::ProjectWork | ReportSeries::ResourceWork => (60.0, "hours"),
            ReportSeries::PhaseProgress => (1.0, "%"),
            _ => (1.0, ""),
        };
        if style.circular() {
            let points: Vec<_> = values
                .into_iter()
                .map(|(label, amount, key)| {
                    charts::Point::named(label, vec![Some(amount as f64 / divisor)]).with_key(key)
                })
                .collect();
            charts::slices::draw(
                out,
                body,
                &points,
                &[(series_key, series.label(), 0)],
                color,
                style,
                appearance,
            );
            return;
        }
        let format = appearance.series_format(series_key);
        let color = format
            .color
            .unwrap_or_else(|| charts::style::series_color(color, elements.palette, 0));
        let body = if elements.legend && body.height >= 65.0 {
            charts::style::legend_key(
                out,
                [body.x, body.y + 3.0],
                8.0,
                style,
                format,
                color,
                series_key,
            );
            let measure = match series {
                ReportSeries::TaskStatus => "Tasks",
                ReportSeries::MilestoneStatus => "Milestones",
                ReportSeries::ProjectWork | ReportSeries::ResourceWork => "Work",
                ReportSeries::ProjectCost | ReportSeries::ResourceCost | ReportSeries::TaskCost => {
                    "Cost"
                }
                ReportSeries::PhaseProgress => "% complete",
            };
            out.text(body.x + 12.0, body.y, body.width - 12.0, 9.0, INK, measure);
            BoxRect {
                y: body.y + 15.0,
                height: body.height - 15.0,
                ..body
            }
        } else {
            body
        };
        if style.trend()
            || style.three_dimensional()
            || style == ReportChart::Combination
            || style.normalized()
            || elements.data_table
            || !appearance.chart_fills.plot.is_inherited()
            || format.data_labels.is_some()
            || elements.data_labels
            || elements.gridlines
            || !elements.category_axis.is_default()
            || !appearance.axis_titles.category.text.trim().is_empty()
            || !appearance.axis_titles.value.text.trim().is_empty()
            || !elements.value_axis.is_default()
        {
            let size = if style.horizontal() {
                (body.height / 20.0).floor().max(1.0) as usize
            } else {
                (body.width / 46.0).floor().max(1.0) as usize
            };
            let points: Vec<_> = values
                .iter()
                .take(size)
                .map(|(name, value, key)| {
                    charts::Point::named(*name, vec![Some(*value as f64 / divisor)])
                        .with_key(key.clone())
                })
                .collect();
            let unit = charts::unit_caption(unit, style, elements.data_table);
            let heading = if elements.axes && !unit.is_empty() {
                out.text(body.x, body.y, body.width, 9.0, MUTED, unit);
                14.0
            } else {
                0.0
            };
            let footer = if points.len() < values.len() {
                out.text(
                    body.x,
                    body.y + body.height - 11.0,
                    body.width,
                    9.0,
                    MUTED,
                    format!("Showing {} of {}", points.len(), values.len()),
                );
                13.0
            } else {
                0.0
            };
            charts::cartesian_chart(
                out,
                BoxRect {
                    y: body.y + heading,
                    height: body.height - heading - footer,
                    ..body
                },
                charts::CartesianChart {
                    points: &points,
                    colors: &[color],
                    formats: &[format],
                    names: &[series.label()],
                    keys: &[series_key],
                    percentage_source: series == ReportSeries::PhaseProgress,
                    style,
                    elements,
                    axis_titles: &appearance.axis_titles,
                    combo: None,
                },
            );
            return;
        }
        let slots = match style {
            ReportChart::Bar | ReportChart::StackedBar => {
                ((body.height - 15.0) / 34.0).floor().max(1.0) as usize
            }
            _ => (body.width / 46.0).floor().max(1.0) as usize,
        };
        let count = values.len().min(slots).min(8);
        let more = values.len() - count;
        let height = body.height - if more > 0 { 15.0 } else { 0.0 };
        let maximum = if series == ReportSeries::PhaseProgress {
            100.0
        } else {
            values
                .iter()
                .map(|(_, value, _)| *value)
                .max()
                .unwrap_or(0)
                .max(1) as f64
        };
        for (index, (name, value, key)) in values.iter().take(count).enumerate() {
            let (name, value) = (*name, *value);
            let point = charts::labels::PointLabel {
                key: Some(key),
                series: series_key,
                category: name,
                name: series.label(),
            };
            let ratio = (value as f64 / maximum) as f32;
            let label = match series {
                ReportSeries::ProjectCost | ReportSeries::ResourceCost | ReportSeries::TaskCost => {
                    self.money(value)
                }
                ReportSeries::ProjectWork | ReportSeries::ResourceWork => hours(value),
                ReportSeries::PhaseProgress => format!("{value}%"),
                _ => value.to_string(),
            };
            match style {
                ReportChart::Bar | ReportChart::StackedBar => {
                    let y = body.y + index as f32 * 34.0;
                    let label_width = body.width * 0.50;
                    let value_x = body.x + label_width + 4.0;
                    if elements.axes {
                        out.text(body.x, y, label_width, 10.0, INK, name);
                    }
                    if elements.axes || elements.data_labels {
                        out.text(
                            value_x,
                            y,
                            body.width - label_width - 4.0,
                            10.0,
                            MUTED,
                            label,
                        );
                    }
                    out.fill(body.x, y + 15.0, body.width, 7.0, SHADE);
                    if value > 0 {
                        charts::points::bar(
                            out,
                            point,
                            BoxRect {
                                x: body.x,
                                y: y + 15.0,
                                width: body.width * ratio,
                                height: 7.0,
                            },
                            color,
                        );
                    }
                }
                ReportChart::Column | ReportChart::StackedColumn => {
                    let slot = body.width / count as f32;
                    let x = body.x + index as f32 * slot;
                    let baseline = body.y + height - 16.0;
                    let bar = (height - 36.0).max(0.0) * ratio;
                    out.fill(x, baseline, slot, 1.0, LINE);
                    if value > 0 {
                        charts::points::bar(
                            out,
                            point,
                            BoxRect {
                                x: x + 4.0,
                                y: baseline - bar,
                                width: slot - 8.0,
                                height: bar,
                            },
                            color,
                        );
                    }
                    if elements.axes || elements.data_labels {
                        out.text(x + 3.0, baseline - bar - 14.0, slot - 6.0, 10.0, INK, label);
                    }
                    if elements.axes {
                        out.text(x + 3.0, baseline + 4.0, slot - 6.0, 9.0, MUTED, name);
                    }
                }
                _ => unreachable!("Line, area, and proportional charts are drawn above"),
            }
        }
        if more > 0 {
            out.text(
                body.x,
                body.y + height + 3.0,
                body.width,
                9.0,
                MUTED,
                format!("Showing {count} of {}", values.len()),
            );
        }
    }

    fn money(&self, cents: u128) -> String {
        format!(
            "{} {}",
            self.plan.resources.currency,
            jacaplan_core::display_minor_units(cents)
        )
    }
}

fn place_picture(body: BoxRect, picture: &ReportPicture, format: ReportPictureFormat) -> Mark {
    let (rect, source) = picture_rects(body, picture, format);
    Mark::Picture {
        rect,
        source,
        picture: picture.clone(),
    }
}

fn picture_rects(
    body: BoxRect,
    picture: &ReportPicture,
    format: ReportPictureFormat,
) -> (BoxRect, BoxRect) {
    let percent = |value| f32::from(value) / 100.0;
    let mut source = BoxRect {
        x: percent(format.left),
        y: percent(format.top),
        width: 1.0 - percent(format.left) - percent(format.right),
        height: 1.0 - percent(format.top) - percent(format.bottom),
    };
    let pixels_width = f32::from(picture.width);
    let pixels_height = f32::from(picture.height);
    let horizontal = body.width / (source.width * pixels_width);
    let vertical = body.height / (source.height * pixels_height);
    let mut rect = body;
    match format.fit {
        ReportPictureFit::Fit => {
            let factor = horizontal.min(vertical);
            rect.width = factor * source.width * pixels_width;
            rect.height = factor * source.height * pixels_height;
            rect.x += (body.width - rect.width) * 0.5;
            rect.y += (body.height - rect.height) * 0.5;
        }
        ReportPictureFit::Fill => {
            let factor = horizontal.max(vertical);
            let width = (body.width / (factor * pixels_width)).min(source.width);
            let height = (body.height / (factor * pixels_height)).min(source.height);
            source.x += (source.width - width) * 0.5;
            source.y += (source.height - height) * 0.5;
            source.width = width;
            source.height = height;
        }
        ReportPictureFit::Stretch => {}
    }
    (rect, source)
}

fn hours(minutes: u128) -> String {
    format!("{:.1} h", minutes as f64 / 60.0)
}

fn accent(color: ReportAccent) -> Rgb {
    match color {
        ReportAccent::Blue => [46, 85, 198],
        ReportAccent::Teal => [8, 119, 122],
        ReportAccent::Violet => [103, 70, 164],
        ReportAccent::Amber => [156, 92, 28],
    }
}

#[test]
fn risk_blocks_share_one_freshness_result_only_within_a_report() {
    use jacaplan_core::{Command, Session, report::ScheduleRiskSection};

    fn check(session: &Session, expected: bool) {
        let plan = session.plan();
        let data = ReportData::at(plan, session.schedule(), plan.start);
        assert!(data.current_risk.get().is_none());
        assert_eq!(plan.schedule_risk.current(plan).is_some(), expected);
        for section in [
            ScheduleRiskSection::FinishCurve,
            ScheduleRiskSection::Milestones,
        ] {
            let drawing = data.block(&ReportBlock {
                title: "Risk".into(),
                bounds: ReportBounds::new(0, 0, 12, 8),
                accent: ReportAccent::Blue,
                content: ReportContent::ScheduleRisk { section },
                appearance: Default::default(),
            });
            assert_eq!(data.current_risk.get().unwrap().is_some(), expected);
            let stale = drawing
                .0
                .iter()
                .any(|mark| matches!(mark, Mark::Text {text, ..} if text.contains("stale")));
            assert_eq!(stale, !expected);
        }
    }

    let mut session =
        crate::parse_native_session(include_bytes!("../../../../examples/orchard-pilot.jplan"))
            .unwrap();
    check(&session, true);
    let mut draft = session.draft();
    let plan = session.plan();
    let task = plan
        .tasks
        .iter()
        .enumerate()
        .find(|(i, t)| !plan.is_summary(*i) && !t.duration.is_zero())
        .unwrap()
        .1;
    draft
        .execute(Command::EditLinked {
            id: task.id,
            name: "Changed risk input".into(),
            duration: None,
            predecessors: plan.dependencies(task).collect(),
            dates: None,
        })
        .unwrap();
    check(draft.session(), false);
    check(&session, true);
    assert_eq!(session.commit_draft(draft), Some(true));
    check(&session, false);
    session.execute(Command::Undo).unwrap();
    check(&session, true);
}
