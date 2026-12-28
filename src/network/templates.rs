use super::{placement::Diagram, style};
use crate::{menu, table::paint_label, theme::Palette};
use eframe::egui::{self, Painter, Rect, Stroke, Ui, vec2};
use jacaplan_core::{
    CustomFieldId, FieldScope, NetworkCardField as Field, NetworkCardKind as Kind,
    NetworkCardPattern, NetworkCardShape, NetworkCardTemplate, NetworkCardTemplates, Plan,
    PlanError, Rgb, Schedule, Task,
};

const KINDS: [(Kind, &str); 10] = [
    (Kind::Task, "Other tasks"),
    (Kind::Critical, "Critical tasks"),
    (Kind::Summary, "Summary tasks"),
    (Kind::CriticalSummary, "Critical summary tasks"),
    (Kind::Milestone, "Milestones"),
    (Kind::CriticalMilestone, "Critical milestones"),
    (Kind::InProgress, "In-progress tasks"),
    (Kind::Complete, "Completed tasks"),
    (Kind::ProjectSummary, "Project summary card"),
    (Kind::Highlighted, "Highlighted tasks"),
];

const FIELDS: [Field; 8] = [
    Field::Id,
    Field::Start,
    Field::Finish,
    Field::Duration,
    Field::Slack,
    Field::Progress,
    Field::Status,
    Field::Predecessors,
];

#[derive(Default)]
pub(super) struct Templates {
    saved: NetworkCardTemplates,
    editing: Option<String>,
    name: String,
    draft: NetworkCardTemplate,
    layout_changed: bool,
}

impl Templates {
    pub fn from_saved(saved: NetworkCardTemplates) -> Self {
        Self {
            saved,
            ..Self::default()
        }
    }

    pub fn take_layout_change(&mut self) -> bool {
        std::mem::take(&mut self.layout_changed)
    }

    pub fn saved(&self) -> &NetworkCardTemplates {
        &self.saved
    }

    pub fn import(
        &mut self,
        source: &Plan,
        destination: &Plan,
    ) -> Result<(usize, usize), PlanError> {
        let mut definitions = source.network_layout.card_templates.clone();
        let mut missing = 0;
        for template in definitions.templates.values_mut() {
            let mut used = std::collections::BTreeSet::new();
            for field in &mut template.fields {
                if let Field::Custom(id) = *field {
                    if let Some(mapped) =
                        imported_field(source, destination, id).filter(|id| used.insert(*id))
                    {
                        *field = Field::Custom(mapped);
                    } else {
                        *field = Field::Empty;
                        missing += 1;
                    }
                }
            }
        }
        let count = self.saved.import_definitions(&definitions)?;
        self.layout_changed |= count > 0;
        Ok((count, missing))
    }

