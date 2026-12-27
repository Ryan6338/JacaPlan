mod usage;

use crate::{App, menu, resources::money, theme::Palette};
use chrono::NaiveDate;
use eframe::egui::{self, Align2, Color32, FontId, RichText, Sense, Stroke, Ui, pos2, vec2};
use jacaplan_core::{FULL_UNITS, Plan, ResourceId, ResourcePeriod, ResourceUsagePeriod};
use std::collections::BTreeSet;

pub(super) struct ResourceGraph {
    usage: usage::UsageCache,
    resources: Option<BTreeSet<ResourceId>>,
    initialized: bool,
    pub(super) period: ResourcePeriod,
    pub(super) metric: Metric,
    first: Option<NaiveDate>,
    date_input: String,
    date_error: bool,
    selected: Option<NaiveDate>,
}

impl Default for ResourceGraph {
    fn default() -> Self {
        Self {
            usage: usage::UsageCache::default(),
            resources: None,
            initialized: false,
            period: ResourcePeriod::Day,
            metric: Metric::Peak,
            first: None,
            date_input: String::new(),
            date_error: false,
            selected: None,
        }
    }
}

impl ResourceGraph {
    pub(super) fn focus_resource(&mut self, resource: Option<ResourceId>) {
        if !self.initialized
            && let Some(resource) = resource
        {
            self.resources = Some(BTreeSet::from([resource]));
        }
        self.initialized = true;
    }

    fn change_date(&mut self, first: NaiveDate) {
        self.first = Some(first);
        self.date_input = first.to_string();
        self.date_error = false;
        self.selected = None;
    }

    fn page_size(&self) -> u32 {
        match self.period {
            ResourcePeriod::Day => 14,
            ResourcePeriod::Week | ResourcePeriod::Month => 12,
        }
    }

    fn resources(&self, plan: &Plan) -> BTreeSet<ResourceId> {
        match &self.resources {
            Some(selected) => selected
                .iter()
                .copied()
                .filter(|id| plan.resources.pool.contains_key(id))
                .collect(),
            None => plan.resources.pool.keys().copied().collect(),
        }
    }

