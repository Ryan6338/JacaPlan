//! Resolve both the simulated pointer and the learner's outline against this
//! frame's widgets. Keep hit testing in egui, including clipped cells and menus.
use super::script::Target;
use eframe::egui::{
    self, Context, Rect, Shape,
    accesskit::{Role, Toggled},
};

pub(super) struct Control {
    pub rect: Rect,
    pub value: Option<String>,
    pub checked: bool,
}

impl Target {
    pub(super) fn rect(&self, ctx: &Context) -> Option<Rect> {
        self.control(ctx).map(|c| c.rect)
    }

    pub(super) fn control(&self, ctx: &Context) -> Option<Control> {
        let screen = ctx.screen_rect();
        ctx.viewport(|vp| {
            let pass = &vp.this_pass;
            let widgets = &pass.widgets;
            let nodes = pass.accesskit_state.as_ref().map(|s| &s.nodes);
            let (id, rect) = match self {
                Self::Widget(id) => (Some(*id), widgets.get(*id)?.interact_rect),
                Self::Text(_) | Self::Prefix(_) => {
                    // Prefer popup items over identically named background labels.
                    let (layer, text) = widgets
                        .layer_ids()
                        .filter(|layer| layer.order <= egui::Order::Foreground)
                        .filter_map(|layer| {
                            let text = vp.graphics.get(layer)?.all_entries().find_map(|shape| {
                                let Shape::Text(t) = &shape.shape else {
                                    return None;
                                };
                                let value = &t.galley.job.text;
                                let matches = match self {
                                    Self::Text(label) => value == label,
                                    Self::Prefix(prefix) => value.starts_with(prefix),
                                    _ => false,
                                };
                                if !matches {
                                    return None;
                                }
                                let rect = t
                                    .galley
                                    .rect
                                    .translate(t.pos.to_vec2())
                                    .intersect(shape.clip_rect);
                                (rect.is_positive()
                                    && (layer.order != egui::Order::Background
                                        || pass.available_rect.contains(rect.center())))
                                .then_some(rect)
                            })?;
                            Some((layer, text))
                        })
                        .max_by_key(|(layer, _)| layer.order)?;
                    // Outline the whole button, not just the letters inside it.
                    widgets
                        .get_layer(layer)
                        .filter(|w| {
                            w.sense.senses_click()
                                && w.interact_rect.contains(text.center())
                                && w.interact_rect.height() <= text.height() + 36.0
                        })
                        .min_by(|a, b| a.rect.area().total_cmp(&b.rect.area()))
                        .map_or((None, text), |w| (Some(w.id), w.interact_rect))
                }
                _ => {
                    let tree = nodes?;
                    let w = tree
                        .iter()
                        .filter_map(|(id, node)| {
                            let matches = match self {
                                Self::Cell(name) => {
                                    node.role() == Role::Cell
                                        && node.label() == Some(name.as_str())
                                        && node.value().is_some_and(|v| !v.is_empty())
                                }
                                Self::Label(label) => node.label() == Some(label),
                                Self::Field(name) => {
                                    node.role() == Role::TextInput
                                        && node.labelled_by().iter().any(|id| {
                                            tree.iter().any(|(other, n)| {
                                                id.0 == other.value() && n.value() == Some(*name)
                                            })
                                        })
                                }
                                _ => false,
                            };
                            matches.then(|| widgets.get(*id)).flatten()
                        })
                        .filter(|w| w.interact_rect.is_positive())
                        .min_by(|a, b| a.rect.top().total_cmp(&b.rect.top()))?;
                    (Some(w.id), w.interact_rect)
                }
            };
            let rect = rect.intersect(screen);
            let node = id.and_then(|id| nodes?.get(&id));
            rect.is_positive().then(|| Control {
                rect,
                value: node.and_then(|n| n.value().map(String::from)),
                checked: node.is_some_and(|n| {
                    n.toggled() == Some(Toggled::True) || n.is_selected() == Some(true)
                }),
            })
        })
    }
}
