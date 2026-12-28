use crate::theme::Palette;
use eframe::egui::{
    self, Atom, Button, Color32, Context, CornerRadius, Id, Popup, PopupCloseBehavior, Response,
    RichText, Stroke, Style, TextWrapMode, Ui, UiBuilder, vec2,
};
use jacaplan::menu_layout;
use std::hash::Hash;

pub(super) fn command(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    command_styled(ui, label, enabled, control_style)
}

fn command_styled(ui: &mut Ui, label: &str, enabled: bool, style: fn(&mut Style)) -> Response {
    menu_layout::wrap_toolbar_control(ui, label, 0.0);
    ui.scope_builder(UiBuilder::new(), |ui| {
        style(ui.style_mut());
        ui.add_enabled(enabled, flat_button(label))
    })
    .inner
}

pub(super) fn tinted_command(ui: &mut Ui, label: &str, enabled: bool) -> Response {
    menu_layout::wrap_toolbar_control(ui, label, 0.0);
    ui.scope_builder(UiBuilder::new(), |ui| {
        control_style(ui.style_mut());
        let palette = Palette::ui(ui);
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = palette.selected;
        widgets.inactive.bg_stroke = Stroke::new(1.0_f32, palette.accent);
        widgets.hovered.bg_stroke = widgets.inactive.bg_stroke;
        widgets.active.bg_stroke = Stroke::new(2.0_f32, palette.accent);
        ui.add_enabled(enabled, flat_button(label).frame_when_inactive(true))
    })
    .inner
}

pub(super) fn toggle(ui: &mut Ui, label: &str, selected: bool) -> Response {
    menu_layout::wrap_toolbar_control(ui, label, 0.0);
    ui.scope_builder(UiBuilder::new(), |ui| {
        control_style(ui.style_mut());
        let palette = Palette::ui(ui);
        let button = if selected {
            Button::new(RichText::new(label).strong().color(palette.accent))
                .fill(palette.selected)
                .stroke(Stroke::NONE)
                .wrap_mode(TextWrapMode::Extend)
        } else {
            flat_button(label)
        };
        ui.add(button)
    })
    .inner
}

pub(super) fn tab(ui: &mut Ui, label: &str, selected: bool, enabled: bool) -> Response {
    menu_layout::wrap_toolbar_control(ui, label, 0.0);
    ui.scope(|ui| {
        control_style(ui.style_mut());
        let palette = Palette::ui(ui);
        let label = if selected {
            RichText::new(label).strong().color(palette.ink)
        } else {
            RichText::new(label)
        };
        let response = ui.add_enabled(
            enabled,
            Button::selectable(selected, label)
                .wrap_mode(TextWrapMode::Extend)
                .min_size(vec2(0.0, 33.0))
                .corner_radius(CornerRadius {
                    nw: 6,
                    ne: 6,
                    sw: 0,
                    se: 0,
                }),
        );
        let rect = response.rect;
        if selected {
            ui.painter().hline(
                rect.x_range(),
                rect.bottom() - 1.5,
                Stroke::new(3.0_f32, palette.accent),
            );
        }
        if response.has_focus() {
            ui.painter().rect_stroke(
                rect.shrink(1.0),
                4,
                Stroke::new(1.5_f32, palette.accent),
                egui::StrokeKind::Inside,
            );
        }
        response
    })
    .inner
}

pub(super) fn primary(ui: &mut Ui, label: &str) -> Response {
    primary_styled(ui, label, control_style)
}

fn primary_styled(ui: &mut Ui, label: &str, style: fn(&mut Style)) -> Response {
    menu_layout::wrap_toolbar_control(ui, label, 0.0);
    ui.scope_builder(UiBuilder::new(), |ui| {
        style(ui.style_mut());
        let palette = Palette::ui(ui);
        ui.visuals_mut().widgets.inactive.weak_bg_fill = palette.primary;
        ui.visuals_mut().widgets.inactive.fg_stroke.color = palette.on_primary;
        ui.visuals_mut().widgets.hovered.weak_bg_fill = palette.primary_hover;
        ui.visuals_mut().widgets.active.weak_bg_fill = palette.primary_pressed;
        ui.add(
            Button::new(RichText::new(label).strong().color(palette.on_primary))
                .wrap_mode(TextWrapMode::Extend),
        )
    })
    .inner
}