    fn scope(&mut self, ui: &mut Ui, plan: &Plan) -> BTreeSet<ResourceId> {
        let mut selected = self.resources(plan);
        let label = match selected.len() {
            0 => "Choose resources".into(),
            1 => plan.resources.pool[selected.first().unwrap()].name.clone(),
            _ if self.resources.is_none() => "All resources".into(),
            count => format!("{count} resources"),
        };
        menu::dropdown(ui, &label, 240.0, true, |ui| {
            if menu::item(ui, "All resources").clicked() {
                self.resources = None;
                selected = self.resources(plan);
                ui.close();
            }
            if menu::item(ui, "Clear selection").clicked() {
                selected.clear();
                self.resources = Some(selected.clone());
            }
            menu::divider(ui);
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .show(ui, |ui| {
                    for (&id, resource) in &plan.resources.pool {
                        let mut show = selected.contains(&id);
                        if menu::check(ui, &mut show, &format!("{}  ·  #{}", resource.name, id))
                            .changed()
                        {
                            if show {
                                selected.insert(id);
                            } else {
                                selected.remove(&id);
                            }
                            self.resources = Some(selected.clone());
                        }
                    }
                });
        });
        selected
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Metric {
    Peak,
    UnitAvailability,
    PercentAllocation,
    Work,
    ActualWork,
    Overtime,
    Excess,
    WorkAvailability,
    RemainingAvailability,
    CumulativeWork,
    Cost,
    ActualCost,
    CumulativeCost,
}

impl Metric {
    const ALL: [(Metric, &'static str); 13] = [
        (Self::Peak, "Peak units"),
        (Self::UnitAvailability, "Unit availability"),
        (Self::PercentAllocation, "Percent allocation"),
        (Self::Work, "Work"),
        (Self::ActualWork, "Actual work"),
        (Self::Overtime, "Overtime work"),
        (Self::Excess, "Overallocation"),
        (Self::WorkAvailability, "Work availability"),
        (Self::RemainingAvailability, "Remaining availability"),
        (Self::CumulativeWork, "Cumulative work"),
        (Self::Cost, "Cost"),
        (Self::ActualCost, "Actual cost"),
        (Self::CumulativeCost, "Cumulative cost"),
    ];

    pub(super) fn label(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|&&(metric, _)| metric == self)
            .unwrap()
            .1
    }

    fn value(self, row: &ResourceUsagePeriod) -> Option<f64> {
        let by_units = |units| units as f64 * 100.0 / f64::from(FULL_UNITS);
        let hours = |minutes| minutes as f64 / 60.0;
        let capacity = |amount| hours(amount) / f64::from(FULL_UNITS);
        Some(match self {
            Self::Peak => by_units(row.peak_units),
            Self::UnitAvailability => by_units(row.available_units),
            Self::PercentAllocation => return row.percent_allocation(),
            Self::Work => hours(row.work_minutes),
            Self::ActualWork => hours(row.actual_work_minutes),
            Self::Overtime => hours(row.overtime_minutes),
            Self::Excess => capacity(row.excess),
            Self::WorkAvailability => capacity(row.capacity),
            Self::RemainingAvailability => capacity(row.remaining_capacity),
            Self::CumulativeWork => hours(row.cumulative_work_minutes),
            Self::Cost => row.cost_cents as f64 / 100.0,
            Self::ActualCost => row.actual_cost_cents as f64 / 100.0,
            Self::CumulativeCost => row.cumulative_cost_cents as f64 / 100.0,
        })
    }

    fn reference(self, row: &ResourceUsagePeriod) -> Option<f64> {
        match self {
            Self::Peak => Self::UnitAvailability.value(row),
            Self::Work => Self::WorkAvailability.value(row),
            Self::PercentAllocation => (row.capacity > 0).then_some(100.0),
            _ => None,
        }
    }

    fn cumulative(self) -> bool {
        matches!(self, Self::CumulativeWork | Self::CumulativeCost)
    }

    fn units(self) -> &'static str {
        match self {
            Self::Peak | Self::UnitAvailability | Self::PercentAllocation => "%",
            Self::Cost | Self::ActualCost | Self::CumulativeCost => "",
            _ => " h",
        }
    }

    fn text(self, value: Option<f64>, currency: &str) -> String {
        let Some(value) = value else {
            return "—".into();
        };
        if matches!(self, Self::Cost | Self::ActualCost | Self::CumulativeCost) {
            return money((value * 100.0).round() as u128, currency);
        }
        let digits = if (value - value.round()).abs() < 0.001 {
            0
        } else {
            2
        };
        format!("{value:.digits$}{}", self.units())
    }

    fn cents(self, row: &ResourceUsagePeriod) -> Option<u128> {
        match self {
            Self::Cost => Some(row.cost_cents),
            Self::ActualCost => Some(row.actual_cost_cents),
            Self::CumulativeCost => Some(row.cumulative_cost_cents),
            _ => None,
        }
    }

    fn detail(self, row: &ResourceUsagePeriod, currency: &str) -> String {
        self.cents(row).map_or_else(
            || self.text(self.value(row), currency),
            |cents| money(cents, currency),
        )
    }

    fn clipboard_value(self, row: &ResourceUsagePeriod) -> String {
        if let Some(cents) = self.cents(row) {
            jacaplan_core::display_minor_units(cents).to_string()
        } else {
            self.value(row)
                .map(|value| value.to_string())
                .unwrap_or_default()
        }
    }
}

impl App {
    pub(super) fn resource_graph(&mut self, ui: &mut Ui) {
        let plan = self.session.plan();
        let schedule = self.session.schedule();
        let graph = &mut self.resource_view.graph;
        let project_start = schedule.start.map_or(plan.start, |point| point.date);
        let mut first = graph
            .period
            .start(graph.first.unwrap_or(project_start))
            .unwrap_or(project_start);
        let period = graph.period;
        let ids = ui
            .horizontal_wrapped(|ui| {
                let ids = graph.scope(ui, plan);
                menu::combo("resource-graph-metric")
                    .selected_text(graph.metric.label())
                    .show_ui(ui, |ui| {
                        for (metric, label) in Metric::ALL {
                            ui.selectable_value(&mut graph.metric, metric, label);
                        }
                    });
                for (period, label) in [
                    (ResourcePeriod::Day, "Days"),
                    (ResourcePeriod::Week, "Weeks"),
                    (ResourcePeriod::Month, "Months"),
                ] {
                    if menu::toggle(ui, label, graph.period == period).clicked() {
                        graph.period = period;
                    }
                }
                ids
            })
            .inner;
        if graph.period != period {
            first = graph.period.start(first).unwrap_or(first);
            graph.change_date(first);
        }
        if graph.date_input.is_empty() {
            graph.date_input = first.to_string();
        }
        let span = graph.page_size();
        let adjacent = |future| {
            if future {
                graph.period.advance(first, span)
            } else {
                graph.period.retreat(first, span)
            }
        };
        let previous = adjacent(false);
        let next = adjacent(true);
        ui.horizontal_wrapped(|ui| {
            if menu::command(ui, "‹ Previous", previous.is_some()).clicked()
                && let Some(at) = previous
            {
                graph.change_date(at);
            }
            if menu::command(ui, "Next ›", next.is_some()).clicked()
                && let Some(at) = next
            {
                graph.change_date(at);
            }
            if menu::command(ui, "Project start", true).clicked() {
                graph.change_date(graph.period.start(project_start).unwrap_or(project_start));
            }
            let date = ui.add(
                egui::TextEdit::singleline(&mut graph.date_input)
                    .vertical_align(egui::Align::Center)
                    .desired_width(115.0)
                    .hint_text("YYYY-MM-DD"),
            );
            if menu::command(ui, "Go to date", true).clicked()
                || (date.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)))
            {
                if let Some(target) = crate::locale::project_date(&graph.date_input)
                    && let Some(target) = graph.period.start(target)
                    && (1..=9999).contains(&chrono::Datelike::year(&target))
                {
                    graph.change_date(target);
                } else {
                    graph.date_error = true;
                }
            }
            if graph.date_error {
                ui.colored_label(Palette::ui(ui).critical_text, "Use YYYY-MM-DD.");
            }
        });
        first = graph
            .period
            .start(graph.first.unwrap_or(project_start))
            .unwrap_or(first);
        if ids.is_empty() {
            ui.label(if plan.resources.pool.is_empty() {
                "Add resources in Resource sheet to see their workload."
            } else {
                "Choose at least one resource."
            });
            return;
        }
        let Some(last) = graph
            .period
            .advance(first, span)
            .and_then(|end| end.pred_opt())
        else {
            ui.label("The chart extends past the supported date range.");
            return;
        };
        let periods = match graph
            .usage
            .periods(&self.session, ids, first..=last, graph.period)
        {
            Ok(periods) => periods,
            Err(error) => {
                ui.colored_label(Palette::ui(ui).critical_text, error.to_string());
                return;
            }
        };
        let currency = &plan.resources.currency;
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!(
                    "{} – {}",
                    crate::locale::get().date(first),
                    crate::locale::get().date(last)
                ))
                .strong(),
            );
            if menu::command(ui, "Copy data", true).clicked() {
                let metric = graph.metric;
                let units = match metric.units() {
                    "%" => "%",
                    " h" => "hours",
                    _ => currency,
                };
                let mut table = format!("Start\tFinish\t{} ({units})\n", metric.label());
                for row in periods {
                    table.push_str(&format!(
                        "{}\t{}\t{}\n",
                        row.from,
                        row.through,
                        metric.clipboard_value(row)
                    ));
                }
                ui.ctx().copy_text(table);
            }
        });
        graph
            .metric
            .plot(ui, periods, currency, graph.period, &mut graph.selected);
    }
}

