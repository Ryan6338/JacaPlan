use crate::{App, menu, theme::Palette};
use chrono::{Datelike, Days, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta};
use eframe::egui::{
    self, Align2, CursorIcon, FontId, Id, Key, Modifiers, Pos2, Rect, Response, RichText, Sense,
    Stroke, StrokeKind, Ui, pos2, vec2,
};
use jacaplan_core::{
    Command, Plan, ResourceId, ResourceKind, Schedule, TaskId, TaskMode, server_api::PresenceTarget,
};
use std::collections::{BTreeMap, BTreeSet};

const CARD_HEIGHT: f32 = 27.0;
const DAY: f32 = 1440.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct CardId {
    task: TaskId,
    resource: Option<ResourceId>,
}

#[derive(Clone, Copy)]
struct Booking<'a> {
    id: CardId,
    name: &'a str,
    mode: TaskMode,
    span: Option<(NaiveDateTime, NaiveDateTime)>,
    actual_to: Option<NaiveDateTime>,
    remaining_from: Option<NaiveDateTime>,
    completed: bool,
    posted: bool,
}

impl Booking<'_> {
    fn origin(self) -> Option<NaiveDateTime> {
        self.remaining_from
            .or_else(|| self.span.map(|(start, _)| start))
    }
}

#[derive(Clone, Copy)]
struct Drag {
    card: CardId,
    origin: Option<NaiveDateTime>,
    minute_offset: i64,
    press_x: f32,
}

#[derive(Clone, Copy)]
struct DropTarget {
    resource: Option<ResourceId>,
    start: Option<NaiveDateTime>,
}

enum Action {
    Select(CardId),
    Inspect(TaskId),
    Resource(ResourceId),
    Move(CardId, DropTarget),
    Active(TaskId, bool),
    Mode(TaskId, bool),
}

pub(super) struct TeamPlanner {
    date: Option<NaiveDate>,
    pub(super) days: i64,
    drag: Option<Drag>,
    picked: Option<CardId>,
    previous_click: Option<(Id, f64)>,
    frame_click: Option<(Id, f64)>,
    pub(super) prevent_overallocations: bool,
    scroll_tick: f64,
}

impl Default for TeamPlanner {
    fn default() -> Self {
        Self {
            date: None,
            days: 14,
            drag: None,
            picked: None,
            previous_click: None,
            frame_click: None,
            prevent_overallocations: false,
            scroll_tick: 0.0,
        }
    }
}

impl TeamPlanner {
    pub(super) fn clear_click_history(&mut self) {
        self.previous_click = None;
        self.frame_click = None;
    }

    fn double_clicked(&mut self, response: &Response) -> bool {
        if !response.clicked_by(egui::PointerButton::Primary) {
            return false;
        }
        let time = response.ctx.input(|input| input.time);
        let delay = response
            .ctx
            .options(|options| options.input_options.max_double_click_delay);
        self.frame_click = Some((response.id, time));
        self.previous_click
            .is_some_and(|(id, previous_time)| id == response.id && time - previous_time < delay)
    }

    fn date(&self, plan: &Plan, schedule: &Schedule) -> NaiveDate {
        self.date
            .or_else(|| schedule.start.map(|point| point.date))
            .unwrap_or(plan.start)
    }

    fn shift(&mut self, origin: NaiveDate, days: i64) {
        if let Some(date) = origin
            .checked_add_signed(TimeDelta::days(days))
            .filter(|date| (1..=9999).contains(&date.year()))
        {
            self.date = Some(date);
        }
    }

    pub(super) fn presence_target(&self, selected: Option<TaskId>) -> Option<PresenceTarget> {
        let card = self
            .drag
            .map(|drag| drag.card)
            .or_else(|| self.picked.filter(|picked| Some(picked.task) == selected));
        if let Some(card) = card {
            Some(PresenceTarget::Booking {
                task: card.task,
                resource: card.resource,
            })
        } else {
            selected.map(|task| PresenceTarget::Task { task, column: None })
        }
    }

