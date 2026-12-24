//! Geometry shared by desktop menus and combo boxes.

use eframe::egui::{self, ComboBox, InnerResponse, Style, TextStyle, Ui, UiBuilder, vec2};

pub const ROW_HEIGHT: f32 = 30.0;
const PADDING_X: f32 = 9.0;
const PADDING_Y: f32 = 4.0;
pub const ROW_GAP: f32 = 2.0;

pub fn control(style: &mut Style) {
    style.spacing.interact_size.y = ROW_HEIGHT;
    style.spacing.button_padding = vec2(PADDING_X, PADDING_Y);
}

pub fn popup(style: &mut Style) {
    control(style);
    style.spacing.item_spacing = vec2(4.0, ROW_GAP);
    style.spacing.menu_margin = egui::Margin::same(7);
    style.spacing.icon_width = 14.0;
    style.spacing.icon_spacing = 8.0;
}

pub fn show_combo<R>(
    ui: &mut Ui,
    combo: ComboBox,
    contents: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<Option<R>> {
    ui.scope_builder(UiBuilder::new(), |ui| {
        control(ui.style_mut());
        // egui adds the minimum height below the label if its padding is too small.
        let content_height = ui
            .text_style_height(&TextStyle::Button)
            .max(ui.spacing().icon_width);
        ui.spacing_mut().button_padding.y = ((ROW_HEIGHT - content_height) / 2.0).max(PADDING_Y);
        combo.show_ui(ui, contents)
    })
    .inner
}

/// Show a native combo with the shared trigger and popup geometry.
pub fn native_combo<R>(
    ui: &mut Ui,
    combo: ComboBox,
    contents: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<Option<R>> {
    show_combo(ui, combo.popup_style(popup.into()), contents)
}

/// Prefer a row break before the group. Wrap its contents only when the
/// group is wider than a full toolbar row.
pub fn toolbar_group(ui: &mut Ui, id: impl std::hash::Hash, show: impl FnOnce(&mut Ui)) {
    let id = ui.make_persistent_id(id);
    let width = ui.data(|data| data.get_temp::<f32>(id));
    let left = ui.max_rect().left();
    let right = ui.max_rect().right().min(ui.clip_rect().right());
    let full_width = right - left;
    let mut remaining = ui.available_rect_before_wrap();
    remaining.set_right(right);
    let on_used_row = remaining.left() > ui.max_rect().left() + 1.0;
    if on_used_row {
        let spacing = ui.spacing().item_spacing.x;
        let divider_width = 9.0;
        if width.is_some_and(|width| width + divider_width + spacing > remaining.width()) {
            ui.end_row();
        } else {
            let (divider, _) =
                ui.allocate_exact_size(vec2(divider_width, ROW_HEIGHT), egui::Sense::hover());
            let color = ui.visuals().widgets.noninteractive.bg_stroke.color;
            ui.painter().vline(
                divider.center().x,
                divider.top() + 5.0..=divider.bottom() - 5.0,
                egui::Stroke::new(1.0_f32, color),
            );
        }
    }

    let wrap = width.is_some_and(|width| width > full_width);
    let mut available = ui.available_rect_before_wrap();
    available.set_right(right);
    let result = ui.scope_builder(
        UiBuilder::new()
            .id_salt(id)
            .max_rect(available)
            .layout(egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(wrap)),
        show,
    );
    if !wrap {
        let measured = result.response.rect.width();
        if width.is_none_or(|width| (width - measured).abs() > 0.5) {
            ui.data_mut(|data| data.insert_temp(id, measured));
            ui.ctx().request_discard("Measured schedule toolbar group");
            ui.ctx().request_repaint();
        }
    }
}

/// Scoped menu controls must decide where to start before constructing their child UI.
pub fn wrap_toolbar_control(ui: &mut Ui, label: &str, extra_width: f32) {
    if !ui.layout().main_wrap() {
        return;
    }
    let remaining = ui.available_rect_before_wrap();
    if remaining.left() <= ui.max_rect().left() + 1.0 {
        return;
    }
    let text = ui.painter().layout_no_wrap(
        label.to_owned(),
        TextStyle::Button.resolve(ui.style()),
        egui::Color32::WHITE,
    );
    if text.size().x + 2.0 * PADDING_X + extra_width > remaining.width() {
        ui.end_row();
    }
}

/// Render a native slider with the desktop control geometry and a double-click default.
pub fn slider<N: egui::emath::Numeric>(
    ui: &mut Ui,
    value: &mut N,
    range: std::ops::RangeInclusive<N>,
    default: N,
    configure: impl for<'a> FnOnce(egui::Slider<'a>) -> egui::Slider<'a>,
) -> egui::Response {
    let mut response = ui.add(configure(egui::Slider::new(value, range)));
    let id = response.id.with("default-click");
    let (pressed, released, pointer, time) = ui.input(|input| {
        (
            input.pointer.primary_pressed(),
            input.pointer.primary_released(),
            input.pointer.interact_pos(),
            input.time,
        )
    });
    if response.enabled()
        && pressed
        && response.contains_pointer()
        && let Some(pointer) = pointer
    {
        ui.data_mut(|data| {
            let second = data
                .remove_temp::<(f64, egui::Pos2)>(id)
                .is_some_and(|(last, pos)| time - last <= 0.3 && pointer.distance(pos) <= 6.0);
            data.insert_temp(id.with("reset"), second);
            if !second {
                data.insert_temp(id, (time, pointer));
            }
        });
    }
    if released
        && ui
            .data_mut(|data| data.remove_temp::<bool>(id.with("reset")))
            .unwrap_or(false)
        && response.enabled()
        && response.contains_pointer()
    {
        *value = default;
        response.mark_changed();
        ui.ctx().request_repaint();
    }
    response
}