impl Metric {
    fn plot(
        self,
        ui: &mut Ui,
        periods: &[ResourceUsagePeriod],
        currency: &str,
        period: ResourcePeriod,
        selected: &mut Option<NaiveDate>,
    ) {
        let metric = self;
        let p = Palette::ui(ui);
        let (area, _) = ui.allocate_exact_size(
            vec2(
                ui.available_width(),
                (ui.available_height() - 74.0).max(128.0),
            ),
            Sense::hover(),
        );
        let painter = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
        painter.rect_filled(area, 8, p.panel);
        let field =
            egui::Rect::from_min_max(area.min + vec2(103.0, 16.0), area.max - vec2(12.0, 38.0));
        let values = periods
            .iter()
            .map(|row| metric.value(row))
            .collect::<Vec<_>>();
        let references = periods
            .iter()
            .map(|row| metric.reference(row))
            .collect::<Vec<_>>();
        let maximum = values
            .iter()
            .chain(&references)
            .flatten()
            .copied()
            .fold(0.0, f64::max);
        let top = graph_ceiling(maximum);
        let y = |value: f64| field.bottom() - (value / top) as f32 * field.height();
        for tick in 0..=4 {
            let value = top * f64::from(tick) / 4.0;
            let height = y(value);
            painter.hline(field.x_range(), height, Stroke::new(1.0_f32, p.line));
            painter.text(
                pos2(field.left() - 9.0, height),
                Align2::RIGHT_CENTER,
                metric.text(Some(value), currency),
                FontId::proportional(11.0),
                p.muted,
            );
        }
        let step = field.width() / periods.len() as f32;
        let mut line = Vec::new();
        let mut show_reference = false;
        for (index, row) in periods.iter().enumerate() {
            let left = field.left() + step * index as f32;
            let right = left + step;
            let center = (left + right) * 0.5;
            let column =
                egui::Rect::from_min_max(pos2(left, field.top()), pos2(right, field.bottom()));
            let response = ui.interact(
                column,
                ui.make_persistent_id(("resource-graph-period", row.from)),
                Sense::click(),
            );
            if response.clicked() {
                *selected = Some(row.from);
            }
            if response.hovered() || *selected == Some(row.from) {
                painter.rect_filled(column, 0, p.hover);
            }
            let color = if row.excess > 0 {
                p.critical
            } else {
                p.task_bar
            };
            if let Some(value) = values[index] {
                if metric.cumulative() {
                    line.push(pos2(center, y(value)));
                } else if value > 0.0 {
                    painter.rect_filled(
                        egui::Rect::from_min_max(
                            pos2(center - step * 0.29, y(value)),
                            pos2(center + step * 0.29, field.bottom()),
                        ),
                        3,
                        color,
                    );
                }
            } else {
                painter.text(
                    pos2(center, field.bottom() - 11.0),
                    Align2::CENTER_CENTER,
                    "—",
                    FontId::proportional(11.0),
                    p.muted,
                );
            }
            if let Some(reference) = references[index] {
                show_reference = true;
                painter.line_segment(
                    [
                        pos2(left + step * 0.12, y(reference)),
                        pos2(right - step * 0.12, y(reference)),
                    ],
                    Stroke::new(1.5_f32, p.status_date),
                );
            }
            let label = if period == ResourcePeriod::Month {
                row.from.format("%b %y").to_string()
            } else {
                crate::locale::get().short_date(row.from)
            };
            painter.text(
                pos2(center, field.bottom() + 9.0),
                Align2::CENTER_TOP,
                label,
                FontId::proportional(10.0),
                p.muted,
            );
            response.on_hover_text(period_summary(row, metric, currency));
        }
        if line.len() > 1 {
            painter.add(egui::Shape::line(
                line.clone(),
                Stroke::new(2.5_f32, p.task_bar),
            ));
        }
        for point in line {
            painter.circle_filled(point, 3.5, p.task_bar);
        }
        ui.horizontal_wrapped(|ui| {
            mark(ui, metric.label(), p.task_bar);
            if show_reference {
                mark(ui, "Capacity", p.status_date);
            }
            if periods.iter().any(|row| row.excess > 0) && !metric.cumulative() {
                mark(ui, "Overallocated period", p.critical);
            }
        });
        if let Some(row) = periods.iter().find(|row| *selected == Some(row.from)) {
            ui.label(period_summary(row, metric, currency));
        }
    }
}

