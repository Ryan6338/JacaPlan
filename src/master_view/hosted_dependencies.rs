use eframe::egui::{self, Ui};
use jacaplan_core::{
    Dependency, Link,
    master::ExternalLinkStatus,
    server_api::{SharedMaster, SharedMasterDependencyEdit, SharedMasterSource, SharedMasterTask},
    shared_master::SharedMasterSchedule,
};

use super::short_link;
use crate::menu;

#[derive(Default)]
pub(super) struct DependencyEditor {
    predecessor: Option<SharedMasterTask>,
    successor: Option<SharedMasterTask>,
    relation: String,
}

impl DependencyEditor {
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        master: &SharedMaster,
        schedule: Option<&SharedMasterSchedule>,
        writable: bool,
    ) -> Option<Result<SharedMasterDependencyEdit, String>> {
        ui.heading("Cross-project dependencies");
        let mut edit = None;
        ui.add_enabled_ui(writable, |ui| {
            ui.horizontal_wrapped(|ui| {
                task_picker(ui, "Predecessor", &master.sources, &mut self.predecessor);
                task_picker(ui, "Successor", &master.sources, &mut self.successor);
                ui.add(
                    egui::TextEdit::singleline(&mut self.relation)
                        .desired_width(100.0)
                        .hint_text("FS, SS+2h…"),
                )
                .on_hover_text("Dependency type and lag");
                let ready = self
                    .predecessor
                    .as_ref()
                    .zip(self.successor.as_ref())
                    .filter(|(from, to)| from.project != to.project);
                if menu::command(ui, "Save dependency", ready.is_some()).clicked()
                    && let Some((from, to)) = ready
                {
                    let text = self.relation.trim();
                    let link = if text.is_empty() {
                        Ok(Link::default())
                    } else {
                        format!("1{text}")
                            .parse::<Dependency>()
                            .map(|dependency| dependency.link)
                            .map_err(|error| error.to_string())
                    };
                    edit = Some(link.map(|link| SharedMasterDependencyEdit {
                        expected_revision: master.revision,
                        predecessor: from.clone(),
                        successor: to.clone(),
                        link: Some(link),
                    }));
                }
            });
        });
        if master.dependencies.is_empty() {
            ui.weak("No cross-project dependencies are available.");
        }
        egui::ScrollArea::vertical()
            .id_salt("hosted-dependencies")
            .show(ui, |ui| {
                for (row, dep) in master.dependencies.iter().enumerate() {
                    ui.push_id(row, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(task_label(&master.sources, &dep.predecessor));
                            ui.label(short_link(dep.link));
                            ui.label(task_label(&master.sources, &dep.successor));
                            match schedule
                                .and_then(|schedule| schedule.status.get(row).copied().flatten())
                            {
                                Some(ExternalLinkStatus::Satisfied { .. }) => {
                                    ui.weak("Satisfied");
                                }
                                Some(ExternalLinkStatus::Conflict {
                                    required,
                                    scheduled,
                                }) => {
                                    ui.weak(format!(
                                        "Conflict · Requires {required} · Scheduled {scheduled}"
                                    ));
                                }
                                Some(ExternalLinkStatus::Inactive) => {
                                    ui.weak("Unavailable endpoint");
                                }
                                Some(ExternalLinkStatus::Unscheduled) => {
                                    ui.weak("Unscheduled");
                                }
                                None => {
                                    ui.weak("Schedule unavailable");
                                }
                            }
                            if menu::command(ui, "Edit", writable).clicked() {
                                self.predecessor = Some(dep.predecessor.clone());
                                self.successor = Some(dep.successor.clone());
                                self.relation = short_link(dep.link);
                            }
                            if menu::command(ui, "Remove dependency", writable).clicked() {
                                edit = Some(Ok(SharedMasterDependencyEdit {
                                    expected_revision: master.revision,
                                    predecessor: dep.predecessor.clone(),
                                    successor: dep.successor.clone(),
                                    link: None,
                                }));
                            }
                        });
                    });
                }
            });
        edit
    }
}

fn task_picker(
    ui: &mut Ui,
    label: &'static str,
    sources: &[SharedMasterSource],
    selected: &mut Option<SharedMasterTask>,
) {
    if selected
        .as_ref()
        .is_some_and(|task| named_task(sources, task).is_none())
    {
        *selected = None;
    }
    menu::combo(label)
        .selected_text(
            selected
                .as_ref()
                .map_or_else(|| label.into(), |task| task_label(sources, task)),
        )
        .show_ui(ui, |ui| {
            for source in sources
                .iter()
                .filter(|source| source.editor.access.tasks.read)
            {
                ui.strong(&source.editor.plan.name);
                for task in &source.editor.plan.tasks {
                    ui.selectable_value(
                        selected,
                        Some(SharedMasterTask {
                            project: source.project.clone(),
                            task: task.id,
                        }),
                        &task.name,
                    );
                }
            }
        });
}

fn task_label(sources: &[SharedMasterSource], task: &SharedMasterTask) -> String {
    named_task(sources, task).map_or_else(
        || "Unavailable task".into(),
        |(plan, name)| format!("{plan} · {name} · #{}", task.task),
    )
}

fn named_task<'a>(
    sources: &'a [SharedMasterSource],
    task: &SharedMasterTask,
) -> Option<(&'a str, &'a str)> {
    let source = sources
        .iter()
        .find(|source| source.project == task.project && source.editor.access.tasks.read)?;
    let plan = &source.editor.plan;
    let task = plan.tasks.get(plan.index(task.task)?)?;
    Some((&plan.name, &task.name))
}
