use super::placement::Diagram;
use crate::{menu, theme::Palette};
use eframe::egui::{
    self, Id, Key, Modifiers, Pos2, Rect, Sense, Stroke, Ui, WidgetInfo, WidgetType, pos2, vec2,
};
use jacaplan_core::{
    NetworkLayout, NetworkPosition, NetworkRect, NetworkRoute, Plan, TaskId, attach_network_route,
    network_link_route, network_manual_route, network_rounded_route,
};
use std::collections::BTreeMap;

pub(super) type LinkKey = (TaskId, TaskId);

#[derive(Default)]
pub(super) struct Editor {
    pub enabled: bool,
    routes: BTreeMap<LinkKey, Vec<Pos2>>,
    drag: Option<(LinkKey, usize, Pos2)>,
    pending: Option<LinkKey>,
    focus: Option<(LinkKey, usize)>,
}

#[derive(Clone, Copy)]
pub(super) struct Edge {
    pub key: LinkKey,
    pub from: Rect,
    pub to: Rect,
}

impl Editor {
    pub fn restore(&mut self, saved: &[NetworkRoute]) {
        self.routes = saved
            .iter()
            .map(|route| {
                let points = route
                    .corners
                    .iter()
                    .map(|point| pos2(point.x as f32, point.y as f32))
                    .collect();
                ((route.source, route.target), points)
            })
            .collect();
        self.drag = None;
        self.pending = None;
        self.focus = None;
    }

    pub fn saved(&self, plan: &Plan) -> Vec<NetworkRoute> {
        if self.routes.is_empty() {
            return Vec::new();
        }
        let tasks: std::collections::BTreeSet<_> = plan.tasks.iter().map(|task| task.id).collect();
        let coordinate = |value: f32| (value.round() as u32).min(NetworkLayout::MAX_COORDINATE);
        self.routes
            .iter()
            .filter_map(|(&(source, target), points)| {
                if !tasks.contains(&source) || !tasks.contains(&target) {
                    return None;
                }
                let mut corners: Vec<_> = points
                    .iter()
                    .map(|point| NetworkPosition {
                        x: coordinate(point.x),
                        y: coordinate(point.y),
                    })
                    .collect();
                corners.dedup();
                (!corners.is_empty()).then_some(NetworkRoute {
                    source,
                    target,
                    corners,
                })
            })
            .collect()
    }

    pub fn size(&self, diagram: &Diagram<'_>) -> egui::Vec2 {
        self.routes
            .iter()
            .filter(|&(&(source, target), _)| {
                diagram.layout.indices.contains_key(&source)
                    && diagram.layout.indices.contains_key(&target)
            })
            .flat_map(|(_, points)| points)
            .fold(egui::Vec2::ZERO, |size, point| {
                size.max((point.to_vec2() + egui::Vec2::splat(super::PADDING)) * diagram.scale)
            })
    }

    pub fn cancel(&mut self) -> bool {
        let Some((key, corner, original)) = self.drag.take() else {
            return false;
        };
        if let Some(point) = self
            .routes
            .get_mut(&key)
            .and_then(|corners| corners.get_mut(corner))
        {
            *point = original;
        }
        true
    }

    pub fn path(&self, diagram: &Diagram<'_>, edge: Edge, straight: bool) -> Vec<Pos2> {
        let rect = |rect: Rect| {
            let min = (rect.min - diagram.origin) / diagram.scale;
            NetworkRect {
                x: min.x,
                y: min.y,
                width: rect.width() / diagram.scale,
                height: rect.height() / diagram.scale,
            }
        };
        let (source, target) = edge.key;
        let (Some(&source_index), Some(&target_index)) = (
            diagram.layout.indices.get(&source),
            diagram.layout.indices.get(&target),
        ) else {
            return Vec::new();
        };
        let (from, to) = (rect(edge.from), rect(edge.to));
        let mut path = if let Some(corners) = self.routes.get(&edge.key) {
            let points: Vec<_> = corners.iter().map(|point| [point.x, point.y]).collect();
            network_manual_route(from, to, &points)
        } else if diagram.is_positioned(source) || diagram.is_positioned(target) {
            network_link_route(from, to, straight, None)
        } else {
            diagram
                .layout
                .automatic_link_route(source_index, target_index, straight)
        };
        attach_network_route(
            &mut path,
            (from, diagram.layout.card_shape(source_index)),
            (to, diagram.layout.card_shape(target_index)),
        );
        path.into_iter()
            .map(|[x, y]| diagram.origin + vec2(x, y) * diagram.scale)
            .collect()
    }

