pub(super) use jacaplan::server_request::poll;
use std::sync::mpsc;

use eframe::egui::{self, Context, Ui};
use jacaplan_core::server_api::Account;

use crate::{
    server_client::{Server, SignIn},
    server_history::ServerHistory,
};

pub(super) fn request<T: Send + 'static>(
    ctx: &Context,
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<mpsc::Receiver<Result<T, String>>, String> {
    jacaplan::server_request::start(ctx, ctx.viewport_id(), task)
}

enum Step<T> {
    Browser(SignIn),
    Connected(Server, T),
}

pub(super) struct ServerLogin<T> {
    pub(super) address: String,
    history: Option<ServerHistory>,
    saved: Vec<String>,
    status: String,
    focus_address: bool,
    pending: Option<mpsc::Receiver<Result<Step<T>, String>>>,
}

impl<T> Default for ServerLogin<T> {
    fn default() -> Self {
        Self {
            address: String::new(),
            history: None,
            saved: Vec::new(),
            status: String::new(),
            focus_address: false,
            pending: None,
        }
    }
}

impl<T: Send + 'static> ServerLogin<T> {
    pub(super) fn enable_history(&mut self) {
        self.history = ServerHistory::local();
    }

    pub(super) fn open(&mut self) {
        self.focus_address = true;
        if let Some(history) = &self.history {
            match history.load() {
                Ok(addresses) => {
                    if self.address.is_empty()
                        && let Some(latest) = addresses.first()
                    {
                        self.address.clone_from(latest);
                    }
                    self.saved = addresses;
                }
                Err(_) => self.status = "Could not load saved server addresses.".into(),
            }
        }
    }

    pub(super) fn cancel(&mut self) {
        self.pending = None;
        self.status.clear();
    }

    pub(super) fn show(&mut self, ui: &mut Ui) {
        ui.heading("Connect to a project server");
        ui.label("Enter your server address and sign in with the work account registered by your administrator.");
        if !self.status.is_empty() {
            ui.label(&self.status);
        }
        if self.pending.is_some() {
            ui.horizontal_wrapped(|ui| {
                ui.spinner();
                ui.label("Signing in…");
                if ui.button("Cancel sign-in").clicked() {
                    self.cancel();
                }
            });
        }
        ui.add_enabled_ui(self.pending.is_none(), |ui| {
            ui.horizontal(|ui| {
                let label = ui.label("Server address");
                let address_id = ui.make_persistent_id("server-address");
                // Activation can arrive after the first paint. Give the field
                // focus before TextEdit processes that frame's input.
                if self.focus_address && ui.is_enabled() && ui.input(|input| input.focused) {
                    ui.memory_mut(|memory| memory.request_focus(address_id));
                    self.focus_address = false;
                }
                let input = ui
                    .add(egui::TextEdit::singleline(&mut self.address).id(address_id))
                    .labelled_by(label.id);
                input.context_menu(|ui| {
                    if ui.button("Paste").clicked() {
                        ui.memory_mut(|memory| memory.request_focus(input.id));
                        #[cfg(target_os = "linux")]
                        jacaplan::popup_clipboard::request_paste(ui.ctx());
                        #[cfg(not(target_os = "linux"))]
                        ui.ctx()
                            .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                        ui.close();
                    }
                });
            });
            if !self.saved.is_empty() {
                let picker = egui::ComboBox::from_label("Saved server addresses").selected_text(
                    if self.saved.contains(&self.address) {
                        self.address.as_str()
                    } else {
                        "Choose a server"
                    },
                );
                jacaplan::menu_layout::native_combo(ui, picker, |ui| {
                    for address in &self.saved {
                        if ui
                            .selectable_label(self.address == *address, address)
                            .clicked()
                        {
                            self.address.clone_from(address);
                        }
                    }
                });
            }
            if ui
                .add_enabled(
                    !self.address.trim().is_empty(),
                    egui::Button::new("Sign in"),
                )
                .clicked()
            {
                let address = self.address.clone();
                self.start(ui.ctx(), move || Server::begin(&address).map(Step::Browser));
            }
        });
    }

    pub(super) fn next(
        &mut self,
        ctx: &Context,
        load: impl FnOnce(&Server) -> Result<T, String> + Send + 'static,
    ) -> Option<(Server, T, String)> {
        match poll(&mut self.pending)? {
            Err(error) => self.status = error,
            Ok(Step::Browser(sign_in)) => {
                ctx.open_url(egui::OpenUrl::new_tab(sign_in.browser_url.as_str()));
                self.start(ctx, move || {
                    let server = sign_in.complete()?;
                    let data = load(&server)?;
                    Ok(Step::Connected(server, data))
                });
                if self.pending.is_some() {
                    self.status = "Finish signing in in your browser.".into();
                }
            }
            Ok(Step::Connected(server, data)) => {
                self.address = server.address().to_owned();
                self.status.clear();
                if let Some(history) = &self.history {
                    match history.remember(&self.address) {
                        Ok(addresses) => self.saved = addresses,
                        Err(_) => {
                            self.status = "Signed in. Could not save the server address.".into()
                        }
                    }
                }
                return Some((server, data, std::mem::take(&mut self.status)));
            }
        }
        None
    }

    fn start(
        &mut self,
        ctx: &Context,
        task: impl FnOnce() -> Result<Step<T>, String> + Send + 'static,
    ) {
        self.status.clear();
        match request(ctx, task) {
            Ok(receiver) => self.pending = Some(receiver),
            Err(error) => self.status = error,
        }
    }
}

pub(super) fn load_account(server: &Server) -> Result<Account, String> {
    server.get("/account")
}
