use super::{
    controls::{ControlError, Controls},
    egui_modifiers,
};
use eframe::egui::{self, Context, Event, Key, Modifiers, PointerButton, Pos2, RawInput, Vec2};
use jacaplan_mcp::desktop::{Button, ControlAction, Input, Response};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const MAX_COMMANDS: usize = 100;
const CONTROL_REFRESH_TIMEOUT: Duration = Duration::from_millis(600);

// Resolve keys and validate the whole submission before accepting any part of it.
// Pointer positions stay normalized until delivery so they use the current window size.
#[derive(Clone)]
pub(super) enum GuiInput {
    Control(String, ControlAction),
    Hover(Pos2),
    Click(Pos2, PointerButton, Modifiers),
    Scroll(Pos2, Vec2, Modifiers),
    Key(Key, Modifiers),
    Text(String),
}

impl GuiInput {
    pub(super) fn prepare(input: Input) -> Result<Self, &'static str> {
        let position = |x, y| {
            if (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y) {
                Ok(egui::pos2(x, y))
            } else {
                Err("Use normalized window coordinates from 0 through 1")
            }
        };
        Ok(match input {
            Input::Control { target, action } => {
                if target.trim().is_empty() || target.len() > 2048 {
                    return Err("Provide a control ID or exact label from get_live_controls");
                }
                Self::Control(target, action)
            }
            Input::Hover { x, y } => Self::Hover(position(x, y)?),
            Input::Click {
                x,
                y,
                button,
                modifiers,
            } => Self::Click(
                position(x, y)?,
                match button {
                    Button::Primary => PointerButton::Primary,
                    Button::Secondary => PointerButton::Secondary,
                    Button::Middle => PointerButton::Middle,
                },
                egui_modifiers(modifiers),
            ),
            Input::Scroll {
                x,
                y,
                delta_x,
                delta_y,
                modifiers,
            } => {
                if ![delta_x, delta_y]
                    .iter()
                    .all(|v| (-10_000.0..=10_000.0).contains(v))
                {
                    return Err("Scroll deltas must be within 10,000 points");
                }
                Self::Scroll(
                    position(x, y)?,
                    egui::vec2(delta_x, delta_y),
                    egui_modifiers(modifiers),
                )
            }
            Input::Key { key, modifiers } => Self::Key(
                Key::from_name(&key).ok_or("Unknown key name")?,
                egui_modifiers(modifiers),
            ),
            Input::Text { text } => {
                if text.is_empty() || text.len() > 8192 {
                    return Err("Text must contain between 1 and 8,192 UTF-8 bytes");
                }
                Self::Text(text)
            }
        })
    }

    fn label(&self) -> String {
        match self {
            Self::Control(target, action) => return format!("{action:?} {target}"),
            Self::Hover(_) => "Hover",
            Self::Click(..) => "Click",
            Self::Scroll(..) => "Scroll",
            Self::Key(key, modifiers) => {
                return egui::KeyboardShortcut::new(*modifiers, *key)
                    .format(&egui::ModifierNames::NAMES, cfg!(target_os = "macos"));
            }
            Self::Text(_) => "Type text",
        }
        .to_owned()
    }

    pub(super) fn deliver(
        self,
        ctx: &Context,
        raw: &mut RawInput,
        controls: &Controls,
    ) -> Result<(), ControlError> {
        let rect = raw.screen_rect.unwrap_or_else(|| ctx.screen_rect());
        let position = |p: Pos2| rect.min + p.to_vec2() * rect.size();
        match self {
            Self::Control(target, action) => return controls.interact(raw, &target, action),
            Self::Hover(p) => raw.events.push(Event::PointerMoved(position(p))),
            Self::Click(p, button, modifiers) => {
                let pos = position(p);
                raw.modifiers = modifiers;
                raw.events.push(Event::PointerMoved(pos));
                raw.events
                    .extend([true, false].map(|pressed| Event::PointerButton {
                        pos,
                        button,
                        pressed,
                        modifiers,
                    }));
            }
            Self::Scroll(p, delta, modifiers) => {
                raw.modifiers = modifiers;
                raw.events.push(Event::PointerMoved(position(p)));
                raw.events.push(Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta,
                    modifiers,
                });
            }
            Self::Key(key, modifiers) => {
                raw.modifiers = modifiers;
                raw.events.extend([true, false].map(|pressed| Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                }));
            }
            Self::Text(text) => raw.events.push(Event::Text(text)),
        }
        Ok(())
    }
}

