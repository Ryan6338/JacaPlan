use chrono::Local;
use eframe::egui::{self, Context, Ui};
use jacaplan_core::{
    MAX_UNITS, Resource, ResourceId, ResourceKind,
    server_api::{ServerRole, ServerUser, TeamCapacity, TeamResource},
};
use reqwest::Method;

use super::{Event, SharedProjects};
use crate::{
    locale, menu,
    planning::{CalendarDraft, CapacityDraft},
    resource_cells::decimal_text,
    resources::decimal,
    server_client::TEAM_RESOURCE_CONFLICT,
    theme::Palette,
};

const POOL_PATH: &str = "/team-pool";

#[derive(Default)]
pub(super) struct TeamPool {
    pub(super) confirm_close: bool,
    pub(super) close_after_save: bool,
    resources: Vec<TeamResource>,
    capacity: Vec<TeamCapacity>,
    members: Option<Vec<ServerUser>>,
    draft: Option<ResourceDraft>,
    show_capacity: bool,
}

impl TeamPool {
    pub(super) fn receive_resources(&mut self, resources: Vec<TeamResource>) {
        self.resources = resources;
    }

    pub(super) fn receive_capacity(&mut self, capacity: Vec<TeamCapacity>) {
        self.capacity = capacity;
    }

    pub(super) fn receive_members(&mut self, members: Vec<ServerUser>) {
        self.members = Some(members);
    }

    pub(super) fn receive_resource(&mut self, resource: TeamResource) {
        self.resources
            .retain(|entry| entry.resource.id != resource.resource.id);
        self.resources.push(resource);
        self.resources
            .sort_by_cached_key(|entry| entry.resource.name.to_lowercase());
        self.draft = None;
    }
}

impl SharedProjects {
    pub(super) fn request_window_close(&mut self) {
        if self.page == super::Page::TeamPool
            && self
                .team_pool
                .draft
                .as_ref()
                .is_some_and(ResourceDraft::dirty)
        {
            self.team_pool.confirm_close = true;
        } else {
            self.close();
        }
    }

    pub(super) fn confirm_resource_close(&mut self, ui: &mut Ui) {
        let Some(draft) = self.team_pool.draft.as_ref() else {
            self.team_pool.confirm_close = false;
            self.close();
            return;
        };
        if self.result.is_some() {
            ui.spinner();
            ui.label("Waiting for the project server…");
            return;
        }
        let current = !self.team_pool.resources.iter().any(|entry| {
            entry.resource.id == draft.entry.resource.id && entry.revision != draft.entry.revision
        });
        let can_save = current
            && self.server.is_some()
            && self
                .account
                .as_ref()
                .is_some_and(|account| account.role == ServerRole::Admin)
            && !draft.entry.resource.name.trim().is_empty();
        ui.label("Save this team resource to the shared pool before closing?");
        match menu::save_changes(ui, "Save", can_save) {
            menu::SaveChoice::Pending => return,
            menu::SaveChoice::KeepEditing => {}
            menu::SaveChoice::Discard => {
                self.team_pool.draft = None;
                self.close();
            }
            menu::SaveChoice::Save => match draft.value() {
                Ok(resource) => {
                    self.team_pool.close_after_save = true;
                    self.save_team_resource(ui.ctx(), resource);
                }
                Err(error) => self.status = error,
            },
        }
        self.team_pool.confirm_close = false;
    }

    pub(super) fn load_team_pool(&mut self, ctx: &Context) {
        self.team_pool.show_capacity = false;
        self.status.clear();
        if let Some(server) = self.server.clone() {
            self.run(ctx, move || server.get(POOL_PATH).map(Event::TeamResources));
        }
    }

    fn load_team_capacity(&mut self, ctx: &Context) {
        self.team_pool.show_capacity = true;
        self.team_pool.capacity.clear();
        self.status.clear();
        if let Some(server) = self.server.clone() {
            self.run(ctx, move || {
                server.get("/team-pool/capacity").map(Event::TeamCapacity)
            });
        }
    }

