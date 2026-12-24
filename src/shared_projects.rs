use std::sync::{Arc, mpsc};

use chrono::Local;
use eframe::egui::{self, Context, Ui, ViewportId, mutex::Mutex};
use jacaplan_core::server_api::{
    Account, CreateProject, EditorSnapshot, PersonLookup, ProjectPerson, ProjectSummary,
};
use reqwest::Method;

use crate::{
    popup::SHARED_PROJECTS,
    server_client::Server,
    server_login::{self, ServerLogin},
    workspace::EditorConnection,
};

mod people;
use people::People;
mod delete_project;
use delete_project::DeleteConfirmation;
mod server_users;
use server_users::ServerUsers;
mod team_pool;
use team_pool::TeamPool;

#[cfg(test)]
mod tests;

pub(super) const ENABLED: bool = cfg!(feature = "shared-projects");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum Page {
    #[default]
    Projects,
    TeamPool,
}

#[derive(Default)]
pub(super) struct Window {
    state: Arc<Mutex<SharedProjects>>,
}

#[derive(Default)]
pub(super) struct EditorUpdates {
    pub(super) editor: Option<(EditorConnection, EditorSnapshot)>,
    pub(super) signed_out: bool,
    pub(super) deleted_project: Option<EditorConnection>,
}

#[derive(Default)]
struct SharedProjects {
    open: bool,
    updates: EditorUpdates,
    login: ServerLogin<(Account, Vec<ProjectSummary>)>,
    server: Option<Server>,
    account: Option<Account>,
    projects: Vec<ProjectSummary>,
    selected_project: Option<String>,
    project_search: String,
    access_project: Option<ProjectSummary>,
    delete_confirmation: Option<DeleteConfirmation>,
    project_name: String,
    creating: bool,
    page: Page,
    team_pool: TeamPool,
    people: People,
    server_users: ServerUsers,
    result: Option<mpsc::Receiver<Result<Event, String>>>,
    cancel_on_close: bool,
    status: String,
    advertised_status: String,
}

enum Event {
    Projects(Account, Vec<ProjectSummary>),
    Created(ProjectSummary),
    DeletedProject(EditorConnection, String),
    People(Vec<ProjectPerson>),
    PersonFound(PersonLookup),
    Granted,
    ServerUsers(Account, Vec<jacaplan_core::server_api::ServerUser>),
    ServerUsersChanged(&'static str),
    TeamResources(Vec<jacaplan_core::server_api::TeamResource>),
    TeamCapacity(Vec<jacaplan_core::server_api::TeamCapacity>),
    TeamMembers(Vec<jacaplan_core::server_api::ServerUser>),
    TeamResourceSaved(jacaplan_core::server_api::TeamResource),
    Editor(EditorConnection, Box<EditorSnapshot>),
}

impl Window {
    pub(super) fn enable_server_history(&self) {
        self.state.lock().login.enable_history();
    }

    pub(super) fn is_open(&self) -> bool {
        self.state.lock().open
    }

    pub(super) fn open(&self) {
        let mut state = self.state.lock();
        state.open = true;
        if state.server.is_none() {
            state.login.open();
        }
    }

    pub(super) fn editor_error(&self, error: String) {
        self.open();
        self.state.lock().status = error;
    }

    /// A comparison can reveal removed records, even when the current
    /// snapshot no longer contains them. Never reuse another account's
    /// history or a snapshot from a different set of permissions.
    pub(super) fn visit_key(
        &self,
        connection: &EditorConnection,
        access: jacaplan_core::server_api::ProjectAccess,
    ) -> Option<Vec<u8>> {
        let state = self.state.lock();
        let account = &state.account.as_ref()?.id;
        if account.is_empty() || !state.server.as_ref()?.same_session(&connection.server) {
            return None;
        }
        serde_json::to_vec(&(
            connection.server.address(),
            account,
            &connection.project,
            access,
        ))
        .ok()
    }

