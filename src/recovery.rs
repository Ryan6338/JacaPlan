use crate::App;
use anyhow::{Context, Result, ensure};
use eframe::egui::{self, Id, RichText};
use jacaplan_core::Plan;
use jacaplan_formats::{RecoveryCopy, open_recovery, save_recovery};
use std::{
    fs::{self, File, OpenOptions},
    io::ErrorKind,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const COPY: &str = "checkpoint.json";
/// Least time between checkpoints. A crash loses at most this much editing.
const CHECKPOINT_INTERVAL: Duration = Duration::from_secs(2);
/// Wait after a failed checkpoint, such as on a full disk, before trying again.
const RETRY_INTERVAL: Duration = Duration::from_secs(5);
const LOCK: &str = "session.lock";

pub(super) struct Recovery {
    root: PathBuf,
    journal: Option<Journal>,
    offers: Option<Vec<Offer>>,
    delete_pending: Option<PathBuf>,
}

struct Journal {
    dir: PathBuf,
    lock: Option<File>,
    last_plan: Option<Plan>,
    last_source: Option<PathBuf>,
    next_write: Option<Instant>,
}

struct Offer {
    dir: PathBuf,
    name: String,
    source: Option<PathBuf>,
    modified: SystemTime,
}

impl Journal {
    fn lock(dir: &Path) -> Result<File> {
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join(LOCK))?;
        lock.try_lock()
            .context("This recovery copy is already open")?;
        Ok(lock)
    }

    fn clear(&mut self) -> Result<()> {
        match fs::remove_file(self.dir.join(COPY)) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
        self.last_plan = None;
        self.last_source = None;
        Ok(())
    }
}

impl Drop for Journal {
    fn drop(&mut self) {
        if !self.dir.join(COPY).exists() {
            drop(self.lock.take());
            let _ = fs::remove_file(self.dir.join(LOCK));
            let _ = fs::remove_dir(&self.dir);
        }
    }
}

pub(super) use crate::local_data::directory as local_data_dir;

impl Recovery {
    pub(super) fn showing(&self) -> bool {
        self.offers.is_some()
    }

    pub(super) fn local() -> Option<Self> {
        Some(Self::new(local_data_dir()?.join("recovery")))
    }

    pub(super) fn new(root: PathBuf) -> Self {
        Self {
            root,
            journal: None,
            offers: None,
            delete_pending: None,
        }
    }

    fn create_journal(&self) -> Result<Journal> {
        fs::create_dir_all(&self.root)?;
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        for attempt in 0..100 {
            let dir = self
                .root
                .join(format!("session-{}-{stamp}-{attempt}", std::process::id()));
            match fs::create_dir(&dir) {
                Ok(()) => {
                    return Ok(Journal {
                        lock: Some(Journal::lock(&dir)?),
                        dir,
                        last_plan: None,
                        last_source: None,
                        next_write: None,
                    });
                }
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error.into()),
            }
        }
        anyhow::bail!("Could not create a recovery session")
    }

    /// Checkpoints `plan` when it changed. `Ok(Some(wait))` means a change is
    /// waiting for the next checkpoint: call again after `wait`.
    fn sync(
        &mut self,
        plan: &Plan,
        source: Option<&Path>,
        dirty: bool,
    ) -> Result<Option<Duration>> {
        if !dirty {
            return self.clear().map(|()| None);
        }
        if self.journal.is_none() {
            self.journal = Some(self.create_journal()?);
        }
        let journal = self.journal.as_mut().unwrap();
        if journal.last_plan.as_ref() == Some(plan) && journal.last_source.as_deref() == source {
            return Ok(None);
        }
        // Writing and syncing the whole plan on every edit stalls the UI on slow disks.
        let now = Instant::now();
        if let Some(wait) = journal
            .next_write
            .map(|at| at.saturating_duration_since(now))
            && !wait.is_zero()
        {
            return Ok(Some(wait));
        }
        if let Err(error) = save_recovery(&journal.dir.join(COPY), plan, source) {
            journal.next_write = Some(now + RETRY_INTERVAL);
            return Err(error);
        }
        journal.next_write = Some(now + CHECKPOINT_INTERVAL);
        journal.last_plan = Some(plan.clone());
        journal.last_source = source.map(Path::to_owned);
        Ok(None)
    }

    pub(super) fn clear(&mut self) -> Result<()> {
        if let Some(journal) = &mut self.journal
            && journal.last_plan.is_some()
        {
            journal.clear()?;
        }
        Ok(())
    }

    fn scan(&mut self) -> Result<Vec<Offer>> {
        let entries = match fs::read_dir(&self.root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut offers = Vec::new();
        for entry in entries.flatten() {
            let dir = entry.path();
            if !entry.file_type().is_ok_and(|ty| ty.is_dir())
                || !entry.file_name().to_string_lossy().starts_with("session-")
                || self
                    .journal
                    .as_ref()
                    .is_some_and(|journal| journal.dir == dir)
            {
                continue;
            }
            let path = dir.join(COPY);
            let Ok(modified) = path.metadata().and_then(|meta| meta.modified()) else {
                continue;
            };
            let Ok(_lock) = Journal::lock(&dir) else {
                continue;
            };
            if let Ok(copy) = open_recovery(&path) {
                offers.push(Offer {
                    dir,
                    name: copy.plan.name,
                    source: copy.source,
                    modified,
                });
            }
        }
        offers.sort_by_key(|offer| std::cmp::Reverse(offer.modified));
        Ok(offers)
    }

    fn delete_copy(&self, dir: PathBuf) -> Result<()> {
        ensure!(
            dir.parent() == Some(self.root.as_path()),
            "Invalid recovery location"
        );
        let lock = Journal::lock(&dir)?;
        Journal {
            dir,
            lock: Some(lock),
            last_plan: None,
            last_source: None,
            next_write: None,
        }
        .clear()
    }

    fn adopt(&mut self, dir: PathBuf) -> Result<RecoveryCopy> {
        ensure!(
            dir.parent() == Some(self.root.as_path()),
            "Invalid recovery location"
        );
        let lock = Journal::lock(&dir)?;
        let copy = open_recovery(&dir.join(COPY))?;
        self.clear()?;
        self.journal = Some(Journal {
            dir,
            lock: Some(lock),
            last_plan: Some(copy.plan.clone()),
            last_source: copy.source.clone(),
            next_write: None,
        });
        Ok(copy)
    }
}