    pub(super) fn dragging_task(&self) -> Option<TaskId> {
        self.drag.map(|drag| drag.card.task)
    }

    pub(super) fn cancel_drag(&mut self) -> bool {
        self.drag.take().is_some()
    }
}

#[derive(Clone, Copy)]
struct Timeline {
    chart: Rect,
    origin: NaiveDateTime,
    days: i64,
}

impl Timeline {
    fn day_width(self) -> f32 {
        self.chart.width() / self.days as f32
    }

    fn x(self, at: NaiveDateTime) -> f32 {
        self.chart.left() + (at - self.origin).num_minutes() as f32 * self.day_width() / DAY
    }

    fn at(self, x: f32) -> Option<NaiveDateTime> {
        let minutes = ((x - self.chart.left()) / self.day_width() * DAY / 15.0).round() as i64 * 15;
        self.origin.checked_add_signed(TimeDelta::minutes(minutes))
    }

    fn end(self) -> NaiveDateTime {
        self.origin
            .checked_add_signed(TimeDelta::days(self.days))
            .unwrap_or(NaiveDateTime::MAX)
    }

    fn intersects(self, (start, finish): (NaiveDateTime, NaiveDateTime)) -> bool {
        start < self.end() && finish >= self.origin
    }
}

fn bookings<'a>(
    plan: &'a Plan,
    schedule: &Schedule,
) -> BTreeMap<Option<ResourceId>, Vec<Booking<'a>>> {
    let mut result: BTreeMap<_, Vec<_>> = plan
        .resources
        .pool
        .iter()
        .filter(|(_, resource)| resource.kind == ResourceKind::Work && !resource.budget)
        .map(|(&id, _)| (Some(id), Vec::new()))
        .chain([(None, Vec::new())])
        .collect();
    let assignment_rows: BTreeMap<_, _> = schedule
        .resources
        .assignments
        .iter()
        .filter(|(id, _)| result.contains_key(&Some(**id)))
        .flat_map(|(&id, assignments)| assignments.iter().map(move |row| ((row.task, id), row)))
        .collect();
    for (index, task) in plan.tasks.iter().enumerate() {
        let timing = &schedule.rows[index];
        if !timing.active || plan.is_summary(index) {
            continue;
        }
        let work = plan
            .resources
            .tasks
            .get(&task.id)
            .into_iter()
            .flat_map(|settings| settings.work_resources())
            .map(|(id, _)| id);
        let booking = |resource: Option<ResourceId>| {
            let row = resource.and_then(|id| assignment_rows.get(&(task.id, id)).copied());
            let span = if resource.is_some() {
                row.map(|row| (row.start.datetime(), row.finish.datetime()))
            } else {
                timing
                    .scheduled
                    .then(|| (timing.start.datetime(), timing.finish.datetime()))
            };
            Booking {
                id: CardId {
                    task: task.id,
                    resource,
                },
                name: &task.name,
                mode: timing.mode,
                completed: timing.percent_complete == 100 || row.is_some_and(|row| row.completed),
                posted: row
                    .is_some_and(|row| !row.actual_work.is_zero() || row.actual_start.is_some()),
                actual_to: row
                    .and_then(|row| {
                        row.actual_finish
                            .or(row.actual_stop)
                            .map(|point| point.datetime())
                    })
                    .or_else(|| {
                        (resource.is_none())
                            .then(|| timing.progress_edge())
                            .flatten()
                    }),
                remaining_from: timing.actual_start.and_then(|_| {
                    row.and_then(|row| {
                        row.remaining_work_segments
                            .first()
                            .map(|(start, _, _)| start.datetime())
                    })
                }),
                span,
            }
        };
        let mut assigned = false;
        for resource in work {
            result
                .get_mut(&Some(resource))
                .expect("work resource exists")
                .push(booking(Some(resource)));
            assigned = true;
        }
        if !assigned {
            result.get_mut(&None).unwrap().push(booking(None));
        }
    }
    result
}

