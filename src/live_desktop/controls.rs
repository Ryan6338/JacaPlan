use eframe::egui::{
    self, Context, Event, Id, Pos2, RawInput, Rect,
    accesskit::{Action, ActionRequest, Role, Toggled},
};
use jacaplan_mcp::desktop::{ControlAction, ControlsQuery, Response};
use serde::Serialize;
use serde_json::json;
use std::collections::HashMap;

#[derive(Debug)]
pub(super) enum ControlError {
    Missing(String),
    Ambiguous(String),
    Unavailable(String),
}

impl std::fmt::Display for ControlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing(target) => write!(
                f,
                "No visible control matches {target:?}. Read get_live_controls again."
            ),
            Self::Ambiguous(target) => write!(
                f,
                "Several controls match {target:?}. Choose an ID from get_live_controls."
            ),
            Self::Unavailable(message) => f.write_str(message),
        }
    }
}

#[derive(Default)]
pub(super) struct Controls {
    items: Vec<Control>,
}

#[derive(Serialize)]
struct Control {
    id: String,
    role: String,
    label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<String>,
    enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    selected: Option<bool>,
    focused: bool,
    actions: Vec<ControlAction>,
    #[serde(skip)]
    widget: Id,
    #[serde(skip)]
    rect: Rect,
    #[serde(skip)]
    layer: egui::LayerId,
}

impl Controls {
    pub(super) fn read(ctx: &Context, local_panel: Rect) -> Self {
        let focused = ctx.memory(|m| m.focused());
        let screen = ctx.screen_rect();
        let mut items = ctx.viewport(|vp| {
            let mut items = Vec::new();
            let Some(tree) = &vp.this_pass.accesskit_state else {
                return items;
            };
            let labels: HashMap<_, _> = tree
                .nodes
                .iter()
                .filter_map(|(id, node)| {
                    node.value()
                        .filter(|_| node.role() == Role::Label)
                        .map(|text| (id.value(), text))
                })
                .collect();
            for (id, node) in &tree.nodes {
                let role = node.role();
                if matches!(
                    role,
                    Role::Unknown | Role::GenericContainer | Role::Window | Role::TextRun
                ) {
                    continue;
                }
                let Some(widget) = vp.this_pass.widgets.get(*id) else {
                    continue;
                };
                let rect = widget.interact_rect;
                if !rect.is_positive() || !rect.is_finite() {
                    continue;
                }
                let value = if role == Role::PasswordInput {
                    None
                } else {
                    node.value()
                };
                let label = node
                    .label()
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        node.labelled_by()
                            .iter()
                            .find_map(|id| labels.get(&id.0).copied())
                    })
                    .or_else(|| node.placeholder().filter(|s| !s.is_empty()))
                    .or(if role == Role::Label { value } else { None })
                    .unwrap_or("");
                let mut actions = Vec::new();
                if widget.sense.senses_click() && role != Role::Label {
                    actions.extend([ControlAction::Click, ControlAction::ContextClick]);
                }
                if node.supports_action(Action::Focus) {
                    actions.push(ControlAction::Focus);
                }
                if !actions.is_empty() {
                    actions.push(ControlAction::Hover);
                }
                if label.is_empty() && actions.is_empty() {
                    continue;
                }
                let exposed_value = value
                    .filter(|v| !v.is_empty() && (*v != label || role == Role::ComboBox))
                    .map(compact)
                    .or_else(|| node.numeric_value().map(|v| v.to_string()));
                items.push(Control {
                    id: format!("ui-{:016x}", id.with((role, label)).value()),
                    role: format!("{role:?}"),
                    label: compact(label),
                    value: exposed_value,
                    enabled: widget.enabled && !node.is_disabled(),
                    focused: focused == Some(*id),
                    selected: node
                        .is_selected()
                        .or_else(|| node.toggled().map(|t| t == Toggled::True)),
                    actions,
                    widget: *id,
                    rect,
                    layer: widget.layer_id,
                });
            }
            items
        });
        ctx.memory(|m| {
            items.retain_mut(|item| {
                if let Some(transform) = m.to_global.get(&item.layer) {
                    item.rect = *transform * item.rect;
                }
                item.rect = item.rect.intersect(screen);
                let at = item.rect.center();
                item.rect.is_positive()
                    && !local_panel.contains(at)
                    && m.allows_interaction(item.layer)
                    && m.layer_id_at(at).is_none_or(|layer| layer == item.layer)
            });
        });
        items.sort_by(|a, b| {
            a.rect
                .top()
                .total_cmp(&b.rect.top())
                .then_with(|| a.rect.left().total_cmp(&b.rect.left()))
                .then_with(|| a.id.cmp(&b.id))
        });
        Self { items }
    }

    pub(super) fn page(&self, query: ControlsQuery) -> Response {
        let limit = query.limit.unwrap_or(50);
        if !(1..=200).contains(&limit) {
            return Response::error("invalid_limit", "Choose a page size from 1 to 200");
        }
        let search = query.search.unwrap_or_default().to_lowercase();
        let matches: Vec<_> = self
            .items
            .iter()
            .filter(|c| {
                search.is_empty()
                    || [&c.label, &c.role, c.value.as_ref().unwrap_or(&c.label)]
                        .iter()
                        .any(|s| s.to_lowercase().contains(&search))
            })
            .collect();
        let start = query.offset.min(matches.len());
        let end = (start + limit).min(matches.len());
        Response::data(
            json!({"controls": matches[start..end], "total": matches.len(),
            "next_offset": (end < matches.len()).then_some(end)}),
        )
    }

    pub(super) fn interact(
        &self,
        raw: &mut RawInput,
        target: &str,
        action: ControlAction,
    ) -> Result<(), ControlError> {
        let matches = self.items.iter().filter(|c| {
            if target.starts_with("ui-") {
                c.id == target
            } else {
                c.label == target
            }
        });
        if matches.clone().next().is_none() {
            return Err(ControlError::Missing(target.to_owned()));
        }
        let mut actionable =
            matches.filter(|control| control.enabled && control.actions.contains(&action));
        let control = actionable.next().ok_or_else(|| {
            ControlError::Unavailable(format!(
                "{action:?} is unavailable for {target:?}. Read get_live_controls again."
            ))
        })?;
        if actionable.next().is_some() {
            return Err(ControlError::Ambiguous(target.to_owned()));
        }
        match action {
            ControlAction::Focus | ControlAction::Click => {
                raw.events
                    .push(Event::AccessKitActionRequest(ActionRequest {
                        target: control.widget.value().into(),
                        action: if action == ControlAction::Focus {
                            Action::Focus
                        } else {
                            Action::Click
                        },
                        data: None,
                    }))
            }
            ControlAction::ContextClick | ControlAction::Hover => {
                let pos: Pos2 = control.rect.center();
                raw.events.push(Event::PointerMoved(pos));
                if action != ControlAction::Hover {
                    let modifiers = egui::Modifiers::NONE;
                    raw.modifiers = modifiers;
                    let button = egui::PointerButton::Secondary;
                    raw.events
                        .extend([true, false].map(|pressed| Event::PointerButton {
                            pos,
                            button,
                            pressed,
                            modifiers,
                        }));
                }
            }
        }
        Ok(())
    }
}

