//! Task Mode cell graphic: a bar with an arrow for automatic tasks and a pin for manual ones.

use crate::theme::Palette;
use eframe::egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};
use jacaplan_core::TaskMode;

const WIDTH: f32 = 18.0;

/// Paints the glyph at the left of `cell` and returns the label inset after it.
pub(super) fn paint(painter: &Painter, cell: Rect, mode: TaskMode, palette: &Palette) -> f32 {
    let center = pos2(cell.left() + 8.0 + WIDTH / 2.0, cell.center().y);
    painter.extend(shapes(center, mode, palette));
    8.0 + WIDTH + 6.0
}

fn shapes(center: Pos2, mode: TaskMode, palette: &Palette) -> Vec<Shape> {
    match mode {
        TaskMode::Automatic => {
            let color = palette.accent;
            let bar = Rect::from_center_size(center - vec2(2.0, 0.0), vec2(WIDTH - 6.0, 6.0));
            vec![
                Shape::rect_filled(bar, 2.0, color),
                Shape::convex_polygon(
                    vec![
                        pos2(bar.right() - 1.0, center.y - 5.0),
                        pos2(bar.right() + 6.0, center.y),
                        pos2(bar.right() - 1.0, center.y + 5.0),
                    ],
                    color,
                    Stroke::NONE,
                ),
            ]
        }
        TaskMode::Manual => pin(center, palette.unsaved, true),
        TaskMode::Placeholder => pin(center, palette.muted, false),
    }
}

fn pin(center: Pos2, color: Color32, filled: bool) -> Vec<Shape> {
    let head = center - vec2(0.0, 3.0);
    let stroke = Stroke::new(1.6_f32, color);
    let fill = if filled { color } else { Color32::TRANSPARENT };
    vec![
        Shape::line_segment([head + vec2(0.0, 4.0), head + vec2(0.0, 10.0)], stroke),
        Shape::circle_filled(head, 4.2, fill),
        Shape::circle_stroke(head, 4.2, stroke),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colors(mode: TaskMode) -> Vec<Color32> {
        shapes(pos2(20.0, 10.0), mode, &Palette::LIGHT)
            .into_iter()
            .filter_map(|shape| match shape {
                Shape::Rect(rect) => Some(rect.fill),
                Shape::Path(path) => Some(path.fill),
                Shape::Circle(circle) if circle.fill != Color32::TRANSPARENT => Some(circle.fill),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn modes_have_distinct_glyphs() {
        let palette = &Palette::LIGHT;
        assert!(
            colors(TaskMode::Automatic)
                .iter()
                .all(|&c| c == palette.accent)
        );
        assert_eq!(colors(TaskMode::Manual), vec![palette.unsaved]);
        assert!(
            colors(TaskMode::Placeholder).is_empty(),
            "placeholder pin is hollow"
        );
    }

    #[test]
    fn gantt_task_mode_column_paints_pin_and_bar() {
        use eframe::egui::{Context, epaint::ClippedShape};
        use jacaplan_core::{Command, GanttField, ManualSchedule, TaskId};
        let ctx = Context::default();
        crate::theme::configure(&ctx);
        let mut app = crate::tests::example_app();
        let timing = app.session.schedule().rows[2].clone();
        assert!(app.command(Command::SetManualSchedule {
            id: TaskId(3),
            schedule: Some(ManualSchedule::from_timing(&timing)),
        }));
        app.board_layout.view.columns = [
            false, true, false, false, false, false, false, false, false, false,
        ];
        app.board_layout.view.task_columns = vec![crate::gantt_fields::column(GanttField::Mode)];
        app.board_layout.refresh_view();
        let output = crate::tests::frame(&mut app, &ctx, vec![]);
        let palette = Palette::for_dark_mode(ctx.theme() == eframe::egui::Theme::Dark);
        let filled = |color| {
            output
                .shapes
                .iter()
                .any(|ClippedShape { shape, .. }| match shape {
                    Shape::Circle(circle) => circle.fill == color,
                    Shape::Rect(rect) => rect.fill == color && rect.rect.height() <= 6.0,
                    _ => false,
                })
        };
        assert!(filled(palette.unsaved), "manual task shows a filled pin");
        assert!(filled(palette.accent), "automatic tasks show a bar");
    }
}