    pub(super) fn show_team_pool(&mut self, ui: &mut Ui) {
        ui.heading("Team pool");
        let can_manage = self
            .account
            .as_ref()
            .is_some_and(|account| account.role == ServerRole::Admin);
        let showing_capacity = self.team_pool.show_capacity;
        let mut capacity = showing_capacity;
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut capacity, false, "Resources");
            ui.selectable_value(&mut capacity, true, "Capacity");
            if ui.button("Refresh").clicked() || capacity != showing_capacity {
                if capacity {
                    self.load_team_capacity(ui.ctx());
                } else {
                    self.load_team_pool(ui.ctx());
                }
            }
        });
        ui.separator();
        if capacity {
            show_capacity(ui, &self.team_pool.capacity);
            return;
        }

        if can_manage && ui.button("Add team resource").clicked() {
            self.edit_team_resource(ui.ctx(), ResourceDraft::new_resource());
        }
        let mut selected = None;
        for entry in &self.team_pool.resources {
            ui.push_id(entry.resource.id.0, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(&entry.resource.name);
                    if !entry.resource.group.is_empty() {
                        ui.label(&entry.resource.group);
                    }
                    ui.label(format!(
                        "{}% capacity",
                        decimal_text(u64::from(entry.resource.max_units), 2)
                    ));
                    if !entry.active {
                        ui.weak("Inactive");
                    }
                    if can_manage && ui.button("Edit").clicked() {
                        selected = Some(entry.clone());
                    }
                });
            });
        }
        if let Some(entry) = selected {
            self.edit_team_resource(ui.ctx(), ResourceDraft::from_resource(entry));
        }
        if self.team_pool.resources.is_empty() && self.result.is_none() {
            ui.label("There are no team resources yet.");
        }
        if self.result.is_some() {
            return;
        }
        let Some(draft) = self.team_pool.draft.as_mut().filter(|_| can_manage) else {
            return;
        };
        ui.separator();
        let members = self.team_pool.members.as_deref();
        let facilities = self
            .server
            .as_ref()
            .is_some_and(|server| server.config().facility_capacity);
        let newer = self.team_pool.resources.iter().find(|entry| {
            entry.resource.id == draft.entry.resource.id && entry.revision != draft.entry.revision
        });
        if let Some(newer) = newer {
            ui.colored_label(Palette::ui(ui).critical_text, TEAM_RESOURCE_CONFLICT);
            ui.collapsing("Current server settings", |ui| {
                let mut preview = ResourceDraft::from_resource(newer.clone());
                preview.focus_name = false;
                preview.fields(ui, members, false, facilities);
            });
            if ui
                .button("Discard draft and load current settings")
                .clicked()
            {
                *draft = ResourceDraft::from_resource(newer.clone());
                return;
            }
        }
        if let Some(action) = draft.show(ui, members, newer.is_none(), facilities) {
            match action {
                Edit::Cancel => self.team_pool.draft = None,
                Edit::Save => match draft.value() {
                    Ok(resource) => self.save_team_resource(ui.ctx(), resource),
                    Err(error) => self.status = error,
                },
            }
        }
    }

    fn edit_team_resource(&mut self, ctx: &Context, draft: ResourceDraft) {
        self.team_pool.draft = Some(draft);
        self.status.clear();
        if self.team_pool.members.is_none()
            && let Some(server) = self.server.clone()
        {
            self.run(ctx, move || server.get("/users").map(Event::TeamMembers));
        }
    }

    fn save_team_resource(&mut self, ctx: &Context, resource: TeamResource) {
        self.status.clear();
        if let Some(server) = self.server.clone() {
            self.run(ctx, move || {
                let id = resource.resource.id;
                let (method, path) = if id.0 == 0 {
                    (Method::POST, POOL_PATH.to_owned())
                } else {
                    (Method::PUT, format!("{POOL_PATH}/{id}"))
                };
                match server.send(method, &path, &resource) {
                    Ok(resource) => Ok(Event::TeamResourceSaved(resource)),
                    Err(error) if error == TEAM_RESOURCE_CONFLICT => {
                        server.get(POOL_PATH).map(Event::TeamResources)
                    }
                    Err(error) => Err(error),
                }
            });
        }
    }
}

struct ResourceDraft {
    original: TeamResource,
    entry: TeamResource,
    focus_name: bool,
    custom_calendar: bool,
    calendar: CalendarDraft,
    capacity: CapacityDraft,
    capabilities: String,
}

