use std::{
    collections::BTreeMap,
    sync::mpsc,
    time::{Duration, Instant},
};

use eframe::egui::{self, Context, Ui};
use jacaplan_core::{
    Command, Session, TaskId,
    master::{self, LinkedProject, ProjectId, Subproject},
    server_api::{
        CollaboratorPresence, EditorEdit, EditorSnapshot, PresenceActivity, PresenceMode,
        PresenceTarget, ProjectLinkEdit, ProjectSummary, SavedRevision, SharedMaster,
        SharedMasterDependency, SharedMasterDependencyEdit, SharedMasterEdits, SharedMasterSource,
        SharedMasterSourceEdit, SharedPoolEdit,
    },
    shared_master::SharedMasterSchedule,
};
use reqwest::Method;

use super::{
    App,
    grid::{Cell, GridAccess, TaskGrid, cell_command, cell_editable},
    hosted_dependencies::DependencyEditor,
    hosted_pool::{PoolEditor, resource_table},
};
use crate::{
    Column, menu,
    server_client::{PROJECT_UNAVAILABLE, SIGN_IN_REQUIRED},
    workspace::{self, EditorConnection, Workspace, poll, start_request},
};

#[derive(Clone, Copy, Eq, PartialEq)]
enum Page {
    Projects,
    Dependencies,
    Pool,
}

enum Action {
    Back,
    Open(String, Box<EditorSnapshot>, Option<TaskId>),
}

pub(crate) struct HostedMaster {
    connection: EditorConnection,
    plan_project: Option<String>,
    snapshot: Option<SharedMaster>,
    selected: Option<String>,
    grid: TaskGrid,
    schedule: Option<Result<SharedMasterSchedule, String>>,
    dependency_editor: DependencyEditor,
    page: Page,
    pool_editor: PoolEditor,
    presence: Option<Workspace>,
    change: Option<SharedMasterSourceEdit>,
    reading: Option<mpsc::Receiver<Result<SharedMaster, String>>>,
    saving: Option<mpsc::Receiver<Result<SharedMaster, String>>>,
    next_read: Instant,
    available_projects: Option<Vec<ProjectSummary>>,
    loading_projects: Option<mpsc::Receiver<Result<Vec<ProjectSummary>, String>>>,
    link_change: Option<mpsc::Receiver<Result<SavedRevision, String>>>,
    show_pool: bool,
    error: Option<String>,
}

impl HostedMaster {
    pub(crate) fn project_name(&self) -> Option<&str> {
        self.snapshot
            .as_ref()
            .map(|master| master.project.name.as_str())
    }

    fn new(connection: EditorConnection, plan_project: Option<String>) -> Self {
        Self {
            connection,
            plan_project,
            snapshot: None,
            selected: None,
            grid: TaskGrid::default(),
            schedule: None,
            dependency_editor: DependencyEditor::default(),
            page: Page::Projects,
            pool_editor: PoolEditor::default(),
            presence: None,
            change: None,
            reading: None,
            saving: None,
            next_read: Instant::now(),
            available_projects: None,
            loading_projects: None,
            link_change: None,
            show_pool: false,
            error: None,
        }
    }

    fn dirty(&self) -> bool {
        self.grid.dirty()
            || self.change.is_some()
            || self.saving.is_some()
            || self.link_change.is_some()
    }

    fn path(&self) -> String {
        format!("/projects/{}/master", self.connection.project)
    }

    fn selected_source(&self) -> Option<&SharedMasterSource> {
        let selected = self.selected.as_ref()?;
        self.snapshot
            .as_ref()?
            .sources
            .iter()
            .find(|source| &source.project == selected)
    }

