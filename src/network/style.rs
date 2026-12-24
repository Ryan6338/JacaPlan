use crate::{menu, theme::Palette};
use eframe::egui::{self, Color32, Painter, Pos2, Sense, Stroke, Ui, pos2, vec2};
use jacaplan_core::{
    NetworkBackgroundPattern, NetworkCardPattern, NetworkCardShape, NetworkCardTemplate,
    NetworkRect, Rgb, network_card_marks,
};

pub(super) fn slider<N: egui::emath::Numeric>(
    ui: &mut Ui,
    value: &mut N,
    range: std::ops::RangeInclusive<N>,
    default: N,
    configure: impl for<'a> FnOnce(egui::Slider<'a>) -> egui::Slider<'a>,
) -> egui::Response {
    let theme = ui.ctx().style();
    ui.scope(|ui| {
        ui.set_style(theme);
        jacaplan::menu_layout::control(ui.style_mut());
        ui.visuals_mut().widgets.inactive.bg_fill = Palette::ui(ui).line;
        jacaplan::menu_layout::slider(ui, value, range, default, configure)
    })
    .inner
}

pub(super) fn color(rgb: Rgb) -> Color32 {
    let [r, g, b] = rgb.0;
    Color32::from_rgb(r, g, b)
}

pub(super) fn rgb(color: Color32) -> Rgb {
    Rgb([color.r(), color.g(), color.b()])
}

pub(super) fn choose_color(ui: &mut Ui, label: &str, value: &mut Option<Rgb>, default: Color32) {
    ui.horizontal(|ui| {
        let mut enabled = value.is_some();
        let check = menu::check(ui, &mut enabled, label);
        if check.changed() {
            *value = enabled.then_some(rgb(default));
        }
        if let Some(value) = value {
            let (chip, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
            ui.painter().rect_filled(chip, 2, color(*value));
            let id = ui.id().with(("network-color", label));
            let mut hex = ui
                .data(|data| data.get_temp::<String>(id))
                .unwrap_or_else(|| value.to_string());
            let response = ui
                .add(
                    egui::TextEdit::singleline(&mut hex)
                        .id(id)
                        .desired_width(75.0)
                        .char_limit(7),
                )
                .labelled_by(check.id)
                .on_hover_text(format!("{label} as #rrggbb"));
            if response.changed()
                && let Ok(rgb) = hex.parse()
            {
                *value = rgb;
            }
            let editing = response.has_focus();
            ui.data_mut(|data| {
                if editing {
                    data.insert_temp(id, hex);
                } else {
                    data.remove::<String>(id);
                }
            });
        }
    });
}

pub(super) fn card_border(
    palette: &Palette,
    critical: bool,
    template: Option<&NetworkCardTemplate>,
    match_border: bool,
) -> Color32 {
    let fallback = if critical {
        palette.critical
    } else if match_border {
        palette.muted
    } else {
        palette.line
    };
    template
        .and_then(|template| template.border)
        .map_or(fallback, color)
}

pub(super) fn paint_card_frame(
    painter: &Painter,
    rect: egui::Rect,
    scale: f32,
    shape: NetworkCardShape,
    pattern: NetworkCardPattern,
    fill: Rgb,
    stroke: Stroke,
) {
    let logical = NetworkRect {
        x: 0.0,
        y: 0.0,
        width: rect.width() / scale,
        height: rect.height() / scale,
    };
    let to_screen = |[x, y]: [f32; 2]| rect.min + vec2(x, y) * scale;
    let background = if pattern == NetworkCardPattern::Hollow {
        Color32::TRANSPARENT
    } else {
        color(fill)
    };
    let mark = color(fill.blend(fill.contrast_ink(), 0.16));
    let draw_pattern = || {
        network_card_marks(pattern, logical, shape, |a, b, width| {
            painter.line_segment(
                [to_screen(a), to_screen(b)],
                Stroke::new(width * scale, mark),
            );
        })
    };
    if let Some(radius) = shape.corner_radius(logical) {
        let radius = (radius * scale).round().min(255.0) as u8;
        painter.rect_filled(rect, radius, background);
        draw_pattern();
        painter.rect_stroke(rect, radius, stroke, egui::StrokeKind::Inside);
    } else {
        let outline: Vec<_> = shape.outline(logical).into_iter().map(to_screen).collect();
        painter.add(egui::Shape::convex_polygon(
            outline.clone(),
            background,
            Stroke::NONE,
        ));
        draw_pattern();
        painter.add(egui::Shape::closed_line(outline, stroke));
    }
}

pub(super) fn paint_background(
    painter: &Painter,
    origin: Pos2,
    scale: f32,
    fill: Color32,
    pattern: NetworkBackgroundPattern,
) {
    if pattern == NetworkBackgroundPattern::Plain {
        return;
    }
    let clip = painter.clip_rect();
    let fill = rgb(fill);
    let mark = color(fill.blend(fill.contrast_ink(), 0.13));
    let pitch = NetworkBackgroundPattern::PITCH * scale;
    let ticks = |origin: f32, min: f32, max: f32| {
        let first = ((min - origin) / pitch).ceil() as i32;
        let last = ((max - origin) / pitch).floor() as i32;
        (first..=last).map(move |index| origin + index as f32 * pitch)
    };
    let rows = ticks(origin.y, clip.top(), clip.bottom());
    match pattern {
        NetworkBackgroundPattern::Plain => {}
        NetworkBackgroundPattern::Grid => {
            let stroke = Stroke::new(1.0_f32, mark);
            for x in ticks(origin.x, clip.left(), clip.right()) {
                painter.vline(x, clip.y_range(), stroke);
            }
            for y in rows {
                painter.hline(clip.x_range(), y, stroke);
            }
        }
        NetworkBackgroundPattern::Dots => {
            for y in rows {
                for x in ticks(origin.x, clip.left(), clip.right()) {
                    painter.circle_filled(pos2(x, y), 1.2 * scale, mark);
                }
            }
        }
    }
}
