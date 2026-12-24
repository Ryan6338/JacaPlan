use crate::menu;
use chrono::NaiveDate;
use eframe::egui::{self, Ui};
use jacaplan_core::{
    FieldScope, Plan, SheetComparison, SheetCondition, SheetField, SheetSort, SheetView,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct DatePrompt {
    view: jacaplan_core::GanttView,
    name: String,
    from: String,
    through: String,
    error: Option<&'static str>,
}

impl DatePrompt {
    pub(super) fn new(
        view: jacaplan_core::GanttView,
        name: String,
        from: NaiveDate,
        through: NaiveDate,
    ) -> Self {
        Self {
            view,
            name,
            from: crate::locale::get().input_date(from),
            through: crate::locale::get().input_date(through),
            error: None,
        }
    }
}

impl crate::App {
    pub(super) fn show_sheet_date_prompt(&mut self, ctx: &egui::Context) {
        let Some(mut draft) = self.sheet_date_prompt.take() else {
            return;
        };
        let response = egui::Modal::new(egui::Id::new("gantt-date-prompt")).show(ctx, |ui| {
            let field = match draft.view.sheet.date_prompt {
                Some(SheetField::Start) => "start dates",
                Some(SheetField::Due) => "due dates",
                _ => "finish dates",
            };
            ui.heading(format!("Filter by {field}"));
            egui::Grid::new("gantt-date-prompt-fields").show(ui, |ui| {
                for (label, text) in [("From", &mut draft.from), ("Through", &mut draft.through)] {
                    ui.label(label);
                    ui.text_edit_singleline(text);
                    ui.end_row();
                }
            });
            if let Some(error) = draft.error {
                ui.label(error);
            }
            ui.horizontal(|ui| {
                (
                    ui.button("Apply date range").clicked(),
                    ui.button("Cancel").clicked(),
                )
            })
            .inner
        });
        let (apply, cancel) = response.inner;
        if cancel || response.should_close() {
            return;
        }
        if apply {
            let input = crate::locale::DateInput::project(self.session.plan());
            match input.date(&draft.from).zip(input.date(&draft.through)) {
                Some((from, through)) if from <= through => {
                    self.board_layout.preset_name = draft.name;
                    self.board_layout.change_view(draft.view);
                    self.board_layout.date_range = Some((from, through));
                    return;
                }
                Some(_) => draft.error = Some("The end date must be on or after the start date."),
                None => draft.error = Some("Enter a valid date in both fields."),
            }
        }
        self.sheet_date_prompt = Some(draft);
    }
}

pub(super) type GroupKey = Vec<String>;

pub(super) enum GroupedRow<T> {
    Data(T),
    Group {
        key: GroupKey,
        label: String,
        count: usize,
        work: u64,
    },
}

pub(super) fn group_key(labels: &[String]) -> GroupKey {
    labels.iter().map(|label| label.to_lowercase()).collect()
}

pub(super) fn grouped_rows<T>(
    rows: impl Iterator<Item = (T, Vec<String>, Option<u64>)>,
    collapsed: &BTreeSet<GroupKey>,
) -> Vec<GroupedRow<T>> {
    let mut totals: BTreeMap<GroupKey, (usize, u64)> = BTreeMap::new();
    let rows: Vec<_> = rows
        .map(|(row, labels, work)| {
            let key = group_key(&labels);
            for depth in 1..=key.len() {
                let entry = totals.entry(key[..depth].to_vec()).or_default();
                if let Some(work) = work {
                    entry.0 += 1;
                    entry.1 += work;
                }
            }
            (row, labels, key)
        })
        .collect();
    let mut result = Vec::with_capacity(rows.len());
    let mut previous = GroupKey::new();
    for (row, labels, key) in rows {
        let mut hidden = false;
        for depth in 1..=key.len() {
            let prefix = &key[..depth];
            if previous.get(..depth) != Some(prefix) {
                let (count, work) = totals[prefix];
                result.push(GroupedRow::Group {
                    key: prefix.to_vec(),
                    label: labels[depth - 1].clone(),
                    count,
                    work,
                });
            }
            if collapsed.contains(prefix) {
                hidden = true;
                break;
            }
        }
        if !hidden {
            result.push(GroupedRow::Data(row));
        }
        previous = key;
    }
    result
}

pub(super) fn tools(ui: &mut Ui, plan: &Plan, scope: FieldScope, view: &mut SheetView) -> bool {
    let mut fields = vec![(SheetField::Name, "Name".to_owned())];
    let standard = match scope {
        FieldScope::Task => &[
            (SheetField::Start, "Start"),
            (SheetField::Finish, "Finish"),
            (
                SheetField::FinishVariance,
                "Finish variance (elapsed minutes)",
            ),
            (SheetField::Due, "Due"),
            (SheetField::PercentComplete, "% Complete"),
            (SheetField::Resources, "Resources"),
            (SheetField::Phase, "Phase"),
            (SheetField::ResourceGroup, "Resource group"),
            (SheetField::Work, "Work minutes"),
        ][..],
        FieldScope::Resource => &[
            (SheetField::ResourceType, "Type"),
            (SheetField::ResourceGroup, "Resource group"),
            (SheetField::Work, "Work minutes"),
        ][..],
    };
    fields.extend(
        standard
            .iter()
            .map(|&(field, label)| (field, label.to_owned())),
    );
    fields.extend(
        plan.custom_fields_for(scope)
            .map(|(id, field)| (SheetField::Custom(id), field.definition.name.clone())),
    );
    let caption = if view.is_empty() {
        "Filter, sort and group"
    } else {
        "Edit sheet rules"
    };
    let mut apply = false;
    menu::dropdown(ui, caption, 520.0, true, |ui| {
        ui.label("Filter");
        let mut remove = None;
        for (index, condition) in view.conditions.iter_mut().enumerate() {
            ui.push_id(("condition", index), |ui| {
                ui.horizontal(|ui| {
                    field_choice(ui, "field", &mut condition.field, &fields);
                    comparison_choice(ui, &mut condition.comparison);
                    if condition.comparison != SheetComparison::IsBlank {
                        ui.add(
                            egui::TextEdit::singleline(&mut condition.operand)
                                .desired_width(115.0)
                                .hint_text(
                                    if condition.comparison == SheetComparison::InNextDays {
                                        "Days ahead"
                                    } else {
                                        "Value"
                                    },
                                ),
                        );
                    }
                    if menu::command(ui, "Remove", true).clicked() {
                        remove = Some(index);
                    }
                });
            });
        }
        if let Some(index) = remove {
            view.conditions.remove(index);
        }
        if !view.conditions.is_empty() {
            ui.checkbox(&mut view.match_any, "Match any condition");
            ui.weak(
                "Relative dates use the status date or today, through the specified day inclusive.",
            );
        }
        if menu::command(ui, "Add condition", view.conditions.len() < 12).clicked() {
            view.conditions.push(SheetCondition::default());
        }
        if scope == FieldScope::Task {
            ui.horizontal(|ui| {
                ui.label("Ask for a range of");
                menu::combo("date-prompt-field")
                    .selected_text(
                        view.date_prompt
                            .map_or("No date prompt", |field| field_name(field, &fields)),
                    )
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut view.date_prompt, None, "No date prompt");
                        for field in [SheetField::Start, SheetField::Finish, SheetField::Due] {
                            ui.selectable_value(
                                &mut view.date_prompt,
                                Some(field),
                                field_name(field, &fields),
                            );
                        }
                    });
            });
        }
        ui.separator();
        ui.label("Sort");
        let mut remove = None;
        for (index, sort) in view.sort.iter_mut().enumerate() {
            ui.push_id(("sort", index), |ui| {
                ui.horizontal(|ui| {
                    field_choice(ui, "sort-field", &mut sort.field, &fields);
                    ui.checkbox(&mut sort.descending, "Descending");
                    if menu::command(ui, "Remove", true).clicked() {
                        remove = Some(index);
                    }
                });
            });
        }
        if let Some(index) = remove {
            view.sort.remove(index);
        }
        if menu::command(ui, "Add sort field", view.sort.len() < fields.len()).clicked() {
            view.sort.push(SheetSort {
                field: SheetField::Name,
                descending: false,
            });
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Group by");
            let caption = view
                .group
                .map_or("None", |field| field_name(field, &fields));
            menu::combo("group-field")
                .selected_text(caption)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut view.group, None, "None");
                    for (field, label) in &fields {
                        ui.selectable_value(&mut view.group, Some(*field), label);
                    }
                });
        });
        if let Some(first) = view.group {
            ui.horizontal(|ui| {
                ui.label("Then by");
                menu::combo("then-group-field")
                    .selected_text(
                        view.then_group
                            .map_or("None", |field| field_name(field, &fields)),
                    )
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut view.then_group, None, "None");
                        for (field, label) in fields.iter().filter(|(field, _)| *field != first) {
                            ui.selectable_value(&mut view.then_group, Some(*field), label);
                        }
                    });
            });
        } else {
            view.then_group = None;
        }
        if menu::command(ui, "Clear rules", view.has_rules()).clicked() {
            *view = SheetView {
                resource_order: std::mem::take(&mut view.resource_order),
                ..Default::default()
            };
        }
        if scope == FieldScope::Resource
            && menu::command(ui, "Apply resource sheet rules", true).clicked()
        {
            apply = true;
            ui.close();
        }
    });
    apply
}

