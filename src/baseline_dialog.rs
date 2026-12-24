use crate::{App, menu, theme::Palette};
use chrono::Local;
use eframe::egui::{self, Id, RichText, TextWrapMode};
use jacaplan_core::{Baseline, BaselineRollup, Command, Plan, Task, TaskId, baseline_name};
use std::collections::BTreeSet;

#[derive(Clone, Copy)]
pub(super) enum BaselineAction {
    Capture,
    Clear,
}

pub(super) struct BaselineDraft {
    slot: u8,
    action: BaselineAction,
    tasks: BTreeSet<TaskId>,
    rollup: BaselineRollup,
}

pub(super) fn displayed_baselines<'a>(
    plan: &'a Plan,
    tracking: bool,
    selected: u8,
    overlays: Option<&BTreeSet<u8>>,
) -> impl Iterator<Item = (u8, &'a Baseline)> {
    plan.baselines().filter(move |&(slot, _)| {
        tracking && overlays.map_or(slot == selected, |slots| slots.contains(&slot))
    })
}

impl App {
    pub(super) fn displayed_baselines(&self) -> impl Iterator<Item = (u8, &Baseline)> {
        displayed_baselines(
            self.session.plan(),
            self.tracking,
            self.baseline_slot,
            self.baseline_overlays.as_ref(),
        )
    }

    pub(super) fn focused_baseline(&self) -> Option<(u8, &Baseline)> {
        self.displayed_baselines()
            .find(|&(slot, _)| slot == self.baseline_slot)
            .or_else(|| self.displayed_baselines().next())
    }

    pub(super) fn open_baseline_comparison(&mut self) {
        let saved: BTreeSet<_> = self
            .session
            .plan()
            .baselines()
            .map(|(slot, _)| slot)
            .collect();
        let mut draft = self
            .baseline_overlays
            .as_ref()
            .map(|slots| saved.intersection(slots).copied().collect::<BTreeSet<_>>())
            .unwrap_or_default();
        if draft.len() < 2 {
            draft.extend(saved.into_iter().take(3));
        }
        self.baseline_comparison = Some(draft);
    }

    pub(super) fn show_baseline_comparison(
        &mut self,
        ctx: &egui::Context,
        mut draft: BTreeSet<u8>,
    ) {
        let modal = egui::Modal::new(Id::new("compare-baselines")).show(ctx, |ui| {
            ui.set_width(320.0);
            ui.heading("Compare baselines");
            ui.label("Choose the saved baselines to display on the Gantt chart.");
            ui.separator();
            for (slot, saved) in self.session.plan().baselines() {
                let mut checked = draft.contains(&slot);
                ui.horizontal(|ui| {
                    let name = baseline_name(slot);
                    let color = Palette::ui(ui).baseline[usize::from(slot)];
                    if menu::check(ui, &mut checked, &name).changed() {
                        if checked {
                            draft.insert(slot);
                        } else {
                            draft.remove(&slot);
                        }
                    }
                    let (mark, _) =
                        ui.allocate_exact_size(egui::vec2(9.0, 9.0), egui::Sense::hover());
                    ui.painter().rect_filled(mark, 2, color);
                    if let Some(date) = saved.saved_on {
                        ui.label(RichText::new(crate::locale::get().date(date)).weak());
                    }
                });
            }
            ui.separator();
            ui.horizontal(|ui| {
                let apply = ui
                    .add_enabled_ui(draft.len() >= 2, |ui| menu::primary(ui, "Show baselines"))
                    .inner;
                (apply.clicked(), ui.button("Cancel").clicked())
            })
            .inner
        });
        let (apply, cancel) = modal.inner;
        if apply {
            self.baseline_overlays = Some(draft);
            self.tracking = true;
            self.scroll_to = true;
        } else if !cancel && !modal.should_close() {
            self.baseline_comparison = Some(draft);
        }
    }