    pub fn assign_card(&mut self, ui: &mut Ui, task: &Task) {
        let original = self.saved.overrides.get(&task.id);
        let mut selected = original.cloned();
        let caption = ui.add(egui::Label::new(format!("Template for {}", task.name)).truncate());
        egui::ScrollArea::vertical()
            .id_salt(("network-card-override", task.id))
            .max_height(135.0)
            .show(ui, |ui| {
                ui.radio_value(&mut selected, None, "Use task type")
                    .labelled_by(caption.id);
                for name in self.saved.templates.keys() {
                    ui.radio_value(&mut selected, Some(name.clone()), name)
                        .labelled_by(caption.id);
                }
            });
        if selected.as_ref() != original {
            self.layout_changed = true;
            if let Some(name) = selected {
                self.saved.overrides.insert(task.id, name);
            } else {
                self.saved.overrides.remove(&task.id);
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui, plan: &Plan, selected: Option<&Task>) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if menu::command(ui, "Import templates from project…", true).clicked() {
            ui.close();
            return true;
        }
        if let Some(task) = selected.filter(|_| !self.saved.templates.is_empty()) {
            ui.collapsing("Selected card template", |ui| self.assign_card(ui, task));
            ui.separator();
        }
        egui::ScrollArea::vertical()
            .max_height(430.0)
            .show(ui, |ui| {
                let mut selected = self.editing.clone();
                ui.collapsing("Choose a template", |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("network-template-picker")
                        .max_height(110.0)
                        .show(ui, |ui| {
                            for name in self.saved.templates.keys() {
                                ui.radio_value(&mut selected, Some(name.clone()), name);
                            }
                        });
                });
                if selected != self.editing {
                    self.select(selected);
                }
                let new_template = menu::command(ui, "New template", true).clicked();
                if new_template {
                    self.select(None);
                }

                let name = ui.label("Template name");
                let name_field = ui
                    .add(
                        egui::TextEdit::singleline(&mut self.name)
                            .char_limit(NetworkCardTemplates::MAX_NAME_LENGTH),
                    )
                    .labelled_by(name.id);
                if new_template {
                    name_field.request_focus();
                }
                ui.collapsing("Card colors and gridlines", |ui| {
                    let mut both = self.draft.row_gridlines() && self.draft.column_gridlines();
                    if menu::check(ui, &mut both, "Card gridlines").changed() {
                        self.draft.gridlines = both;
                        self.draft.row_gridlines = None;
                        self.draft.column_gridlines = None;
                    }
                    let mut rows = self.draft.row_gridlines();
                    if menu::check(ui, &mut rows, "Horizontal gridlines").changed() {
                        self.draft.row_gridlines = Some(rows);
                    }
                    let mut columns = self.draft.column_gridlines();
                    if menu::check(ui, &mut columns, "Vertical gridlines").changed() {
                        self.draft.column_gridlines = Some(columns);
                    }
                    edit_card_style(ui, &mut self.draft);
                    let palette = Palette::ui(ui);
                    style::choose_color(
                        ui,
                        "Custom card fill",
                        &mut self.draft.fill,
                        palette.panel,
                    );
                    style::choose_color(
                        ui,
                        "Custom card border",
                        &mut self.draft.border,
                        palette.line,
                    );
                });
                ui.columns(2, |columns| {
                    for (index, field) in FIELDS.into_iter().enumerate() {
                        let mut chosen = self.draft.fields.contains(&field);
                        let enabled = chosen
                            || self.draft.fields.len() < self.draft.capacity()
                            || self.draft.fields.contains(&Field::Empty);
                        if columns[index / 4]
                            .add_enabled_ui(enabled, |ui| {
                                menu::check(ui, &mut chosen, field.label()).changed()
                            })
                            .inner
                        {
                            if chosen {
                                if let Some(index) = self
                                    .draft
                                    .fields
                                    .iter()
                                    .position(|field| *field == Field::Empty)
                                {
                                    self.draft.fields[index] = field;
                                } else {
                                    self.draft.fields.push(field);
                                }
                            } else {
                                for entry in self
                                    .draft
                                    .fields
                                    .iter_mut()
                                    .filter(|entry| **entry == field)
                                {
                                    *entry = Field::Empty;
                                }
                                trim_empty(&mut self.draft);
                            }
                        }
                    }
                });
                let mut square = self.draft.shape() == NetworkCardShape::Rectangle;
                if menu::check(ui, &mut square, "Square corners").changed() {
                    self.draft.square_corners = square;
                    self.draft.border_shape = None;
                }
                let mut thick = self.draft.border_width() > 1;
                if menu::check(ui, &mut thick, "Thicker border").changed() {
                    self.draft.strong_border = thick;
                    self.draft.border_width = None;
                }

                let name = self.name.trim();
                let editing = self.editing.as_deref() == Some(name);
                let new_name = !self.saved.templates.contains_key(name)
                    && self.saved.templates.len() < NetworkCardTemplates::MAX_TEMPLATES;
                let can_store = !name.is_empty()
                    && !name.chars().any(char::is_control)
                    && (editing || new_name);
                ui.horizontal(|ui| {
                    if menu::command(ui, "Store template", can_store).clicked() {
                        self.layout_changed = true;
                        let name = self.name.trim().to_owned();
                        self.saved
                            .templates
                            .insert(name.clone(), self.draft.clone());
                        self.select(Some(name));
                    }
                    if menu::command(ui, "Remove template", self.editing.is_some()).clicked()
                        && let Some(name) = self.editing.take()
                    {
                        self.layout_changed = true;
                        self.saved.remove(&name);
                        self.select(None);
                    }
                });
                ui.collapsing("Field layout", |ui| {
                    edit_field_layout(ui, plan, &mut self.draft)
                });
                ui.separator();
                for (kind, label) in KINDS {
                    let caption = ui.label(label);
                    let mut value = self.saved.assignments.get(&kind).cloned();
                    let default = match kind {
                        Kind::CriticalSummary => "Inherit summary style",
                        Kind::CriticalMilestone => "Inherit milestone style",
                        _ => "Default card",
                    };
                    menu::combo(("network-template-kind", label))
                        .selected_text(value.as_deref().unwrap_or(default))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut value, None, default);
                            for name in self.saved.templates.keys() {
                                ui.selectable_value(&mut value, Some(name.clone()), name);
                            }
                        })
                        .response
                        .labelled_by(caption.id);
                    self.layout_changed |= value.as_ref() != self.saved.assignments.get(&kind);
                    if let Some(template) = value {
                        self.saved.assignments.insert(kind, template);
                    } else {
                        self.saved.assignments.remove(&kind);
                    }
                }
            });
        false
    }

    fn select(&mut self, name: Option<String>) {
        self.draft = name
            .as_deref()
            .and_then(|name| self.saved.templates.get(name))
            .cloned()
            .unwrap_or_default();
        self.name = name.clone().unwrap_or_default();
        self.editing = name;
    }
}