    fn select(&mut self, ctx: &Context, project: Option<String>) {
        self.selected = project;
        self.grid = TaskGrid::default();
        self.show_pool = false;
        if let Some(previous) = self.presence.take() {
            previous.leave();
        }
        if !self.uses_plan_presence()
            && let Some(source) = self.selected_source()
        {
            let connection = EditorConnection {
                server: self.connection.server.clone(),
                project: source.project.clone(),
            };
            match Workspace::open(connection, &source.editor) {
                Ok(presence) => self.presence = Some(presence),
                Err(error) => self.error = Some(error),
            }
        }
        ctx.request_repaint();
    }

    fn accept(&mut self, ctx: &Context, mut snapshot: SharedMaster) {
        let previous = self.selected_source();
        let current = snapshot
            .sources
            .iter_mut()
            .find(|source| Some(&source.project) == self.selected.as_ref());
        let reset = match (previous, current) {
            (Some(previous), Some(current)) if previous.editor.access == current.editor.access => {
                if self.grid.edit.is_some() {
                    // Keep the same edit base until the server can merge the submitted change.
                    current.editor = previous.editor.clone();
                }
                false
            }
            (None, None) => self.selected.is_some() || !snapshot.sources.is_empty(),
            _ => true,
        };
        if self.snapshot.as_ref().is_none_or(|previous| {
            previous.sources != snapshot.sources
                || previous.own_editor != snapshot.own_editor
                || previous.dependencies != snapshot.dependencies
                || previous.pool != snapshot.pool
        }) {
            self.schedule = None;
        }
        self.snapshot = Some(snapshot);
        if reset {
            self.change = None;
            let selected = self
                .selected_source()
                .map(|source| source.project.clone())
                .or_else(|| {
                    self.snapshot
                        .as_ref()?
                        .sources
                        .first()
                        .map(|source| source.project.clone())
                });
            self.select(ctx, selected);
        }
    }

    fn reject(&mut self, ctx: &Context, error: String) {
        if error == PROJECT_UNAVAILABLE || error == SIGN_IN_REQUIRED {
            self.snapshot = None;
            self.schedule = None;
            self.dependency_editor = DependencyEditor::default();
            self.pool_editor = PoolEditor::default();
            self.change = None;
            self.select(ctx, None);
        }
        self.error = Some(error);
    }

    fn tick(&mut self, ctx: &Context) {
        if let Some(result) = poll(&mut self.loading_projects) {
            match result {
                Ok(projects) => self.available_projects = Some(projects),
                Err(error) => self.error = Some(error),
            }
        }
        if let Some(result) = poll(&mut self.link_change) {
            self.next_read = Instant::now();
            if let Err(error) = result {
                self.error = Some(error);
            }
        }
        if let Some(result) = poll(&mut self.saving) {
            match result {
                Ok(snapshot) => {
                    self.error = None;
                    self.change = None;
                    self.accept(ctx, snapshot);
                }
                Err(error) => {
                    // Refresh link and area permissions before enabling a retry.
                    self.next_read = Instant::now();
                    self.error = Some(error);
                }
            }
        }
        if let Some(result) = poll(&mut self.reading) {
            match result {
                Ok(snapshot) => {
                    self.accept(ctx, snapshot);
                    if self
                        .snapshot
                        .as_ref()
                        .is_some_and(|master| !master.project.access.links.edit)
                    {
                        self.available_projects = None;
                    }
                    if self.error.as_deref() == Some(PROJECT_UNAVAILABLE) {
                        self.error = None;
                    }
                }
                Err(error) => self.reject(ctx, error),
            }
        }
        let now = Instant::now();
        if self.saving.is_none()
            && self.link_change.is_none()
            && self.reading.is_none()
            && now >= self.next_read
        {
            let server = self.connection.server.clone();
            let path = self.path();
            self.reading = Some(start_request(ctx, move || server.get(&path)));
            self.next_read = now + Duration::from_millis(1500);
        }
        let activity = self.grid_activity();
        if let Some(presence) = &mut self.presence
            && let Some(applied) = presence.tick(ctx, activity, false)
            && self
                .selected_source()
                .is_some_and(|source| source.editor.access != applied.snapshot.access)
        {
            // Do not keep rendering an old access-filtered plan while the master refreshes.
            self.snapshot = None;
            self.schedule = None;
            self.dependency_editor = DependencyEditor::default();
            self.pool_editor = PoolEditor::default();
            self.change = None;
            self.select(ctx, None);
            self.reading = None;
            self.saving = None;
            self.next_read = Instant::now();
        }
        ctx.request_repaint_after(Duration::from_millis(750));
    }

