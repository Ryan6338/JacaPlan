use crate::{App, menu};
use eframe::egui::{self, Context, DragValue, Id, Modal, ScrollArea};
use jacaplan_core::{Command, Plan, TaskId, WbsLevel, WbsScheme, WbsSequence};
use std::collections::BTreeMap;

pub(super) struct WbsDraft {
    original: WbsScheme,
    pub scheme: WbsScheme,
    selected: Option<TaskId>,
    branch: bool,
    preview: Option<(u64, BTreeMap<TaskId, String>)>,
    error: Option<String>,
}

impl WbsDraft {
    pub fn new(plan: &Plan, selected: Option<TaskId>) -> Self {
        Self {
            original: plan.wbs_scheme.clone(),
            scheme: plan.wbs_scheme.clone(),
            selected,
            branch: false,
            preview: None,
            error: None,
        }
    }

    fn root(&self) -> Option<TaskId> {
        self.selected.filter(|_| self.branch)
    }
}

impl App {
    pub(super) fn show_wbs_dialog(&mut self, ctx: &Context) {
        let Some(mut draft) = self.wbs_dialog.take() else {
            return;
        };
        let plan = self.session.plan();
        let revision = self.session.revision();
        let modal = Modal::new(Id::new("work-breakdown-structure")).show(ctx, |ui| {
            ui.set_width(500.0);
            ui.heading("Work breakdown structure");
            ui.horizontal(|ui| {
                ui.label("Project prefix");
                if ui.text_edit_singleline(&mut draft.scheme.prefix).changed() { draft.preview = None; }
            });
            let mut remove = None;
            for (index, level) in draft.scheme.levels.iter_mut().enumerate() {
                ui.push_id(index, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(format!("Level {}", index + 1));
                        menu::combo("sequence").selected_text(level.sequence.label()).show_ui(ui, |ui| {
                            for sequence in WbsSequence::ALL {
                                if ui.selectable_value(&mut level.sequence, sequence, sequence.label()).changed() {
                                    draft.preview = None;
                                }
                            }
                        });
                        ui.label("Width");
                        if ui.add(DragValue::new(&mut level.length).range(0..=24)).changed() { draft.preview = None; }
                        ui.label("Separator");
                        if ui.add(egui::TextEdit::singleline(&mut level.separator).desired_width(36.0)).changed() {
                            draft.preview = None;
                        }
                        if menu::command(ui, "Remove", true).clicked() { remove = Some(index); }
                    });
                });
            }
            if let Some(index) = remove {
                draft.scheme.levels.remove(index);
                draft.preview = None;
            }
            if menu::command(ui, "Add level", draft.scheme.levels.len() <= jacaplan_core::MAX_DEPTH).clicked() {
                draft.scheme.levels.push(WbsLevel::default());
                draft.preview = None;
            }
            ui.weak("Width 0 allows any length. Existing codes stay in place until you edit or renumber them.");
            ui.horizontal(|ui| {
                if ui.selectable_value(&mut draft.branch, false, "Entire project").changed() {
                    draft.preview = None;
                }
                if ui.add_enabled_ui(draft.selected.is_some(), |ui| {
                    ui.selectable_value(&mut draft.branch, true, "Selected branch").changed()
                }).inner {
                    draft.preview = None;
                }
            });
            if draft.preview.as_ref().is_some_and(|(source, _)| *source != revision) {
                draft.preview = None;
                draft.error = Some("The plan changed. Preview the numbering again.".into());
            }
            if menu::command(ui, "Preview renumbering", !plan.tasks.is_empty()).clicked() {
                match draft.scheme.numbering(plan, draft.root()) {
                    Ok(mut codes) => {
                        codes.retain(|id, code| plan.wbs_code(*id) != Some(code.as_str()));
                        draft.preview = Some((revision, codes));
                        draft.error = None;
                    }
                    Err(error) => { draft.preview = None; draft.error = Some(error.to_string()); }
                }
            }
            if let Some(error) = &draft.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            if let Some((_, codes)) = &draft.preview {
                ui.strong(format!("{} code changes", codes.len()));
                ScrollArea::vertical().max_height(210.0).show(ui, |ui| {
                    for task in &plan.tasks {
                        if let Some(code) = codes.get(&task.id) {
                            ui.label(format!("#{} {} · {} → {}", task.id, task.name,
                                plan.wbs_code(task.id).unwrap_or("—"), code));
                        }
                    }
                });
            }
            ui.horizontal(|ui| {
                let save = menu::command(ui, "Save numbering rules", draft.scheme != draft.original).clicked();
                let apply = menu::command(ui, "Apply renumbering", draft.preview.as_ref().is_some_and(|(_, codes)| !codes.is_empty())).clicked();
                let cancel = menu::command(ui, "Cancel", true).clicked();
                (save, apply, cancel)
            }).inner
        });
        let (save, apply, cancel) = modal.inner;
        if save || apply {
            let mut commands = Vec::new();
            if draft.scheme != self.session.plan().wbs_scheme {
                commands.push(Command::SetWbsScheme(draft.scheme.clone()));
            }
            if apply {
                if !draft
                    .preview
                    .as_ref()
                    .is_some_and(|(source, _)| *source == self.session.revision())
                {
                    draft.error = Some("The plan changed. Preview the numbering again.".into());
                    self.wbs_dialog = Some(draft);
                    return;
                }
                commands.push(Command::RenumberWbs(draft.root()));
            }
            if self.command(Command::Batch(commands)) {
                return;
            }
        }
        if !cancel && !modal.should_close() {
            self.wbs_dialog = Some(draft);
        }
    }
}