enum Edit {
    Cancel,
    Save,
}

impl ResourceDraft {
    fn new_resource() -> Self {
        Self::from_resource(TeamResource {
            resource: Resource::new(ResourceId(0), "", ResourceKind::Work),
            revision: 0,
            member: None,
            active: true,
            calendar: None,
        })
    }

    fn from_resource(entry: TeamResource) -> Self {
        Self {
            original: entry.clone(),
            focus_name: true,
            custom_calendar: entry.calendar.is_some(),
            calendar: entry
                .calendar
                .as_ref()
                .map_or_else(CalendarDraft::default, CalendarDraft::new),
            capacity: CapacityDraft::new(&entry.resource.planning.capacity),
            capabilities: entry
                .resource
                .planning
                .capabilities
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join(", "),
            entry,
        }
    }

    fn dirty(&self) -> bool {
        self.value().as_ref() != Ok(&self.original)
    }

    fn show(
        &mut self,
        ui: &mut Ui,
        members: Option<&[ServerUser]>,
        current: bool,
        facilities: bool,
    ) -> Option<Edit> {
        ui.heading(if self.entry.resource.id.0 == 0 {
            "New team resource"
        } else {
            "Edit team resource"
        });
        self.fields(ui, members, true, facilities);
        let mut action = None;
        ui.horizontal(|ui| {
            let can_save = current && !self.entry.resource.name.trim().is_empty();
            if ui
                .add_enabled(can_save, egui::Button::new("Save resource"))
                .clicked()
                || (can_save && menu::save_shortcut(ui))
            {
                action = Some(Edit::Save);
            }
            if ui.button("Cancel").clicked() {
                action = Some(Edit::Cancel);
            }
            menu::editor_status(
                ui,
                self.dirty(),
                if self.entry.resource.id.0 == 0 {
                    "New resource"
                } else {
                    "Saved to shared pool"
                },
            );
        });
        action
    }

    fn fields(
        &mut self,
        ui: &mut Ui,
        members: Option<&[ServerUser]>,
        editable: bool,
        facilities: bool,
    ) {
        let resource = &mut self.entry.resource;
        ui.add_enabled_ui(editable, |ui| {
            ui.horizontal(|ui| {
                let label = ui.label("Resource name");
                let name = ui
                    .text_edit_singleline(&mut resource.name)
                    .labelled_by(label.id);
                if std::mem::take(&mut self.focus_name) {
                    name.request_focus();
                }
            });
            super::labeled_input(ui, "Group", &mut resource.group);
            if facilities {
                crate::facility_dialog::profile_fields(
                    ui,
                    &mut resource.planning.capacity_class,
                    &mut self.capabilities,
                );
            }
            ui.horizontal_wrapped(|ui| {
                let label = ui.label("Maximum capacity");
                let mut units = u64::from(resource.max_units);
                decimal(ui, &mut units, 100, 2, 0, u64::from(MAX_UNITS), "%").labelled_by(label.id);
                resource.max_units = units as u32;
            });
            if resource.planning.capacity_class == jacaplan_core::facilities::CapacityClass::Person
            {
                member_picker(ui, &mut self.entry.member, members);
            }
            ui.checkbox(&mut self.entry.active, "Available for new assignments");
        });
        egui::CollapsingHeader::new("Calendar and availability").show(ui, |ui| {
            ui.add_enabled_ui(editable, |ui| {
                ui.checkbox(&mut self.custom_calendar, "Use a team calendar");
                if self.custom_calendar {
                    self.calendar.show(ui);
                }
                self.capacity
                    .show(ui, Local::now().date_naive(), resource.max_units);
            });
        });
    }

    fn value(&self) -> Result<TeamResource, String> {
        let mut entry = self.entry.clone();
        entry.resource.name = entry.resource.name.trim().to_owned();
        entry.resource.group = entry.resource.group.trim().to_owned();
        entry.calendar = self
            .custom_calendar
            .then(|| self.calendar.value())
            .transpose()?;
        entry.resource.planning.capacity = self.capacity.value()?;
        entry.resource.planning.capabilities =
            crate::facility_dialog::capability_tags(&self.capabilities);
        if entry.resource.planning.capacity_class
            != jacaplan_core::facilities::CapacityClass::Person
        {
            entry.member = None;
        }
        Ok(entry)
    }
}

