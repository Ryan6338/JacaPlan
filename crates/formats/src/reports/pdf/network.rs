use super::{
    COMPLETE, CRITICAL, Canvas, Color, INK, LEFT, LINE, MUTED, STATUS, report_pdf_with_size,
};
use anyhow::Result;
use jacaplan_core::{
    NetworkAppearance, NetworkBackgroundPattern, NetworkCardField, NetworkCardPattern,
    NetworkCardTemplate, NetworkDiagram, NetworkLayout, NetworkLegendLabels, NetworkPathRole,
    NetworkProjectSummary, NetworkRect, Plan, Rgb, Schedule, TaskId, TaskPathOptions,
    attach_network_route, network_card_marks, network_link_route, network_manual_route,
    network_progress_segments, network_rounded_route,
};
use pdf_writer::Content;
use std::collections::BTreeMap;

const BOTTOM: f32 = 100.0;
const REFERENCES_PER_SHEET: usize = 9;
const PAGE_MARGIN: f32 = 8.0;
const PAGE_HEADER: f32 = 87.0;
const MAX_PDF_PAGE: f32 = 14_400.0;
const WHITE: Color = (1.0, 1.0, 1.0);
const SUMMARY_FILL: Rgb = Rgb([240, 235, 247]);
const HIGHLIGHT: Color = (0.56, 0.35, 0.06);

pub use jacaplan_core::{NetworkLegend, NetworkPaper};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NetworkPdf {
    pub legend: NetworkLegend,
    pub paper: NetworkPaper,
    pub keep_cards_together: bool,
    pub single_sheet: bool,
    pub path_task: Option<TaskId>,
}

impl Default for NetworkPdf {
    fn default() -> Self {
        Self {
            legend: Default::default(),
            paper: Default::default(),
            keep_cards_together: true,
            single_sheet: false,
            path_task: None,
        }
    }
}

pub struct NetworkPdfPreview {
    /// Diagram coordinates, in page-number order. Reference-only pages have no diagram bounds.
    pub pages: Vec<NetworkRect>,
    pub scale: f32,
}

pub fn network_pdf_preview(
    cards: &[Option<NetworkRect>],
    options: NetworkPdf,
) -> NetworkPdfPreview {
    let pages = if options.single_sheet {
        single_sheet(cards, std::iter::empty()).1
    } else {
        paginate(
            cards,
            PrintArea::new(options.paper),
            options.keep_cards_together,
        )
    };
    NetworkPdfPreview {
        pages: pages
            .sheets
            .iter()
            .filter(|sheet| !sheet.cards.is_empty())
            .map(Sheet::bounds)
            .collect(),
        scale: pages.scale,
    }
}

#[derive(Clone, Copy)]
struct PrintArea {
    size: [f32; 2],
    right: f32,
    top: f32,
}

impl PrintArea {
    fn new(paper: NetworkPaper) -> Self {
        Self::with_size(paper.size())
    }

    fn with_size(size: [f32; 2]) -> Self {
        Self {
            size,
            right: size[0] - LEFT,
            top: size[1] - PAGE_HEADER,
        }
    }
}

#[derive(Clone, Copy)]
struct Band {
    start: f32,
    end: f32,
}

impl Band {
    fn length(self) -> f32 {
        self.end - self.start
    }
}

struct Sheet {
    cards: Vec<usize>,
    horizontal: Band,
    vertical: Band,
}

impl Sheet {
    fn bounds(&self) -> NetworkRect {
        NetworkRect {
            x: self.horizontal.start,
            y: self.vertical.start,
            width: self.horizontal.length(),
            height: self.vertical.length(),
        }
    }
}

struct Pagination {
    sheets: Vec<Sheet>,
    primary_sheet: Vec<Option<usize>>,
    card_sheets: Vec<Vec<usize>>,
    scale: f32,
}

struct PrintedLink {
    path: Vec<[f32; 2]>,
    source_page: Option<usize>,
    target_page: Option<usize>,
}

impl Pagination {
    fn endpoint_sheet(&self, card: usize, point: Option<[f32; 2]>) -> Option<usize> {
        point
            .and_then(|point| {
                self.card_sheets[card]
                    .iter()
                    .copied()
                    .find(|&page| contains_point(self.sheets[page].bounds(), point))
            })
            .or(self.primary_sheet[card])
    }
}

pub struct NetworkPrintDocument {
    pub bytes: Vec<u8>,
    pub pages: usize,
}

pub fn network_pdf(
    plan: &Plan,
    schedule: &Schedule,
    layout: &NetworkLayout,
    options: NetworkPdf,
) -> Result<Vec<u8>> {
    Ok(network_print_document(plan, schedule, layout, options)?.bytes)
}

