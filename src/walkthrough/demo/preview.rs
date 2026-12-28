//! Carry the demo's last painted frame into the corner, then replay the script
//! there. Only this frame is retained, regardless of the length of the lesson.
use super::{App, Demo, Step};
use crate::{theme::Palette, walkthrough::instruction};
use eframe::egui::{
    Align2, Context, FontId, LayerId, Painter, Pos2, Rect, StrokeKind, Vec2, emath::TSTransform,
    layers::PaintList, vec2,
};

impl Demo {
    // Pan across the original canvas at one UI point per point. Hold the
    // frame on the field when the pointer parks beside the text being typed.
    pub(super) fn focus_transform(&self, canvas: Vec2, crop: Rect) -> TSTransform {
        let half = crop.size() * 0.5;
        let mut focus = self.cursor;
        if self.interest.is_positive() {
            let mut field = self.interest.center();
            field.x = field.x.min(self.interest.left() + half.x - 16.);
            if self.from == super::INITIAL_CURSOR || self.interest.contains(self.cursor) {
                focus = field;
            } else {
                // Start panning towards the next control as it comes into view.
                let margin = half - vec2(28., 32.);
                focus = Rect::from_center_size(self.cursor, margin * 2.).clamp(field);
            }
        }
        let limits =
            Rect::from_min_max(Pos2::ZERO, (canvas - crop.size()).max(Vec2::ZERO).to_pos2());
        let origin = limits.clamp(focus - half).round();
        TSTransform::from_translation(crop.min.round() - origin)
    }
}

struct Capture {
    source: Rect,
    frame: PaintList,
    elapsed: f32,
}

pub(in crate::walkthrough) struct Preview {
    capture: Option<Capture>,
    // Keep the original texture handles alive until the animation finishes.
    player: Demo,
    example: Box<App>,
    corner: Align2,
}

impl Preview {
    pub(in crate::walkthrough) fn capture(
        ctx: &Context,
        app: &App,
        step: &Step,
        player: Demo,
    ) -> Option<Box<Self>> {
        // A missing target can end a demo early. Don't loop a partial script.
        if !player.actions.is_empty() {
            return None;
        }
        let frame = ctx.graphics(|g| g.get(Demo::layer()).cloned())?;
        Some(Box::new(Self {
            capture: Some(Capture {
                source: ctx.available_rect(),
                frame,
                elapsed: 0.0,
            }),
            player,
            // Practice has not received input yet. Freeze the starting example
            // now so edits and undo during practice cannot change the replay.
            example: Demo::example(app, step)?,
            corner: Align2::RIGHT_BOTTOM,
        }))
    }

    fn destination(&mut self, area: Rect, source: Rect, control: Option<Rect>, card: Rect) -> Rect {
        let width = (area.width() * 0.29).clamp(250.0, 340.0);
        let size = vec2(
            width,
            (width * source.aspect_ratio().recip()).clamp(130., 190.),
        );
        let mut bounds = area.shrink(16.);
        bounds.min.y += 24.;
        let place = |corner: Align2| corner.anchor_size(corner.pos_in_rect(&bounds), size);
        // Keep the current corner until a new instruction needs the space.
        for corner in [
            self.corner,
            Align2::RIGHT_BOTTOM,
            Align2::LEFT_BOTTOM,
            Align2::RIGHT_TOP,
            Align2::LEFT_TOP,
        ] {
            let outer = frame_rect(place(corner)).expand(10.);
            if !outer.intersects(card) && !control.is_some_and(|r| r.intersects(outer)) {
                self.corner = corner;
                break;
            }
        }
        place(self.corner)
    }

    pub(in crate::walkthrough) fn show(
        &mut self,
        ctx: &Context,
        step: &Step,
        control: Option<Rect>,
        card: Rect,
    ) {
        let area = ctx.available_rect();
        if !area.is_positive() {
            return;
        }
        let source = self.capture.as_ref().map_or(area, |c| c.source);
        let target = self.destination(area, source, control, card);
        if let Some(capture) = &mut self.capture {
            let (time, focused) = ctx.input(|i| (i.time, i.focused));
            if focused {
                capture.elapsed += (time - self.player.last_frame).clamp(0., 0.1) as f32;
                ctx.request_repaint();
            }
            self.player.last_frame = time;
            if capture.elapsed < 0.5 && ctx.style().animation_time > 0. {
                let t = capture.elapsed / 0.5;
                let eased = t * t * (3. - 2. * t);
                let rect = source.lerp_towards(&target, eased);
                let painter = instruction::painter(ctx).with_clip_rect(area);
                frame(&painter, rect, eased);
                let transform = fit(source, rect);
                let painter = painter.with_clip_rect(rect);
                for item in capture.frame.all_entries() {
                    let mut shape = item.shape.clone();
                    shape.transform(transform);
                    painter
                        .with_clip_rect(transform * item.clip_rect)
                        .add(shape);
                }
                return;
            }
            self.capture = None;
            self.restart(ctx, step);
        }

        let (playing, _) = self.player.draw(ctx, step, Some(target));
        frame(&ctx.layer_painter(LayerId::background()), target, 1.);
        if !playing {
            self.restart(ctx, step);
        }
    }

    fn restart(&mut self, ctx: &Context, step: &Step) {
        let mut next = Demo::new(&self.example, step, ctx).expect("validated demo example");
        next.canvas = self.player.canvas;
        self.player = next;
    }
}

