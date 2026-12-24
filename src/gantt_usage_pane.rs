use crate::{App, ScheduleView, menu, theme::Palette};
use eframe::egui::{self, Context, Id, Rect, Sense, Ui, UiBuilder};
use jacaplan_core::{ResourceId, TaskId};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Detail {
    Tasks,
    Resources,
}

impl Detail {
    fn label(self) -> &'static str {
        match self {
            Self::Tasks => "Task Usage",
            Self::Resources => "Resource Usage",
        }
    }
}

pub(super) struct UsagePane {
    pub detail: Option<Detail>,
    pub task: Option<TaskId>,
    pub focused: bool,
    pub(super) height: f32,
    pub(super) body: Option<Rect>,
    board: Option<Rect>,
    resize_origin: Option<(f32, f32)>,
}

impl Default for UsagePane {
    fn default() -> Self {
        Self {
            detail: None,
            task: None,
            focused: false,
            height: 275.0,
            body: None,
            board: None,
            resize_origin: None,
        }
    }
}

impl App {
    pub(super) fn gantt_usage_menu(&mut self, ui: &mut Ui) {
        menu::dropdown(ui, "Details", 178.0, false, |ui| {
            for detail in [Detail::Tasks, Detail::Resources] {
                if menu::item_with(
                    ui,
                    detail.label(),
                    self.project_access().can_read_schedule(),
                    None,
                    false,
                )
                .clicked()
                    && self.change_gantt_detail(Some(detail))
                {
                    ui.close();
                }
            }
            if menu::item_with(
                ui,
                "Hide details",
                self.gantt_usage.detail.is_some(),
                None,
                false,
            )
            .clicked()
                && self.change_gantt_detail(None)
            {
                ui.close();
            }
        });
    }

    fn change_gantt_detail(&mut self, detail: Option<Detail>) -> bool {
        if self.gantt_usage.detail == detail {
            return true;
        }
        if !self.finish_edit() {
            return false;
        }
        self.gantt_usage.detail = detail;
        self.gantt_usage.task = self.selected;
        self.gantt_usage.focused = false;
        self.gantt_usage.body = None;
        self.gantt_usage.resize_origin = None;
        self.clear_detail_editors();
        true
    }

    pub(super) fn refresh_gantt_usage_focus(&mut self, ctx: &Context) {
        if self.view != ScheduleView::Gantt || self.gantt_usage.detail.is_none() {
            self.gantt_usage.focused = false;
            return;
        }
        if let Some(pointer) = ctx.input(|input| {
            input
                .pointer
                .any_pressed()
                .then(|| input.pointer.interact_pos())
                .flatten()
        }) {
            if self
                .gantt_usage
                .body
                .is_some_and(|rect| rect.contains(pointer))
            {
                self.gantt_usage.focused = true;
            } else if self
                .gantt_usage
                .board
                .is_some_and(|rect| rect.contains(pointer))
            {
                self.gantt_usage.focused = false;
            }
        }
    }

    fn clear_detail_editors(&mut self) {
        self.clear_task_usage_details();
        self.resource_view.table.reset_selection();
    }

    pub(super) fn gantt_with_usage(&mut self, ui: &mut Ui) {
        let available = ui.available_rect_before_wrap();
        ui.allocate_rect(available, Sense::hover());
        let show_detail = self
            .gantt_usage
            .detail
            .filter(|_| self.project_access().can_read_schedule());
        let split = show_detail.is_some() && available.height() >= 245.0;
        let mut upper = available;
        let mut lower = available;
        if split {
            let max_height = available.height() - 132.0;
            let height = self.gantt_usage.height.clamp(105.0, max_height);
            let y = available.bottom() - height;
            let handle = Rect::from_min_max(
                egui::pos2(available.left(), y - 4.0),
                egui::pos2(available.right(), y + 4.0),
            );
            ui.interact(handle, Id::new("gantt-usage-resize"), Sense::drag())
                .on_hover_cursor(egui::CursorIcon::ResizeVertical)
                .on_hover_text("Drag to resize usage details");
            let (pointer, pressed, down) = ui.input(|input| {
                (
                    input.pointer.interact_pos(),
                    input.pointer.primary_pressed(),
                    input.pointer.primary_down(),
                )
            });
            if !down || self.plan_modal_open() {
                self.gantt_usage.resize_origin = None;
            } else if let Some(pointer) = pointer {
                if pressed && ui.rect_contains_pointer(handle) {
                    self.gantt_usage.resize_origin = Some((pointer.y, height));
                }
                if let Some((start, original)) = self.gantt_usage.resize_origin {
                    self.gantt_usage.height =
                        (original + start - pointer.y).clamp(105.0, max_height);
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
                    ui.ctx().request_repaint();
                }
            }
            ui.painter().hline(
                handle.x_range(),
                y,
                egui::Stroke::new(1.0_f32, Palette::ui(ui).line),
            );
            upper.max.y = handle.top();
            lower.min.y = handle.bottom();
        }
        self.gantt_usage.board = Some(upper);
        self.gantt_usage.body = split.then_some(lower);
        self.gantt_usage.focused &= split;
        let mut board = ui.new_child(
            UiBuilder::new()
                .id_salt("gantt-board-content")
                .max_rect(upper),
        );
        board.set_clip_rect(ui.clip_rect().intersect(upper));
        self.board(&mut board);
        let Some(detail) = show_detail.filter(|_| split) else {
            return;
        };
        if self.gantt_usage.task != self.selected && self.finish_table_edit() {
            self.gantt_usage.task = self.selected;
            self.clear_detail_editors();
        }
        let mut pane = ui.new_child(
            UiBuilder::new()
                .id_salt("gantt-usage-content")
                .max_rect(lower),
        );
        pane.set_clip_rect(ui.clip_rect().intersect(lower));
        let task = self.gantt_usage.task;
        let mut close = false;
        pane.horizontal(|ui| {
            ui.strong(detail.label());
            if let Some(task) = task.and_then(|id| {
                self.session
                    .plan()
                    .index(id)
                    .map(|index| &self.session.plan().tasks[index])
            }) {
                ui.label(&task.name);
            }
            close = menu::command(ui, "Close details", true).clicked();
        });
        if close && self.change_gantt_detail(None) {
            return;
        }
        let Some(task) = task.filter(|id| self.session.plan().index(*id).is_some()) else {
            pane.weak("Select a task in Gantt to see its usage.");
            return;
        };
        if detail == Detail::Tasks {
            self.task_usage_for(&mut pane, Some(task));
        } else {
            let plan = self.session.plan();
            let index = plan.index(task).expect("the selected task exists");
            let resources: BTreeSet<ResourceId> = plan.tasks[index..plan.subtree_end(index)]
                .iter()
                .filter_map(|task| plan.resources.tasks.get(&task.id))
                .flat_map(|settings| settings.assignments.keys().copied())
                .collect();
            if resources.is_empty() {
                pane.weak("The selected task has no resource assignments.");
            } else {
                self.resource_sheet_for(&mut pane, Some(&resources));
            }
        }
    }
}
