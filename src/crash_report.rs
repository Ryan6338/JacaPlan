use crate::{menu, theme::Palette};
use eframe::egui::{
    self, Align, Context, Id, Layout, OpenUrl, RichText, Stroke, Ui, ViewportCommand, WindowLevel,
    vec2,
};
use std::{
    backtrace::Backtrace,
    ffi::OsStr,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    panic,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    thread,
};

const REPORT: &str = "crash.log";
const LOCK: &str = "session.lock";
const PREFIX: &str = "desktop-";
const MAX_LOG_BYTES: u64 = 24 * 1024;
pub(super) const WATCH_ARG: &str = "--watch-crash";

pub(super) fn directory() -> Option<PathBuf> {
    crate::local_data::directory().map(|dir| dir.join("crashes"))
}

pub(super) struct CrashSession {
    dir: PathBuf,
    lock: File,
}

impl CrashSession {
    pub(super) fn start(root: &Path) -> io::Result<Self> {
        fs::create_dir_all(root)?;
        let dir = tempfile::Builder::new().prefix(PREFIX).tempdir_in(root)?;
        let lock = File::create_new(dir.path().join(LOCK))?;
        lock.try_lock()?;
        fs::write(
            dir.path().join(REPORT),
            format!(
                "JacaPlan {}\nPlatform: {} {}\nSession started (UTC): {}\nNormal shutdown was not recorded.\n",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                std::env::consts::ARCH,
                chrono::Utc::now().to_rfc3339(),
            ),
        )?;
        Ok(Self {
            dir: dir.keep(),
            lock,
        })
    }

    fn open(dir: PathBuf) -> io::Result<Self> {
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .open(dir.join(LOCK))?;
        Ok(Self { dir, lock })
    }

    pub(super) fn spawn_reporter(&self) -> io::Result<()> {
        let name = self.dir.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        let mut command = Command::new(std::env::current_exe()?);
        command
            .args([OsStr::new(WATCH_ARG), name])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        command.spawn()?;
        Ok(())
    }

    pub(super) fn install_panic_hook(&self) {
        let path = self.dir.join(REPORT);
        let desktop_thread = thread::current().id();
        let previous = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            if thread::current().id() == desktop_thread
                && let Ok(mut file) = OpenOptions::new().append(true).open(&path)
            {
                let _ = writeln!(
                    file,
                    "\nRust panic (UTC): {}",
                    chrono::Utc::now().to_rfc3339()
                );
                if let Some(location) = info.location()
                    && let Some(source) = source_name(location.file())
                {
                    let _ = writeln!(
                        file,
                        "Source: {source}:{}:{}",
                        location.line(),
                        location.column()
                    );
                }
                let trace = Backtrace::force_capture().to_string();
                write_frames(&mut file, &trace);
            }
            previous(info);
        }));
    }

    pub(super) fn remove(self) -> io::Result<()> {
        // Remove the log while the session still holds the lock.
        fs::remove_file(self.dir.join(REPORT))?;
        drop(self.lock);
        fs::remove_file(self.dir.join(LOCK))?;
        fs::remove_dir(self.dir)
    }
}

fn source_name(path: &str) -> Option<&str> {
    let file = path.rsplit(['/', '\\']).next()?;
    (file.ends_with(".rs")
        && file
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)))
    .then_some(file)
}

fn write_frames(mut file: impl Write, trace: &str) {
    // Frame symbols help locate the fault. File paths, addresses and panic payloads stay out of the report.
    let frames = trace.lines().filter_map(|line| {
        let (index, symbol) = line.trim().split_once(": ")?;
        (!index.is_empty()
            && index.bytes().all(|c| c.is_ascii_digit())
            && !symbol.starts_with("0x")
            && symbol.len() <= 300
            && symbol
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b" _:<>,&*[](){}$.'-+=!#".contains(&c)))
        .then_some(symbol)
    });
    for symbol in frames.take(32) {
        let _ = writeln!(file, "  {symbol}");
    }
}