fn graph_ceiling(maximum: f64) -> f64 {
    if maximum == 0.0 {
        return 1.0;
    }
    let magnitude = 10.0_f64.powf((maximum / 4.0).log10().floor());
    let step = [1.0, 2.0, 2.5, 5.0, 10.0]
        .into_iter()
        .find(|factor| maximum <= factor * magnitude * 4.0)
        .unwrap_or(10.0);
    step * magnitude * 4.0
}

fn period_summary(row: &ResourceUsagePeriod, metric: Metric, currency: &str) -> String {
    let date = if row.from == row.through {
        crate::locale::get().date(row.from)
    } else {
        format!(
            "{} – {}",
            crate::locale::get().date(row.from),
            crate::locale::get().date(row.through)
        )
    };
    format!(
        "{date}   ·   {} {}   ·   {} work   ·   {} available   ·   {} overallocated",
        metric.detail(row, currency),
        metric.label().to_lowercase(),
        Metric::Work.detail(row, currency),
        Metric::WorkAvailability.detail(row, currency),
        Metric::Excess.detail(row, currency),
    )
}

fn mark(ui: &mut Ui, label: &str, color: Color32) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
        ui.painter().rect_filled(rect, 2, color);
        ui.label(RichText::new(label).size(11.0).weak());
    });
}