pub fn network_print_document(
    plan: &Plan,
    schedule: &Schedule,
    layout: &NetworkLayout,
    options: NetworkPdf,
) -> Result<NetworkPrintDocument> {
    let diagram = NetworkDiagram::new(plan, schedule, layout);
    let paths = if let Some(task) = options.path_task {
        anyhow::ensure!(
            plan.index(task).is_some(),
            "Task #{task} was not found for Network path export."
        );
        let options = if layout.task_path.is_empty() {
            TaskPathOptions::ALL
        } else {
            layout.task_path
        };
        diagram.task_path(plan, schedule, task, options)
    } else {
        Default::default()
    };
    let cards: Vec<_> = plan
        .tasks
        .iter()
        .enumerate()
        .map(|(index, task)| diagram.positioned_card(index, task.id, layout))
        .chain(
            diagram
                .project_summary
                .as_ref()
                .map(|summary| Some(summary.card)),
        )
        .chain(diagram.bands.iter().map(|band| Some(band.header)))
        .collect();
    let first_band = plan.tasks.len() + usize::from(diagram.project_summary.is_some());
    let manual_routes: BTreeMap<_, Vec<_>> = layout
        .routes
        .iter()
        .map(|route| {
            (
                (route.source, route.target),
                route
                    .corners
                    .iter()
                    .map(|point| [point.x as f32, point.y as f32])
                    .collect(),
            )
        })
        .collect();
    let mut routes: Vec<Vec<PrintedLink>> = diagram
        .incoming
        .iter()
        .enumerate()
        .map(|(target, links)| {
            links
                .iter()
                .map(|link| {
                    let path = {
                        if let (Some(from), Some(to)) = (cards[link.source], cards[target]) {
                            let moved = layout.manual
                                && (layout.positions.contains_key(&plan.tasks[link.source].id)
                                    || layout.positions.contains_key(&plan.tasks[target].id));
                            let key = (plan.tasks[link.source].id, plan.tasks[target].id);
                            let mut points = if let Some(corners) = manual_routes.get(&key) {
                                network_manual_route(from, to, corners)
                            } else if moved {
                                network_link_route(from, to, layout.straight_links, None)
                            } else {
                                diagram.automatic_link_route(
                                    link.source,
                                    target,
                                    layout.straight_links,
                                )
                            };
                            attach_network_route(
                                &mut points,
                                (from, diagram.card_shape(link.source)),
                                (to, diagram.card_shape(target)),
                            );
                            network_rounded_route(&points, 11.0)
                        } else {
                            Vec::new()
                        }
                    };
                    PrintedLink {
                        path,
                        source_page: None,
                        target_page: None,
                    }
                })
                .collect()
        })
        .collect();
    let (area, pages) = if options.single_sheet {
        let points = routes
            .iter()
            .flatten()
            .flat_map(|route| route.path.iter().copied());
        single_sheet(&cards, points)
    } else {
        let area = PrintArea::new(options.paper);
        let mut footprints = cards.clone();
        if options.keep_cards_together && !layout.manual && !layout.straight_links {
            diagram.include_link_space(&mut footprints);
        }
        (
            area,
            paginate(&footprints, area, options.keep_cards_together),
        )
    };
    let title = format!("{} · Network diagram", plan.name);
    let mut page_links = vec![Vec::new(); pages.sheets.len()];
    for (target, (links, incoming)) in diagram.incoming.iter().zip(&mut routes).enumerate() {
        for (index, (link, printed)) in links.iter().zip(incoming).enumerate() {
            printed.source_page = pages.endpoint_sheet(link.source, printed.path.first().copied());
            printed.target_page = pages.endpoint_sheet(target, printed.path.last().copied());
            for &source_page in &pages.card_sheets[link.source] {
                page_links[source_page].push((target, index));
            }
            for &target_page in &pages.card_sheets[target] {
                if !pages.card_sheets[link.source].contains(&target_page) {
                    page_links[target_page].push((target, index));
                }
            }
        }
    }

    let mut references = vec![Vec::new(); pages.sheets.len()];
    for (page, links) in page_links.iter().enumerate() {
        for &(target, index) in links {
            let link = &diagram.incoming[target][index];
            let route = &routes[target][index];
            let (Some(source_page), Some(target_page)) = (route.source_page, route.target_page)
            else {
                continue;
            };
            if source_page == target_page || page != source_page && page != target_page {
                continue;
            }
            let source_id = plan.tasks[link.source].id;
            let target_id = plan.tasks[target].id;
            let description = if source_page == page {
                format!("#{source_id} to #{target_id} on page {}", target_page + 1)
            } else {
                format!("#{target_id} from #{source_id} on page {}", source_page + 1)
            };
            references[page].push((description, if link.critical { CRITICAL } else { INK }));
        }
    }
    let references_per_appendix = ((area.top - 70.0) / 12.0).floor() as usize * 3;
    let mut appendix = Vec::new();
    let mut appendix_start = vec![None; pages.sheets.len()];
    for (sheet, items) in references.iter().enumerate() {
        if let Some(overflow) = items.get(REFERENCES_PER_SHEET..)
            && !overflow.is_empty()
        {
            appendix_start[sheet] = Some(pages.sheets.len() + appendix.len() + 1);
            appendix.extend(
                overflow
                    .chunks(references_per_appendix)
                    .map(|chunk| (sheet, chunk)),
            );
        }
    }
    let separate_legend = options.legend == NetworkLegend::SeparatePage && !options.single_sheet;
    let page_count = pages.sheets.len() + appendix.len() + usize::from(separate_legend);

    let bytes = report_pdf_with_size(&title, page_count, area.size, &[], |page, fonts, _| {
        let mut canvas = Canvas {
            content: Content::new(),
            font: &mut fonts.regular,
        };
        let scale = pages.scale;
        let legend_page = separate_legend && page + 1 == page_count;
        canvas.text(
            LEFT,
            area.size[1] - 41.0,
            18.0,
            area.right - LEFT,
            &plan.name,
            INK,
        );
        canvas.text(
            LEFT,
            area.size[1] - 66.0,
            12.0,
            area.right - LEFT,
            if legend_page {
                "Network legend"
            } else {
                "Network diagram"
            },
            MUTED,
        );
        canvas.text(
            area.right - 100.0,
            29.0,
            10.0,
            100.0,
            &format!("Page {} of {page_count}", page + 1),
            MUTED,
        );
        if legend_page {
            legend(
                &mut canvas,
                area.right,
                layout.appearance,
                &layout.print_legend_labels,
                true,
                Some(area.top),
            );
            return canvas.content;
        }
        if options.legend == NetworkLegend::EveryPage
            || (options.legend == NetworkLegend::FirstPage
                || options.legend == NetworkLegend::SeparatePage && options.single_sheet)
                && page == 0
        {
            legend(
                &mut canvas,
                area.right,
                layout.appearance,
                &layout.print_legend_labels,
                !options.single_sheet,
                None,
            );
        }
        let Some(sheet) = pages.sheets.get(page) else {
            let (sheet, items) = appendix[page - pages.sheets.len()];
            canvas.text(
                LEFT,
                area.top,
                11.0,
                area.right - LEFT,
                &format!("Dependency continuations for page {}", sheet + 1),
                INK,
            );
            draw_references(&mut canvas, items, area.top - 20.0, area.right);
            return canvas.content;
        };
        let items = &references[page];
        if !items.is_empty() {
            canvas.text(
                LEFT,
                93.0,
                9.0,
                area.right - LEFT,
                "Dependency continuations",
                MUTED,
            );
            draw_references(
                &mut canvas,
                &items[..items.len().min(REFERENCES_PER_SHEET)],
                82.0,
                area.right,
            );
            if let Some(extra) = appendix_start[page] {
                canvas.text(
                    area.right - 140.0,
                    93.0,
                    8.0,
                    140.0,
                    &format!("More references on page {extra}"),
                    MUTED,
                );
            }
        }
        if sheet.cards.is_empty() {
            canvas.text(
                LEFT,
                area.top - 20.0,
                12.0,
                area.right - LEFT,
                if layout.highlight.filters_cards() {
                    "No tasks match the Network filter."
                } else {
                    "No scheduled tasks to show."
                },
                MUTED,
            );
            return canvas.content;
        }

        let transform = |[x, y]: [f32; 2]| {
            (
                LEFT + (x - sheet.horizontal.start) * scale,
                area.top - (y - sheet.vertical.start) * scale,
            )
        };
        let page_rect = sheet.bounds();
        if !options.keep_cards_together && !options.single_sheet {
            canvas
                .content
                .save_state()
                .rect(LEFT, BOTTOM, area.right - LEFT, area.top - BOTTOM)
                .clip_nonzero()
                .end_path();
        }
        draw_background(&mut canvas, page_rect, area.top, scale, layout.appearance);
        for (column, &date) in diagram.dates.iter().enumerate() {
            let x = diagram.column_left(column);
            if x >= sheet.horizontal.start && x < sheet.horizontal.end {
                let (left, _) = transform([x, sheet.vertical.start]);
                canvas.text(
                    left,
                    area.top + 5.0,
                    9.0,
                    (area.right - left).min(100.0),
                    &diagram.date_label(date, &plan.localisation),
                    MUTED,
                );
            }
        }
        let mut labels = Vec::new();
        for &(target, link_index) in &page_links[page] {
            let link = &diagram.incoming[target][link_index];
            let route = &routes[target][link_index];
            let role = paths.links.get(&(link.source, target)).copied();
            let color = if let Some(role) = role {
                path_color(role)
            } else if layout.appearance.match_predecessor_border {
                card_border(
                    card_template(
                        plan,
                        schedule,
                        layout,
                        link.source,
                        diagram.is_highlighted(link.source),
                    ),
                    schedule.rows[link.source].critical(),
                )
            } else {
                dependency_color(layout.appearance, link.critical)
            };
            let weight = if role.is_some() {
                if link.critical { 3.0 } else { 2.5 }
            } else if link.critical {
                1.5
            } else {
                0.9
            };
            let mut segments = route
                .path
                .windows(2)
                .filter_map(|s| clip_segment(s[0], s[1], page_rect));
            if !layout.straight_links {
                let paper = layout.appearance.background.map_or(WHITE, rgb_color);
                for (a, b) in segments.clone() {
                    canvas.line(transform(a), transform(b), weight + 4.0 * scale, paper);
                }
            }
            let Some(first) = segments.next() else {
                continue;
            };
            canvas.line(transform(first.0), transform(first.1), weight, color);
            let mut last = first;
            let mut longest = first;
            let length = |(a, b): ([f32; 2], [f32; 2])| (a[0] - b[0]).hypot(a[1] - b[1]);
            for segment in segments {
                last = segment;
                if length(segment) > length(longest) {
                    longest = segment;
                }
                canvas.line(transform(segment.0), transform(segment.1), weight, color);
            }
            if route.source_page == route.target_page && layout.link_labels {
                let midpoint = [
                    (longest.0[0] + longest.1[0]) * 0.5,
                    (longest.0[1] + longest.1[1]) * 0.5,
                ];
                labels.push((midpoint, link.label_with_units(plan.work_time_units)));
            }
            if layout.arrowheads && route.target_page == Some(page) {
                arrow(&mut canvas, transform(last.0), transform(last.1), color);
            }
        }

        for &index in &sheet.cards {
            let Some(card) = cards[index] else { continue };
            if let Some(band) = index
                .checked_sub(first_band)
                .and_then(|index| diagram.bands.get(index))
            {
                let (x, y) = transform([card.x, card.y]);
                let width = card.width * scale;
                canvas.rect(
                    x,
                    y - card.height * scale,
                    width,
                    card.height * scale,
                    rgb_color(SUMMARY_FILL),
                );
                canvas.text(
                    x + 6.0 * scale,
                    y - 14.0 * scale,
                    11.0 * scale,
                    width - 12.0 * scale,
                    &band.label,
                    INK,
                );
                continue;
            }
            if index == plan.tasks.len() {
                if let Some(summary) = &diagram.project_summary {
                    draw_project_summary(
                        &mut canvas,
                        &plan.name,
                        layout,
                        summary,
                        transform([card.x, card.y]),
                        scale,
                    );
                }
                continue;
            }
            draw_card(
                &mut canvas,
                plan,
                schedule,
                layout,
                TaskCard {
                    index,
                    rect: card,
                    highlighted: diagram.is_highlighted(index),
                    role: paths.cards.get(&index).copied(),
                },
                transform([card.x, card.y]),
                scale,
            );
        }
        for (point, label) in labels {
            let (x, y) = transform(point);
            let width = (label.chars().count() as f32 * 4.0 + 4.0).min(82.0);
            let x = (x - width * 0.5).clamp(LEFT, area.right - width);
            let y = (y + 3.0).clamp(BOTTOM, area.top - 9.0);
            canvas.rect(x, y - 1.0, width, 8.0, WHITE);
            canvas.text(x + 2.0, y, 8.0, width - 2.0, &label, INK);
        }
        if !options.keep_cards_together && !options.single_sheet {
            canvas.content.restore_state();
        }
        canvas.content
    });
    Ok(NetworkPrintDocument {
        bytes,
        pages: page_count,
    })
}