pub(super) struct CrashReport {
    session: CrashSession,
    log: String,
    copied: bool,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Choice {
    Keep,
    Discard,
}

impl CrashReport {
    pub(super) fn newest(root: &Path) -> Option<Self> {
        let mut sessions: Vec<_> = fs::read_dir(root)
            .ok()?
            .filter_map(|entry| {
                let entry = entry.ok()?;
                if !entry.file_type().ok()?.is_dir()
                    || !entry.file_name().to_str()?.starts_with(PREFIX)
                {
                    return None;
                }
                let dir = entry.path();
                let modified = dir.join(REPORT).metadata().ok()?.modified().ok()?;
                Some((modified, dir))
            })
            .collect();
        sessions.sort_unstable_by(|a, b| b.cmp(a));
        sessions.into_iter().find_map(|(_, dir)| {
            let session = CrashSession::open(dir).ok()?;
            session.lock.try_lock().ok()?;
            Self::read(session)
        })
    }

    fn await_exit(dir: PathBuf) -> Option<Self> {
        let session = CrashSession::open(dir).ok()?;
        // The desktop removes the report before releasing this lock on a normal exit.
        session.lock.lock().ok()?;
        Self::read(session)
    }

    fn read(session: CrashSession) -> Option<Self> {
        let mut log = String::new();
        File::open(session.dir.join(REPORT))
            .ok()?
            .take(MAX_LOG_BYTES)
            .read_to_string(&mut log)
            .ok()?;
        (!log.is_empty()).then_some(Self {
            session,
            log,
            copied: false,
        })
    }

    pub(super) fn discard(self) -> io::Result<()> {
        self.session.remove()
    }

    pub(super) fn show(&mut self, ctx: &Context) -> Option<Choice> {
        let response = egui::Modal::new(Id::new("desktop-crash-report")).show(ctx, |ui| {
            ui.set_width(560.0);
            self.contents(ui, 200.0)
        });
        response
            .inner
            .or_else(|| response.should_close().then_some(Choice::Keep))
    }

    fn contents(&mut self, ui: &mut Ui, log_height: f32) -> Option<Choice> {
        let palette = Palette::ui(ui);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 14.0;
            let (mark, _) = ui.allocate_exact_size(vec2(44.0, 44.0), egui::Sense::hover());
            let painter = ui.painter();
            painter.rect_filled(mark, 12, palette.warning_text.gamma_multiply(0.12));
            let center = mark.center();
            painter.line_segment(
                [center + vec2(0.0, -9.0), center + vec2(0.0, 1.0)],
                Stroke::new(2.4_f32, palette.warning_text),
            );
            painter.circle_filled(center + vec2(0.0, 7.0), 1.5, palette.warning_text);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.heading(
                    RichText::new("JacaPlan closed unexpectedly")
                        .size(24.0)
                        .strong(),
                );
                ui.weak("Review the log before pasting it into a GitHub issue.");
            });
        });

        ui.add_space(12.0);
        egui::Frame::new()
            .fill(palette.panel)
            .stroke(Stroke::new(1.0_f32, palette.line))
            .corner_radius(10)
            .inner_margin(egui::Margin::same(14))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Crash log").strong());
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if menu::command(ui, "Copy log", true).clicked() {
                            self.copy_log(ui.ctx());
                        }
                        if self.copied {
                            ui.label(RichText::new("Copied").color(palette.saved));
                        }
                    });
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt("crash-log")
                    .max_height(log_height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut self.log.as_str())
                                .font(egui::TextStyle::Monospace)
                                .frame(false)
                                .margin(egui::Margin::ZERO)
                                .desired_width(f32::INFINITY),
                        );
                    });
            });

        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            if let Some(url) = github_issue_url()
                && menu::primary(ui, "Copy log and open GitHub").clicked()
            {
                self.copy_log(ui.ctx());
                ui.ctx().open_url(OpenUrl::new_tab(url));
            }
            if menu::command(ui, "Remind me next time", true).clicked() {
                return Some(Choice::Keep);
            }
            menu::command(ui, "Discard crash log", true)
                .clicked()
                .then_some(Choice::Discard)
        })
        .inner
    }

    fn copy_log(&mut self, ctx: &Context) {
        ctx.copy_text(issue_log(&self.log));
        self.copied = true;
    }
}

