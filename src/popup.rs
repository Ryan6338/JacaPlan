//! Native editor dialogs share window setup and modal input routing.
//! Use a deferred viewport for independent state, or an immediate viewport
//! when a dialog needs to borrow the editor during the frame.
use crate::App;
use eframe::egui::{self, Context, Modifiers, ViewportBuilder, ViewportId};

#[derive(Clone, Copy)]
pub(super) struct Popup {
    key: &'static str,
    pub(super) size: [f32; 2],
    minimum: [f32; 2],
}

pub(super) const SHARED_PROJECTS: Popup = Popup {
    key: "shared-projects",
    size: [780.0, 625.0],
    minimum: [520.0, 420.0],
};
pub(super) const TASK_INFORMATION: Popup = Popup {
    key: "task-information",
    size: [740.0, 660.0],
    minimum: [460.0, 400.0],
};
pub(super) const REPORT_PROPERTIES: Popup = Popup {
    key: "report-properties",
    size: [740.0, 660.0],
    minimum: [460.0, 400.0],
};
pub(super) const UPDATES: Popup = Popup {
    key: "software-updates",
    size: [560.0, 606.0],
    minimum: [355.0, 360.0],
};

impl Popup {
    pub(super) fn id(self) -> ViewportId {
        ViewportId::from_hash_of(self.key)
    }

    pub(super) fn builder(self, title: impl Into<String>) -> ViewportBuilder {
        jacaplan::windowing::viewport(self.size, self.minimum)
            .with_title(title)
            .with_decorations(true)
            .with_active(true)
    }
}

impl App {
    fn native_popup(&self, ctx: &Context) -> Option<Popup> {
        if ctx.embed_viewports() || self.non_report_modal_open() {
            None
        } else if self.report_designer.has_dialog() {
            self.report_designer
                .properties_open()
                .then_some(REPORT_PROPERTIES)
        } else if self.updates.is_open() {
            Some(UPDATES)
        } else if self.shared_projects.is_open() {
            Some(SHARED_PROJECTS)
        } else if self.task_information.is_some() && self.project_access().tasks.read {
            Some(TASK_INFORMATION)
        } else {
            None
        }
    }

    pub(super) fn route_popup_input(&mut self, ctx: &Context, input: &mut egui::RawInput) {
        // Never veto the root close requested after a successful checkpoint.
        #[cfg(target_os = "linux")]
        if matches!(self.shutdown, crate::shutdown::Shutdown::Closing) {
            return;
        }
        if input.viewport_id == ViewportId::ROOT && input.viewport().close_requested() {
            let app_quit = std::mem::take(&mut self.app_quit_close);
            if app_quit || self.close_allowed {
                return;
            }
        }
        let editor = self
            .walkthrough
            .as_ref()
            .map_or(&*self, |tour| &tour.editor);
        let popup = editor.native_popup(ctx);
        let moving = input.viewport_id == ViewportId::ROOT
            && (popup.is_some() || ctx.memory(|m| m.top_modal_layer().is_some()))
            && crate::titlebar::take_popup_drag(ctx, input);
        #[cfg(target_os = "linux")]
        if let Some(focus) = &mut self.wayland_focus {
            focus.update(ctx, input, popup.is_some() && !moving);
        }
        let Some(popup) = popup else {
            return;
        };
        if input.viewport_id != egui::ViewportId::ROOT {
            return;
        }

        let closing = input.viewport().close_requested();
        // Focus can arrive separately before the caption press. Redirecting
        // focus on its own would interrupt the window manager's drag.
        let interacted = input.events.iter().any(|event| {
            matches!(
                event,
                egui::Event::PointerButton { pressed: true, .. }
                    | egui::Event::Key { pressed: true, .. }
                    | egui::Event::MouseWheel { .. }
                    | egui::Event::Zoom(_)
            )
        }) || !input.dropped_files.is_empty();
        if closing {
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::CancelClose);
            if let Some(root) = input.viewports.get_mut(&egui::ViewportId::ROOT) {
                root.events
                    .retain(|event| *event != egui::ViewportEvent::Close);
            }
        }
        if interacted || closing {
            ctx.send_viewport_cmd_to(popup.id(), egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd_to(popup.id(), egui::ViewportCommand::Focus);
        }

        // Drop interaction before egui dispatches it to the main window. Keep
        // native focus and screenshot notifications, which are not user actions.
        input.events.retain(|event| {
            matches!(
                event,
                egui::Event::WindowFocused(_) | egui::Event::Screenshot { .. }
            )
        });
        // Clear a previous hover once. egui repaints immediately after any
        // input event, so a synthetic event on idle frames keeps both windows busy.
        if moving || interacted || ctx.pointer_hover_pos().is_some() {
            input.events.push(egui::Event::PointerGone);
        }
        input.modifiers = Modifiers::NONE;
        input.hovered_files.clear();
        input.dropped_files.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popup_titles_can_change_without_replacing_the_window_or_its_icon() {
        let task = TASK_INFORMATION.builder("Task information — Original");
        let renamed = TASK_INFORMATION.builder("Task information — Renamed");
        let shared = SHARED_PROJECTS.builder("Shared projects — JacaPlan");
        assert_ne!(TASK_INFORMATION.id(), SHARED_PROJECTS.id());
        assert_ne!(task.title, renamed.title);
        for dialog in [&renamed, &shared] {
            assert_eq!(dialog.decorations, Some(true));
            assert_eq!(dialog.active, Some(true));
            assert!(dialog.inner_size.unwrap().x >= dialog.min_inner_size.unwrap().x);
            assert!(dialog.inner_size.unwrap().y >= dialog.min_inner_size.unwrap().y);
            assert!(std::sync::Arc::ptr_eq(
                task.icon.as_ref().unwrap(),
                dialog.icon.as_ref().unwrap()
            ));
        }
    }
}