pub(super) struct Playback {
    pub(super) gui_only: bool,
    rate: u8,
    id: u64,
    queue: VecDeque<GuiInput>,
    total: usize,
    delivered: usize,
    last_action: Option<String>,
    error: Option<String>,
    target_missing_since: Option<Instant>,
    // Retain this across submissions and cancellations to enforce the window's cap.
    last_delivery: Option<Instant>,
}

const DEFAULT_RATE: u8 = 2;

impl Playback {
    pub(super) fn new(gui_only: bool) -> Self {
        Self {
            gui_only,
            rate: DEFAULT_RATE,
            id: 0,
            queue: VecDeque::new(),
            total: 0,
            delivered: 0,
            last_action: None,
            error: None,
            target_missing_since: None,
            last_delivery: None,
        }
    }

    pub(super) fn submit(&mut self, commands: Vec<Input>) -> Response {
        if !self.gui_only {
            return Response::error(
                "gui_mode_disabled",
                "Enable GUI-only MCP in the desktop window",
            );
        }
        if !self.queue.is_empty() {
            return Response::error("queue_busy", "Wait for the current queue or stop it first");
        }
        if !(1..=MAX_COMMANDS).contains(&commands.len()) {
            return Response::error("invalid_queue", "Submit from 1 to 100 GUI inputs");
        }
        let mut queue = VecDeque::with_capacity(commands.len());
        for (index, input) in commands.into_iter().enumerate() {
            match GuiInput::prepare(input) {
                Ok(command) => queue.push_back(command),
                Err(error) => {
                    return Response::error(
                        "invalid_input",
                        format!("Command {}: {error}", index + 1),
                    );
                }
            }
        }
        self.id += 1;
        self.total = queue.len();
        self.queue = queue;
        self.delivered = 0;
        self.last_action = None;
        self.error = None;
        self.target_missing_since = None;
        Response::data(self.status())
    }

    pub(super) fn stop_id(&mut self, id: u64) -> Response {
        if id == 0 || self.id != id {
            return Response::error(
                "unknown_queue",
                "Check the current queue_id in get_live_state",
            );
        }
        self.queue.clear();
        Response::data(self.status())
    }