pub(super) fn watch_session(name: &OsStr) -> eframe::Result {
    let mut components = Path::new(name).components();
    let Some(Component::Normal(name)) = components.next() else {
        return Ok(());
    };
    if components.next().is_some() || !name.to_str().is_some_and(|name| name.starts_with(PREFIX)) {
        return Ok(());
    }
    let Some(dir) = directory().map(|root| root.join(name)) else {
        return Ok(());
    };
    if !fs::symlink_metadata(&dir).is_ok_and(|meta| meta.file_type().is_dir()) {
        return Ok(());
    }
    let Some(report) = CrashReport::await_exit(dir) else {
        return Ok(());
    };
    let options = jacaplan::windowing::native_options(
        jacaplan::windowing::viewport([660.0, 510.0], [620.0, 420.0])
            .with_app_id("jacaplan-crash-reporter")
            .with_active(true)
            .with_always_on_top(),
    );
    eframe::run_native(
        "JacaPlan Crash Reporter",
        options,
        Box::new(move |cc| {
            crate::accessibility::install(&cc.egui_ctx);
            let theme = crate::local_data::directory()
                .map(|dir| crate::theme::choice::load(&dir.join("theme")))
                .unwrap_or_default();
            crate::theme::apply(&cc.egui_ctx, theme);
            Ok(Box::new(Reporter {
                report: Some(report),
                error: None,
                activation: Activation::Opening,
            }))
        }),
    )
}

struct Reporter {
    report: Option<CrashReport>,
    error: Option<String>,
    activation: Activation,
}

enum Activation {
    Opening,
    Raised,
    Normal,
}

impl Activation {
    fn update(&mut self, ctx: &Context) {
        match self {
            Self::Opening => {
                ctx.send_viewport_cmd(ViewportCommand::Focus);
                // Keep the reporter visible even when the window manager delays a focus request.
                *self = Self::Raised;
                ctx.request_repaint();
            }
            Self::Raised if ctx.input(|input| input.viewport().focused == Some(true)) => {
                ctx.send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::Normal));
                *self = Self::Normal;
            }
            _ => {}
        }
    }
}

impl eframe::App for Reporter {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.activation.update(ctx);
        let palette = Palette::current(ctx);
        let action = egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(palette.surface)
                    .inner_margin(egui::Margin::same(24)),
            )
            .show(ctx, |ui| {
                if let Some(report) = &mut self.report {
                    let log_height = (ui.available_height() - 200.0).max(120.0);
                    report.contents(ui, log_height)
                } else if let Some(error) = &self.error {
                    ui.heading("Could not discard the crash log");
                    ui.label(error);
                    menu::primary(ui, "Close").clicked().then_some(Choice::Keep)
                } else {
                    None
                }
            })
            .inner;
        if let Some(choice) = action {
            if let Some(report) = self.report.take()
                && choice == Choice::Discard
                && let Err(error) = report.discard()
            {
                self.error = Some(error.to_string());
                ctx.request_repaint();
            } else {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }
}

fn github_issue_url() -> Option<String> {
    let mut url = crate::about::issue_url()?;
    url.query_pairs_mut()
        .append_pair("title", "JacaPlan desktop crash")
        .append_pair(
            "body",
            "### What happened?\n\n\n### Crash log\n\nPaste the copied crash log here.",
        );
    Some(url.into())
}

