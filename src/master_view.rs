mod edits;
mod grid;
pub(super) mod hosted;
mod hosted_dependencies;
mod hosted_pool;

use crate::{App, Switch, file_dialog, menu, theme::Palette, with_extension};
use chrono::{NaiveDate, NaiveDateTime};
use edits::SourceEdits;
use eframe::egui::{self, Context, Key, Modifiers, RichText, Ui};
use grid::{Cell, GridAccess, TaskGrid};
use jacaplan_core::{
    Dependency, Link, ResourceId, TaskId, Timing,
    master::{
        ExternalLink, ExternalLinkStatus, LinkedNetwork, PoolLeveling, PoolPrecedence, PoolScope,
        ProjectPath, TaskRef,
    },
};
use jacaplan_formats::{
    NATIVE_EXTENSION,
    master::{self, EXTENSION, LinkedSource, MasterFile, MasterView},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Projects,
    Links,
    Pool,
    Network,
}

pub(super) struct MasterEditor {
    file: MasterFile,
    saved: MasterFile,
    path: Option<PathBuf>,
    revision: Option<String>,
    view: MasterView,
    page: Page,
    selected: Option<ProjectPath>,
    collapsed: BTreeSet<ProjectPath>,
    parent: Option<Box<MasterEditor>>,
    inherited_pool: Option<PathBuf>,
    inherited_priority: u16,
    read_only: bool,
    grid: TaskGrid,
    edits: SourceEdits,
    blocked_source: Option<PathBuf>,
    recently_saved: BTreeSet<PathBuf>,
    predecessor: Option<TaskRef>,
    successor: Option<TaskRef>,
    dependency: String,
    feedback: Option<String>,
    pool_leveling: LevelingControls,
    network: crate::network::Network,
    network_data: Option<(ProjectPath, LinkedNetwork)>,
    network_selected: Option<TaskId>,
}

impl MasterEditor {
    pub(super) fn project_name(&self) -> &str {
        &self.file.name
    }
}

struct LevelingControls {
    options: PoolLeveling,
    from: String,
    through: String,
}

impl LevelingControls {
    fn new(saved: Option<&PoolLeveling>) -> Self {
        let options = saved.cloned().unwrap_or_default();
        let input = |date: Option<NaiveDate>| date.map(|date| date.to_string()).unwrap_or_default();
        Self {
            from: input(options.from),
            through: input(options.through),
            options,
        }
    }

    fn parse(&self) -> Result<PoolLeveling, &'static str> {
        let date = |input: &str| {
            crate::locale::project_date(input).ok_or("Enter a date such as 25 Jan or YYYY-MM-DD.")
        };
        let options = PoolLeveling {
            from: (!self.from.trim().is_empty())
                .then(|| date(self.from.trim()))
                .transpose()?,
            through: (!self.through.trim().is_empty())
                .then(|| date(self.through.trim()))
                .transpose()?,
            ..self.options.clone()
        };
        options
            .valid()
            .then_some(options)
            .ok_or("The leveling start must be on or before the end.")
    }
}

enum Action {
    Back,
    Parent,
    OpenMaster(PathBuf, Option<PathBuf>, bool, u16),
    OpenSource(PathBuf, Option<TaskId>),
}

impl MasterEditor {
    fn new(
        file: MasterFile,
        location: Option<(PathBuf, String)>,
        inherited_pool: Option<PathBuf>,
        read_only: bool,
        inherited_priority: u16,
    ) -> Self {
        let (path, revision) = location.unzip();
        let mut editor = Self {
            saved: file.clone(),
            pool_leveling: LevelingControls::new(file.pool_leveling.as_ref()),
            file,
            path,
            revision,
            view: MasterView::default(),
            page: Page::Projects,
            selected: None,
            collapsed: BTreeSet::new(),
            parent: None,
            inherited_pool,
            inherited_priority,
            read_only,
            grid: TaskGrid::default(),
            edits: SourceEdits::default(),
            blocked_source: None,
            recently_saved: BTreeSet::new(),
            predecessor: None,
            successor: None,
            dependency: String::new(),
            feedback: None,
            network: Default::default(),
            network_data: None,
            network_selected: None,
        };
        editor.refresh();
        editor
    }

    fn load(
        path: PathBuf,
        inherited_pool: Option<PathBuf>,
        read_only: bool,
        inherited_priority: u16,
    ) -> anyhow::Result<Self> {
        let path = path.canonicalize()?;
        let (file, revision) = master::open(&path)?;
        Ok(Self::new(
            file,
            Some((path, revision)),
            inherited_pool,
            read_only,
            inherited_priority,
        ))
    }

    fn manifest_dirty(&self) -> bool {
        self.file != self.saved
    }

    fn dirty(&self) -> bool {
        self.manifest_dirty()
            || self.grid.dirty()
            || (self.parent.is_none() && self.edits.dirty())
            || self
                .view
                .projects
                .values()
                .any(|source| self.edits.dirty_at(&source.path))
    }

    pub(super) fn has_unsaved_changes(&self) -> bool {
        self.edits.dirty()
            || std::iter::successors(Some(self), |editor| editor.parent.as_deref())
                .any(|editor| editor.manifest_dirty() || editor.grid.dirty())
    }

    fn location(&self) -> &Path {
        self.path
            .as_deref()
            .unwrap_or_else(|| Path::new("Master.jmaster"))
    }

    fn refresh(&mut self) {
        let overlays = self.edits.overlays();
        let mut file = self.file.clone();
        if file.pool.is_none() {
            file.pool.clone_from(&self.inherited_pool);
        }
        self.view = MasterView::refresh_in_branch(
            self.location(),
            &file,
            &overlays,
            self.read_only,
            self.inherited_priority,
        );
        self.network_data = None;
        self.network.invalidate();
        if self
            .selected
            .as_ref()
            .is_none_or(|id| !self.view.entries.iter().any(|entry| entry.project == *id))
        {
            self.selected = self.view.entries.first().map(|entry| entry.project.clone());
            self.grid = TaskGrid::default();
        }
        for endpoint in [&mut self.predecessor, &mut self.successor] {
            if endpoint.as_ref().is_some_and(|task| {
                self.view
                    .projects
                    .get(&task.project)
                    .is_none_or(|source| source.plan.index(task.task).is_none())
            }) {
                *endpoint = None;
            }
        }
    }

