use crate::{App, menu, resources::money};
use chrono::Local;
use eframe::egui::{self, RichText, Ui};
use jacaplan_core::{
    Command, EarnedValue, EarnedValueMethod, EarnedValueOptions, EarnedValueReport,
    MAX_BASELINE_SLOT, Plan, Schedule, baseline_name,
};

pub(super) struct EarnedValueDraft {
    date: String,
    original: EarnedValueOptions,
    options: EarnedValueOptions,
    report: EarnedValueReport,
}

impl EarnedValueDraft {
    pub(super) fn refresh(&mut self, plan: &Plan, schedule: &Schedule) {
        let through = crate::locale::DateInput::project(plan)
            .date(&self.date)
            .unwrap_or(self.report.through);
        self.report =
            EarnedValueReport::calculate(plan, schedule, through, self.options.baseline_slot);
        if self.options.default_method == self.original.default_method {
            self.options.default_method = plan.earned_value.default_method;
            self.original.default_method = plan.earned_value.default_method;
        }
    }
}

impl App {
    pub(super) fn open_earned_value(&mut self) {
        let plan = self.session.plan();
        let through = plan
            .resources
            .status_date
            .unwrap_or_else(|| Local::now().date_naive());
        self.earned_value = Some(EarnedValueDraft {
            date: through.to_string(),
            original: plan.earned_value,
            options: plan.earned_value,
            report: EarnedValueReport::calculate(
                plan,
                self.session.schedule(),
                through,
                plan.earned_value.baseline_slot,
            ),
        });
    }

    pub(super) fn show_earned_value(&mut self, ctx: &egui::Context, mut draft: EarnedValueDraft) {
        let writable = crate::workspace::can_edit_analysis(self.project_access());
        let plan = self.session.plan();
        let current = plan.earned_value;
        let mut save = None;
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::new("earned-value")).show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width() - 72.0).clamp(300.0, 1120.0));
            ui.heading("Earned value");
            ui.horizontal_wrapped(|ui| {
                ui.label("Through");
                ui.add(
                    egui::TextEdit::singleline(&mut draft.date)
                        .desired_width(106.0)
                        .hint_text("YYYY-MM-DD"),
                );
                ui.label("Baseline");
                menu::combo("earned-value-baseline")
                    .selected_text(baseline_name(draft.options.baseline_slot))
                    .show_ui(ui, |ui| {
                        for slot in 0..=MAX_BASELINE_SLOT {
                            let label = if plan.baseline_at(slot).is_some() {
                                baseline_name(slot)
                            } else {
                                format!("{} (empty)", baseline_name(slot))
                            };
                            ui.selectable_value(&mut draft.options.baseline_slot, slot, label);
                        }
                    });
                ui.label("Method for new tasks");
                ui.add_enabled_ui(writable, |ui| {
                    menu::combo("earned-value-default")
                    .selected_text(draft.options.default_method.label())
                    .show_ui(ui, |ui| {
                        for method in [
                            EarnedValueMethod::PercentComplete,
                            EarnedValueMethod::PhysicalPercentComplete,
                        ] {
                            ui.selectable_value(
                                &mut draft.options.default_method,
                                method,
                                method.label(),
                            );
                        }
                        });
                });
            });
            if let Some(through) = crate::locale::project_date(&draft.date) {
                if (through, draft.options.baseline_slot)
                    != (draft.report.through, draft.report.slot)
                {
                    draft.refresh(plan, self.session.schedule());
                }
                if draft.report.baseline_currency.is_none() {
                    ui.label("Save a baseline to calculate planned and earned value.");
                } else if draft.report.baseline_currency.as_deref()
                    != Some(&draft.report.actual_currency)
                {
                    ui.label("The baseline and current project use different currencies.");
                }
                if draft.report.project.actual.is_none() {
                    ui.label("Undated cost entries make actual cost unavailable for this reporting date.");
                }
                if draft
                    .report
                    .tasks
                    .iter()
                    .any(|row| row.values.earned_is_estimate)
                {
                    ui.label(
                        "≈ marks earned value based on an estimated work schedule or cost allocation.",
                    );
                }
                show_values(
                    ui,
                    plan,
                    &draft.report,
                    (ctx.screen_rect().height() - 260.0).clamp(100.0, 525.0),
                );
            } else {
                ui.colored_label(
                    ui.visuals().error_fg_color,
                    "Enter the reporting date as YYYY-MM-DD.",
                );
            }
            let mut merged = current;
            let baseline_conflict = crate::workspace::merge_draft_field(
                &mut merged.baseline_slot, &draft.original.baseline_slot, draft.options.baseline_slot,
            ).is_err();
            let method_conflict = crate::workspace::merge_draft_field(
                &mut merged.default_method, &draft.original.default_method, draft.options.default_method,
            ).is_err();
            let conflict = baseline_conflict || method_conflict;
            if writable && conflict {
                ui.label("A collaborator changed the same earned value settings.");
                ui.horizontal(|ui| {
                    let shared = ui.button("Use shared settings").clicked();
                    let keep = ui.button("Keep my settings").clicked();
                    if shared || keep {
                        if baseline_conflict {
                            draft.original.baseline_slot = current.baseline_slot;
                            if shared {
                                draft.options.baseline_slot = current.baseline_slot;
                            }
                        }
                        if method_conflict {
                            draft.original.default_method = current.default_method;
                            if shared {
                                draft.options.default_method = current.default_method;
                            }
                        }
                    }
                });
            }
            ui.horizontal(|ui| {
                if menu::command(ui, "Save settings", writable && !conflict && current != merged).clicked() {
                    save = Some(merged);
                }
                close = menu::command(ui, "Close", true).clicked();
            });
        });
        if let Some(options) = save
            && self.command(Command::SetEarnedValueOptions(options))
        {
            draft.original = draft.options;
        }
        if !close && !modal.should_close() {
            self.earned_value = Some(draft);
        }
    }
}