struct CardStyle {
    pattern: NetworkCardPattern,
    fill: Rgb,
    contrast_ink: Option<Color>,
    border: Color,
    stroke: f32,
}

impl CardStyle {
    fn new(
        layout: &NetworkLayout,
        template: Option<&NetworkCardTemplate>,
        default_fill: Rgb,
        border: Color,
    ) -> Self {
        let pattern = template.map_or(NetworkCardPattern::Solid, |item| item.fill_pattern);
        let custom_fill = template.and_then(|item| item.fill);
        let fill = pattern.background(
            custom_fill.unwrap_or(default_fill),
            layout.appearance.background.unwrap_or(Rgb([255; 3])),
        );
        let contrast_ink = (custom_fill.is_some() || pattern != NetworkCardPattern::Solid)
            .then(|| rgb_color(fill.contrast_ink()));
        let stroke = f32::from(template.map_or(1, NetworkCardTemplate::border_width)) * 0.8;
        Self {
            pattern,
            fill,
            contrast_ink,
            border,
            stroke,
        }
    }

    fn progress_color(&self, complete: bool) -> Color {
        if self.contrast_ink.is_some() {
            rgb_color(self.fill.blend(self.fill.contrast_ink(), 0.65))
        } else if complete {
            COMPLETE
        } else {
            STATUS
        }
    }
}