    fn save(&mut self, frame: Option<&eframe::Frame>) {
        if self.read_only || !self.finish_cell() {
            return;
        }
        self.refresh();
        if let Some(problem) = self.view.problems.iter().find(|problem| {
            matches!(
                problem,
                master::Problem::Scheduling { .. }
                    | master::Problem::SourceChanged { .. }
                    | master::Problem::SourceReadOnly { .. }
            )
        }) {
            self.feedback = Some(problem.to_string());
            return;
        }
        let path = self.path.clone().or_else(|| {
            file_dialog(frame)
                .set_title("Save master project")
                .add_filter("JacaPlan master", &[EXTENSION])
                .set_file_name("Master.jmaster")
                .save_file()
                .map(|path| with_extension(path, EXTENSION))
        });
        let Some(path) = path else { return };
        let mut file = self.file.clone();
        if self.path.is_none() {
            for project in &mut file.projects {
                project.path = master::relative_path(&path, &project.path);
            }
            file.pool = file
                .pool
                .as_ref()
                .map(|pool| master::relative_path(&path, pool));
        }
        let mut sources = self.edits.overlays();
        let pending = sources.len();
        sources.retain(|path, _| {
            self.view
                .projects
                .values()
                .any(|source| &source.path == path)
        });
        if self
            .blocked_source
            .as_ref()
            .is_some_and(|path| sources.contains_key(path))
        {
            self.feedback = Some(
                "Save or revert the source plan editor's changes before saving its master edits."
                    .into(),
            );
            return;
        }
        if self.parent.is_none() && pending != sources.len() {
            self.feedback = Some("An edited source file is unavailable. Restore the file or revert the master edits before saving.".into());
            return;
        }
        match master::save_with_sources(
            &path,
            &file,
            self.revision.as_deref(),
            self.path.is_none() || self.manifest_dirty(),
            &sources,
        ) {
            Ok(saved) => {
                self.recently_saved.extend(saved.sources.keys().cloned());
                self.edits.saved(&saved.sources);
                if let Some(revision) = saved.master_revision {
                    self.path = Some(path);
                    self.revision = Some(revision);
                    self.saved = file.clone();
                    self.file = file;
                }
                self.refresh();
                self.feedback = saved.failure.map(|error| {
                    if saved.sources.is_empty() {
                        format!("{error:#}")
                    } else {
                        format!(
                            "Saved {} linked files before a write failed. {error:#}",
                            saved.sources.len()
                        )
                    }
                });
            }
            Err(error) => self.feedback = Some(format!("{error:#}")),
        }
    }

    fn source_editable(&self, id: &ProjectPath, path: &Path) -> bool {
        self.blocked_source.as_deref() != Some(path)
            && self
                .view
                .entries
                .iter()
                .any(|entry| &entry.project == id && !entry.read_only)
    }

    fn finish_cell(&mut self) -> bool {
        let Some(mut draft) = self.grid.edit.take() else {
            return true;
        };
        if !draft.dirty() {
            return true;
        }
        let result = self.commit_cell(draft.cell, &draft.text, draft.gap);
        match result {
            Ok(added) => {
                if let Some(task) = added {
                    self.grid.select(
                        Cell {
                            task: Some(task),
                            column: crate::Column::Name,
                        },
                        None,
                    );
                }
                self.feedback = None;
                true
            }
            Err(error) => {
                self.feedback = Some(error);
                draft.refocus();
                self.grid.edit = Some(draft);
                false
            }
        }
    }

    fn commit_cell(
        &mut self,
        cell: Cell,
        text: &str,
        gap: Option<crate::table::TaskGap>,
    ) -> Result<Option<TaskId>, String> {
        let id = self.selected.as_ref().ok_or("Select a linked project.")?;
        let source = self
            .view
            .projects
            .get(id)
            .ok_or("The source plan is unavailable.")?;
        if !self.source_editable(id, &source.path) {
            return Err(
                "The source is read-only or has unsaved changes in the plan editor.".into(),
            );
        }
        let project = self
            .view
            .schedule
            .as_ref()
            .and_then(|schedule| schedule.projects.get(id))
            .ok_or("The master schedule is unavailable.")?;
        let command = grid::cell_command(&source.plan, project, cell, text, gap)?;
        let Some(command) = command else {
            return Ok(None);
        };
        let added = self.edits.apply(source, project, command)?;
        self.refresh();
        Ok(added)
    }

    fn history(&mut self, redo: bool) {
        if !self.finish_cell() {
            return;
        }
        if let Some(id) = &self.selected
            && let Some(source) = self.view.projects.get(id)
            && self.source_editable(id, &source.path)
            && let Err(error) = self.edits.move_history(&source.path, redo)
        {
            self.feedback = Some(error);
            return;
        }
        self.feedback = None;
        self.refresh();
    }

    fn revert_scope(&mut self) {
        if self.parent.is_none() {
            self.edits = SourceEdits::default();
        } else {
            for source in self.view.projects.values() {
                self.edits.revert(&source.path);
            }
        }
        self.grid = TaskGrid::default();
        self.file = self.saved.clone();
        self.feedback = None;
        self.refresh();
    }