fn show_values(ui: &mut Ui, plan: &Plan, report: &EarnedValueReport, height: f32) {
    let baseline = report
        .baseline_currency
        .as_deref()
        .unwrap_or(&report.actual_currency);
    let costs = |value: EarnedValue| {
        let amount = |value: Option<u128>, currency: &str| {
            value.map_or_else(|| "—".to_owned(), |v| money(v, currency))
        };
        let signed = |value: Option<i128>| {
            value.map_or_else(
                || "—".to_owned(),
                |v| {
                    format!(
                        "{}{}",
                        if v < 0 { "−" } else { "" },
                        money(v.unsigned_abs(), baseline)
                    )
                },
            )
        };
        let ratio =
            |value: Option<f64>| value.map_or_else(|| "—".to_owned(), |v| format!("{v:.2}"));
        [
            amount(value.budget, baseline),
            amount(value.planned, baseline),
            if value.earned_is_estimate {
                format!("≈{}", amount(value.earned, baseline))
            } else {
                amount(value.earned, baseline)
            },
            amount(value.actual, &report.actual_currency),
            signed(value.schedule_variance),
            signed(value.cost_variance),
            ratio(value.schedule_index),
            ratio(value.cost_index),
            amount(value.estimate_at_completion, baseline),
            amount(value.estimate_to_complete, baseline),
            signed(value.variance_at_completion),
            ratio(value.to_complete_index),
        ]
    };
    let columns = [("Task", 212.0)]
        .into_iter()
        .chain(
            [
                "BAC",
                "PV / BCWS",
                "EV / BCWP",
                "AC / ACWP",
                "SV",
                "CV",
                "SPI",
                "CPI",
                "EAC",
                "ETC",
                "VAC",
                "TCPI",
            ]
            .map(|header| (header, 106.0)),
        )
        .collect::<Vec<_>>();
    let rows: Vec<_> = std::iter::once(None)
        .chain((0..plan.tasks.len()).map(Some))
        .collect();
    crate::table::show(
        ui,
        "earned-value",
        &columns,
        &rows,
        |&row| row.map(|index| plan.tasks[index].id),
        height + crate::table::ROW_HEIGHT,
        |row, &index| {
            let (name, values, strong, indent) = if let Some(index) = index {
                let task = &plan.tasks[index];
                (
                    task.name.clone(),
                    report.tasks[index].values,
                    plan.is_summary(index),
                    task.depth.min(11) as f32 * 10.0,
                )
            } else {
                (plan.name.clone(), report.project, true, 0.0)
            };
            let text = |value: String| {
                let text = RichText::new(value);
                if strong { text.strong() } else { text }
            };
            row.indented_text(text(name), indent);
            for value in costs(values) {
                row.text(text(value));
            }
        },
    );
}