    fn uses_plan_presence(&self) -> bool {
        self.selected.is_some() && self.selected == self.plan_project
    }

    pub(crate) fn plan_activity(&self) -> PresenceActivity {
        if self.uses_plan_presence() {
            self.grid_activity()
        } else {
            PresenceActivity {
                mode: PresenceMode::Viewing,
                target: None,
            }
        }
    }

    fn grid_activity(&self) -> PresenceActivity {
        if self.page != Page::Projects {
            return PresenceActivity {
                mode: PresenceMode::Viewing,
                target: None,
            };
        }
        PresenceActivity {
            mode: if self.grid.edit.is_some() {
                PresenceMode::Editing
            } else {
                PresenceMode::Viewing
            },
            target: self.grid.selected.and_then(|cell| {
                Some(PresenceTarget::Task {
                    task: cell.task?,
                    column: Some(workspace::presence_column(cell.column)),
                })
            }),
        }
    }

    fn save(&mut self, ctx: &Context) {
        let Some(change) = self.change.clone() else {
            return;
        };
        let body = SharedMasterEdits {
            sources: vec![change],
        };
        let server = self.connection.server.clone();
        let path = self.path();
        // A response from a read started before the write must never replace its result.
        self.reading = None;
        self.saving = Some(start_request(ctx, move || {
            server.send(Method::PATCH, &path, &body)
        }));
    }

    fn change_dependency(&mut self, ctx: &Context, edit: SharedMasterDependencyEdit) {
        if let Some(link) = edit.link
            && let Some(master) = &self.snapshot
        {
            let mut preview = master.clone();
            preview.dependencies.retain(|current| {
                current.predecessor != edit.predecessor || current.successor != edit.successor
            });
            preview.dependencies.push(SharedMasterDependency {
                predecessor: edit.predecessor.clone(),
                successor: edit.successor.clone(),
                link,
            });
            if let Err(error) = SharedMasterSchedule::calculate(&preview) {
                self.error = Some(error);
                return;
            }
        }
        self.error = None;
        let server = self.connection.server.clone();
        let path = format!("{}/dependencies", self.path());
        self.reading = None;
        self.saving = Some(start_request(ctx, move || {
            server.send(Method::PUT, &path, &edit)
        }));
    }

