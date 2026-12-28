use crate::{
    menu,
    menu::{optional_picker as picker, text_field as field},
    table::resource_picker,
    task_name,
};
use eframe::egui::{DragValue, Ui};
use jacaplan_core::{
    Command, Plan, ResourceId, ResourceKind, Session, TaskDuration, TaskId,
    facilities::{self, CapabilityCoverage, CapabilityDemand, CapacityClass, Reservation},
    scenarios::Comparison,
};

#[derive(Default)]
pub(super) struct Dialog {
    resource: Option<ResourceId>,
    task: Option<TaskId>,
    profile: Option<Profile>,
    task_fields: Option<TaskFields>,
    person: Option<ResourceId>,
    override_reason: String,
    preview: Option<Preview>,
    pub(super) error: Option<String>,
}

struct Profile {
    resource: ResourceId,
    class: CapacityClass,
    tags: String,
}
struct TaskFields {
    task: TaskId,
    facility: Option<ResourceId>,
    capability: String,
    units: u32,
    duration: String,
    contiguous: bool,
}
struct Preview {
    revision: u64,
    command: Command,
    comparison: Comparison,
    start: chrono::NaiveDateTime,
}

pub(super) enum Action {
    Stay,
    Close,
    Command(Box<Command>),
}

impl Dialog {
    pub(super) fn saved(&mut self, _: &Plan) {
        self.profile = None;
        self.task_fields = None;
        self.preview = None;
        self.error = None;
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        session: &Session,
        edit_resources: bool,
        edit_tasks: bool,
    ) -> Action {
        ui.heading("Facilities and capabilities");
        if ui.button("Close").clicked() {
            return Action::Close;
        }
        if let Some(error) = &self.error {
            let label = ui.colored_label(ui.visuals().error_fg_color, error);
            ui.ctx().accesskit_node_builder(label.id, |node| {
                node.set_live(eframe::egui::accesskit::Live::Polite)
            });
        }
        match self.draw(ui, session, edit_resources, edit_tasks) {
            Ok(Some(command)) => Action::Command(Box::new(command)),
            Ok(None) => Action::Stay,
            Err(error) => {
                self.error = Some(error);
                Action::Stay
            }
        }
    }

