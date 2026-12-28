//! Browser shell for the same editor and session used by the desktop binary.
use crate::{
    App, NativeSnapshot, ScheduleView, Session, Switch, accessibility, locale, menu, theme,
    titlebar,
};
use eframe::egui::{self, Context, Key, Modifiers};
use jacaplan_formats::{FILE_LIMIT, is_native_path, parse_native_session};
use std::path::Path;
use wasm_bindgen::prelude::*;

pub(crate) mod server_client;

#[wasm_bindgen(raw_module = "./files.js")]
extern "C" {
    #[wasm_bindgen(js_name = pickPlan)]
    fn pick_plan();
    #[wasm_bindgen(catch)]
    fn download(name: &str, bytes: &[u8]) -> Result<(), JsValue>;
    #[wasm_bindgen(js_name = setDirty)]
    fn set_dirty(dirty: bool);
}

#[wasm_bindgen]
pub struct Editor(eframe::WebRunner);

#[wasm_bindgen]
impl Editor {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self(eframe::WebRunner::new())
    }

    pub async fn start(&self, canvas: web_sys::HtmlCanvasElement) -> Result<(), JsValue> {
        self.0
            .start(
                canvas,
                Default::default(),
                Box::new(|cc| {
                    accessibility::install(&cc.egui_ctx);
                    theme::apply(&cc.egui_ctx, Default::default());
                    let mut app = App::new();
                    app.files.context = cc.egui_ctx.clone();
                    Ok(Box::new(app))
                }),
            )
            .await
    }

    pub fn limit(&self) -> u32 {
        FILE_LIMIT as u32
    }

    pub fn error(&self, message: String) {
        if let Some(mut app) = self.0.app_mut::<App>() {
            app.error = Some(message);
            app.files.context.request_repaint();
        }
    }

    pub fn open(&self, name: String, bytes: &[u8]) {
        let Some(mut app) = self.0.app_mut::<App>() else {
            return;
        };
        let ctx = app.files.context.clone();
        if app.modal_open() || app.walkthrough.is_some() {
            app.error = Some("Close the dialog or walkthrough before opening a plan.".into());
        } else if !is_native_path(Path::new(&name)) || bytes.len() as u64 > FILE_LIMIT {
            app.error = Some("Choose a .jplan file up to 64 MiB.".into());
        } else {
            match parse_native_session(bytes) {
                Ok(session) => {
                    // Validate before prompting to discard the current project.
                    app.files.incoming = Some((name, session));
                    app.switch(Switch::OpenBrowserPlan, &ctx, None);
                }
                Err(error) => app.error = Some(format!("Could not open {name}. {error:#}")),
            }
        }
        ctx.request_repaint();
    }

    pub fn failed(&self) -> bool {
        self.0.has_panicked()
    }
}

#[derive(Default)]
pub(super) struct Files {
    context: Context,
    name: Option<String>,
    incoming: Option<(String, Session)>,
    dirty: bool,
}

impl App {
    pub(super) fn updates_open(&self) -> bool {
        false
    }

    pub(super) fn shared_projects_open(&self) -> bool {
        false
    }