fn draw_project_summary(
    canvas: &mut Canvas<'_>,
    name: &str,
    layout: &NetworkLayout,
    summary: &NetworkProjectSummary,
    (x, y): (f32, f32),
    scale: f32,
) {
    let card = summary.card;
    let shape = summary.shape();
    let template = summary.template.as_ref();
    let border = template
        .and_then(|item| item.border)
        .map_or(STATUS, rgb_color);
    let style = CardStyle::new(layout, template, SUMMARY_FILL, border);
    let ink = style.contrast_ink.unwrap_or(INK);
    draw_card_frame(canvas, card, (x, y), scale, shape, &style);
    if layout.progress_marks {
        let color = style.progress_color(summary.percent_complete >= 100);
        let transform =
            |[left, top]: [f32; 2]| (x + (left - card.x) * scale, y - (top - card.y) * scale);
        for [from, to] in network_progress_segments(card, shape, summary.percent_complete) {
            canvas.line(transform(from), transform(to), 1.2 * scale, color);
        }
    }
    let inset = shape.content_inset(card.height);
    let x = x + inset * scale;
    let width = (card.width - 2.0 * inset) * scale;
    if layout.ids_only {
        canvas.text(
            x + 10.0 * scale,
            y - 26.0 * scale,
            14.0 * scale,
            width - 20.0 * scale,
            "#0",
            ink,
        );
    } else if let Some(template) = template {
        canvas.text(
            x + 9.0 * scale,
            y - 21.0 * scale,
            14.0 * scale,
            width - 18.0 * scale,
            name,
            ink,
        );
        draw_card_fields(canvas, (x, y), width, scale, template, &style, |slot, _| {
            summary.fields[slot].clone()
        });
    } else {
        for (top, text, size) in [
            (17.0, "Project summary", 11.0),
            (34.0, name, 14.0),
            (54.0, summary.dates.as_str(), 11.0),
            (71.0, summary.detail.as_str(), 11.0),
        ] {
            canvas.text(
                x + 10.0 * scale,
                y - top * scale,
                size * scale,
                width - 20.0 * scale,
                text,
                ink,
            );
        }
    }
}

struct TaskCard {
    index: usize,
    rect: NetworkRect,
    highlighted: bool,
    role: Option<NetworkPathRole>,
}

fn draw_card(
    canvas: &mut Canvas<'_>,
    plan: &Plan,
    schedule: &Schedule,
    layout: &NetworkLayout,
    task_card: TaskCard,
    (x, y): (f32, f32),
    scale: f32,
) {
    let TaskCard {
        index,
        rect: card,
        highlighted,
        role,
    } = task_card;
    let task = &plan.tasks[index];
    let timing = &schedule.rows[index];
    let height = card.height * scale;
    let template = card_template(plan, schedule, layout, index, highlighted);
    let border = card_border(template, timing.critical());
    let summary = plan.is_summary(index);
    let shape = template.map_or_else(Default::default, NetworkCardTemplate::shape);
    let default_fill = if summary { SUMMARY_FILL } else { Rgb([255; 3]) };
    let style = CardStyle::new(layout, template, default_fill, border);
    let ink = style.contrast_ink.unwrap_or(INK);
    draw_card_frame(canvas, card, (x, y), scale, shape, &style);
    if highlighted {
        let center = x + card.width * scale * 0.5;
        let marker = y - 4.0 * scale;
        canvas.line(
            (center - 13.0 * scale, marker),
            (center + 13.0 * scale, marker),
            3.0 * scale,
            HIGHLIGHT,
        );
    }
    if let Some(role) = role {
        let center = x + card.width * scale * 0.5;
        let marker = y - (card.height - 3.0) * scale;
        canvas.line(
            (center - 18.0 * scale, marker),
            (center + 18.0 * scale, marker),
            2.5 * scale,
            path_color(role),
        );
    }
    let transform =
        |[left, top]: [f32; 2]| (x + (left - card.x) * scale, y - (top - card.y) * scale);

    if layout.progress_marks && timing.percent_complete > 0 {
        let color = style.progress_color(timing.percent_complete >= 100);
        for [from, to] in network_progress_segments(card, shape, timing.percent_complete) {
            canvas.line(transform(from), transform(to), 1.2 * scale, color);
        }
    }
    let inset = shape.content_inset(card.height);
    let x = x + inset * scale;
    let width = (card.width - 2.0 * inset) * scale;
    let card = NetworkRect {
        width: card.width - 2.0 * inset,
        ..card
    };
    if summary {
        let rail = style.contrast_ink.unwrap_or(STATUS);
        canvas.rect(
            x + 3.0 * scale,
            y - height + 6.0 * scale,
            3.0 * scale,
            height - 12.0 * scale,
            rail,
        );
    }
    let text =
        |canvas: &mut Canvas<'_>, left: f32, top: f32, size: f32, available: f32, value: &str| {
            canvas.text(
                x + left * scale,
                y - top * scale,
                size * scale,
                available * scale,
                value,
                ink,
            );
        };
    if layout.ids_only {
        text(
            canvas,
            10.0,
            26.0,
            14.0,
            card.width - 20.0,
            &format!("#{}", task.id),
        );
    } else {
        text(canvas, 9.0, 21.0, 14.0, card.width - 18.0, &task.name);
        if let Some(template) = template {
            draw_card_fields(
                canvas,
                (x, y),
                width,
                scale,
                template,
                &style,
                |_, field| template.field_text(field, plan, schedule, index),
            );
        } else {
            let kind = if summary {
                " · Summary"
            } else if timing.milestone {
                " · Milestone"
            } else {
                ""
            };
            text(
                canvas,
                9.0,
                38.0,
                11.0,
                card.width - 18.0,
                &format!("#{}{}", task.id, kind),
            );
            let dates = format!(
                "{} – {}",
                plan.localisation.short_date(timing.start.date),
                plan.localisation.short_date(timing.finish.date)
            );
            text(canvas, 9.0, 56.0, 10.0, card.width - 18.0, &dates);
            let detail = format!(
                "{} · {}",
                timing
                    .duration_input()
                    .display_with_units(plan.work_time_units),
                NetworkCardField::Status.value_with_units(
                    task,
                    timing,
                    plan.localisation,
                    plan.work_time_units
                )
            );
            text(canvas, 9.0, 72.0, 10.0, card.width - 18.0, &detail);
        }
    }
}

fn draw_card_frame(
    canvas: &mut Canvas<'_>,
    card: NetworkRect,
    (x, y): (f32, f32),
    scale: f32,
    shape: jacaplan_core::NetworkCardShape,
    style: &CardStyle,
) {
    let CardStyle {
        pattern,
        fill,
        border,
        stroke,
        ..
    } = *style;
    let width = card.width * scale;
    let height = card.height * scale;
    let radius = shape.corner_radius(card).map(|radius| radius * scale);
    let paint_fill = rgb_color(fill);
    let transform =
        |[left, top]: [f32; 2]| (x + (left - card.x) * scale, y - (top - card.y) * scale);
    let outline = |pen: &mut Content| {
        if radius == Some(0.0) {
            pen.rect(x, y - height, width, height);
        } else if let Some(radius) = radius {
            let right = x + width;
            let bottom = y - height;
            let control = radius * 0.552_284_8;
            pen.move_to(x + radius, y)
                .line_to(right - radius, y)
                .cubic_to(
                    right - radius + control,
                    y,
                    right,
                    y - radius + control,
                    right,
                    y - radius,
                )
                .line_to(right, bottom + radius)
                .cubic_to(
                    right,
                    bottom + radius - control,
                    right - radius + control,
                    bottom,
                    right - radius,
                    bottom,
                )
                .line_to(x + radius, bottom)
                .cubic_to(
                    x + radius - control,
                    bottom,
                    x,
                    bottom + radius - control,
                    x,
                    bottom + radius,
                )
                .line_to(x, y - radius)
                .cubic_to(
                    x,
                    y - radius + control,
                    x + radius - control,
                    y,
                    x + radius,
                    y,
                );
        } else {
            let outline = shape.outline(card);
            if let Some((&first, rest)) = outline.split_first() {
                let (left, top) = transform(first);
                pen.move_to(left, top);
                for &point in rest {
                    let (left, top) = transform(point);
                    pen.line_to(left, top);
                }
            }
        }
        pen.close_path();
    };
    if pattern != NetworkCardPattern::Hollow {
        let pen = canvas
            .content
            .set_fill_rgb(paint_fill.0, paint_fill.1, paint_fill.2);
        outline(pen);
        pen.fill_nonzero();
    }
    let mark = rgb_color(fill.blend(fill.contrast_ink(), 0.16));
    network_card_marks(pattern, card, shape, |a, b, width| {
        canvas.line(transform(a), transform(b), width * scale, mark);
    });
    let pen = canvas
        .content
        .set_line_width(stroke)
        .set_stroke_rgb(border.0, border.1, border.2);
    outline(pen);
    pen.stroke();
}

