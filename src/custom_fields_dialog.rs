use crate::{
    App,
    field_indicators::{IndicatorDraft, glyph},
    menu,
    theme::Palette,
};
use eframe::egui::{self, Context, Id, RichText, TextBuffer};
use jacaplan_core::{
    CalculatedField, Command, CustomColumn, CustomFieldId, FieldDefinition, FieldFormula,
    FieldKind, FieldRollup, FieldScope, IndicatorField, Plan,
};

pub(super) struct FieldDraft {
    scope: FieldScope,
    field: Option<CustomFieldId>,
    kind: FieldKind,
    name: String,
    lookup: String,
    default: String,
    restricted: bool,
    rollup: FieldRollup,
    use_formula: bool,
    formula: String,
    formula_summary: bool,
    indicators: IndicatorDraft,
    edit_indicators: bool,
    confirm_remove: bool,
}

impl FieldDraft {
    fn new(scope: FieldScope) -> Self {
        Self {
            scope,
            field: None,
            kind: FieldKind::Text,
            name: String::new(),
            lookup: String::new(),
            default: String::new(),
            restricted: false,
            rollup: FieldRollup::None,
            use_formula: false,
            formula: String::new(),
            formula_summary: false,
            indicators: IndicatorDraft::new(None),
            edit_indicators: false,
            confirm_remove: false,
        }
    }

    fn formula_hint(&self) -> &'static str {
        match (self.scope, self.kind) {
            (FieldScope::Task, FieldKind::Text) => {
                r#"IIf([Critical], "Review before handoff", [Name])"#
            }
            (FieldScope::Resource, FieldKind::Text) => r#"[Name] & " / team: " & [Group]"#,
            (_, FieldKind::Number) => "[Remaining Work] / 60",
            (_, FieldKind::Flag) => "[Remaining Work] > 0",
            (_, FieldKind::Date | FieldKind::Start | FieldKind::Finish) => {
                "DateSerial(2026, 1, 16)"
            }
            (FieldScope::Task, FieldKind::Duration) => "[Duration] * 2",
            (FieldScope::Resource, FieldKind::Duration) => "[Remaining Work] * 2",
            (_, FieldKind::Cost) => "[Cost] - [Actual Cost]",
        }
    }

    fn formula_editor(&mut self, ui: &mut egui::Ui, plan: &Plan) {
        let hint = self.formula_hint();
        let mut editor = egui::TextEdit::multiline(&mut self.formula)
            .hint_text(hint)
            .desired_rows(3)
            .desired_width(375.0)
            .show(ui);
        let mut insertion = None;
        ui.horizontal(|ui| {
            menu::combo("formula-field")
                .selected_text("Insert field")
                .show_ui(ui, |ui| {
                    for field in IndicatorField::ALL
                        .into_iter()
                        .filter(|field| field.supports(self.scope))
                    {
                        if ui.selectable_label(false, field.label()).clicked() {
                            insertion = Some((format!("[{}]", field.label()), 0));
                        }
                    }
                    for (id, field) in plan.custom_fields_for(self.scope) {
                        let slot = id.spec().expect("valid field").name();
                        if ui
                            .selectable_label(false, format!("{} · {slot}", field.definition.name))
                            .clicked()
                        {
                            insertion = Some((format!("[{slot}]"), 0));
                        }
                    }
                });
            menu::combo("formula-function")
                .selected_text("Insert function")
                .show_ui(ui, |ui| {
                    for function in FieldFormula::functions() {
                        if ui.selectable_label(false, function).clicked() {
                            insertion = Some((format!("{function}()"), 1));
                        }
                    }
                });
        });
        if let Some((text, move_left)) = insertion {
            let start = if let Some(range) = editor.state.cursor.char_range() {
                let [from, to] = range.sorted_cursors();
                self.formula.delete_char_range(from.index..to.index);
                from.index
            } else {
                self.formula.chars().count()
            };
            let inserted = self.formula.insert_text(&text, start);
            let cursor = egui::text::CCursor::new(start + inserted - move_left);
            editor
                .state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(cursor)));
            editor.state.store(ui.ctx(), editor.response.id);
            editor.response.request_focus();
        }
    }

    fn definition(&self, plan: &Plan) -> Result<FieldDefinition, String> {
        let formula = self.use_formula.then(|| FieldFormula {
            expression: self.formula.trim().to_owned(),
            summary: self.scope == FieldScope::Task && self.formula_summary,
        });
        let (lookup, default) = if formula.is_some() {
            (Vec::new(), None)
        } else {
            let lookup = self
                .lookup
                .lines()
                .map(|text| self.kind.parse(text))
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .flatten()
                .collect();
            (lookup, self.kind.parse(&self.default)?)
        };
        Ok(FieldDefinition {
            name: self.name.trim().into(),
            lookup,
            restricted: !self.use_formula && self.restricted,
            default,
            rollup: if formula.as_ref().is_some_and(|formula| formula.summary) {
                FieldRollup::None
            } else {
                self.rollup
            },
            indicators: self.indicators.value(plan, self.scope, self.kind)?,
            formula,
        })
    }
}