#[cfg(test)]
mod tests {
    use super::{usage::UsageCache, *};
    use jacaplan_core::{Command, Resource, ResourceKind, Session};

    #[test]
    fn cached_usage_tracks_query_inputs_and_session_edits() {
        let start = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
        let end = start.succ_opt().unwrap();
        let dates = start..=end;
        let id = ResourceId(1);
        let mut plan = Plan::new("Capacity", start);
        let mut worker = Resource::new(id, "Technician", ResourceKind::Work);
        plan.resources.next_id = 2;
        plan.resources.pool.insert(id, worker.clone());
        let mut session = Session::new(plan).unwrap();
        let mut cache = UsageCache::default();
        let ids = BTreeSet::from([id]);
        let daily = |cache: &mut UsageCache, session: &Session| {
            let rows = cache
                .periods(session, ids.clone(), dates.clone(), ResourcePeriod::Day)
                .unwrap();
            (rows.as_ptr(), rows[0].capacity)
        };
        let (allocation, capacity) = daily(&mut cache, &session);
        assert_eq!(daily(&mut cache, &session), (allocation, capacity));
        assert!(capacity > 0);
        assert_eq!(
            cache
                .periods(&session, ids.clone(), dates.clone(), ResourcePeriod::Week)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            cache
                .periods(&session, ids.clone(), end..=end, ResourcePeriod::Day)
                .unwrap()[0]
                .from,
            end
        );
        assert_eq!(
            cache
                .periods(
                    &session,
                    BTreeSet::new(),
                    dates.clone(),
                    ResourcePeriod::Day
                )
                .unwrap()[0]
                .capacity,
            0
        );
        assert_eq!(daily(&mut cache, &session).1, capacity);
        worker.max_units /= 2;
        session.execute(Command::SaveResource(worker)).unwrap();
        assert_eq!(daily(&mut cache, &session).1, capacity / 2);
        session.execute(Command::Undo).unwrap();
        assert_eq!(daily(&mut cache, &session).1, capacity);
    }
}
