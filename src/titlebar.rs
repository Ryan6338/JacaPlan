//! The planner's root window. Dialog viewports keep their system frames.
use crate::theme::{self, Palette};
use eframe::egui::{
    self, Align, Context, CursorIcon, Layout, Pos2, Rect, ResizeDirection, Sense, Stroke, Ui,
    ViewportBuilder, ViewportCommand, pos2, vec2,
};

#[cfg(windows)]
mod windows;

const HEIGHT: f32 = 30.0;
const BUTTON_WIDTH: f32 = 42.0;
pub(super) const VERSION: &str = concat!("v", env!("CARGO_PKG_VERSION"));

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    System,
    Integrated,
    Custom,
}

fn mode() -> Mode {
    static MODE: std::sync::OnceLock<Mode> = std::sync::OnceLock::new();
    *MODE.get_or_init(|| {
        if !cfg!(test) && std::env::var("JACAPLAN_TITLEBAR").as_deref() == Ok("system") {
            Mode::System
        } else if cfg!(target_os = "macos") {
            Mode::Integrated
        } else if cfg!(any(windows, target_os = "linux")) {
            Mode::Custom
        } else {
            Mode::System
        }
    })
}

pub(super) fn viewport() -> ViewportBuilder {
    // Allow the desktop to tile the planner on half of a 1280-point display.
    let builder = jacaplan::windowing::viewport([1260.0, 780.0], [640.0, 560.0]);
    match mode() {
        Mode::Custom => builder.with_decorations(false),
        Mode::Integrated => builder
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false)
            .with_titlebar_buttons_shown(true),
        Mode::System => builder,
    }
}

#[cfg(windows)]
pub(super) fn install(cc: &eframe::CreationContext<'_>) {
    if mode() == Mode::Custom {
        windows::install(cc);
    }
}

fn native_frame() -> bool {
    #[cfg(windows)]
    return windows::installed();
    #[cfg(not(windows))]
    false
}

fn caption_id() -> egui::Id {
    egui::Id::new("titlebar-caption")
}

fn client_caption(ctx: &Context) -> bool {
    !native_frame()
        || ctx.memory(|m| m.top_modal_layer().is_some())
        || egui::Popup::is_any_open(ctx)
}

/// The toolbar returns the unused space between its left and right groups.
/// Never put a drag target underneath a menu, disabled button or tab.
pub(super) fn show(
    ctx: &Context,
    title: &str,
    updates: &crate::updates::Updates,
    toolbar: impl FnOnce(&mut Ui) -> Rect,
) {
    let mode = mode();
    let (fullscreen, maximized) = ctx.input(|i| {
        (
            i.viewport().fullscreen == Some(true),
            i.viewport().maximized == Some(true),
        )
    });
    let palette = Palette::current(ctx);
    let mut drag = Rect::NOTHING;
    let mut maximize = Rect::NOTHING;
    egui::TopBottomPanel::top("titlebar")
        .exact_height(HEIGHT)
        .frame(egui::Frame::new().fill(palette.panel))
        .show(ctx, |ui| {
            let mut row = ui.max_rect();
            if !fullscreen {
                match mode {
                    Mode::Integrated => row.min.x += 82.0 / ctx.zoom_factor(),
                    Mode::Custom => {
                        let width = BUTTON_WIDTH.min(row.width() / 9.0);
                        row.max.x -= 3.0 * width;
                        maximize = buttons(ui, row.right(), width, maximized);
                    }
                    Mode::System => {}
                }
            }
            let mut version = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(row.shrink2(vec2(4.0, 0.0)))
                    .layout(Layout::right_to_left(Align::Center)),
            );
            version.spacing_mut().item_spacing.x = 3.0;
            updates.version_button(&mut version);
            version.set_style(ui.style().clone());
            version.spacing_mut().item_spacing.x = 3.0;
            crate::about::controls(&mut version, ui.max_rect().center().x, title);
            row.max.x = version.available_rect_before_wrap().right() - 5.0;
            let mut content = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(row)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            content.set_clip_rect(row.intersect(ui.clip_rect()));
            content.spacing_mut().item_spacing.x = 3.0;
            let gap = toolbar(&mut content).intersect(row);
            if mode != Mode::System && gap.width() > 0.0 {
                paint_title(ui, gap, title);
                if !fullscreen {
                    drag = gap;
                    if client_caption(ctx) {
                        let response = ui.interact(gap, caption_id(), Sense::click_and_drag());
                        if response.double_clicked() {
                            ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
                        } else if response.drag_started_by(egui::PointerButton::Primary) {
                            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                        }
                    }
                }
            }
        });
    #[cfg(windows)]
    windows::update(ctx, drag, maximize, fullscreen);
    #[cfg(not(windows))]
    let _ = (drag, maximize);
}

