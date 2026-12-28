//! Play pointer and keyboard input through a second instance of the real editor.
//! Its session, undo history, focus, popups and pending edits all go away together
//! on completion or cancellation. Only its painted output reaches the host.
mod overlay;
mod preview;
use super::script::{self, Action};
pub(super) use preview::Preview;

use super::{App, Exercise, Step};
use eframe::egui::{
    self, Context, Event, FullOutput, Key, Modifiers, PointerButton, Pos2, Rect, Shape,
    TextureHandle, TextureId, emath::TSTransform, pos2,
};
use std::collections::{HashMap, VecDeque};

const INITIAL_CURSOR: Pos2 = pos2(180.0, 30.0);

pub(super) struct Demo {
    pub(super) editor: Box<App>,
    ctx: Context,
    textures: HashMap<TextureId, TextureHandle>,
    actions: VecDeque<(usize, Action)>,
    phrase: Option<usize>,
    pub(super) paused: bool,
    last_frame: f64,
    playback: f64,
    events: Vec<Event>,
    minimum: egui::Vec2,
    canvas: Option<(egui::Vec2, f32)>,
    start: f64,
    since: f64,
    arrived_at: Option<f64>,
    phase: usize,
    from: Pos2,
    cursor: Pos2,
    interest: Rect,
    pressed: bool,
    hint: Option<&'static str>,
}

impl Demo {
    fn example(app: &App, step: &Step) -> Option<Box<App>> {
        // A completed exercise may no longer have an empty row or an unticked
        // setting. Replay it with just its prerequisites in that case.
        let editor = if step.exercise.done(app) {
            let mut example = Box::new(App::new());
            step.exercise.prepare(&mut example);
            example
        } else {
            let mut copy = Box::new(App::from_session(
                crate::Session::new(app.session.plan().clone()).ok()?,
            ));
            copy.selected = app.selected;
            copy.tracking = app.tracking;
            copy.baseline_slot = app.baseline_slot;
            copy.scale = app.scale;
            crate::board::apply_column_preset(
                &mut copy.board_layout.view,
                (&app.board_layout.view).into(),
            );
            copy.calendar_view.week = app.calendar_view.week;
            copy.network.copy_view_from(&app.network);
            copy.resource_view.selected = app.resource_view.selected;
            copy.usage_range = app.usage_range.clone();
            copy
        };
        step.exercise.ready(&editor).then_some(editor)
    }

    pub(super) fn new(app: &App, step: &Step, host: &Context) -> Option<Self> {
        let mut editor = Self::example(app, step)?;
        step.page.open(&mut editor);
        step.exercise.reveal(&mut editor);
        let actions = script::script(&editor, step);
        // Most demo events follow the marked phrases in order. A correction
        // reuses the duration instructions, and some controls start selected.
        let correcting = step.exercise == Exercise::Milestone && actions.len() == 4;
        let actions = actions
            .into_iter()
            .enumerate()
            .map(|(index, action)| {
                let phrase = match step.exercise {
                    Exercise::Milestone if correcting => [5, 6, 3, 4][index],
                    Exercise::AssignFirst => index + 1,
                    Exercise::Explore(_) if step.page == super::Page::TaskUsage => {
                        (index + 1).min(3)
                    }
                    _ => index,
                };
                (phrase, action)
            })
            .collect();
        let ctx = Context::default();
        ctx.set_theme(host.theme());
        ctx.set_style(host.style());
        ctx.set_embed_viewports(true);
        ctx.enable_accesskit();
        crate::report_designer::install_text_fonts(&ctx);
        let start = host.input(|i| i.time);
        Some(Self {
            ctx,
            editor,
            textures: Default::default(),
            actions,
            phrase: None,
            paused: false,
            last_frame: start,
            playback: start,
            events: Vec::new(),
            canvas: None,
            minimum: match step.exercise {
                Exercise::Milestone => egui::vec2(640.0, 430.0),
                _ => egui::vec2(640.0, 395.0),
            },
            start,
            since: start + 0.5,
            arrived_at: None,
            phase: 0,
            from: INITIAL_CURSOR,
            cursor: INITIAL_CURSOR,
            interest: Rect::NOTHING,
            pressed: false,
            hint: None,
        })
    }