fn fit(source: Rect, target: Rect) -> TSTransform {
    let scale = (target.width() / source.width()).max(target.height() / source.height());
    TSTransform::new(
        target.center().to_vec2() - source.center().to_vec2() * scale,
        scale,
    )
}

fn frame_rect(content: Rect) -> Rect {
    let mut rect = content.expand(3.);
    rect.min.y -= 21.;
    rect
}

fn frame(painter: &Painter, content: Rect, opacity: f32) {
    let palette = Palette::current(painter.ctx());
    let outer = frame_rect(content);
    let mut painter = painter.clone();
    painter.set_opacity(opacity);
    painter.add(
        painter
            .ctx()
            .style()
            .visuals
            .popup_shadow
            .as_shape(outer, 8),
    );
    painter.rect(
        outer,
        8,
        palette.panel,
        (1., palette.secondary),
        StrokeKind::Inside,
    );
    let title = outer.shrink(1.).with_max_y(content.top());
    painter.circle_filled(title.left_center() + vec2(12., 0.), 3., palette.accent);
    painter.text(
        title.left_center() + vec2(22., 0.),
        Align2::LEFT_CENTER,
        "Looping demo",
        FontId::proportional(12.),
        palette.ink,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{click_label, frame};
    use crate::walkthrough::{Walkthrough, tests::instruction_rect};
    use eframe::egui::{self, Event, Pos2, Shape, TextureId};

    #[test]
    fn completed_frame_shrinks_and_loops_while_the_learner_edits() {
        let ctx = Context::default();
        crate::configure(&ctx);
        let mut app = App::new();
        app.walkthrough = Some(Box::new(Walkthrough::new(&ctx)));
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1260., 780.));
        let draw = |app: &mut App| {
            let time = ctx.input(|i| i.time) + 0.1;
            ctx.run(
                egui::RawInput {
                    time: Some(time),
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| app.draw(ctx, None),
            )
        };
        let preview = |app: &App| {
            app.walkthrough
                .as_ref()
                .unwrap()
                .guide
                .turn
                .preview
                .is_some()
        };
        let mut output = draw(&mut app);
        for _ in 0..100 {
            if preview(&app) {
                break;
            }
            output = draw(&mut app);
        }
        assert!(preview(&app));
        let texture = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Mesh(m) if m.texture_id != TextureId::default() => Some(m.texture_id),
                _ => None,
            })
            .expect("demo editor texture");
        // The captured editor's actual meshes move and shrink, including clips.
        let bounds = |out: &egui::FullOutput| {
            out.shapes
                .iter()
                .filter(|s| matches!(&s.shape, Shape::Mesh(m) if m.texture_id == texture))
                .fold(Rect::NOTHING, |rect, s| rect.union(s.clip_rect))
        };
        let mut previous = bounds(&output);
        assert!(previous.width() > 1200.);
        for _ in 0..4 {
            output = draw(&mut app);
            let smaller = bounds(&output);
            assert!(smaller.width() < previous.width() && smaller.height() < previous.height());
            assert!(
                smaller.center().x > previous.center().x
                    && smaller.center().y > previous.center().y
            );
            previous = smaller;
        }
        draw(&mut app);
        output = draw(&mut app);
        assert!(!bounds(&output).is_positive());
        let label = crate::walkthrough::tests::label_rect(&output, "Looping demo");
        assert!(label.left() > 880. && label.top() > 500.);
        assert!(!instruction_rect(&output).intersects(label));

        // The replay's spotlight surrounds a native-size field. Scaling
        // the whole editor down would also shrink the outline and text.
        for _ in 0..12 {
            output = draw(&mut app);
        }
        let tour = app.walkthrough.as_ref().unwrap();
        let player = &tour.guide.turn.preview.as_ref().unwrap().player;
        let expected = player.interest.expand2(vec2(7., 5.)).size();
        assert!(player.interest.is_positive());
        assert!(output.shapes.iter().any(|s| {
            matches!(&s.shape, Shape::Rect(r)
                if r.stroke_kind == StrokeKind::Outside
                    && r.rect.top() > label.bottom()
                    && r.rect.left() > label.left()
                    && (r.rect.size() - expected).abs().max_elem() <= 6.1
                    && s.clip_rect.contains_rect(r.rect))
        }));

        click_label(&mut app, &ctx, "New task name");
        frame(&mut app, &ctx, vec![Event::Text("My own task".into())]);
        let mut completions = 0;
        let mut finished = false;
        for _ in 0..190 {
            draw(&mut app);
            let w = app.walkthrough.as_ref().unwrap();
            let replay = w.guide.turn.preview.as_ref().unwrap();
            let tasks = &replay.player.editor.session.plan().tasks;
            if !finished && !tasks.is_empty() {
                assert_eq!(tasks[0].name, "Prepare kit");
                completions += 1;
            }
            finished = !tasks.is_empty();
            assert!(w.editor.session.plan().tasks.is_empty());
            assert_eq!(w.editor.new_task_row.as_ref().unwrap().name, "My own task");
        }
        assert!(completions >= 2);
        click_label(&mut app, &ctx, "Hide demo");
        assert!(!preview(&app));
        let editor = &app.walkthrough.as_ref().unwrap().editor;
        assert!(editor.session.plan().tasks.is_empty());
        assert_eq!(editor.new_task_row.as_ref().unwrap().name, "My own task");
    }
}