pub(super) fn dropdown(
    ui: &mut Ui,
    label: &str,
    width: f32,
    stay_open: bool,
    contents: impl FnOnce(&mut Ui),
) -> Response {
    dropdown_styled(ui, label, width, stay_open, control_style, contents)
}

fn dropdown_styled(
    ui: &mut Ui,
    label: &str,
    width: f32,
    stay_open: bool,
    style: fn(&mut Style),
    contents: impl FnOnce(&mut Ui),
) -> Response {
    wrap_dropdown(ui, label);
    let response = ui
        .scope_builder(UiBuilder::new(), |ui| {
            style(ui.style_mut());
            let palette = Palette::ui(ui);
            let arrow = Id::new("menu-chevron");
            let open = Popup::is_id_open(ui.ctx(), ui.next_auto_id().with("popup"));
            let text = RichText::new(label);
            let button = Button::new((
                if open {
                    text.color(palette.accent)
                } else {
                    text
                },
                Atom::custom(arrow, vec2(10.0, 12.0)),
            ))
            .wrap_mode(TextWrapMode::Extend);
            let button = if open {
                button.fill(palette.selected)
            } else {
                button.frame_when_inactive(false)
            };
            let result = button.atom_ui(ui);
            for (_, rect) in result.custom_rects() {
                chevron(
                    ui,
                    rect.center(),
                    if open { palette.accent } else { palette.muted },
                    open,
                );
            }
            result.response
        })
        .inner;
    let mut popup = Popup::menu(&response)
        .style(popup_style)
        .gap(6.0)
        .width(width);
    if stay_open {
        popup = popup.close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    }
    popup.show(contents);
    response
}

pub(super) mod toolbar {
    use super::{
        Response, Ui, command_styled, dropdown_styled, egui, primary_styled, toolbar_style,
    };

    pub(crate) fn project_menu_id() -> egui::Id {
        egui::Id::new("project-menu-button")
    }

    pub(crate) fn hamburger(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
        use super::{Palette, Popup, Stroke, menu_layout, popup_style, vec2};
        let (_, rect) = ui.allocate_space(vec2(36.0, menu_layout::ROW_HEIGHT));
        let response = ui.interact(rect, project_menu_id(), egui::Sense::click());
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), "Project menu")
        });
        let open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&response));
        ui.ctx()
            .accesskit_node_builder(response.id, |node| node.set_expanded(open));
        let palette = Palette::ui(ui);
        if open || response.hovered() || response.has_focus() {
            ui.painter().rect_filled(
                rect,
                0,
                if open {
                    palette.selected
                } else {
                    palette.hover
                },
            );
        }
        let stroke = Stroke::new(2.0_f32, if open { palette.accent } else { palette.ink });
        let center = rect.center();
        for offset in [-5.0, 0.0, 5.0] {
            ui.painter()
                .hline(center.x - 8.0..=center.x + 8.0, center.y + offset, stroke);
        }
        Popup::menu(&response)
            .style(popup_style)
            .gap(6.0)
            .width(240.0)
            .show(contents);
        if !open {
            response.on_hover_text("Project menu");
        }
    }

    pub(crate) fn command(ui: &mut Ui, label: &str, enabled: bool, in_menu: bool) -> Response {
        if !in_menu {
            return command_styled(ui, label, enabled, toolbar_style);
        }
        let response = super::item_with(ui, label, enabled, None, false);
        if response.clicked() {
            ui.close();
        }
        response
    }

    pub(crate) fn dropdown(
        ui: &mut Ui,
        label: &str,
        width: f32,
        contents: impl FnOnce(&mut Ui),
    ) -> Response {
        dropdown_styled(ui, label, width, false, toolbar_style, contents)
    }

    pub(crate) fn primary(ui: &mut Ui, label: &str) -> Response {
        primary_styled(ui, label, toolbar_style)
    }
}

pub(super) fn context(response: &Response, contents: impl FnOnce(&mut Ui)) {
    context_with(response, 218.0, false, contents);
}

pub(super) fn context_with(
    response: &Response,
    width: f32,
    stay_open: bool,
    contents: impl FnOnce(&mut Ui),
) {
    let mut popup = Popup::context_menu(response)
        .style(popup_style)
        .width(width);
    if stay_open {
        popup = popup.close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    }
    popup.show(contents);
}