    pub(super) fn layer() -> egui::LayerId {
        egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("walkthrough-demo"))
    }

    pub(super) fn draw(
        &mut self,
        host: &Context,
        step: &Step,
        preview: Option<Rect>,
    ) -> (bool, Rect) {
        let area = host.available_rect();
        if !area.is_positive() {
            return (false, Rect::NOTHING);
        }
        // Keep the original layout until this demo ends. Resizing the window
        // must not move a cell between pointer down and up, or hide a field
        // halfway through typing. The live editor uses the new window size.
        let fit = |size: egui::Vec2| (area.width() / size.x).min(area.height() / size.y);
        let (canvas, pixels_per_point) = *self.canvas.get_or_insert_with(|| {
            let scale = fit(self.minimum).min(1.);
            (area.size() / scale, host.pixels_per_point() * scale)
        });
        // Freeze both the cursor and the editor's own clock. In particular,
        // don't release a queued click or type a letter while paused.
        let (time, focused) = host.input(|i| (i.time, i.focused));
        let playing_frame = focused && !self.paused;
        let elapsed = (time - self.last_frame).clamp(0., 0.2);
        self.last_frame = time;
        let events = if playing_frame {
            self.playback += elapsed;
            if preview.is_some() {
                host.request_repaint_after_secs(1.0 / 30.0);
            } else {
                host.request_repaint();
            }
            std::mem::take(&mut self.events)
        } else {
            Vec::new()
        };
        let now = self.playback;
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, canvas)),
            time: Some(now),
            modifiers: events
                .iter()
                .find_map(|e| match e {
                    Event::Key { modifiers, .. } => Some(*modifiers),
                    _ => None,
                })
                .unwrap_or_default(),
            events,
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(pixels_per_point);
        let mut playing = true;
        let mut anchor = Rect::NOTHING;
        let output = self.ctx.clone().run(input, |ctx| {
            self.editor.planner_keyboard(ctx, None, true);
            self.editor.draw_plan_body(ctx, None);
            if playing_frame && !ctx.will_discard() {
                playing = self.advance(now);
            }
            if preview.is_none() {
                anchor = step.instruction_anchor(ctx, self.interest);
            }
        });
        let (layer, clip, transform) = if let Some(crop) = preview {
            let layer = egui::LayerId::new(egui::Order::Middle, Self::layer().id);
            (layer, crop, self.focus_transform(canvas, crop))
        } else {
            let scale = fit(canvas);
            let target = Rect::from_center_size(area.center(), canvas * scale);
            (
                Self::layer(),
                area,
                TSTransform::new(target.min.to_vec2(), scale),
            )
        };
        let painter = host.layer_painter(layer).with_clip_rect(clip);
        painter.rect_filled(clip, 0, host.style().visuals.panel_fill);
        self.paint_editor(&painter, output, transform);
        let card = self.paint_overlay(&painter, transform, now, step, transform * anchor);
        (playing, card)
    }

    // A separate egui context owns a different font atlas, even with identical
    // fonts. Forward its texture updates and remap the meshes to host handles.
    fn paint_editor(
        &mut self,
        painter: &egui::Painter,
        output: FullOutput,
        transform: TSTransform,
    ) {
        for (id, delta) in output.textures_delta.set {
            if let Some(pos) = delta.pos {
                if let Some(texture) = self.textures.get_mut(&id) {
                    texture.set_partial(pos, delta.image, delta.options);
                }
            } else {
                self.textures.insert(
                    id,
                    painter
                        .ctx()
                        .load_texture("walkthrough", delta.image, delta.options),
                );
            }
        }
        for primitive in self.ctx.tessellate(output.shapes, output.pixels_per_point) {
            if let egui::epaint::Primitive::Mesh(mut mesh) = primitive.primitive
                && let Some(texture) = self.textures.get(&mesh.texture_id)
            {
                mesh.texture_id = texture.id();
                mesh.transform(transform);
                painter
                    .with_clip_rect(transform * primitive.clip_rect)
                    .add(Shape::mesh(mesh));
            }
        }
        for id in output.textures_delta.free {
            self.textures.remove(&id);
        }
    }

    // Queue events for the next frame. Separate press/release frames let the
    // learner see the native pressed state and egui recognise drags and clicks.
    fn advance(&mut self, now: f64) -> bool {
        let elapsed = (now - self.since) as f32;
        let Some((phrase, action)) = self.actions.front() else {
            if elapsed >= 0.55 {
                self.phrase = None;
            }
            return elapsed < 1.35;
        };
        if elapsed < 0.0 {
            // Place the first instruction before the cursor starts moving.
            if !self.interest.is_positive()
                && let Action::Click(target, _) | Action::Point(target) = action
                && let Some(rect) = target.rect(&self.ctx)
            {
                self.interest = rect;
            }
            return true;
        }
        let dropping = matches!(action, Action::Drag(_, _)) && self.phase == 1;
        self.phrase = Some(*phrase + usize::from(dropping));
        self.hint = match action {
            Action::Keypress(key) => Some(key.name()),
            Action::Click(_, PointerButton::Secondary) => Some("Right-click"),
            Action::Drag(_, _) if dropping => Some("Drop"),
            Action::Drag(_, _) => Some("Drag"),
            _ => None,
        };
        // Wait one full second at each destination on the playback clock.
        // This includes hover-only targets, field entry and both ends of a drag.
        let mut move_to = |destination: Pos2, travel: f32| {
            let fraction = elapsed / travel;
            let ease = |t: f32| {
                let t = t.clamp(0.0, 1.0);
                t * t * (3.0 - 2.0 * t)
            };
            self.cursor = if matches!(action, Action::ClickSubmenuItem(_)) {
                // Cross into the submenu before passing over other parent rows.
                let corner = pos2(destination.x, self.from.y);
                if fraction < 0.6 {
                    self.from.lerp(corner, ease(fraction / 0.6))
                } else {
                    corner.lerp(destination, ease((fraction - 0.6) / 0.4))
                }
            } else {
                self.from.lerp(destination, ease(fraction))
            };
            self.events.push(Event::PointerMoved(self.cursor));
            if fraction < 1.0 {
                return false;
            }
            now - *self.arrived_at.get_or_insert(now) >= 1.0
        };
        match action {
            Action::Keypress(key) => {
                send_key(&mut self.events, *key, Modifiers::NONE);
                self.since = now + 0.9;
            }
            Action::Type(value) => {
                if let Some(field) = self
                    .ctx
                    .memory(|m| m.focused())
                    .and_then(|id| self.ctx.read_response(id))
                {
                    self.interest = field.rect;
                }
                if self.phase == 0 {
                    // Park the pointer clear of the letters and insertion caret.
                    if !move_to(self.interest.right_bottom(), 0.22) {
                        return true;
                    }
                    send_key(&mut self.events, Key::A, Modifiers::COMMAND);
                    self.phase = 1;
                    self.since = now + 0.16;
                    return true;
                }
                if let Some(c) = value.chars().nth(self.phase - 1) {
                    self.events.push(Event::Text(c.to_string()));
                    self.phase += 1;
                    self.since = now + 0.085;
                    return true;
                }
                self.since = now + 0.24;
            }
            Action::Point(target)
            | Action::Click(target, _)
            | Action::ClickSubmenuItem(target)
            | Action::Drag(target, _) => {
                if self.phase == 0 {
                    let Some(rect) = target.rect(&self.ctx) else {
                        // On short displays the task links sit below the fold.
                        if matches!(target, script::Target::Label(_)) {
                            self.editor.procurement_view.reveal_task_links();
                        }
                        // Allow a newly opened menu to settle. If a learner's
                        // layout lacks this control, never guess where to click.
                        return elapsed < 1.0;
                    };
                    self.interest = rect;
                    if !move_to(rect.center(), 0.52) {
                        return true;
                    }
                }
                if let Action::Drag(_, destination) = action
                    && self.phase == 1
                {
                    let Some(rect) = destination.rect(&self.ctx) else {
                        return elapsed < 1.0;
                    };
                    self.interest = Rect::from_center_size(
                        pos2(self.from.x, rect.center().y),
                        self.interest.size(),
                    );
                    if !move_to(self.interest.center(), 0.72) {
                        return true;
                    }
                }
                if !matches!(action, Action::Point(_)) {
                    let button = if let Action::Click(_, button) = action {
                        *button
                    } else {
                        PointerButton::Primary
                    };
                    self.pressed = !self.pressed;
                    self.events.push(Event::PointerButton {
                        pos: self.cursor,
                        button,
                        pressed: self.pressed,
                        modifiers: Modifiers::NONE,
                    });
                    self.phase += 1;
                    if self.pressed {
                        self.arrived_at = None;
                        self.since = now + 0.12;
                        self.from = self.cursor;
                        return true;
                    }
                }
                self.since = now + 0.28;
            }
        }
        self.actions.pop_front();
        self.arrived_at = None;
        self.phase = 0;
        self.from = self.cursor;
        true
    }
}