    pub fn tools(
        &mut self,
        ui: &mut Ui,
        selected: Option<TaskId>,
        edges: impl Iterator<Item = LinkKey>,
    ) {
        if menu::check(ui, &mut self.enabled, "Edit link routes").changed() && !self.enabled {
            self.cancel();
        }
        if !self.enabled {
            return;
        }
        ui.weak("Click a link to add a corner. Drag to move it. Double-click to remove it.");
        if let Some(task) = selected {
            ui.collapsing("Add corner to a dependency", |ui| {
                egui::ScrollArea::vertical()
                    .max_height(124.0)
                    .show(ui, |ui| {
                        for (from, to) in edges.filter(|&(from, to)| from == task || to == task) {
                            if ui
                                .button(format!("Add corner from #{from} to #{to}"))
                                .clicked()
                            {
                                self.pending = Some((from, to));
                                ui.close();
                            }
                        }
                    });
            });
        }
    }

    pub fn dependency_at_pointer(
        &self,
        ui: &mut Ui,
        diagram: &Diagram<'_>,
        straight: bool,
    ) -> Option<LinkKey> {
        if self.enabled {
            return None;
        }
        let pointer = ui
            .input(|input| input.pointer.hover_pos())
            .filter(|point| ui.clip_rect().contains(*point))?;
        if diagram.layout.columns.iter().flatten().any(|&index| {
            diagram
                .rect(index)
                .is_some_and(|card| card.contains(pointer))
        }) {
            return None;
        }
        let mut closest = None::<(f32, LinkKey, Pos2)>;
        for (target, links) in diagram.layout.incoming.iter().enumerate() {
            let task = &diagram.plan.tasks[target];
            let Some(to) = diagram.rect(target) else {
                continue;
            };
            for link in links.iter().filter(|link| link.is_single()) {
                let source = diagram.plan.tasks[link.source].id;
                let Some(from) = diagram.rect(link.source) else {
                    continue;
                };
                if !task.predecessors.contains(&source) {
                    continue;
                }
                let key = (source, task.id);
                let points: Vec<_> = self
                    .path(diagram, Edge { key, from, to }, straight)
                    .into_iter()
                    .map(|point| [point.x, point.y])
                    .collect();
                let rounded = network_rounded_route(&points, 11.0 * diagram.scale);
                for pair in rounded.windows(2) {
                    let [a, b] = [pair[0], pair[1]].map(|[x, y]| pos2(x, y));
                    let point = closest_point(pointer, a, b);
                    let distance = pointer.distance_sq(point);
                    if distance <= 49.0
                        && closest.as_ref().is_none_or(|(best, _, _)| distance < *best)
                    {
                        closest = Some((distance, key, point));
                    }
                }
            }
        }
        let (_, key, point) = closest?;
        let response = ui.interact(
            Rect::from_center_size(point, vec2(20.0, 20.0)),
            Id::new(("network-dependency-link", key)),
            Sense::click(),
        );
        response.widget_info(|| {
            WidgetInfo::labeled(
                WidgetType::Button,
                response.enabled(),
                format!("Edit dependency from #{} to #{}", key.0, key.1),
            )
        });
        let open = response.double_clicked()
            || response.has_focus()
                && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter));
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Double-click to edit dependency");
        open.then_some(key)
    }

    pub fn show(&mut self, ui: &mut Ui, diagram: &Diagram<'_>, straight: bool) {
        if !self.enabled {
            return;
        }
        let pending = self.pending.take();
        let pointer = ui.input(|input| input.pointer.clone());
        let clip = ui.clip_rect();
        let palette = Palette::ui(ui);
        let mut over_handle = false;
        let mut closest = None::<(f32, LinkKey, usize, Pos2, Vec<Pos2>)>;
        for (target, links) in diagram.layout.incoming.iter().enumerate() {
            for link in links {
                let source = link.source;
                let (Some(from), Some(to)) = (diagram.rect(source), diagram.rect(target)) else {
                    continue;
                };
                let key = (diagram.plan.tasks[source].id, diagram.plan.tasks[target].id);
                let edge = Edge { key, from, to };
                let path = self.path(diagram, edge, straight);
                let project = |point: Pos2| ((point - diagram.origin) / diagram.scale).to_pos2();
                let mut remove = None;
                if let Some(corners) = self.routes.get_mut(&key) {
                    for (index, corner) in corners.iter_mut().enumerate() {
                        let screen = diagram.origin + corner.to_vec2() * diagram.scale;
                        if !clip.expand(10.0).contains(screen)
                            && self.drag.is_none()
                            && self.focus != Some((key, index))
                        {
                            continue;
                        }
                        let rect = Rect::from_center_size(screen, vec2(18.0, 18.0));
                        over_handle |= pointer
                            .hover_pos()
                            .is_some_and(|point| rect.contains(point));
                        let id = Id::new(("network-link-corner", key, index));
                        let response = ui.interact(rect, id, Sense::click_and_drag());
                        if self.focus == Some((key, index)) {
                            response.request_focus();
                            self.focus = None;
                            if !clip.contains(screen) {
                                ui.scroll_to_rect(rect, Some(egui::Align::Center));
                            }
                        }
                        if response.drag_started_by(egui::PointerButton::Primary) {
                            self.drag = Some((key, index, *corner));
                            response.request_focus();
                        }
                        if response.double_clicked()
                            || response.has_focus()
                                && ui.input_mut(|input| {
                                    input.consume_key(Modifiers::COMMAND, Key::Backspace)
                                })
                        {
                            remove = Some(index);
                        }
                        let moved = if self
                            .drag
                            .is_some_and(|(edge, point, _)| edge == key && point == index)
                        {
                            pointer.latest_pos()
                        } else if response.has_focus() {
                            let direction = [
                                Key::ArrowLeft,
                                Key::ArrowRight,
                                Key::ArrowUp,
                                Key::ArrowDown,
                            ]
                            .into_iter()
                            .find(|&key| {
                                ui.input_mut(|input| input.consume_key(Modifiers::SHIFT, key))
                            });
                            direction.map(|key| screen + super::arrow_direction(key) * 12.0)
                        } else {
                            None
                        };
                        if let Some(next) = moved {
                            let next = snap(next, path[index], path[index + 2], 10.0);
                            let point = project(next).max(Pos2::ZERO);
                            if *corner != point {
                                *corner = point;
                                ui.ctx().request_repaint();
                            }
                        }
                        let size = if response.hovered() || response.has_focus() {
                            5.5
                        } else {
                            4.0
                        };
                        ui.painter().circle(
                            screen,
                            size,
                            palette.panel,
                            Stroke::new(1.5_f32, palette.accent),
                        );
                        response.widget_info(|| {
                            WidgetInfo::labeled(
                                WidgetType::Button,
                                true,
                                format!("Corner {} from #{} to #{}", index + 1, key.0, key.1),
                            )
                        });
                        response.on_hover_cursor(egui::CursorIcon::Move)
                            .on_hover_text("Drag or press Shift+arrow to move. Double-click or press Ctrl+Backspace to remove.");
                    }
                    if let Some(index) = remove {
                        corners.remove(index);
                        if corners.is_empty() {
                            self.routes.remove(&key);
                        }
                        self.drag = None;
                        ui.ctx().request_repaint();
                        continue;
                    }
                }

                if pending == Some(key)
                    && let Some((segment, pair)) =
                        path.windows(2).enumerate().max_by(|(_, a), (_, b)| {
                            a[0].distance_sq(a[1]).total_cmp(&b[0].distance_sq(b[1]))
                        })
                {
                    self.insert(ui, diagram, key, &path, segment, pair[0].lerp(pair[1], 0.5));
                    return;
                }
                if let Some(point) = pointer.hover_pos().filter(|point| clip.contains(*point)) {
                    if from.contains(point) || to.contains(point) {
                        continue;
                    }
                    for (segment, pair) in path.windows(2).enumerate() {
                        let nearest = closest_point(point, pair[0], pair[1]);
                        let distance = point.distance_sq(nearest);
                        if distance <= 7.0_f32.powi(2)
                            && closest.as_ref().is_none_or(|entry| distance < entry.0)
                        {
                            closest = Some((distance, key, segment, nearest, path.clone()));
                        }
                    }
                }
            }
        }
        if pointer.primary_released() {
            self.drag = None;
        }
        if !over_handle
            && self.drag.is_none()
            && let Some((_, key, segment, point, path)) = closest
            && !diagram
                .layout
                .columns
                .iter()
                .flatten()
                .any(|&index| diagram.rect(index).is_some_and(|card| card.contains(point)))
        {
            let rect = Rect::from_center_size(point, vec2(17.0, 17.0));
            let response = ui.interact(rect, Id::new(("network-link-insert", key)), Sense::click());
            ui.painter().circle(
                point,
                4.0,
                palette.panel,
                Stroke::new(1.0_f32, palette.accent),
            );
            if response.clicked() {
                self.insert(ui, diagram, key, &path, segment, point);
            }
            response
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Add link corner");
        }
    }

    fn insert(
        &mut self,
        ui: &Ui,
        diagram: &Diagram<'_>,
        key: LinkKey,
        path: &[Pos2],
        segment: usize,
        at: Pos2,
    ) {
        let project = |point: Pos2| {
            ((point - diagram.origin) / diagram.scale)
                .to_pos2()
                .max(Pos2::ZERO)
        };
        let count = path.len() - 2;
        if count >= NetworkLayout::MAX_ROUTE_CORNERS {
            return;
        }
        let mut corners: Vec<_> = path[1..path.len() - 1]
            .iter()
            .copied()
            .map(project)
            .collect();
        let point = project(at);
        let index = if segment > 0 && corners[segment - 1].distance(point) < 1.0 {
            segment - 1
        } else if segment < corners.len() && corners[segment].distance(point) < 1.0 {
            segment
        } else {
            corners.insert(segment, point);
            segment
        };
        self.routes.insert(key, corners);
        self.focus = Some((key, index));
        ui.ctx().request_repaint();
    }
}

