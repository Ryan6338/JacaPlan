//! The planner checks for stable releases in the background. Only an explicit
//! request downloads and installs a signed package.
mod install;
mod release;
mod view;

use crate::{App, popup::UPDATES, titlebar};
use eframe::egui::{self, Context, ViewportId, mutex::Mutex};
use install::{Staged, Target};
use jacaplan::server_request;
use release::Release;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::PathBuf,
    sync::{Arc, atomic::AtomicU64, mpsc::Receiver},
    time::{Duration, Instant},
};

const DAY: Duration = Duration::from_secs(24 * 3600);
const RETRY: Duration = Duration::from_secs(3600);

#[derive(Deserialize, Serialize)]
#[serde(default)]
struct Preferences {
    automatic: bool,
    skipped: Option<String>,
    remind: Option<(String, i64)>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            automatic: true,
            skipped: None,
            remind: None,
        }
    }
}

impl Preferences {
    fn hidden(&self, version: &str, now: i64) -> bool {
        self.skipped.as_deref() == Some(version)
            || self
                .remind
                .as_ref()
                .is_some_and(|(v, until)| v == version && now < *until)
    }
}

enum ResultKind {
    Checked(Option<Release>),
    Verified(Staged),
    Installed(PathBuf),
}

enum InstallPhase {
    Downloading { bytes: Arc<AtomicU64>, size: u64 },
    Installing,
}

#[derive(Default)]
struct State {
    preferences: Preferences,
    updates_disabled: bool,
    settings_file: Option<PathBuf>,
    target: Option<Target>,
    open: bool,
    next_check: Option<Instant>,
    job: Option<Receiver<Result<ResultKind, String>>>,
    phase: Option<InstallPhase>,
    release: Option<Release>,
    installed: Option<PathBuf>,
    restart: bool,
    error: Option<String>,
    settings_error: bool,
}

#[derive(Clone, Default)]
pub(super) struct Updates(Arc<Mutex<State>>);

impl Updates {
    pub(super) fn local() -> Self {
        let settings_file = crate::local_data::directory().map(|p| p.join("updates.json"));
        let preferences = settings_file
            .as_ref()
            .and_then(|path| fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self(Arc::new(Mutex::new(State {
            preferences,
            updates_disabled: release::repository().is_none(),
            settings_file,
            target: Target::current(),
            next_check: Some(Instant::now()),
            ..State::default()
        })))
    }

    pub(super) fn is_open(&self) -> bool {
        self.0.lock().open
    }

    pub(super) fn keep_open_during_install(&self, ctx: &Context) -> bool {
        let mut state = self.0.lock();
        if matches!(state.phase, Some(InstallPhase::Installing)) {
            state.open = true;
            ctx.send_viewport_cmd_to(ViewportId::ROOT, egui::ViewportCommand::CancelClose);
            ctx.request_repaint_of(ViewportId::ROOT);
            true
        } else {
            false
        }
    }

    pub(super) fn check_now(&self, ctx: &Context) {
        let mut state = self.0.lock();
        state.open = true;
        state.check(ctx);
    }

    pub(super) fn tick(&self, ctx: &Context) {
        let mut state = self.0.lock();
        state.poll(ctx);
        if state.preferences.automatic
            && !state.updates_disabled
            && state.target.is_some()
            && state.job.is_none()
            && state.installed.is_none()
            && let Some(next) = state.next_check
        {
            let wait = next.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                state.check(ctx);
            } else {
                ctx.request_repaint_after(wait);
            }
        }
    }

    fn show(&self, ctx: &Context, can_restart: bool) -> Option<PathBuf> {
        if self.is_open() {
            let state = Arc::clone(&self.0);
            ctx.show_viewport_deferred(
                UPDATES.id(),
                UPDATES.builder("Software updates — JacaPlan"),
                move |ctx, class| {
                    let mut state = state.lock();
                    if !state.open {
                        return;
                    }
                    let native = class != egui::ViewportClass::Embedded;
                    if (native && ctx.input(|input| input.viewport().close_requested()))
                        || !egui::Popup::is_any_open(ctx)
                            && ctx.input_mut(|input| {
                                input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                            })
                    {
                        state.open = false;
                    } else {
                        state.show_dialog(ctx, native, can_restart);
                    }
                    if !state.open || state.restart {
                        ctx.request_repaint_of(ViewportId::ROOT);
                    }
                },
            );
        }
        let mut state = self.0.lock();
        if std::mem::take(&mut state.restart) {
            state.installed.clone()
        } else {
            None
        }
    }
}

