use super::*;
use jacaplan_core::{Plan, TaskId};

const RADIUS: f32 = 8.5;
const BAND: f32 = 5.0;

/// Collect a single hit while laying out cells, then draw it above both adjacent rows.
pub(crate) struct InsertButton {
    pointer: Option<egui::Pos2>,
    target: Option<(egui::Pos2, usize)>,
}

impl InsertButton {
    pub fn new(ui: &Ui) -> Self {
        let pointer = ui.ctx().pointer_hover_pos().filter(|&point| {
            ui.is_enabled()
                && ui.clip_rect().contains(point)
                && !egui::Popup::is_any_open(ui.ctx())
                && ui.ctx().dragged_id().is_none()
                && ui.memory(|m| m.allows_interaction(ui.layer_id()))
                && ui.ctx().layer_id_at(point) == Some(ui.layer_id())
        });
        Self {
            pointer,
            target: None,
        }
    }

    pub fn cell(&mut self, rect: Rect, row: usize) {
        let Some(pointer) = self.pointer else { return };
        if !rect.contains(pointer) || rect.width() < RADIUS * 2.0 {
            return;
        }
        let bottom = pointer.y >= rect.center().y;
        let center = if bottom {
            rect.center_bottom()
        } else {
            rect.center_top()
        };
        if (pointer.y - center.y).abs() <= BAND || pointer.distance(center) <= RADIUS {
            self.target = Some((center, row + usize::from(bottom)));
        }
    }

    pub fn row(&mut self, grid: &Grid, rect: Rect, row: usize) {
        if let Some(pointer) = self.pointer
            && grid.clip(rect).contains(pointer)
            && let Some(column) = grid.column_at(pointer.x)
        {
            self.cell(grid.cell(rect, column), row);
        }
    }

    pub fn show(self, ui: &Ui, id: Id) -> Option<usize> {
        let (center, gap) = self.target?;
        if !ui.clip_rect().contains(center) {
            return None;
        }
        let rect = Rect::from_center_size(center, egui::Vec2::splat(2.0 * RADIUS));
        let response = ui
            .interact(rect, id.with(("insert-row", gap)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Insert row")
        });
        let palette = Palette::ui(ui);
        let painter = ui.painter();
        let radius = if response.hovered() {
            RADIUS + 1.0
        } else {
            RADIUS
        };
        painter.circle(
            center,
            radius,
            palette.accent,
            Stroke::new(1.0_f32, palette.panel),
        );
        let stroke = Stroke::new(1.7_f32, palette.panel);
        painter.hline(center.x - 4.0..=center.x + 4.0, center.y, stroke);
        painter.vline(center.x, center.y - 4.0..=center.y + 4.0, stroke);
        response.clicked().then_some(gap)
    }
}

/// A boundary stays attached to a task, even if the shared outline changes during entry.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) struct TaskGap {
    pub anchor: TaskId,
    pub after: bool,
}

impl TaskGap {
    pub fn position(self, plan: &Plan) -> Option<usize> {
        let index = plan.index(self.anchor)?;
        Some(if self.after {
            plan.subtree_end(index)
        } else {
            index
        })
    }

    pub fn new_task(self, plan: &Plan, name: &str) -> jacaplan_core::Command {
        jacaplan_core::Command::InsertLinked {
            anchor: self.anchor,
            after: self.after,
            name: name.into(),
            duration: jacaplan_core::WorkDuration::from_minutes(u64::from(
                plan.work_time_units.minutes_per_day,
            ))
            .into(),
            predecessors: Vec::new(),
        }
    }

    pub fn at(plan: &Plan, below: Option<TaskId>, above: Option<TaskId>) -> Option<Self> {
        let id = below.or(above)?;
        let anchor = plan.recurring_parent(id).unwrap_or(id);
        Some(Self {
            anchor,
            after: below.is_none() || anchor != id,
        })
    }
}
