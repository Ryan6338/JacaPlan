use crate::theme::Palette;
use eframe::egui::{Color32, Mesh, Painter, Rect, Shape, Stroke, StrokeKind};

/// A paint-only overlay. The planner underneath still receives the first click.
pub(super) fn paint(painter: &Painter, target: Rect, halo: Rect, fade: f32) {
    let area = painter.clip_rect();
    // Soft edges keep the pointer easy to follow without drawing lines
    // between adjacent portions of the mask.
    let mut mask = Mesh::default();
    let shade = Color32::from_black_alpha((10.0 * fade) as u8);
    for band in 0..6 {
        let padding = 3.0 * band as f32;
        for strip in outside(area, target.expand(padding)) {
            for dim in outside(strip, halo.expand(padding)) {
                mask.add_colored_rect(dim, shade);
            }
        }
    }
    painter.add(Shape::mesh(mask));
    if target.is_positive() {
        ring(painter, target, fade);
    }
}

/// Keep the instruction marker and its control on the same beat.
pub(super) fn pulse(painter: &Painter) -> f32 {
    let ctx = painter.ctx();
    let (time, focused) = ctx.input(|i| (i.time, i.focused));
    if focused && ctx.style().animation_time > 0.0 {
        ctx.request_repaint_after_secs(1.0 / 30.0);
        let phase = (time / 1.6).fract() as f32 * std::f32::consts::TAU;
        0.5 - 0.5 * phase.cos()
    } else {
        0.0
    }
}

/// Animate only the paint so pointer targets and layout stay put.
pub(super) fn ring(painter: &Painter, target: Rect, fade: f32) {
    let amount = pulse(painter);
    let accent = Palette::current(painter.ctx()).accent;
    let rect = target.expand(amount * 3.0);
    painter.rect_stroke(
        rect,
        6,
        Stroke::new(
            5.0_f32,
            accent.gamma_multiply((0.12 + 0.16 * amount) * fade),
        ),
        StrokeKind::Outside,
    );
    painter.rect_stroke(
        rect,
        6,
        Stroke::new(2.0_f32, accent.gamma_multiply(fade)),
        StrokeKind::Outside,
    );
}

// Divide a rectangle around a hole. Repeating this for the pointer and the
// control keeps overlapped areas at the same brightness throughout a move.
fn outside(area: Rect, hole: Rect) -> impl Iterator<Item = Rect> {
    let hole = if hole.intersects(area) {
        area.intersect(hole)
    } else {
        Rect::from_min_max(area.min, area.min)
    };
    let (top, rest) = area.split_top_bottom_at_y(hole.top());
    let (middle, bottom) = rest.split_top_bottom_at_y(hole.bottom());
    let (left, _) = middle.split_left_right_at_x(hole.left());
    let (_, right) = middle.split_left_right_at_x(hole.right());
    [top, bottom, left, right]
        .into_iter()
        .filter(Rect::is_positive)
}