    pub(super) fn show(&self, ctx: &Context) -> EditorUpdates {
        if self.is_open() {
            // Immediate viewports dispatch input through an editor redraw.
            // Wayland can withhold those redraws while the editor is covered.
            let projects = Arc::clone(&self.state);
            ctx.show_viewport_deferred(
                SHARED_PROJECTS.id(),
                SHARED_PROJECTS.builder("Shared projects — JacaPlan"),
                move |ctx, class| {
                    let mut state = projects.lock();
                    if !state.open {
                        return;
                    }
                    state.show_window(ctx, class);
                    if !state.open
                        || state.updates.signed_out
                        || state.updates.deleted_project.is_some()
                    {
                        ctx.request_repaint_of(ViewportId::ROOT);
                    }
                },
            );
        } else {
            // A server-side change can finish after the window was dismissed.
            self.state.lock().poll(ctx);
        }
        std::mem::take(&mut self.state.lock().updates)
    }
}

impl SharedProjects {
    fn show_window(&mut self, ctx: &Context, class: egui::ViewportClass) {
        let native = class != egui::ViewportClass::Embedded;
        if native && ctx.input(|input| input.viewport().close_requested()) {
            self.request_window_close();
            if !self.open {
                return;
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        }
        let escape =
            ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        let cancel_confirmation =
            escape && self.delete_confirmation.is_some() && self.result.is_none();
        if escape && !cancel_confirmation {
            if self.team_pool.confirm_close {
                self.team_pool.confirm_close = false;
            } else {
                self.request_window_close();
                if !self.open {
                    return;
                }
            }
        }
        if cancel_confirmation {
            self.cancel_delete(ctx);
        }
        self.poll(ctx);
        if !self.open {
            return;
        }
        if native {
            egui::CentralPanel::default().show(ctx, |ui| self.content(ui));
            return;
        }
        let mut open = true;
        egui::Window::new("Shared projects")
            .id(egui::Id::new("shared-projects"))
            .open(&mut open)
            .collapsible(false)
            .default_size([745.0, 535.0])
            .show(ctx, |ui| self.content(ui));
        if !open {
            self.request_window_close();
        }
    }

    fn close(&mut self) {
        self.open = false;
        self.delete_confirmation = None;
        self.login.cancel();
        if std::mem::take(&mut self.cancel_on_close) {
            self.result = None;
        }
    }

    fn content(&mut self, ui: &mut Ui) {
        if self.team_pool.confirm_close {
            self.confirm_resource_close(ui);
            return;
        }
        if !self.status.is_empty() {
            let label = ui.label(&self.status);
            if self.advertised_status != self.status {
                label.output_event(egui::output::OutputEvent::ValueChanged(
                    egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &self.status),
                ));
                self.advertised_status.clone_from(&self.status);
            }
        } else {
            self.advertised_status.clear();
        }
        if self.result.is_some() {
            ui.horizontal_wrapped(|ui| {
                ui.spinner();
                ui.label("Waiting for the project server…");
            });
        }
        if self.server.is_some()
            && self.access_project.is_none()
            && self.delete_confirmation.is_none()
            && !self.server_users.open
        {
            self.navigation(ui);
        }
        egui::ScrollArea::vertical()
            .id_salt((
                self.server.is_some(),
                self.page,
                self.access_project.as_ref().map(|project| &project.id),
                self.server_users.open,
                self.delete_confirmation.is_some(),
            ))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_enabled_ui(self.result.is_none(), |ui| {
                    if self.server.is_none() {
                        self.login.show(ui);
                    } else if self.server_users.open {
                        self.show_server_users(ui);
                    } else if self.delete_confirmation.is_some() {
                        self.confirm_delete(ui);
                    } else if self.access_project.is_some() {
                        self.manage_access(ui);
                    } else {
                        match self.page {
                            Page::Projects => self.project_picker(ui),
                            Page::TeamPool => self.show_team_pool(ui),
                        }
                    }
                });
            });
    }

    fn navigation(&mut self, ui: &mut Ui) {
        let mut page = self.page;
        ui.add_enabled_ui(self.result.is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut page, Page::Projects, "Projects");
                ui.selectable_value(&mut page, Page::TeamPool, "Team pool");
            });
        });
        if self.page != page {
            self.page = page;
            self.status.clear();
            if page == Page::TeamPool {
                self.load_team_pool(ui.ctx());
            }
        }
        ui.separator();
    }

    fn project_picker(&mut self, ui: &mut Ui) {
        ui.heading("Shared projects");
        ui.horizontal_wrapped(|ui| {
            if let Some(account) = &self.account {
                let identity = account
                    .profile
                    .name
                    .as_deref()
                    .or(account.profile.sign_in.as_deref())
                    .unwrap_or("work account");
                ui.label(format!("Signed in as {identity}"));
                if let Some(sign_in) = &account.profile.sign_in
                    && sign_in != identity
                {
                    ui.label(sign_in);
                }
            }
            if let Some(server) = &self.server {
                ui.label(server.address());
            }
            if ui.button("Sign out").clicked() {
                self.updates.signed_out = true;
                self.server = None;
                self.account = None;
                self.projects.clear();
                self.selected_project = None;
                self.project_search.clear();
                self.creating = false;
                self.page = Page::Projects;
                self.team_pool = TeamPool::default();
                self.server_users = ServerUsers::default();
                self.status = String::from("Signed out.");
            }
        });
        if self.server.is_none() {
            return;
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if ui.button("New shared project").clicked() {
                self.creating = true;
                self.project_name.clear();
            }
            if self
                .account
                .as_ref()
                .is_some_and(|account| account.role == jacaplan_core::server_api::ServerRole::Admin)
                && ui.button("Server users…").clicked()
            {
                self.server_users.open = true;
                self.status.clear();
                self.load_server_users(ui.ctx());
            }
            if ui.button("Refresh projects").clicked() {
                self.refresh_projects(ui.ctx());
            }
        });
        if self.creating {
            labeled_input(ui, "Project name", &mut self.project_name);
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        !self.project_name.trim().is_empty(),
                        egui::Button::new("Create project"),
                    )
                    .clicked()
                    && let Some(server) = self.server.clone()
                {
                    let request = CreateProject {
                        name: self.project_name.clone(),
                        start: Local::now().date_naive(),
                    };
                    self.run(ui.ctx(), move || {
                        server
                            .send(Method::POST, "/projects", &request)
                            .map(Event::Created)
                    });
                }
                if ui.button("Cancel").clicked() {
                    self.creating = false;
                }
            });
        }
        if self.projects.is_empty() {
            ui.label("No shared projects yet. Create one or ask a project manager to share one with you.");
            return;
        }
        labeled_input(ui, "Find a project", &mut self.project_search);
        let query = self.project_search.trim().to_lowercase();
        let mut open = None;
        let mut visible = self
            .projects
            .iter()
            .filter(|project| project.name.to_lowercase().contains(&query))
            .peekable();
        if visible.peek().is_none() {
            ui.label("No projects match your search.");
            return;
        }
        for project in visible {
            let selected = self.selected_project.as_ref() == Some(&project.id);
            ui.push_id(&project.id, |ui| {
                let row = ui.add(
                    egui::Button::selectable(selected, &project.name)
                        .min_size(egui::vec2(ui.available_width(), 30.0)),
                );
                if row.clicked() {
                    self.selected_project = Some(project.id.clone());
                }
                if row.double_clicked() {
                    open = Some(project.clone());
                }
                if self.selected_project.as_ref() == Some(&project.id) {
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Open project").clicked() {
                            open = Some(project.clone());
                        }
                        if project.access.manage_access && ui.button("Manage access").clicked() {
                            self.access_project = Some(project.clone());
                        }
                        if project.can_delete {
                            let button = ui.button("Delete project…");
                            if button.clicked() {
                                self.delete_confirmation =
                                    Some(DeleteConfirmation::new(project.clone(), button.id));
                                self.status.clear();
                            }
                        }
                    });
                }
            });
        }
        if let Some(project) = open {
            self.request_editor(project, ui.ctx());
        } else if self.access_project.is_some() {
            self.status.clear();
            self.people = People::default();
            self.load_people(ui.ctx());
        }
    }

    fn request_editor(&mut self, project: ProjectSummary, ctx: &Context) {
        if let Some(server) = self.server.clone() {
            let connection = EditorConnection {
                server,
                project: project.id,
            };
            self.run(ctx, move || {
                let snapshot = connection
                    .server
                    .get(&format!("/projects/{}/editor", connection.project))?;
                Ok(Event::Editor(connection, Box::new(snapshot)))
            });
            self.cancel_on_close = true;
        }
    }

    fn manage_access(&mut self, ui: &mut Ui) {
        let Some(project) = self.access_project.clone() else {
            return;
        };
        ui.horizontal_wrapped(|ui| {
            if ui.button("Back to projects").clicked() {
                self.access_project = None;
                self.people = People::default();
                self.refresh_projects(ui.ctx());
            } else if ui.button("Refresh people").clicked() {
                self.status.clear();
                self.people = People::default();
                self.load_people(ui.ctx());
            }
        });
        if self.access_project.is_some() {
            ui.heading(&project.name);
            self.show_people(ui, &project);
        }
    }

    fn refresh_projects(&mut self, ctx: &Context) {
        if let Some(server) = self.server.clone() {
            self.run(ctx, move || {
                Ok(Event::Projects(
                    server.get("/account")?,
                    server.get("/projects")?,
                ))
            });
        }
    }

    fn run(
        &mut self,
        ctx: &Context,
        task: impl FnOnce() -> Result<Event, String> + Send + 'static,
    ) {
        match server_login::request(ctx, task) {
            Ok(receiver) => self.result = Some(receiver),
            Err(error) => self.status = error,
        }
    }

    fn poll(&mut self, ctx: &Context) {
        if let Some((server, (account, projects), status)) = self.login.next(ctx, |server| {
            Ok((
                server_login::load_account(server)?,
                server.get("/projects")?,
            ))
        }) {
            self.status = status;
            self.server = Some(server);
            self.account = Some(account);
            self.replace_projects(projects);
        }
        let Some(result) = server_login::poll(&mut self.result) else {
            return;
        };
        self.cancel_on_close = false;
        let close_after_save = std::mem::take(&mut self.team_pool.close_after_save);
        match result {
            Err(message) => self.status = message,
            Ok(Event::Projects(account, projects)) => {
                self.account = Some(account);
                self.replace_projects(projects);
                self.status.clear();
            }
            Ok(Event::Created(project)) => {
                self.creating = false;
                self.selected_project = Some(project.id.clone());
                self.project_search.clear();
                self.projects.push(project.clone());
                self.projects
                    .sort_by_cached_key(|project| project.name.to_lowercase());
                if self.open {
                    self.request_editor(project, ctx);
                }
            }
            Ok(Event::DeletedProject(connection, name)) => {
                self.delete_confirmation = None;
                let mut projects = std::mem::take(&mut self.projects);
                projects.retain(|project| project.id != connection.project);
                self.replace_projects(projects);
                self.updates.deleted_project = Some(connection);
                self.status = format!("Deleted {name}.");
            }
            Ok(Event::Editor(connection, snapshot)) => {
                self.open = false;
                self.access_project = None;
                self.updates.editor = Some((connection, *snapshot));
            }
            Ok(Event::People(people)) => self.people.members = Some(people),
            Ok(Event::PersonFound(result)) => self.person_found(result),
            Ok(Event::Granted) => {
                self.people.selection = None;
                self.people.members = None;
                self.load_people(ctx);
                self.status = String::from("Project access updated.");
            }
            Ok(Event::ServerUsers(account, users)) => {
                self.receive_server_users(ctx, account, users)
            }
            Ok(Event::ServerUsersChanged(message)) => {
                self.server_users.reset_form();
                self.load_server_users(ctx);
                self.status = message.into();
            }
            Ok(Event::TeamResources(resources)) => self.team_pool.receive_resources(resources),
            Ok(Event::TeamCapacity(capacity)) => self.team_pool.receive_capacity(capacity),
            Ok(Event::TeamMembers(members)) => self.team_pool.receive_members(members),
            Ok(Event::TeamResourceSaved(resource)) => {
                self.team_pool.receive_resource(resource);
                self.status = String::from("Team resource saved.");
                if close_after_save {
                    self.close();
                }
            }
        }
    }

    fn replace_projects(&mut self, mut projects: Vec<ProjectSummary>) {
        projects.sort_by_cached_key(|project| project.name.to_lowercase());
        if !projects
            .iter()
            .any(|project| Some(&project.id) == self.selected_project.as_ref())
        {
            self.selected_project = None;
        }
        if projects.len() == 1 {
            self.selected_project = Some(projects[0].id.clone());
        }
        self.projects = projects;
    }
}

fn labeled_input(ui: &mut Ui, name: &str, value: &mut String) {
    ui.horizontal(|ui| {
        let label = ui.label(name);
        ui.text_edit_singleline(value).labelled_by(label.id);
    });
}
