//! winit's focus_window is a no-op on Wayland. Use the editor's keyboard
//! focus serial to ask the compositor to activate the open dialog instead.

use std::time::{Duration, Instant};

use eframe::egui::{Context, Event, RawInput, ViewportId};
use egui_winit::winit::raw_window_handle::{
    HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle,
};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
    backend::Backend,
    protocol::{wl_keyboard, wl_registry, wl_seat, wl_surface::WlSurface},
};
use wayland_protocols::xdg::activation::v1::client::{
    xdg_activation_token_v1::{self, XdgActivationTokenV1},
    xdg_activation_v1::XdgActivationV1,
};

pub(super) struct PopupFocus {
    queue: EventQueue<State>,
    state: State,
}

#[derive(Default)]
struct State {
    editor_address: usize,
    activation: Option<XdgActivationV1>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    editor_focus: Option<(WlSurface, wl_seat::WlSeat, u32)>,
    popup: Option<WlSurface>,
    pending: Option<(XdgActivationTokenV1, Instant)>,
}

impl PopupFocus {
    pub(super) fn new(cc: &eframe::CreationContext<'_>) -> Option<Self> {
        let RawDisplayHandle::Wayland(display) = cc.display_handle().ok()?.as_raw() else {
            return None;
        };
        let RawWindowHandle::Wayland(editor) = cc.window_handle().ok()?.as_raw() else {
            return None;
        };
        // SAFETY: eframe owns this display for the lifetime of App. Only
        // PopupFocus holds this guest connection, on the UI thread.
        let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
        let connection = Connection::from_backend(backend);
        let queue = connection.new_event_queue();
        connection.display().get_registry(&queue.handle(), ());
        queue.flush().ok()?;
        Some(Self {
            queue,
            state: State {
                editor_address: editor.surface.as_ptr() as usize,
                ..Default::default()
            },
        })
    }

    pub(super) fn update(&mut self, ctx: &Context, input: &RawInput, popup_open: bool) {
        // winit reads the socket. Dispatch only our pending events and never
        // block the UI waiting for a compositor response.
        let state = &mut self.state;
        if !popup_open
            || state
                .pending
                .as_ref()
                .is_some_and(|(_, at)| at.elapsed() > Duration::from_secs(1))
        {
            state.cancel_activation();
        }
        let Ok(dispatched) = self.queue.dispatch_pending(state) else {
            return;
        };
        let editor_clicked = input.viewport_id == ViewportId::ROOT
            && input
                .events
                .iter()
                .any(|event| matches!(event, Event::PointerButton { pressed: true, .. }));
        if popup_open && editor_clicked {
            state.request_activation(&self.queue.handle());
        }
        if dispatched > 0 || state.pending.is_some() {
            let _ = self.queue.flush();
        }
        if state.pending.is_some() {
            ctx.request_repaint_after_for(Duration::from_millis(16), ViewportId::ROOT);
        }
    }
}

impl State {
    fn request_activation(&mut self, queue: &QueueHandle<Self>) {
        let (Some(activation), Some((editor, seat, serial)), Some(target)) =
            (&self.activation, &self.editor_focus, &self.popup)
        else {
            return;
        };
        if self.pending.is_some() || !target.is_alive() {
            return;
        }
        let token = activation.get_activation_token(queue, target.clone());
        token.set_surface(editor);
        token.set_serial(*serial, seat);
        token.commit();
        self.pending = Some((token, Instant::now()));
    }

    fn cancel_activation(&mut self) {
        if let Some((token, _)) = self.pending.take() {
            token.destroy();
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            if interface == XdgActivationV1::interface().name {
                state.activation = Some(registry.bind(name, 1, queue, ()));
            } else if interface == wl_seat::WlSeat::interface().name {
                registry.bind::<wl_seat::WlSeat, _, _>(name, version.min(7), queue, ());
            }
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(
        state: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        queue: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
        {
            if caps.contains(wl_seat::Capability::Keyboard) {
                state
                    .keyboard
                    .get_or_insert_with(|| seat.get_keyboard(queue, seat.clone()));
            } else if let Some(keyboard) = state
                .keyboard
                .take_if(|keyboard| keyboard.data::<wl_seat::WlSeat>() == Some(seat))
            {
                state.editor_focus = None;
                state.cancel_activation();
                if keyboard.version() >= 3 {
                    keyboard.release();
                }
            }
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, wl_seat::WlSeat> for State {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        seat: &wl_seat::WlSeat,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Enter {
                surface, serial, ..
            } => {
                // eframe exposes the root handle only. The other toplevel
                // receiving keyboard focus on this connection is the dialog.
                if surface.id().as_ptr() as usize == state.editor_address {
                    state.editor_focus = Some((surface, seat.clone(), serial));
                } else {
                    state.popup = Some(surface);
                }
            }
            wl_keyboard::Event::Leave { .. } => {
                state.editor_focus = None;
                state.cancel_activation();
            }
            _ => {}
        }
    }
}

wayland_client::delegate_noop!(State: XdgActivationV1);

impl Dispatch<XdgActivationTokenV1, WlSurface> for State {
    fn event(
        state: &mut Self,
        request: &XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        target: &WlSurface,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if state
            .pending
            .as_ref()
            .is_some_and(|(pending, _)| pending == request)
        {
            if let xdg_activation_token_v1::Event::Done { token } = event
                && let Some(activation) = &state.activation
                && target.is_alive()
            {
                activation.activate(token, target);
            }
            state.cancel_activation();
        }
    }
}