fn lanes<'a>(rows: &[Booking<'a>], timeline: Timeline) -> (usize, Vec<(Booking<'a>, usize)>) {
    let mut ordered: Vec<_> = rows
        .iter()
        .copied()
        .filter(|row| row.span.is_some_and(|span| timeline.intersects(span)))
        .collect();
    ordered.sort_by_key(|row| (row.span, row.id.task));
    let mut endings = BTreeSet::new();
    let mut count = 0;
    let mut placed = Vec::with_capacity(ordered.len());
    for card in ordered {
        let (start, finish) = card.span.unwrap();
        let lane =
            if let Some(&(until, lane)) = endings.first().filter(|(until, _)| *until <= start) {
                endings.remove(&(until, lane));
                lane
            } else {
                let lane = count;
                count += 1;
                lane
            };
        endings.insert((finish.max(start + TimeDelta::minutes(15)), lane));
        placed.push((card, lane));
    }
    (count, placed)
}

impl App {
    pub(super) fn team_tools(&mut self, ui: &mut Ui) {
        let plan = self.session.plan();
        let date = self.team_planner.date(plan, self.session.schedule());
        let days = self.team_planner.days;
        for (label, shift) in [("‹ Earlier", -days), ("Later ›", days)] {
            if menu::command(ui, label, true).clicked() {
                self.team_planner.shift(date, shift);
            }
        }
        if menu::command(ui, "Project start", true).clicked() {
            self.team_planner.date = None;
        }
        menu::combo("team-planner-zoom")
            .selected_text(format!("{days} days"))
            .show_ui(ui, |ui| {
                for days in [7, 14, 28] {
                    ui.selectable_value(&mut self.team_planner.days, days, format!("{days} days"));
                }
            });
        let can_move = self.view_editable(crate::ScheduleView::TeamPlanner);
        ui.add_enabled(
            can_move,
            egui::Checkbox::new(
                &mut self.team_planner.prevent_overallocations,
                "Prevent overallocations",
            ),
        );
    }

    pub(super) fn team_planner(&mut self, ui: &mut Ui) {
        let editing = self.error.is_none()
            && self.pending.is_none()
            && self.task_information.is_none()
            && self.custom_fields.is_none()
            && self.resource_view.dialog.is_none();
        #[cfg(not(target_arch = "wasm32"))]
        let editing = editing && self.report.is_none();
        let access = self.project_access();
        let edit_tasks = editing && access.tasks.edit;
        let edit_resources = editing && access.resources.edit;
        let move_assignment = edit_tasks && edit_resources;
        let plan = self.session.plan();
        let schedule = self.session.schedule();
        let highlights = crate::workspace::TaskHighlights::new(self.workspace.as_ref());
        let state = &mut self.team_planner;
        state.frame_click = None;
        if !move_assignment {
            state.cancel_drag();
        }
        let palette = Palette::ui(ui);
        let date = state.date(plan, schedule);
        let days = state.days;
        let width = (ui.available_width() - 12.0).max(150.0);
        let labels = (width * 0.30).clamp(105.0, 242.0).min(width - 40.0);
        let origin = date.and_time(NaiveTime::MIN);
        let (_, head) = ui.allocate_space(vec2(width, 30.0));
        let timeline = Timeline {
            chart: Rect::from_min_max(pos2(head.left() + labels, head.top()), head.right_bottom()),
            origin,
            days,
        };
        let date_at = |day| date.checked_add_days(Days::new(day));
        let painter = ui.painter();
        painter.rect_filled(head, 4, palette.panel);
        painter.text(
            head.left_center() + vec2(10.0, 0.0),
            Align2::LEFT_CENTER,
            "Team",
            FontId::proportional(13.0),
            palette.ink,
        );
        for day in 0..days {
            let x = timeline.chart.left() + day as f32 * timeline.day_width();
            if day
                % (if timeline.day_width() < 31.0 {
                    7
                } else if timeline.day_width() < 53.0 {
                    2
                } else {
                    1
                })
                == 0
                && let Some(day) = date_at(day as u64)
            {
                painter.text(
                    pos2(x + 5.0, head.center().y),
                    Align2::LEFT_CENTER,
                    crate::locale::get().short_date(day),
                    FontId::proportional(11.0),
                    palette.muted,
                );
            }
        }
        let mut rows: Vec<_> = bookings(plan, schedule).into_iter().collect();
        rows.sort_by(|(left, _), (right, _)| match (left, right) {
            (Some(left), Some(right)) => plan.resources.pool[left]
                .name
                .to_lowercase()
                .cmp(&plan.resources.pool[right].name.to_lowercase())
                .then(left.cmp(right)),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        });
        let resource_order: Vec<_> = rows.iter().map(|(resource, _)| *resource).collect();
        let pointer = ui.input(|input| input.pointer.interact_pos());
        let released = ui.input(|input| input.pointer.primary_released());
        let horizontal = ui.input(|input| input.smooth_scroll_delta.x);
        let mut action = None;
        let mut drop_target = None;
        let selected_booking = state.picked.filter(|card| Some(card.task) == self.selected);
        let is_selected = |card: CardId| {
            selected_booking.map_or(self.selected == Some(card.task), |selected| {
                selected == card
            })
        };
        let mut shown_cards = Vec::new();
        let scroll = egui::ScrollArea::vertical()
            .id_salt("team-planner-rows")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if state.drag.is_some()
                    && !released
                    && let Some(point) = pointer
                {
                    let clip = ui.clip_rect();
                    if clip.contains(point) {
                        let vertical = if point.y < clip.top() + 20.0 {
                            20.0
                        } else if point.y > clip.bottom() - 20.0 {
                            -20.0
                        } else {
                            0.0
                        };
                        if vertical != 0.0 {
                            ui.scroll_with_delta(vec2(0.0, vertical));
                            ui.ctx().request_repaint();
                        }
                    }
                }
                for (resource, cards) in rows {
                    let pending: Vec<_> = cards
                        .iter()
                        .copied()
                        .filter(|card| card.span.is_none())
                        .collect();
                    let (tracks, scheduled) = lanes(&cards, timeline);
                    let height =
                        (tracks.max(pending.len() + 1) as f32 * CARD_HEIGHT + 9.0).max(42.0);
                    let (_, rect) = ui.allocate_space(vec2(width, height));
                    let row_chart = Rect::from_min_max(
                        pos2(rect.left() + labels, rect.top()),
                        rect.right_bottom(),
                    );
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    let current_target = pointer
                        .filter(|point| rect.contains(*point) && ui.clip_rect().contains(*point))
                        .zip(state.drag);
                    if let Some((point, drag)) = current_target {
                        let start = if point.x >= row_chart.left()
                            && (drag.origin.is_none()
                                || (point.x - drag.press_x).abs() > 5.0
                                || state.scroll_tick != 0.0)
                        {
                            timeline.at(point.x).and_then(|at| {
                                if drag.origin.is_some() {
                                    at.checked_sub_signed(TimeDelta::minutes(drag.minute_offset))
                                } else {
                                    at.date().and_hms_opt(8, 0, 0)
                                }
                            })
                        } else {
                            None
                        };
                        drop_target = Some(DropTarget { resource, start });
                    }
                    let painter = ui.painter().clone();
                    painter.rect_filled(rect, 3, palette.panel);
                    let name = resource
                        .map(|id| plan.resources.pool[&id].name.as_str())
                        .unwrap_or("Unassigned");
                    let caption = Rect::from_min_size(
                        rect.min + vec2(6.0, 4.0),
                        vec2(labels - 12.0, CARD_HEIGHT),
                    );
                    let caption_response = ui
                        .scope_builder(
                            egui::UiBuilder::new()
                                .id_salt(("team-resource", resource))
                                .max_rect(caption),
                            |ui| {
                                ui.add_enabled(
                                    edit_resources && resource.is_some(),
                                    egui::Button::new(RichText::new(name).strong())
                                        .frame(false)
                                        .truncate(),
                                )
                            },
                        )
                        .inner;
                    if let Some(id) = resource {
                        ui.ctx()
                            .accesskit_node_builder(caption_response.id, |node| {
                                node.set_label(format!("Resource #{id} · {name}"));
                            });
                    }
                    if state.double_clicked(&caption_response)
                        && let Some(id) = resource
                    {
                        action = Some(Action::Resource(id));
                    }
                    let chart_painter =
                        painter.with_clip_rect(painter.clip_rect().intersect(row_chart));
                    for day in 0..days {
                        let x = row_chart.left() + day as f32 * timeline.day_width();
                        let Some(date) = date_at(day as u64) else {
                            break;
                        };
                        let weekday = Rect::from_min_size(
                            pos2(x, rect.top()),
                            vec2(timeline.day_width(), height),
                        );
                        let off = resource
                            .and_then(|id| plan.resource_shifts(id, date))
                            .map_or_else(
                                || !plan.project_is_working(date),
                                |shifts| shifts.is_empty(),
                            );
                        if off {
                            chart_painter.rect_filled(weekday, 0, palette.nonworking);
                        }
                        chart_painter.vline(
                            x,
                            rect.y_range(),
                            Stroke::new(1.0_f32, palette.day_line),
                        );
                    }
                    if current_target.is_some() {
                        painter.rect_stroke(
                            rect.shrink(0.5),
                            4,
                            Stroke::new(2.0_f32, palette.accent),
                            StrokeKind::Inside,
                        );
                        if let Some(start) = drop_target.and_then(|target| target.start) {
                            chart_painter.vline(
                                timeline.x(start),
                                rect.y_range(),
                                Stroke::new(2.0_f32, palette.accent),
                            );
                        }
                    }
                    for (lane, card) in pending.into_iter().enumerate() {
                        let card_rect = Rect::from_min_size(
                            pos2(
                                rect.left() + 7.0,
                                rect.top() + 6.0 + (lane + 1) as f32 * CARD_HEIGHT,
                            ),
                            vec2(labels - 15.0, CARD_HEIGHT - 4.0),
                        );
                        if !ui.is_rect_visible(card_rect) {
                            continue;
                        }
                        let response = paint_card(
                            ui,
                            card_rect,
                            &painter,
                            card,
                            is_selected(card.id),
                            None,
                            move_assignment,
                        );
                        highlights.paint_booking(
                            &painter,
                            &response,
                            card.id.task,
                            card.id.resource,
                        );
                        shown_cards.push(card);
                        handle_card(
                            state,
                            card,
                            timeline,
                            &response,
                            plan,
                            (edit_tasks, move_assignment),
                            &mut action,
                        );
                    }
                    for (card, lane) in scheduled {
                        let (start, finish) = card.span.unwrap();
                        let x = timeline.x(start);
                        let y = rect.top() + 6.0 + lane as f32 * CARD_HEIGHT;
                        let raw = Rect::from_min_max(
                            pos2(x, y),
                            pos2(timeline.x(finish).max(x + 12.0), y + CARD_HEIGHT - 5.0),
                        );
                        let card_rect = raw.intersect(row_chart);
                        if !card_rect.is_positive() || !ui.is_rect_visible(card_rect) {
                            continue;
                        }
                        let response = paint_card(
                            ui,
                            card_rect,
                            &chart_painter,
                            card,
                            is_selected(card.id),
                            card.actual_to.map(|at| timeline.x(at)),
                            move_assignment,
                        );
                        highlights.paint_booking(
                            &chart_painter,
                            &response,
                            card.id.task,
                            card.id.resource,
                        );
                        shown_cards.push(card);
                        handle_card(
                            state,
                            card,
                            timeline,
                            &response,
                            plan,
                            (edit_tasks, move_assignment),
                            &mut action,
                        );
                    }
                    if let Some(conflicts) =
                        resource.and_then(|id| schedule.resources.overallocations.get(&id))
                    {
                        for conflict in conflicts.iter().filter(|conflict| {
                            timeline
                                .intersects((conflict.start.datetime(), conflict.finish.datetime()))
                        }) {
                            let left = timeline.x(conflict.start.datetime()).max(row_chart.left());
                            let right = timeline
                                .x(conflict.finish.datetime())
                                .min(row_chart.right());
                            let rect = Rect::from_min_max(
                                pos2(left, rect.bottom() - 6.0),
                                pos2(right.max(left + 2.0), rect.bottom() - 2.0),
                            );
                            chart_painter.rect_filled(rect, 1, palette.critical);
                            ui.interact(
                                rect,
                                Id::new((
                                    "team-overallocation",
                                    resource,
                                    conflict.start.datetime(),
                                )),
                                Sense::hover(),
                            )
                            .on_hover_text(format!(
                                "Overallocated at {:.0}%\n{} to {}",
                                conflict.peak_units as f32 / 100.0,
                                conflict.start.datetime(),
                                conflict.finish.datetime()
                            ));
                        }
                    }
                }
            });
        if scroll.inner_rect.contains(pointer.unwrap_or(Pos2::ZERO))
            && scroll.inner_rect.is_positive()
        {
            if state.drag.is_none() && horizontal != 0.0 {
                state.shift(
                    date,
                    (horizontal / 45.0).abs().ceil() as i64 * if horizontal > 0.0 { -1 } else { 1 },
                );
            }
            if let (Some(_), Some(pointer)) = (state.drag, pointer) {
                let direction = if pointer.x > timeline.chart.right() - 17.0 {
                    1
                } else if (timeline.chart.left()..timeline.chart.left() + 15.0).contains(&pointer.x)
                {
                    -1
                } else {
                    0
                };
                let now = ui.input(|input| input.time);
                if direction != 0 && !released {
                    if now > state.scroll_tick + 0.30 {
                        state.shift(date, direction);
                        state.scroll_tick = now;
                    }
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(110));
                }
            }
        }
        if released {
            state.previous_click = state.frame_click;
        }
        if released && let Some(drag) = state.drag.take() {
            state.scroll_tick = 0.0;
            if let Some(target) = drop_target
                && (drag.card.resource != target.resource || target.start.is_some())
            {
                action = Some(Action::Move(drag.card, target));
            }
        }
        if editing && action.is_none() && state.drag.is_none() {
            action = keyboard(
                ui,
                state,
                &shown_cards,
                &resource_order,
                date,
                move_assignment,
            );
        }
        match action {
            Some(Action::Select(card)) => self.select(card.task, false),
            Some(Action::Inspect(task)) => self.open_task_information(task, ui.ctx()),
            Some(Action::Resource(id)) => self.open_team_resource(id),
            Some(Action::Move(card, target)) => {
                self.team_planner.date = Some(date);
                if self.command(Command::MoveTeamAssignment {
                    task: card.task,
                    from: card.resource,
                    to: target.resource,
                    start: target.start,
                    prevent_overallocations: self.team_planner.prevent_overallocations,
                }) {
                    self.team_planner.picked = Some(CardId {
                        task: card.task,
                        resource: target.resource,
                    });
                    self.select(card.task, false);
                }
            }
            Some(Action::Active(id, active)) => {
                self.command(Command::SetTaskActive { id, active });
            }
            Some(Action::Mode(id, manual)) => {
                let input = manual.then(|| {
                    let index = self.session.plan().index(id).unwrap();
                    jacaplan_core::ManualSchedule::from_timing(&self.session.schedule().rows[index])
                });
                self.command(Command::SetManualSchedule {
                    id,
                    schedule: input,
                });
            }
            None => {}
        }
    }
}