    fn show(
        &mut self,
        ctx: &Context,
        frame: Option<&eframe::Frame>,
        title: &str,
        updates: &crate::updates::Updates,
    ) -> Option<Action> {
        let palette = Palette::current(ctx);
        let modal_open = ctx.memory(|memory| memory.top_modal_layer().is_some());
        if !modal_open && ctx.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::S)) {
            self.save(frame);
        }
        if !modal_open
            && self.page == Page::Projects
            && self.grid.edit.is_none()
            && !ctx.wants_keyboard_input()
        {
            if ctx
                .input_mut(|input| input.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z))
            {
                self.history(true);
            } else if ctx.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::Z)) {
                self.history(false);
            }
        }
        let mut action = None;
        crate::titlebar::show(ctx, title, updates, |ui| {
            let compact = ui.available_width() < 850.0;
            if self.parent.is_some() {
                if menu::command(ui, "Parent master", !self.manifest_dirty()).clicked() {
                    action = Some(Action::Parent);
                }
            } else if menu::command(ui, "Back to plan", true).clicked() {
                action = Some(Action::Back);
            }
            ui.separator();
            let mut actions = |ui: &mut egui::Ui| {
                if menu::toolbar::command(
                    ui,
                    "Open master…",
                    !self.has_unsaved_changes() && self.parent.is_none(),
                    compact,
                )
                .clicked()
                    && let Some(path) = file_dialog(frame)
                        .set_title("Open master project")
                        .add_filter("JacaPlan master", &[EXTENSION])
                        .pick_file()
                {
                    match Self::load(path, None, false, 500) {
                        Ok(editor) => *self = editor,
                        Err(error) => self.feedback = Some(format!("{error:#}")),
                    }
                }
                if menu::toolbar::command(
                    ui,
                    "New master",
                    !self.has_unsaved_changes() && self.parent.is_none(),
                    compact,
                )
                .clicked()
                {
                    *self = Self::new(MasterFile::new("Master project"), None, None, false, 500);
                }
                if menu::toolbar::command(ui, "Refresh linked files", true, compact).clicked()
                    && self.finish_cell()
                {
                    self.feedback = None;
                    self.refresh();
                }
            };
            if compact {
                menu::toolbar::dropdown(ui, "Master", 208.0, actions);
            } else {
                actions(ui);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled_ui(!self.read_only, |ui| {
                        menu::toolbar::primary(ui, "Save master")
                    })
                    .inner
                    .clicked()
                {
                    self.save(frame);
                }
                if self.dirty() && menu::command(ui, "Revert changes", true).clicked() {
                    self.revert_scope();
                }
                ui.available_rect_before_wrap()
            })
            .inner
        });
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(palette.surface)
                    .inner_margin(egui::Margin::symmetric(20, 14)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.file.name)
                            .font(egui::TextStyle::Heading)
                            .frame(false)
                            .interactive(!self.read_only)
                            .desired_width(360.0)
                            .hint_text("Master project name"),
                    );
                    menu::editor_status(
                        ui,
                        self.has_unsaved_changes(),
                        if self.path.is_some() {
                            "Saved locally"
                        } else {
                            "New master"
                        },
                    );
                });
                ui.horizontal(|ui| {
                    for (page, title) in [
                        (Page::Projects, "Projects"),
                        (Page::Links, "Dependencies"),
                        (Page::Network, "Network"),
                        (Page::Pool, "Resource pool"),
                    ] {
                        if menu::toggle(ui, title, self.page == page).clicked()
                            && self.finish_cell()
                        {
                            self.page = page;
                        }
                    }
                });
                if let Some(error) = &self.feedback {
                    ui.colored_label(palette.critical_text, error);
                }
                if !self.view.problems.is_empty() {
                    ui.collapsing(
                        format!(
                            "{} unresolved items · dates are provisional",
                            self.view.problems.len()
                        ),
                        |ui| {
                            for problem in &self.view.problems {
                                ui.label(problem.to_string());
                            }
                        },
                    );
                }
                ui.separator();
                match self.page {
                    Page::Projects => self.projects(ui, frame, &mut action),
                    Page::Links => self.links(ui),
                    Page::Pool => self.pool(ui, frame, &mut action),
                    Page::Network => self.linked_network(ui, frame, &mut action),
                }
            });
        action.filter(|_| self.finish_cell())
    }

    fn linked_network(
        &mut self,
        ui: &mut Ui,
        frame: Option<&eframe::Frame>,
        action: &mut Option<Action>,
    ) {
        use crate::{network, workspace::TaskHighlights};
        use jacaplan_core::server_api::{AreaAccess, ProjectAccess};
        use jacaplan_formats::reports::{NetworkPdf, save_network_pdf};

        let Some(schedule) = &self.view.schedule else {
            ui.label("Resolve the master schedule to show its Network diagram.");
            return;
        };
        if self
            .selected
            .as_ref()
            .is_none_or(|id| !schedule.projects.contains_key(id))
        {
            self.selected = schedule.projects.keys().next().cloned();
        }
        ui.horizontal(|ui| {
            let label = ui.label("Linked project");
            menu::combo("master-network-project")
                .selected_text(
                    self.selected
                        .as_ref()
                        .and_then(|id| self.view.projects.get(id))
                        .map_or("Choose a project", |source| source.plan.name.as_str()),
                )
                .show_ui(ui, |ui| {
                    for (id, source) in &self.view.projects {
                        if schedule.projects.contains_key(id) {
                            ui.selectable_value(
                                &mut self.selected,
                                Some(id.clone()),
                                &source.plan.name,
                            );
                        }
                    }
                })
                .response
                .labelled_by(label.id);
            self.network.zoom_control(ui);
        });
        let Some(project) = &self.selected else {
            ui.label("Add a linked project to see its Network diagram.");
            return;
        };
        if self
            .network_data
            .as_ref()
            .is_none_or(|(current, _)| current != project)
        {
            self.network_data = schedule
                .linked_network(project)
                .map(|snapshot| (project.clone(), snapshot));
            self.network_selected = None;
            self.network.invalidate();
        }
        let Some((_, snapshot)) = &self.network_data else {
            ui.label("The linked project’s Network diagram is unavailable.");
            return;
        };
        self.network.sync_saved(&snapshot.plan.network_layout);
        if menu::command(ui, "Export Network PDF", true).clicked()
            && let Some(path) = file_dialog(frame)
                .add_filter("PDF", &["pdf"])
                .set_file_name("Linked project network.pdf")
                .save_file()
        {
            let layout = self.network.current_layout(&snapshot.plan);
            let path = with_extension(path, "pdf");
            if !path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
            {
                self.feedback =
                    Some("Choose a .pdf output path for the linked project diagram.".into());
            } else if let Err(error) = self.view.check_export(self.path.as_deref(), &path) {
                self.feedback = Some(format!("{error:#}"));
            } else if let Err(error) = save_network_pdf(
                &path,
                &snapshot.plan,
                &snapshot.schedule,
                &layout,
                NetworkPdf {
                    legend: layout.print_legend,
                    paper: layout.print_paper,
                    keep_cards_together: layout.keep_cards_together,
                    ..Default::default()
                },
            ) {
                self.feedback = Some(format!(
                    "Could not export the linked project network. {error:#}"
                ));
            }
        }
        let read_only = ProjectAccess {
            tasks: AreaAccess {
                read: true,
                edit: false,
            },
            ..Default::default()
        };
        if let Some(network::Action::Inspect(id)) = self.network.show(
            ui,
            &snapshot.plan,
            &snapshot.schedule,
            &mut self.network_selected,
            read_only,
            &TaskHighlights::new(None),
        ) {
            let (project, task) = snapshot
                .external
                .get(&id)
                .map_or((project, id), |source| (&source.project, source.task));
            if let Some(source) = self.view.projects.get(project) {
                if self.edits.dirty_at(&source.path) || self.grid.dirty() {
                    self.feedback =
                        Some("Save or revert the source edits before opening the task.".into());
                } else {
                    *action = Some(Action::OpenSource(source.path.clone(), Some(task)));
                }
            }
        }
    }

    fn projects(
        &mut self,
        ui: &mut Ui,
        frame: Option<&eframe::Frame>,
        action: &mut Option<Action>,
    ) {
        if menu::command(ui, "Link project…", !self.read_only).clicked()
            && self.finish_cell()
            && let Some(path) = file_dialog(frame)
                .set_title("Link a project or master")
                .add_filter("JacaPlan files", &[NATIVE_EXTENSION, EXTENSION])
                .pick_file()
        {
            let path = master::relative_path(self.location(), &path);
            match self.file.add_project(path) {
                Ok(id) => {
                    self.selected = Some(id.into());
                    self.grid = TaskGrid::default();
                    self.refresh();
                }
                Err(error) => self.feedback = Some(error.to_string()),
            }
        }
        self.project_outline(ui);
        let Some(id) = self.selected.clone() else {
            return;
        };
        let source = self.view.projects.get(&id);
        let nested = self.view.masters.get(&id);
        let current_path = self
            .view
            .entries
            .iter()
            .find(|entry| entry.project == id)
            .map(|entry| entry.path.as_path());
        let branch_dirty =
            self.grid.dirty()
                || self.view.projects.iter().any(|(project, source)| {
                    project.under(&id) && self.edits.dirty_at(&source.path)
                });
        let can_change_link = !self.read_only && !branch_dirty;
        let local = match id {
            ProjectPath::Direct(id) => self
                .file
                .projects
                .iter_mut()
                .find(|project| project.id == id),
            ProjectPath::Nested(_) => None,
        };
        let mut refresh = false;
        let mut remove = None;
        ui.horizontal(|ui| {
            if let Some(source) = source {
                if menu::command(
                    ui,
                    "Open source",
                    !self.edits.dirty_at(&source.path) && !self.grid.dirty(),
                )
                .on_disabled_hover_text("Save or revert the source edits first.")
                .clicked()
                {
                    *action = Some(Action::OpenSource(source.path.clone(), None));
                }
            } else if nested.is_some() {
                if menu::command(ui, "Open nested master", true).clicked() {
                    *action = open_nested(&self.view, &id);
                }
            } else if let ProjectPath::Nested(_) = id {
                let owner = self.view.entries.iter().rev().find(|entry| {
                    entry.project != id
                        && id.under(&entry.project)
                        && self.view.masters.contains_key(&entry.project)
                });
                if let Some(owner) = owner
                    && menu::command(ui, "Open containing master", true).clicked()
                {
                    *action = open_nested(&self.view, &owner.project);
                }
            }
            if let Some(link) = local {
                let is_master = master::is_master(&link.path);
                let (label, extension) = if is_master {
                    ("JacaPlan master", EXTENSION)
                } else {
                    ("JacaPlan plan", NATIVE_EXTENSION)
                };
                if menu::command(ui, "Relink file…", can_change_link)
                    .on_disabled_hover_text("Save or revert the branch edits first.")
                    .clicked()
                    && let Some(path) = file_dialog(frame)
                        .set_title("Locate linked file")
                        .add_filter(label, &[extension])
                        .pick_file()
                {
                    if path
                        .extension()
                        .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
                    {
                        let location = self
                            .path
                            .as_deref()
                            .unwrap_or_else(|| Path::new("Master.jmaster"));
                        link.path = master::relative_path(location, &path);
                        refresh = true;
                    } else {
                        self.feedback = Some(format!("Choose a .{extension} file."));
                    }
                }
                if menu::command(ui, "Remove link", can_change_link).clicked() {
                    remove = Some(link.id);
                }
                refresh |= ui
                    .add_enabled(
                        can_change_link,
                        egui::Checkbox::new(&mut link.read_only, "Read-only"),
                    )
                    .changed();
                ui.label("Leveling priority");
                let mut priority = link.priority.unwrap_or(self.inherited_priority);
                if ui
                    .add_enabled(
                        can_change_link && self.inherited_priority != 1000,
                        egui::DragValue::new(&mut priority).range(0..=1000),
                    )
                    .on_hover_text("Lower priorities move first. Set 1000 to protect this branch.")
                    .changed()
                {
                    link.priority = Some(priority);
                    refresh = true;
                }
                if menu::command(
                    ui,
                    "Inherit priority",
                    can_change_link && link.priority.is_some(),
                )
                .clicked()
                {
                    link.priority = None;
                    refresh = true;
                }
            }
            if let Some(path) = current_path {
                let path = path.display().to_string();
                ui.add(egui::Label::new(RichText::new(&path).weak()).truncate())
                    .on_hover_text(path);
            }
        });
        if let Some(id) = remove {
            self.file.remove_project(id);
            self.refresh();
            return;
        }
        if refresh {
            self.grid = TaskGrid::default();
            self.refresh();
            return;
        }
        if nested.is_some()
            && let Some(schedule) = &self.view.schedule
        {
            let span = schedule.span(&id);
            ui.weak(format!(
                "{} subprojects · {} → {}",
                span.projects,
                format_date(span.start),
                format_date(span.finish)
            ));
        }
        if source.is_some() {
            self.task_table(ui, &id, action);
        }
    }

    fn task_table(&mut self, ui: &mut Ui, id: &ProjectPath, action: &mut Option<Action>) {
        let Some(source) = self.view.projects.get(id) else {
            return;
        };
        let editable = self.source_editable(id, &source.path);
        let edits = self.edits.dirty_at(&source.path);
        let (undo, redo) = self.edits.history(source);
        let selected_task = self.grid.selected.and_then(|cell| cell.task);
        let mut move_history = None;
        let mut revert = None;
        ui.horizontal(|ui| {
            if menu::command(
                ui,
                "Task information…",
                selected_task.is_some() && !edits && !self.grid.dirty(),
            )
            .clicked()
                && let Some(task) = selected_task
            {
                *action = Some(Action::OpenSource(source.path.clone(), Some(task)));
            }
            if menu::command(ui, "Undo", editable && undo).clicked() {
                move_history = Some(false);
            }
            if menu::command(ui, "Redo", editable && redo).clicked() {
                move_history = Some(true);
            }
            if edits && menu::command(ui, "Revert source edits", true).clicked() {
                revert = Some(source.path.clone());
            }
            if !editable {
                ui.weak(if self.blocked_source.as_ref() == Some(&source.path) {
                    "Save or revert the source plan editor's changes to edit it here"
                } else {
                    "Read-only source"
                });
            }
        });
        if let Some(path) = revert {
            self.edits.revert(&path);
            self.grid = TaskGrid::default();
            self.feedback = None;
            self.refresh();
            return;
        }
        if let Some(redo) = move_history {
            self.history(redo);
            return;
        }
        if let Some(master) = &self.view.schedule
            && let Some(project) = master.projects.get(id)
        {
            let from = master
                .projects
                .values()
                .filter_map(|project| project.start())
                .min();
            let through = master
                .projects
                .values()
                .filter_map(|project| project.finish())
                .max();
            ui.weak(format!(
                "{} tasks · {} → {}",
                project.rows().len(),
                format_date(project.start()),
                format_date(project.finish())
            ));
            let access = GridAccess {
                editable,
                shared: None,
                collaborators: &[],
            };
            let result = self
                .grid
                .show(ui, &source.plan, project, from.zip(through), access);
            if let Some(paste) = result.paste {
                match paste.and_then(|command| self.edits.apply(source, project, command)) {
                    Ok(_) => {
                        self.feedback = None;
                        self.refresh();
                    }
                    Err(error) => self.feedback = Some(error),
                }
                return;
            }
            if result.commit && !self.finish_cell() {
                return;
            }
            if let Some(step) = result.step
                && let Some(source) = self.view.projects.get(id)
            {
                self.grid.move_cursor(&source.plan, access, step);
            }
            if let Some((cell, focus, display)) = result.select {
                if let Some(source) = self.view.projects.get(id) {
                    self.grid
                        .select_pointer(&source.plan, cell, display, result.extend);
                }
                if let Some(focus) = focus
                    && let Some(source) = self.view.projects.get(id)
                    && let Some(linked) = self
                        .view
                        .schedule
                        .as_ref()
                        .and_then(|schedule| schedule.projects.get(id))
                {
                    self.grid
                        .start(&source.plan, linked, cell, None, focus, editable);
                }
            }
        }
    }

    fn project_outline(&mut self, ui: &mut Ui) {
        let mut select = None;
        egui::ScrollArea::vertical()
            .id_salt("master-outline")
            .max_height(134.0)
            .show(ui, |ui| {
                for entry in &self.view.entries {
                    if self
                        .collapsed
                        .iter()
                        .any(|parent| parent != &entry.project && entry.project.under(parent))
                    {
                        continue;
                    }
                    let nested = self.view.masters.get(&entry.project);
                    let name = nested
                        .map(|master| master.name.as_str())
                        .or_else(|| {
                            self.view
                                .projects
                                .get(&entry.project)
                                .map(|source| source.plan.name.as_str())
                        })
                        .unwrap_or_else(|| {
                            entry
                                .path
                                .file_name()
                                .and_then(|name| name.to_str())
                                .unwrap_or("Linked file")
                        });
                    ui.push_id(&entry.project, |ui| {
                        ui.horizontal(|ui| {
                            ui.add_space((entry.project.ids().len() - 1) as f32 * 14.0);
                            if nested.is_some() {
                                let collapsed = self.collapsed.contains(&entry.project);
                                if ui
                                    .small_button(if collapsed { "▶" } else { "▼" })
                                    .on_hover_text(if collapsed {
                                        "Expand master"
                                    } else {
                                        "Collapse master"
                                    })
                                    .clicked()
                                {
                                    if collapsed {
                                        self.collapsed.remove(&entry.project);
                                    } else {
                                        self.collapsed.insert(entry.project.clone());
                                        if self
                                            .selected
                                            .as_ref()
                                            .is_some_and(|id| id.under(&entry.project))
                                        {
                                            select = Some(entry.project.clone());
                                        }
                                    }
                                }
                            } else {
                                ui.add_space(19.0);
                            }
                            if menu::toggle(
                                ui,
                                name,
                                self.selected.as_ref() == Some(&entry.project),
                            )
                            .clicked()
                            {
                                select = Some(entry.project.clone());
                            }
                        });
                    });
                }
            });
        if let Some(project) = select
            && self.selected.as_ref() != Some(&project)
            && self.finish_cell()
        {
            self.selected = Some(project);
            self.grid = TaskGrid::default();
        }
    }

    fn links(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            task_picker(
                ui,
                "Predecessor",
                &self.view.projects,
                &mut self.predecessor,
            );
            task_picker(ui, "Successor", &self.view.projects, &mut self.successor);
            ui.add(
                egui::TextEdit::singleline(&mut self.dependency)
                    .desired_width(95.0)
                    .hint_text("FS, SS+2h…"),
            );
            let ready = self
                .predecessor
                .as_ref()
                .zip(self.successor.as_ref())
                .filter(|(from, to)| from.project != to.project);
            if menu::command(ui, "Add dependency", !self.read_only && ready.is_some()).clicked()
                && let Some((predecessor, successor)) = ready
            {
                let text = self.dependency.trim();
                let link = if text.is_empty() {
                    Ok(Link::default())
                } else {
                    format!("1{text}")
                        .parse::<Dependency>()
                        .map(|dependency| dependency.link)
                };
                match link {
                    Ok(link) => {
                        self.file.links.retain(|link| {
                            &link.predecessor != predecessor || &link.successor != successor
                        });
                        self.file.links.push(ExternalLink {
                            predecessor: predecessor.clone(),
                            successor: successor.clone(),
                            link,
                        });
                        self.feedback = None;
                        self.refresh();
                    }
                    Err(error) => self.feedback = Some(error),
                }
            }
        });
        let mut remove = None;
        let columns = [
            ("Predecessor", 220.0),
            ("Successor", 220.0),
            ("Dependency", 98.0),
            ("Result", 120.0),
            ("", 94.0),
        ];
        let rows: Vec<_> = self.view.links.iter().enumerate().collect();
        crate::table::show(
            ui,
            "master-links",
            &columns,
            &rows,
            |(_, entry)| {
                (
                    entry.link.predecessor.project.clone(),
                    entry.link.predecessor.task,
                    entry.link.successor.project.clone(),
                    entry.link.successor.task,
                    entry.owner.clone(),
                )
            },
            f32::INFINITY,
            |row, &(index, entry)| {
                let link = &entry.link;
                row.text(task_label(&self.view.projects, &link.predecessor));
                row.text(task_label(&self.view.projects, &link.successor));
                row.text(short_link(link.link));
                let status = match entry.status {
                    Some(ExternalLinkStatus::Satisfied { .. }) => "Satisfied",
                    Some(ExternalLinkStatus::Conflict { .. }) => "Date conflict",
                    Some(ExternalLinkStatus::Inactive) => "Inactive",
                    Some(ExternalLinkStatus::Unscheduled) => "Unscheduled",
                    None => "Unresolved",
                };
                row.widget_value(status, |ui, _| {
                    match entry.status {
                        Some(ExternalLinkStatus::Satisfied { .. }) => ui.label("Satisfied"),
                        Some(ExternalLinkStatus::Conflict {
                            required,
                            scheduled,
                        }) => ui
                            .colored_label(Palette::ui(ui).critical_text, "Date conflict")
                            .on_hover_text(format!(
                                "Needs {} · scheduled {}",
                                format_date(Some(required)),
                                format_date(Some(scheduled))
                            )),
                        Some(ExternalLinkStatus::Inactive) => ui.weak("Inactive"),
                        Some(ExternalLinkStatus::Unscheduled) => ui.weak("Unscheduled"),
                        None => ui.weak("Unresolved"),
                    };
                });
                if let Some(owner) = &entry.owner {
                    row.text(RichText::new(format!("Master #{owner}")).weak());
                } else {
                    row.widget(|ui, _| {
                        if menu::command(ui, "Remove", !self.read_only).clicked() {
                            remove = Some(index);
                        }
                    });
                }
            },
        );
        if let Some(index) = remove {
            self.file.links.remove(index);
            self.refresh();
        }
    }

    fn pool(&mut self, ui: &mut Ui, frame: Option<&eframe::Frame>, action: &mut Option<Action>) {
        ui.horizontal(|ui| {
            if menu::command(ui, "Choose pool file…", !self.read_only).clicked()
                && let Some(path) = pick_plan(frame, "Choose shared resource pool")
            {
                self.file.pool = Some(master::relative_path(self.location(), &path));
                self.refresh();
            }
            if let Some(source) = self.view.pools.get(&PoolScope::Root) {
                ui.label(&source.plan.name);
                if self.file.pool.is_none() {
                    ui.weak("From parent master");
                }
                if menu::command(ui, "Open pool", true).clicked() {
                    *action = Some(Action::OpenSource(source.path.clone(), None));
                }
            }
            if menu::command(
                ui,
                "Disconnect pool",
                !self.read_only && self.file.pool.is_some(),
            )
            .clicked()
            {
                self.file.pool = None;
                for project in &mut self.file.projects {
                    project.sharing.bindings.clear();
                }
                self.refresh();
            }
        });
        self.pool_leveling_controls(ui);
        let root_pool = self.view.pools.get(&PoolScope::Root);
        let mut changed = false;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for project in &mut self.file.projects {
                let Some((pool, source)) =
                    root_pool.zip(self.view.projects.get(&project.id.into()))
                else {
                    continue;
                };
                egui::CollapsingHeader::new(&source.plan.name)
                    .id_salt(project.id.0)
                    .show(ui, |ui| {
                        if self.read_only {
                            ui.disable();
                        }
                        menu::combo(("pool-precedence", project.id.0))
                            .selected_text(precedence_label(project.sharing.precedence))
                            .show_ui(ui, |ui| {
                                for precedence in [PoolPrecedence::Pool, PoolPrecedence::Sharer] {
                                    changed |= ui
                                        .selectable_value(
                                            &mut project.sharing.precedence,
                                            precedence,
                                            precedence_label(precedence),
                                        )
                                        .changed();
                                }
                            });
                        for (&local, resource) in &source.plan.resources.pool {
                            ui.horizontal(|ui| {
                                ui.label(&resource.name);
                                let before = project.sharing.bindings.get(&local).copied();
                                let mut selected = before;
                                let label = selected
                                    .and_then(|id| pool.plan.resources.pool.get(&id))
                                    .map_or("Local resource", |resource| resource.name.as_str());
                                menu::combo(("pool-resource", project.id.0, local.0))
                                    .selected_text(label)
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(&mut selected, None, "Local resource");
                                        for (&id, shared) in pool
                                            .plan
                                            .resources
                                            .pool
                                            .iter()
                                            .filter(|(_, shared)| shared.kind == resource.kind)
                                        {
                                            ui.selectable_value(
                                                &mut selected,
                                                Some(id),
                                                format!("{} · #{}", shared.name, id.0),
                                            );
                                        }
                                    });
                                if selected != before {
                                    if let Some(id) = selected {
                                        project.sharing.bindings.insert(local, id);
                                    } else {
                                        project.sharing.bindings.remove(&local);
                                    }
                                    changed = true;
                                }
                            });
                        }
                        let unknown: Vec<ResourceId> = project
                            .sharing
                            .bindings
                            .keys()
                            .copied()
                            .filter(|id| !source.plan.resources.pool.contains_key(id))
                            .collect();
                        for id in unknown {
                            if menu::command(
                                ui,
                                &format!("Remove mapping for missing resource #{}", id.0),
                                true,
                            )
                            .clicked()
                            {
                                project.sharing.bindings.remove(&id);
                                changed = true;
                            }
                        }
                    });
            }
            if let Some(schedule) = &self.view.schedule {
                ui.separator();
                ui.heading("Shared bookings");
                for resource in &schedule.shared_resources {
                    let pool = &self.view.pools[&resource.pool].plan.name;
                    ui.collapsing(
                        format!(
                            "{} / {} · {} bookings",
                            pool,
                            resource.name,
                            resource.bookings.len()
                        ),
                        |ui| {
                            for conflict in &resource.overallocations {
                                ui.colored_label(
                                    Palette::ui(ui).critical_text,
                                    format!(
                                        "{} → {} · {:.2}% assigned / {:.2}% available",
                                        format_date(Some(conflict.start)),
                                        format_date(Some(conflict.finish)),
                                        conflict.units as f64 / 100.0,
                                        f64::from(conflict.capacity) / 100.0
                                    ),
                                )
                                .on_hover_text(
                                    conflict
                                        .tasks
                                        .iter()
                                        .map(|task| task_label(&self.view.projects, task))
                                        .collect::<Vec<_>>()
                                        .join("\n"),
                                );
                            }
                            for booking in &resource.bookings {
                                ui.label(format!(
                                    "{} · {} → {} · {}",
                                    task_label(&self.view.projects, &booking.task),
                                    format_date(Some(booking.start)),
                                    format_date(Some(booking.finish)),
                                    booking.work
                                ));
                            }
                        },
                    );
                }
                for facility in &schedule.shared_facilities {
                    ui.collapsing(format!("{} · Facility reservations", facility.name), |ui| {
                        for booking in &facility.occupancy.bookings {
                            ui.label(format!(
                                "{} · {} units · {} → {}",
                                task_label(&self.view.projects, &booking.task),
                                booking.units,
                                format_date(Some(booking.span.start)),
                                format_date(Some(booking.span.finish))
                            ));
                        }
                        for conflict in &facility.occupancy.conflicts {
                            let tasks = conflict
                                .tasks
                                .iter()
                                .map(|task| task_label(&self.view.projects, task))
                                .collect::<Vec<_>>()
                                .join(", ");
                            ui.colored_label(
                                Palette::ui(ui).critical_text,
                                format!(
                                    "{tasks} · {} → {} · {} requested / {} available",
                                    format_date(Some(conflict.span.start)),
                                    format_date(Some(conflict.span.finish)),
                                    conflict.demanded,
                                    conflict.available
                                ),
                            );
                        }
                        let affected: BTreeSet<_> = facility
                            .occupancy
                            .conflicts
                            .iter()
                            .flat_map(|conflict| conflict.tasks.iter())
                            .collect();
                        if !affected.is_empty() {
                            ui.collapsing("Next available slot against shared bookings", |ui| {
                                for task in affected {
                                    let slot = schedule
                                        .next_shared_facility_slot(facility, task)
                                        .and_then(|slots| slots.first().copied());
                                    ui.label(format!(
                                        "{} · {}",
                                        task_label(&self.view.projects, task),
                                        slot.map_or("No slot within 366 days".into(), |slot| {
                                            format_date(Some(slot.start))
                                        })
                                    ));
                                }
                            });
                        }
                        for task in &facility.occupancy.unresolved {
                            ui.label(format!(
                                "{} · Reservation unresolved",
                                task_label(&self.view.projects, task)
                            ));
                        }
                    });
                }
            }
        });
        if changed {
            self.refresh();
        }
    }

    fn pool_leveling_controls(&mut self, ui: &mut Ui) {
        let can_level = self
            .view
            .schedule
            .as_ref()
            .is_some_and(|schedule| !schedule.shared_resources.is_empty());
        let active = self.file.pool_leveling.is_some();
        if !can_level && !active {
            return;
        }
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.label("Level shared resources");
            ui.add_enabled_ui(!self.read_only, |ui| {
                ui.checkbox(&mut self.pool_leveling.options.within_slack, "Within slack");
                ui.checkbox(&mut self.pool_leveling.options.split, "Allow splits");
                ui.checkbox(
                    &mut self.pool_leveling.options.independent,
                    "Adjust assignments independently",
                );
                for (label, input) in [
                    ("From", &mut self.pool_leveling.from),
                    ("Through", &mut self.pool_leveling.through),
                ] {
                    ui.label(label);
                    ui.add(
                        egui::TextEdit::singleline(input)
                            .desired_width(90.0)
                            .hint_text("YYYY-MM-DD"),
                    );
                }
            });
            if menu::command(ui, "Level pool", can_level && !self.read_only).clicked() {
                match self.pool_leveling.parse() {
                    Ok(options) => {
                        self.file.pool_leveling = Some(options);
                        self.refresh();
                        self.feedback = self.view.schedule.as_ref().map(|schedule| {
                            let conflicts: usize = schedule
                                .shared_resources
                                .iter()
                                .map(|resource| resource.overallocations.len())
                                .sum();
                            match conflicts {
                                0 => "No shared capacity conflicts remain.".into(),
                                1 => "1 shared capacity conflict interval remains.".into(),
                                count => {
                                    format!("{count} shared capacity conflict intervals remain.")
                                }
                            }
                        });
                    }
                    Err(message) => self.feedback = Some(message.into()),
                }
            }
            if menu::command(ui, "Clear pool leveling", active && !self.read_only).clicked() {
                self.file.pool_leveling = None;
                self.refresh();
                self.feedback = Some("Shared resource leveling cleared for this master.".into());
            }
        });
    }
}

