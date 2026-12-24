use eframe::egui::{self, Context, Ui};
use jacaplan_core::server_api::{
    Account, AddServerUser, ServerRole, ServerUser, SetServerUserRole,
};
use reqwest::Method;

use super::{Event, SharedProjects};
use crate::server_client::SAVE_CONFLICT;

#[derive(Default)]
pub(super) struct ServerUsers {
    pub(super) open: bool,
    users: Vec<ServerUser>,
    email: String,
    new_role: ServerRole,
    editing: Option<(i64, ServerRole)>,
}

impl ServerUsers {
    pub(super) fn reset_form(&mut self) {
        self.email.clear();
        self.new_role = ServerRole::User;
        self.editing = None;
    }
}

impl SharedProjects {
    pub(super) fn load_server_users(&mut self, ctx: &Context) {
        if let Some(server) = self.server.clone() {
            self.run(ctx, move || {
                let account: Account = server.get("/account")?;
                let users = if account.role == ServerRole::Admin {
                    server.get("/users")?
                } else {
                    Vec::new()
                };
                Ok(Event::ServerUsers(account, users))
            });
        }
    }

    pub(super) fn receive_server_users(
        &mut self,
        ctx: &Context,
        account: Account,
        users: Vec<ServerUser>,
    ) {
        let admin = account.role == ServerRole::Admin;
        self.account = Some(account);
        self.server_users.users = users;
        if !admin {
            self.server_users = ServerUsers::default();
            self.refresh_projects(ctx);
        }
    }

    pub(super) fn show_server_users(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Back to projects").clicked() {
                self.server_users = ServerUsers::default();
                self.refresh_projects(ui.ctx());
            } else if ui.button("Refresh users").clicked() {
                self.status.clear();
                self.load_server_users(ui.ctx());
            }
        });
        if !self.server_users.open {
            return;
        }
        ui.heading("Server users");
        ui.label("Admins have full access to all projects. Users get access through individual projects.");
        ui.separator();
        ui.heading("Add a user");
        let label = ui.label("work sign-in email");
        ui.add(
            egui::TextEdit::singleline(&mut self.server_users.email).hint_text("name@example.com"),
        )
        .labelled_by(label.id);
        role_picker(ui, &mut self.server_users.new_role, "Role for new user");
        let email = self.server_users.email.trim();
        if ui
            .add_enabled(!email.is_empty(), egui::Button::new("Add user"))
            .clicked()
            && let Some(server) = self.server.clone()
        {
            let request = AddServerUser {
                email: email.to_owned(),
                role: self.server_users.new_role,
            };
            self.status.clear();
            self.run(ui.ctx(), move || {
                server
                    .send_empty(Method::POST, "/users", &request)
                    .map(|()| {
                        Event::ServerUsersChanged(
                            "User added. Their name will appear after they sign in.",
                        )
                    })
                    .map_err(|error| {
                        if error == SAVE_CONFLICT {
                            "This email is already on the server user list.".into()
                        } else {
                            error
                        }
                    })
            });
        }
        ui.separator();
        ui.heading("Existing users");
        let mut change = None;
        for user in &self.server_users.users {
            ui.push_id(user.id, |ui| {
                let identity = match (&user.name, &user.email) {
                    (Some(name), Some(email)) if name != email => format!("{name} · {email}"),
                    (Some(name), _) => name.clone(),
                    (_, Some(email)) => email.clone(),
                    _ => "Profile pending".into(),
                };
                let state = if user.pending {
                    " · Awaiting first sign-in"
                } else {
                    ""
                };
                let text = format!("{identity} · {}{state}", role_label(user.role));
                let selected = self
                    .server_users
                    .editing
                    .is_some_and(|(id, _)| id == user.id);
                if ui.selectable_label(selected, text).clicked() {
                    self.server_users.editing = Some((user.id, user.role));
                }
                if let Some((id, role)) = &mut self.server_users.editing
                    && *id == user.id
                {
                    role_picker(ui, role, "Server role");
                    if ui
                        .add_enabled(*role != user.role, egui::Button::new("Save role"))
                        .clicked()
                    {
                        change = Some((*id, *role));
                    }
                }
            });
        }
        if let Some((id, role)) = change
            && let Some(server) = self.server.clone()
        {
            self.status.clear();
            self.run(ui.ctx(), move || {
                server
                    .send_empty(
                        Method::PUT,
                        &format!("/users/{id}/role"),
                        &SetServerUserRole { role },
                    )
                    .map(|()| Event::ServerUsersChanged("Server role saved."))
                    .map_err(|error| {
                        if error == SAVE_CONFLICT {
                            "Keep at least one signed-in server admin.".into()
                        } else {
                            error
                        }
                    })
            });
        }
    }
}

fn role_picker(ui: &mut Ui, role: &mut ServerRole, label: &str) {
    crate::menu::labeled_combo(label)
        .selected_text(role_label(*role))
        .show_ui(ui, |ui| {
            ui.selectable_value(role, ServerRole::User, "User");
            ui.selectable_value(role, ServerRole::Admin, "Admin");
        });
}

fn role_label(role: ServerRole) -> &'static str {
    match role {
        ServerRole::Admin => "Admin",
        ServerRole::User => "User",
    }
}
