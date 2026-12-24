//! Graceful termination of the Linux plan editor.
use crate::App;
use async_signal::Signals;
use eframe::egui::{Context, ViewportCommand, ViewportId};
use futures_lite::{StreamExt, future};
use std::sync::mpsc::{self, Receiver};

#[derive(Default)]
pub(super) enum Shutdown {
    #[default]
    Inactive,
    Listening(Receiver<()>),
    Closing,
}

impl Shutdown {
    pub(super) fn watch(mut signals: Signals, ctx: &Context) -> std::io::Result<Self> {
        // async-signal handles the signal-safe wakeup. Only the UI thread
        // touches the plan or writes its recovery journal.
        let (send, requests) = mpsc::sync_channel(1);
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name("desktop-termination".into())
            .spawn(move || {
                while let Some(Ok(_)) = future::block_on(signals.next()) {
                    if send.send(()).is_err() {
                        break;
                    }
                    ctx.request_repaint_of(ViewportId::ROOT);
                }
            })?;
        Ok(Self::Listening(requests))
    }
}

impl App {
    pub(super) fn handle_termination(&mut self, ctx: &Context) -> bool {
        match &self.shutdown {
            // eframe delivers the Close request on the next frame. Do not
            // run the ordinary discard path or edit the plan again on it.
            Shutdown::Closing => return true,
            Shutdown::Listening(requests) if requests.try_recv().is_ok() => {}
            _ => return false,
        }
        if self.close_allowed {
            return false;
        }
        // Linked and shared projects have their own save/close guards.
        // Never export a shared workspace to a local recovery journal.
        if self.workspace.is_some()
            || self.shared_master.is_some()
            || self
                .master
                .as_ref()
                .is_some_and(|master| master.has_unsaved_changes())
        {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return false;
        }
        match self.checkpoint_for_shutdown() {
            Ok(()) => {
                self.shutdown = Shutdown::Closing;
                ctx.send_viewport_cmd(ViewportCommand::Close);
                true
            }
            Err(error) => {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.error = Some(format!(
                    "JacaPlan stayed open to protect your changes. {error:#}"
                ));
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Column, TaskId, configure,
        recovery::Recovery,
        tests::{click_label, example_app, frame},
    };
    use eframe::egui::{self, Event};
    use std::{fs, path::PathBuf, process::Command, time::Duration};

    fn request(app: &mut App, ctx: &Context) -> Vec<ViewportCommand> {
        let (send, requests) = mpsc::channel();
        app.shutdown = Shutdown::Listening(requests);
        send.send(()).unwrap();
        frame(app, ctx, vec![]).viewport_output[&ViewportId::ROOT]
            .commands
            .clone()
    }

    fn close_frame(app: &mut App, ctx: &Context) -> Vec<ViewportCommand> {
        let mut input = egui::RawInput::default();
        input
            .viewports
            .get_mut(&ViewportId::ROOT)
            .unwrap()
            .events
            .push(egui::ViewportEvent::Close);
        eframe::App::raw_input_hook(app, ctx, &mut input);
        ctx.run(input, |ctx| app.draw(ctx, None)).viewport_output[&ViewportId::ROOT]
            .commands
            .clone()
    }

    fn checkpoint(storage: &std::path::Path) -> jacaplan_formats::RecoveryCopy {
        let dir = fs::read_dir(storage)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        jacaplan_formats::open_recovery(&dir.join("checkpoint.json")).unwrap()
    }

    #[test]
    fn sigterm_wakes_the_editor_and_recovers_the_last_edit_on_restart() {
        // Keep the process-wide signal handler and real SIGTERM out of the test runner.
        const TEST_ROOT: &str = "JACAPLAN_TERMINATION_TEST_ROOT";
        let ctx = Context::default();
        configure(&ctx);
        if let Some(root) = std::env::var_os(TEST_ROOT) {
            let root = PathBuf::from(root);
            let mut app = App::new();
            app.open(root.join("source.jplan"));
            app.recovery = Some(Recovery::new(root.join("recovery")));
            app.add(false);
            app.sync_recovery(&ctx);
            app.edit.as_mut().unwrap().text = "Last edit before termination".into();

            let signals = Signals::new([async_signal::Signal::Term]).unwrap();
            // egui coalesces repaints until the initial frames have settled.
            for _ in 0..3 {
                let _ = ctx.run(egui::RawInput::default(), |_| {});
            }
            let (wake, repaint) = mpsc::channel();
            ctx.set_request_repaint_callback(move |request| {
                let _ = wake.send(request.viewport_id);
            });
            app.shutdown = Shutdown::watch(signals, &ctx).unwrap();
            assert!(
                Command::new("kill")
                    .args(["-TERM", &std::process::id().to_string()])
                    .status()
                    .unwrap()
                    .success()
            );
            assert_eq!(
                repaint.recv_timeout(Duration::from_secs(5)).unwrap(),
                ViewportId::ROOT
            );
            let output = frame(&mut app, &ctx, vec![]);
            assert!(
                output.viewport_output[&ViewportId::ROOT]
                    .commands
                    .contains(&ViewportCommand::Close)
            );
            assert!(!close_frame(&mut app, &ctx).contains(&ViewportCommand::CancelClose));
            assert!(app.pending.is_none());
            return;
        }

        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source.jplan");
        fs::write(&source, crate::tests::SAMPLE).unwrap();
        let result = Command::new(std::env::current_exe().unwrap())
            .env(TEST_ROOT, root.path())
            .args([
                "--exact",
                "shutdown::tests::sigterm_wakes_the_editor_and_recovers_the_last_edit_on_restart",
            ])
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stdout)
        );

        let mut app = App::new();
        app.recovery = Some(Recovery::new(root.path().join("recovery")));
        app.offer_recovery(false);
        for _ in 0..5 {
            frame(&mut app, &ctx, vec![]);
        }
        click_label(&mut app, &ctx, "Recover");
        assert!(app.dirty() && app.path.is_none());
        assert_eq!(app.recovery_source.as_ref(), Some(&source));
        assert!(
            app.session
                .plan()
                .tasks
                .iter()
                .any(|task| task.name == "Last edit before termination")
        );
        assert_eq!(fs::read(source).unwrap(), crate::tests::SAMPLE);
    }