impl App {
    pub(super) fn open_master_file(&mut self, path: PathBuf) {
        if self
            .master
            .as_ref()
            .is_some_and(MasterEditor::has_unsaved_changes)
        {
            self.error = Some(
                "Save or revert the current master changes before opening another master.".into(),
            );
            return;
        }
        match MasterEditor::load(path, None, false, 500) {
            Ok(editor) => {
                self.master = Some(editor);
                self.master_visible = true;
            }
            Err(error) => self.error = Some(format!("{error:#}")),
        }
    }

    pub(super) fn show_master(&mut self, ctx: &Context, frame: Option<&eframe::Frame>) -> bool {
        let closing = ctx.input(|input| input.viewport().close_requested());
        let master_dirty = self
            .master
            .as_ref()
            .is_some_and(MasterEditor::has_unsaved_changes);
        if closing && master_dirty {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.master_visible = true;
            if let Some(editor) = &mut self.master {
                editor.feedback = Some(if editor.dirty() {
                    "Save or revert the master changes before closing.".into()
                } else {
                    "Return to the parent master to save or revert its changes before closing."
                        .into()
                });
            }
        }
        if !self.master_visible {
            return false;
        }
        if closing && !master_dirty && self.dirty() {
            self.master_visible = false;
            return false;
        }
        let source_path = self.path.as_ref().and_then(|path| path.canonicalize().ok());
        let blocked_source = source_path.clone().filter(|_| self.dirty());
        let title = self.window_caption(false);
        let editor = self.master.get_or_insert_with(|| {
            MasterEditor::new(MasterFile::new("Master project"), None, None, false, 500)
        });
        editor.blocked_source = blocked_source;
        let action = editor.show(ctx, frame, &title, &self.updates);
        let saved_paths = std::mem::take(&mut editor.recently_saved);
        match action {
            Some(Action::Back) => self.master_visible = false,
            Some(Action::Parent) => {
                if let Some(mut parent) = editor.parent.take() {
                    parent.edits = std::mem::take(&mut editor.edits);
                    parent.refresh();
                    self.master = Some(*parent);
                }
            }
            Some(Action::OpenMaster(path, pool, read_only, priority)) => {
                match MasterEditor::load(path, pool, read_only, priority) {
                    Ok(mut child) => {
                        let mut parent = self.master.take().expect("open parent master");
                        child.edits = std::mem::take(&mut parent.edits);
                        child.parent = Some(Box::new(parent));
                        child.refresh();
                        self.master = Some(child);
                    }
                    Err(error) => editor.feedback = Some(format!("{error:#}")),
                }
            }
            Some(Action::OpenSource(path, task)) => {
                self.master_visible = false;
                self.linked_source = Some((path, task));
                self.switch(Switch::OpenLinked, ctx, frame);
            }
            None => {}
        }
        if let Some(path) = source_path.filter(|path| saved_paths.contains(path))
            && !self.dirty()
        {
            self.open(path);
        }
        true
    }