fn send_key(events: &mut Vec<Event>, key: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        events.push(Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::walkthrough::{Exercise, STEPS};

    #[test]
    fn every_demo_operates_the_planner() {
        let ctx = Context::default();
        crate::configure(&ctx);

        let mut now = 0.;
        for size in [egui::vec2(1260.0, 650.0), egui::vec2(640.0, 395.0)] {
            let mut app = App::new();
            for step in &STEPS[..STEPS.len() - 1] {
                step.page.open(&mut app);
                step.exercise.prepare(&mut app);
                step.exercise.reveal(&mut app);
                if size.x == 640. && step.exercise == Exercise::Supply {
                    // Replay must preserve a link the learner has already
                    // saved while they are still figuring out lead time.
                    let plan = app.session.plan();
                    let item = &plan.procurement.items()[0];
                    let mut details = item.details.clone();
                    details.required_by.insert(plan.tasks[0].id);
                    assert!(app.command(crate::Command::Procurement(
                        jacaplan_core::procurement::Edit::Update {
                            id: item.id,
                            details
                        },
                    )));
                }
                let mut demo = Demo::new(&app, step, &ctx).unwrap();
                let mut playing = true;
                let mut stationary_since = now;
                for frame in 0..210 {
                    now += 0.09;
                    let cursor = demo.cursor;
                    let pressed = demo.pressed;
                    let drag = matches!(demo.actions.front(), Some((_, Action::Drag(_, _))));
                    // Shrink the desktop window during a field edit or drag.
                    let viewport = if frame >= 28 && size.x > 1000. {
                        egui::vec2(640., 415.)
                    } else {
                        size
                    };
                    let _ = ctx.run(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, viewport)),
                            time: Some(now),
                            ..Default::default()
                        },
                        |host| playing = demo.draw(host, step, None).0,
                    );
                    if cursor != demo.cursor {
                        stationary_since = now;
                    }
                    if pressed != demo.pressed && (demo.pressed || drag) {
                        let pause = now - stationary_since;
                        // An explicit Point followed by a click in the very
                        // same cell keeps the cursor still across two actions.
                        assert!(pause >= 1.0, "{} paused for {pause}s", step.title);
                        if step.exercise == Exercise::FirstTask || drag {
                            assert!(pause < 1.1, "{} paused for {pause}s", step.title);
                        }
                    }
                    if !playing {
                        break;
                    }
                }
                assert!(
                    !playing && demo.actions.is_empty() && demo.editor.error.is_none(),
                    "{} at {size:?} stopped at {:?} with {:?}",
                    step.title,
                    demo.actions.front(),
                    demo.editor.error
                );
                if matches!(step.exercise, Exercise::Explore(_)) {
                    if step.page == crate::walkthrough::Page::Reports {
                        let pages = &demo.editor.session.plan().reports[0].pages;
                        assert_eq!(pages.len(), 2);
                        assert_eq!(pages[1].blocks[0].title, "Resource demand and capacity");
                    }
                } else {
                    assert!(
                        step.exercise.done(&demo.editor),
                        "{} at {size:?}",
                        step.title
                    );
                }
                step.exercise.apply(&mut app);
            }
        }
    }

    #[test]
    fn live_hints_follow_the_controls_through_each_lesson() {
        use crate::walkthrough::Walkthrough;
        let mut failures = vec![];
        for size in [egui::vec2(1260.0, 780.0), egui::vec2(640.0, 560.0)] {
            // Keep the same editor, selections and view settings between lessons.
            // An action in one tab must never finish the next lesson for us.
            let ctx = Context::default();
            crate::configure(&ctx);
            let mut tour = Walkthrough::new(&ctx);
            let mut time = 0.;
            for (number, step) in STEPS[..STEPS.len() - 1].iter().enumerate() {
                assert_eq!(tour.guide.step, number, "{}", step.title);
                assert!(step.exercise.ready(&tour.editor), "{}", step.title);
                assert!(!tour.guide.completed(&tour.editor, &ctx), "{}", step.title);
                tour.guide.demonstrated = true;
                // Drive the practice editor with the same pointer and key events
                // as a demonstration, checking the visible hint before each press.
                let mut actor = Demo::new(&tour.editor, step, &ctx).unwrap();
                actor.ctx = ctx.clone();
                let mut playing = true;
                for _ in 0..240 {
                    time += 0.09;
                    // Only the delay lesson asks the learner to select existing text.
                    let mut events = std::mem::take(&mut actor.events);
                    if step.exercise != Exercise::Delay {
                        events.retain(|e| !matches!(e, Event::Key { key: Key::A, .. }));
                    }
                    let input = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                        time: Some(time),
                        modifiers: events
                            .iter()
                            .find_map(|e| match e {
                                Event::Key { modifiers, .. } => Some(*modifiers),
                                _ => None,
                            })
                            .unwrap_or_default(),
                        events,
                        ..Default::default()
                    };
                    let output = ctx.run(input, |ctx| {
                        tour.show(ctx, None);
                        if ctx.will_discard() {
                            return;
                        }
                        playing = actor.advance(ctx.input(|i| i.time));
                        if step.exercise == Exercise::Supply
                            && actor
                                .events
                                .iter()
                                .any(|e| matches!(e, Event::PointerButton { pressed: true, .. }))
                            && let Some(lead) = tour.editor.procurement_view.draft_lead_time()
                            && lead != "0d"
                        {
                            assert_eq!(lead, "1d");
                        }
                        if tour.guide.completed(&tour.editor, ctx) {
                            return;
                        }
                        for event in &actor.events {
                            if let Event::PointerButton { pos, pressed, .. } = event
                                && (*pressed || tour.editor.team_planner.dragging_task().is_some())
                            {
                                let rects = ctx.graphics(|graphics| {
                                    let layer = egui::LayerId::new(
                                        egui::Order::Tooltip,
                                        egui::Id::new("walkthrough-control"),
                                    );
                                    graphics
                                        .get(layer)
                                        .into_iter()
                                        .flat_map(|g| g.all_entries())
                                        .filter_map(|s| match &s.shape {
                                            Shape::Rect(r) => Some(r.rect),
                                            _ => None,
                                        })
                                        .collect::<Vec<_>>()
                                });
                                if !rects.iter().any(|rect| rect.contains(*pos)) {
                                    failures.push(format!(
                                        "{} at {size:?} {pos:?}: hint {rects:?}",
                                        step.title
                                    ));
                                }
                            }
                        }
                    });
                    if !tour.guide.completed(&tour.editor, &ctx)
                        && actor.events.iter().any(|e| {
                            matches!(
                                e,
                                Event::Key { pressed: true, .. }
                                    | Event::PointerButton { pressed: true, .. }
                            )
                        })
                    {
                        let card = crate::walkthrough::tests::instruction_rect(&output);
                        let target = tour.guide.turn.anchor.expect("active control");
                        assert!(
                            Rect::from_min_size(Pos2::ZERO, size).contains_rect(card),
                            "{}: {card:?}",
                            step.title
                        );
                        assert!(
                            !target.intersects(card) && target.expand(17.).intersects(card),
                            "{} at {size:?}: {card:?} should sit beside {target:?}",
                            step.title
                        );
                        let actual = crate::walkthrough::tests::marked_phrase(&output, step);
                        let expected = step
                            .prompt(&tour.editor)
                            .split(['[', ']'])
                            .nth(actor.phrase.unwrap() * 2 + 1)
                            .expect("each demo action needs a matching instruction phrase")
                            .replace('`', "");
                        if actual != expected {
                            failures.push(format!(
                                "{} at {size:?}: marked {actual:?}, expected {expected:?}",
                                step.title
                            ));
                        }
                    }
                    // The remaining demonstration may just point out the results.
                    if !playing || tour.guide.completed(&tour.editor, &ctx) {
                        break;
                    }
                }
                if !tour.guide.completed(&tour.editor, &ctx) {
                    failures.push(format!(
                        "{} at {size:?} incomplete {:?}, {:?}",
                        step.title, actor.actions, tour.editor.error
                    ));
                } else {
                    let plan = tour.editor.session.plan();
                    match step.exercise {
                        Exercise::Supply => assert_eq!(
                            plan.procurement.items()[0].details.lead_time.length,
                            jacaplan_core::WorkDuration::DAY
                        ),
                        Exercise::Report => assert_eq!(plan.reports[0].name, "Kit delivery"),
                        _ => {}
                    }
                }
                // Let the feedback expire without clicking any guide controls.
                for elapsed in [0.1, 5.0] {
                    time += elapsed;
                    let _ = ctx.run(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                            time: Some(time),
                            ..Default::default()
                        },
                        |ctx| {
                            tour.show(ctx, None);
                        },
                    );
                }
                let next = STEPS[number + 1].page;
                if step.page != next {
                    let mut draw = |events, dt| {
                        time += dt;
                        ctx.run(
                            egui::RawInput {
                                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                                time: Some(time),
                                events,
                                ..Default::default()
                            },
                            |ctx| {
                                tour.show(ctx, None);
                            },
                        )
                    };
                    // No amount of waiting should switch tabs on the learner.
                    let out = draw(vec![], 15.);
                    let label = next.tab_label(step.page);
                    let tab = crate::walkthrough::tests::label_rect(&out, label);
                    let card = crate::walkthrough::tests::instruction_rect(&out);
                    assert!(
                        !card.intersects(tab) && card.expand(40.).intersects(tab),
                        "{label} at {size:?}: {card:?} and {tab:?}"
                    );
                    let pos = tab.center();
                    for pressed in [true, false] {
                        draw(
                            vec![
                                Event::PointerMoved(pos),
                                Event::PointerButton {
                                    pos,
                                    button: PointerButton::Primary,
                                    pressed,
                                    modifiers: Modifiers::NONE,
                                },
                            ],
                            0.1,
                        );
                    }
                    draw(vec![], 0.1);
                    tour.guide.demo = None;
                }
                assert_eq!(
                    tour.guide.step,
                    number + 1,
                    "did not advance after {} at {size:?}: {failures:?}",
                    step.title
                );
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}
