//! A new Wayland data device can miss the clipboard selection offered before
//! its window opened. Keep one listener from startup for native pop-outs.

use std::sync::Arc;

use eframe::egui::{Context, Event, Id, Key, ViewportCommand, ViewportId, mutex::Mutex};
use egui_winit::{
    clipboard::Clipboard,
    winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle},
};

pub type PopupClipboard = Arc<Mutex<Clipboard>>;

#[derive(Clone, Default)]
struct PasteState {
    handled_press: bool,
    requested: bool,
}

impl PasteState {
    fn needs_clipboard(&mut self, events: &[Event]) -> bool {
        let mut paste = std::mem::take(&mut self.requested);
        for event in events {
            match event {
                Event::Paste(_)
                | Event::Key {
                    key: Key::V,
                    pressed: true,
                    ..
                } => {
                    self.handled_press = true;
                }
                Event::Key {
                    key: Key::V,
                    pressed: false,
                    modifiers,
                    ..
                } => {
                    // egui-winit consumes Ctrl+V on press, even when its
                    // per-window clipboard has no offer. Only retry a miss.
                    paste |= modifiers.command && !self.handled_press;
                    self.handled_press = false;
                }
                Event::WindowFocused(false) => self.handled_press = false,
                _ => {}
            }
        }
        paste
    }
}

fn state_id(ctx: &Context) -> Id {
    ctx.viewport_id().0.with("wayland-popup-paste")
}

pub fn install(cc: &eframe::CreationContext<'_>) -> Option<PopupClipboard> {
    let display = cc.display_handle().ok()?.as_raw();
    if !matches!(display, RawDisplayHandle::Wayland(_)) {
        return None;
    }
    let clipboard = Arc::new(Mutex::new(Clipboard::new(Some(display))));
    // The app owns the display lifetime. Background requests can retain the
    // egui context after the app has exited.
    let listener = Arc::downgrade(&clipboard);
    cc.egui_ctx.on_begin_pass(
        "Wayland popup paste",
        Arc::new(move |ctx| {
            if ctx.viewport_id() == ViewportId::ROOT {
                return;
            }
            let id = state_id(ctx);
            let mut state = ctx
                .data(|data| data.get_temp::<PasteState>(id))
                .unwrap_or_default();
            let paste = ctx.input(|input| state.needs_clipboard(&input.events) && input.focused);
            ctx.data_mut(|data| data.insert_temp(id, state));
            if paste
                && let Some(listener) = listener.upgrade()
                && let Some(text) = listener.lock().get()
                && !text.is_empty()
            {
                ctx.input_mut(|input| input.events.push(Event::Paste(text.replace("\r\n", "\n"))));
            }
        }),
    );
    Some(clipboard)
}

pub fn request_paste(ctx: &Context) {
    let id = state_id(ctx);
    if let Some(mut state) = ctx.data(|data| data.get_temp::<PasteState>(id)) {
        state.requested = true;
        ctx.data_mut(|data| data.insert_temp(id, state));
        ctx.request_repaint();
    } else {
        ctx.send_viewport_cmd(ViewportCommand::RequestPaste);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Modifiers;

    #[test]
    fn retry_only_when_the_viewport_missed_the_paste() {
        let key = |pressed, modifiers| Event::Key {
            key: Key::V,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        };
        let release = || key(false, Modifiers::COMMAND);
        let mut state = PasteState::default();
        assert!(state.needs_clipboard(&[release()]));
        assert!(!state.needs_clipboard(&[Event::Paste("url".into())]));
        assert!(!state.needs_clipboard(&[release()]));
        assert!(!state.needs_clipboard(&[Event::Paste("url".into()), release()]));
        assert!(!state.needs_clipboard(&[key(true, Modifiers::NONE), release()]));
        assert!(state.needs_clipboard(&[release()]));
    }
}
