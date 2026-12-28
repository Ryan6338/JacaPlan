use super::Demo;
use crate::{
    theme::Palette,
    walkthrough::{Step, instruction},
};
use eframe::egui::{
    Align2, Color32, FontId, Mesh, Painter, Rect, Shape, Stroke, emath::TSTransform, vec2,
};

impl Demo {
    pub(super) fn paint_overlay(
        &self,
        painter: &Painter,
        transform: TSTransform,
        now: f64,
        step: &Step,
        anchor: Rect,
    ) -> Rect {
        let area = painter.clip_rect();
        let cursor = transform * self.cursor;
        let palette = Palette::current(painter.ctx());
        let fade = if self.actions.is_empty() {
            ((0.55 - (now - self.since)) / 0.55).clamp(0.0, 1.0)
        } else {
            ((now - self.start) / 0.3).clamp(0.0, 1.0)
        } as f32;
        let target = (transform * self.interest).expand2(vec2(7.0, 5.0));
        if fade > 0.0 {
            let halo = Rect::from_center_size(cursor, vec2(24.0, 24.0));
            crate::walkthrough::spotlight::paint(painter, target, halo, fade);
        }
        let tag = self.hint.map(|hint| {
            let width = if hint.len() > 5 { 102.0 } else { 57.0 };
            let center = area
                .shrink2(vec2(width * 0.5 + 5.0, 18.0))
                .clamp(cursor + vec2(width * 0.5 + 20.0, 32.0));
            (hint, Rect::from_center_size(center, vec2(width, 26.0)))
        });
        // The corner crop shares the live lesson's text and controls.
        let card = if painter.layer_id().order == eframe::egui::Order::Tooltip {
            let anchor = anchor.union(target);
            let anchor = tag.map_or(anchor, |(_, rect)| anchor.union(rect));
            instruction::show(
                painter,
                &self.editor,
                step,
                Some(anchor),
                self.phrase,
                instruction::Mode::Demo,
            )
        } else {
            Rect::NOTHING
        };
        if fade <= 0.0 {
            return card;
        }
        let radius = if self.pressed { 10.0 } else { 17.0 };
        painter.circle_filled(cursor, radius, palette.accent.gamma_multiply(0.19 * fade));
        painter.circle_stroke(
            cursor,
            radius,
            Stroke::new(1.5_f32, palette.accent.gamma_multiply(fade)),
        );
        // Draw the arrow last so it remains distinct over text, bars and menus.
        let arrow = [
            (0., 0.),
            (2., 23.),
            (7., 17.),
            (12., 27.),
            (17., 24.),
            (12., 15.),
            (21., 15.),
            (0., 0.),
        ]
        .map(|(x, y)| cursor + vec2(x, y) * if self.pressed { 0.86 } else { 1.0 });
        let mut fill = Mesh::default();
        for &vertex in &arrow[..7] {
            fill.colored_vertex(vertex, Color32::WHITE.gamma_multiply(fade));
        }
        fill.indices
            .extend_from_slice(&[0, 1, 2, 0, 2, 5, 0, 5, 6, 2, 3, 4, 2, 4, 5]);
        painter.add(Shape::mesh(fill));
        painter.add(Shape::line(
            arrow.to_vec(),
            Stroke::new(1.8_f32, Color32::BLACK.gamma_multiply(fade)),
        ));
        if let Some((hint, rect)) = tag {
            painter.rect_filled(rect, 5, palette.primary.gamma_multiply(fade));
            painter.text(
                rect.center(),
                Align2::CENTER_CENTER,
                hint,
                FontId::proportional(14.0),
                palette.on_primary.gamma_multiply(fade),
            );
        }
        card
    }
}