fn draw_card_fields(
    canvas: &mut Canvas<'_>,
    (x, y): (f32, f32),
    width: f32,
    scale: f32,
    template: &NetworkCardTemplate,
    style: &CardStyle,
    field_text: impl Fn(usize, NetworkCardField) -> String,
) {
    let fill = style.fill;
    let ink = style.contrast_ink.unwrap_or(INK);
    let columns = template.column_count();
    let field_width = (width / scale - 16.0) / columns as f32;
    if (template.row_gridlines() || template.column_gridlines()) && !template.fields.is_empty() {
        let line = rgb_color(fill.blend(fill.contrast_ink(), 0.25));
        let top = y - 27.0 * scale;
        let rows = template.row_count();
        for row in (0..rows).filter(|_| template.row_gridlines()) {
            let line_y = top - row as f32 * 15.0 * scale;
            canvas.line(
                (x + 8.0 * scale, line_y),
                (x + width - 8.0 * scale, line_y),
                0.6,
                line,
            );
        }
        for column in (1..columns).filter(|_| template.column_gridlines()) {
            let separator = x + (8.0 + column as f32 * field_width) * scale;
            canvas.line(
                (separator, top),
                (separator, top - rows as f32 * 15.0 * scale),
                0.6,
                line,
            );
        }
    }
    for (offset, &field) in template.fields.iter().enumerate() {
        if field == NetworkCardField::Empty {
            continue;
        }
        let label = field_text(offset, field);
        canvas.text(
            x + (12.0 + (offset % columns) as f32 * field_width) * scale,
            y - (38.0 + (offset / columns) as f32 * 15.0) * scale,
            10.0 * scale,
            (field_width - 8.0) * scale,
            &label,
            ink,
        );
    }
}

fn rgb_color(rgb: Rgb) -> Color {
    let [r, g, b] = rgb.0.map(|channel| f32::from(channel) / 255.0);
    (r, g, b)
}

fn dependency_color(appearance: NetworkAppearance, critical: bool) -> Color {
    appearance
        .dependency_color(critical)
        .map_or(if critical { CRITICAL } else { MUTED }, rgb_color)
}

fn path_color(role: NetworkPathRole) -> Color {
    match role {
        NetworkPathRole::Predecessor => (0.53, 0.33, 0.68),
        NetworkPathRole::DrivingPredecessor => (0.34, 0.19, 0.58),
        NetworkPathRole::Successor => (0.61, 0.37, 0.09),
        NetworkPathRole::DrivenSuccessor => (0.19, 0.43, 0.62),
    }
}

fn card_template<'a>(
    plan: &Plan,
    schedule: &Schedule,
    layout: &'a NetworkLayout,
    index: usize,
    highlighted: bool,
) -> Option<&'a NetworkCardTemplate> {
    layout.card_templates.for_card(
        plan.tasks[index].id,
        &schedule.rows[index],
        plan.is_summary(index),
        highlighted,
    )
}

fn card_border(template: Option<&NetworkCardTemplate>, critical: bool) -> Color {
    template
        .and_then(|item| item.border)
        .map_or(if critical { CRITICAL } else { MUTED }, rgb_color)
}

fn draw_background(
    canvas: &mut Canvas<'_>,
    page: NetworkRect,
    top: f32,
    scale: f32,
    appearance: NetworkAppearance,
) {
    let width = page.width * scale;
    let height = page.height * scale;
    if let Some(fill) = appearance.background {
        canvas.rect(LEFT, top - height, width, height, rgb_color(fill));
    }
    if appearance.pattern == NetworkBackgroundPattern::Plain {
        return;
    }
    let fill = appearance.background.unwrap_or(Rgb([255; 3]));
    let mark = rgb_color(fill.blend(fill.contrast_ink(), 0.13));
    let base = NetworkBackgroundPattern::PITCH;
    let visible_pitch = 10.0_f32.max(width.max(height) / 240.0);
    let pitch = base * (visible_pitch / (base * scale)).ceil().max(1.0);
    let ticks = |min: f32, max: f32| {
        let first = (min / pitch).ceil() as i32;
        let last = (max / pitch).floor() as i32;
        (first..=last).map(move |index| (index as f32 * pitch - min) * scale)
    };
    match appearance.pattern {
        NetworkBackgroundPattern::Plain => {}
        NetworkBackgroundPattern::Grid => {
            for x in ticks(page.x, page.right()) {
                canvas.line((LEFT + x, top), (LEFT + x, top - height), 0.5, mark);
            }
            for y in ticks(page.y, page.bottom()) {
                canvas.line((LEFT, top - y), (LEFT + width, top - y), 0.5, mark);
            }
        }
        NetworkBackgroundPattern::Dots => {
            let content = canvas.content.set_fill_rgb(mark.0, mark.1, mark.2);
            for y in ticks(page.y, page.bottom()) {
                for x in ticks(page.x, page.right()) {
                    content.rect(LEFT + x, top - y, 1.3, 1.3);
                }
            }
            content.fill_nonzero();
        }
    }
}

fn draw_references(canvas: &mut Canvas<'_>, items: &[(String, Color)], y: f32, right: f32) {
    let width = (right - LEFT) / 3.0;
    for (index, (item, color)) in items.iter().enumerate() {
        let x = LEFT + (index % 3) as f32 * width;
        canvas.text(
            x,
            y - (index / 3) as f32 * 12.0,
            9.0,
            width - 8.0,
            item,
            *color,
        );
    }
}