fn bundled_notes() -> &'static str {
    include_str!("../CHANGELOG.md")
        .split("\n## ")
        .filter_map(|section| section.split_once('\n'))
        .find_map(|(version, body)| (version.trim() == titlebar::VERSION).then(|| body.trim()))
        .unwrap_or_default()
}

impl State {
    fn available_update(&self) -> Option<&Release> {
        self.release.as_ref().filter(|release| {
            release.newer
                && self.installed.is_none()
                && !self
                    .preferences
                    .hidden(&release.version.to_string(), chrono::Utc::now().timestamp())
        })
    }

    fn persist(&mut self, ctx: &Context) {
        self.settings_error = self.settings_file.as_ref().is_none_or(|file| {
            let Some(dir) = file.parent() else {
                return true;
            };
            fs::create_dir_all(dir)
                .and_then(|()| {
                    jacaplan_formats::atomic::private(file, &serde_json::to_vec(&self.preferences)?)
                })
                .is_err()
        });
        ctx.request_repaint_of(ViewportId::ROOT);
    }

    fn start(
        &mut self,
        ctx: &Context,
        task: impl FnOnce() -> anyhow::Result<ResultKind> + Send + 'static,
    ) {
        self.error = None;
        match server_request::start(ctx, UPDATES.id(), move || {
            task().map_err(|e| format!("{e:#}"))
        }) {
            Ok(job) => self.job = Some(job),
            Err(_) => {
                self.error = Some("Could not start the update worker.".into());
                self.next_check = Some(Instant::now() + RETRY);
                self.phase = None;
                ctx.request_repaint_after_for(RETRY, ViewportId::ROOT);
            }
        }
    }

    fn check(&mut self, ctx: &Context) {
        if !self.updates_disabled && self.job.is_none() && self.installed.is_none() {
            let kind = self
                .target
                .as_ref()
                .map(|target| target.kind)
                .unwrap_or_default();
            self.start(ctx, move || release::check(kind).map(ResultKind::Checked));
        }
    }

    fn poll(&mut self, ctx: &Context) {
        let Some(result) = server_request::poll(&mut self.job) else {
            return;
        };
        self.phase = None;
        self.next_check = Some(Instant::now() + if result.is_ok() { DAY } else { RETRY });
        match result {
            Ok(ResultKind::Checked(release)) => self.release = release,
            Ok(ResultKind::Verified(staged)) => {
                self.phase = Some(InstallPhase::Installing);
                self.start(ctx, move || staged.install().map(ResultKind::Installed));
            }
            Ok(ResultKind::Installed(path)) => self.installed = Some(path),
            Err(error) => self.error = Some(error),
        }
        ctx.request_repaint_of(ViewportId::ROOT);
        if self.open {
            ctx.request_repaint_of(UPDATES.id());
        }
    }

    fn install_update(&mut self, ctx: &Context) {
        let Some(target) = self.target.clone() else {
            return;
        };
        let Some(package) = self.release.as_ref().and_then(|r| r.package.clone()) else {
            return;
        };
        let progress = Arc::new(AtomicU64::new(0));
        self.phase = Some(InstallPhase::Downloading {
            bytes: Arc::clone(&progress),
            size: package.binary.size,
        });
        self.start(ctx, move || {
            target
                .prepare(&package, &progress)
                .map(ResultKind::Verified)
        });
        ctx.request_repaint_of(ViewportId::ROOT);
    }
}

impl App {
    fn can_restart_after_update(&self) -> bool {
        !self.dirty()
            && self.crash_report.is_none()
            && !self.plan_modal_open()
            && self.task_information.is_none()
            && self.workspace.is_none()
            && self.master.is_none()
            && self.shared_master.is_none()
            && self.live_desktop.is_none()
            && !self.shared_projects.is_open()
    }

