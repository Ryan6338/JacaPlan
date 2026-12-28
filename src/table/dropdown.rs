use super::{EditFocus, cell_editor, cell_response};
use crate::theme::Palette;
use eframe::egui::{
    self, Align2, FontId, Id, Key, Modifiers, Popup, Rect, Response, Sense, Stroke, Ui, pos2, vec2,
};
use jacaplan_core::{CustomFieldId, FieldKind, Plan};

pub(crate) const ARROW_WIDTH: f32 = 23.0;

pub(crate) fn custom_values(plan: &Plan, field: CustomFieldId) -> Vec<String> {
    let Some(field_data) = plan.custom_fields.get(&field) else {
        return Vec::new();
    };
    if field_data.definition.restricted {
        field_data
            .definition
            .lookup
            .iter()
            .map(ToString::to_string)
            .collect()
    } else if field
        .spec()
        .is_some_and(|spec| spec.kind == FieldKind::Flag)
    {
        ["Yes", "No"].map(String::from).into()
    } else {
        Vec::new()
    }
}

pub(crate) fn arrow(ui: &Ui, rect: Rect, editor: Id) -> Response {
    let area = Rect::from_min_max(
        pos2((rect.right() - ARROW_WIDTH).max(rect.left()), rect.top()),
        rect.right_bottom(),
    );
    let response = cell_response(ui, area, editor.with("dropdown-arrow"), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), "Show choices")
    });
    let palette = Palette::ui(ui);
    let color = if response.hovered() {
        palette.accent
    } else {
        palette.muted
    };
    let center = area.center();
    ui.painter().with_clip_rect(rect).add(egui::Shape::line(
        vec![
            center + vec2(-4.0, -2.0),
            center + vec2(0.0, 2.0),
            center + vec2(4.0, -2.0),
        ],
        Stroke::new(1.5_f32, color),
    ));
    response
}

fn popup_id(editor: Id) -> Id {
    editor.with("dropdown-options")
}

pub(crate) fn open(ui: &Ui, editor: Id) {
    ui.ctx()
        .data_mut(|data| data.insert_temp(popup_id(editor).with("open"), true));
}

pub(super) fn take_open(ui: &Ui, editor: Id) -> bool {
    ui.ctx()
        .data_mut(|data| data.remove_temp::<bool>(popup_id(editor).with("open")))
        .unwrap_or(false)
}

fn best_match(text: &str, choices: &[String]) -> Option<usize> {
    let prefix = text.trim().to_lowercase();
    if prefix.is_empty() {
        return None;
    }
    choices
        .iter()
        .position(|choice| choice == text)
        .or_else(|| {
            choices
                .iter()
                .enumerate()
                .filter_map(|(index, choice)| {
                    let normalized = choice.to_lowercase();
                    let rank = if normalized == prefix {
                        0
                    } else if normalized.starts_with(&prefix) {
                        1
                    } else if normalized
                        .split_whitespace()
                        .any(|word| word.starts_with(&prefix))
                    {
                        2
                    } else {
                        return None;
                    };
                    Some((rank, choice.chars().count(), index))
                })
                .min()
                .map(|(_, _, index)| index)
        })
}

/// Apply the completion displayed in the editor when the user confirms the input.
pub(crate) fn complete(text: &mut String, choices: &[String]) {
    if let Some(index) = best_match(text, choices) {
        text.clone_from(&choices[index]);
    }
}

pub(crate) struct Edit {
    pub response: Response,
    pub picked: bool,
    pub keep_editing: bool,
}

pub(crate) struct EditOptions {
    pub focus: Option<EditFocus>,
    pub autocomplete: bool,
    pub font: FontId,
}