fn paint_card(
    ui: &mut Ui,
    rect: Rect,
    painter: &egui::Painter,
    card: Booking<'_>,
    selected: bool,
    actual_x: Option<f32>,
    move_assignment: bool,
) -> Response {
    let palette = Palette::ui(ui);
    let response = ui.interact(
        rect,
        Id::new(("team-booking", card.id.task, card.id.resource)),
        if card.completed || !move_assignment {
            Sense::click()
        } else {
            Sense::click_and_drag()
        },
    );
    let manual = card.mode != TaskMode::Automatic;
    let fill = if card.completed {
        palette.stripe
    } else if manual {
        palette.task_bar.gamma_multiply(0.23)
    } else {
        palette.selected
    };
    painter.rect_filled(rect, 4, fill);
    if let Some(actual) = actual_x.filter(|&x| x > rect.left()) {
        let actual_rect =
            Rect::from_min_max(rect.min, pos2(actual.min(rect.right()), rect.bottom()));
        painter.rect_filled(actual_rect, 4, palette.pressed);
    }
    let outline = if selected || response.hovered() {
        palette.accent
    } else {
        palette.line
    };
    painter.rect_stroke(rect, 4, Stroke::new(1.0_f32, outline), StrokeKind::Inside);
    painter
        .with_clip_rect(painter.clip_rect().intersect(rect.shrink2(vec2(4.0, 1.0))))
        .text(
            rect.left_center() + vec2(7.0, 0.0),
            Align2::LEFT_CENTER,
            card.name,
            FontId::proportional(12.0),
            palette.ink,
        );
    let detail = if card.completed {
        "Completed".to_owned()
    } else if let Some((start, finish)) = card.span {
        format!("{start} to {finish}")
    } else {
        "Unscheduled".to_owned()
    };
    response
        .on_hover_text(format!("{}\n{detail}", card.name))
        .on_hover_cursor(if card.completed || !move_assignment {
            CursorIcon::Default
        } else {
            CursorIcon::Grab
        })
}