    pub(super) fn show_updates(&mut self, ctx: &Context) {
        let can_restart = self.updates.is_open() && self.can_restart_after_update();
        if let Some(exe) = self.updates.show(ctx, can_restart)
            && self.can_restart_after_update()
        {
            let mut command = std::process::Command::new(exe);
            if let Some(path) = self.path.as_ref().and_then(|p| p.canonicalize().ok()) {
                command.arg(path);
            }
            match command.spawn() {
                Ok(_) => {
                    self.updates.0.lock().open = false;
                    self.switch(crate::Switch::Close, ctx, None);
                }
                Err(_) => {
                    self.updates.0.lock().error =
                        Some("Could not restart. Reopen JacaPlan manually.".into())
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{click_label, example_app, frame, open_project_menu};
    use crate::theme::Palette;
    use std::sync::mpsc;

    fn text_rect(output: &egui::FullOutput, text: &str) -> Option<egui::Rect> {
        output.shapes.iter().find_map(|item| match &item.shape {
            egui::Shape::Text(shape) if shape.galley.job.text == text => {
                Some(shape.galley.rect.translate(shape.pos.to_vec2()))
            }
            _ => None,
        })
    }

    #[test]
    fn background_checks_are_quiet_and_retry_later_without_a_second_request() {
        let ctx = Context::default();
        let updates = Updates::default();
        let (send, recv) = mpsc::channel();
        updates.0.lock().job = Some(recv);
        updates.tick(&ctx);
        assert!(updates.0.lock().job.is_some());
        send.send(Err("Offline".to_string())).unwrap();
        let now = Instant::now();
        updates.tick(&ctx);
        let mut state = updates.0.lock();
        assert!(!state.open && state.job.is_none() && state.release.is_none());
        assert!(state.next_check.unwrap() >= now + RETRY);
        let (send, recv) = mpsc::channel();
        state.job = Some(recv);
        send.send(Ok(ResultKind::Checked(Some(release::example()))))
            .unwrap();
        state.poll(&ctx);
        assert!(state.next_check.unwrap() >= now + DAY);
        assert!(!state.open && state.release.is_some());
    }

    #[test]
    fn manual_check_shows_skipped_release_and_reminder_persists_without_secrets() {
        let ctx = Context::default();
        crate::configure(&ctx);
        let mut app = example_app();
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("settings/updates.json");
        let (send, recv) = mpsc::channel();
        {
            let mut state = app.updates.0.lock();
            state.preferences.automatic = false;
            state.preferences.skipped = Some("1.10.0".to_owned());
            state.settings_file = Some(file.clone());
            state.job = Some(recv);
        }
        open_project_menu(&mut app, &ctx);
        click_label(&mut app, &ctx, "Check for updates…");
        assert!(app.updates.is_open());
        send.send(Ok(ResultKind::Checked(Some(release::example()))))
            .unwrap();
        for _ in 0..3 {
            frame(&mut app, &ctx, vec![]);
        }
        let output = frame(&mut app, &ctx, vec![]);
        assert!(text_rect(&output, "Updated calendar tools").is_some());
        assert!(
            text_rect(&output, "Update now").is_none(),
            "development builds never self-replace"
        );
        assert!(text_rect(&output, "Update to 1.10.0").is_none());
        click_label(&mut app, &ctx, "Remind me later");
        assert!(!app.updates.is_open());
        let saved = fs::read(file).unwrap();
        let prefs: Preferences = serde_json::from_slice(&saved).unwrap();
        assert!(!prefs.automatic && prefs.skipped.is_none());
        let now = chrono::Utc::now().timestamp();
        assert!(prefs.hidden("1.10.0", now + 2 * 86400));
        assert!(!prefs.hidden("1.10.0", now + 3 * 86400));
        assert!(!prefs.hidden("1.11.0", now));
        let settings = serde_json::from_slice::<serde_json::Value>(&saved).unwrap();
        assert_eq!(settings.as_object().unwrap().len(), 3);
    }

    #[test]
    fn installed_version_is_borderless_and_the_update_has_its_own_button() {
        let ctx = Context::default();
        crate::configure(&ctx);
        ctx.enable_accesskit();
        let mut app = example_app();
        app.recovered = true;
        for width in [640., 820., 1260.] {
            let draw = |app: &mut App| {
                let mut gap = egui::Rect::NOTHING;
                let output = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 650.),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        app.draw(ctx, None);
                        gap = ctx.read_response(titlebar::caption_id()).unwrap().rect;
                    },
                );
                let title = text_rect(&output, "Field Kit Launch").unwrap();
                assert!(
                    (title.center().x - gap.center().x).abs() <= 1.,
                    "{title:?} in {gap:?}"
                );
                output
            };
            app.updates.0.lock().release = None;
            let before = draw(&mut app);
            assert!(text_rect(&before, "Update to 1.10.0").is_none());
            app.updates.0.lock().release = Some(release::example());
            let output = draw(&mut app);
            let palette = Palette::current(&ctx);
            for frame in [&before, &output] {
                let version = text_rect(frame, titlebar::VERSION).unwrap();
                assert!(!frame.shapes.iter().any(|item| matches!(&item.shape,
                    egui::Shape::Rect(rect) if rect.rect.contains(version.center())
                    && (!rect.stroke.is_empty() || (rect.fill != palette.panel && rect.fill != egui::Color32::TRANSPARENT))
                )));
            }
            let version = text_rect(&output, titlebar::VERSION).unwrap();
            let button = output
                .shapes
                .iter()
                .find_map(|item| match &item.shape {
                    egui::Shape::Rect(rect)
                        if rect.fill == palette.primary && rect.rect.top() < 30. =>
                    {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .unwrap();
            assert!(button.left() > version.right() && button.bottom() <= 30.);
            assert_eq!(button.height(), 18.);
            let icon = output
                .shapes
                .iter()
                .filter_map(|item| match &item.shape {
                    egui::Shape::Path(path)
                        if button.contains_rect(path.visual_bounding_rect()) =>
                    {
                        Some(path.visual_bounding_rect())
                    }
                    _ => None,
                })
                .fold(egui::Rect::NOTHING, |bounds, rect| bounds.union(rect));
            assert!(icon.is_positive() && icon.height() <= 10.);
            if width >= 820. {
                assert!(button.contains_rect(text_rect(&output, "Update to 1.10.0").unwrap()));
                let label = output
                    .shapes
                    .iter()
                    .find_map(|item| match &item.shape {
                        egui::Shape::Text(t) if t.galley.text() == "Update to 1.10.0" => Some(t),
                        _ => None,
                    })
                    .unwrap();
                assert_eq!(
                    label.galley.job.sections[0].format.font_id,
                    egui::FontId::proportional(13.)
                );
            }
            let title = text_rect(&output, "Field Kit Launch").unwrap();
            let status = text_rect(&output, "Unsaved changes").unwrap();
            assert!(title.right() < status.left() && status.right() < version.left());
            assert!(
                output
                    .platform_output
                    .accesskit_update
                    .unwrap()
                    .nodes
                    .iter()
                    .any(|(_, node)| node.role() == egui::accesskit::Role::Button
                        && node.label() == Some("Update to 1.10.0"))
            );
            assert!(!app.updates.is_open());
        }
        click_label(&mut app, &ctx, "Update to 1.10.0");
        assert!(app.updates.is_open());
        assert!(app.updates.0.lock().job.is_none());
        let output = frame(&mut app, &ctx, vec![]);
        assert!(text_rect(&output, "Update available").is_some());
        assert!(text_rect(&output, "JacaPlan 1.10.0 is available.").is_some());
        assert!(
            text_rect(
                &output,
                concat!("You have ", env!("CARGO_PKG_VERSION"), ".")
            )
            .is_some()
        );
    }

    #[test]
    fn unconfigured_build_shows_offline_notes_without_checking_github() {
        let ctx = Context::default();
        crate::configure(&ctx);
        ctx.enable_accesskit();
        let mut app = example_app();
        app.updates.0.lock().updates_disabled = true;
        let output = frame(&mut app, &ctx, vec![]);
        assert!(
            output
                .platform_output
                .accesskit_update
                .unwrap()
                .nodes
                .iter()
                .any(|(_, node)| node.role() == egui::accesskit::Role::Button
                    && node.label() == Some(titlebar::VERSION))
        );
        click_label(&mut app, &ctx, titlebar::VERSION);
        assert!(app.updates.is_open());
        let output = frame(&mut app, &ctx, vec![]);
        assert!(text_rect(&output, "Release notes").is_some());
        assert!(text_rect(&output, "Check now").is_none());
        assert!(text_rect(&output, "JacaPlan is up to date.").is_none());
        assert!(!bundled_notes().is_empty());
        let first_item = bundled_notes()
            .lines()
            .next()
            .unwrap()
            .trim_start_matches("- ");
        assert!(text_rect(&output, first_item).is_some());
        assert!(app.updates.0.lock().job.is_none());
    }

    #[test]
    fn version_click_immediately_shows_known_notes_for_current_and_new_releases() {
        for newer in [false, true] {
            let ctx = Context::default();
            crate::configure(&ctx);
            let mut app = example_app();
            let mut release = release::example();
            if !newer {
                release.newer = false;
                release.version = semver::Version::parse(env!("CARGO_PKG_VERSION")).unwrap();
            }
            app.updates.0.lock().release = Some(release);
            let output = frame(&mut app, &ctx, vec![]);
            assert_eq!(text_rect(&output, "Update to 1.10.0").is_some(), newer);
            click_label(&mut app, &ctx, titlebar::VERSION);
            assert!(app.updates.is_open());
            assert!(app.updates.0.lock().job.is_none());
            let shown = frame(&mut app, &ctx, vec![]);
            assert!(text_rect(&shown, "Updated calendar tools").is_some());
            assert_eq!(text_rect(&shown, "Skip this version").is_some(), newer);
            assert_eq!(
                text_rect(&shown, "JacaPlan is up to date.").is_none(),
                newer
            );
        }
    }

    #[test]
    fn browser_download_uses_the_matched_asset_and_never_starts_installation() {
        for matched in [true, false] {
            let ctx = Context::default();
            crate::configure(&ctx);
            let mut app = example_app();
            let mut release = release::example();
            let (button, expected) = if matched {
                (
                    "Download in web browser",
                    release.package.as_ref().unwrap().browser_url.clone(),
                )
            } else {
                release.package = None;
                ("View release on GitHub", release.page.clone())
            };
            app.updates.0.lock().release = Some(release);
            click_label(&mut app, &ctx, "Update to 1.10.0");
            let output = frame(&mut app, &ctx, vec![]);
            let pos = text_rect(&output, button).unwrap().center();
            let press = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(
                &mut app,
                &ctx,
                vec![egui::Event::PointerMoved(pos), press(true)],
            );
            let output = frame(&mut app, &ctx, vec![press(false)]);
            assert!(matches!(output.platform_output.commands.as_slice(),
                [egui::OutputCommand::OpenUrl(open)] if open.url == expected));
            assert!(app.updates.0.lock().job.is_none());
            click_label(&mut app, &ctx, "Skip this version");
            assert!(!app.updates.is_open());
            let output = frame(&mut app, &ctx, vec![]);
            assert!(text_rect(&output, "Update to 1.10.0").is_none());
            assert!(text_rect(&output, titlebar::VERSION).is_some());
        }
    }

    #[test]
    fn update_settings_and_close_remain_accessible_with_an_update_available() {
        let ctx = Context::default();
        crate::configure(&ctx);
        let mut app = example_app();
        let tmp = tempfile::tempdir().unwrap();
        let executable = tempfile::NamedTempFile::new_in(tmp.path()).unwrap();
        {
            let mut state = app.updates.0.lock();
            state.release = Some(release::example());
            state.settings_file = Some(tmp.path().join("updates.json"));
            state.target = Some(
                Target::at(
                    executable.path().to_owned(),
                    [0; 32],
                    install::InstallKind::Executable,
                )
                .unwrap(),
            );
        }
        click_label(&mut app, &ctx, "Update to 1.10.0");
        click_label(&mut app, &ctx, "Settings");
        let output = frame(&mut app, &ctx, vec![]);
        assert!(text_rect(&output, "Check now").is_some());
        click_label(&mut app, &ctx, "Check for updates automatically");
        assert!(!app.updates.0.lock().preferences.automatic);
        assert!(app.updates.is_open());
        if egui::Popup::is_any_open(&ctx) {
            frame(
                &mut app,
                &ctx,
                vec![crate::tests::key(egui::Key::Escape, egui::Modifiers::NONE)],
            );
        }
        assert!(app.updates.is_open());
        click_label(&mut app, &ctx, "×");
        assert!(!app.updates.is_open());
        let output = frame(&mut app, &ctx, vec![]);
        assert!(text_rect(&output, "Update to 1.10.0").is_some());
    }

    #[test]
    fn long_notes_keep_update_actions_visible_in_a_small_window() {
        let ctx = Context::default();
        crate::configure(&ctx);
        let executable = tempfile::NamedTempFile::new().unwrap();
        let kind = install::InstallKind::Debian;
        let mut release = release::example_for(kind);
        release.notes = "A long change to the calendar.\n\n".repeat(100);
        let mut state = State {
            target: Some(Target::at(executable.path().to_owned(), [0; 32], kind).unwrap()),
            release: Some(release),
            ..Default::default()
        };
        for size in [egui::vec2(355., 360.), UPDATES.size.into()] {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ctx| state.show_dialog(ctx, true, true),
            );
            let first_note = text_rect(&output, "A long change to the calendar.").unwrap();
            let browser = text_rect(&output, "Download in web browser").unwrap();
            assert!(first_note.top() < browser.top());
            let mut buttons = Vec::new();
            for label in ["Remind me later", "Skip this version", "Update now"] {
                let rect = text_rect(&output, label).unwrap();
                assert!(
                    rect.top() > browser.bottom() && screen.contains_rect(rect),
                    "{label} {rect:?}"
                );
                assert!(buttons.iter().all(|other| !rect.intersects(*other)));
                buttons.push(rect);
            }
        }
    }

    #[test]
    fn restart_is_unavailable_while_work_is_unsaved_and_when_close_is_pending() {
        let ctx = Context::default();
        crate::configure(&ctx);
        let mut app = example_app();
        assert!(app.can_restart_after_update());
        app.add(false);
        app.edit.as_mut().unwrap().text = "Do not lose this edit".into();
        assert!(!app.can_restart_after_update());
        {
            let mut state = app.updates.0.lock();
            state.installed = Some("unused".into());
            state.open = true;
            state.restart = true;
        }
        frame(&mut app, &ctx, vec![]);
        let output = frame(&mut app, &ctx, vec![]);
        assert!(text_rect(&output, "Update installed").is_some());
        assert!(text_rect(&output, "Restart").is_none());
        assert!(app.dirty() && !app.close_allowed);
        assert!(
            !output.viewport_output[&ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::Close)
        );
        let mut app = example_app();
        app.pending = Some(crate::Switch::Close);
        assert!(!app.can_restart_after_update());
    }

    #[test]
    fn update_dialog_shows_download_install_and_restart_states() {
        let ctx = Context::default();
        crate::configure(&ctx);
        let mut app = example_app();
        let (send, recv) = mpsc::channel();
        let executable = tempfile::NamedTempFile::new().unwrap();
        let kind = install::InstallKind::Debian;
        {
            let mut state = app.updates.0.lock();
            state.open = true;
            state.target = Some(Target::at(executable.path().to_owned(), [0; 32], kind).unwrap());
            state.release = Some(release::example_for(kind));
            state.next_check = None;
        }
        let output = frame(&mut app, &ctx, vec![]);
        assert!(text_rect(&output, "Update now").is_some());
        {
            let mut state = app.updates.0.lock();
            state.job = Some(recv);
            state.phase = Some(InstallPhase::Downloading {
                bytes: Arc::new(AtomicU64::new(4)),
                size: 8,
            });
        }
        let output = frame(&mut app, &ctx, vec![]);
        assert!(text_rect(&output, "Downloading update…").is_some());
        assert!(text_rect(&output, "Update now").is_none());

        app.updates.0.lock().phase = Some(InstallPhase::Installing);
        let output = frame(&mut app, &ctx, vec![]);
        assert!(text_rect(&output, "Installing update…").is_some());
        assert!(text_rect(&output, "Restart").is_none());
        let mut input = egui::RawInput::default();
        input
            .viewports
            .get_mut(&ViewportId::ROOT)
            .unwrap()
            .events
            .push(egui::ViewportEvent::Close);
        let output = ctx.run(input, |ctx| app.draw(ctx, None));
        assert!(
            output.viewport_output[&ViewportId::ROOT]
                .commands
                .contains(&egui::ViewportCommand::CancelClose)
        );

        send.send(Ok(ResultKind::Installed("new-executable".into())))
            .unwrap();
        let output = frame(&mut app, &ctx, vec![]);
        assert!(text_rect(&output, "Restart").is_some());
        assert!(text_rect(&output, "Restart to use the updated app.").is_some());
        assert!(app.updates.0.lock().phase.is_none());
    }
}
