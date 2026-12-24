use eframe::egui::{self, Id, Rect, Sense, Stroke, Ui, pos2, vec2};
use std::hash::Hash;

use crate::theme::Palette;

pub(crate) const HANDLE_WIDTH: f32 = 24.0;
pub(crate) const TOGGLE_WIDTH: f32 = 20.0;
pub(crate) const OUTLINE_WIDTH: f32 = HANDLE_WIDTH + TOGGLE_WIDTH;

pub(crate) fn handle_rect(mut gutter: Rect) -> Rect {
    gutter.set_width(HANDLE_WIDTH);
    gutter
}

pub(crate) fn toggle_rect(mut gutter: Rect) -> Rect {
    gutter.min.x += HANDLE_WIDTH;
    gutter
}

pub(crate) struct Drop<K> {
    pub rows: Vec<K>,
    pub anchor: K,
    pub after: bool,
}

impl<K: Copy + Eq> Drop<K> {
    pub fn place(&self, order: &mut Vec<K>) -> bool {
        if self.rows.contains(&self.anchor) || !order.contains(&self.anchor) {
            return false;
        }
        let (block, mut remaining): (Vec<_>, Vec<_>) = order
            .iter()
            .copied()
            .partition(|row| self.rows.contains(row));
        let anchor = remaining
            .iter()
            .position(|row| *row == self.anchor)
            .unwrap();
        let at = anchor + usize::from(self.after);
        remaining.splice(at..at, block);
        if *order == remaining {
            return false;
        }
        *order = remaining;
        true
    }
}

pub(crate) struct Drag<K> {
    id: Id,
    active: Option<Vec<K>>,
    targets: Vec<(K, Rect)>,
}

impl<K: Copy + Eq + Hash + Send + Sync + 'static> Drag<K> {
    pub fn new(ui: &Ui, id: impl Hash) -> Self {
        let id = ui.make_persistent_id(id);
        let active = ui.ctx().data_mut(|data| data.remove_temp(id));
        Self {
            id,
            active,
            targets: Vec::new(),
        }
    }

    pub fn handle(
        &mut self,
        ui: &Ui,
        rect: Rect,
        row: K,
        label: impl AsRef<str>,
        enabled: bool,
        selected: impl FnOnce() -> Vec<K>,
    ) {
        let visible = rect.intersect(ui.clip_rect());
        if !visible.is_positive() {
            return;
        }
        if enabled {
            self.targets.push((row, rect));
        }
        let response = ui.interact(
            visible,
            self.id.with(row),
            if enabled {
                Sense::drag()
            } else {
                Sense::hover()
            },
        );
        if enabled && response.drag_started_by(egui::PointerButton::Primary) {
            let mut rows = selected();
            if !rows.contains(&row) {
                rows = vec![row];
            }
            self.active = Some(rows);
        }

        let palette = Palette::ui(ui);
        let moving = self
            .active
            .as_ref()
            .is_some_and(|active| active.contains(&row));
        let color = if moving || response.hovered() && enabled {
            palette.accent
        } else {
            palette.muted
        };
        let painter = ui.painter().with_clip_rect(visible);
        for y in [-4.0, 0.0, 4.0] {
            for x in [-2.0, 2.0] {
                painter.circle_filled(rect.center() + vec2(x, y), 1.15, color);
            }
        }
        let response = if enabled {
            response
                .on_hover_and_drag_cursor(egui::CursorIcon::Grab)
                .on_hover_text("Drag to move this row or the selected rows")
        } else {
            response.on_hover_text("Switch to manual row order to drag rows")
        };
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Other, enabled, label.as_ref())
        });
    }

    /// Resolve the row under the pointer to a destination and its insertion line.
    pub fn finish(
        self,
        ui: &Ui,
        bounds: Rect,
        enabled: bool,
        auto_scroll: bool,
        target: impl FnOnce(&[K], K, bool, f32) -> Option<(K, bool, f32)>,
    ) -> Option<Drop<K>> {
        let active = self.active?;
        if !enabled || ui.input(|input| input.key_pressed(egui::Key::Escape)) {
            return None;
        }
        let (pointer, down, released) = ui.input(|input| {
            (
                input.pointer.interact_pos(),
                input.pointer.primary_down(),
                input.pointer.primary_released(),
            )
        });
        if down {
            ui.ctx()
                .data_mut(|data| data.insert_temp(self.id, active.clone()));
        }

        let clip = bounds.intersect(ui.clip_rect());
        let point = pointer.filter(|point| clip.x_range().contains(point.x))?;
        if down && auto_scroll {
            let scroll = if point.y < clip.top() + 12.0 {
                Some((clip.top() - super::ROW_HEIGHT, egui::Align::TOP))
            } else if point.y > clip.bottom() - 12.0 {
                Some((clip.bottom() + super::ROW_HEIGHT, egui::Align::BOTTOM))
            } else {
                None
            };
            if let Some((y, align)) = scroll {
                ui.scroll_to_rect(
                    Rect::from_min_size(pos2(point.x, y), vec2(1.0, 1.0)),
                    Some(align),
                );
                ui.ctx().request_repaint();
            }
        }
        if !clip.contains(point) {
            return None;
        }
        let (anchor, rect) = self
            .targets
            .into_iter()
            .find(|(_, rect)| rect.y_range().contains(point.y))?;
        let after = point.y >= rect.center().y;
        let y = if after { rect.bottom() } else { rect.top() };
        let (anchor, after, y) = target(&active, anchor, after, y)?;
        if active.contains(&anchor) {
            return None;
        }
        if down {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            ui.painter().with_clip_rect(clip).hline(
                clip.x_range(),
                y.clamp(clip.top(), clip.bottom()),
                Stroke::new(2.0_f32, Palette::ui(ui).accent),
            );
        }
        released.then_some(Drop {
            rows: active,
            anchor,
            after,
        })
    }
}