    pub(super) fn open_master_view(&mut self) {
        if self.finish_edit() && self.finish_table_edit() {
            if let Some(editor) = &mut self.master {
                editor.refresh();
            }
            self.master_visible = true;
        }
    }
}

fn open_nested(view: &MasterView, project: &ProjectPath) -> Option<Action> {
    let master = view.masters.get(project)?;
    let entry = view
        .entries
        .iter()
        .find(|entry| entry.project == *project)?;
    let pool = entry
        .inherited_pool
        .as_ref()
        .and_then(|scope| view.pools.get(scope))
        .map(|source| source.path.clone());
    Some(Action::OpenMaster(
        master.path.clone(),
        pool,
        entry.read_only,
        entry.priority,
    ))
}

fn pick_plan(frame: Option<&eframe::Frame>, title: &str) -> Option<PathBuf> {
    file_dialog(frame)
        .set_title(title)
        .add_filter("JacaPlan plan", &[NATIVE_EXTENSION])
        .pick_file()
}

fn format_date(at: Option<NaiveDateTime>) -> String {
    at.map_or_else(|| "—".into(), |at| at.format("%d %b %y %H:%M").to_string())
}

fn precedence_label(value: PoolPrecedence) -> &'static str {
    match value {
        PoolPrecedence::Pool => "Pool takes precedence",
        PoolPrecedence::Sharer => "Sharer takes precedence",
    }
}