fn compact(text: &str) -> String {
    let mut chars = text.chars();
    let mut result: String = chars.by_ref().take(512).collect();
    if chars.next().is_some() {
        result.push('…');
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_inventory_drives_real_tabs_and_gantt_cells_and_rejects_stale_ids() {
        let ctx = Context::default();
        crate::configure(&ctx);
        ctx.enable_accesskit();
        let mut app = crate::tests::example_app();
        let mut controls = Controls::default();
        let mut render = |controls: &mut Controls, events| {
            let raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1260., 780.))),
                events,
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                app.draw(ctx, None);
                *controls = Controls::read(ctx, Rect::NOTHING);
            });
        };
        render(&mut controls, vec![]);
        render(&mut controls, vec![]);
        let inventory = |controls: &Controls, s: &str| {
            let Response::Data { value } = controls.page(ControlsQuery {
                search: Some(s.into()),
                ..Default::default()
            }) else {
                panic!("control page")
            };
            value
        };
        let cells = inventory(&controls, "Bench setup");
        let cell = &cells["controls"][0];
        assert_eq!(cell["role"], "Cell", "{cells}");
        assert_eq!(cell["label"], "Task 2 · Task name");
        let id = cell["id"].as_str().unwrap().to_owned();
        let mut raw = RawInput::default();
        controls
            .interact(&mut raw, &id, ControlAction::Click)
            .unwrap();
        render(&mut controls, raw.take().events);
        render(&mut controls, vec![]);
        assert_eq!(
            inventory(&controls, "Bench setup")["controls"][0]["selected"],
            true
        );
        controls
            .interact(&mut raw, "Calendar", ControlAction::Click)
            .unwrap();
        render(&mut controls, raw.take().events);
        render(&mut controls, vec![]);
        assert!(
            controls
                .interact(&mut raw, &id, ControlAction::Click)
                .is_err()
        );
        assert!(raw.events.is_empty());
        assert_eq!(app.view, crate::ScheduleView::Calendar);
    }

    #[test]
    fn duplicate_labels_disabled_controls_and_password_fields() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        let mut controls = Controls::default();
        let mut secret = String::from("do-not-return");
        for _ in 0..2 {
            let _ = ctx.run(RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let _ = ui.button("Choose");
                    let _ = ui.button("Choose");
                    ui.add(egui::Label::new("One action").sense(egui::Sense::click()));
                    let _ = ui.button("One action");
                    ui.add_enabled(false, egui::Button::new("Unavailable"));
                    ui.add(
                        egui::TextEdit::singleline(&mut secret)
                            .password(true)
                            .hint_text("Password"),
                    );
                });
                controls = Controls::read(ctx, Rect::NOTHING);
            });
        }
        let mut raw = RawInput::default();
        assert!(matches!(
            controls.interact(&mut raw, "Choose", ControlAction::Click),
            Err(ControlError::Ambiguous(_))
        ));
        assert!(
            controls
                .interact(&mut raw, "One action", ControlAction::Click)
                .is_ok()
        );
        assert!(
            controls
                .interact(&mut raw, "Unavailable", ControlAction::Click)
                .is_err()
        );
        let password = controls
            .items
            .iter()
            .find(|c| c.role == "PasswordInput")
            .unwrap();
        assert!(password.value.is_none());
        assert!(
            !serde_json::to_string(&controls.items)
                .unwrap()
                .contains(&secret)
        );
    }
}