fn member_picker(ui: &mut Ui, member: &mut Option<i64>, people: Option<&[ServerUser]>) {
    ui.horizontal_wrapped(|ui| {
        let label = ui.label("Team member");
        let Some(people) = people else {
            ui.weak("Member list unavailable");
            return;
        };
        let current = people.iter().find(|user| Some(user.id) == *member);
        let selection = current.map_or_else(
            || {
                if member.is_some() {
                    "Linked member unavailable"
                } else {
                    "No sign-in account"
                }
            },
            member_name,
        );
        menu::combo("team-resource-member")
            .selected_text(selection)
            .show_ui(ui, |ui| {
                ui.selectable_value(member, None, "No sign-in account");
                for person in people.iter().filter(|person| !person.pending) {
                    let text = match (&person.name, &person.email) {
                        (Some(name), Some(email)) if name != email => format!("{name} · {email}"),
                        _ => member_name(person).to_owned(),
                    };
                    ui.selectable_value(member, Some(person.id), text);
                }
            })
            .response
            .labelled_by(label.id);
    });
}

fn member_name(user: &ServerUser) -> &str {
    user.name
        .as_deref()
        .or(user.email.as_deref())
        .unwrap_or("Team member")
}

fn show_capacity(ui: &mut Ui, rows: &[TeamCapacity]) {
    if rows.is_empty() {
        ui.label("No team resources to show.");
        return;
    }
    let locale = locale::get();
    for row in rows {
        ui.push_id(row.resource.resource.id.0, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong(&row.resource.resource.name);
                let count = row.overallocations.len();
                if count > 0 {
                    let label = if count == 1 {
                        "overallocation"
                    } else {
                        "overallocations"
                    };
                    ui.colored_label(Palette::ui(ui).critical_text, format!("{count} {label}"));
                }
                if row.unresolved_reservations > 0 {
                    ui.label(format!(
                        "{} unresolved facility reservations",
                        row.unresolved_reservations
                    ));
                }
            });
            for conflict in &row.overallocations {
                ui.label(format!(
                    "{} to {} · {}% assigned / {}% available",
                    locale.date_time(conflict.start),
                    locale.date_time(conflict.finish),
                    decimal_text(conflict.units, 2),
                    decimal_text(u64::from(conflict.capacity), 2),
                ));
                if row.resource.resource.planning.capacity_class.reservable() {
                    let known: std::collections::BTreeSet<_> = row
                        .bookings
                        .iter()
                        .filter(|booking| {
                            booking.start < conflict.finish && conflict.start < booking.finish
                        })
                        .filter_map(|booking| {
                            Some(format!(
                                "{} · {}",
                                booking.project_name.as_ref()?,
                                booking.task_name.as_ref()?
                            ))
                        })
                        .collect();
                    if !known.is_empty() {
                        ui.label(known.into_iter().collect::<Vec<_>>().join(", "));
                    }
                }
            }
            if !row.load.is_empty() {
                ui.collapsing("Load", |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("team-load")
                        .max_height(240.0)
                        .show(ui, |ui| {
                            for period in &row.load {
                                ui.label(format!(
                                    "{} to {} · {}% assigned / {}% available",
                                    locale.date_time(period.start),
                                    locale.date_time(period.finish),
                                    decimal_text(period.units, 2),
                                    decimal_text(u64::from(period.capacity), 2),
                                ));
                            }
                        });
                });
            }
            if !row.bookings.is_empty() {
                ui.collapsing("Bookings", |ui| {
                    for booking in &row.bookings {
                        let period = format!(
                            "{} to {} · {}",
                            locale.date_time(booking.start),
                            locale.date_time(booking.finish),
                            booking.occupied.map_or_else(
                                || booking.work.to_string(),
                                |occupied| format!("{occupied} occupied")
                            ),
                        );
                        if let Some((project, task)) = booking
                            .project_name
                            .as_ref()
                            .zip(booking.task_name.as_ref())
                        {
                            ui.label(format!("{project} · {task} · {period}"));
                        } else {
                            ui.label(period);
                        }
                    }
                });
            }
            ui.separator();
        });
    }
}