impl App {
    pub(super) fn open_custom_fields(&mut self, scope: FieldScope) {
        if self.finish_edit() && self.finish_table_edit() {
            self.custom_fields = Some(FieldDraft::new(scope));
        }
    }

    pub(super) fn show_custom_fields(&mut self, ctx: &Context, mut draft: FieldDraft) {
        let plan = self.session.plan();
        let mut selection = draft.field;
        let mut save = false;
        let mut remove = false;
        let mut cancel = false;
        let modal = egui::Modal::new(Id::new("custom-fields")).show(ctx, |ui| {
            ui.set_width(410.0);
            if draft.edit_indicators {
                draft.indicators.show(ui, draft.scope, draft.kind);
                ui.separator();
                if menu::command(ui, "Back to field", true).clicked() {
                    draft.edit_indicators = false;
                }
                return;
            }
            ui.heading("Custom fields");
            ui.horizontal(|ui| {
                ui.label(draft.scope.label());
                menu::combo("custom-field-selection")
                    .width(245.0)
                    .selected_text(
                        draft
                            .field
                            .and_then(|id| plan.custom_fields.get(&id))
                            .map_or("New field", |entry| entry.definition.name.as_str()),
                    )
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut selection, None, "New field");
                        for (id, entry) in plan.custom_fields_for(draft.scope) {
                            let spec = id.spec().expect("valid custom field");
                            ui.selectable_value(
                                &mut selection,
                                Some(id),
                                format!("{} · {}", entry.definition.name, spec.name()),
                            );
                        }
                    });
            });
            if selection != draft.field {
                draft = FieldDraft::new(draft.scope);
                if let Some(id) = selection {
                    let definition = &plan.custom_fields[&id].definition;
                    draft.field = Some(id);
                    draft.kind = id.spec().unwrap().kind;
                    draft.name = definition.name.clone();
                    draft.lookup = definition
                        .lookup
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join("\n");
                    draft.default = definition
                        .default
                        .as_ref()
                        .map_or_else(String::new, ToString::to_string);
                    draft.restricted = definition.restricted;
                    draft.rollup = definition.rollup;
                    if let Some(formula) = &definition.formula {
                        draft.use_formula = true;
                        draft.formula = formula.expression.clone();
                        draft.formula_summary = formula.summary;
                    }
                    draft.indicators = IndicatorDraft::new(definition.indicators.as_ref());
                }
            }
            ui.horizontal(|ui| {
                ui.label("Type");
                if draft.field.is_none() {
                    menu::combo("custom-field-type")
                        .selected_text(draft.kind.label())
                        .show_ui(ui, |ui| {
                            for kind in FieldKind::ALL {
                                ui.selectable_value(&mut draft.kind, kind, kind.label());
                            }
                        });
                } else {
                    ui.label(draft.kind.label());
                }
                if let Some(id) = draft
                    .field
                    .or_else(|| plan.available_custom_field(draft.scope, draft.kind))
                {
                    ui.label(RichText::new(id.spec().unwrap().name()).weak());
                } else {
                    ui.label(RichText::new("All slots are in use").weak());
                }
            });
            ui.label("Column name");
            ui.add(
                egui::TextEdit::singleline(&mut draft.name)
                    .hint_text("Field name")
                    .desired_width(375.0),
            );
            ui.checkbox(&mut draft.use_formula, "Calculate with a formula");
            if draft.use_formula {
                ui.label("Formula");
                draft.formula_editor(ui, plan);
                if draft.scope == FieldScope::Task {
                    ui.checkbox(&mut draft.formula_summary, "Use formula for summary rows");
                }
            } else {
                ui.label("Lookup values");
                ui.add(
                    egui::TextEdit::multiline(&mut draft.lookup)
                        .hint_text("One value per line")
                        .desired_rows(4)
                        .desired_width(375.0),
                );
                ui.checkbox(&mut draft.restricted, "Only allow listed values");
                ui.label("Default value");
                ui.add(
                    egui::TextEdit::singleline(&mut draft.default)
                        .hint_text("Optional")
                        .desired_width(375.0),
                );
            }
            if !draft.rollup.supports(draft.kind) {
                draft.rollup = FieldRollup::None;
            }
            if draft.scope == FieldScope::Task
                && draft.kind != FieldKind::Text
                && !(draft.use_formula && draft.formula_summary)
            {
                ui.horizontal(|ui| {
                    ui.label("Summary calculation");
                    menu::combo("custom-field-rollup")
                        .selected_text(draft.rollup.label(draft.kind))
                        .show_ui(ui, |ui| {
                            for rollup in FieldRollup::ALL
                                .into_iter()
                                .filter(|rollup| rollup.supports(draft.kind))
                            {
                                ui.selectable_value(
                                    &mut draft.rollup,
                                    rollup,
                                    rollup.label(draft.kind),
                                );
                            }
                        });
                });
            }
            if draft.scope == FieldScope::Task
                && let Some(id) = draft.field
                && let Some(value) = self.session.schedule().calculated_custom_value(id, 0)
            {
                let display = match value {
                    CalculatedField::Value(value) => value.to_string(),
                    CalculatedField::Empty => "—".into(),
                    CalculatedField::OutOfRange => "#Error".into(),
                };
                ui.label(format!("Project summary · {display}"));
            }
            if let Some(id) = draft.field
                && let Some(icon) = self.session.schedule().custom_indicator(plan, id, 0)
                && draft.scope == FieldScope::Task
            {
                let (symbol, color) = glyph(icon, Palette::ui(ui));
                ui.horizontal(|ui| {
                    ui.label("Project summary indicator");
                    ui.colored_label(color, symbol).on_hover_text(icon.label());
                });
            }
            if menu::command(ui, "Graphical indicators…", true).clicked() {
                draft.edit_indicators = true;
            }
            if draft.confirm_remove {
                ui.label("Remove this field and its saved values from the project?");
            }
            ui.horizontal(|ui| {
                if draft.confirm_remove {
                    remove = menu::command(ui, "Remove field and values", true).clicked();
                    if menu::command(ui, "Keep field", true).clicked() {
                        draft.confirm_remove = false;
                    }
                } else {
                    let available = draft.field.is_some()
                        || plan
                            .available_custom_field(draft.scope, draft.kind)
                            .is_some();
                    save =
                        menu::command(ui, "Save field", available && !draft.name.trim().is_empty())
                            .clicked();
                    if draft.field.is_some() && menu::command(ui, "Remove field…", true).clicked()
                    {
                        draft.confirm_remove = true;
                    }
                    cancel = menu::command(ui, "Cancel", true).clicked();
                }
            });
        });
        if remove && let Some(field) = draft.field {
            if self.command(Command::SaveCustomField {
                field,
                definition: None,
            }) {
                self.resource_view.table.reset_selection();
                self.custom_fields = Some(FieldDraft::new(draft.scope));
                return;
            }
        } else if save {
            let field = draft.field.or_else(|| {
                self.session
                    .plan()
                    .available_custom_field(draft.scope, draft.kind)
            });
            match (field, draft.definition(self.session.plan())) {
                (Some(field), Ok(definition)) => {
                    if self.command(Command::SaveCustomField {
                        field,
                        definition: Some(definition),
                    }) {
                        if draft.field.is_none() && draft.scope == FieldScope::Task {
                            self.board_layout
                                .view
                                .custom_columns
                                .push(CustomColumn::new(field));
                            self.board_layout.refresh_view();
                        }
                        return;
                    }
                }
                (_, Err(error)) => self.error = Some(error),
                _ => {}
            }
        }
        if !cancel && !modal.should_close() {
            self.custom_fields = Some(draft);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jacaplan_core::{Resource, ResourceId, ResourceKind};

    #[test]
    fn formula_examples_calculate_values_of_the_selected_type() {
        let mut session = jacaplan_formats::parse_native_session(include_bytes!(
            "../examples/parallel-tracks.jplan"
        ))
        .unwrap();
        let crew = session.next_resource_id();
        session
            .execute(Command::SaveResource(Resource::new(
                ResourceId(0),
                "Verification crew",
                ResourceKind::Work,
            )))
            .unwrap();

        for (scope, row) in [(FieldScope::Task, 2), (FieldScope::Resource, crew.0)] {
            for kind in FieldKind::ALL {
                let field = CustomFieldId::slot(scope, kind, 1).unwrap();
                let mut draft = FieldDraft::new(scope);
                draft.kind = kind;
                draft.name = format!("Verification {}", kind.label());
                draft.use_formula = true;
                draft.formula = draft.formula_hint().to_owned();
                let definition = draft.definition(session.plan()).unwrap();
                session
                    .execute(Command::SaveCustomField {
                        field,
                        definition: Some(definition),
                    })
                    .unwrap();
                let value = session.schedule().custom_value(session.plan(), field, row);
                assert!(
                    value.is_some_and(|value| value.valid_for(kind)),
                    "example for {scope:?} {kind:?} did not calculate a value"
                );
            }
        }
    }
}
