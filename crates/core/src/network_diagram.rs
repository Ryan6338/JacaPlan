use crate::{
    FieldScope, GanttFilter, NetworkAlignment, NetworkCardField, NetworkCardShape,
    NetworkCardTemplate, NetworkGrouping, NetworkHighlight, NetworkHighlightFilter, WorkDuration,
};
use crate::{
    Link, Localisation, NetworkArrangement as Arrangement, NetworkLayout, Plan, Schedule, TaskId,
};
use chrono::{Datelike, Days, NaiveDate};
use std::collections::{BTreeMap, BTreeSet, HashMap};

mod automatic;
#[cfg(test)]
mod tests;

fn arrangement_date(arrangement: Arrangement, start: NaiveDate) -> Option<NaiveDate> {
    match arrangement {
        Arrangement::StartDay => Some(start),
        Arrangement::StartWeek => {
            start.checked_sub_days(Days::new(u64::from(start.weekday().num_days_from_monday())))
        }
        Arrangement::StartMonth => start.with_day(1),
        Arrangement::Dependencies
        | Arrangement::CriticalFirst
        | Arrangement::CenteredAcross
        | Arrangement::CenteredDown => None,
    }
}

#[derive(Clone, Copy)]
pub struct NetworkCell {
    pub column: usize,
    pub row: usize,
}

pub struct NetworkLink {
    pub source: usize,
    route: Vec<[f32; 2]>,
    first: Link,
    uniform: bool,
    count: usize,
    pub critical: bool,
}

impl NetworkLink {
    pub fn is_single(&self) -> bool {
        self.count == 1
    }

    pub fn label(&self) -> String {
        self.label_with_units(Default::default())
    }

    pub fn label_with_units(&self, units: crate::WorkTimeUnits) -> String {
        let first = self.first.display_with_units(units);
        match (self.count, self.uniform) {
            (1, _) => first.to_string(),
            (count, true) => format!("{first} ×{count}"),
            (count, false) => format!("{count} dependencies"),
        }
    }
}

pub struct NetworkDiagram {
    pub columns: Vec<Vec<usize>>,
    pub cells: Vec<Option<NetworkCell>>,
    pub indices: HashMap<TaskId, usize>,
    pub dates: Vec<NaiveDate>,
    sizes: Vec<[f32; 2]>,
    shapes: Vec<NetworkCardShape>,
    column_bounds: Vec<f32>,
    row_bounds: Vec<f32>,
    column_sizes: Vec<f32>,
    row_sizes: Vec<f32>,
    grid: crate::NetworkGrid,
    pub spacing: [f32; 2],
    /// Extra canvas to consider around the endpoints when culling routed links.
    pub link_margin: [f32; 2],
    pub representative: Vec<Option<usize>>,
    pub incoming: Vec<Vec<NetworkLink>>,
    pub project_summary: Option<NetworkProjectSummary>,
    pub bands: Vec<NetworkBand>,
    highlighted: Vec<bool>,
    arrangement: Arrangement,
}

pub struct NetworkBand {
    pub label: String,
    pub header: NetworkRect,
}

pub struct NetworkProjectSummary {
    pub card: NetworkRect,
    pub dates: String,
    pub detail: String,
    pub percent_complete: u8,
    pub template: Option<NetworkCardTemplate>,
    pub fields: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NetworkPathRole {
    Predecessor,
    DrivingPredecessor,
    Successor,
    DrivenSuccessor,
}

impl NetworkPathRole {
    pub fn label(self) -> &'static str {
        match self {
            Self::Predecessor => "Predecessor",
            Self::DrivingPredecessor => "Driving predecessor",
            Self::Successor => "Successor",
            Self::DrivenSuccessor => "Driven successor",
        }
    }
}

#[derive(Default)]
pub struct NetworkTaskPath {
    pub cards: HashMap<usize, NetworkPathRole>,
    pub links: HashMap<(usize, usize), NetworkPathRole>,
}