impl App {
    pub(super) fn offer_recovery(&mut self, show_empty: bool) {
        if let Some(recovery) = &mut self.recovery {
            match recovery.scan() {
                Ok(offers) if show_empty || !offers.is_empty() => recovery.offers = Some(offers),
                Ok(_) => {}
                Err(error) => {
                    self.status = Some(format!("Could not check for recovery copies. {error:#}"))
                }
            }
        }
    }

    pub(super) fn show_recovery(&mut self, ctx: &egui::Context) -> bool {
        let Some(recovery) = &mut self.recovery else {
            return false;
        };
        let Some(offers) = &recovery.offers else {
            return false;
        };
        if let Some(dir) = &recovery.delete_pending {
            let offer = offers.iter().find(|offer| &offer.dir == dir).unwrap();
            let modal = egui::Modal::new(Id::new("recover-plan")).show(ctx, |ui| {
                ui.set_width(490.0);
                ui.heading("Delete recovery copy?");
                ui.label(format!(
                    "Permanently delete the unsaved changes to “{}”?",
                    offer.name
                ));
                if offer.source.is_some() {
                    ui.label("The last saved file stays available.");
                }
                ui.horizontal(|ui| {
                    let delete = ui.button("Delete recovery copy").clicked();
                    let cancel = ui.button("Cancel").clicked();
                    (delete, cancel)
                })
                .inner
            });
            if modal.inner.0 {
                let dir = recovery.delete_pending.take().unwrap();
                match recovery.delete_copy(dir.clone()) {
                    Ok(()) => {
                        if let Some(offers) = &mut recovery.offers {
                            offers.retain(|offer| offer.dir != dir);
                        }
                    }
                    Err(error) => {
                        self.error = Some(format!("Could not delete this recovery copy. {error:#}"))
                    }
                }
            } else if modal.inner.1 || modal.should_close() {
                recovery.delete_pending = None;
            }
            return true;
        }
        let mut selected = None;
        let mut delete = None;
        let modal = egui::Modal::new(Id::new("recover-plan")).show(ctx, |ui| {
            ui.set_width(490.0);
            ui.heading("Recover an unsaved plan");
            if offers.is_empty() {
                ui.label("There are no recoverable plans.");
            } else {
                ui.label("Recover a plan as an unsaved copy. The last saved file stays available.");
                egui::ScrollArea::vertical()
                    .max_height(320.0)
                    .show(ui, |ui| {
                        for offer in offers {
                            ui.separator();
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(&offer.name).strong());
                                if ui.button("Recover").clicked() {
                                    selected = Some(offer.dir.clone());
                                }
                                if ui.button("Delete").clicked() {
                                    delete = Some(offer.dir.clone());
                                }
                            });
                            let modified = chrono::DateTime::<chrono::Local>::from(offer.modified);
                            let source = offer.source.as_ref().map_or_else(
                                || "Untitled file".into(),
                                |path| path.display().to_string(),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "{source}  ·  {}",
                                    crate::locale::get().date_time(modified.naive_local())
                                ))
                                .weak(),
                            );
                        }
                    });
            }
            ui.button(if offers.is_empty() {
                "Close"
            } else {
                "Keep for later"
            })
            .clicked()
        });
        if let Some(dir) = selected {
            recovery.offers = None;
            match recovery.adopt(dir) {
                Ok(copy) => {
                    self.load(copy.plan, None);
                    self.recovered = true;
                    self.recovery_source = copy.source;
                    self.status = Some("Recovered plan. Save it to choose a destination.".into());
                }
                Err(error) => self.error = Some(format!("Could not recover this plan. {error:#}")),
            }
        } else if let Some(dir) = delete {
            recovery.delete_pending = Some(dir);
        } else if modal.inner || modal.should_close() {
            recovery.offers = None;
        }
        true
    }

    pub(super) fn sync_recovery(&mut self, ctx: &egui::Context) {
        if self.workspace.is_some() {
            return;
        }
        let dirty = self.recovered || self.session.plan() != &self.saved;
        let source = self.path.as_deref().or(self.recovery_source.as_deref());
        let Some(recovery) = &mut self.recovery else {
            return;
        };
        match recovery.sync(self.session.plan(), source, dirty && !self.close_allowed) {
            Ok(None) => {}
            Ok(Some(wait)) => ctx.request_repaint_after(wait),
            Err(error) => {
                self.status = Some(format!("Could not update crash recovery. {error:#}"));
                ctx.request_repaint_after(RETRY_INTERVAL);
            }
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn checkpoint_for_shutdown(&mut self) -> Result<()> {
        let finished = self.finish_edit();
        let task = self.task_recovery_command();
        let report = self.report_recovery_command();
        let mut draft = None;
        let mut apply = |command: Result<Option<jacaplan_core::Command>>| -> Result<()> {
            if let Some(command) = command? {
                draft
                    .get_or_insert_with(|| self.session.draft())
                    .execute(command)?;
            }
            Ok(())
        };
        let task = apply(task);
        let report = apply(report);
        // Even when an incomplete input prevents closing, checkpoint every
        // valid change in case the system subsequently forces the app to exit.
        let plan = draft
            .as_ref()
            .map_or(self.session.plan(), |draft| draft.session().plan());
        let dirty = self.recovered || plan != &self.saved;
        if let Some(recovery) = &mut self.recovery {
            // The normal checkpoint interval and error backoff cannot defer
            // the last write. sync still skips already durable snapshots.
            if let Some(journal) = &mut recovery.journal {
                journal.next_write = None;
            }
            let source = self.path.as_deref().or(self.recovery_source.as_deref());
            recovery
                .sync(plan, source, dirty)
                .context("Could not save the recovery copy")?;
        } else {
            ensure!(!dirty, "The recovery folder is unavailable.");
        }
        ensure!(finished, "Finish the current cell edit before closing.");
        task?;
        report?;
        Ok(())
    }

    #[cfg(target_os = "linux")]
    fn task_recovery_command(&self) -> Result<Option<jacaplan_core::Command>> {
        let Some(info) = self.task_information.as_ref().filter(|info| info.dirty()) else {
            return Ok(None);
        };
        let row = self
            .session
            .plan()
            .index(info.id)
            .context("The edited task was removed.")?;
        info.command(self, row, true).map_err(anyhow::Error::msg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{configure, tests::frame};

    #[test]
    fn checkpoints_are_spaced_out_and_failures_back_off() {
        let root = tempfile::tempdir().unwrap();
        let mut recovery = Recovery::new(root.path().join("recovery"));
        let mut plan = App::new().session.plan().clone();
        assert_eq!(recovery.sync(&plan, None, true).unwrap(), None);
        let copy = || {
            let dir = &recovery_dir(root.path());
            open_recovery(&dir.join(COPY)).unwrap().plan.name
        };
        let first = plan.name.clone();

        plan.name = "Second edit".into();
        let wait = recovery.sync(&plan, None, true).unwrap().unwrap();
        assert!(wait <= CHECKPOINT_INTERVAL);
        assert_eq!(copy(), first, "an edit right after a checkpoint waits");

        let journal = recovery.journal.as_mut().unwrap();
        journal.next_write = Some(Instant::now());
        assert_eq!(recovery.sync(&plan, None, true).unwrap(), None);
        assert_eq!(copy(), "Second edit");

        // A failed write is not retried on every frame.
        let journal = recovery.journal.as_mut().unwrap();
        journal.next_write = None;
        let dir = journal.dir.clone();
        fs::remove_dir_all(&dir).unwrap();
        plan.name = "Third edit".into();
        assert!(recovery.sync(&plan, None, true).is_err());
        let wait = recovery.sync(&plan, None, true).unwrap().unwrap();
        assert!(wait > CHECKPOINT_INTERVAL && wait <= RETRY_INTERVAL);
    }

    fn recovery_dir(root: &Path) -> PathBuf {
        fs::read_dir(root.join("recovery"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path()
    }

    #[test]
    fn startup_recovery_deletes_only_the_confirmed_copy() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("saved.jplan");
        let original = App::new().session.plan().clone();
        jacaplan_formats::save_native(&source, &original).unwrap();
        let mut edited = original.clone();
        edited.name = "Draft to delete".into();
        let storage = root.path().join("recovery");
        for source in [Some(source.as_path()), None] {
            let mut writer = Recovery::new(storage.clone());
            writer.sync(&edited, source, true).unwrap();
        }

        let mut app = App::new();
        app.recovery = Some(Recovery::new(storage.clone()));
        app.offer_recovery(false);
        let ctx = egui::Context::default();
        configure(&ctx);
        for _ in 0..6 {
            frame(&mut app, &ctx, vec![]);
        }
        let click = crate::tests::click_label;
        click(&mut app, &ctx, "Delete");
        click(&mut app, &ctx, "Cancel");
        let mut reader = Recovery::new(storage);
        assert_eq!(reader.scan().unwrap().len(), 2);

        let recovery = app.recovery.as_ref().unwrap();
        let offers = recovery.offers.as_ref().unwrap();
        let named_index = offers
            .iter()
            .position(|offer| offer.source.is_some())
            .unwrap();
        crate::tests::click_label_at(&mut app, &ctx, "Delete", named_index);
        click(&mut app, &ctx, "Delete recovery copy");

        let remaining = reader.scan().unwrap();
        assert_eq!(remaining.len(), 1);
        assert!(remaining[0].source.is_none());
        assert_eq!(jacaplan_formats::open_native(&source).unwrap(), original);
    }

    #[test]
    fn recovery_keeps_named_and_untitled_committed_plans_and_protects_saved_files() {
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "jacaplan-recovery-test-{}-{stamp}",
            std::process::id()
        ));
        fs::create_dir(&root).unwrap();
        let source = root.join("saved.jplan");
        let original = App::new().session.plan().clone();
        jacaplan_formats::save_native(&source, &original).unwrap();
        let mut named = original.clone();
        named.name = "Edited named plan".into();
        let mut untitled = original.clone();
        untitled.name = "Edited untitled plan".into();
        let storage = root.join("recovery");
        let mut window = Recovery::new(storage.clone());
        let mut other = Recovery::new(storage.clone());
        window.sync(&named, Some(&source), true).unwrap();
        assert!(
            other.scan().unwrap().is_empty(),
            "an open window holds its own lock"
        );
        drop(window);
        {
            let mut window = Recovery::new(storage.clone());
            window.sync(&untitled, None, true).unwrap();
        }
        let offers = other.scan().unwrap();
        assert_eq!(offers.len(), 2);
        let untitled_dir = offers
            .iter()
            .find(|offer| offer.source.is_none())
            .unwrap()
            .dir
            .clone();

        let mut app = App::new();
        app.recovery = Some(other);
        app.offer_recovery(false);
        let ctx = egui::Context::default();
        configure(&ctx);
        let mut output = frame(&mut app, &ctx, vec![]);
        for _ in 0..6 {
            output = frame(&mut app, &ctx, vec![]);
        }
        assert!(
            output
                .shapes
                .iter()
                .any(|item| matches!(&item.shape, egui::Shape::Text(shape)
            if shape.galley.job.text == "Recover an unsaved plan"))
        );

        let centers = |label: &str| {
            output
                .shapes
                .iter()
                .filter_map(|item| match &item.shape {
                    egui::Shape::Text(shape) if shape.galley.job.text == label => {
                        Some(shape.pos + shape.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let row = centers("Edited named plan")[0];
        let pos = centers("Recover")
            .into_iter()
            .min_by(|a, b| (a.y - row.y).abs().total_cmp(&(b.y - row.y).abs()))
            .unwrap();
        let pointer = |pressed| egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: egui::Modifiers::NONE,
        };
        frame(
            &mut app,
            &ctx,
            vec![egui::Event::PointerMoved(pos), pointer(true)],
        );
        frame(&mut app, &ctx, vec![pointer(false)]);
        assert_eq!(app.session.plan(), &named);
        assert_eq!(app.recovery_source.as_ref(), Some(&source));
        assert!(app.dirty() && app.path.is_none());
        assert_eq!(jacaplan_formats::open_native(&source).unwrap(), original);
        app.recovered = false;
        frame(&mut app, &ctx, vec![]);
        let mut recovered = Recovery::new(storage.clone());
        assert_eq!(recovered.scan().unwrap().len(), 1);
        let copy = recovered.adopt(untitled_dir).unwrap();
        assert_eq!(copy.plan, untitled);
        assert!(copy.source.is_none());
        recovered.clear().unwrap();
        assert!(recovered.scan().unwrap().is_empty());
        drop(recovered);
        drop(app);
        fs::remove_dir_all(root).unwrap();
    }
}