fn legend(
    canvas: &mut Canvas<'_>,
    right: f32,
    appearance: NetworkAppearance,
    labels: &NetworkLegendLabels,
    continuations: bool,
    separate_top: Option<f32>,
) {
    let label = |value: &str, fallback: &'static str| {
        if value.trim().is_empty() {
            fallback.to_owned()
        } else {
            value.trim().to_owned()
        }
    };
    let critical = label(&labels.critical, "Critical link");
    let dependency = label(&labels.dependency, "Dependency");
    let match_note = label(
        &labels.predecessor_border,
        "Links match predecessor borders. Critical links are thicker.",
    );
    let cross_note = label(
        &labels.continuations,
        "Cross-page links appear in Dependency continuations.",
    );
    let swatch = |canvas: &mut Canvas<'_>, x: f32, y: f32, width, size, text: &str, critical| {
        canvas.line(
            (x, y + 3.0),
            (x + 16.0, y + 3.0),
            1.2,
            dependency_color(appearance, critical),
        );
        canvas.text(x + 22.0, y, size, width - 22.0, text, INK);
    };
    let width = right - LEFT;
    if let Some(top) = separate_top {
        if appearance.match_predecessor_border {
            canvas.text(LEFT, top, 11.0, width, &match_note, INK);
        } else {
            swatch(canvas, LEFT, top, width, 11.0, &critical, true);
            swatch(canvas, LEFT, top - 24.0, width, 11.0, &dependency, false);
        }
        if continuations {
            canvas.text(LEFT, top - 52.0, 11.0, width, &cross_note, INK);
        }
        return;
    }
    if appearance.match_predecessor_border {
        canvas.text(LEFT, 39.0, 9.0, width, &match_note, INK);
    } else {
        let column = if continuations {
            width * 0.27
        } else {
            width * 0.5
        };
        swatch(canvas, LEFT, 39.0, column - 5.0, 9.0, &critical, true);
        swatch(
            canvas,
            LEFT + column,
            39.0,
            column - 5.0,
            9.0,
            &dependency,
            false,
        );
        if continuations {
            canvas.text(
                LEFT + 2.0 * column,
                39.0,
                9.0,
                width - 2.0 * column,
                &cross_note,
                INK,
            );
        }
    }
    canvas.line((LEFT, 50.0), (right, 50.0), 0.6, LINE);
}

fn arrow(canvas: &mut Canvas<'_>, from: (f32, f32), tip: (f32, f32), color: Color) {
    let dx = tip.0 - from.0;
    let dy = tip.1 - from.1;
    let length = dx.hypot(dy);
    if length == 0.0 {
        return;
    }
    let (u, v) = (dx / length, dy / length);
    let back = (tip.0 - u * 6.0, tip.1 - v * 6.0);
    canvas.line(tip, (back.0 - v * 3.0, back.1 + u * 3.0), 1.0, color);
    canvas.line(tip, (back.0 + v * 3.0, back.1 - u * 3.0), 1.0, color);
}

fn clip_segment(from: [f32; 2], to: [f32; 2], rect: NetworkRect) -> Option<([f32; 2], [f32; 2])> {
    let delta = [to[0] - from[0], to[1] - from[1]];
    let min = [rect.x, rect.y];
    let max = [rect.right(), rect.bottom()];
    let (mut low, mut high) = (0.0_f32, 1.0_f32);
    for axis in 0..2 {
        if delta[axis] == 0.0 {
            if !(min[axis]..=max[axis]).contains(&from[axis]) {
                return None;
            }
        } else {
            let at_first = (min[axis] - from[axis]) / delta[axis];
            let at_last = (max[axis] - from[axis]) / delta[axis];
            low = low.max(at_first.min(at_last));
            high = high.min(at_first.max(at_last));
        }
    }
    (low < high).then(|| {
        let at = |t| [from[0] + t * delta[0], from[1] + t * delta[1]];
        (at(low), at(high))
    })
}

fn single_sheet(
    cards: &[Option<NetworkRect>],
    points: impl Iterator<Item = [f32; 2]>,
) -> (PrintArea, Pagination) {
    let card_points = cards
        .iter()
        .flatten()
        .flat_map(|card| [[card.x, card.y], [card.right(), card.bottom()]]);
    let mut points = card_points.chain(points);
    let first = points.next().unwrap_or([0.0, 0.0]);
    let [low, high] = points.fold([first, first], |[low, high], point| {
        [
            [low[0].min(point[0]), low[1].min(point[1])],
            [high[0].max(point[0]), high[1].max(point[1])],
        ]
    });
    let band = |axis: usize| Band {
        start: low[axis] - PAGE_MARGIN,
        end: high[axis] + PAGE_MARGIN,
    };
    let (horizontal, vertical) = (band(0), band(1));
    let margin = [LEFT * 2.0, PAGE_HEADER + BOTTOM];
    let scale = ((MAX_PDF_PAGE - margin[0]) / horizontal.length())
        .min((MAX_PDF_PAGE - margin[1]) / vertical.length())
        .min(1.0);
    let area = PrintArea::with_size([
        (horizontal.length() * scale + margin[0]).clamp(300.0, MAX_PDF_PAGE),
        (vertical.length() * scale + margin[1]).clamp(228.0, MAX_PDF_PAGE),
    ]);
    let occupied = BTreeMap::from([(
        (0, 0),
        cards
            .iter()
            .enumerate()
            .filter_map(|(index, card)| card.is_some().then_some(index))
            .collect(),
    )]);
    (
        area,
        assemble_sheets(cards, occupied, scale, |_, _| (horizontal, vertical)),
    )
}

fn paginate(
    cards: &[Option<NetworkRect>],
    area: PrintArea,
    keep_cards_together: bool,
) -> Pagination {
    if !keep_cards_together {
        return paginate_fixed(cards, area);
    }
    let columns = spans(cards.iter().flatten().map(|card| Band {
        start: card.x,
        end: card.right(),
    }));
    let rows = spans(cards.iter().flatten().map(|card| Band {
        start: card.y,
        end: card.bottom(),
    }));
    let longest = |spans: &[Band]| {
        spans
            .iter()
            .map(|span| span.length())
            .fold(1.0_f32, f32::max)
    };
    let scale = ((area.right - LEFT - PAGE_MARGIN * 2.0) / longest(&columns))
        .min((area.top - BOTTOM - PAGE_MARGIN * 2.0) / longest(&rows))
        .min(1.0);
    let columns = bands(&columns, (area.right - LEFT) / scale);
    let rows = bands(&rows, (area.top - BOTTOM) / scale);
    let mut occupied = BTreeMap::<(usize, usize), Vec<usize>>::new();
    for (index, card) in cards.iter().enumerate() {
        if let Some(card) = card {
            let row = rows.partition_point(|span| span.end < card.bottom());
            let column = columns.partition_point(|span| span.end < card.right());
            occupied.entry((row, column)).or_default().push(index);
        }
    }
    assemble_sheets(cards, occupied, scale, |row, column| {
        (columns[column], rows[row])
    })
}