fn paint_title(ui: &Ui, gap: Rect, title: &str) {
    let gap = gap.shrink2(vec2(6.0, 0.0));
    if gap.width() <= 0.0 {
        return;
    }
    // Keep the title centred when possible. In a narrow tile, slide it into
    // the available gap so the save status cannot crowd it out completely.
    let center = ui.max_rect().center();
    let centered_width = 2.0 * (center.x - gap.left()).min(gap.right() - center.x);
    let width = centered_width.max(120.0).min(gap.width());
    let palette = Palette::ui(ui);
    let color = if ui.input(|i| i.focused) {
        palette.ink
    } else {
        palette.muted
    };
    let mut job = egui::text::LayoutJob::simple_singleline(
        title.to_owned(),
        egui::TextStyle::Button.resolve(ui.style()),
        color,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    let text = ui.painter().layout_job(job);
    let mut pos = center - text.size() * 0.5;
    pos.x = pos.x.min(gap.right() - text.size().x).max(gap.left());
    ui.painter().with_clip_rect(gap).galley(pos, text, color);
}

fn buttons(ui: &mut Ui, left: f32, width: f32, maximized: bool) -> Rect {
    let palette = Palette::ui(ui);
    let thickness: f32 = if theme::choice::current().high_visibility() {
        2.0
    } else {
        1.2
    };
    let mut maximize = Rect::NOTHING;
    for (index, (label, command)) in [
        ("Minimize", ViewportCommand::Minimized(true)),
        (
            if maximized { "Restore" } else { "Maximize" },
            ViewportCommand::Maximized(!maximized),
        ),
        ("Close", ViewportCommand::Close),
    ]
    .into_iter()
    .enumerate()
    {
        let rect = Rect::from_min_size(
            pos2(left + index as f32 * width, ui.max_rect().top()),
            vec2(width, HEIGHT),
        );
        let response = ui.interact(rect, ui.id().with(index), Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
        let hover = response.hovered() || response.has_focus();
        #[cfg(windows)]
        let hover = hover || (index == 1 && windows::max_hovered());
        if index == 1 {
            maximize = rect;
        }
        let painter = ui.painter();
        if hover {
            let fill = if response.is_pointer_button_down_on() {
                palette.pressed
            } else {
                palette.hover
            };
            painter.rect_filled(rect, 0, fill);
        }
        let stroke = Stroke::new(
            thickness,
            if index == 2 && hover {
                palette.critical_text
            } else {
                palette.ink
            },
        );
        let icon = Rect::from_center_size(rect.center(), vec2(10.0, 10.0));
        match index {
            0 => {
                painter.hline(icon.x_range(), icon.center().y, stroke);
            }
            1 => {
                let mut front = icon;
                if maximized {
                    front.min.y += 2.5;
                    front.max.x -= 2.5;
                    painter
                        .line_segment([icon.left_top() + vec2(2.5, 0.0), icon.right_top()], stroke);
                    painter.line_segment(
                        [icon.right_top(), icon.right_bottom() - vec2(0.0, 2.5)],
                        stroke,
                    );
                }
                painter.rect_stroke(front, 0, stroke, egui::StrokeKind::Inside);
            }
            _ => {
                painter.line_segment([icon.left_top(), icon.right_bottom()], stroke);
                painter.line_segment([icon.left_bottom(), icon.right_top()], stroke);
            }
        }
        if response.on_hover_text(label).clicked() {
            // eframe delivers a regular close request next frame. The active
            // editor can cancel it for unsaved work just like Alt+F4.
            ui.ctx().send_viewport_cmd(command);
        }
    }
    maximize
}

fn edge(rect: Rect, pos: Pos2, border: f32) -> Option<ResizeDirection> {
    use ResizeDirection::*;
    if !rect.contains(pos) {
        return None;
    }
    let left = pos.x < rect.left() + border;
    let right = pos.x >= rect.right() - border;
    let top = pos.y < rect.top() + border;
    let bottom = pos.y >= rect.bottom() - border;
    match (left, right, top, bottom) {
        (true, _, true, _) => Some(NorthWest),
        (_, true, true, _) => Some(NorthEast),
        (true, _, _, true) => Some(SouthWest),
        (_, true, _, true) => Some(SouthEast),
        (true, ..) => Some(West),
        (_, true, ..) => Some(East),
        (_, _, true, _) => Some(North),
        (_, _, _, true) => Some(South),
        _ => None,
    }
}

fn client_resize(viewport: &egui::ViewportInfo) -> bool {
    mode() == Mode::Custom
        && !native_frame()
        && viewport.maximized != Some(true)
        && viewport.fullscreen != Some(true)
}

/// Let the window manager take a press before egui dispatches it to a widget.
fn take_window_press(
    ctx: &Context,
    input: &mut egui::RawInput,
    command_at: impl Fn(Pos2) -> Option<ViewportCommand>,
) -> bool {
    let mut handled = false;
    input.events.retain(|event| {
        if let egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            ..
        } = event
            && let Some(command) = command_at(*pos)
        {
            ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, command);
            handled = true;
            return false;
        }
        true
    });
    handled
}