fn schedule_bar(
    ui: &mut Ui,
    timing: &Timing,
    width: f32,
    from: NaiveDateTime,
    through: NaiveDateTime,
) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 18.0), egui::Sense::hover());
    if !timing.scheduled {
        return;
    }
    let palette = Palette::ui(ui);
    let span = (through - from).num_minutes().max(1) as f32;
    let x = |date: NaiveDateTime| {
        rect.left()
            + ((date - from).num_minutes() as f32 / span).clamp(0.0, 1.0) * (rect.width() - 7.0)
    };
    let color = if timing.critical() {
        palette.critical
    } else {
        palette.accent
    };
    for (start, finish) in timing.bar_segments() {
        let left = x(start.datetime());
        let right = x(finish.datetime()).max(left + 4.0);
        ui.painter().rect_filled(
            egui::Rect::from_min_max(
                egui::pos2(left, rect.top() + 4.0),
                egui::pos2(right, rect.bottom() - 4.0),
            ),
            2.0,
            color,
        );
    }
}

fn short_link(link: Link) -> String {
    let formatted = Dependency {
        predecessor: TaskId(1),
        link,
    }
    .to_string();
    formatted
        .strip_prefix('1')
        .filter(|text| !text.is_empty())
        .unwrap_or("FS")
        .to_owned()
}