fn handle_card(
    state: &mut TeamPlanner,
    card: Booking<'_>,
    timeline: Timeline,
    response: &Response,
    plan: &Plan,
    permissions: (bool, bool),
    action: &mut Option<Action>,
) {
    let (edit_tasks, move_assignment) = permissions;
    if response.clicked() || response.drag_started() || response.secondary_clicked() {
        state.picked = Some(card.id);
        response.request_focus();
        *action = Some(Action::Select(card.id));
    }
    if state.double_clicked(response) {
        *action = Some(Action::Inspect(card.id.task));
    }
    if move_assignment
        && response.drag_started()
        && let Some(press) = response.ctx.input(|input| input.pointer.press_origin())
    {
        let origin = card.origin();
        state.scroll_tick = 0.0;
        state.drag = Some(Drag {
            card: card.id,
            origin,
            press_x: press.x,
            minute_offset: origin
                .zip(timeline.at(press.x))
                .map_or(0, |(origin, at)| (at - origin).num_minutes()),
        });
    }
    menu::context_with(response, 218.0, true, |ui| {
        if menu::item(ui, "Task information").clicked() {
            *action = Some(Action::Inspect(card.id.task));
            ui.close();
        }
        if !card.completed {
            let assigned = plan
                .resources
                .tasks
                .get(&card.id.task)
                .map(|task| &task.assignments);
            let eligible = plan.resources.pool.iter().filter(|(id, resource)| {
                resource.kind == ResourceKind::Work
                    && !resource.budget
                    && assigned.is_none_or(|assigned| !assigned.contains_key(id))
            });
            if menu::item_with(
                ui,
                if card.mode == TaskMode::Automatic {
                    "Manually schedule"
                } else {
                    "Automatically schedule"
                },
                edit_tasks,
                None,
                false,
            )
            .clicked()
            {
                *action = Some(Action::Mode(card.id.task, card.mode == TaskMode::Automatic));
                ui.close();
            }
            if menu::item_with(ui, "Inactivate task", edit_tasks, None, false).clicked() {
                *action = Some(Action::Active(card.id.task, false));
                ui.close();
            }
            ui.add_enabled_ui(move_assignment, |ui| {
                menu::submenu(
                    ui,
                    if card.id.resource.is_some() {
                        "Reassign to"
                    } else {
                        "Assign to"
                    },
                    |ui| {
                        use crate::table::resource_picker::{Choice, search};
                        let choices = eligible
                            .map(|(&id, person)| Choice::resource(person, id))
                            .collect();
                        if let Some(id) = search(ui, choices) {
                            *action = Some(Action::Move(
                                card.id,
                                DropTarget {
                                    resource: Some(id),
                                    start: None,
                                },
                            ));
                        }
                        if card.id.resource.is_some()
                            && !card.posted
                            && menu::item(ui, "Unassign").clicked()
                        {
                            *action = Some(Action::Move(
                                card.id,
                                DropTarget {
                                    resource: None,
                                    start: None,
                                },
                            ));
                            ui.close();
                        }
                    },
                )
            });
        }
    });
}

