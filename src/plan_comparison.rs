use crate::{App, file_dialog, menu};
use eframe::egui::{Context, Id, Modal, ScrollArea};
use jacaplan_core::Session;
use jacaplan_formats::{
    NATIVE_EXTENSION,
    plan_diff::{self, Change, Identity},
};
use std::path::PathBuf;

#[derive(Default)]
pub(super) struct PlanComparison {
    earlier: Option<(PathBuf, Session)>,
    later: Option<(PathBuf, Session)>,
    shared_ids: bool,
    changes: Vec<Change>,
    selected: Option<usize>,
    filter: String,
    full_record: bool,
    error: Option<String>,
}

impl PlanComparison {
    fn recalculate(&mut self) {
        self.selected = None;
        self.changes.clear();
        if let Some(((_, earlier), (_, later))) = self.earlier.as_ref().zip(self.later.as_ref()) {
            let identity = if self.shared_ids {
                Identity::SharedIds
            } else {
                Identity::Unverified
            };
            self.changes = plan_diff::compare_sessions(earlier, later, identity);
            self.error = None;
        }
    }
}

impl App {
    pub(super) fn show_plan_comparison(&mut self, ctx: &Context, frame: Option<&eframe::Frame>) {
        let Some(mut comparison) = self.plan_comparison.take() else {
            return;
        };
        let response = Modal::new(Id::new("compare-saved-project-versions")).show(ctx, |ui| {
            ui.set_width(700.0);
            ui.heading("Compare saved project versions");
            let mut recalculate = false;
            for (label, slot) in [("Choose earlier file…", &mut comparison.earlier), ("Choose later file…", &mut comparison.later)] {
                ui.horizontal(|ui| {
                    if menu::command(ui, label, true).clicked()
                        && let Some(path) = file_dialog(frame).add_filter("JacaPlan project", &[NATIVE_EXTENSION]).pick_file()
                    {
                        match jacaplan_formats::open_native_session(&path) {
                            Ok(plan) => { *slot = Some((path, plan)); recalculate = true; comparison.error = None; }
                            Err(error) => comparison.error = Some(format!("{error:#}")),
                        }
                    }
                    if let Some((path, plan)) = slot {
                        ui.label(format!("{} · {}", plan.plan().name, path.display()));
                    }
                });
            }
            if recalculate {
                comparison.shared_ids = false;
            }
            if comparison.earlier.is_some() && comparison.later.is_some() {
                recalculate |= ui.checkbox(&mut comparison.shared_ids, "These files are revisions of the same project").changed();
                if !comparison.shared_ids {
                    ui.weak("IDs used in both files are unverified until you confirm their shared history.");
                }
            }
            if recalculate {
                comparison.recalculate();
            }
            if let Some(error) = &comparison.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            if comparison.earlier.is_some() && comparison.later.is_some() {
                ui.horizontal(|ui| {
                    ui.label("Find changes");
                    ui.text_edit_singleline(&mut comparison.filter);
                    ui.label(format!("{} records", comparison.changes.len()));
                });
                let filter = comparison.filter.trim().to_lowercase();
                let visible: Vec<_> = comparison.changes.iter().enumerate().filter(|(_, change)| {
                    filter.is_empty() || change.before.as_ref().into_iter().chain(change.after.as_ref())
                        .any(|value| value.to_lowercase().contains(&filter))
                        || change.entity.label().to_lowercase().contains(&filter)
                        || change.kind.label().to_lowercase().contains(&filter)
                }).collect();
                ScrollArea::vertical().id_salt("plan-comparison-rows").max_height(220.0)
                    .show_rows(ui, 26.0, visible.len(), |ui, range| {
                        for &(index, change) in &visible[range] {
                            let label = format!("{} · {} · {} → {}",
                                change.kind.label(), change.entity.label(),
                                change.before.as_deref().unwrap_or("—"), change.after.as_deref().unwrap_or("—"));
                            if ui.selectable_label(comparison.selected == Some(index), label).clicked() {
                                comparison.selected = Some(index);
                            }
                        }
                    });
                if let Some(change) = comparison.selected.and_then(|index| comparison.changes.get(index)) {
                    ui.separator();
                    ui.strong(format!("{} · {}", change.entity.label(), change.kind.label()));
                    if change.kind == plan_diff::Kind::Changed {
                        ui.checkbox(&mut comparison.full_record, "Show full record");
                    }
                    if change.kind == plan_diff::Kind::Unverified {
                        ui.weak("These are separate source records with the same numeric ID.");
                    }
                    ScrollArea::vertical().id_salt("plan-comparison-details").max_height(155.0).show(ui, |ui| {
                        eframe::egui::Grid::new("plan-comparison-values").striped(true).show(ui, |ui| {
                            ui.strong("Field"); ui.strong("Earlier file"); ui.strong("Later file"); ui.end_row();
                            for field in change.fields.iter().filter(|field| {
                                comparison.full_record || change.kind != plan_diff::Kind::Changed || field.before != field.after
                            }) {
                                ui.label(field.field);
                                ui.label(field.before.as_deref().unwrap_or("—"));
                                ui.label(field.after.as_deref().unwrap_or("—"));
                                ui.end_row();
                            }
                        });
                    });
                }
            }
            menu::command(ui, "Close", true).clicked()
        });
        if !response.inner && !response.should_close() {
            self.plan_comparison = Some(comparison);
        }
    }
}