pub(super) fn combo(id: impl Hash) -> AccessibleCombo {
    styled_combo(egui::ComboBox::from_id_salt(id))
}

pub(super) fn labeled_combo(label: &str) -> AccessibleCombo {
    styled_combo(egui::ComboBox::from_label(label)).accessible_name(label)
}

fn styled_combo(combo: egui::ComboBox) -> AccessibleCombo {
    let combo = combo
        .icon(|ui, rect, visual, open| {
            chevron(
                ui,
                rect.center(),
                if open {
                    Palette::ui(ui).accent
                } else {
                    visual.fg_stroke.color
                },
                open,
            );
        })
        .popup_style(popup_style.into());
    AccessibleCombo {
        combo,
        text: String::new(),
        name: None,
    }
}

pub(super) struct AccessibleCombo {
    combo: egui::ComboBox,
    text: String,
    name: Option<String>,
}

impl AccessibleCombo {
    pub(super) fn searchable(mut self) -> Self {
        self.combo = self
            .combo
            .height(320.)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        self
    }

    pub(super) fn selected_text(mut self, text: impl Into<egui::WidgetText>) -> Self {
        let text = text.into();
        self.text = text.text().to_owned();
        self.combo = self.combo.selected_text(text);
        self
    }

    pub(super) fn accessible_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    pub(super) fn width(mut self, width: f32) -> Self {
        self.combo = self.combo.width(width);
        self
    }

    pub(super) fn height(mut self, height: f32) -> Self {
        self.combo = self.combo.height(height);
        self
    }

    pub(super) fn truncate(mut self) -> Self {
        self.combo = self.combo.truncate();
        self
    }

    pub(super) fn show_ui<R>(
        self,
        ui: &mut Ui,
        contents: impl FnOnce(&mut Ui) -> R,
    ) -> egui::InnerResponse<Option<R>> {
        let response = menu_layout::show_combo(ui, self.combo, contents);
        ui.ctx()
            .accesskit_node_builder(response.response.id, |node| {
                node.set_label(self.name.unwrap_or_else(|| self.text.clone()));
                node.set_value(self.text);
            });
        response
    }
}

pub(super) fn item(ui: &mut Ui, label: &str) -> Response {
    item_with(ui, label, true, None, false)
}

pub(super) fn item_with(
    ui: &mut Ui,
    label: &str,
    enabled: bool,
    shortcut: Option<String>,
    destructive: bool,
) -> Response {
    let mut text = RichText::new(label);
    if destructive && enabled {
        text = text.color(Palette::ui(ui).critical_text);
    }
    let mut button = menu_row(text);
    if let Some(shortcut) = shortcut.as_deref() {
        button = button.shortcut_text(shortcut);
    }
    let response = ui.add_enabled(enabled, button);
    if let Some(shortcut) = shortcut {
        // egui otherwise joins the label and shortcut into one button name.
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_label(label);
            node.set_keyboard_shortcut(shortcut);
        });
    }
    response
}

pub(super) fn check(ui: &mut Ui, selected: &mut bool, label: &str) -> Response {
    if !egui::containers::menu::is_in_menu(ui) {
        return ui.checkbox(selected, label);
    }
    let icon = Id::new("menu-check");
    let result = menu_row(label)
        .right_text(Atom::custom(icon, vec2(14.0, 14.0)))
        .atom_ui(ui);
    let indicator = result.rect(icon);
    let mut response = result.response;
    if response.clicked() {
        *selected = !*selected;
        response.mark_changed();
    }
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::WidgetType::Checkbox,
            ui.is_enabled(),
            *selected,
            label,
        )
    });
    if let Some(rect) = indicator {
        let palette = Palette::ui(ui);
        let color = if *selected && response.enabled() {
            palette.accent
        } else {
            palette.muted
        };
        ui.painter().rect_stroke(
            rect.shrink(1.0),
            3,
            Stroke::new(1.0_f32, color),
            egui::StrokeKind::Inside,
        );
        if *selected {
            let center = rect.center();
            ui.painter().add(egui::Shape::line(
                vec![
                    center + vec2(-3.0, 0.0),
                    center + vec2(-1.0, 2.0),
                    center + vec2(3.0, -2.5),
                ],
                Stroke::new(1.4_f32, color),
            ));
        }
    }
    response
}

