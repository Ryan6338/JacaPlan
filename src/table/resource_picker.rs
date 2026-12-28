//! Resource choices shared by assignment cells, owner fields and dialog menus.
use super::{EditFocus, dropdown};
use eframe::egui::{self, FontId, Id, Key, Modifiers, Popup, Rect, Ui};
use jacaplan_core::{Plan, Resource, ResourceId, TaskId};
use std::{collections::HashSet, ops::Range};

pub(crate) struct Choice<T> {
    label: String,
    id: Option<ResourceId>,
    value: T,
}

impl<T> Choice<T> {
    pub(crate) fn new(label: String, value: T) -> Self {
        Self {
            label,
            id: None,
            value,
        }
    }

    pub(crate) fn resource(resource: &Resource, value: T) -> Self {
        Self {
            label: resource.name.clone(),
            id: Some(resource.id),
            value,
        }
    }
}

fn ranked<T>(choices: Vec<Choice<T>>, query: &str) -> Vec<Choice<T>> {
    let query = query.trim().to_lowercase();
    let mut matches: Vec<_> = choices
        .into_iter()
        .filter_map(|choice| {
            let name = choice.label.to_lowercase();
            let number = choice
                .id
                .filter(|_| query.starts_with('#'))
                .map(|id| format!("#{id}"));
            let rank = if name == query || number.as_deref() == Some(query.as_str()) {
                0
            } else if name.starts_with(&query) || number.is_some_and(|id| id.starts_with(&query)) {
                1
            } else if name.split_whitespace().any(|word| word.starts_with(&query)) {
                2
            } else if name.contains(&query) {
                3
            } else {
                return None;
            };
            Some((rank, name, choice))
        })
        .collect();
    matches.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    for i in 0..matches.len() {
        let duplicate = (i > 0 && matches[i - 1].1 == matches[i].1)
            || matches
                .get(i + 1)
                .is_some_and(|next| matches[i].1 == next.1);
        if duplicate && let Some(id) = matches[i].2.id {
            matches[i].2.label.push_str(&format!(" · #{id}"));
        }
    }
    matches.into_iter().map(|(_, _, choice)| choice).collect()
}

fn direction(ui: &Ui) -> i32 {
    ui.input_mut(|i| {
        if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
            1
        } else if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
            -1
        } else {
            0
        }
    })
}

#[derive(Default, Clone)]
struct Selection {
    index: usize,
    query: String,
}

impl Selection {
    fn update(&mut self, query: &str, count: usize, delta: i32) -> bool {
        let reset = self.query != query || self.index >= count;
        if reset {
            self.index = 0;
            self.query = query.to_owned();
        }
        if delta != 0 && count > 0 {
            self.index = (self.index as i32 + delta).rem_euclid(count as i32) as usize;
        }
        reset || delta != 0
    }

    fn rows<T>(&self, ui: &mut Ui, choices: &[Choice<T>], scroll: bool) -> Option<usize> {
        if choices.is_empty() {
            ui.weak("No matching resources");
        }
        for (index, choice) in choices.iter().enumerate() {
            let selected = self.index == index;
            let row = ui.selectable_label(selected, &choice.label);
            if selected && scroll {
                row.scroll_to_me(None);
            }
            if row.clicked() {
                return Some(index);
            }
        }
        None
    }
}

#[derive(Clone, Default)]
struct Search {
    text: String,
    selection: Selection,
    last_frame: Option<u64>,
}

/// Called inside a searchable combo. Keep search separate from the saved selection.
pub(crate) fn search<T>(ui: &mut Ui, choices: Vec<Choice<T>>) -> Option<T> {
    let id = ui.make_persistent_id("resource-search");
    let frame = ui.ctx().cumulative_frame_nr();
    let mut search = ui
        .data_mut(|d| d.remove_temp::<Search>(id))
        .unwrap_or_default();
    let opening = search.last_frame.is_none_or(|n| frame > n + 1);
    if opening {
        search = Search::default();
    }
    // The first pass measures the popup with its widgets disabled.
    if ui.is_enabled() && !ui.input(|i| i.pointer.any_down()) {
        ui.memory_mut(|m| m.request_focus(id));
    }
    search.last_frame = Some(frame);
    let delta = direction(ui);
    let enter = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    ui.add(
        egui::TextEdit::singleline(&mut search.text)
            .id(id)
            .hint_text("Search resources")
            .desired_width(210.0)
            .return_key(None),
    );
    let mut matches = ranked(choices, &search.text);
    let scroll = search.selection.update(&search.text, matches.len(), delta);
    let picked = egui::ScrollArea::vertical()
        .max_height(220.)
        .show(ui, |ui| {
            search.selection.rows(ui, &matches, opening || scroll)
        })
        .inner
        .or_else(|| (enter && !matches.is_empty()).then_some(search.selection.index));
    if let Some(index) = picked {
        ui.close();
        return Some(matches.swap_remove(index).value);
    }
    ui.data_mut(|d| d.insert_temp(id, search));
    None
}