impl NetworkProjectSummary {
    fn new(plan: &Plan, schedule: &Schedule, config: &NetworkLayout) -> Self {
        let [mut width, mut height] = if config.ids_only {
            [96.0_f32, 42.0_f32]
        } else {
            [264.0_f32, 88.0_f32]
        };
        let template = config.card_templates.for_project_summary().cloned();
        if let Some(template) = &template {
            if !config.ids_only {
                width = width.max(104.0 * template.column_count() as f32);
                height = height.max(template.content_height());
            }
            let shape = template.shape();
            width = width * shape.width_factor() + 2.0 * shape.content_inset(height);
        }
        let (dates, duration) = match schedule.start.zip(schedule.finish) {
            Some((start, finish)) => {
                let calendar = crate::timetable::Timetable::including(plan, start.date);
                let work = calendar.work_between(
                    calendar.minute(start.datetime()),
                    calendar.minute(finish.datetime()),
                    None,
                );
                let dates = format!(
                    "{} – {}",
                    plan.localisation.short_date(start.date),
                    plan.localisation.short_date(finish.date)
                );
                (dates, work.ok().map(WorkDuration::from_minutes))
            }
            None => ("No scheduled dates".into(), None),
        };
        let percent_complete = schedule.project_percent_complete.unwrap_or(0);
        let detail = duration.map_or_else(
            || format!("{percent_complete}% complete"),
            |duration| format!("{duration} · {percent_complete}% complete"),
        );
        let fields = template.as_ref().map_or_else(Vec::new, |template| {
            let date = |point: Option<crate::SchedulePoint>| {
                point.map_or_else(
                    || "—".into(),
                    |point| plan.localisation.short_date(point.date),
                )
            };
            template
                .fields
                .iter()
                .map(|&field| {
                    template.format_field(field, plan, schedule, 0, || match field {
                        NetworkCardField::Id => "#0".into(),
                        NetworkCardField::Start => date(schedule.start),
                        NetworkCardField::Finish => date(schedule.finish),
                        NetworkCardField::Duration => {
                            duration.map_or_else(|| "—".into(), |duration| duration.to_string())
                        }
                        NetworkCardField::Progress => format!("{percent_complete}%"),
                        NetworkCardField::Status if schedule.start.is_none() => {
                            "Unscheduled".into()
                        }
                        NetworkCardField::Status if percent_complete >= 100 => "Complete".into(),
                        NetworkCardField::Status if percent_complete > 0 => "In progress".into(),
                        NetworkCardField::Status => "Not started".into(),
                        _ => "—".into(),
                    })
                })
                .collect()
        });
        Self {
            card: NetworkRect {
                x: NetworkDiagram::PADDING,
                y: -height - NetworkDiagram::PADDING,
                width,
                height,
            },
            dates,
            detail,
            percent_complete,
            template,
            fields,
        }
    }