pub(super) fn submenu<R>(
    ui: &mut Ui,
    label: &str,
    contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<Option<R>> {
    use egui::containers::menu::{self, MenuButton, MenuConfig, SubMenuButton};
    let config = MenuConfig::find(ui).style(popup_style);
    let (response, popup) = if menu::is_in_menu(ui) {
        SubMenuButton::from_button(menu_row(label).right_text(SubMenuButton::RIGHT_ARROW))
            .config(config)
            .ui(ui, contents)
    } else {
        ui.scope_builder(UiBuilder::new(), |ui| {
            control_style(ui.style_mut());
            MenuButton::from_button(menu_row(label))
                .config(config)
                .ui(ui, contents)
        })
        .inner
    };
    egui::InnerResponse::new(popup.map(|inner| inner.inner), response)
}

fn menu_row(text: impl Into<egui::WidgetText>) -> Button<'static> {
    Button::new(text.into())
        .frame(true)
        .wrap_mode(TextWrapMode::Extend)
        .min_size(vec2(0.0, menu_layout::ROW_HEIGHT))
}

pub(super) fn divider(ui: &mut Ui) {
    ui.add_space(3.0);
    ui.separator();
    ui.add_space(3.0);
}

pub(super) fn wrap_dropdown(ui: &mut Ui, label: &str) {
    menu_layout::wrap_toolbar_control(ui, label, 10.0 + ui.spacing().item_spacing.x);
}

/// A draft can be saved to the open plan while the project file is still dirty.
pub(super) fn editor_status(ui: &mut Ui, dirty: bool, clean: &str) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        status(
            ui,
            if dirty { "Unsaved changes" } else { clean },
            dirty,
            true,
        );
    });
}

pub(super) fn save_shortcut(ui: &Ui) -> bool {
    ui.is_enabled() && ui.input_mut(|input| input.consume_shortcut(&crate::SAVE))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SaveChoice {
    Save,
    Discard,
    KeepEditing,
    Pending,
}

/// Decisions for a modal that saves a draft independently of the project.
#[derive(Default)]
pub(super) struct Editor {
    dirty: bool,
    writable: bool,
    confirming: bool,
}

impl Editor {
    pub(super) fn status(&mut self, ui: &mut Ui, dirty: bool, writable: bool, clean: &str) {
        self.dirty = dirty;
        self.writable = writable;
        editor_status(ui, dirty, clean);
    }

    pub(super) fn finish(&mut self, ctx: &Context, closing: bool) -> SaveChoice {
        if closing && !self.dirty {
            return SaveChoice::Discard;
        }
        self.confirming |= closing;
        if self.confirming {
            let modal = egui::Modal::new(Id::new("save-editor-changes")).show(ctx, |ui| {
                ui.set_width(370.0);
                save_changes(ui, "Save", self.writable)
            });
            let choice = if modal.should_close() {
                SaveChoice::KeepEditing
            } else {
                modal.inner
            };
            self.confirming = choice == SaveChoice::Pending;
            return choice;
        }
        if self.dirty && self.writable && ctx.input_mut(|i| i.consume_shortcut(&crate::SAVE)) {
            SaveChoice::Save
        } else {
            SaveChoice::Pending
        }
    }
}

pub(super) fn save_changes(ui: &mut Ui, save_label: &str, can_save: bool) -> SaveChoice {
    ui.heading("Save Changes?");
    ui.horizontal_wrapped(|ui| {
        let save = ui
            .add_enabled_ui(can_save, |ui| primary(ui, save_label))
            .inner
            .clicked();
        let discard = ui.button("Discard changes").clicked();
        let keep = ui.button("Keep editing").clicked();
        if can_save && (save || save_shortcut(ui)) {
            SaveChoice::Save
        } else if discard {
            SaveChoice::Discard
        } else if keep {
            SaveChoice::KeepEditing
        } else {
            SaveChoice::Pending
        }
    })
    .inner
}

pub(super) fn status(ui: &mut Ui, text: &str, changed: bool, saved: bool) {
    let palette = Palette::ui(ui);
    let color = if changed {
        palette.unsaved
    } else if saved {
        palette.saved
    } else {
        palette.local
    };
    // The right side of the title bar is laid out from the window controls inward.
    ui.spacing_mut().item_spacing.x = 7.0;
    ui.label(RichText::new(text).size(12.0).weak());
    let (mark, _) = ui.allocate_exact_size(vec2(7.0, 7.0), egui::Sense::hover());
    ui.painter().circle_filled(mark.center(), 2.8, color);
}

pub(super) fn shortcut(ctx: &Context, modifiers: egui::Modifiers, key: egui::Key) -> String {
    ctx.format_shortcut(&egui::KeyboardShortcut::new(modifiers, key))
}

fn control_style(style: &mut Style) {
    set_control_style(style, CornerRadius::same(6));
}

fn toolbar_style(style: &mut Style) {
    set_control_style(style, CornerRadius::ZERO);
}

fn set_control_style(style: &mut Style, radius: CornerRadius) {
    let palette = Palette::for_dark_mode(style.visuals.dark_mode);
    menu_layout::control(style);
    style.visuals.selection.bg_fill = palette.selected;
    let widgets = &mut style.visuals.widgets;
    for (state, color) in [
        (&mut widgets.inactive, Color32::TRANSPARENT),
        (&mut widgets.hovered, palette.hover),
        (&mut widgets.active, palette.pressed),
        (&mut widgets.open, palette.pressed),
    ] {
        state.weak_bg_fill = color;
        state.bg_stroke = Stroke::NONE;
        state.expansion = 0.0;
        state.corner_radius = radius;
        state.fg_stroke.color = palette.ink;
    }
}

pub(crate) fn popup_style(style: &mut Style) {
    let palette = Palette::for_dark_mode(style.visuals.dark_mode);
    control_style(style);
    menu_layout::popup(style);
    style.visuals.widgets.inactive.bg_fill = palette.panel;
    style.visuals.widgets.inactive.bg_stroke = Stroke::NONE;
    style.visuals.window_stroke = Stroke::new(1.0_f32, palette.line);
}

fn flat_button(label: &str) -> Button<'_> {
    Button::new(label)
        .wrap_mode(TextWrapMode::Extend)
        .frame_when_inactive(false)
}

