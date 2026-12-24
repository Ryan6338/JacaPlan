use crate::{App, file_dialog, menu};
use eframe::egui::{Context, Id, Modal, ScrollArea};
use jacaplan_core::{Command, Session, master::StandaloneLinks};
use jacaplan_formats::master::{self, standalone::Refresh};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

pub(super) struct Review {
    master: Option<PathBuf>,
    refresh: Option<Refresh>,
    selected: BTreeSet<usize>,
    error: Option<String>,
}

impl Review {
    pub(super) fn new(child: &Path, links: &StandaloneLinks) -> Self {
        let master =
            (!links.master.as_os_str().is_empty()).then(|| child.with_file_name(&links.master));
        Self {
            master,
            refresh: None,
            selected: BTreeSet::new(),
            error: None,
        }
    }

    fn read(&mut self, child: &Path, existing: &StandaloneLinks) {
        self.refresh = None;
        self.selected.clear();
        let Some(path) = &self.master else { return };
        match master::standalone::read(path, child) {
            Ok(refresh) => {
                self.selected
                    .extend(refresh.links.entries.iter().enumerate().filter_map(
                        |(index, entry)| (!existing.entries.contains(entry)).then_some(index),
                    ));
                self.refresh = Some(refresh);
                self.error = None;
            }
            Err(error) => self.error = Some(format!("{error:#}")),
        }
    }

    fn proposal(&self, existing: &StandaloneLinks) -> Option<StandaloneLinks> {
        let refresh = self.refresh.as_ref()?;
        if self.selected.is_empty() {
            return None;
        }
        let mut proposed = existing.clone();
        proposed.master = refresh.links.master.clone();
        for &index in &self.selected {
            let fresh = &refresh.links.entries[index];
            let old = proposed.entries.iter_mut().find(|old| {
                old.link.predecessor == fresh.link.predecessor
                    && old.link.successor == fresh.link.successor
            });
            match old {
                Some(old) => *old = fresh.clone(),
                None => proposed.entries.push(fresh.clone()),
            }
        }
        Some(proposed)
    }
}

impl App {
    pub(super) fn show_external_links(&mut self, ctx: &Context, frame: Option<&eframe::Frame>) {
        let Some(mut review) = self.external_link_review.take() else {
            return;
        };
        let Some(child) = self.path.clone() else {
            return;
        };
        let response = Modal::new(Id::new("standalone-external-links")).show(ctx, |ui| {
            ui.set_width(690.0);
            ui.heading("External predecessors");
            ui.horizontal(|ui| {
                if menu::command(ui, "Choose governing master…", true).clicked()
                    && let Some(path) = file_dialog(frame).add_filter("JacaPlan master", &[master::EXTENSION]).pick_file()
                {
                    review.master = Some(path);
                    review.read(&child, &self.session.plan().external_links);
                }
                if menu::command(ui, "Refresh", review.master.is_some()).clicked() {
                    review.read(&child, &self.session.plan().external_links);
                }
                if let Some(path) = &review.master {
                    ui.label(path.display().to_string());
                }
            });
            if let Some(error) = &review.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            let existing = &self.session.plan().external_links;
            ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                for entry in &existing.entries {
                    ui.label(format!("{} / {} → task #{} · {} · last accepted {}",
                        entry.source_name, entry.task_name, entry.link.successor.task,
                        entry.link.link.display_with_units(self.session.plan().work_time_units), entry.boundary()));
                }
                if let Some(refresh) = &review.refresh {
                    for warning in &refresh.warnings {
                        ui.colored_label(ui.visuals().warn_fg_color, warning);
                    }
                    for (index, entry) in refresh.links.entries.iter().enumerate() {
                        let old = existing.entries.iter().find(|old| {
                            old.link.predecessor == entry.link.predecessor && old.link.successor == entry.link.successor
                        });
                        let old_date = old.map_or_else(|| "New link".into(), |old| old.boundary().to_string());
                        let mut selected = review.selected.contains(&index);
                        if ui.add_enabled_ui(old != Some(entry), |ui| ui.checkbox(&mut selected, format!(
                            "{} / {} → task #{} · {} · {} → {}",
                            entry.source_name, entry.task_name, entry.link.successor.task,
                            entry.link.link.display_with_units(self.session.plan().work_time_units), old_date, entry.boundary(),
                        )).changed()).inner {
                            if selected { review.selected.insert(index); } else { review.selected.remove(&index); }
                        }
                    }
                }
            });
            let proposal = review.proposal(existing);
            let ready = proposal.as_ref().is_some_and(|proposal| preview(ui, &self.session, proposal));
            ui.weak("If a source moved, relink it in the master and save the master before refreshing.");
            ui.horizontal(|ui| {
                if menu::command(ui, "Cancel", true).clicked() {
                    return true;
                }
                if ui.add_enabled_ui(ready, |ui| menu::primary(ui, "Accept selected")).inner.clicked()
                    && let Some(proposal) = proposal
                {
                    let current = review.refresh.as_ref().zip(review.master.as_ref());
                    let unchanged = current.is_some_and(|(old, path)| {
                        master::standalone::read(path, &child).is_ok_and(|fresh| fresh.links == old.links)
                    });
                    if unchanged {
                            return self.command(Command::SetExternalLinks(proposal));
                    } else {
                        review.read(&child, &self.session.plan().external_links);
                        review.error = Some("A source changed during review. Check the refreshed dates before accepting.".into());
                    }
                }
                false
            }).inner
        });
        if !response.inner && !response.should_close() {
            self.external_link_review = Some(review);
        }
    }
}

fn preview(ui: &mut eframe::egui::Ui, session: &Session, links: &StandaloneLinks) -> bool {
    match session.preview(Command::SetExternalLinks(links.clone())) {
        Ok((plan, schedule)) => {
            let changes: Vec<_> = plan
                .tasks
                .iter()
                .zip(session.schedule().rows.iter().zip(&schedule.rows))
                .filter(|(_, (old, new))| old.start != new.start || old.finish != new.finish)
                .collect();
            ui.strong(format!("{} tasks change dates", changes.len()));
            ScrollArea::vertical()
                .max_height(120.0)
                .id_salt("external-impact")
                .show(ui, |ui| {
                    for (task, (old, new)) in changes {
                        ui.label(format!(
                            "{} · {}–{} → {}–{}",
                            task.name,
                            old.start.date,
                            old.finish.date,
                            new.start.date,
                            new.finish.date
                        ));
                    }
                });
            true
        }
        Err(error) => {
            ui.colored_label(ui.visuals().error_fg_color, error.to_string());
            false
        }
    }
}