    #[test]
    fn clean_shutdown_leaves_no_recovery_offer() {
        let root = tempfile::tempdir().unwrap();
        let mut app = example_app();
        let ctx = Context::default();
        app.recovery = Some(Recovery::new(root.path().join("recovery")));
        assert!(request(&mut app, &ctx).contains(&ViewportCommand::Close));
        assert!(!root.path().join("recovery").exists());
    }

    #[test]
    fn unsaved_task_comment_survives_without_changing_the_open_plan() {
        let root = tempfile::tempdir().unwrap();
        let storage = root.path().join("recovery");
        let mut app = example_app();
        app.recovery = Some(Recovery::new(storage.clone()));
        let ctx = Context::default();
        configure(&ctx);
        let id = TaskId(2);
        app.open_task_information(id, &ctx);
        for _ in 0..6 {
            frame(&mut app, &ctx, vec![]);
        }
        click_label(&mut app, &ctx, "Type a comment");
        frame(&mut app, &ctx, vec![Event::Text("Pending comment".into())]);
        ctx.set_embed_viewports(false);
        assert!(request(&mut app, &ctx).contains(&ViewportCommand::Close));
        assert!(!close_frame(&mut app, &ctx).contains(&ViewportCommand::CancelClose));
        assert!(!app.session.plan().comments.contains_key(&id));
        let copy = checkpoint(&storage);
        assert_eq!(copy.plan.comments[&id].text, "Pending comment");
        assert!(copy.source.is_none());
    }

    #[test]
    fn failed_checkpoint_keeps_the_editor_open_for_retry() {
        let root = tempfile::tempdir().unwrap();
        let storage = root.path().join("recovery");
        fs::write(&storage, b"blocked").unwrap();
        let mut app = example_app();
        let ctx = Context::default();
        configure(&ctx);
        app.recovery = Some(Recovery::new(storage.clone()));
        app.add(false);
        let commands = request(&mut app, &ctx);
        assert!(commands.contains(&ViewportCommand::CancelClose));
        assert!(!commands.contains(&ViewportCommand::Close));
        assert!(app.error.is_some() && app.dirty());
        fs::remove_file(&storage).unwrap();
        assert!(request(&mut app, &ctx).contains(&ViewportCommand::Close));
        assert!(storage.is_dir());
    }

    #[test]
    fn invalid_cell_keeps_editor_open_with_valid_plan_checkpointed() {
        let root = tempfile::tempdir().unwrap();
        let mut app = example_app();
        let ctx = Context::default();
        configure(&ctx);
        let storage = root.path().join("recovery");
        app.recovery = Some(Recovery::new(storage.clone()));
        app.add(false);
        assert!(app.start_edit(TaskId(2), Column::Duration));
        app.edit.as_mut().unwrap().text = "incomplete".into();
        let commands = request(&mut app, &ctx);
        assert!(commands.contains(&ViewportCommand::CancelClose));
        assert_eq!(app.edit.as_ref().unwrap().text, "incomplete");
        let copy = checkpoint(&storage);
        assert_eq!(&copy.plan, app.session.plan());
    }

    #[test]
    fn shared_drafts_use_the_existing_close_guard_without_a_local_copy() {
        let root = tempfile::tempdir().unwrap();
        let storage = root.path().join("recovery");
        let mut app = example_app();
        let ctx = Context::default();
        configure(&ctx);
        app.recovery = Some(Recovery::new(storage.clone()));
        assert!(app.open_workspace(
            &ctx,
            crate::EditorConnection {
                server: crate::server_client::Server::offline_test(),
                project: "1".into(),
            },
            crate::EditorSnapshot {
                access: crate::ProjectAccess::OWNER,
                revision: 1,
                plan: app.session.plan().clone(),
            },
        ));
        app.workspace.as_mut().unwrap().defer_test_heartbeat();
        assert!(app.start_edit(TaskId(2), Column::Name));
        app.edit.as_mut().unwrap().text = "Unpublished draft".into();
        assert!(request(&mut app, &ctx).contains(&ViewportCommand::Close));
        assert!(close_frame(&mut app, &ctx).contains(&ViewportCommand::CancelClose));
        assert!(!storage.exists());
    }
}