pub(super) fn chevron(ui: &Ui, center: egui::Pos2, color: Color32, up: bool) {
    let direction = if up { -1.0 } else { 1.0 };
    ui.painter().add(egui::Shape::line(
        vec![
            center + vec2(-3.4, -1.4 * direction),
            center + vec2(0.0, 1.9 * direction),
            center + vec2(3.4, -1.4 * direction),
        ],
        Stroke::new(1.2_f32, color),
    ));
}

pub(super) fn optional_picker<T: Copy + Eq>(
    ui: &mut Ui,
    name: &str,
    value: &mut Option<T>,
    choices: impl Iterator<Item = (T, String)>,
) {
    let choices: Vec<_> = choices.collect();
    let selected = choices
        .iter()
        .find(|(key, _)| Some(*key) == *value)
        .map_or("None", |(_, name)| name.as_str());
    combo(name)
        .selected_text(format!("{name} · {selected}"))
        .show_ui(ui, |ui| {
            ui.selectable_value(value, None, "None");
            for (key, label) in choices {
                ui.selectable_value(value, Some(key), label);
            }
        });
}

pub(super) fn text_field(ui: &mut Ui, label: &str, value: &mut String) {
    let label = ui.label(label);
    ui.text_edit_singleline(value).labelled_by(label.id);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{self, ThemeChoice};
    use egui::{Event, FontFamily, FontId, FullOutput, Modifiers, PointerButton, RawInput};

    fn text(output: &FullOutput, label: &str) -> (egui::Rect, FontId) {
        output
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                egui::Shape::Text(text) if text.galley.job.text == label => Some((
                    egui::Rect::from_min_size(text.pos, text.galley.size()),
                    text.galley.job.sections[0].format.font_id.clone(),
                )),
                _ => None,
            })
            .unwrap_or_else(|| panic!("Menu label {label:?} is visible"))
    }

    fn click(
        draw: &mut impl FnMut(Vec<Event>) -> FullOutput,
        label: &str,
        button: PointerButton,
    ) -> FullOutput {
        let pos = text(&draw(vec![]), label).0.center();
        for pressed in [true, false] {
            draw(vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }
        draw(vec![])
    }

    #[test]
    fn menus_and_dropdowns_share_typography_and_geometry() {
        for (theme_choice, size) in [
            (ThemeChoice::Light, 14.0),
            (ThemeChoice::HighContrast, 15.0),
        ] {
            let ctx = Context::default();
            theme::apply(&ctx, theme_choice);
            let mut checked = false;
            let mut draw = |events| {
                ctx.run(
                    RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            vec2(640.0, 480.0),
                        )),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            ui.horizontal(|ui| {
                                toolbar::dropdown(ui, "Planner menu", 190.0, |ui| {
                                    item_with(ui, "Open plan", true, Some("Ctrl+O".into()), false);
                                    check(ui, &mut checked, "Show tasks");
                                    submenu(ui, "More options", |ui| {
                                        let _ = ui.selectable_label(false, "Native submenu choice");
                                    });
                                });
                                combo("planner-picker")
                                    .selected_text("Planner picker")
                                    .show_ui(ui, |ui| {
                                        let _ = ui.selectable_label(false, "Planner choice");
                                        let _ =
                                            ui.selectable_label(false, "Another planner choice");
                                    });
                                let native = egui::ComboBox::from_id_salt("native-picker")
                                    .selected_text("Native picker");
                                menu_layout::native_combo(ui, native, |ui| {
                                    let _ = ui.selectable_label(false, "Native choice");
                                    let _ = ui.selectable_label(false, "Another native choice");
                                });
                            });
                            let target = ui.label("Context target");
                            context(&target.interact(egui::Sense::click()), |ui| {
                                item(ui, "Context choice");
                            });
                        });
                    },
                )
            };
            let assert_fonts = |output: &FullOutput, labels: &[&str]| {
                for &label in labels {
                    let (_, font) = text(output, label);
                    assert_eq!(font.family, FontFamily::Proportional, "{label}");
                    assert_eq!(font.size, size, "{label}");
                }
            };
            let assert_rows = |output: &FullOutput, labels: &[&str]| {
                let rows: Vec<_> = labels.iter().map(|label| text(output, label).0).collect();
                let pitch = menu_layout::ROW_HEIGHT + menu_layout::ROW_GAP;
                for pair in rows.windows(2) {
                    assert!(
                        (pair[0].left() - pair[1].left()).abs() < 1.0,
                        "{labels:?} left edges"
                    );
                    assert!(
                        (pair[1].center().y - pair[0].center().y - pitch).abs() < 1.0,
                        "{labels:?} row spacing: {rows:?}"
                    );
                }
            };
            draw(vec![]);
            let toolbar = draw(vec![]);
            assert_fonts(
                &toolbar,
                &["Planner menu", "Planner picker", "Native picker"],
            );
            let toolbar_y = text(&toolbar, "Planner menu").0.center().y;
            for label in ["Planner picker", "Native picker"] {
                let y = text(&toolbar, label).0.center().y;
                assert!(
                    (y - toolbar_y).abs() < 1.0,
                    "{label} is centered with the toolbar menu"
                );
            }
            let menu = click(&mut draw, "Planner menu", PointerButton::Primary);
            assert_fonts(
                &menu,
                &["Open plan", "Ctrl+O", "Show tasks", "More options"],
            );
            assert_rows(&menu, &["Open plan", "Show tasks", "More options"]);
            assert!(
                (text(&menu, "Open plan").0.center().y - text(&menu, "Ctrl+O").0.center().y).abs()
                    < 1.0
            );
            click(&mut draw, "Open plan", PointerButton::Primary);
            let planner = click(&mut draw, "Planner picker", PointerButton::Primary);
            assert_fonts(&planner, &["Planner choice"]);
            assert_rows(&planner, &["Planner choice", "Another planner choice"]);
            click(&mut draw, "Planner choice", PointerButton::Primary);
            let native = click(&mut draw, "Native picker", PointerButton::Primary);
            assert_fonts(&native, &["Native choice"]);
            assert_rows(&native, &["Native choice", "Another native choice"]);
            click(&mut draw, "Native choice", PointerButton::Primary);
            let context = click(&mut draw, "Context target", PointerButton::Secondary);
            assert_fonts(&context, &["Context choice"]);
        }
    }
}