fn edit_card_style(ui: &mut Ui, template: &mut NetworkCardTemplate) {
    use NetworkCardPattern as Pattern;
    use NetworkCardShape as Shape;

    let shapes = [
        (Shape::RoundedRectangle, "Rounded rectangle"),
        (Shape::Rectangle, "Rectangle"),
        (Shape::WideRoundedRectangle, "Wide rounded rectangle"),
        (Shape::WideRectangle, "Wide rectangle"),
        (Shape::Capsule, "Capsule"),
        (Shape::PointedEnds, "Pointed ends"),
        (Shape::SlantLeft, "Left slant"),
        (Shape::SlantRight, "Right slant"),
        (Shape::TrapezoidUp, "Upward trapezoid"),
        (Shape::TrapezoidDown, "Downward trapezoid"),
    ];
    let patterns = [
        (Pattern::Solid, "Solid"),
        (Pattern::Hollow, "Hollow"),
        (Pattern::LightTint, "Light tint"),
        (Pattern::MediumTint, "Medium tint"),
        (Pattern::DarkTint, "Dark tint"),
        (Pattern::DiagonalLeft, "Left diagonal"),
        (Pattern::DiagonalRight, "Right diagonal"),
        (Pattern::DenseDiagonalLeft, "Heavy left diagonal"),
        (Pattern::DenseDiagonalRight, "Heavy right diagonal"),
        (Pattern::ThinStripes, "Thin vertical stripes"),
        (Pattern::ThickStripes, "Thick vertical stripes"),
        (Pattern::LightDots, "Light dots"),
        (Pattern::MediumDots, "Medium dots"),
        (Pattern::DenseDots, "Dense dots"),
    ];
    ui.collapsing("Border shape", |ui| {
        let current = template.shape();
        let mut shape = current;
        ui.columns(2, |columns| {
            for (index, (item, label)) in shapes.into_iter().enumerate() {
                columns[index / 5].radio_value(&mut shape, item, label);
            }
        });
        if shape != current {
            template.border_shape = Some(shape);
        }
    });

    let width_label = ui.label("Border width");
    let current_width = template.border_width();
    let mut width = current_width;
    if ui
        .add(egui::DragValue::new(&mut width).range(1..=4))
        .labelled_by(width_label.id)
        .changed()
    {
        template.border_width = Some(width);
    }

    ui.collapsing("Fill pattern", |ui| {
        ui.columns(2, |columns| {
            for (index, (item, label)) in patterns.into_iter().enumerate() {
                columns[index / 7].radio_value(&mut template.fill_pattern, item, label);
            }
        });
    });
}

fn imported_field(source: &Plan, destination: &Plan, id: CustomFieldId) -> Option<CustomFieldId> {
    let definition = &source.custom_fields.get(&id)?.definition;
    let kind = id.spec()?.kind;
    let mut matches =
        destination
            .custom_fields_for(FieldScope::Task)
            .filter(|(candidate, field)| {
                candidate.spec().is_some_and(|spec| spec.kind == kind)
                    && field.definition.name.eq_ignore_ascii_case(&definition.name)
            });
    let (matched, _) = matches.next()?;
    matches.next().is_none().then_some(matched)
}

fn trim_empty(template: &mut NetworkCardTemplate) {
    let length = template
        .fields
        .iter()
        .rposition(|&field| field != Field::Empty)
        .map_or(0, |index| index + 1);
    template.fields.truncate(length);
}

