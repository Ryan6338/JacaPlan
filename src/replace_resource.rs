use crate::{App, locale, menu};
use eframe::egui::{Context, Id, Modal, ScrollArea, Ui};
use jacaplan_core::{Command, Plan, ResourceId, ResourceKind, Session, TaskId};
use std::collections::BTreeSet;

pub(super) struct Draft {
    selected: BTreeSet<TaskId>,
    from: Option<ResourceId>,
    to: Option<ResourceId>,
    preview: Option<Preview>,
    error: Option<String>,
}

struct Preview {
    revision: u64,
    changes: Vec<String>,
    skipped: Vec<String>,
    command: Option<Command>,
}

impl Draft {
    pub(super) fn new(selected: BTreeSet<TaskId>) -> Self {
        Self {
            selected,
            from: None,
            to: None,
            preview: None,
            error: None,
        }
    }

    fn preview(
        &self,
        session: &Session,
        from: ResourceId,
        to: ResourceId,
    ) -> Result<Preview, String> {
        let plan = session.plan();
        let mut ready = BTreeSet::new();
        let mut skipped = Vec::new();
        for &task in &self.selected {
            if let Some(reason) = session.team_replacement_issue(task, from, to) {
                let name = plan
                    .index(task)
                    .map_or("Task", |index| &plan.tasks[index].name);
                skipped.push(format!("#{task} {name} · {reason}"));
            } else {
                ready.insert(task);
            }
        }
        let mut changes = Vec::new();
        let command = if ready.is_empty() {
            None
        } else {
            let command = Command::ReplaceTeamResource {
                tasks: ready.clone(),
                from,
                to,
            };
            let (_, after) = session
                .preview(command.clone())
                .map_err(|error| error.to_string())?;
            let before = session.schedule();
            let currency = &plan.resources.currency;
            for &task in &ready {
                let index = plan.index(task).unwrap();
                let name = &plan.tasks[index].name;
                let cost = |schedule: &jacaplan_core::Schedule| {
                    let cents = schedule
                        .resources
                        .task_totals
                        .get(&task)
                        .map_or(0, |&(_, cost)| cost);
                    crate::resources::money(cents, currency)
                };
                let dates = |schedule: &jacaplan_core::Schedule| {
                    let row = &schedule.rows[index];
                    format!(
                        "{}–{}",
                        locale::get().short_date(row.start.date),
                        locale::get().short_date(row.finish.date)
                    )
                };
                changes.push(format!(
                    "#{task} {name} · {} → {} · {} → {}",
                    dates(before),
                    dates(&after),
                    cost(before),
                    cost(&after)
                ));
            }
            if let Some(conflicts) = after.resources.overallocations.get(&to) {
                let resource = &plan.resources.pool[&to].name;
                for conflict in conflicts
                    .iter()
                    .filter(|row| !row.tasks.is_disjoint(&ready))
                {
                    let date = |point: jacaplan_core::SchedulePoint| {
                        locale::get().date_time(point.datetime())
                    };
                    changes.push(format!(
                        "{resource} overallocated · {}–{} · tasks {}",
                        date(conflict.start),
                        date(conflict.finish),
                        conflict
                            .tasks
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
            }
            Some(command)
        };
        Ok(Preview {
            revision: session.revision(),
            changes,
            skipped,
            command,
        })
    }
}

fn resource_picker(
    ui: &mut Ui,
    id: &'static str,
    selection: &mut Option<ResourceId>,
    other: Option<ResourceId>,
    plan: &Plan,
) {
    let label = selection
        .and_then(|item| plan.resources.pool.get(&item))
        .map_or("Choose a resource", |resource| &resource.name);
    menu::combo(id)
        .selected_text(label)
        .searchable()
        .show_ui(ui, |ui| {
            use crate::table::resource_picker::{Choice, search};
            let options = plan
                .resources
                .pool
                .values()
                .filter(|r| r.kind == ResourceKind::Work && !r.budget && Some(r.id) != other)
                .map(|r| Choice::resource(r, r.id))
                .collect();
            if let Some(id) = search(ui, options) {
                *selection = Some(id);
            }
        });
}

impl App {
    pub(super) fn show_resource_replacement(&mut self, ctx: &Context) {
        let Some(mut draft) = self.resource_replacement.take() else {
            return;
        };
        let response = Modal::new(Id::new("replace-team-resource")).show(ctx, |ui| {
            ui.heading("Replace resource on selected tasks");
            ui.label(format!("{} selected tasks", draft.selected.len()));
            let before = (draft.from, draft.to);
            ui.horizontal(|ui| {
                ui.label("Replace");
                resource_picker(
                    ui,
                    "replace-source",
                    &mut draft.from,
                    draft.to,
                    self.session.plan(),
                );
                ui.label("With");
                resource_picker(
                    ui,
                    "replace-destination",
                    &mut draft.to,
                    draft.from,
                    self.session.plan(),
                );
            });
            if before != (draft.from, draft.to) {
                draft.preview = None;
                draft.error = None;
            }
            if let Some(preview) = &draft.preview {
                ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    for change in &preview.changes {
                        ui.label(change);
                    }
                    if !preview.skipped.is_empty() {
                        ui.strong("Tasks that will stay as assigned");
                    }
                    for skipped in &preview.skipped {
                        ui.label(skipped);
                    }
                });
            }
            if let Some(error) = &draft.error {
                ui.label(error);
            }
            ui.horizontal(|ui| {
                let preview = ui
                    .add_enabled(
                        draft.from.is_some() && draft.to.is_some(),
                        eframe::egui::Button::new("Preview replacement"),
                    )
                    .clicked();
                let apply = ui
                    .add_enabled(
                        draft
                            .preview
                            .as_ref()
                            .is_some_and(|preview| preview.command.is_some()),
                        eframe::egui::Button::new("Replace remaining work"),
                    )
                    .clicked();
                (preview, apply, ui.button("Cancel").clicked())
            })
            .inner
        });
        let (preview, apply, cancel) = response.inner;
        if cancel || response.should_close() {
            return;
        }
        if preview && let (Some(from), Some(to)) = (draft.from, draft.to) {
            match draft.preview(&self.session, from, to) {
                Ok(review) => {
                    draft.preview = Some(review);
                    draft.error = None;
                }
                Err(error) => draft.error = Some(error),
            }
        }
        if apply && let Some(preview) = draft.preview.take() {
            if preview.revision != self.session.revision() {
                draft.error = Some("The project changed. Preview the replacement again.".into());
            } else if let Some(command) = preview.command
                && self.command(command)
            {
                return;
            }
        }
        self.resource_replacement = Some(draft);
    }
}