    fn show(
        &mut self,
        ctx: &Context,
        can_leave_plan: bool,
        plan_workspace: Option<&Workspace>,
        title: &str,
        updates: &crate::updates::Updates,
    ) -> Option<Action> {
        self.tick(ctx);
        let mut action = None;
        crate::titlebar::show(ctx, title, updates, |ui| {
            if menu::command(ui, "Back to plan", !self.dirty()).clicked() {
                action = Some(Action::Back);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if self.saving.is_some() {
                    ui.spinner();
                    ui.label("Saving");
                } else {
                    let dirty = self.dirty();
                    menu::status(
                        ui,
                        if dirty {
                            "Unsaved changes"
                        } else {
                            "Shared master"
                        },
                        dirty,
                        true,
                    );
                }
                if self.saving.is_none() && self.change.is_some() {
                    if menu::command(ui, "Retry save", self.reading.is_none()).clicked() {
                        self.save(ctx);
                    }
                    if menu::command(ui, "Discard edit", true).clicked() {
                        self.change = None;
                        self.error = None;
                    }
                }
                ui.available_rect_before_wrap()
            })
            .inner
        });
        egui::TopBottomPanel::top("shared-master-tools").show(ctx, |ui| {
            if let Some(pool_readable) = self
                .snapshot
                .as_ref()
                .map(|m| m.project.access.resources.read)
            {
                ui.horizontal_wrapped(|ui| {
                    for (page, label) in [
                        (Page::Projects, "Projects"),
                        (Page::Dependencies, "Dependencies"),
                        (Page::Pool, "Resource pool"),
                    ] {
                        let readable = page != Page::Pool || pool_readable;
                        let response = ui.add_enabled(
                            readable && !self.dirty(),
                            egui::Button::selectable(self.page == page, label),
                        );
                        if response.clicked() {
                            self.grid.edit = None;
                            self.page = page;
                        }
                    }
                });
            }
            if let Some(error) = &self.error {
                ui.label(error);
            }
        });
        egui::CentralPanel::default().show(ctx, |ui| match self.page {
            Page::Dependencies if self.snapshot.is_some() => self.dependencies(ui),
            Page::Pool if self.snapshot.is_some() => self.pool(ui),
            _ => {
                if let Some(next) = self.show_projects(ui, can_leave_plan, plan_workspace) {
                    action = Some(next);
                }
            }
        });
        if let Some(presence) = &self.presence {
            presence.request_presence_repaint(ctx, self.grid_activity());
        }
        action
    }

    fn dependencies(&mut self, ui: &mut Ui) {
        let Some(master) = &self.snapshot else { return };
        let writable = master.project.access.links.edit && !self.dirty();
        let calculated = self
            .schedule
            .get_or_insert_with(|| SharedMasterSchedule::calculate(master));
        if let Err(error) = &calculated {
            ui.label(error.as_str());
        }
        match self
            .dependency_editor
            .show(ui, master, calculated.as_ref().ok(), writable)
        {
            Some(Ok(edit)) => self.change_dependency(ui.ctx(), edit),
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
    }

    fn pool(&mut self, ui: &mut Ui) {
        let Some(master) = &self.snapshot else { return };
        let access = master.project.access;
        if !access.resources.read {
            self.pool_editor = PoolEditor::default();
            ui.weak("You do not have access to shared resources in this project.");
            return;
        }
        let writable = access.links.edit && access.resources.edit && !self.dirty();
        let calculated = self
            .schedule
            .get_or_insert_with(|| SharedMasterSchedule::calculate(master));
        if let Err(error) = calculated {
            ui.label(error.as_str());
        }
        match self
            .pool_editor
            .show(ui, master, calculated.as_ref().ok(), writable)
        {
            Some(Ok(edit)) => self.change_pool(ui.ctx(), edit),
            Some(Err(error)) => self.error = Some(error),
            None => {}
        }
    }

    fn change_pool(&mut self, ctx: &Context, edit: SharedPoolEdit) {
        self.error = None;
        self.reading = None;
        let server = self.connection.server.clone();
        let path = format!("{}/pool", self.path());
        self.saving = Some(start_request(ctx, move || {
            server.send(Method::PUT, &path, &edit)
        }));
    }

    fn show_projects(
        &mut self,
        ui: &mut Ui,
        can_leave_plan: bool,
        plan_workspace: Option<&Workspace>,
    ) -> Option<Action> {
        if self.snapshot.is_none() {
            if self.error.is_none() {
                ui.spinner();
                ui.label("Loading linked projects");
            }
            return None;
        }
        ui.heading("Linked projects");
        self.link_controls(ui);
        let master = self.snapshot.as_ref()?;
        if master.sources.is_empty() {
            ui.label("No linked projects are available.");
            return None;
        }
        let mut selected = None;
        egui::ScrollArea::vertical()
            .id_salt("shared-master-projects")
            .max_height(100.0)
            .show(ui, |ui| {
                for source in &master.sources {
                    let label = &source.editor.plan.name;
                    let response = ui.add_enabled(
                        !self.dirty(),
                        egui::Button::selectable(
                            self.selected.as_ref() == Some(&source.project),
                            label,
                        ),
                    );
                    if response.clicked() {
                        selected = Some(source.project.clone());
                    }
                }
            });
        if let Some(selected) = selected.filter(|selected| self.selected.as_ref() != Some(selected))
        {
            self.select(ui.ctx(), Some(selected));
        }
        let source = self.selected_source()?.clone();
        ui.separator();
        let mut open = false;
        ui.horizontal(|ui| {
            open = menu::command(ui, "Open linked plan", !self.dirty() && can_leave_plan).clicked();
            if let Some(presence) = self.presence.as_ref().or_else(|| {
                plan_workspace.filter(|workspace| workspace.project() == source.project)
            }) {
                for peer in &presence.participants {
                    let mode = match peer.activity.mode {
                        PresenceMode::Editing => "editing",
                        PresenceMode::Viewing => "viewing",
                    };
                    ui.label(format!("{} · {mode}", peer.display_name));
                }
            }
        });
        if open {
            return Some(Action::Open(
                source.project,
                Box::new(source.editor),
                self.grid.selected.and_then(|cell| cell.task),
            ));
        }
        if source.shared_resources {
            ui.checkbox(&mut self.show_pool, "Show shared resources");
        } else {
            self.show_pool = false;
        }
        if self.show_pool {
            egui::ScrollArea::both()
                .id_salt(("linked-resource-table", &source.project))
                .show(ui, |ui| resource_table(ui, &source.editor.plan));
        } else if source.editor.access.tasks.read {
            let plan_peers = plan_workspace
                .filter(|workspace| workspace.project() == source.project)
                .map_or(&[][..], |workspace| workspace.participants.as_slice());
            self.show_grid(ui, source, plan_peers);
        } else {
            ui.weak("You do not have access to tasks in this linked project.");
        }
        None
    }

    fn link_controls(&mut self, ui: &mut Ui) {
        let Some(master) = &self.snapshot else { return };
        let can_edit =
            master.project.access.links.edit && !self.dirty() && self.link_change.is_none();
        let selected = self.selected_source();
        let mut load_projects = false;
        let mut link_change = None;
        ui.horizontal(|ui| {
            if menu::command(
                ui,
                "Link a project",
                can_edit && self.loading_projects.is_none(),
            )
            .clicked()
            {
                load_projects = true;
            }
            if let Some(source) = selected {
                if menu::command(ui, "Remove link", can_edit).clicked() {
                    link_change = Some((source.project.clone(), None));
                }
                let can_share = can_edit
                    && master.project.access.resources.read
                    && source.editor.access.resources.read;
                let mut share = source.shared_resources;
                if ui
                    .add_enabled(
                        can_share,
                        egui::Checkbox::new(&mut share, "Share resource pool"),
                    )
                    .changed()
                {
                    link_change = Some((source.project.clone(), Some(share)));
                }
            }
        });
        if load_projects {
            let server = self.connection.server.clone();
            self.loading_projects = Some(start_request(ui.ctx(), move || server.get("/projects")));
            self.error = None;
        }
        if let Some(projects) = &self.available_projects {
            ui.add_enabled_ui(can_edit, |ui| {
                let mut has_candidates = false;
                for project in projects.iter().filter(|project| {
                    project.id != master.project.id
                        && project.access.links.read
                        && !master
                            .sources
                            .iter()
                            .any(|source| source.project == project.id)
                }) {
                    has_candidates = true;
                    if menu::command(ui, &format!("Link {}", project.name), true).clicked() {
                        link_change = Some((project.id.clone(), Some(false)));
                    }
                }
                if !has_candidates {
                    ui.weak("No other projects are available to link.");
                }
            });
            if menu::command(ui, "Close project list", true).clicked() {
                self.available_projects = None;
            }
        }
        if let Some((project, share_resources)) = link_change {
            let request = ProjectLinkEdit {
                expected_revision: master.revision,
                share_resources,
            };
            let server = self.connection.server.clone();
            let path = format!("/projects/{}/links/{project}", self.connection.project);
            self.reading = None;
            self.error = None;
            self.available_projects = None;
            self.link_change = Some(start_request(ui.ctx(), move || {
                server.send(Method::PUT, &path, &request)
            }));
        }
    }

    fn show_grid(
        &mut self,
        ui: &mut Ui,
        source: SharedMasterSource,
        plan_peers: &[CollaboratorPresence],
    ) {
        let plan = &source.editor.plan;
        let Some(master) = &self.snapshot else { return };
        let calculated = self
            .schedule
            .get_or_insert_with(|| SharedMasterSchedule::calculate(master));
        let linked = match calculated {
            Ok(schedule) => schedule.projects.get(&source.project).cloned(),
            Err(error) => {
                ui.label(format!("Cross-project schedule unavailable · {error}"));
                schedule(plan).ok()
            }
        };
        let Some(linked) = linked else {
            ui.label("The linked plan schedule is unavailable.");
            return;
        };
        let access = source.editor.access;
        let span = if access.can_read_schedule() {
            linked.start().zip(linked.finish())
        } else {
            None
        };
        let editable = self.change.is_none() && access.tasks.edit && self.link_change.is_none();
        let collaborators = self
            .presence
            .as_ref()
            .map_or(plan_peers, |workspace| workspace.participants.as_slice());
        let controls = GridAccess {
            editable,
            shared: Some(access),
            collaborators,
        };
        let result = self.grid.show(ui, plan, &linked, span, controls);
        if let Some(paste) = result.paste {
            match paste.and_then(|command| edit_source(&source.editor, &linked, command)) {
                Ok(Some((edit, _))) => {
                    self.change = Some(SharedMasterSourceEdit {
                        project: source.project,
                        edit,
                    });
                    self.error = None;
                    self.save(ui.ctx());
                }
                Ok(None) => self.error = None,
                Err(error) => self.error = Some(error),
            }
            return;
        }
        if result.commit
            && let Some(mut draft) = self.grid.edit.take()
            && draft.dirty()
        {
            match edit_cell(&source.editor, &linked, draft.cell, &draft.text, draft.gap) {
                Ok(Some((edit, added))) => {
                    if let Some(task) = added {
                        self.grid.select(
                            Cell {
                                task: Some(task),
                                column: Column::Name,
                            },
                            None,
                        );
                    }
                    self.change = Some(SharedMasterSourceEdit {
                        project: source.project,
                        edit,
                    });
                    self.error = None;
                    self.save(ui.ctx());
                }
                Ok(None) => self.error = None,
                Err(error) => {
                    self.error = Some(error);
                    draft.refocus();
                    self.grid.edit = Some(draft);
                    return;
                }
            }
        }
        if let Some(step) = result.step {
            self.grid.move_cursor(
                plan,
                GridAccess {
                    editable,
                    shared: Some(access),
                    collaborators: &[],
                },
                step,
            );
        }
        if let Some((cell, focus, display)) = result.select {
            self.grid.select_pointer(plan, cell, display, result.extend);
            if let Some(focus) = focus.filter(|_| editable && self.change.is_none()) {
                self.grid.start(
                    plan,
                    &linked,
                    cell,
                    None,
                    focus,
                    workspace::can_edit_column(access, cell.column),
                );
            }
        }
    }
}