fn paginate_fixed(cards: &[Option<NetworkRect>], area: PrintArea) -> Pagination {
    let occupied_cards = || cards.iter().flatten();
    let origin = [
        occupied_cards()
            .map(|card| card.x)
            .reduce(f32::min)
            .unwrap_or(0.0)
            - PAGE_MARGIN,
        occupied_cards()
            .map(|card| card.y)
            .reduce(f32::min)
            .unwrap_or(0.0)
            - PAGE_MARGIN,
    ];
    let pitch = [area.right - LEFT, area.top - BOTTOM];
    let mut occupied = BTreeMap::<(usize, usize), Vec<usize>>::new();
    for (index, card) in cards.iter().enumerate() {
        let Some(card) = card else { continue };
        let first_row = ((card.y - origin[1]) / pitch[1]).floor() as usize;
        let end_row = ((card.bottom() - origin[1]) / pitch[1]).ceil() as usize;
        let first_column = ((card.x - origin[0]) / pitch[0]).floor() as usize;
        let end_column = ((card.right() - origin[0]) / pitch[0]).ceil() as usize;
        for row in first_row..end_row {
            for column in first_column..end_column {
                occupied.entry((row, column)).or_default().push(index);
            }
        }
    }
    let band = |axis: usize, page: usize| Band {
        start: origin[axis] + page as f32 * pitch[axis],
        end: origin[axis] + (page + 1) as f32 * pitch[axis],
    };
    assemble_sheets(cards, occupied, 1.0, |row, column| {
        (band(0, column), band(1, row))
    })
}

fn assemble_sheets(
    cards: &[Option<NetworkRect>],
    occupied: BTreeMap<(usize, usize), Vec<usize>>,
    scale: f32,
    bounds: impl Fn(usize, usize) -> (Band, Band),
) -> Pagination {
    let mut primary_sheet = vec![None; cards.len()];
    let mut card_sheets = vec![Vec::new(); cards.len()];
    let mut sheets = Vec::with_capacity(occupied.len());
    for ((row, column), indices) in occupied {
        let page = sheets.len();
        let (horizontal, vertical) = bounds(row, column);
        let sheet = Sheet {
            cards: indices,
            horizontal,
            vertical,
        };
        for &index in &sheet.cards {
            card_sheets[index].push(page);
            if let Some(card) = cards[index]
                && (primary_sheet[index].is_none() || contains_point(sheet.bounds(), card.center()))
            {
                primary_sheet[index] = Some(page);
            }
        }
        sheets.push(sheet);
    }
    if sheets.is_empty() {
        let empty = Band {
            start: 0.0,
            end: 1.0,
        };
        sheets.push(Sheet {
            cards: Vec::new(),
            horizontal: empty,
            vertical: empty,
        });
    }
    Pagination {
        sheets,
        primary_sheet,
        card_sheets,
        scale,
    }
}

fn contains_point(bounds: NetworkRect, [x, y]: [f32; 2]) -> bool {
    (bounds.x..bounds.right()).contains(&x) && (bounds.y..bounds.bottom()).contains(&y)
}

fn spans(intervals: impl Iterator<Item = Band>) -> Vec<Band> {
    let mut sorted: Vec<_> = intervals.collect();
    sorted.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut spans: Vec<Band> = Vec::new();
    for interval in sorted {
        if let Some(last) = spans.last_mut().filter(|last| interval.start < last.end) {
            last.end = last.end.max(interval.end);
        } else {
            spans.push(interval);
        }
    }
    spans
}

fn bands(spans: &[Band], available: f32) -> Vec<Band> {
    let mut bands: Vec<Band> = Vec::new();
    for &span in spans {
        let end = span.end + PAGE_MARGIN;
        if let Some(last) = bands
            .last_mut()
            .filter(|last| end - last.start <= available)
        {
            last.end = end;
        } else {
            bands.push(Band {
                start: span.start - PAGE_MARGIN,
                end,
            });
        }
    }
    bands
}

#[cfg(test)]
mod tests {
    use super::*;
    use jacaplan_core::{NetworkPosition, TaskId};

    #[test]
    fn fitted_pdf_has_one_partial_diagonal_and_two_completed_diagonals() {
        use jacaplan_core::{Command, Session, TaskProgressEdit};

        let plan = crate::parse_native(include_bytes!(
            "../../../../../examples/parallel-tracks.jplan"
        ))
        .unwrap();
        let mut session = Session::new(plan).unwrap();
        for (id, percent) in [(TaskId(2), 50), (TaskId(5), 100)] {
            session
                .execute(Command::SetTaskProgress {
                    id,
                    edit: TaskProgressEdit::Percent(Some(percent)),
                })
                .unwrap();
        }
        let render = |progress_marks| {
            let layout = NetworkLayout {
                show_summaries: false,
                progress_marks,
                ..Default::default()
            };
            network_print_document(
                session.plan(),
                session.schedule(),
                &layout,
                NetworkPdf {
                    legend: NetworkLegend::None,
                    single_sheet: true,
                    ..NetworkPdf::default()
                },
            )
            .unwrap()
            .bytes
        };
        let count_strokes = |bytes: &[u8], color: Color| {
            let mut content = Content::new();
            content.set_stroke_rgb(color.0, color.1, color.2);
            let stroke = content.finish();
            bytes
                .windows(stroke.len())
                .filter(|window| *window == stroke.as_slice())
                .count()
        };
        let shown = render(true);
        let hidden = render(false);
        assert_eq!(count_strokes(&shown, STATUS), 1);
        assert_eq!(count_strokes(&shown, COMPLETE), 2);
        assert_eq!(
            count_strokes(&hidden, STATUS) + count_strokes(&hidden, COMPLETE),
            0
        );
    }

    #[test]
    fn pagination_keeps_overlapping_and_manually_displaced_cards_inside_their_sheets() {
        let mut cards: Vec<_> = (0..6)
            .map(|index| {
                Some(NetworkRect {
                    x: index as f32 * 170.0,
                    y: 0.0,
                    width: 222.0,
                    height: 88.0,
                })
            })
            .collect();
        cards.push(Some(NetworkRect {
            x: 2400.0,
            y: 900.0,
            width: 222.0,
            height: 88.0,
        }));
        let area = PrintArea::new(NetworkPaper::A4Landscape);
        let pages = paginate(&cards, area, true);
        assert_eq!(pages.sheets.len(), 2);
        assert!(pages.scale < 1.0);
        for (index, card) in cards.iter().enumerate() {
            let card = card.unwrap();
            let sheet = &pages.sheets[pages.primary_sheet[index].unwrap()];
            assert!(sheet.horizontal.start <= card.x && sheet.horizontal.end >= card.right());
            assert!(sheet.vertical.start <= card.y && sheet.vertical.end >= card.bottom());
            assert!(sheet.horizontal.length() * pages.scale <= area.right - LEFT + 0.01);
            assert!(sheet.vertical.length() * pages.scale <= area.top - BOTTOM + 0.01);
        }
    }

