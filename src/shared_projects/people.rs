use eframe::egui::{self, Context, Ui};
use jacaplan_core::server_api::{
    FindProjectPerson, PersonLookup, ProjectAccess, ProjectPerson, ProjectSummary, ServerRole,
    SetProjectAccess,
};
use reqwest::Method;

use super::{Event, SharedProjects};

#[derive(Default)]
pub(super) struct People {
    pub(super) members: Option<Vec<ProjectPerson>>,
    pub(super) selection: Option<Selection>,
    sign_in: String,
}

pub(super) struct Selection {
    person: ProjectPerson,
    access: ProjectAccess,
    removing: bool,
}

impl SharedProjects {
    pub(super) fn load_people(&mut self, ctx: &Context) {
        let (Some(server), Some(project)) = (self.server.clone(), &self.access_project) else {
            return;
        };
        let path = format!("/projects/{}/access", project.id);
        self.run(ctx, move || {
            server.get(&path).map(Event::People).map_err(|error| {
                if error == crate::server_client::METHOD_UNAVAILABLE {
                    "Update the project server to manage access by work account.".into()
                } else {
                    error
                }
            })
        });
    }

    pub(super) fn show_people(&mut self, ui: &mut Ui, project: &ProjectSummary) {
        if ui.available_width() >= 660.0 {
            ui.columns(2, |columns| {
                self.people_list(&mut columns[0]);
                if self.people.members.is_some() {
                    self.person_editor(&mut columns[1], project);
                }
            });
        } else {
            self.people_list(ui);
            if self.people.members.is_some() {
                ui.separator();
                self.person_editor(ui, project);
            }
        }
    }

    fn people_list(&mut self, ui: &mut Ui) {
        ui.heading("People with access");
        let Some(members) = &self.people.members else {
            return;
        };
        egui::ScrollArea::vertical()
            .id_salt("people-with-access")
            .max_height(230.0)
            .show(ui, |ui| {
                for person in members {
                    let is_self = self
                        .account
                        .as_ref()
                        .is_some_and(|account| account.id == person.account.id);
                    let name = person_label(person, is_self);
                    let selected =
                        self.people.selection.as_ref().is_some_and(|selection| {
                            selection.person.account.id == person.account.id
                        });
                    ui.push_id(&person.account.id, |ui| {
                        if person.owner
                            || person.account.role == ServerRole::Admin
                            || !can_identify(person, is_self)
                        {
                            ui.label(name);
                        } else if ui.selectable_label(selected, name).clicked() {
                            self.people.selection = Some(Selection::new(person.clone()));
                            self.people.sign_in.clear();
                            self.status.clear();
                        }
                    });
                }
            });
    }

    fn person_editor(&mut self, ui: &mut Ui, project: &ProjectSummary) {
        ui.heading("Find a person");
        let label = ui.label("work sign-in");
        let input = ui
            .add(egui::TextEdit::singleline(&mut self.people.sign_in).hint_text("name@example.com"))
            .labelled_by(label.id);
        if input.changed() {
            self.people.selection = None;
            self.status.clear();
        }
        let sign_in = self.people.sign_in.trim();
        let search = ui
            .add_enabled(!sign_in.is_empty(), egui::Button::new("Find person"))
            .clicked();
        let enter = !sign_in.is_empty()
            && input.lost_focus()
            && ui.input(|input| input.key_pressed(egui::Key::Enter));
        if (search || enter)
            && let Some(server) = self.server.clone()
        {
            let path = format!("/projects/{}/access/lookup", project.id);
            let request = FindProjectPerson {
                sign_in: sign_in.to_owned(),
            };
            self.people.selection = None;
            self.status.clear();
            self.run(ui.ctx(), move || {
                server
                    .send(Method::POST, &path, &request)
                    .map(Event::PersonFound)
            });
        }
        if let Some(selection) = &mut self.people.selection
            && let Some(request) = selection.permissions(ui)
            && let Some(server) = self.server.clone()
        {
            let path = format!("/projects/{}/access", project.id);
            self.status.clear();
            self.run(ui.ctx(), move || {
                server
                    .send_empty(Method::PUT, &path, &request)
                    .map(|()| Event::Granted)
            });
        }
    }

    pub(super) fn person_found(&mut self, result: PersonLookup) {
        self.status = match result {
            PersonLookup::Found(person) if person.owner => "This person owns the project.".into(),
            PersonLookup::Found(person) if person.account.role == ServerRole::Admin => {
                "This person has full project access as a server admin.".into()
            }
            PersonLookup::Found(person) => {
                self.people.selection = Some(Selection::new(person));
                "work account found.".into()
            }
            PersonLookup::NoMatch => "No matching account. Ask this person to sign in to this project server, then try again.".into(),
            PersonLookup::Ambiguous => "More than one account matches. Ask the person to sign in again with their current work sign-in.".into(),
        };
    }
}