fn schedule(plan: &jacaplan_core::Plan) -> Result<LinkedProject, String> {
    let key = ProjectId(1).into();
    let projects = BTreeMap::from([(
        key,
        Subproject {
            plan: plan.clone(),
            sharing: Default::default(),
            pool: None,
        },
    )]);
    master::calculate(projects, &[], &BTreeMap::new())
        .map_err(|error| error.to_string())?
        .projects
        .pop_first()
        .map(|(_, project)| project)
        .ok_or_else(|| "The linked plan schedule is unavailable.".into())
}

fn edit_cell(
    snapshot: &EditorSnapshot,
    linked: &LinkedProject,
    cell: Cell,
    text: &str,
    gap: Option<crate::table::TaskGap>,
) -> Result<Option<(EditorEdit, Option<TaskId>)>, String> {
    let plan = &snapshot.plan;
    if !snapshot.access.tasks.edit
        || !workspace::can_edit_column(snapshot.access, cell.column)
        || !cell_editable(plan, cell)
    {
        return Err("This cell is read-only.".into());
    }
    let command = cell_command(plan, linked, cell, text, gap)?;
    let Some(command) = command else {
        return Ok(None);
    };
    edit_source(snapshot, linked, command)
}

fn edit_source(
    snapshot: &EditorSnapshot,
    linked: &LinkedProject,
    command: Command,
) -> Result<Option<(EditorEdit, Option<TaskId>)>, String> {
    let plan = &snapshot.plan;
    let mut session = Session::new(plan.clone()).map_err(|error| error.to_string())?;
    let added = linked
        .edit_source(&mut session, command)
        .map_err(|error| error.to_string())?;
    let edited = session.plan();
    Ok((edited != plan).then(|| {
        (
            EditorEdit {
                base: plan.clone(),
                edited: edited.clone(),
            },
            added,
        )
    }))
}