pub(super) fn text_input(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    text: &mut String,
    focus: Option<EditFocus>,
    font: FontId,
    hint: &str,
) -> egui::text_edit::TextEditOutput {
    if focus.is_some() {
        ui.memory_mut(|memory| memory.request_focus(id));
    }

    let mut text_rect = rect.shrink2(vec2(5.0, 0.0));
    text_rect.max.x = (text_rect.max.x - ARROW_WIDTH + 4.0).max(text_rect.min.x + 1.0);
    let mut output = ui
        .scope_builder(
            egui::UiBuilder::new()
                .max_rect(text_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
            |ui| {
                cell_editor(
                    ui,
                    text,
                    id,
                    text_rect.size(),
                    font,
                    egui::Margin::symmetric(4, 2),
                    hint,
                )
            },
        )
        .inner;
    if let Some(focus) = focus {
        output.cursor_range = Some(focus.place(&mut output, text, ui.ctx()));
    }
    output
}

pub(crate) fn edit(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    text: &mut String,
    choices: &[String],
    options: EditOptions,
) -> Edit {
    let EditOptions {
        focus,
        autocomplete,
        font,
    } = options;
    let popup = popup_id(id);
    let was_open = Popup::is_id_open(ui.ctx(), popup);
    let open_requested = take_open(ui, id);
    let mut output = text_input(ui, rect, id, text, focus, font.clone(), "");
    let cursor_range = output.cursor_range;
    let cursor_end = cursor_range
        .is_some_and(|range| range.is_empty() && range.primary.index == text.chars().count());

    let suggestion = if autocomplete {
        best_match(text, choices)
    } else {
        choices.iter().position(|choice| choice == text)
    };
    if autocomplete
        && output.response.has_focus()
        && cursor_end
        && let Some(choice) = suggestion.and_then(|i| choices.get(i))
    {
        let suffix = if choice.to_lowercase().starts_with(&text.to_lowercase()) {
            choice.chars().skip(text.chars().count()).collect()
        } else {
            format!(" → {choice}")
        };
        let x = output.galley_pos.x + output.galley.size().x;
        if !suffix.is_empty() {
            ui.painter().with_clip_rect(output.text_clip_rect).text(
                pos2(x, output.galley_pos.y),
                Align2::LEFT_TOP,
                suffix,
                font,
                Palette::ui(ui).muted,
            );
        }
    }

    let arrow = arrow(ui, rect, id);
    let direction = if output.response.has_focus() || was_open {
        ui.input_mut(|input| {
            if input.consume_key(Modifiers::NONE, Key::ArrowDown) {
                1
            } else if input.consume_key(Modifiers::NONE, Key::ArrowUp) {
                -1
            } else {
                0
            }
        })
    } else {
        0
    };
    let opening = open_requested || direction != 0 || arrow.clicked() && !was_open;
    if opening {
        if !output.response.has_focus() {
            output.response.request_focus();
        }
        if was_open && direction != 0 {
            let next = suggestion.map_or(0, |index| {
                (index as i32 + direction).rem_euclid(choices.len() as i32) as usize
            });
            text.clone_from(&choices[next]);
            let end = egui::text::CCursor::new(text.chars().count());
            output
                .state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    end,
                )));
            ui.ctx().request_repaint();
        }
    } else if arrow.clicked() {
        Popup::close_id(ui.ctx(), popup);
        output.response.request_focus();
    }

    if was_open && direction != 0 {
        output.state.store(ui.ctx(), id);
    }

    let mut picked = false;
    Popup::new(popup, ui.ctx().clone(), rect, ui.layer_id())
        .open_memory(opening.then_some(egui::SetOpenCommand::Bool(true)))
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .layout(egui::Layout::top_down_justified(egui::Align::Min))
        .style(crate::menu::popup_style)
        .show(|ui| {
            ui.set_min_width(rect.width().max(130.0));
            egui::ScrollArea::vertical()
                .max_height(220.0)
                .show(ui, |ui| {
                    for (index, choice) in choices.iter().enumerate() {
                        if ui
                            .selectable_label(suggestion == Some(index), choice)
                            .clicked()
                        {
                            text.clone_from(choice);
                            picked = true;
                            ui.close();
                        }
                    }
                });
        });
    if picked {
        Popup::close_id(ui.ctx(), popup);
    }
    Edit {
        response: output.response,
        picked,
        keep_editing: arrow.clicked() || Popup::is_id_open(ui.ctx(), popup),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{CentralPanel, Context, Event, PointerButton, RawInput, Shape};

    #[test]
    fn arrow_opens_the_list_and_clicking_an_option_picks_its_exact_value() {
        let ctx = Context::default();
        let id = Id::new("test-dropdown");
        let choices = ["Work", "Material", "Cost"].map(String::from);
        let rect = Rect::from_min_size(pos2(15.0, 15.0), vec2(130.0, 34.0));
        let mut text = "Work".to_owned();
        let mut editing = false;
        let mut focus = None;
        let mut picked = false;
        let mut render = |events| {
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(350.0, 300.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        if editing {
                            let font = egui::TextStyle::Body.resolve(ui.style());
                            let options = EditOptions {
                                focus: focus.take(),
                                autocomplete: true,
                                font,
                            };
                            picked |= edit(ui, rect, id, &mut text, &choices, options).picked;
                        } else if arrow(ui, rect, id).clicked() {
                            open(ui, id);
                            editing = true;
                            focus = Some(EditFocus::SelectAll);
                        }
                    });
                },
            )
        };
        let click = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        render(vec![]);
        let arrow_pos = pos2(rect.right() - ARROW_WIDTH / 2.0, rect.center().y);
        render(vec![Event::PointerMoved(arrow_pos), click(arrow_pos, true)]);
        render(vec![click(arrow_pos, false)]);
        render(vec![]);
        let output = render(vec![]);
        let material = output
            .shapes
            .iter()
            .find_map(|entry| match &entry.shape {
                Shape::Text(shape) if shape.galley.job.text == "Material" => {
                    Some(shape.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("the dropdown option is visible");
        render(vec![Event::PointerMoved(material), click(material, true)]);
        render(vec![click(material, false)]);
        assert!(picked);
        assert_eq!(text, "Material");
    }
}