    // The browser cannot tell us if a download was cancelled. Keep the old
    // document open until the user has verified the copy or discarded it.
    pub(super) fn confirm_browser_switch(&mut self, ctx: &Context, action: Switch) {
        let mut proceed = false;
        let mut cancel = false;
        let mut download = false;
        let dirty = self.dirty();
        let response = egui::Modal::new(egui::Id::new("unsaved")).show(ctx, |ui| {
            ui.set_width(370.0);
            if dirty {
                ui.heading("Save changes to this plan?");
                ui.label("Download a copy before leaving or discard your changes.");
            } else {
                ui.heading("Check your downloads");
                ui.label("Make sure you have the new .jplan file before continuing.");
            }
            ui.horizontal(|ui| {
                download = crate::dialogs::primary(
                    ui,
                    if dirty {
                        "Save a copy"
                    } else {
                        "Download again"
                    },
                );
                proceed = ui
                    .button(if dirty { "Discard" } else { "Continue" })
                    .clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if cancel || response.should_close() {
            self.pending = None;
        } else if proceed {
            self.pending = None;
            self.switch_now(action, ctx, None);
        } else if download {
            self.save(false, None);
        }
    }

    pub(super) fn pick_browser_plan(&self) {
        pick_plan();
    }

    pub(super) fn switch_now(&mut self, action: Switch, _: &Context, _: Option<&eframe::Frame>) {
        match action {
            Switch::OpenBrowserPlan => {
                if let Some((name, session)) = self.files.incoming.take() {
                    self.load_session(session, None);
                    self.files.name = Some(name);
                }
            }
            Switch::New => {
                self.load(crate::untitled_plan(), None);
                self.files.name = None;
            }
            _ => return,
        }
        self.view = ScheduleView::Gantt;
    }

    pub(super) fn save_local(&mut self, save_as: bool, _: Option<&eframe::Frame>) -> bool {
        let mut name = self
            .files
            .name
            .clone()
            .unwrap_or_else(|| format!("{}.jplan", self.session.plan().name.trim()));
        if save_as {
            let Some(Ok(Some(chosen))) = web_sys::window()
                .map(|w| w.prompt_with_message_and_default("Download plan as", &name))
            else {
                return false;
            };
            name = chosen.trim().to_owned();
        }
        name = name
            .replace(char::is_control, "_")
            .replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "_");
        if name.is_empty() || name.eq_ignore_ascii_case(".jplan") {
            name = "Plan.jplan".into();
        } else if !is_native_path(Path::new(&name)) {
            name.push_str(".jplan");
        }
        let snapshot = match NativeSnapshot::from_session(&self.session) {
            Ok(snapshot) if snapshot.bytes().len() as u64 <= FILE_LIMIT => snapshot,
            Ok(_) => {
                self.error = Some("This plan exceeds the 64 MiB file limit.".into());
                return false;
            }
            Err(error) => {
                self.error = Some(format!("Could not prepare the plan. {error:#}"));
                return false;
            }
        };
        if download(&name, snapshot.bytes()).is_err() {
            self.error = Some(
                "Could not start the download. Check your browser settings and try again.".into(),
            );
            return false;
        }
        self.status = Some(format!(
            "Download requested for {name}. Check your downloads for the new copy."
        ));
        self.files.name = Some(name);
        self.saved = self.session.plan().clone();
        true
    }

    pub(super) fn toolbar(&mut self, ctx: &Context, frame: Option<&eframe::Frame>) {
        let title = format!("JacaPlan  ·  {}", self.session.plan().name);
        titlebar::show(ctx, &title, |ui| {
            menu::toolbar::dropdown(ui, "File", 230.0, |ui| {
                if menu::item(ui, "New plan").clicked() {
                    ui.close();
                    self.switch(Switch::New, ctx, frame);
                }
                let cmd = Modifiers::COMMAND;
                if menu::item_with(
                    ui,
                    "Open plan…",
                    true,
                    Some(menu::shortcut(ctx, cmd, Key::O)),
                    false,
                )
                .clicked()
                {
                    ui.close();
                    self.switch(Switch::Open, ctx, frame);
                }
                if menu::item(ui, "Open example plan").clicked() {
                    ui.close();
                    match parse_native_session(include_bytes!("../examples/parallel-tracks.jplan"))
                    {
                        Ok(session) => {
                            self.files.incoming = Some(("parallel-tracks.jplan".into(), session));
                            self.switch(Switch::OpenBrowserPlan, ctx, frame);
                        }
                        Err(error) => self.error = Some(error.to_string()),
                    }
                }
                menu::divider(ui);
                for (label, save_as, modifiers) in [
                    ("Save a copy", false, cmd),
                    ("Save as…", true, cmd | Modifiers::SHIFT),
                ] {
                    if menu::item_with(
                        ui,
                        label,
                        true,
                        Some(menu::shortcut(ctx, modifiers, Key::S)),
                        false,
                    )
                    .clicked()
                    {
                        ui.close();
                        self.save(save_as, frame);
                    }
                }
            });
            menu::toolbar::hamburger(ui, |ui| self.project_controls(ui, ctx));
            if menu::command(ui, "Open…", true)
                .on_hover_text("Open a local .jplan file")
                .clicked()
            {
                self.switch(Switch::Open, ctx, frame);
            }
            if menu::command(ui, "Save a copy", true)
                .on_hover_text("Download a .jplan file without changing the original")
                .clicked()
            {
                self.save(false, frame);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.available_width() > 185.0 {
                    let dirty = self.dirty();
                    menu::status(
                        ui,
                        if dirty {
                            "Unsaved changes"
                        } else {
                            "Local plan"
                        },
                        dirty,
                        false,
                    );
                }
                ui.available_rect_before_wrap()
            })
            .inner
        });
    }
}

impl eframe::App for App {
    fn as_any_mut(&mut self) -> Option<&mut dyn std::any::Any> {
        Some(self)
    }

    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        locale::set(self.session.plan());
        if let Some(tour) = &mut self.walkthrough {
            if tour.show(ctx, Some(frame)) {
                self.walkthrough = None;
                ctx.request_repaint();
            }
        } else {
            self.draw_planner(ctx, Some(frame), None);
            if crate::about::show(ctx, &mut self.help) && !self.modal_open() {
                self.walkthrough = Some(Box::new(crate::walkthrough::Walkthrough::new(ctx)));
            }
        }
        if self.pending.is_none() {
            self.files.incoming = None;
        }
        let dirty = self.dirty();
        if self.files.dirty != dirty {
            self.files.dirty = dirty;
            set_dirty(dirty);
        }
        let title = format!(
            "{}{} · JacaPlan",
            if dirty { "* " } else { "" },
            self.files
                .name
                .as_deref()
                .unwrap_or(&self.session.plan().name)
        );
        if self.window_title != title {
            if let Some(document) = web_sys::window().and_then(|w| w.document()) {
                document.set_title(&title);
            }
            self.window_title = title;
        }
    }
}