fn keyboard(
    ui: &Ui,
    state: &mut TeamPlanner,
    cards: &[Booking<'_>],
    resources: &[Option<ResourceId>],
    date: NaiveDate,
    move_assignment: bool,
) -> Option<Action> {
    if egui::Popup::is_any_open(ui.ctx()) {
        return None;
    }
    let key = |modifiers, key| ui.input_mut(|input| input.consume_key(modifiers, key));
    for (candidate, step) in [(Key::ArrowLeft, -1), (Key::ArrowRight, 1)] {
        if key(Modifiers::ALT, candidate) {
            state.shift(date, step);
            return None;
        }
        if move_assignment && key(Modifiers::CTRL, candidate) {
            let card = cards
                .iter()
                .find(|card| Some(card.id) == state.picked && !card.completed)?;
            return Some(Action::Move(
                card.id,
                DropTarget {
                    resource: card.id.resource,
                    start: Some(card.origin()?.checked_add_signed(TimeDelta::days(step))?),
                },
            ));
        }
    }
    for (candidate, step) in [(Key::ArrowUp, -1), (Key::ArrowDown, 1)] {
        if move_assignment && key(Modifiers::CTRL, candidate) {
            let card = cards
                .iter()
                .find(|card| Some(card.id) == state.picked && !card.completed)?;
            let current = resources
                .iter()
                .position(|resource| *resource == card.id.resource)?;
            let destination = *resources.get(current.checked_add_signed(step)?)?;
            return Some(Action::Move(
                card.id,
                DropTarget {
                    resource: destination,
                    start: None,
                },
            ));
        }
    }
    if cards.is_empty() {
        return None;
    }
    let index = cards.iter().position(|card| Some(card.id) == state.picked);
    let select = if key(Modifiers::NONE, Key::ArrowDown) || key(Modifiers::NONE, Key::ArrowRight) {
        index.map_or(0, |index| (index + 1).min(cards.len() - 1))
    } else if key(Modifiers::NONE, Key::ArrowUp) || key(Modifiers::NONE, Key::ArrowLeft) {
        index.map_or(cards.len() - 1, |index| index.saturating_sub(1))
    } else if key(Modifiers::NONE, Key::Enter) {
        return Some(Action::Inspect(cards[index?].id.task));
    } else {
        return None;
    };
    state.picked = Some(cards[select].id);
    Some(Action::Select(cards[select].id))
}