fn field_name(field: SheetField, fields: &[(SheetField, String)]) -> &str {
    fields
        .iter()
        .find_map(|(key, label)| (*key == field).then_some(label.as_str()))
        .unwrap_or("Unavailable field")
}

fn field_choice(ui: &mut Ui, id: &str, field: &mut SheetField, fields: &[(SheetField, String)]) {
    menu::combo(id)
        .selected_text(field_name(*field, fields))
        .show_ui(ui, |ui| {
            for (option, label) in fields {
                ui.selectable_value(field, *option, label);
            }
        });
}

fn comparison_choice(ui: &mut Ui, comparison: &mut SheetComparison) {
    let options = [
        (SheetComparison::Is, "Is"),
        (SheetComparison::IsNot, "Is not"),
        (SheetComparison::Contains, "Contains"),
        (SheetComparison::AtLeast, "At least"),
        (SheetComparison::AtMost, "At most"),
        (SheetComparison::InNextDays, "In next days"),
        (SheetComparison::IsBlank, "Is blank"),
    ];
    let caption = options
        .iter()
        .find(|(value, _)| value == comparison)
        .map_or("Is", |(_, label)| *label);
    menu::combo("comparison")
        .selected_text(caption)
        .show_ui(ui, |ui| {
            for (value, label) in options {
                ui.selectable_value(comparison, value, label);
            }
        });
}

#[cfg(test)]
mod tests {
    #[test]
    fn nested_groups_keep_totals_and_sibling_rows_when_a_child_is_collapsed() {
        let rows = || {
            [
                (
                    12,
                    vec!["Engineering".into(), "Electrical".into()],
                    Some(90),
                ),
                (
                    18,
                    vec!["Engineering".into(), "Mechanical".into()],
                    Some(60),
                ),
                (27, vec!["Production".into(), "Mechanical".into()], Some(30)),
            ]
            .into_iter()
        };
        let closed =
            std::collections::BTreeSet::from([vec!["engineering".into(), "electrical".into()]]);
        let table = super::grouped_rows(rows(), &closed);
        assert!(
            matches!(&table[0], super::GroupedRow::Group { label, count: 2, work: 150, .. } if label == "Engineering")
        );
        let ids: Vec<_> = table
            .into_iter()
            .filter_map(|row| match row {
                super::GroupedRow::Data(id) => Some(id),
                super::GroupedRow::Group { .. } => None,
            })
            .collect();
        assert_eq!(ids, [18, 27]);
    }
}