fn issue_log(log: &str) -> String {
    format!("\x60\x60\x60text\n{}\n\x60\x60\x60", log.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn active_and_clean_sessions_do_not_trigger_a_crash_report() {
        let root = tempfile::tempdir().unwrap();
        let session = CrashSession::start(root.path()).unwrap();
        assert!(CrashReport::newest(root.path()).is_none());
        session.remove().unwrap();
        assert!(CrashReport::newest(root.path()).is_none());
    }

    #[test]
    fn interrupted_sessions_offer_one_report_at_a_time_until_discarded() {
        // A parallel test can fork while the lock is held. The child shares
        // that file description until exec closes it, even after our drop.
        fn after_release(root: &Path) -> CrashReport {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            loop {
                if let Some(report) = CrashReport::newest(root) {
                    return report;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "report remained locked"
                );
                thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        let root = tempfile::tempdir().unwrap();
        let session = CrashSession::start(root.path()).unwrap();
        drop(session);
        let report = after_release(root.path());
        assert!(report.log.contains("Normal shutdown was not recorded"));
        assert!(CrashReport::newest(root.path()).is_none());
        drop(report);
        after_release(root.path()).discard().unwrap();
        assert!(CrashReport::newest(root.path()).is_none());
    }

    #[test]
    fn reporter_waits_for_the_desktop_and_opens_only_after_an_abnormal_exit() {
        use std::{sync::mpsc, time::Duration};

        let root = tempfile::tempdir().unwrap();
        for crashed in [false, true] {
            let session = CrashSession::start(root.path()).unwrap();
            let dir = session.dir.clone();
            let (send, receive) = mpsc::channel();
            let reporter = thread::spawn(move || send.send(CrashReport::await_exit(dir)).unwrap());
            assert!(matches!(
                receive.recv_timeout(Duration::from_millis(50)),
                Err(mpsc::RecvTimeoutError::Timeout)
            ));
            if crashed {
                drop(session);
            } else {
                session.remove().unwrap();
            }
            let report = receive.recv_timeout(Duration::from_secs(5)).unwrap();
            reporter.join().unwrap();
            assert_eq!(report.is_some(), crashed);
            if let Some(report) = report {
                assert!(report.log.contains("Normal shutdown was not recorded"));
                report.discard().unwrap();
            }
        }
    }

    #[test]
    fn a_desktop_panic_adds_diagnostics_without_the_panic_payload() {
        const TEST_ROOT: &str = "JACAPLAN_CRASH_TEST_ROOT";
        if let Some(root) = std::env::var_os(TEST_ROOT) {
            let session = CrashSession::start(Path::new(&root)).unwrap();
            session.install_panic_hook();
            panic!("Private project content in a panic payload");
        }

        let root = tempfile::tempdir().unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "crash_report::tests::a_desktop_panic_adds_diagnostics_without_the_panic_payload",
            ])
            .env(TEST_ROOT, root.path())
            .output()
            .unwrap();
        assert!(!output.status.success());
        let report = CrashReport::newest(root.path()).unwrap();
        assert!(report.log.contains("Rust panic (UTC):"));
        assert!(report.log.contains("Source: crash_report.rs:"));
        assert!(!report.log.contains("Private project content"));
        assert!(!report.log.contains(&root.path().display().to_string()));
    }

    #[test]
    fn prompt_opens_a_github_draft_and_copies_the_log_only_after_the_user_clicks() {
        use crate::tests::frame;
        use egui::{Event, Modifiers, OutputCommand, PointerButton, Shape};

        let root = tempfile::tempdir().unwrap();
        drop(CrashSession::start(root.path()).unwrap());
        let mut app = crate::App::new();
        app.crash_report = CrashReport::newest(root.path());
        let ctx = Context::default();
        crate::configure(&ctx);
        frame(&mut app, &ctx, vec![]);
        let initial = frame(&mut app, &ctx, vec![]);
        assert!(initial.platform_output.commands.is_empty());

        let pos = initial
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(text) if text.galley.job.text == "Copy log and open GitHub" => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .expect("the crash prompt offers a GitHub draft");
        let button = |pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        frame(&mut app, &ctx, vec![Event::PointerMoved(pos), button(true)]);
        let output = frame(&mut app, &ctx, vec![button(false)]);
        assert!(output.platform_output.commands.iter().any(|command| {
            matches!(command, OutputCommand::CopyText(text) if text.contains("Normal shutdown was not recorded"))
        }));
        assert!(output.platform_output.commands.iter().any(|command| {
            matches!(command, OutputCommand::OpenUrl(open) if open.url == github_issue_url().unwrap() && !open.url.contains("Normal+shutdown"))
        }));
    }

    #[test]
    fn reporter_requests_focus_then_releases_its_topmost_position() {
        let ctx = Context::default();
        let mut activation = Activation::Opening;
        let mut render = |focused| {
            let mut input = egui::RawInput::default();
            input
                .viewports
                .get_mut(&egui::ViewportId::ROOT)
                .unwrap()
                .focused = Some(focused);
            ctx.run(input, |ctx| activation.update(ctx))
                .viewport_output
                .remove(&egui::ViewportId::ROOT)
                .unwrap()
                .commands
        };
        assert!(matches!(render(false).as_slice(), [ViewportCommand::Focus]));
        assert!(render(false).is_empty());
        assert!(matches!(
            render(true).as_slice(),
            [ViewportCommand::WindowLevel(WindowLevel::Normal)]
        ));
        assert!(render(false).is_empty());
    }

    #[test]
    fn stack_diagnostics_keep_symbols_and_remove_machine_paths() {
        let mut log = Vec::new();
        write_frames(
            &mut log,
            "  1: jacaplan::board::draw\n       at C:\\private\\src\\board.rs:42\n  2: 0x1234 - /private/lib\n",
        );
        assert_eq!(String::from_utf8(log).unwrap(), "  jacaplan::board::draw\n");
        assert_eq!(source_name(r"D:\private\src\board.rs"), Some("board.rs"));
    }
}