impl Selection {
    fn new(person: ProjectPerson) -> Self {
        Self {
            access: person.access.unwrap_or_default(),
            person,
            removing: false,
        }
    }

    fn permissions(&mut self, ui: &mut Ui) -> Option<SetProjectAccess> {
        ui.separator();
        ui.heading(person_label(&self.person, false));
        let mut areas = [
            ("Tasks", &mut self.access.tasks),
            ("Resources", &mut self.access.resources),
            ("Timelines", &mut self.access.timelines),
            ("Settings", &mut self.access.settings),
            ("Reports", &mut self.access.reports),
            ("Linked projects", &mut self.access.links),
        ];
        let columns = [("Project area", 117.0), ("Read", 140.0), ("Edit", 140.0)];
        let paste = crate::table::show(
            ui,
            "shared-access-matrix",
            &columns,
            &[0, 1, 2, 3, 4, 5],
            |&index| index,
            f32::INFINITY,
            |row, &index| {
                let (name, area) = &mut areas[index];
                row.text(*name);
                row.control(if area.read { "TRUE" } else { "FALSE" }, |ui, _| {
                    let response = ui.checkbox(&mut area.read, format!("Read {name}"));
                    if response.changed() && !area.read {
                        area.edit = false;
                    }
                    response
                });
                row.control(if area.edit { "TRUE" } else { "FALSE" }, |ui, _| {
                    let response = ui.checkbox(&mut area.edit, format!("Edit {name}"));
                    if response.changed() && area.edit {
                        area.read = true;
                    }
                    response
                });
            },
        );
        crate::table::apply_paste(
            ui,
            ("shared-access-matrix", &self.person.account.id),
            paste,
            |paste| {
                let mut proposed = areas.each_ref().map(|(_, access)| **access);
                for (position @ (row, column), text) in paste.cells() {
                    let area = proposed.get_mut(row).ok_or_else(|| {
                        crate::table_keys::location(
                            position,
                            "The paste exceeds the permissions table.",
                        )
                    })?;
                    let value = || {
                        crate::table_keys::paste_bool(text)
                            .map_err(|error| crate::table_keys::location(position, error))
                    };
                    match column {
                        0 if text.is_empty() || text == areas[row].0 => {}
                        1 => {
                            area.read = value()?;
                            if !area.read {
                                area.edit = false;
                            }
                        }
                        2 => {
                            area.edit = value()?;
                            if area.edit {
                                area.read = true;
                            }
                        }
                        _ => {
                            return Err(crate::table_keys::location(
                                position,
                                "This cell is read-only.",
                            ));
                        }
                    }
                }
                for ((_, area), value) in areas.into_iter().zip(proposed) {
                    *area = value;
                }
                Ok(())
            },
        );
        ui.checkbox(&mut self.access.manage_access, "Manage access");
        let existing = self.person.access;
        let action = if existing.is_some() {
            "Save permissions"
        } else {
            "Grant access"
        };
        ui.horizontal_wrapped(|ui| {
            let save = !self.removing
                && ui
                    .add_enabled(
                        self.access != existing.unwrap_or_default(),
                        egui::Button::new(action),
                    )
                    .clicked();
            if self.removing {
                if ui.button("Cancel removal").clicked() {
                    self.removing = false;
                } else if ui.button("Confirm removal").clicked() {
                    return Some(SetProjectAccess {
                        account: self.person.account.id.clone(),
                        access: None,
                    });
                }
            } else if existing.is_some() && ui.button("Remove access…").clicked() {
                self.removing = true;
            }
            save.then(|| SetProjectAccess {
                account: self.person.account.id.clone(),
                access: Some(self.access),
            })
        })
        .inner
    }
}

fn can_identify(person: &ProjectPerson, is_self: bool) -> bool {
    let profile = &person.account.profile;
    is_self || profile.name.is_some() || profile.sign_in.is_some()
}

fn person_label(person: &ProjectPerson, is_self: bool) -> String {
    let profile = &person.account.profile;
    let mut label = match (&profile.name, &profile.sign_in) {
        (Some(name), Some(sign_in)) if name != sign_in => format!("{name} · {sign_in}"),
        (Some(name), _) => name.clone(),
        (_, Some(sign_in)) => sign_in.clone(),
        _ if is_self => "You".into(),
        _ => "Profile unavailable until this person signs in".into(),
    };
    if is_self && label != "You" {
        label.push_str(" · You");
    }
    if person.owner {
        label.push_str(" · Owner");
    }
    if person.account.role == ServerRole::Admin {
        label.push_str(" · Server admin");
    }
    label
}