    pub(super) fn open_baseline_tasks(&mut self, action: BaselineAction) {
        self.baseline_tasks = Some(BaselineDraft {
            slot: self.baseline_slot,
            action,
            tasks: self.baseline_selection(),
            rollup: BaselineRollup::default(),
        });
    }

    pub(super) fn show_baseline_tasks(&mut self, ctx: &egui::Context, mut draft: BaselineDraft) {
        let plan = self.session.plan();
        let baseline = plan.baseline_at(draft.slot);
        let capture = matches!(draft.action, BaselineAction::Capture);
        let mut candidates = Vec::new();
        for (index, task) in plan.tasks.iter().enumerate() {
            let available = if capture {
                plan.is_summary(index) || self.session.schedule().rows[index].scheduled
            } else {
                baseline.is_some_and(|saved| saved.tasks.contains_key(&task.id))
            };
            if available {
                candidates.push(task);
            } else {
                draft.tasks.remove(&task.id);
            }
        }
        let label = if capture {
            "Save selected tasks"
        } else {
            "Clear selected tasks"
        };
        let modal = egui::Modal::new(Id::new("selected-baseline-tasks")).show(ctx, |ui| {
            ui.set_width(390.0);
            ui.heading(if capture {
                "Set baseline for tasks"
            } else {
                "Clear baseline for tasks"
            });
            ui.label(RichText::new(baseline_name(draft.slot)).strong());
            ui.separator();
            if candidates.is_empty() {
                ui.label(if capture {
                    "No scheduled tasks to save."
                } else {
                    "No current tasks in this baseline."
                });
            }
            task_picker(ui, &candidates, &mut draft.tasks, 280.0);
            if capture {
                ui.separator();
                rollup_picker(ui, &mut draft.rollup);
            }
            ui.separator();
            ui.horizontal(|ui| {
                let apply = ui
                    .add_enabled_ui(!draft.tasks.is_empty(), |ui| menu::primary(ui, label))
                    .inner;
                (apply.clicked(), ui.button("Cancel").clicked())
            })
            .inner
        });
        let (apply, cancel) = modal.inner;
        if cancel || modal.should_close() {
            return;
        }
        if apply {
            let command = if capture {
                Command::CaptureTaskBaselines {
                    slot: draft.slot,
                    saved_on: Local::now().date_naive(),
                    tasks: draft.tasks.clone(),
                    rollup: draft.rollup,
                }
            } else {
                Command::ClearTaskBaselines {
                    slot: draft.slot,
                    tasks: draft.tasks.clone(),
                }
            };
            if self.command(command) {
                if capture {
                    self.tracking = true;
                }
                self.status = Some(format!("{} updated", baseline_name(draft.slot)));
                return;
            }
        }
        self.baseline_tasks = Some(draft);
    }
}

pub(super) fn task_picker(
    ui: &mut egui::Ui,
    candidates: &[&Task],
    selected: &mut BTreeSet<TaskId>,
    height: f32,
) {
    egui::ScrollArea::vertical().max_height(height).show_rows(
        ui,
        ui.spacing().interact_size.y,
        candidates.len(),
        |ui, rows| {
            for task in &candidates[rows] {
                let label = format!("#{}  {}", task.id, task.name);
                let mut checked = selected.contains(&task.id);
                ui.push_id(task.id.0, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space(task.depth.min(12) as f32 * 12.0);
                        ui.style_mut().wrap_mode = Some(TextWrapMode::Truncate);
                        ui.checkbox(&mut checked, &label).on_hover_text(label);
                    });
                });
                if checked {
                    selected.insert(task.id);
                } else {
                    selected.remove(&task.id);
                }
            }
        },
    );
}

pub(super) fn rollup_picker(ui: &mut egui::Ui, rollup: &mut BaselineRollup) {
    ui.checkbox(
        &mut rollup.to_all_summaries,
        "Roll up to all parent summaries",
    );
    ui.checkbox(
        &mut rollup.from_subtasks,
        "Rebuild selected summaries from saved subtasks",
    );
}