fn task_label(sources: &BTreeMap<ProjectPath, LinkedSource>, task: &TaskRef) -> String {
    sources
        .get(&task.project)
        .and_then(|source| {
            source.plan.index(task.task).map(|row| {
                format!(
                    "{} · {} · #{}",
                    source.plan.name, source.plan.tasks[row].name, task.task
                )
            })
        })
        .unwrap_or_else(|| task.to_string())
}

fn task_picker(
    ui: &mut Ui,
    label: &'static str,
    sources: &BTreeMap<ProjectPath, LinkedSource>,
    selected: &mut Option<TaskRef>,
) {
    menu::combo(label)
        .selected_text(
            selected
                .as_ref()
                .map_or_else(|| label.to_owned(), |task| task_label(sources, task)),
        )
        .show_ui(ui, |ui| {
            for (project, source) in sources {
                ui.label(RichText::new(format!("{} · #{}", source.plan.name, project)).strong());
                for task in &source.plan.tasks {
                    ui.selectable_value(
                        selected,
                        Some(TaskRef {
                            project: project.clone(),
                            task: task.id,
                        }),
                        format!("{} · #{}", task.name, task.id),
                    );
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Column;
    use jacaplan_core::master::TaskRef;
    use jacaplan_formats::{open_native, parse_native, save_native};

    #[test]
    fn inline_progress_uses_the_master_dates_before_saving_the_source() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("program.jmaster");
        let mut file = MasterFile::new("Program");
        let plan = parse_native(crate::tests::SAMPLE).unwrap();
        let a = file.add_project("design.jplan".into()).unwrap();
        let b = file.add_project("build.jplan".into()).unwrap();
        save_native(&directory.path().join("design.jplan"), &plan).unwrap();
        let build = directory.path().join("build.jplan");
        save_native(&build, &plan).unwrap();
        file.links.push(ExternalLink {
            predecessor: TaskRef {
                project: a.into(),
                task: TaskId(2),
            },
            successor: TaskRef {
                project: b.into(),
                task: TaskId(2),
            },
            link: Link::default(),
        });
        master::save(&path, &file, None).unwrap();

        let mut editor = MasterEditor::load(path, None, false, 500).unwrap();
        editor.selected = Some(b.into());
        let cell = Cell {
            task: Some(TaskId(2)),
            column: Column::Progress,
        };
        editor.commit_cell(cell, "50%", None).unwrap();
        let expected = "2026-01-13T08:00:00".parse().unwrap();
        let drafted = &editor.view.projects[&b.into()].plan;
        assert_eq!(
            drafted.resources.tasks[&TaskId(2)].planning.actual_start,
            Some(expected)
        );
        assert_eq!(open_native(&build).unwrap(), plan);
        assert!(editor.dirty());

        editor.save(None);
        let saved = open_native(&build).unwrap();
        assert!(!editor.dirty(), "{:?}", editor.feedback);
        assert_eq!(
            saved.resources.tasks[&TaskId(2)].planning.actual_start,
            Some(expected)
        );
        assert_eq!(
            saved.resources.tasks[&TaskId(2)].planning.percent_complete,
            Some(50)
        );
    }

    #[test]
    fn read_only_source_disables_inline_edits() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("program.jmaster");
        let source = directory.path().join("locked.jplan");
        let mut file = MasterFile::new("Program");
        file.add_project("locked.jplan".into()).unwrap();
        file.projects[0].read_only = true;
        let original = parse_native(crate::tests::SAMPLE).unwrap();
        save_native(&source, &original).unwrap();
        master::save(&path, &file, None).unwrap();
        let mut editor = MasterEditor::load(path, None, false, 500).unwrap();
        let cell = Cell {
            task: Some(TaskId(2)),
            column: Column::Name,
        };
        assert!(editor.commit_cell(cell, "Blocked edit", None).is_err());
        editor.save(None);
        assert!(!editor.dirty());
        assert_eq!(open_native(&source).unwrap(), original);
    }

    #[test]
    fn source_conflicts_offer_a_revert_without_losing_the_staged_edit() {
        let directory = tempfile::tempdir().unwrap();
        let master_path = directory.path().join("program.jmaster");
        let source_path = directory.path().join("source.jplan");
        let mut file = MasterFile::new("Program");
        let id = file.add_project("source.jplan".into()).unwrap();
        let mut plan = parse_native(crate::tests::SAMPLE).unwrap();
        save_native(&source_path, &plan).unwrap();
        master::save(&master_path, &file, None).unwrap();
        let mut editor = MasterEditor::load(master_path, None, false, 500).unwrap();
        let cell = Cell {
            task: Some(TaskId(2)),
            column: Column::Name,
        };
        editor
            .commit_cell(cell, "Pending from master", None)
            .unwrap();
        plan.tasks[1].name = "Newer source revision".into();
        save_native(&source_path, &plan).unwrap();
        editor.save(None);
        assert!(editor.dirty());
        assert_eq!(open_native(&source_path).unwrap(), plan);
        let source = &editor.view.projects[&id.into()];
        assert_eq!(source.plan.tasks[1].name, "Pending from master");
        editor.revert_scope();
        assert!(!editor.dirty());
        assert_eq!(
            editor.view.projects[&id.into()].plan.tasks[1].name,
            "Newer source revision"
        );
    }
}