fn edit_field_layout(ui: &mut Ui, plan: &Plan, template: &mut NetworkCardTemplate) {
    let columns_label = ui.label("Columns");
    menu::combo("network-field-columns")
        .selected_text(template.columns.to_string())
        .show_ui(ui, |ui| {
            for columns in 1..=NetworkCardTemplate::MAX_COLUMNS {
                let fits =
                    template.fields.len() <= usize::from(columns) * NetworkCardTemplate::MAX_ROWS;
                ui.add_enabled_ui(fits, |ui| {
                    ui.selectable_value(&mut template.columns, columns, columns.to_string())
                });
            }
        })
        .response
        .labelled_by(columns_label.id);
    menu::check(ui, &mut template.hide_field_labels, "Hide field labels");
    let columns = template.column_count();
    egui::Grid::new("network-template-cells").show(ui, |ui| {
        for index in 0..template.capacity() {
            let row = index / columns + 1;
            let column = index % columns + 1;
            let caption = ui.label(format!("Row {row}, column {column}"));
            let original = template.fields.get(index).copied().unwrap_or(Field::Empty);
            let mut selected = original;
            menu::combo(("network-template-cell", index))
                .selected_text(original.label_in(plan))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut selected, Field::Empty, "Empty");
                    for field in FIELDS {
                        ui.selectable_value(&mut selected, field, field.label());
                    }
                    for (id, custom) in plan.custom_fields_for(FieldScope::Task) {
                        ui.selectable_value(
                            &mut selected,
                            Field::Custom(id),
                            format!(
                                "{} ({})",
                                custom.definition.name,
                                id.spec().map_or_else(String::new, |spec| spec.name())
                            ),
                        );
                    }
                })
                .response
                .labelled_by(caption.id);
            if selected != original {
                let other = template
                    .fields
                    .iter()
                    .position(|&field| field == selected && field != Field::Empty);
                template
                    .fields
                    .resize(template.fields.len().max(index + 1), Field::Empty);
                template.fields[index] = selected;
                if let Some(other) = other {
                    template.fields[other] = original;
                }
                trim_empty(template);
            }
            ui.end_row();
        }
    });
}

pub(super) fn paint_fields(
    painter: &Painter,
    rect: Rect,
    diagram: &Diagram<'_>,
    index: usize,
    template: &NetworkCardTemplate,
    fill: Rgb,
) {
    let plan = diagram.plan;
    let scale = diagram.scale;
    let task = &plan.tasks[index];
    let summary = plan.is_summary(index);
    let palette = Palette::current(painter.ctx());
    let ink = if template.fill.is_some() || template.fill_pattern != NetworkCardPattern::Solid {
        style::color(fill.contrast_ink())
    } else {
        palette.ink
    };
    let title = Rect::from_min_max(
        rect.min + vec2(11.0, 6.0) * scale,
        egui::pos2(
            rect.right() - if summary { 30.0 } else { 11.0 } * scale,
            rect.top() + 29.0 * scale,
        ),
    );
    paint_label(painter, title, &task.name, 15.0 * scale, ink, false, 0.0);
    paint_field_grid(painter, rect, scale, template, fill, ink, |_, field| {
        template.field_text(field, plan, diagram.schedule, index)
    });
}

pub(super) fn paint_field_grid(
    painter: &Painter,
    rect: Rect,
    scale: f32,
    template: &NetworkCardTemplate,
    fill: Rgb,
    ink: egui::Color32,
    field_text: impl Fn(usize, Field) -> String,
) {
    let columns = template.column_count();
    let top = rect.top() + 29.0 * scale;
    let field_width = (rect.width() - 16.0 * scale) / columns as f32;
    if (template.row_gridlines() || template.column_gridlines()) && !template.fields.is_empty() {
        let line = Stroke::new(1.0_f32, style::color(fill.blend(style::rgb(ink), 0.25)));
        let rows = template.row_count();
        for row in (0..rows).filter(|_| template.row_gridlines()) {
            painter.hline(
                (rect.left() + 8.0 * scale)..=(rect.right() - 8.0 * scale),
                top + row as f32 * 16.0 * scale,
                line,
            );
        }
        for column in (1..columns).filter(|_| template.column_gridlines()) {
            painter.vline(
                rect.left() + 8.0 * scale + column as f32 * field_width,
                top..=(top + rows as f32 * 16.0 * scale),
                line,
            );
        }
    }
    for (slot, &field) in template.fields.iter().enumerate() {
        if field == Field::Empty {
            continue;
        }
        let cell = Rect::from_min_size(
            rect.min
                + vec2(
                    12.0 * scale + (slot % columns) as f32 * field_width,
                    (29.0 + (slot / columns) as f32 * 16.0) * scale,
                ),
            vec2(field_width - 8.0 * scale, 16.0 * scale),
        );
        let line = field_text(slot, field);
        paint_label(painter, cell, &line, 11.0 * scale, ink, false, 0.0);
    }
}

pub(super) fn details(
    template: &NetworkCardTemplate,
    plan: &Plan,
    schedule: &Schedule,
    index: usize,
) -> String {
    template
        .fields
        .iter()
        .copied()
        .filter(|&field| field != Field::Empty)
        .map(|field| {
            let text = template.field_text(field, plan, schedule, index);
            if template.hide_field_labels {
                format!("{} {text}", field.label_in(plan))
            } else {
                text
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}
