use eframe::egui::{self, Ui};
use jacaplan_core::{
    MAX_MONEY, Plan, ResourceId, ResourceKind, WorkDuration,
    report::{BudgetAssignment, ReportBudget},
};
use std::collections::BTreeMap;

pub(crate) struct BudgetEditor {
    cost: String,
    work: String,
    selected: Option<ResourceId>,
    drafts: BTreeMap<ResourceId, AssignmentDraft>,
}

#[derive(Default)]
struct AssignmentDraft {
    total: String,
    dated: String,
}

impl BudgetEditor {
    pub fn new(plan: &Plan) -> Self {
        let budget = &plan.report_budget;
        let drafts = budget
            .assignments
            .iter()
            .map(|(&id, assignment)| {
                let amount = |value| format_amount(assignment.kind, value);
                let dates = assignment
                    .dated
                    .iter()
                    .map(|(date, &value)| format!("{date} {}", amount(value)))
                    .collect::<Vec<_>>()
                    .join("\n");
                (
                    id,
                    AssignmentDraft {
                        total: amount(assignment.total),
                        dated: dates,
                    },
                )
            })
            .collect();
        Self {
            cost: budget.cost.map_or_else(String::new, |amount| {
                format_amount(ResourceKind::Cost, amount)
            }),
            work: budget
                .work
                .map_or_else(String::new, |work| work.to_string()),
            selected: plan
                .resources
                .pool
                .values()
                .find(|resource| resource.budget)
                .map(|resource| resource.id),
            drafts,
        }
    }

    pub fn draw(&mut self, ui: &mut Ui, plan: &Plan) -> Result<ReportBudget, String> {
        ui.heading("Project report budget");
        ui.label(format!(
            "Additional undated cost ({})",
            plan.resources.currency
        ));
        ui.add(egui::TextEdit::singleline(&mut self.cost));
        ui.label("Additional undated work");
        ui.add(egui::TextEdit::singleline(&mut self.work).hint_text("For example, 120h"));
        ui.separator();
        let resources = plan
            .resources
            .pool
            .values()
            .filter(|resource| resource.budget);
        if resources.clone().next().is_some() {
            ui.label("Project summary budget assignment");
            crate::menu::combo("budget-resource")
                .selected_text(
                    self.selected
                        .and_then(|id| plan.resources.pool.get(&id))
                        .map_or("Choose a resource", |resource| &resource.name),
                )
                .width(270.0)
                .show_ui(ui, |ui| {
                    for resource in resources {
                        ui.selectable_value(
                            &mut self.selected,
                            Some(resource.id),
                            format!("{} ({}) · #{}", resource.name, resource.kind, resource.id),
                        );
                    }
                });
        } else {
            ui.label(
                "Mark a resource as a budget resource in the Resource Sheet to assign it here.",
            );
        }
        if let Some(resource) = self.selected.and_then(|id| plan.resources.pool.get(&id)) {
            let assignment = self.drafts.entry(resource.id).or_default();
            let unit = match resource.kind {
                ResourceKind::Work => "work duration",
                ResourceKind::Material if !resource.material_label.is_empty() => {
                    &resource.material_label
                }
                ResourceKind::Material => "material units",
                ResourceKind::Cost => &plan.resources.currency,
            };
            ui.label(format!("Total ({unit})"));
            ui.add(
                egui::TextEdit::singleline(&mut assignment.total)
                    .hint_text("Leave blank to total the dated amounts"),
            );
            ui.label("Dated amounts, one YYYY-MM-DD amount per line");
            let example = match resource.kind {
                ResourceKind::Work => "2026-01-12 8h",
                ResourceKind::Material => "2026-01-12 12.5",
                ResourceKind::Cost => "2026-01-12 250.00",
            };
            ui.add(
                egui::TextEdit::multiline(&mut assignment.dated)
                    .desired_rows(4)
                    .hint_text(example),
            );
            if ui.button("Remove assignment").clicked() {
                self.drafts.remove(&resource.id);
            }
        }
        let mut budget = ReportBudget {
            cost: optional_amount(ResourceKind::Cost, &self.cost)?,
            work: optional_amount(ResourceKind::Work, &self.work)?.map(WorkDuration::from_minutes),
            ..ReportBudget::default()
        };
        for (&id, draft) in &self.drafts {
            let Some(resource) = plan
                .resources
                .pool
                .get(&id)
                .filter(|resource| resource.budget)
            else {
                continue;
            };
            if let Some(assignment) = draft
                .parse(resource.kind)
                .map_err(|error| format!("{}: {error}", resource.name))?
            {
                budget.assignments.insert(id, assignment);
            }
        }
        Ok(budget)
    }
}

impl AssignmentDraft {
    fn parse(&self, kind: ResourceKind) -> Result<Option<BudgetAssignment>, String> {
        let mut dated = BTreeMap::new();
        for line in self
            .dated
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
        {
            let (date, amount) = line
                .split_once(char::is_whitespace)
                .ok_or("Enter a date and amount on each line.")?;
            let date = date.parse().map_err(|_| "Enter dates as YYYY-MM-DD.")?;
            let amount = optional_amount(kind, amount)?.ok_or("Enter an amount for each date.")?;
            if dated.insert(date, amount).is_some() {
                return Err(format!("Enter one amount for {date}."));
            }
        }
        let total = match optional_amount(kind, &self.total)? {
            Some(total) => total,
            None if dated.is_empty() => return Ok(None),
            None => dated
                .values()
                .try_fold(0_u64, |sum, &value| sum.checked_add(value))
                .ok_or("The budget total is too large.")?,
        };
        let assignment = BudgetAssignment { kind, total, dated };
        if !assignment.valid() {
            return Err("Check the dates and enter a supported total at least as large as the dated amounts.".into());
        }
        Ok(Some(assignment))
    }
}

fn optional_amount(kind: ResourceKind, amount: &str) -> Result<Option<u64>, String> {
    let amount = amount.trim();
    if amount.is_empty() {
        return Ok(None);
    }
    let value = match kind {
        ResourceKind::Work => amount
            .parse::<WorkDuration>()
            .map(|work| work.minutes())
            .map_err(|error| error.to_string()),
        ResourceKind::Material => crate::resource_cells::number(amount, 3, u64::from(u32::MAX)),
        ResourceKind::Cost => crate::resource_cells::number(amount, 2, MAX_MONEY),
    }?;
    Ok(Some(value))
}

fn format_amount(kind: ResourceKind, amount: u64) -> String {
    match kind {
        ResourceKind::Cost => crate::resource_cells::decimal_text(amount, 2),
        ResourceKind::Material => crate::resource_cells::decimal_text(amount, 3),
        ResourceKind::Work => WorkDuration::from_minutes(amount).to_string(),
    }
}