pub(crate) fn optional(
    ui: &mut Ui,
    name: &str,
    value: &mut Option<ResourceId>,
    resources: impl Iterator<Item = (ResourceId, String)>,
) {
    let choices: Vec<_> = std::iter::once(Choice::new("None".into(), None))
        .chain(resources.map(|(id, label)| Choice {
            label,
            id: Some(id),
            value: Some(id),
        }))
        .collect();
    let selected = choices
        .iter()
        .find(|c| c.value == *value)
        .map_or("None", |c| c.label.as_str());
    crate::menu::combo(name)
        .selected_text(format!("{name} · {selected}"))
        .searchable()
        .show_ui(ui, |ui| {
            if let Some(selected) = search(ui, choices) {
                *value = selected;
            }
        });
}

pub(crate) enum Field<'a> {
    /// Task Usage only adds assignments. Gantt and Task Information edit the whole list.
    Assignments(&'a Plan, Option<TaskId>),
    Owner(&'a [String]),
}

// egui cursor positions count characters. Replace just the name under the caret,
// leaving other assignments, whitespace and bracketed amounts intact.
fn name_range(text: &str, cursor: usize) -> Range<usize> {
    let cursor = text
        .char_indices()
        .nth(cursor)
        .map_or(text.len(), |(i, _)| i);
    let start = text[..cursor].rfind([',', ';']).map_or(0, |i| i + 1);
    let token = text[start..].split([',', ';', '[']).next().unwrap();
    let name = token.trim_start();
    let start = start + token.len() - name.len();
    start..start + name.trim_end().len()
}

impl Field<'_> {
    fn choices(&self, text: &str, range: Range<usize>) -> Vec<Choice<()>> {
        let (plan, task) = match self {
            Self::Assignments(plan, task) => (plan, task),
            Self::Owner(labels) => {
                return labels.iter().map(|s| Choice::new(s.clone(), ())).collect();
            }
        };
        let assigned = task.and_then(|id| crate::gantt_fields::task_assignments(plan, id));
        let other: HashSet<_> = text[..range.start]
            .split([',', ';'])
            .chain(text[range.end..].split([',', ';']))
            .map(|s| s.split('[').next().unwrap().trim().to_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        plan.resources
            .pool
            .values()
            .filter(|r| {
                !r.budget
                    && assigned.is_none_or(|a| !a.contains_key(&r.id))
                    && (other.is_empty()
                        || !other.contains(&r.name.to_lowercase())
                            && !other.contains(&format!("#{}", r.id)))
            })
            .map(|r| Choice::resource(r, ()))
            .collect()
    }
}

pub(crate) struct Cell {
    pub focus: Option<EditFocus>,
    pub font: FontId,
    pub step: Option<(i32, i32)>,
}

pub(crate) fn edit(
    ui: &mut Ui,
    rect: Rect,
    id: Id,
    text: &mut String,
    field: Field<'_>,
    cell: Cell,
) -> dropdown::Edit {
    let Cell { focus, font, step } = cell;
    let delta = if focus.is_some() || ui.memory(|m| m.has_focus(id)) {
        direction(ui)
    } else {
        0
    };
    let hint = if matches!(field, Field::Owner(_)) {
        "Owner"
    } else {
        "Name [50%], #ID"
    };
    let output = dropdown::text_input(ui, rect, id, text, focus, font, hint);
    let arrow = dropdown::arrow(ui, rect, id);
    let requested = dropdown::take_open(ui, id) || arrow.clicked();
    // Tabbing through a blank cell must not assign the first resource.
    if matches!(step, Some((0, _))) {
        Popup::close_id(ui.ctx(), id.with("resource-choices"));
        return dropdown::Edit {
            response: output.response,
            picked: false,
            keep_editing: false,
        };
    }
    field.show(
        ui,
        rect,
        text,
        output,
        Input {
            delta,
            confirm: step.is_some(),
            requested,
            starting: focus.is_some(),
        },
    )
}

pub(crate) fn task_field(ui: &mut Ui, id: Id, text: &mut String, plan: &Plan) -> egui::Response {
    let focused = ui.memory(|m| m.has_focus(id));
    let delta = if focused { direction(ui) } else { 0 };
    let confirm = focused && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    let output = egui::TextEdit::singleline(text)
        .id(id)
        .hint_text("Name [50%], #ID")
        .desired_width(f32::INFINITY)
        .return_key(None)
        .show(ui);
    let rect = output.response.rect;
    let starting = output.response.gained_focus();
    Field::Assignments(plan, None)
        .show(
            ui,
            rect,
            text,
            output,
            Input {
                delta,
                confirm,
                requested: false,
                starting,
            },
        )
        .response
}

struct Input {
    delta: i32,
    confirm: bool,
    requested: bool,
    starting: bool,
}

impl Field<'_> {
    fn show(
        &self,
        ui: &mut Ui,
        rect: Rect,
        text: &mut String,
        mut output: egui::text_edit::TextEditOutput,
        input: Input,
    ) -> dropdown::Edit {
        let mut response = output.response;
        let id = response.id;
        let popup = id.with("resource-choices");
        let was_open = Popup::is_id_open(ui.ctx(), popup);
        let Input {
            delta,
            confirm,
            requested,
            starting,
        } = input;
        let changed = response.changed();
        let visible = ui.is_enabled()
            && (if requested {
                !was_open
            } else {
                delta != 0 || was_open || changed || starting || response.clicked()
            });
        let mut picked = false;
        if visible {
            let cursor = output
                .state
                .cursor
                .char_range()
                .map_or_else(|| text.chars().count(), |c| c.primary.index);
            let range = match self {
                Self::Assignments(..) => name_range(text, cursor),
                Self::Owner(_) => 0..text.len(),
            };
            let mut selection = ui
                .data_mut(|d| d.remove_temp::<Selection>(popup))
                .filter(|_| was_open && !starting)
                .unwrap_or_default();
            let query = if requested
                || (was_open && !changed && selection.query.is_empty() && !response.clicked())
            {
                ""
            } else {
                &text[range.clone()]
            };
            let matches = ranked(self.choices(text, range.clone()), query);
            let scroll = selection.update(query, matches.len(), delta);
            let mut pick = None;
            if confirm {
                if !matches.is_empty() && (was_open || changed) {
                    pick = Some(selection.index);
                }
            } else if !(changed && text.is_empty()) {
                Popup::new(popup, ui.ctx().clone(), rect, ui.layer_id())
                    .open_memory(Some(egui::SetOpenCommand::Bool(true)))
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .layout(egui::Layout::top_down_justified(egui::Align::Min))
                    .style(crate::menu::popup_style)
                    .width(rect.width().clamp(210., 360.))
                    .show(|ui| {
                        ui.set_min_width(ui.available_width());
                        egui::ScrollArea::vertical()
                            .max_height(220.)
                            .show(ui, |ui| {
                                pick = selection.rows(ui, &matches, scroll || !was_open);
                            });
                    });
                ui.data_mut(|d| d.insert_temp(popup, selection));
            } else {
                Popup::close_id(ui.ctx(), popup);
            }
            if let Some(index) = pick {
                let item = &matches[index];
                let replacement = match (self, item.id) {
                    (Self::Assignments(plan, _), Some(id)) => {
                        crate::gantt_fields::resource_input(plan, &plan.resources.pool[&id])
                    }
                    _ => item.label.clone(),
                };
                let end = text[..range.start].chars().count() + replacement.chars().count();
                text.replace_range(range, &replacement);
                response.mark_changed();
                output
                    .state
                    .cursor
                    .set_char_range(Some(egui::text::CCursorRange::one(
                        egui::text::CCursor::new(end),
                    )));
                output.state.store(ui.ctx(), id);
                picked = true;
            }
        }
        if !visible || picked || confirm {
            Popup::close_id(ui.ctx(), popup);
        }
        let keep_editing = requested || Popup::is_id_open(ui.ctx(), popup);
        if keep_editing && !response.has_focus() {
            response.request_focus();
        }
        dropdown::Edit {
            response,
            picked,
            keep_editing,
        }
    }
}
