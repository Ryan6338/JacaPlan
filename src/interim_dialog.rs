use crate::{
    App,
    baseline_dialog::{rollup_picker, task_picker},
    menu,
};
use chrono::Local;
use eframe::egui::{self, Id, RichText};
use jacaplan_core::{
    BaselineRollup, Command, InterimPlan, InterimSource, MAX_INTERIM_SLOT, TaskId, baseline_name,
    interim_name,
};
use std::collections::BTreeSet;

pub(super) struct InterimDraft {
    slot: u8,
    source: InterimSource,
    selected_only: bool,
    selected: BTreeSet<TaskId>,
    rollup: BaselineRollup,
}

impl App {
    pub(super) fn displayed_interim(&self) -> Option<(u8, &InterimPlan)> {
        let slot = self.interim_overlay?;
        Some((slot, self.session.plan().interim_plans.get(&slot)?))
    }

    pub(super) fn open_interim_plans(&mut self) {
        let plan = self.session.plan();
        let slot = (1..=MAX_INTERIM_SLOT)
            .find(|slot| !plan.interim_plans.contains_key(slot))
            .or(self.interim_overlay)
            .unwrap_or(1);
        self.interim_dialog = Some(InterimDraft {
            slot,
            source: InterimSource::Current,
            selected_only: false,
            selected: self.baseline_selection(),
            rollup: BaselineRollup::default(),
        });
    }

    pub(super) fn show_interim_plans(&mut self, ctx: &egui::Context, mut draft: InterimDraft) {
        let writable = crate::workspace::can_edit_analysis(self.project_access());
        let plan = self.session.plan();
        let source_name = |source| match source {
            InterimSource::Current => "Current schedule".into(),
            InterimSource::Baseline(slot) => baseline_name(slot),
            InterimSource::Interim(slot) => interim_name(slot),
        };
        let modal = egui::Modal::new(Id::new("interim-plans")).show(ctx, |ui| {
            ui.set_width(376.0);
            ui.heading("Interim plans");
            ui.horizontal(|ui| {
                ui.label("Date fields");
                menu::combo("interim-slot")
                    .selected_text(interim_name(draft.slot))
                    .show_ui(ui, |ui| {
                        for slot in 1..=MAX_INTERIM_SLOT {
                            let mut label = RichText::new(interim_name(slot));
                            if plan.interim_plans.contains_key(&slot) {
                                label = label.strong();
                            }
                            ui.selectable_value(&mut draft.slot, slot, label);
                        }
                    });
            });
            if draft.source == InterimSource::Interim(draft.slot) {
                draft.source = InterimSource::Current;
            }
            let saved = plan.interim_plans.get(&draft.slot);
            if let Some(saved) = saved {
                ui.horizontal(|ui| {
                    let mut show = self.interim_overlay == Some(draft.slot);
                    if ui.checkbox(&mut show, "Show on Gantt").changed() {
                        self.interim_overlay = show.then_some(draft.slot);
                        self.scroll_to = true;
                    }
                    if let Some(day) = saved.saved_on {
                        ui.label(
                            RichText::new(format!("Saved {}", crate::locale::get().date(day)))
                                .weak(),
                        );
                    }
                });
            }
            ui.add_enabled_ui(writable, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Copy dates from");
                    menu::combo("interim-source")
                        .selected_text(source_name(draft.source))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut draft.source,
                                InterimSource::Current,
                                "Current schedule",
                            );
                            for (slot, _) in plan.baselines() {
                                ui.selectable_value(
                                    &mut draft.source,
                                    InterimSource::Baseline(slot),
                                    baseline_name(slot),
                                );
                            }
                            for &slot in plan
                                .interim_plans
                                .keys()
                                .filter(|&&slot| slot != draft.slot)
                            {
                                ui.selectable_value(
                                    &mut draft.source,
                                    InterimSource::Interim(slot),
                                    interim_name(slot),
                                );
                            }
                        });
                });
                ui.separator();
                ui.horizontal(|ui| {
                    ui.radio_value(&mut draft.selected_only, false, "Entire project");
                    ui.radio_value(&mut draft.selected_only, true, "Selected tasks");
                });
                if draft.selected_only {
                    let candidates: Vec<_> = plan.tasks.iter().collect();
                    task_picker(ui, &candidates, &mut draft.selected, 155.0);
                    ui.separator();
                    rollup_picker(ui, &mut draft.rollup);
                }
            });
            ui.separator();
            let scope_valid = !draft.selected_only || !draft.selected.is_empty();
            ui.horizontal(|ui| {
                let save = ui
                    .add_enabled_ui(writable && scope_valid && !plan.tasks.is_empty(), |ui| {
                        menu::primary(ui, "Save interim plan")
                    })
                    .inner
                    .clicked();
                let clear = ui
                    .add_enabled(
                        writable && scope_valid && saved.is_some(),
                        egui::Button::new("Clear dates"),
                    )
                    .clicked();
                (save, clear, ui.button("Close").clicked())
            })
            .inner
        });
        let (save, clear, close) = modal.inner;
        if close || modal.should_close() {
            return;
        }
        if save || clear {
            let tasks = draft.selected_only.then(|| draft.selected.clone());
            let command = if save {
                Command::SaveInterimPlan {
                    slot: draft.slot,
                    source: draft.source,
                    saved_on: Local::now().date_naive(),
                    tasks,
                    rollup: if draft.selected_only {
                        draft.rollup
                    } else {
                        BaselineRollup::default()
                    },
                }
            } else {
                Command::ClearInterimPlan {
                    slot: draft.slot,
                    tasks,
                }
            };
            if self.command(command) {
                if save {
                    self.interim_overlay = Some(draft.slot);
                }
                self.scroll_to = true;
                self.status = Some(format!("{} updated", interim_name(draft.slot)));
                return;
            }
        }
        self.interim_dialog = Some(draft);
    }
}