    fn state(&self) -> &'static str {
        if self.id == 0 {
            "idle"
        } else if !self.queue.is_empty() {
            "running"
        } else if self.error.is_some() {
            "failed"
        } else if self.delivered == self.total {
            "completed"
        } else {
            "stopped"
        }
    }

    pub(super) fn status(&self) -> Value {
        json!({
            "gui_only": self.gui_only, "interactions_per_second": self.rate,
            "queue_id": (self.id != 0).then_some(self.id), "state": self.state(),
            "total": self.total, "delivered": self.delivered, "last_action": self.last_action,
            "error": self.error, "failed_command": self.error.as_ref().map(|_| self.delivered + 1),
        })
    }

    fn delay(&self, now: Instant) -> Duration {
        self.last_delivery.map_or(Duration::ZERO, |previous| {
            Duration::from_nanos(1_000_000_000u64.div_ceil(u64::from(self.rate)))
                .saturating_sub(now.saturating_duration_since(previous))
        })
    }

    pub(super) fn play_next(
        &mut self,
        now: Instant,
        deliver: impl FnOnce(GuiInput) -> Result<(), ControlError>,
    ) -> bool {
        if !self.delay(now).is_zero() {
            return false;
        }
        let Some(command) = self.queue.front().cloned() else {
            return false;
        };
        let label = command.label();
        if let Err(error) = deliver(command) {
            if matches!(&error, ControlError::Missing(_)) {
                let since = self.target_missing_since.get_or_insert(now);
                if now.saturating_duration_since(*since) < CONTROL_REFRESH_TIMEOUT {
                    return false;
                }
            }
            self.error = Some(error.to_string());
            self.queue.clear();
            return false;
        }
        self.queue.pop_front();
        self.target_missing_since = None;
        self.delivered += 1;
        self.last_action = Some(label);
        self.last_delivery = Some(now);
        true
    }

    pub(super) fn schedule_repaint(&self, ctx: &Context) {
        if !self.queue.is_empty() {
            ctx.request_repaint_after(self.delay(Instant::now()).max(Duration::from_millis(16)));
        }
    }

    pub(super) fn handle_local_input(&mut self, raw: &mut RawInput) -> bool {
        if self.queue.is_empty() {
            return false;
        }
        let mut stop = false;
        raw.events.retain(|event| {
            if let Event::Key {
                key: Key::Escape,
                pressed: true,
                ..
            } = event
            {
                stop = true;
                return false;
            }
            true
        });
        if stop {
            self.queue.clear();
        }
        stop || raw.events.iter().any(|event| {
            matches!(
                event,
                Event::PointerButton { .. }
                    | Event::MouseWheel { .. }
                    | Event::Key { .. }
                    | Event::Text(_)
                    | Event::Paste(_)
                    | Event::Cut
                    | Event::Copy
                    | Event::Ime(egui::ImeEvent::Commit(_) | egui::ImeEvent::Preedit(_))
                    | Event::Touch { .. }
            )
        })
    }

    pub(super) fn controls(&mut self, ctx: &Context, remote_frame: bool) -> egui::Rect {
        egui::TopBottomPanel::bottom("live_mcp_playback")
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    // Only physical input may change local playback controls, even if a
                    // submitted click or key targets a focused checkbox or slider.
                    if remote_frame {
                        let opacity = ui.opacity();
                        ui.disable();
                        ui.set_opacity(opacity);
                        ctx.request_repaint();
                    }
                    let mut enabled = self.gui_only;
                    if ui.checkbox(&mut enabled, "GUI-only MCP").changed() && !remote_frame {
                        self.gui_only = enabled;
                        self.queue.clear();
                    }
                    if self.gui_only {
                        ui.separator();
                        let mut rate = self.rate;
                        if jacaplan::menu_layout::slider(
                            ui,
                            &mut rate,
                            1..=10,
                            DEFAULT_RATE,
                            |slider| slider.text("interactions/s"),
                        )
                        .changed()
                            && !remote_frame
                        {
                            self.rate = rate;
                            ctx.request_repaint();
                        }
                        if self.id != 0 {
                            ui.separator();
                            ui.label(format!(
                                "Queue {} · {}/{} · {}",
                                self.id,
                                self.delivered,
                                self.total,
                                self.state()
                            ));
                            if let Some(error) = &self.error {
                                ui.label(error);
                            }
                            if let Some(action) = &self.last_action {
                                ui.weak(action);
                            }
                            if !self.queue.is_empty()
                                && ui.button("Stop (Esc)").clicked()
                                && !remote_frame
                            {
                                self.queue.clear();
                            }
                        }
                    }
                });
            })
            .response
            .rect
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next(playback: &mut Playback, now: Instant) -> Option<GuiInput> {
        let mut result = None;
        playback.play_next(now, |input| {
            result = Some(input);
            Ok(())
        });
        result
    }

    fn text(name: &str) -> Input {
        Input::Text {
            text: name.to_owned(),
        }
    }

    #[test]
    fn pace_applies_in_order_across_submissions_and_rate_changes() {
        let mut playback = Playback::new(true);
        playback.rate = 1;
        playback.submit(vec![text("one"), text("two")]);
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        assert!(matches!(next(&mut playback, start), Some(GuiInput::Text(s)) if s == "one"));
        assert!(next(&mut playback, at(999)).is_none());
        assert!(matches!(next(&mut playback, at(1000)), Some(GuiInput::Text(s)) if s == "two"));
        assert_eq!(playback.state(), "completed");

        playback.submit(vec![text("three"), text("four"), text("five")]);
        assert!(next(&mut playback, at(1000)).is_none());
        playback.rate = 10;
        assert!(next(&mut playback, at(1099)).is_none());
        assert!(matches!(next(&mut playback, at(1100)), Some(GuiInput::Text(s)) if s == "three"));
        // A delayed frame can't emit a burst of overdue commands.
        assert!(matches!(next(&mut playback, at(2500)), Some(GuiInput::Text(s)) if s == "four"));
        assert!(next(&mut playback, at(2500)).is_none());
        assert_eq!(playback.status()["delivered"], 2);
    }

    #[test]
    fn a_control_missing_during_a_modal_transition_waits_for_the_next_inventory() {
        let mut playback = Playback::new(true);
        playback.submit(vec![Input::Control {
            target: "Preview".into(),
            action: ControlAction::Click,
        }]);
        let start = Instant::now();
        let missing = || ControlError::Missing("Preview".into());
        assert!(!playback.play_next(start, |_| Err(missing())));
        assert_eq!(playback.status()["state"], "running");
        assert!(
            playback.play_next(start + Duration::from_millis(100), |input| {
                assert!(matches!(input, GuiInput::Control(target, _) if target == "Preview"));
                Ok(())
            })
        );
        assert_eq!(playback.status()["delivered"], 1);
        assert_eq!(playback.status()["state"], "completed");

        playback.submit(vec![Input::Control {
            target: "Missing".into(),
            action: ControlAction::Click,
        }]);
        let start = start + Duration::from_secs(2);
        assert!(!playback.play_next(start, |_| Err(missing())));
        assert!(!playback.play_next(start + CONTROL_REFRESH_TIMEOUT, |_| Err(missing())));
        assert_eq!(playback.status()["state"], "failed");
        assert_eq!(playback.status()["failed_command"], 1);
        assert_eq!(playback.status()["delivered"], 0);
    }

    #[test]
    fn rejected_submissions_and_stale_stops_preserve_the_current_queue() {
        let mut playback = Playback::new(false);
        assert!(
            matches!(playback.submit(vec![text("a")]), Response::Error{code,..} if code == "gui_mode_disabled")
        );
        playback.gui_only = true;
        for commands in [
            vec![],
            (0..101).map(|_| text("a")).collect(),
            vec![text("a"), text("")],
        ] {
            assert!(matches!(playback.submit(commands), Response::Error { .. }));
            assert_eq!(playback.state(), "idle");
        }
        playback.submit(vec![text("a"), text("b")]);
        let id = playback.id;
        assert!(
            matches!(playback.submit(vec![text("c")]), Response::Error{code,..} if code == "queue_busy")
        );
        assert!(
            matches!(playback.stop_id(id+1), Response::Error{code,..} if code == "unknown_queue")
        );
        assert_eq!(playback.queue.len(), 2);
        next(&mut playback, Instant::now());
        playback.stop_id(id);
        assert_eq!(playback.state(), "stopped");
        assert_eq!(playback.delivered, 1);
        assert!(next(&mut playback, Instant::now() + Duration::from_secs(2)).is_none());
    }

    #[test]
    fn physical_escape_interrupts_before_delivery_and_queued_escape_is_normal_input() {
        let ctx = Context::default();
        let mut playback = Playback::new(true);
        let escape = Input::Key {
            key: "Escape".to_owned(),
            modifiers: Default::default(),
        };
        playback.submit(vec![escape, text("a")]);
        let mut raw = RawInput::default();
        assert!(!playback.handle_local_input(&mut raw));
        next(&mut playback, Instant::now())
            .unwrap()
            .deliver(&ctx, &mut raw, &Controls::default())
            .unwrap();
        assert!(raw.events.iter().any(|e| matches!(
            e,
            Event::Key {
                key: Key::Escape,
                pressed: true,
                ..
            }
        )));
        assert_eq!(playback.state(), "running");
        // The next frame contains a physical Escape from the native event loop.
        assert!(playback.handle_local_input(&mut raw));
        assert!(
            !raw.events
                .iter()
                .any(|e| matches!(e, Event::Key { pressed: true, .. }))
        );
        assert_eq!(playback.state(), "stopped");
        assert_eq!(playback.delivered, 1);
    }

    #[test]
    fn desktop_slider_and_stop_button_control_a_running_queue() {
        let ctx = Context::default();
        let mut playback = Playback::new(true);
        playback.submit(vec![text("first"), text("second")]);
        let frame = |playback: &mut Playback, events: Vec<Event>, remote| {
            let raw = RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    Pos2::ZERO,
                    egui::vec2(1200., 750.),
                )),
                events,
                ..Default::default()
            };
            ctx.run(raw, |ctx| {
                playback.controls(ctx, remote);
            })
        };
        let click = |at: Pos2| {
            let mut events = vec![Event::PointerMoved(at)];
            events.extend([true, false].map(|pressed| Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }));
            events
        };
        frame(&mut playback, vec![], false);
        let output = frame(&mut playback, vec![], false);
        let handle = output
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                egui::Shape::Circle(circle) => Some(circle.center),
                _ => None,
            })
            .expect("visible slider handle");
        let label = |output: &egui::FullOutput, needle| {
            output
                .shapes
                .iter()
                .find_map(|item| match &item.shape {
                    egui::Shape::Text(text) if text.galley.job.text == needle => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .expect("visible control label")
        };
        let faster = handle + egui::vec2(30., 0.);
        frame(&mut playback, click(faster), true);
        assert_eq!(playback.rate, 2);
        frame(&mut playback, vec![], false);
        let mut press = click(faster);
        let release = press.pop().unwrap();
        frame(&mut playback, press, false);
        let output = frame(&mut playback, vec![release], false);
        assert!(
            playback.rate > 2,
            "slider handle at {handle:?}, pressed at {faster:?}"
        );
        let stop = label(&output, "Stop (Esc)");
        frame(&mut playback, click(stop), false);
        assert_eq!(playback.state(), "stopped");
        assert_eq!(playback.delivered, 0);
        playback.submit(vec![text("restart")]);
        let output = frame(&mut playback, vec![], false);
        let toggle = label(&output, "GUI-only MCP");
        frame(&mut playback, click(toggle), false);
        assert!(!playback.gui_only);
        assert_eq!(playback.state(), "stopped");
    }
}