    fn draw(
        &mut self,
        ui: &mut Ui,
        session: &Session,
        edit_resources: bool,
        edit_tasks: bool,
    ) -> Result<Option<Command>, String> {
        let plan = session.plan();
        resource_picker::optional(
            ui,
            "Resource",
            &mut self.resource,
            plan.resources
                .pool
                .iter()
                .filter(|(_, resource)| resource.kind == ResourceKind::Work && !resource.budget)
                .map(|(&id, resource)| {
                    (
                        id,
                        format!(
                            "{} · {}",
                            resource.name,
                            resource.planning.capacity_class.label()
                        ),
                    )
                }),
        );
        if let Some(id) = self.resource
            && let Some(resource) = plan.resources.pool.get(&id)
        {
            if self
                .profile
                .as_ref()
                .is_none_or(|profile| profile.resource != id)
            {
                self.profile = Some(Profile {
                    resource: id,
                    class: resource.planning.capacity_class,
                    tags: resource
                        .planning
                        .capabilities
                        .iter()
                        .map(String::as_str)
                        .collect::<Vec<_>>()
                        .join(", "),
                });
                self.preview = None;
            }
            if let Some(profile) = &mut self.profile {
                ui.add_enabled_ui(edit_resources, |ui| {
                    profile_fields(ui, &mut profile.class, &mut profile.tags)
                });
                if menu::command(ui, "Save resource classification", edit_resources).clicked() {
                    let mut resource = resource.clone();
                    resource.planning.capacity_class = profile.class;
                    resource.planning.capabilities = capability_tags(&profile.tags);
                    return Ok(Some(Command::SaveResource(resource)));
                }
            }
            if let Some(occupancy) = facilities::occupancy(plan, session.schedule(), id) {
                ui.collapsing("Facility occupancy and conflicts", |ui| {
                    if occupancy.bookings.is_empty() {
                        ui.label("No planned occupancy.");
                    }
                    for booking in occupancy.bookings {
                        ui.label(format!(
                            "{} · {} units · {} → {}",
                            task_name(plan, booking.task),
                            booking.units,
                            booking.span.start,
                            booking.span.finish
                        ));
                    }
                    for conflict in occupancy.conflicts {
                        let tasks = conflict
                            .tasks
                            .iter()
                            .map(|&task| task_name(plan, task))
                            .collect::<Vec<_>>()
                            .join(", ");
                        ui.colored_label(
                            ui.visuals().warn_fg_color,
                            format!(
                                "{tasks} · {} → {} · {} requested / {} available",
                                conflict.span.start,
                                conflict.span.finish,
                                conflict.demanded,
                                conflict.available
                            ),
                        );
                    }
                    for task in occupancy.unresolved {
                        ui.label(format!(
                            "{} · Reservation unresolved",
                            task_name(plan, task)
                        ));
                    }
                });
            }
        }

        ui.separator();
        picker(
            ui,
            "Task",
            &mut self.task,
            plan.tasks
                .iter()
                .enumerate()
                .filter(|(index, task)| !plan.is_summary(*index) && !task.duration.is_zero())
                .map(|(_, task)| (task.id, task.name.clone())),
        );
        let Some(task) = self.task else {
            return Ok(None);
        };
        let settings = plan.resources.tasks.get(&task).cloned().unwrap_or_default();
        let selected_asset = self.resource.filter(|id| {
            plan.resources
                .pool
                .get(id)
                .is_some_and(|resource| resource.planning.capacity_class.reservable())
        });
        if self
            .task_fields
            .as_ref()
            .is_none_or(|fields| fields.task != task || fields.facility != selected_asset)
        {
            let reservation =
                selected_asset.and_then(|id| settings.planning.facility_reservations.get(&id));
            self.task_fields = Some(TaskFields {
                task,
                facility: selected_asset,
                capability: settings
                    .planning
                    .capability
                    .as_ref()
                    .map_or(String::new(), |demand| demand.capability.clone()),
                units: reservation.map_or(1, |request| request.units),
                contiguous: reservation.is_none_or(|request| request.contiguous),
                duration: reservation.map_or("48eh".into(), |request| {
                    TaskDuration {
                        estimated: None,
                        length: request.length,
                        basis: jacaplan_core::DurationBasis::Elapsed,
                    }
                    .to_string()
                }),
            });
            self.preview = None;
        }
        let Some(fields) = &mut self.task_fields else {
            return Ok(None);
        };
        if let Some(asset) = selected_asset {
            let save = ui
                .add_enabled_ui(edit_resources, |ui| {
                    let label = ui.label("Facility units reserved");
                    ui.add(DragValue::new(&mut fields.units).range(1..=u32::MAX))
                        .labelled_by(label.id);
                    field(ui, "Occupied duration", &mut fields.duration);
                    ui.checkbox(&mut fields.contiguous, "Keep the reservation uninterrupted");
                    menu::primary(ui, "Save facility reservation").clicked()
                })
                .inner;
            if save {
                let duration: TaskDuration = fields
                    .duration
                    .trim()
                    .parse()
                    .map_err(|_| "Enter an elapsed reservation such as 48eh or 2ed.")?;
                if duration.basis.is_working() {
                    return Err("Enter an elapsed reservation such as 48eh or 2ed.".into());
                }
                let mut settings = settings;
                settings.planning.facility_reservations.insert(
                    asset,
                    Reservation {
                        units: fields.units,
                        length: duration.length,
                        contiguous: fields.contiguous,
                    },
                );
                return Ok(Some(Command::SetTaskResources { id: task, settings }));
            }
            let reserved = settings.planning.facility_reservations.contains_key(&asset);
            if menu::command(
                ui,
                "Remove facility reservation",
                edit_resources && reserved,
            )
            .clicked()
            {
                let mut settings = settings;
                settings.planning.facility_reservations.remove(&asset);
                return Ok(Some(Command::SetTaskResources { id: task, settings }));
            }
            if self
                .preview
                .as_ref()
                .is_some_and(|preview| preview.revision != session.revision())
            {
                self.preview = None;
                return Err(
                    "The project changed. Review the facility slot again before applying it."
                        .into(),
                );
            }
            if menu::command(ui, "Preview next facility slot", reserved).clicked() {
                let command = facilities::move_to_facility_slot(session, asset, task)
                    .map_err(|error| error.to_string())?;
                let (draft, schedule) = session
                    .preview(command.clone())
                    .map_err(|error| error.to_string())?;
                let start = draft
                    .index(task)
                    .map(|index| schedule.rows[index].start.datetime())
                    .ok_or("The task is unavailable.")?;
                self.preview = Some(Preview {
                    revision: session.revision(),
                    command,
                    comparison: Comparison::between(plan, session.schedule(), &draft, &schedule),
                    start,
                });
            }
            if let Some(preview) = &self.preview {
                ui.label(format!(
                    "Feasible start on this facility calendar · {}",
                    preview.start
                ));
                for milestone in &preview.comparison.milestones {
                    ui.label(format!(
                        "{} · {} → {}",
                        milestone.name,
                        date(milestone.timing.before.finish),
                        date(milestone.timing.after.finish)
                    ));
                }
                if menu::command(ui, "Apply reviewed facility start", edit_tasks).clicked() {
                    return Ok(Some(preview.command.clone()));
                }
                if ui.button("Cancel facility preview").clicked() {
                    self.preview = None;
                }
            }
        }

        ui.separator();
        ui.heading("Specialist capability");
        let save = ui
            .add_enabled_ui(edit_resources, |ui| {
                field(ui, "Required capability", &mut fields.capability);
                menu::primary(ui, "Save capability demand").clicked()
            })
            .inner;
        if save {
            let mut settings = settings;
            let capability = fields.capability.trim();
            settings.planning.capability = if capability.is_empty() {
                None
            } else {
                let retained = settings
                    .planning
                    .capability
                    .filter(|previous| previous.capability == capability)
                    .and_then(|previous| previous.override_assignment);
                Some(CapabilityDemand {
                    capability: capability.into(),
                    override_assignment: retained,
                })
            };
            return Ok(Some(Command::SetTaskResources { id: task, settings }));
        }
        if let Some(coverage) = facilities::capability_coverage(plan, task) {
            match coverage {
                CapabilityCoverage::Unfilled => {
                    ui.label("Required capability unfilled");
                }
                CapabilityCoverage::Assigned { people } => {
                    for id in people {
                        ui.label(format!(
                            "Capable assignment · {}",
                            plan.resources
                                .pool
                                .get(&id)
                                .map_or("Unavailable", |person| &person.name)
                        ));
                    }
                }
                CapabilityCoverage::Override { person, reason } => {
                    ui.label(format!(
                        "Assignment override · {} · {reason}",
                        plan.resources
                            .pool
                            .get(&person)
                            .map_or("Unavailable", |person| &person.name)
                    ));
                }
            }
            if let Some(demand) = settings.planning.capability {
                resource_picker::optional(
                    ui,
                    "Named person",
                    &mut self.person,
                    plan.resources
                        .pool
                        .iter()
                        .filter(|(_, person)| {
                            person.kind == ResourceKind::Work
                                && person.planning.capacity_class == CapacityClass::Person
                                && !person.budget
                        })
                        .map(|(&id, person)| {
                            (
                                id,
                                format!(
                                    "{} · {}",
                                    person.name,
                                    if person
                                        .planning
                                        .capabilities
                                        .iter()
                                        .any(|capability| capability
                                            .eq_ignore_ascii_case(demand.capability.trim()))
                                    {
                                        "Matches capability"
                                    } else {
                                        "Override required"
                                    }
                                ),
                            )
                        }),
                );
                field(ui, "Override reason, if needed", &mut self.override_reason);
                if menu::command(
                    ui,
                    "Assign named person",
                    edit_resources && self.person.is_some(),
                )
                .clicked()
                    && let Some(person) = self.person
                {
                    return facilities::assign_capability(
                        plan,
                        task,
                        person,
                        Some(self.override_reason.clone()),
                    )
                    .map(Some)
                    .map_err(|error| error.to_string());
                }
            }
        }
        Ok(None)
    }
}

pub(super) fn profile_fields(ui: &mut Ui, class: &mut CapacityClass, tags: &mut String) {
    let mut selection = Some(*class);
    picker(
        ui,
        "Capacity class",
        &mut selection,
        [
            CapacityClass::Person,
            CapacityClass::Role,
            CapacityClass::Facility,
            CapacityClass::ExternalService,
        ]
        .into_iter()
        .map(|class| (class, class.label().into())),
    );
    *class = selection.unwrap_or_default();
    field(ui, "Capability tags separated by commas", tags);
}

pub(super) fn capability_tags(text: &str) -> std::collections::BTreeSet<String> {
    text.split(',')
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .map(|tag| tag.to_ascii_lowercase())
        .collect()
}

fn date(value: Option<chrono::NaiveDateTime>) -> String {
    value.map_or("Unscheduled".into(), |date| date.to_string())
}