/// A modal blocks the normal caption widget. Use its last visible bounds so
/// a drag can still start without clicking the dialog backdrop.
pub(super) fn take_popup_drag(ctx: &Context, input: &mut egui::RawInput) -> bool {
    if input.viewport().fullscreen == Some(true) {
        return false;
    }
    let resize_rect = input
        .screen_rect
        .filter(|_| client_resize(input.viewport()));
    take_window_press(ctx, input, |pos| {
        let caption = ctx.read_response(caption_id())?;
        if !caption.interact_rect.contains(pos)
            || resize_rect.is_some_and(|rect| edge(rect, pos, 4.0 / ctx.zoom_factor()).is_some())
        {
            return None;
        }
        // A tall dialog or one of its menus can cover part of the caption.
        let covered = ctx.memory(|m| {
            m.layer_id_at(pos)
                .filter(|layer| layer.order > caption.layer_id.order)
                .and_then(|layer| m.area_rect(layer.id))
                .is_some_and(|rect| rect.contains(pos))
        });
        (!covered).then_some(ViewportCommand::StartDrag)
    })
}

/// Take the press before egui can send it to a control touching the border.
pub(super) fn resize_input(ctx: &Context, input: &mut egui::RawInput) {
    if input.viewport_id != egui::ViewportId::ROOT || !client_resize(input.viewport()) {
        return;
    }
    let Some(rect) = input.screen_rect else {
        return;
    };
    take_window_press(ctx, input, |pos| {
        edge(rect, pos, 4.0 / ctx.zoom_factor()).map(ViewportCommand::BeginResize)
    });
}

pub(super) fn resize_cursor(ctx: &Context) {
    use ResizeDirection::*;
    let border = 4.0 / ctx.zoom_factor();
    if let Some(direction) = ctx.input(|i| {
        if !client_resize(i.viewport()) || i.pointer.any_down() {
            return None;
        }
        edge(i.screen_rect(), i.pointer.hover_pos()?, border)
    }) {
        ctx.set_cursor_icon(match direction {
            North | South => CursorIcon::ResizeVertical,
            East | West => CursorIcon::ResizeHorizontal,
            NorthEast | SouthWest => CursorIcon::ResizeNeSw,
            NorthWest | SouthEast => CursorIcon::ResizeNwSe,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resize_targets_are_limited_to_the_window_border() {
        use ResizeDirection::*;
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(820.0, 560.0));
        for (x, y, direction) in [
            (1.0, 1.0, NorthWest),
            (400.0, 1.0, North),
            (819.0, 1.0, NorthEast),
            (1.0, 270.0, West),
            (819.0, 270.0, East),
            (1.0, 559.0, SouthWest),
            (400.0, 559.0, South),
            (819.0, 559.0, SouthEast),
        ] {
            assert_eq!(edge(rect, pos2(x, y), 4.0), Some(direction));
        }
        assert_eq!(edge(rect, pos2(800.0, 15.0), 4.0), None);
        assert_eq!(edge(rect, pos2(-1.0, 15.0), 4.0), None);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn resize_presses_bypass_the_toolbar_only_while_windowed() {
        let ctx = Context::default();
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(820.0, 560.0))),
            ..Default::default()
        };
        let press = egui::Event::PointerButton {
            pos: pos2(815.0, 2.0),
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        };
        let root = egui::ViewportId::ROOT;
        input.events.push(press);
        input.viewports.get_mut(&root).unwrap().maximized = Some(true);
        resize_input(&ctx, &mut input);
        assert_eq!(input.events.len(), 1);
        input.viewports.get_mut(&root).unwrap().maximized = Some(false);
        resize_input(&ctx, &mut input);
        assert!(input.events.is_empty());
        let out = ctx.run(input, |_| {});
        assert!(
            out.viewport_output[&root]
                .commands
                .contains(&ViewportCommand::BeginResize(ResizeDirection::North))
        );
    }
}