    #[test]
    fn fixed_page_breaks_keep_each_fragment_without_shrinking_the_grid() {
        let area = PrintArea::new(NetworkPaper::A4Landscape);
        let corner = NetworkRect {
            x: area.right - LEFT - 20.0,
            y: area.top - BOTTOM - 20.0,
            width: 80.0,
            height: 88.0,
        };
        let cards = [
            Some(NetworkRect {
                x: 0.0,
                y: 0.0,
                width: 96.0,
                height: 42.0,
            }),
            Some(corner),
        ];
        let fitted = paginate(&cards, area, true);
        let fixed = paginate(&cards, area, false);
        assert_eq!(fitted.card_sheets[1].len(), 1);
        let fragments = &fixed.card_sheets[1];
        assert_eq!(fragments.len(), 4);
        assert_eq!(fixed.scale, 1.0);
        let primary = fixed.sheets[fixed.primary_sheet[1].unwrap()].bounds();
        assert!(contains_point(primary, corner.center()));
        let attach = [corner.x, corner.center()[1]];
        let connector_page = fixed.endpoint_sheet(1, Some(attach)).unwrap();
        assert_ne!(Some(connector_page), fixed.primary_sheet[1]);
        assert!(contains_point(
            fixed.sheets[connector_page].bounds(),
            attach
        ));
        let preview = network_pdf_preview(
            &cards,
            NetworkPdf {
                keep_cards_together: false,
                ..Default::default()
            },
        );
        let coverage: f32 = fragments
            .iter()
            .map(|&index| {
                let sheet = preview.pages[index];
                (sheet.right().min(corner.right()) - sheet.x.max(corner.x))
                    * (sheet.bottom().min(corner.bottom()) - sheet.y.max(corner.y))
            })
            .sum();
        assert!((coverage - corner.width * corner.height).abs() < 0.01);
    }

    #[test]
    fn portrait_preview_splits_wide_rows_that_fit_landscape() {
        let cards: Vec<_> = (0..4)
            .map(|index| {
                Some(NetworkRect {
                    x: index as f32 * 160.0,
                    y: 0.0,
                    width: 120.0,
                    height: 88.0,
                })
            })
            .collect();
        let landscape = network_pdf_preview(&cards, NetworkPdf::default());
        let portrait = network_pdf_preview(
            &cards,
            NetworkPdf {
                paper: NetworkPaper::A4Portrait,
                ..NetworkPdf::default()
            },
        );
        assert!(portrait.pages.len() > landscape.pages.len());
        for card in cards.into_iter().flatten() {
            assert!(portrait.pages.iter().any(|page| {
                page.x <= card.x
                    && page.right() >= card.right()
                    && page.y <= card.y
                    && page.bottom() >= card.bottom()
            }));
        }
    }

    #[test]
    fn single_sheet_expands_to_include_manual_cards_and_route_corners() {
        use jacaplan_core::NetworkRoute;

        let plan = crate::parse_native(include_bytes!(
            "../../../../../examples/parallel-tracks.jplan"
        ))
        .unwrap();
        let schedule = Schedule::calculate(&plan).unwrap();
        let mut layout = NetworkLayout {
            manual: true,
            show_summaries: false,
            ..Default::default()
        };
        layout
            .positions
            .insert(TaskId(7), NetworkPosition { x: 1200, y: 860 });
        layout.routes.push(NetworkRoute {
            source: TaskId(2),
            target: TaskId(3),
            corners: vec![NetworkPosition { x: 2200, y: 100 }],
        });
        let tiled =
            network_print_document(&plan, &schedule, &layout, NetworkPdf::default()).unwrap();
        let single = network_print_document(
            &plan,
            &schedule,
            &layout,
            NetworkPdf {
                single_sheet: true,
                ..NetworkPdf::default()
            },
        )
        .unwrap();
        assert!(tiled.pages > single.pages);
        assert_eq!(single.pages, 1);
        let pdf = String::from_utf8_lossy(&single.bytes);
        let Some((_, rest)) = pdf.split_once("/MediaBox [0 0 ") else {
            panic!("missing single-sheet page size");
        };
        let mut size = rest
            .split(']')
            .next()
            .unwrap()
            .split_whitespace()
            .map(|number| number.parse::<f32>().unwrap());
        assert!(size.next().unwrap() > 2200.0);
        assert!(size.next().unwrap() > 860.0);
    }

    #[test]
    fn very_large_networks_scale_to_the_pdf_page_limit() {
        let cards = [Some(NetworkRect {
            x: 100.0,
            y: 100.0,
            width: 222.0,
            height: 88.0,
        })];
        let distant_corner = [9_000_000.0, 800_000.0];
        let (area, pages) = single_sheet(&cards, [distant_corner].into_iter());
        assert!(pages.scale < 1.0);
        assert!(area.size.iter().all(|side| *side <= MAX_PDF_PAGE));
        assert_eq!(pages.sheets.len(), 1);
        assert!(contains_point(pages.sheets[0].bounds(), distant_corner));
    }

    #[test]
    fn network_pdf_emits_one_page_per_occupied_sheet() {
        let plan = crate::parse_native(include_bytes!(
            "../../../../../examples/parallel-tracks.jplan"
        ))
        .unwrap();
        let schedule = Schedule::calculate(&plan).unwrap();
        let mut layout = NetworkLayout {
            manual: true,
            show_summaries: false,
            ..NetworkLayout::default()
        };
        layout
            .positions
            .insert(TaskId(7), NetworkPosition { x: 1400, y: 720 });
        let pdf = network_pdf(
            &plan,
            &schedule,
            &layout,
            NetworkPdf {
                legend: NetworkLegend::EveryPage,
                ..NetworkPdf::default()
            },
        )
        .unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
        let portrait = network_pdf(
            &plan,
            &schedule,
            &layout,
            NetworkPdf {
                paper: NetworkPaper::LetterPortrait,
                ..NetworkPdf::default()
            },
        )
        .unwrap();
        let portrait_size = b"/MediaBox [0 0 612 792]";
        assert!(
            portrait
                .windows(portrait_size.len())
                .any(|bytes| bytes == portrait_size)
        );
        let page = b"/Type /Page\n";
        assert_eq!(
            pdf.windows(page.len())
                .filter(|bytes| *bytes == page)
                .count(),
            2
        );
    }
}