impl App {
    pub(crate) fn show_shared_links(&mut self, ctx: &Context, connection: EditorConnection) {
        if !self.finish_edit() || !self.finish_table_edit() {
            return;
        }
        let plan_project = self
            .workspace
            .as_ref()
            .map(|workspace| workspace.project().to_owned());
        self.shared_master = Some(HostedMaster::new(connection, plan_project));
        ctx.request_repaint();
    }

    pub(crate) fn draw_shared_links(&mut self, ctx: &Context) -> bool {
        let can_leave_plan = !self.dirty();
        if self.shared_master.is_none() {
            return false;
        }
        let title = self.window_caption(false);
        let master = self.shared_master.as_mut().unwrap();
        if ctx.input(|input| input.viewport().close_requested()) && master.dirty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            master.error = Some("Save or discard your linked project edit before closing.".into());
        }
        match master.show(
            ctx,
            can_leave_plan,
            self.workspace.as_ref(),
            &title,
            &self.updates,
        ) {
            Some(Action::Back) => {
                if let Some(presence) = master.presence.take() {
                    presence.leave();
                }
                self.shared_master = None;
            }
            Some(Action::Open(project, snapshot, task)) => {
                if let Some(presence) = master.presence.take() {
                    presence.leave();
                }
                let parent = master.connection.clone();
                let connection = EditorConnection {
                    server: parent.server.clone(),
                    project,
                };
                self.shared_master = None;
                self.open_workspace(ctx, connection, *snapshot);
                self.shared_master_parent = Some(parent);
                if let Some(task) = task.filter(|task| self.session.plan().index(*task).is_some()) {
                    self.selected = Some(task);
                    self.scroll_to = true;
                }
            }
            None => {}
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jacaplan_core::{
        Plan,
        server_api::{AreaAccess, ProjectAccess},
    };

    #[test]
    fn shared_master_opens_the_selected_task_in_the_normal_shared_editor() {
        let ctx = Context::default();
        crate::configure(&ctx);
        let mut app = App::new();
        let connection = EditorConnection {
            project: "10".into(),
            server: crate::server_client::Server::offline_test(),
        };
        let root = EditorSnapshot {
            revision: 1,
            access: ProjectAccess::OWNER,
            plan: Plan::new("Shared master schedule", Default::default()),
        };
        app.open_workspace(&ctx, connection, root);
        app.workspace.as_mut().unwrap().defer_test_heartbeat();
        crate::tests::frame(&mut app, &ctx, Vec::new());
        crate::tests::click_label(&mut app, &ctx, "File");
        crate::tests::click_label(&mut app, &ctx, "Master project…");

        let mut source = Session::new(Plan::new("Linked plan", Default::default())).unwrap();
        let task = source
            .execute(Command::AddLinked {
                name: "Selected task".into(),
                duration: jacaplan_core::WorkDuration::DAY.into(),
                predecessors: Vec::new(),
                after: None,
            })
            .unwrap()
            .unwrap();
        let master = app.shared_master.as_mut().unwrap();
        master.accept(
            &ctx,
            SharedMaster {
                project: ProjectSummary {
                    id: "10".into(),
                    name: "Shared master schedule".into(),
                    access: ProjectAccess::OWNER,
                    can_delete: false,
                },
                revision: 1,
                own_editor: None,
                dependencies: Vec::new(),
                pool: None,
                sources: vec![SharedMasterSource {
                    project: "20".into(),
                    shared_resources: false,
                    editor: EditorSnapshot {
                        revision: 2,
                        access: ProjectAccess::OWNER,
                        plan: source.plan().clone(),
                    },
                }],
            },
        );
        master.next_read = Instant::now() + Duration::from_secs(60);
        master.presence.as_mut().unwrap().defer_test_heartbeat();
        master.grid.selected = Some(Cell {
            task: Some(task),
            column: Column::Name,
        });
        crate::tests::click_label(&mut app, &ctx, "Dependencies");
        assert!(app.shared_master.as_ref().unwrap().page == Page::Dependencies);
        let dependencies = crate::tests::frame(&mut app, &ctx, Vec::new());
        assert!(dependencies.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Text(text)
                if text.galley.job.text == "Cross-project dependencies")
        }));
        crate::tests::click_label(&mut app, &ctx, "Resource pool");
        assert!(app.shared_master.as_ref().unwrap().page == Page::Pool);
        crate::tests::click_label(&mut app, &ctx, "Projects");
        assert!(app.shared_master.as_ref().unwrap().page == Page::Projects);
        crate::tests::click_label(&mut app, &ctx, "Open linked plan");
        assert!(app.shared_master.is_none());
        assert_eq!(app.workspace.as_ref().unwrap().connection().project, "20");
        assert_eq!(app.selected, Some(task));
        assert_eq!(app.session.plan().name, "Linked plan");
        assert_eq!(app.shared_master_parent.as_ref().unwrap().project, "10");
    }
    #[test]
    fn linked_grid_enforces_area_access_and_updates_a_task_through_the_engine() {
        let plan = Plan::new("Linked source", Default::default());
        let mut snapshot = EditorSnapshot {
            revision: 1,
            access: ProjectAccess::OWNER,
            plan,
        };
        let new = Cell {
            task: None,
            column: Column::Name,
        };
        let initial = schedule(&snapshot.plan).unwrap();
        let (edit, added) = edit_cell(&snapshot, &initial, new, "Draft scope", None)
            .unwrap()
            .unwrap();
        let task = Some(added.unwrap());
        snapshot.plan = edit.edited;
        snapshot.access.tasks = AreaAccess {
            read: true,
            edit: false,
        };
        let linked = schedule(&snapshot.plan).unwrap();
        let name = Cell {
            task,
            column: Column::Name,
        };
        assert!(edit_cell(&snapshot, &linked, name, "Renamed", None).is_err());
        snapshot.access.tasks.edit = true;
        snapshot.access.resources = AreaAccess {
            read: true,
            edit: false,
        };
        let progress = Cell {
            task,
            column: Column::Progress,
        };
        assert!(edit_cell(&snapshot, &linked, progress, "50", None).is_err());
        let (edit, _) = edit_cell(&snapshot, &linked, name, "Renamed", None)
            .unwrap()
            .unwrap();
        assert_eq!(edit.base.tasks[0].name, "Draft scope");
        assert_eq!(edit.edited.tasks[0].name, "Renamed");
    }
}