    pub fn shape(&self) -> NetworkCardShape {
        self.template
            .as_ref()
            .map_or(NetworkCardShape::Rectangle, NetworkCardTemplate::shape)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NetworkRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl NetworkRect {
    pub fn right(self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(self) -> f32 {
        self.y + self.height
    }

    pub fn center(self) -> [f32; 2] {
        [self.x + self.width * 0.5, self.y + self.height * 0.5]
    }
}

impl NetworkDiagram {
    pub const PADDING: f32 = 22.0;
    pub const DATE_HEADER_HEIGHT: f32 = 32.0;

    pub fn new(plan: &Plan, schedule: &Schedule, config: &NetworkLayout) -> Self {
        let mut outline = Outline::new(plan, schedule, config);
        let highlighted = config.highlight.cards(plan, schedule);
        if config.highlight.filters_cards() {
            outline.keep_matches(&highlighted);
        }
        let standard_size = if config.ids_only {
            [96.0, 42.0]
        } else {
            [222.0, 88.0]
        };
        let dates: Vec<_> = schedule
            .rows
            .iter()
            .enumerate()
            .filter(|(index, _)| outline.representative[*index] == Some(*index))
            .filter_map(|(_, timing)| arrangement_date(config.arrangement, timing.start.date))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut columns: Vec<Vec<usize>> = Vec::new();
        let mut cells = vec![None; plan.tasks.len()];
        let mut indices = HashMap::new();
        let mut rows = 0;
        let mut visible = Vec::new();
        for (index, (task, timing)) in plan.tasks.iter().zip(&schedule.rows).enumerate() {
            let Some(rank) =
                outline.ranks[index].filter(|_| outline.representative[index] == Some(index))
            else {
                continue;
            };
            let column = arrangement_date(config.arrangement, timing.start.date)
                .and_then(|date| dates.binary_search(&date).ok())
                .unwrap_or(rank);
            visible.push((index, column));
            indices.insert(task.id, index);
        }
        if config.highlight.filters_cards() && dates.is_empty() {
            let ranks: BTreeSet<_> = visible.iter().map(|&(_, rank)| rank).collect();
            let compact: HashMap<_, _> = ranks
                .into_iter()
                .enumerate()
                .map(|(column, rank)| (rank, column))
                .collect();
            for (_, rank) in &mut visible {
                *rank = compact[rank];
            }
        }
        let centered = matches!(
            config.arrangement,
            Arrangement::CenteredAcross | Arrangement::CenteredDown
        );
        let vertical = config.arrangement == Arrangement::CenteredDown;
        let mut starts = Vec::new();
        let group_labels = if config.manual || config.grouping.is_none() {
            Vec::new()
        } else {
            let labels = group_cards(plan, schedule, config.grouping, &mut outline.group);
            visible.sort_by_key(|&(index, _)| outline.group[index]);
            labels
        };
        let mut band_offsets = HashMap::<usize, usize>::new();
        for band in visible
            .chunk_by_mut(|&(left, _), &(right, _)| outline.group[left] == outline.group[right])
        {
            if config.arrangement == Arrangement::CriticalFirst {
                band.sort_by_key(|&(index, _)| !schedule.rows[index].critical());
            }

            band_offsets.clear();
            if centered {
                for &(_, column) in band.iter() {
                    *band_offsets.entry(column).or_default() += 1;
                }
                let height = band_offsets.values().copied().max().unwrap_or(0);
                // Keep centered bands on the common grid so links can use the row gaps.
                for offset in band_offsets.values_mut() {
                    *offset = (height - *offset).div_ceil(2);
                }
            }
            let band_start = rows;
            if !group_labels.is_empty()
                && let Some(group) = outline.group[band[0].0]
            {
                starts.push((band_start, group));
            }
            for &(index, column) in band.iter() {
                let offset = band_offsets.entry(column).or_default();
                let row = band_start + *offset;
                *offset += 1;
                rows = rows.max(row + 1);
                if columns.len() <= column {
                    columns.resize_with(column + 1, Vec::new);
                }
                columns[column].push(index);
                cells[index] = Some(NetworkCell { column, row });
            }
        }
        let mut grouped = BTreeMap::new();
        let task_indices: HashMap<_, _> = plan
            .tasks
            .iter()
            .enumerate()
            .map(|(index, task)| (task.id, index))
            .collect();
        for (target, task) in plan.tasks.iter().enumerate() {
            let Some(visible_target) = outline.representative[target] else {
                continue;
            };
            for dependency in plan
                .dependencies(task)
                .chain(schedule.procurement.dependencies(task.id))
            {
                let Some(&source) = task_indices.get(&dependency.predecessor) else {
                    continue;
                };
                let Some(visible_source) = outline.representative[source] else {
                    continue;
                };
                if visible_target == visible_source {
                    continue;
                }
                let link = grouped
                    .entry((visible_target, visible_source))
                    .or_insert(NetworkLink {
                        source: visible_source,
                        route: Vec::new(),
                        first: dependency.link,
                        uniform: true,
                        count: 0,
                        critical: false,
                    });
                link.count += 1;
                link.uniform &= link.first == dependency.link;
                link.critical |= schedule.rows[target]
                    .critical_link_from(dependency.predecessor, &schedule.rows[source]);
            }
        }
        let mut incoming: Vec<Vec<_>> = (0..plan.tasks.len()).map(|_| Vec::new()).collect();
        for ((target, _), link) in grouped {
            incoming[target].push(link);
        }
        // Plan in dependency order, then transpose the entire grid for Centered Down.
        if !config.manual {
            automatic::order(&mut columns, &mut cells, &incoming, |index| {
                (
                    outline.group[index],
                    config.arrangement == Arrangement::CriticalFirst
                        && schedule.rows[index].critical(),
                )
            });
        }
        let routing = (!config.manual)
            .then(|| automatic::Routing::new(&cells, &incoming, columns.len(), rows));
        if vertical {
            let mut transposed = vec![Vec::new(); rows];
            rows = columns.len();
            for index in columns.into_iter().flatten() {
                let cell = cells[index].as_mut().unwrap();
                std::mem::swap(&mut cell.column, &mut cell.row);
                transposed[cell.column].push(index);
            }
            columns = transposed;
        }
        let spacing = [
            f32::from(config.column_spacing),
            f32::from(config.row_spacing),
        ];
        let grid = config.grid;
        let mut sizes = vec![standard_size; cells.len()];
        let mut shapes = vec![NetworkCardShape::default(); cells.len()];
        let mut widths = vec![0.0_f32; columns.len().max(1)];
        let mut heights = vec![0.0_f32; rows.max(1)];
        let mut fixed_width = standard_size[0];
        let mut fixed_height = standard_size[1];
        if !grid.is_default() || !config.card_templates.is_empty() {
            for (index, cell) in cells.iter().enumerate() {
                let Some(cell) = cell else { continue };
                let template = config.card_templates.for_card(
                    plan.tasks[index].id,
                    &schedule.rows[index],
                    plan.is_summary(index),
                    highlighted[index],
                );
                let mut size = if grid.is_default() {
                    standard_size
                } else {
                    content_size(plan, schedule, config, index, template)
                };
                if let Some(template) = template {
                    let minimum = if !config.ids_only && template.column_count() > 2 {
                        104.0 * template.column_count() as f32
                    } else {
                        0.0
                    };
                    let shape = template.shape();
                    let factor = shape.width_factor();
                    let height = if config.ids_only {
                        standard_size[1]
                    } else {
                        template.content_height()
                    };
                    let inset = shape.content_inset(standard_size[1].max(height));
                    fixed_width =
                        fixed_width.max(standard_size[0].max(minimum) * factor + 2.0 * inset);
                    fixed_height = fixed_height.max(height);
                    size[0] = size[0].max(minimum) * factor + 2.0 * inset;
                    size[1] = size[1].max(height);
                    shapes[index] = shape;
                }
                sizes[index] = size;
                widths[cell.column] = widths[cell.column].max(size[0]);
                heights[cell.row] = heights[cell.row].max(size[1]);
            }
        }
        let header = if dates.is_empty() {
            0.0
        } else {
            Self::DATE_HEADER_HEIGHT
        };
        for (tracks, fit, fixed) in [
            (&mut widths, grid.fit_columns, fixed_width),
            (&mut heights, grid.fit_rows, fixed_height),
        ] {
            for track in tracks {
                if !fit || *track == 0.0 {
                    *track = fixed;
                }
            }
        }
        let (mut x_gaps, mut y_gaps) = (vec![0.0; widths.len()], vec![0.0; heights.len()]);
        if let Some(routing) = &routing {
            let (across, down, tracks) = if vertical {
                (&mut y_gaps, &mut x_gaps, &mut widths)
            } else {
                (&mut x_gaps, &mut y_gaps, &mut heights)
            };
            routing.reserve(across, down, tracks, &mut sizes, vertical);
        }
        if !vertical && !starts.is_empty() {
            // Keep links in the first column gap clear of group labels on compact grids.
            widths[0] = widths[0].max(180.0);
        }
        let margin = |sizes: &[f32], gaps: &[f32], spacing: f32| {
            sizes
                .iter()
                .zip(gaps)
                .map(|(size, gap)| size + gap.max(spacing))
                .fold(spacing, f32::max)
        };
        let link_margin = [
            margin(&widths, &x_gaps, spacing[0]),
            margin(&heights, &y_gaps, spacing[1]),
        ];
        let mut column_bounds = track_bounds(&widths, &x_gaps, spacing[0], Self::PADDING);
        let mut row_bounds = track_bounds(&heights, &y_gaps, spacing[1], Self::PADDING + header);
        let (bounds, header_size) = if vertical {
            (&mut column_bounds, 118.0)
        } else {
            (&mut row_bounds, 25.0)
        };
        let mut offset = 0.0;
        let mut starts = starts.into_iter().peekable();
        let mut bands = Vec::new();
        for (index, bound) in bounds.iter_mut().enumerate() {
            if let Some(&(start, group)) = starts.peek()
                && start == index
            {
                let label = group_labels[group].clone();
                let edge = *bound + offset;
                let header = if vertical {
                    NetworkRect {
                        x: edge,
                        y: Self::PADDING,
                        width: header_size - 7.0,
                        height: 20.0,
                    }
                } else {
                    NetworkRect {
                        x: Self::PADDING,
                        y: edge,
                        width: 180.0,
                        height: 20.0,
                    }
                };
                bands.push(NetworkBand { label, header });
                offset += header_size;
                starts.next();
            }
            *bound += offset;
        }
        let mut diagram = Self {
            columns,
            cells,
            indices,
            dates,
            sizes,
            shapes,
            column_bounds,
            row_bounds,
            column_sizes: widths,
            row_sizes: heights,
            grid,
            spacing,
            link_margin,
            representative: outline.representative,
            incoming,
            project_summary: config
                .show_project_summary
                .then(|| NetworkProjectSummary::new(plan, schedule, config)),
            bands,
            highlighted,
            arrangement: config.arrangement,
        };
        if let Some(routing) = routing {
            routing.apply(&mut diagram, vertical);
        }
        diagram
    }

    pub fn is_highlighted(&self, index: usize) -> bool {
        self.highlighted[index]
    }

    pub fn task_path(
        &self,
        plan: &Plan,
        schedule: &Schedule,
        task: TaskId,
        options: crate::TaskPathOptions,
    ) -> NetworkTaskPath {
        use NetworkPathRole as Role;
        let mut result = NetworkTaskPath::default();
        if options.is_empty() {
            return result;
        }
        let indices: HashMap<_, _> = plan
            .tasks
            .iter()
            .enumerate()
            .map(|(index, task)| (task.id, index))
            .collect();
        let representative = |task| {
            indices
                .get(&task)
                .and_then(|&index| self.representative[index])
        };
        let Some(origin) = representative(task) else {
            return result;
        };
        let paths = schedule.task_paths(plan, task, options);
        for (path, role) in [
            (paths.predecessors, Role::Predecessor),
            (paths.successors, Role::Successor),
            (paths.driving_predecessors, Role::DrivingPredecessor),
            (paths.driven_successors, Role::DrivenSuccessor),
        ] {
            for index in path
                .tasks
                .into_iter()
                .filter_map(representative)
                .filter(|&index| index != origin)
            {
                result.cards.insert(index, role);
            }
            for link in path.links {
                if let Some((source, target)) =
                    representative(link.predecessor).zip(representative(link.successor))
                    && source != target
                {
                    result.links.insert((source, target), role);
                }
            }
        }
        result
    }

    pub fn header_height(&self) -> f32 {
        if self.dates.is_empty() {
            0.0
        } else {
            Self::DATE_HEADER_HEIGHT
        }
    }

    pub fn project_summary_height(&self) -> f32 {
        self.project_summary
            .as_ref()
            .map_or(0.0, |summary| summary.card.height + 2.0 * Self::PADDING)
    }

    pub fn date_label(&self, date: NaiveDate, locale: &Localisation) -> String {
        if self.arrangement == Arrangement::StartMonth {
            date.format("%b %Y").to_string()
        } else {
            locale.short_date(date)
        }
    }

    pub fn automatic_link_route(
        &self,
        source: usize,
        target: usize,
        straight: bool,
    ) -> Vec<[f32; 2]> {
        // The grouped links are sorted by source. Preview links can be absent.
        if !straight
            && let Some(links) = self.incoming.get(target)
            && let Ok(index) = links.binary_search_by_key(&source, |link| link.source)
            && !links[index].route.is_empty()
        {
            return links[index].route.clone();
        }
        let (Some(from), Some(to), Some(source_slot), Some(target_slot)) = (
            self.card(source),
            self.card(target),
            self.slot(source),
            self.slot(target),
        ) else {
            return Vec::new();
        };
        if straight {
            return network_link_route(from, to, true, None);
        }
        if self.arrangement == Arrangement::CenteredDown {
            let transpose = |rect: NetworkRect| NetworkRect {
                x: rect.y,
                y: rect.x,
                width: rect.height,
                height: rect.width,
            };
            grid_link_route(
                transpose(from),
                transpose(to),
                transpose(source_slot),
                transpose(target_slot),
                [self.spacing[1], self.spacing[0]],
            )
            .into_iter()
            .map(|[y, x]| [x, y])
            .collect()
        } else {
            grid_link_route(from, to, source_slot, target_slot, self.spacing)
        }
    }

    pub fn column_left(&self, column: usize) -> f32 {
        self.column_bounds[column]
    }

    pub fn column_center(&self, column: usize) -> f32 {
        self.column_bounds[column] + self.column_sizes[column] * 0.5
    }

    /// Include bends outside the endpoint bounds when measuring print pages.
    /// Grow only the footprint used for pagination, leaving the drawn cards alone.
    pub fn include_link_space(&self, cards: &mut [Option<NetworkRect>]) {
        for (target, links) in cards.iter_mut().zip(&self.incoming) {
            let Some(target) = target else { continue };
            for link in links {
                let Some(source) = self.card(link.source) else {
                    continue;
                };
                for &[x, y] in &link.route {
                    if x > source.right() {
                        target.width = target.width.max(x - target.x);
                    }
                    if y > source.bottom() {
                        target.height = target.height.max(y - target.y);
                    }
                }
            }
        }
    }

    pub fn size(&self) -> [f32; 2] {
        let summary_right = self
            .project_summary
            .as_ref()
            .map_or(0.0, |summary| summary.card.right());
        let right = self
            .bands
            .iter()
            .map(|band| band.header.right())
            .fold(summary_right, f32::max);
        [
            self.column_bounds.last().copied().unwrap_or(0.0).max(right) + Self::PADDING,
            self.row_bounds.last().copied().unwrap_or(0.0) + Self::PADDING,
        ]
    }

    fn slot(&self, index: usize) -> Option<NetworkRect> {
        let cell = self.cells.get(index).copied().flatten()?;
        let x = self.column_bounds[cell.column];
        let y = self.row_bounds[cell.row];
        Some(NetworkRect {
            x,
            y,
            width: self.column_sizes[cell.column],
            height: self.row_sizes[cell.row],
        })
    }

    pub fn card_shape(&self, index: usize) -> NetworkCardShape {
        self.shapes.get(index).copied().unwrap_or_default()
    }

    pub fn card(&self, index: usize) -> Option<NetworkRect> {
        let slot = self.slot(index)?;
        let [width, height] = self.sizes[index];
        let (x, width) = align_card(slot.x, slot.width, width, self.grid.column_alignment);
        let (y, height) = align_card(slot.y, slot.height, height, self.grid.row_alignment);
        Some(NetworkRect {
            x,
            y,
            width,
            height,
        })
    }

    pub fn positioned_card(
        &self,
        index: usize,
        task: TaskId,
        layout: &NetworkLayout,
    ) -> Option<NetworkRect> {
        let mut card = self.card(index)?;
        if let Some(position) = layout.positions.get(&task).filter(|_| layout.manual) {
            card.x = (position.x as f32).max(Self::PADDING);
            card.y = (position.y as f32).max(Self::PADDING + self.header_height());
        }
        Some(card)
    }
}

fn group_cards(
    plan: &Plan,
    schedule: &Schedule,
    grouping: NetworkGrouping,
    groups: &mut [Option<usize>],
) -> Vec<String> {
    match grouping {
        NetworkGrouping::None => Vec::new(),
        NetworkGrouping::Status => {
            for (group, timing) in groups.iter_mut().zip(&schedule.rows) {
                *group = Some(match timing.percent_complete {
                    0 => 0,
                    1..=99 => 1,
                    _ => 2,
                });
            }
            ["Not started", "In progress", "Completed"]
                .map(str::to_owned)
                .into()
        }
        NetworkGrouping::Criticality => {
            for (group, timing) in groups.iter_mut().zip(&schedule.rows) {
                *group = Some(usize::from(!timing.critical()));
            }
            ["Critical tasks", "Noncritical tasks"]
                .map(str::to_owned)
                .into()
        }
        NetworkGrouping::Category => {
            let ranks: HashMap<_, _> = plan
                .categories
                .list
                .iter()
                .enumerate()
                .map(|(index, category)| (category.id, index))
                .collect();
            for (group, task) in groups.iter_mut().zip(&plan.tasks) {
                *group = Some(
                    plan.categories
                        .of(task.id)
                        .next()
                        .map_or(ranks.len(), |category| ranks[&category.id]),
                );
            }
            plan.categories
                .list
                .iter()
                .map(|category| category.name.clone())
                .chain(std::iter::once("Uncategorized".into()))
                .collect()
        }
    }
}

impl NetworkHighlight {
    fn cards(&self, plan: &Plan, schedule: &Schedule) -> Vec<bool> {
        use NetworkHighlightFilter as Filter;
        if !self.has_criteria() {
            return vec![false; plan.tasks.len()];
        }
        let date = plan
            .resources
            .status_date
            .unwrap_or_else(|| chrono::Local::now().date_naive());
        let query = self.search.trim().to_lowercase();
        let fields: Vec<_> = if query.is_empty() {
            Vec::new()
        } else {
            plan.custom_fields_for(FieldScope::Task)
                .map(|(id, _)| id)
                .collect()
        };
        plan.tasks
            .iter()
            .zip(&schedule.rows)
            .enumerate()
            .map(|(index, (task, timing))| {
                let matches = match self.filter {
                    Filter::All => true,
                    Filter::Critical => GanttFilter::Critical.matches(plan, index, timing, date),
                    Filter::Overdue => GanttFilter::Overdue.matches(plan, index, timing, date),
                    Filter::Unassigned => {
                        GanttFilter::Unassigned.matches(plan, index, timing, date)
                    }
                    Filter::Milestones => timing.milestone,
                    Filter::NotStarted => timing.percent_complete == 0,
                    Filter::InProgress => {
                        timing.percent_complete > 0 && timing.percent_complete < 100
                    }
                    Filter::Complete => timing.percent_complete >= 100,
                };
                matches && crate::views::task_matches_search(plan, schedule, task, &query, &fields)
            })
            .collect()
    }
}

fn track_bounds(tracks: &[f32], required: &[f32], gap: f32, origin: f32) -> Vec<f32> {
    let mut bounds = Vec::with_capacity(tracks.len() + 1);
    let mut start = origin;
    bounds.push(start);
    for (index, (&length, &space)) in tracks.iter().zip(required).enumerate() {
        start += length;
        start += if index + 1 == tracks.len() {
            space
        } else {
            space.max(gap)
        };
        bounds.push(start);
    }
    bounds
}

fn align_card(start: f32, available: f32, content: f32, alignment: NetworkAlignment) -> (f32, f32) {
    let content = content.min(available);
    let spare = available - content;
    match alignment {
        NetworkAlignment::Fill => (start, available),
        NetworkAlignment::Start => (start, content),
        NetworkAlignment::Center => (start + spare * 0.5, content),
        NetworkAlignment::End => (start + spare, content),
    }
}

fn content_size(
    plan: &Plan,
    schedule: &Schedule,
    config: &NetworkLayout,
    index: usize,
    template: Option<&NetworkCardTemplate>,
) -> [f32; 2] {
    let task = &plan.tasks[index];
    let timing = &schedule.rows[index];
    if config.ids_only {
        return [text_extent(&task.id.to_string(), 14.0) + 34.0, 42.0];
    }
    let summary = plan.is_summary(index);
    let title = text_extent(&task.name, 16.0) + if summary { 46.0 } else { 24.0 };
    if let Some(template) = template {
        let fields = template
            .fields
            .iter()
            .map(|&field| {
                if field == NetworkCardField::Predecessors && task.predecessors.len() > 12 {
                    return 420.0;
                }
                let text = template.field_text(field, plan, schedule, index);
                30.0 + template.column_count() as f32 * text_extent(&text, 11.0)
            })
            .fold(0.0, f32::max);
        [
            title.max(fields).clamp(120.0, 420.0),
            template.content_height(),
        ]
    } else {
        let locale = plan.localisation;
        let date = locale.short_date(timing.start.date);
        let detail = if timing.start.date == timing.finish.date {
            format!(
                "{date} {}–{}",
                locale.time(timing.start.time),
                locale.time(timing.finish.time)
            )
        } else {
            format!("{date} – {}", locale.short_date(timing.finish.date))
        };
        let footer = text_extent(&detail, 12.0) + 76.0;
        [title.max(footer).clamp(172.0, 420.0), 88.0]
    }
}

fn text_extent(text: &str, size: f32) -> f32 {
    // Keep layout deterministic in the desktop and the headless exporter.
    text.chars()
        .take(160)
        .map(|ch| match ch {
            '\u{0300}'..='\u{036f}' => 0.0,
            ' ' | 'i' | 'l' | 'I' | '.' | ',' | ':' | '!' => 0.33,
            'W' | 'M' | 'w' | 'm' => 0.93,
            ch if ch.len_utf8() >= 3 => 1.0,
            _ => 0.62,
        })
        .sum::<f32>()
        * size
}

/// Route a dependency between two visible cards. Grid spacing keeps automatic links
/// in the gaps between columns; free placement connects the nearest facing sides.
pub fn network_link_route(
    from: NetworkRect,
    to: NetworkRect,
    straight: bool,
    grid_spacing: Option<[f32; 2]>,
) -> Vec<[f32; 2]> {
    let [sx, sy] = from.center();
    let [tx, ty] = to.center();
    let direction = [tx - sx, ty - sy];
    let intersects =
        from.x < to.right() && to.x < from.right() && from.y < to.bottom() && to.y < from.bottom();
    if direction == [0.0; 2] || grid_spacing.is_none() && intersects {
        return Vec::new();
    }
    if straight {
        return vec![
            card_edge(from, direction),
            card_edge(to, [-direction[0], -direction[1]]),
        ];
    }
    if let Some(spacing) = grid_spacing {
        return grid_link_route(from, to, from, to, spacing);
    }
    if from.right() <= to.x || to.right() <= from.x {
        let side = direction[0].signum();
        let start = card_edge(from, [side, 0.0]);
        let end = card_edge(to, [-side, 0.0]);
        let elbow = (start[0] + end[0]) * 0.5;
        vec![start, [elbow, start[1]], [elbow, end[1]], end]
    } else {
        let side = direction[1].signum();
        let start = card_edge(from, [0.0, side]);
        let end = card_edge(to, [0.0, -side]);
        let elbow = (start[1] + end[1]) * 0.5;
        vec![start, [start[0], elbow], [end[0], elbow], end]
    }
}

fn grid_link_route(
    from: NetworkRect,
    to: NetworkRect,
    source_slot: NetworkRect,
    target_slot: NetworkRect,
    [column_gap, row_gap]: [f32; 2],
) -> Vec<[f32; 2]> {
    let sy = from.center()[1];
    let ty = to.center()[1];
    let start = [from.right(), sy];
    let end = [to.x, ty];
    let gap = target_slot.x - source_slot.right();
    if gap > 0.0 && gap <= column_gap * 1.5 {
        if sy == ty {
            return vec![start, end];
        }
        let middle = (source_slot.right() + target_slot.x) * 0.5;
        return vec![start, [middle, sy], [middle, ty], end];
    }
    let lane = source_slot.bottom() + row_gap * 0.5;
    let exit = source_slot.right() + column_gap * 0.33;
    let enter = target_slot.x - column_gap * 0.33;
    vec![
        start,
        [exit, sy],
        [exit, lane],
        [enter, lane],
        [enter, ty],
        end,
    ]
}

/// Connect the ends of an edited route to the facing edges of the cards.
pub fn network_manual_route(
    from: NetworkRect,
    to: NetworkRect,
    corners: &[[f32; 2]],
) -> Vec<[f32; 2]> {
    let (Some(&first), Some(&last)) = (corners.first(), corners.last()) else {
        return Vec::new();
    };
    let toward = |card: NetworkRect, point: [f32; 2]| {
        let center = card.center();
        let [dx, dy] = [point[0] - center[0], point[1] - center[1]];
        if dx.abs() * card.height >= dy.abs() * card.width {
            [dx.signum(), 0.0]
        } else {
            [0.0, dy.signum()]
        }
    };
    let mut path = Vec::with_capacity(corners.len() + 2);
    path.push(card_edge(from, toward(from, first)));
    path.extend_from_slice(corners);
    path.push(card_edge(to, toward(to, last)));
    path
}

/// Sample the quadratic arcs at a bend. The adjacent runs stay straight, with
/// the curve tangent to both runs and trimmed to fit short segments.
pub fn network_rounded_route(path: &[[f32; 2]], radius: f32) -> Vec<[f32; 2]> {
    let mut points = path.to_vec();
    points.dedup();
    let Some(&first) = points.first() else {
        return points;
    };
    let mut rounded = vec![first];
    for [a, b, c] in points.array_windows() {
        let incoming = [a[0] - b[0], a[1] - b[1]];
        let outgoing = [c[0] - b[0], c[1] - b[1]];
        let len_in = incoming[0].hypot(incoming[1]);
        let len_out = outgoing[0].hypot(outgoing[1]);
        let cross = incoming[0] * outgoing[1] - incoming[1] * outgoing[0];
        if cross.abs() <= f32::EPSILON * len_in * len_out {
            rounded.push(*b);
            continue;
        }
        let trim = radius.min(len_in * 0.45).min(len_out * 0.45);
        let at = |delta: [f32; 2], len: f32| {
            [b[0] + delta[0] * trim / len, b[1] + delta[1] * trim / len]
        };
        let start = at(incoming, len_in);
        let end = at(outgoing, len_out);
        rounded.push(start);
        for step in 1..=6 {
            let t = step as f32 / 6.0;
            let s = 1.0 - t;
            rounded.push(std::array::from_fn(|axis| {
                s * s * start[axis] + 2.0 * s * t * b[axis] + t * t * end[axis]
            }));
        }
    }
    if points.len() > 1
        && let Some(&last) = points.last()
    {
        rounded.push(last);
    }
    rounded
}

fn card_edge(card: NetworkRect, toward: [f32; 2]) -> [f32; 2] {
    if toward == [0.0; 2] {
        return [card.right(), card.center()[1]];
    }
    let scale = (card.width / toward[0].abs()).min(card.height / toward[1].abs()) * 0.5;
    let center = card.center();
    [center[0] + toward[0] * scale, center[1] + toward[1] * scale]
}

pub(super) struct Outline {
    pub ranks: Vec<Option<usize>>,
    pub representative: Vec<Option<usize>>,
    pub group: Vec<Option<usize>>,
}

impl Outline {
    pub fn new(plan: &Plan, schedule: &Schedule, layout: &NetworkLayout) -> Self {
        let count = plan.tasks.len();
        let mut parents = vec![None; count];
        let mut ancestors = Vec::<usize>::new();
        let mut ranks: Vec<_> = schedule
            .rows
            .iter()
            .map(|row| row.dependency_rank)
            .collect();
        let mut minimum = ranks.clone();
        let mut group = vec![None; count];
        for (index, task) in plan.tasks.iter().enumerate() {
            ancestors.truncate(task.depth);
            parents[index] = ancestors.last().copied();
            if layout.show_summaries && layout.group_summaries {
                group[index] = ancestors
                    .first()
                    .copied()
                    .or_else(|| plan.is_summary(index).then_some(index));
            }
            ancestors.push(index);
        }

        for index in (0..count).rev() {
            if plan.is_summary(index) {
                if layout.show_summaries && schedule.rows[index].scheduled {
                    ranks[index] = ranks[index].or(minimum[index]);
                } else {
                    ranks[index] = None;
                }
            }
            if let Some(parent) = parents[index] {
                minimum[parent] = match (minimum[parent], minimum[index]) {
                    (Some(left), Some(right)) => Some(left.min(right)),
                    (left, right) => left.or(right),
                };
            }
        }

        let mut representative = vec![None; count];
        let mut collapsed = vec![None; count];
        for (index, task) in plan.tasks.iter().enumerate() {
            let hidden_by = parents[index].and_then(|parent| collapsed[parent]);
            representative[index] = hidden_by.or_else(|| ranks[index].map(|_| index));
            collapsed[index] = hidden_by.or_else(|| {
                (layout.show_summaries
                    && plan.is_summary(index)
                    && ranks[index].is_some()
                    && layout.collapsed_summaries.contains(&task.id))
                .then_some(index)
            });
        }
        Self {
            ranks,
            representative,
            group,
        }
    }

    fn keep_matches(&mut self, matches: &[bool]) {
        let mut visible = vec![false; self.representative.len()];
        for (&matched, &representative) in matches.iter().zip(&self.representative) {
            if matched && let Some(index) = representative {
                visible[index] = true;
            }
        }
        for representative in &mut self.representative {
            *representative = representative.filter(|&index| visible[index]);
        }
    }
}