fn closest_point(point: Pos2, a: Pos2, b: Pos2) -> Pos2 {
    let run = b - a;
    let length = run.length_sq();
    if length > 0.0 {
        a + run * ((point - a).dot(run) / length).clamp(0.0, 1.0)
    } else {
        a
    }
}

fn snap(point: Pos2, previous: Pos2, next: Pos2, tolerance: f32) -> Pos2 {
    let axis = |value: f32, a: f32, b: f32| {
        let nearest = if (a - value).abs() <= (b - value).abs() {
            a
        } else {
            b
        };
        if (nearest - value).abs() <= tolerance {
            nearest
        } else {
            value
        }
    };
    let candidate = pos2(
        axis(point.x, previous.x, next.x),
        axis(point.y, previous.y, next.y),
    );
    if candidate.distance(previous) < 1.0 || candidate.distance(next) < 1.0 {
        point
    } else {
        candidate
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_snap_near_an_adjacent_axis_and_move_freely_elsewhere() {
        let previous = pos2(20.0, 30.0);
        let next = pos2(85.0, 90.0);
        assert_eq!(
            snap(pos2(42.0, 36.0), previous, next, 10.0),
            pos2(42.0, 30.0)
        );
        assert_eq!(
            snap(pos2(79.0, 58.0), previous, next, 10.0),
            pos2(85.0, 58.0)
        );
        assert_eq!(
            snap(pos2(58.0, 58.0), previous, next, 10.0),
            pos2(58.0, 58.0)
        );
    }
}
