use std::{
    collections::BTreeMap,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use eframe::egui::{Context, Painter, Response, Stroke, StrokeKind, pos2};
#[cfg(target_arch = "wasm32")]
use http::Method;
use jacaplan_core::{
    Plan, ResourceId, TaskId,
    server_api::{
        CollaboratorPresence, EditorEdit, EditorSnapshot, PoolAssignmentEdit, PoolResourceOption,
        PresenceActivity, PresenceAtRevision, PresenceMode, PresenceResponse, PresenceTarget,
        PresenceUpdate, ProjectAccess,
    },
};
#[cfg(not(target_arch = "wasm32"))]
use reqwest::Method;

use crate::server_client::{
    CONNECTION_UNAVAILABLE, PROJECT_UNAVAILABLE, SAVE_CONFLICT, SERVER_TEMPORARILY_UNAVAILABLE,
    SIGN_IN_REQUIRED, Server,
};

const HEARTBEAT_INTERVAL: Duration = Duration::from_millis(750);
const PRESENCE_CHANGE_INTERVAL: Duration = Duration::from_millis(150);

#[derive(Clone)]
pub(super) struct EditorConnection {
    pub server: Server,
    pub project: String,
}

pub(super) struct Workspace {
    connection: EditorConnection,
    session: String,
    revision: u64,
    access: ProjectAccess,
    next_heartbeat: Instant,
    last_presence: Option<(Instant, PresenceActivity)>,
    presence_revision: Option<u64>,
    presence_detail: PresenceDetail,
    heartbeat: Option<mpsc::Receiver<Result<Update, String>>>,
    ignore_heartbeat: bool,
    saving: Option<SaveRequest>,
    pool_save_result: Option<Result<(), String>>,
    retry_save_on_reconnect: bool,
    pub(super) connection_error: Option<String>,
    reload: Option<mpsc::Receiver<Result<EditorSnapshot, String>>>,
    reload_mode: Option<ReloadMode>,
    retried_additions: bool,
    revoked: bool,
    pub(super) participants: Vec<CollaboratorPresence>,
    pub(super) error: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ReloadMode {
    Replace,
    KeepCompatible,
    RetryAdditions,
}

pub(super) struct TaskHighlights<'a>(BTreeMap<TaskId, Vec<&'a CollaboratorPresence>>);

impl<'a> TaskHighlights<'a> {
    pub(super) fn new(workspace: Option<&'a Workspace>) -> Self {
        let mut by_task = BTreeMap::<_, Vec<_>>::new();
        if let Some(workspace) = workspace {
            for peer in &workspace.participants {
                if let Some(target) = peer.activity.target
                    && target.can_view(workspace.access())
                    && let Some(task) = target.task()
                {
                    by_task.entry(task).or_default().push(peer);
                }
            }
        }
        Self(by_task)
    }

    pub(super) fn paint(&self, painter: &Painter, response: &Response, task: TaskId) {
        if let Some(peers) = self.0.get(&task) {
            paint_presence(painter, response, peers.iter().copied());
        }
    }

    pub(super) fn paint_booking(
        &self,
        painter: &Painter,
        response: &Response,
        task: TaskId,
        resource: Option<ResourceId>,
    ) {
        if let Some(peers) = self.0.get(&task) {
            paint_presence(
                painter,
                response,
                peers
                    .iter()
                    .copied()
                    .filter(|peer| match peer.activity.target {
                        Some(PresenceTarget::Booking {
                            resource: selected, ..
                        }) => selected == resource,
                        Some(PresenceTarget::Assignment {
                            resource: selected, ..
                        }) => Some(selected) == resource,
                        _ => true,
                    }),
            );
        }
    }
}

pub(super) fn paint_presence<'a>(
    painter: &Painter,
    response: &Response,
    peers: impl Iterator<Item = &'a CollaboratorPresence> + Clone,
) {
    if response.rect.width() < 7.0 || response.rect.height() < 7.0 || peers.clone().next().is_none()
    {
        return;
    }
    let palette = crate::theme::Palette::current(painter.ctx());
    let editing = peers
        .clone()
        .any(|peer| peer.activity.mode == PresenceMode::Editing);
    let color = if editing {
        palette.accent
    } else {
        palette.task_bar
    };
    let rect = response.rect.shrink(1.5);
    painter.rect_stroke(rect, 3.0, Stroke::new(1.5_f32, color), StrokeKind::Inside);
    let marker = pos2(rect.right() - 5.0, rect.top() + 5.0);
    if editing {
        painter.circle_filled(marker, 2.7, color);
    } else {
        painter.circle_stroke(marker, 2.7, Stroke::new(1.2_f32, color));
    }
    if response.hovered() {
        let tooltip = peers
            .map(|peer| {
                let activity = match peer.activity.mode {
                    PresenceMode::Viewing => "viewing",
                    PresenceMode::Editing => "editing",
                };
                format!("{} is {activity}", peer.display_name)
            })
            .collect::<Vec<_>>()
            .join("\n");
        response.clone().on_hover_text(tooltip);
    }
}

pub(super) enum DraftChoice {
    Keep,
    Discard,
}

pub(super) fn merge_draft_field<T: Eq>(
    current: &mut T,
    original: &T,
    draft: T,
) -> Result<(), &'static str> {
    if &draft != original {
        if &*current != original && *current != draft {
            return Err(
                "A collaborator changed the same field. Reopen the editor to see the shared value.",
            );
        }
        *current = draft;
    }
    Ok(())
}

pub(super) fn refresh_draft_field<T: Clone + Eq>(
    draft: &mut T,
    original: &mut T,
    current: &T,
) -> bool {
    if draft == original || draft == current {
        draft.clone_from(current);
        original.clone_from(current);
    }
    original != current
}

pub(super) struct DialogHighlights<'a, T> {
    pub(super) focused: Option<T>,
    peers: Vec<(T, &'a CollaboratorPresence)>,
}

impl<'a, T: Eq> DialogHighlights<'a, T> {
    pub(super) fn new(
        workspace: Option<&'a Workspace>,
        identify: impl Fn(PresenceTarget) -> Option<T>,
    ) -> Self {
        let peers = workspace.map_or_else(Vec::new, |workspace| {
            workspace
                .participants
                .iter()
                .filter_map(|peer| {
                    let target = peer
                        .activity
                        .target
                        .filter(|target| target.can_view(workspace.access()))?;
                    identify(target).map(|field| (field, peer))
                })
                .collect()
        });
        Self {
            focused: None,
            peers,
        }
    }

    pub(super) fn field(&mut self, field: T, response: Response) -> Response {
        let peers = self
            .peers
            .iter()
            .filter_map(|(key, peer)| (key == &field).then_some(*peer));
        if peers.clone().next().is_some() {
            let painter = response
                .ctx
                .layer_painter(response.layer_id)
                .with_clip_rect(response.interact_rect);
            paint_presence(&painter, &response, peers);
        }
        if response.enabled()
            && (response.has_focus()
                || response.dragged()
                || response.clicked()
                || eframe::egui::ComboBox::is_open(&response.ctx, response.id))
        {
            self.focused = Some(field);
        }
        response
    }
}

impl<T> Default for DialogHighlights<'_, T> {
    fn default() -> Self {
        Self {
            focused: None,
            peers: Vec::new(),
        }
    }
}

pub(super) fn draft_conflict_controls(
    ui: &mut eframe::egui::Ui,
    draft: &str,
    current: Option<&str>,
) -> Option<DraftChoice> {
    ui.horizontal_wrapped(|ui| {
        if let Some(current) = current {
            let current = if current.is_empty() {
                "(empty)"
            } else {
                current
            };
            ui.label(format!(
                "A collaborator changed this cell. Shared value: {current}"
            ));
            if ui.button("Use my value").clicked() {
                Some(DraftChoice::Keep)
            } else {
                ui.button("Use shared value")
                    .clicked()
                    .then_some(DraftChoice::Discard)
            }
        } else {
            ui.label("The cell you were editing is unavailable in this view.");
            if ui.button("Copy my draft").clicked() {
                ui.ctx().copy_text(draft.to_owned());
            }
            ui.button("Discard draft")
                .clicked()
                .then_some(DraftChoice::Discard)
        }
    })
    .inner
}

pub(super) struct AppliedSnapshot {
    pub snapshot: EditorSnapshot,
    pub submitted: Option<Plan>,
}

struct SaveRequest {
    submitted: Plan,
    pool_assignment: bool,
    response: Option<mpsc::Receiver<Result<EditorSnapshot, String>>>,
}

enum Update {
    Presence(PresenceResponse, Option<EditorSnapshot>, PresenceDetail),
}

#[derive(Clone, Copy)]
enum PresenceDetail {
    Revision,
    Controls,
    Detailed,
    Summary,
}

impl PresenceDetail {
    fn suffix(self) -> &'static str {
        match self {
            Self::Revision => "/presence/revision",
            Self::Controls => "/presence/controls",
            Self::Detailed => "/presence/detail",
            Self::Summary => "/presence",
        }
    }

    fn fallback(self) -> Option<Self> {
        match self {
            Self::Revision => Some(Self::Controls),
            Self::Controls => Some(Self::Detailed),
            Self::Detailed => Some(Self::Summary),
            Self::Summary => None,
        }
    }

    fn activity(self, activity: PresenceActivity) -> PresenceActivity {
        match self {
            Self::Revision | Self::Controls => activity,
            Self::Detailed => activity.without_controls(),
            Self::Summary => activity.basic(),
        }
    }
}

impl Workspace {
    pub(super) fn open(
        connection: EditorConnection,
        snapshot: &EditorSnapshot,
    ) -> Result<Self, String> {
        let mut random = [0_u8; 16];
        getrandom::fill(&mut random).map_err(|_| "Could not start a collaboration session.")?;
        let session = random.iter().map(|byte| format!("{byte:02x}")).collect();
        let presence_detail = if connection.server.config().revision_presence {
            PresenceDetail::Revision
        } else {
            PresenceDetail::Controls
        };
        Ok(Self {
            connection,
            session,
            revision: snapshot.revision,
            access: snapshot.access,
            next_heartbeat: Instant::now(),
            last_presence: None,
            presence_revision: None,
            presence_detail,
            heartbeat: None,
            ignore_heartbeat: false,
            saving: None,
            pool_save_result: None,
            retry_save_on_reconnect: false,
            connection_error: None,
            reload: None,
            reload_mode: None,
            retried_additions: false,
            revoked: false,
            participants: Vec::new(),
            error: None,
        })
    }

    #[cfg(test)]
    pub(super) fn defer_test_heartbeat(&mut self) {
        self.next_heartbeat = Instant::now() + Duration::from_secs(3600);
        self.last_presence = None;
    }

    #[cfg(test)]
    pub(super) fn resume_test_heartbeat(&mut self) {
        self.next_heartbeat = Instant::now();
    }

    pub(super) fn connection(&self) -> EditorConnection {
        self.connection.clone()
    }

    pub(super) fn project(&self) -> &str {
        &self.connection.project
    }

    pub(super) fn access(&self) -> ProjectAccess {
        self.access
    }

    pub(super) fn supports_procurement(&self) -> bool {
        self.connection.server.config().procurement
    }

    pub(super) fn supports_project_details(&self) -> bool {
        self.connection.server.config().shared_project_details
    }

    pub(super) fn supports_engineering(&self) -> bool {
        self.connection.server.config().engineering_relationships
    }

    pub(super) fn supports_outcomes(&self) -> bool {
        self.supports_engineering() && self.connection.server.config().engineering_outcomes
    }

    pub(super) fn supports_stage_gates(&self) -> bool {
        self.supports_outcomes() && self.connection.server.config().engineering_stage_gates
    }

    pub(super) fn supports_configurations(&self) -> bool {
        self.supports_engineering() && self.connection.server.config().engineering_configurations
    }

    pub(super) fn supports_supplier_flow(&self) -> bool {
        self.supports_project_details() && self.connection.server.config().supplier_flow
    }

    pub(super) fn supports_prototype_builds(&self) -> bool {
        self.supports_configurations()
            && self.supports_supplier_flow()
            && self.connection.server.config().prototype_builds
    }

    pub(super) fn supports_requirements(&self) -> bool {
        self.supports_engineering() && self.connection.server.config().requirements_traceability
    }

    pub(super) fn supports_verification(&self) -> bool {
        self.supports_requirements()
            && self.supports_configurations()
            && self.connection.server.config().verification_evidence
    }

    pub(super) fn supports_change_impact(&self) -> bool {
        self.supports_verification()
            && self.supports_prototype_builds()
            && self.connection.server.config().engineering_change_impact
    }

    pub(super) fn supports_recovery_scenarios(&self) -> bool {
        self.connection.server.config().recovery_scenarios
    }

    pub(super) fn supports_facilities(&self) -> bool {
        self.connection.server.config().facility_capacity
    }

    pub(super) fn supports_learning(&self) -> bool {
        self.supports_stage_gates() && self.connection.server.config().engineering_learning
    }

    pub(super) fn supports_github_refresh(&self) -> bool {
        self.connection.server.config().github_refresh
    }

    pub(super) fn supports_schedule_risk(&self) -> bool {
        self.connection.server.config().schedule_risk
    }

    pub(super) fn supports_build_costs(&self) -> bool {
        self.connection.server.config().build_costs
    }
    pub(super) fn supports_manufacturing_handover(&self) -> bool {
        self.connection.server.config().manufacturing_handover
    }

    pub(super) fn saving(&self) -> bool {
        self.saving.is_some()
    }

    pub(super) fn waiting_to_retry_save(&self) -> bool {
        self.retry_save_on_reconnect
    }

    pub(super) fn reload(&mut self, ctx: &Context, mode: ReloadMode) {
        if self.saving() || self.reload.is_some() || self.revoked {
            return;
        }
        let server = self.connection.server.clone();
        let path = format!("/projects/{}/editor", self.connection.project);
        self.reload_mode = Some(mode);
        self.reload = Some(start_request(ctx, move || server.get(&path)));
        if mode == ReloadMode::RetryAdditions {
            self.retried_additions = true;
            self.error = None;
        }
    }

    pub(super) fn take_reload_mode(&mut self) -> Option<ReloadMode> {
        self.reload_mode.take()
    }

    pub(super) fn retry_added_rows(&mut self, ctx: &Context, base: &Plan, edited: &Plan) {
        if self.retried_additions || self.error.as_deref() != Some(SAVE_CONFLICT) {
            return;
        }
        let has_new_rows = edited.tasks.len() > base.tasks.len()
            && edited.tasks.starts_with(&base.tasks)
            || edited.backlog.items().len() > base.backlog.items().len()
                && edited.backlog.items().starts_with(base.backlog.items())
            || edited
                .resources
                .pool
                .keys()
                .any(|id| !base.resources.pool.contains_key(id));
        if has_new_rows {
            self.reload(ctx, ReloadMode::RetryAdditions);
        }
    }

    pub(super) fn save(&mut self, ctx: &Context, base: &Plan, edited: &Plan) {
        if self.saving()
            || self.reload.is_some()
            || self.revoked
            || self.retry_save_on_reconnect
            || base == edited
        {
            return;
        }
        if base.engineering != edited.engineering && !self.supports_engineering() {
            self.error = Some("Update the project server to save engineering relationships. Your draft is still open.".into());
            return;
        }
        if base.scenarios != edited.scenarios && !self.supports_recovery_scenarios() {
            self.error = Some("Update the project server to save named recovery scenarios. Your draft is still open.".into());
            return;
        }
        if base.resources != edited.resources
            && (base.resources.has_facility_details() || edited.resources.has_facility_details())
            && !self.supports_facilities()
        {
            self.error = Some("Update the project server to save facility reservations and capability requirements. Your draft is still open.".into());
            return;
        }
        if base.engineering != edited.engineering
            && (base.engineering.has_outcome_data() || edited.engineering.has_outcome_data())
            && !self.connection.server.config().engineering_outcomes
        {
            self.error = Some("Update the project server to save engineering outcomes and release targets. Your draft is still open.".into());
            return;
        }
        if base.engineering.gates() != edited.engineering.gates()
            && !self.connection.server.config().engineering_stage_gates
        {
            self.error = Some(
                "Update the project server to save stage gates. Your draft is still open.".into(),
            );
            return;
        }
        if base.engineering.handovers() != edited.engineering.handovers()
            && !self.supports_manufacturing_handover()
        {
            self.error = Some("Update the project server to save manufacturing handover. Your draft is still open.".into());
            return;
        }
        if base.engineering.configurations() != edited.engineering.configurations()
            && !self.connection.server.config().engineering_configurations
        {
            self.error = Some("Update the project server to save prototype configurations. Your draft is still open.".into());
            return;
        }
        if base.engineering != edited.engineering
            && let Err(reason) = edited.engineering.check_history(&base.engineering)
        {
            use jacaplan_core::engineering::HistoryViolation::*;
            let message = match reason {
                GateDecision => {
                    "Shared gate decisions remain in the history. Restore the recorded decision before saving, then add a new decision to change the gate's direction."
                }
                ManufacturingReview => {
                    "Restore the recorded manufacturing review before saving this shared draft."
                }
                ReleasedConfiguration => {
                    "A released shared configuration stays in the project. Restore it before saving, then create a new revision to make changes."
                }
                Build => {
                    "A recorded build and its issue history stay in the shared project. Restore the recorded history before saving."
                }
                Requirement => {
                    "Shared requirement history stays with its original revisions. Restore recorded history before saving."
                }
                Verification => {
                    "Shared verification results and reviews stay in the history. Restore the saved evidence before saving."
                }
                Learning => {
                    "Shared learning evidence and risk decisions stay in the history. Restore the recorded results before saving."
                }
                ConnectorObservation => {
                    "Restore the recorded external work observations before saving this shared draft."
                }
                ArtefactIdentity => {
                    "Restore the original artefact reference before saving. Create a new artefact to reference a different object."
                }
            };
            self.error = Some(message.into());
            return;
        }
        if edited.engineering.github() != base.engineering.github()
            && !self.supports_github_refresh()
        {
            self.error = Some("Update the project server to save external work observations. Your draft is still open.".into());
            return;
        }
        if !self.supports_schedule_risk()
            && (edited.schedule_risk != base.schedule_risk
                || (edited.has_schedule_risk_details() && !base.has_schedule_risk_details()))
        {
            self.error = Some("Update the project server to save schedule risk inputs and results. Your draft is still open.".into());
            return;
        }
        if !self.supports_build_costs() && edited.build_costs != base.build_costs {
            self.error = Some("Update the project server to save prototype cost decisions. Your draft is still open.".into());
            return;
        }
        if !edited
            .build_costs
            .decisions
            .starts_with(&base.build_costs.decisions)
        {
            self.error = Some(
                "Restore the accepted estimate history before saving this shared draft.".into(),
            );
            return;
        }
        if (base.engineering.learning_questions() != edited.engineering.learning_questions()
            || base.engineering.learning_findings() != edited.engineering.learning_findings()
            || base.engineering.learning_risk_actions()
                != edited.engineering.learning_risk_actions())
            && !self.supports_learning()
        {
            self.error = Some("Update the project server to save engineering learning questions and results. Your draft is still open.".into());
            return;
        }
        if (base.engineering.verification_activities()
            != edited.engineering.verification_activities()
            || base.engineering.verification_runs() != edited.engineering.verification_runs()
            || base.engineering.verification_reviews() != edited.engineering.verification_reviews())
            && !self.supports_verification()
        {
            self.error = Some("Update the project server to save verification evidence and reviews. Your draft is still open.".into());
            return;
        }
        if base.engineering != edited.engineering
            && (!base.engineering.requirements().is_empty()
                || !edited.engineering.requirements().is_empty())
            && !self.supports_requirements()
        {
            self.error = Some("Update the project server to save requirement revisions and links. Your draft is still open.".into());
            return;
        }
        if (base.engineering.builds() != edited.engineering.builds()
            || base.engineering.build_issues() != edited.engineering.build_issues())
            && !self.supports_prototype_builds()
        {
            self.error = Some(
                "Update the project server to save prototype builds. Your draft is still open."
                    .into(),
            );
            return;
        }
        if base.project_records != edited.project_records
            && (edited.project_records.has_supplier_flow()
                || base.project_records.has_supplier_flow())
            && !self.supports_supplier_flow()
        {
            self.error = Some("Update the project server to save supplier stages and material quantities. Your draft is still open.".into());
            return;
        }
        if !edited
            .project_records
            .preserves_applied_impacts(&base.project_records)
        {
            self.error = Some("Shared change decisions retain their applied impact. Restore the recorded snapshot before saving.".into());
            return;
        }
        if base.project_records != edited.project_records
            && (edited.project_records.has_change_impact()
                || base.project_records.has_change_impact())
            && !self.supports_change_impact()
        {
            self.error = Some("Update the project server to save engineering change impact. Your draft is still open.".into());
            return;
        }
        let server = self.connection.server.clone();
        let path = format!("/projects/{}/editor", self.connection.project);
        let request = EditorEdit {
            base: base.clone(),
            edited: edited.clone(),
        };
        self.error = None;
        self.saving = Some(SaveRequest {
            submitted: edited.clone(),
            pool_assignment: false,
            response: Some(start_request(ctx, move || {
                server.send(Method::PATCH, &path, &request)
            })),
        });
    }

    pub(super) fn load_pool_resources(
        &self,
        ctx: &Context,
    ) -> mpsc::Receiver<Result<Vec<PoolResourceOption>, String>> {
        let server = self.connection.server.clone();
        let path = format!("/projects/{}/pool-resources", self.connection.project);
        start_request(ctx, move || server.get(&path))
    }

    pub(super) fn save_pool_assignments(
        &mut self,
        ctx: &Context,
        request: PoolAssignmentEdit,
        submitted: &Plan,
    ) -> Result<(), String> {
        if self.revoked {
            return Err(SIGN_IN_REQUIRED.into());
        }
        if self.saving() || self.reload.is_some() {
            return Err("Wait for the current project update to finish, then try again.".into());
        }
        if self.retry_save_on_reconnect {
            return Err("Wait for the project server to reconnect, then try again.".into());
        }
        let server = self.connection.server.clone();
        let path = format!("/projects/{}/pool-resources", self.connection.project);
        self.pool_save_result = None;
        self.error = None;
        self.saving = Some(SaveRequest {
            submitted: submitted.clone(),
            pool_assignment: true,
            response: Some(start_request(ctx, move || {
                server.send(Method::PUT, &path, &request)
            })),
        });
        Ok(())
    }

    pub(super) fn pool_assignment_pending(&self) -> bool {
        self.saving
            .as_ref()
            .is_some_and(|request| request.pool_assignment)
    }

    pub(super) fn take_pool_save_result(&mut self) -> Option<Result<(), String>> {
        let result = self.pool_save_result.take()?;
        if result.is_ok()
            && let Some(error) = &self.error
        {
            return Some(Err(error.clone()));
        }
        Some(result)
    }

    pub(super) fn tick(
        &mut self,
        ctx: &Context,
        activity: PresenceActivity,
        allow_refresh: bool,
    ) -> Option<AppliedSnapshot> {
        if self.revoked {
            return None;
        }
        if let Some(result) = poll(&mut self.heartbeat)
            && !std::mem::take(&mut self.ignore_heartbeat)
        {
            match result {
                Ok(Update::Presence(presence, snapshot, detail)) => {
                    self.presence_detail = detail;
                    self.connection_error = None;
                    self.retry_save_on_reconnect = false;
                    self.presence_revision = Some(presence.revision);
                    self.participants = presence.participants;
                    if let Some(snapshot) = snapshot
                        && snapshot.revision >= self.revision
                        && (snapshot.access != self.access
                            || allow_refresh && !self.saving() && self.reload.is_none())
                    {
                        self.apply_version(&snapshot);
                        return Some(AppliedSnapshot {
                            snapshot,
                            submitted: None,
                        });
                    }
                    self.hide_stale_positions();
                }
                Err(error) => {
                    self.participants.clear();
                    if let Some(revoked) = self.revoke_if_denied(&error) {
                        return Some(revoked);
                    }
                    self.connection_error = Some(error);
                }
            }
        }
        if let Some(result) = poll(&mut self.reload) {
            match result {
                Ok(snapshot) => {
                    self.apply_version(&snapshot);
                    return Some(AppliedSnapshot {
                        snapshot,
                        submitted: None,
                    });
                }
                Err(error) => {
                    if let Some(revoked) = self.revoke_if_denied(&error) {
                        return Some(revoked);
                    }
                    if self.reload_mode.take() == Some(ReloadMode::RetryAdditions) {
                        self.error = Some(SAVE_CONFLICT.into());
                    }
                    self.connection_error = Some(error);
                }
            }
        }
        if let Some(result) = self
            .saving
            .as_mut()
            .and_then(|save| poll(&mut save.response))
        {
            let save = self.saving.take()?;
            match result {
                Ok(snapshot) => {
                    self.retried_additions = false;
                    self.apply_version(&snapshot);
                    if save.pool_assignment {
                        self.pool_save_result = Some(Ok(()));
                    }
                    return Some(AppliedSnapshot {
                        snapshot,
                        submitted: Some(save.submitted),
                    });
                }
                Err(error) if save.pool_assignment && error != SIGN_IN_REQUIRED => {
                    // A pooled resource can become unavailable while the project stays open.
                    // Keep the dialog draft available to retry or remove the affected selection.
                    self.pool_save_result = Some(Err(error));
                }
                Err(error) => {
                    if let Some(revoked) = self.revoke_if_denied(&error) {
                        return Some(revoked);
                    }
                    if matches!(
                        error.as_str(),
                        CONNECTION_UNAVAILABLE | SERVER_TEMPORARILY_UNAVAILABLE
                    ) {
                        self.retry_save_on_reconnect = true;
                        self.connection_error = Some(error);
                        self.participants.clear();
                        self.ignore_heartbeat = self.heartbeat.is_some();
                    } else {
                        self.error = Some(error);
                    }
                }
            }
        }
        let activity = self.activity_at_current_revision(activity);
        let now = Instant::now();
        if self.heartbeat.is_none() && now >= self.presence_due_at(activity) {
            self.next_heartbeat = now + HEARTBEAT_INTERVAL;
            self.last_presence = Some((now, activity));
            let server = self.connection.server.clone();
            let prefix = format!("/projects/{}", self.connection.project);
            let session = self.session.clone();
            let revision = self.revision;
            let access = self.access;
            let mut detail = self.presence_detail;
            self.heartbeat = Some(start_request(ctx, move || {
                let presence: PresenceResponse = loop {
                    let path = format!("{prefix}{}", detail.suffix());
                    let activity = Some(detail.activity(activity));
                    let response = if matches!(detail, PresenceDetail::Revision) {
                        server.send::<PresenceResponse>(
                            Method::PUT,
                            &path,
                            &PresenceAtRevision {
                                session: session.clone(),
                                revision,
                                activity,
                            },
                        )
                    } else {
                        server.send::<PresenceResponse>(
                            Method::PUT,
                            &path,
                            &PresenceUpdate {
                                session: session.clone(),
                                activity,
                            },
                        )
                    };
                    match response {
                        Ok(presence) => break presence,
                        Err(error) if error == PROJECT_UNAVAILABLE => {
                            detail = detail.fallback().ok_or(error)?;
                        }
                        Err(error) => return Err(error),
                    }
                };
                let snapshot = if access != presence.access
                    || (allow_refresh && revision < presence.revision)
                {
                    Some(server.get(&format!("{prefix}/editor"))?)
                } else {
                    None
                };
                Ok(Update::Presence(presence, snapshot, detail))
            }));
        }
        self.request_presence_repaint(ctx, activity);
        None
    }

    pub(super) fn request_presence_repaint(&self, ctx: &Context, activity: PresenceActivity) {
        if self.revoked {
            return;
        }
        let delay = if self.heartbeat.is_some() {
            HEARTBEAT_INTERVAL
        } else {
            self.presence_due_at(self.activity_at_current_revision(activity))
                .saturating_duration_since(Instant::now())
        };
        ctx.request_repaint_after(delay);
    }

    fn activity_at_current_revision(&self, activity: PresenceActivity) -> PresenceActivity {
        if self
            .presence_revision
            .is_some_and(|revision| revision != self.revision)
        {
            activity.without_project_position()
        } else {
            activity
        }
    }

    fn hide_stale_positions(&mut self) {
        if self
            .presence_revision
            .is_some_and(|revision| revision != self.revision)
        {
            for participant in &mut self.participants {
                participant.activity = participant.activity.without_project_position();
            }
        }
    }

    fn presence_due_at(&self, activity: PresenceActivity) -> Instant {
        if self.connection_error.is_none()
            && let Some((sent_at, last_activity)) = self.last_presence
            && activity != last_activity
        {
            self.next_heartbeat.min(sent_at + PRESENCE_CHANGE_INTERVAL)
        } else {
            self.next_heartbeat
        }
    }

    pub(super) fn leave(self) {
        let path = format!("/projects/{}/presence", self.connection.project);
        let body = PresenceUpdate {
            session: self.session,
            activity: None,
        };
        let server = self.connection.server;
        let _ = thread::Builder::new()
            .name("shared-project-leave".into())
            .spawn(move || {
                // A late presence update could recreate the entry after we remove it.
                if let Some(heartbeat) = self.heartbeat {
                    let _ = heartbeat.recv();
                }
                let _ = server.send_empty(Method::PUT, &path, &body);
            });
    }

    fn apply_version(&mut self, snapshot: &EditorSnapshot) {
        if self.access != snapshot.access {
            self.discard_pending_responses();
        }
        self.revision = snapshot.revision;
        self.access = snapshot.access;
        self.hide_stale_positions();
        self.error = None;
    }

    fn revoke_if_denied(&mut self, error: &str) -> Option<AppliedSnapshot> {
        if !matches!(error, PROJECT_UNAVAILABLE | SIGN_IN_REQUIRED) {
            return None;
        }
        let snapshot = EditorSnapshot {
            revision: self.revision,
            access: ProjectAccess::default(),
            plan: Plan::new("Shared project", Default::default()),
        };
        self.discard_pending_responses();
        self.apply_version(&snapshot);
        self.revoked = true;
        self.connection_error = Some(error.to_owned());
        Some(AppliedSnapshot {
            snapshot,
            submitted: None,
        })
    }

    fn discard_pending_responses(&mut self) {
        // Requests started with the old permissions may have older data even at
        // the same plan revision. Fetch again with the current permissions.
        self.saving = None;
        self.pool_save_result = None;
        self.retry_save_on_reconnect = false;
        self.reload = None;
        self.reload_mode = None;
        self.retried_additions = false;
        self.ignore_heartbeat = self.heartbeat.is_some();
        self.participants.clear();
        self.presence_revision = None;
        self.next_heartbeat = Instant::now();
    }
}

pub(super) fn start_request<T: Send + 'static>(
    ctx: &Context,
    task: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> mpsc::Receiver<Result<T, String>> {
    jacaplan::server_request::start(ctx, ctx.viewport_id(), task).unwrap_or_else(|error| {
        let (sender, receiver) = mpsc::channel();
        let _ = sender.send(Err(error));
        ctx.request_repaint();
        receiver
    })
}

pub(super) use jacaplan::server_request::poll;

pub(super) fn can_read_column(access: ProjectAccess, column: crate::Column) -> bool {
    presence_column(column).can_view(access)
}

pub(super) fn can_edit_analysis(access: ProjectAccess) -> bool {
    access.settings.edit && access.can_read_reports()
}

pub(super) fn can_edit_column(access: ProjectAccess, column: crate::Column) -> bool {
    presence_column(column).can_edit(access)
}

pub(super) fn presence_column(
    column: crate::Column,
) -> jacaplan_core::server_api::PresenceTaskColumn {
    use crate::Column;
    use jacaplan_core::server_api::PresenceTaskColumn as Presence;
    match column {
        Column::Name => Presence::Name,
        Column::Duration => Presence::Duration,
        Column::Start => Presence::Start,
        Column::Finish => Presence::Finish,
        Column::Predecessors => Presence::Predecessors,
        Column::Progress => Presence::Progress,
        Column::Resources => Presence::Resources,
        Column::Field(field) => Presence::Field(field),
        Column::Custom(field) => Presence::Custom(field),
    }
}

pub(super) fn requires_shared_project_details(command: &jacaplan_core::Command) -> bool {
    use jacaplan_core::Command::*;
    match command {
        Batch(commands) => commands.iter().any(requires_shared_project_details),
        SetLocalisation(_)
        | SetTaskComment { .. }
        | SaveCategories(_)
        | SetTaskCategories { .. }
        | SetTaskBarStyle { .. }
        | ToggleTaskCategory { .. } => true,
        _ => false,
    }
}

pub(super) fn requires_procurement(command: &jacaplan_core::Command) -> bool {
    match command {
        jacaplan_core::Command::Batch(commands) => commands.iter().any(requires_procurement),
        jacaplan_core::Command::Procurement(_) => true,
        _ => false,
    }
}

pub(super) fn requires_schedule_risk(command: &jacaplan_core::Command) -> bool {
    match command {
        jacaplan_core::Command::Batch(commands) => commands.iter().any(requires_schedule_risk),
        jacaplan_core::Command::ScheduleRisk(_) => true,
        _ => false,
    }
}

pub(super) fn can_execute(access: ProjectAccess, command: &jacaplan_core::Command) -> bool {
    use jacaplan_core::Command::*;
    let tasks = access.tasks.read && access.tasks.edit;
    let resources = access.resources.read && access.resources.edit;
    let settings = access.settings.read && access.settings.edit;
    let reports = access.can_read_reports() && access.reports.edit;
    match command {
        Batch(commands) => commands.iter().all(|command| can_execute(access, command)),
        SetTaskComment { .. }
        | SaveCategories(_)
        | SetTaskCategories { .. }
        | SetTaskBarStyle { .. }
        | ToggleTaskCategory { .. } => tasks,
        SetLocalisation(_) => settings,
        InsertTaskRows { .. }
        | InsertLinked { .. }
        | Add { .. }
        | AddLinked { .. }
        | AddTimeBlock { .. }
        | AddRecurring { .. }
        | UpdateRecurring { .. }
        | Edit { .. }
        | EditFields { .. }
        | EditLinked { .. }
        | SetTaskRules { .. }
        | SetTaskMilestone { .. }
        | SetTaskLevelingProtection { .. }
        | SetMilestoneRollup { .. }
        | SetTaskSuccessors { .. }
        | SetTaskPlacement { .. }
        | SetTaskActive { .. }
        | SetManualSchedule { .. }
        | Indent(_)
        | Outdent(_)
        | Move { .. }
        | ReorderTasks { .. }
        | Remove(_)
        | SetTaskDate { .. }
        | SetWbsCode { .. }
        | RenumberWbs(_)
        | SetGanttDate { .. }
        | MoveTaskBar { .. }
        | MoveTaskSegment { .. }
        | ResizeTaskBar { .. }
        | ResizeTaskSegment { .. }
        | SetTaskSplits { .. }
        | SetTaskEarnedValue { .. } => tasks,
        Backlog(_) => tasks && resources,
        Procurement(_) => tasks && access.can_read_schedule(),
        Engineering(jacaplan_core::engineering::Edit::ApplyLearningRisk(_)) => {
            access.can_edit_engineering() && settings
        }
        Engineering(_) => access.can_edit_engineering(),
        Github(jacaplan_core::engineering::github::Edit::Apply {
            accepted_statuses, ..
        }) => {
            access.can_edit_engineering() && (accepted_statuses.is_empty() || (tasks && resources))
        }
        Github(_) => access.can_edit_engineering(),
        ScheduleRisk(_) => access.can_edit_schedule_risk(),
        BuildCosts(jacaplan_core::build_costs::Edit::Apply(_)) => {
            access.can_edit_build_costs() && resources
        }
        BuildCosts(_) => access.can_edit_build_costs(),
        ScheduleDeliverable { target, .. } => {
            access.can_edit_engineering()
                && (tasks
                    || matches!(
                        target,
                        jacaplan_core::engineering::outcomes::Deliverable::Existing(_)
                    ))
        }
        ApplyChangeImpact { .. } => tasks && access.can_edit_engineering(),
        SaveScenario { .. } | RemoveScenario(_) => access.can_edit_recovery_scenarios(),
        ApplyScenario(_) => access.can_read_recovery_scenarios(),
        SaveResource(_)
        | RemoveResource(_)
        | SetCurrency(_)
        | SetManualActualCosts(_)
        | SetDefaultFixedCostAccrual(_) => resources,
        SetTaskResources { .. }
        | SetTaskPriority { .. }
        | SetTaskProgress { .. }
        | SetRemainingNotBefore { .. }
        | SetAssignmentPeriodWork { .. }
        | SetAssignmentHourWork { .. }
        | SetAssignmentContour { .. }
        | SetAssignmentActualCosts { .. }
        | PostTimesheet(_)
        | SetCompletedAssignmentActualCost { .. }
        | LevelResources(_)
        | ApplyLeveling(_)
        | SetStatus { .. }
        | SetCalendars { .. } => resources && access.tasks.read,
        SetFixedCost { .. } | MoveTeamAssignment { .. } | ReplaceTeamResource { .. } => {
            tasks && resources
        }
        MoveProject(_) => settings && tasks && resources,
        SetTimeline(_) => access.timelines.read && access.timelines.edit && access.tasks.read,
        SaveReport { .. } | RemoveReport(_) | SetReportBudget(_) | SetReportWeekStart(_) => reports,
        SetEarnedValueOptions(_)
        | CaptureBaseline(_)
        | ClearBaseline
        | CaptureBaselineSlot { .. }
        | ClearBaselineSlot(_)
        | CaptureTaskBaselines { .. }
        | ClearTaskBaselines { .. }
        | SaveInterimPlan { .. }
        | ClearInterimPlan { .. }
        | SaveGanttView { .. }
        | SetResourceSheetView(_)
        | SetGanttColumnPresets(_)
        | SaveCustomField { .. }
        | SetCustomFieldValue { .. } => can_edit_analysis(access),
        Settings { .. }
        | SetProjectAnchor { .. }
        | SetWorkTimeUnits(_)
        | SetWbsScheme(_)
        | SetCalendarStyle(_)
        | SaveProjectRecord { .. }
        | RemoveProjectRecord(_)
        | SaveAcceptanceCriteria(_)
        | SetProjectClosure(_) => settings,
        SetAssignmentHourActual { .. } => false,
        SetNetworkLayout(_) => false,
        SetExternalLinks(_) => false,
        Undo | Redo => {
            tasks
                || resources
                || settings
                || reports
                || access.timelines.edit
                || access.can_edit_engineering()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEWING: PresenceActivity = PresenceActivity {
        mode: PresenceMode::Viewing,
        target: None,
    };

    fn artefact_draft(plan: &Plan) -> jacaplan_core::Session {
        use jacaplan_core::{
            Command, Session,
            engineering::{Artefact, Edit, ExternalReference},
        };
        let mut draft = Session::new(plan.clone()).unwrap();
        draft
            .execute(Command::Engineering(Edit::SaveArtefact {
                id: None,
                artefact: Artefact {
                    title: "Control board".into(),
                    reference: ExternalReference {
                        source: "Design archive".into(),
                        object: "board".into(),
                        url: "https://example.invalid/design/board".into(),
                        revision: Some("C".into()),
                        observation: None,
                    },
                    archived: false,
                },
            }))
            .unwrap();

        draft
    }

    #[test]
    fn shared_save_rejects_retargeted_artefacts_before_sending_the_draft() {
        let (mut workspace, snapshot) = workspace();
        workspace.connection.server = workspace.connection.server.with_engineering_for_test();
        let saved = artefact_draft(&snapshot.plan);
        let mut rewritten = serde_json::to_value(saved.plan()).unwrap();
        rewritten["engineering"]["artefacts"]["1"]["reference"]["revision"] = "D".into();
        let draft = serde_json::from_value(rewritten).unwrap();

        workspace.save(&Context::default(), saved.plan(), &draft);
        assert!(!workspace.saving());
        assert!(
            workspace
                .error
                .as_deref()
                .unwrap()
                .contains("original artefact reference")
        );
    }

    #[test]
    fn older_server_refuses_an_engineering_save_before_sending_the_draft() {
        let (mut workspace, snapshot) = workspace();
        let draft = artefact_draft(&snapshot.plan);
        workspace.save(&Context::default(), &snapshot.plan, draft.plan());
        assert!(!workspace.saving());
        assert!(
            workspace
                .error
                .as_deref()
                .is_some_and(|error| error.contains("Update the project server"))
        );
        assert_eq!(draft.plan().engineering.artefacts().len(), 1);
    }

    #[test]
    fn artefact_aware_server_refuses_an_outcome_save_before_sending_the_draft() {
        use jacaplan_core::{
            Command, Session,
            engineering::{Edit, outcomes::Outcome},
        };

        let (mut workspace, snapshot) = workspace();
        workspace.connection.server = workspace.connection.server.with_engineering_for_test();
        let mut draft = Session::new(snapshot.plan.clone()).unwrap();
        draft
            .execute(Command::Engineering(Edit::SaveOutcome {
                id: None,
                outcome: Outcome {
                    title: "Verify cover fit".into(),
                    learning_objective: "Find the contact point".into(),
                    completion_criteria: "Record a trial fit".into(),
                },
            }))
            .unwrap();

        workspace.save(&Context::default(), &snapshot.plan, draft.plan());
        assert!(!workspace.saving());
        assert!(
            workspace
                .error
                .as_deref()
                .is_some_and(|error| error.contains("save engineering outcomes"))
        );
        assert_eq!(draft.plan().engineering.outcomes().len(), 1);
    }

    #[test]
    fn replacing_a_shared_plan_waits_for_its_last_presence_write_before_leaving() {
        use std::{
            io::{BufRead, BufReader, Read, Write},
            net::TcpListener,
        };

        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let connection = EditorConnection {
            server: Server::offline_test_at(listener.local_addr().unwrap()),
            project: "1".into(),
        };
        let ctx = Context::default();
        let mut app = crate::App::new();
        let snapshot = EditorSnapshot {
            revision: 1,
            access: ProjectAccess::OWNER,
            plan: app.saved.clone(),
        };
        app.open_workspace(&ctx, connection, snapshot);
        let workspace = app.workspace.as_mut().unwrap();
        let session = workspace.session.clone();
        let (finish_heartbeat, ongoing) = mpsc::channel();
        workspace.heartbeat = Some(ongoing);
        workspace.discard_pending_responses();

        let (accepted, departure) = mpsc::channel();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            accepted.send(()).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut request = BufReader::new(&mut stream);
            let mut line = String::new();
            request.read_line(&mut line).unwrap();
            assert!(line.starts_with("PUT /v1/projects/1/presence "));
            let mut length = None;
            loop {
                line.clear();
                assert!(request.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some((header, value)) = line.split_once(':')
                    && header.eq_ignore_ascii_case("content-length")
                {
                    length = Some(value.trim().parse::<usize>().unwrap());
                }
            }
            let mut body = vec![0; length.unwrap()];
            request.read_exact(&mut body).unwrap();
            let body = String::from_utf8(body).unwrap();
            assert!(body.contains(&session));
            assert!(body.contains(r#""activity":null"#));
            stream
                .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                .unwrap();
        });

        app.switch_now(crate::Switch::New, &ctx, None);
        assert!(app.workspace.is_none());
        assert_eq!(
            departure.recv_timeout(Duration::from_millis(150)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        finish_heartbeat
            .send(Ok(Update::Presence(
                PresenceResponse {
                    revision: 1,
                    access: ProjectAccess::OWNER,
                    participants: Vec::new(),
                },
                None,
                PresenceDetail::Controls,
            )))
            .unwrap();
        departure.recv_timeout(Duration::from_secs(3)).unwrap();
        server.join().unwrap();
    }

    #[test]
    fn new_selections_are_sent_early_without_speeding_up_idle_or_failed_polling() {
        let (mut workspace, _) = workspace();
        let sent = Instant::now();
        let idle = sent + HEARTBEAT_INTERVAL;
        workspace.next_heartbeat = idle;
        workspace.last_presence = Some((sent, VIEWING));
        let selection = PresenceActivity {
            mode: PresenceMode::Viewing,
            target: Some(PresenceTarget::Task {
                task: TaskId(1),
                column: None,
            }),
        };
        let changed = workspace.presence_due_at(selection);
        assert!(sent < changed && changed < idle);
        assert_eq!(workspace.presence_due_at(VIEWING), idle);

        workspace.connection_error = Some("Network is temporarily unavailable.".into());
        assert_eq!(workspace.presence_due_at(selection), idle);
        workspace.connection_error = None;

        workspace.last_presence = Some((changed, selection));
        workspace.next_heartbeat = changed + HEARTBEAT_INTERVAL;
        assert!(workspace.presence_due_at(VIEWING) > changed);
    }

    #[test]
    fn presence_positions_follow_the_document_revision() {
        let ctx = Context::default();
        let (mut workspace, mut snapshot) = workspace();
        let timeline = PresenceActivity {
            mode: PresenceMode::Editing,
            target: Some(PresenceTarget::Timeline {
                index: 0,
                task: None,
            }),
        };
        let report = PresenceActivity {
            mode: PresenceMode::Viewing,
            target: Some(PresenceTarget::Report {
                index: 1,
                page: Some(0),
                item: Some(3),
            }),
        };
        let task = PresenceActivity {
            mode: PresenceMode::Viewing,
            target: Some(PresenceTarget::Task {
                task: TaskId(1),
                column: None,
            }),
        };
        snapshot.revision += 1;
        let presence = PresenceResponse {
            access: snapshot.access,
            revision: snapshot.revision,
            participants: [timeline, report, task]
                .into_iter()
                .enumerate()
                .map(|(index, activity)| CollaboratorPresence {
                    session: index.to_string(),
                    display_name: format!("Peer {index}"),
                    activity,
                })
                .collect(),
        };
        workspace.heartbeat = pending(Ok(Update::Presence(
            presence.clone(),
            None,
            PresenceDetail::Controls,
        )));
        assert!(workspace.tick(&ctx, timeline, false).is_none());
        assert_eq!(
            workspace.participants[0].activity,
            timeline.without_project_position()
        );
        assert_eq!(
            workspace.participants[1].activity,
            report.without_project_position()
        );
        assert_eq!(workspace.participants[2].activity, task);
        assert_eq!(
            workspace.activity_at_current_revision(timeline),
            timeline.without_project_position()
        );

        workspace.heartbeat = pending(Ok(Update::Presence(
            presence,
            Some(snapshot),
            PresenceDetail::Controls,
        )));
        assert!(workspace.tick(&ctx, timeline, true).is_some());
        assert_eq!(workspace.participants[0].activity, timeline);
        assert_eq!(workspace.participants[1].activity, report);
        assert_eq!(workspace.activity_at_current_revision(timeline), timeline);
    }

    #[test]
    fn permission_change_wins_over_a_ready_save_with_old_access() {
        let ctx = Context::default();
        let (mut workspace, original) = workspace();
        let mut access = original.access;
        access.resources.read = false;
        access.resources.edit = false;
        let reduced = EditorSnapshot {
            access,
            revision: original.revision + 1,
            plan: Plan::new("Filtered project", Default::default()),
        };
        let saved_before_access_changed = EditorSnapshot {
            revision: reduced.revision,
            ..original.clone()
        };
        workspace.saving = Some(SaveRequest {
            pool_assignment: false,
            submitted: original.plan,
            response: pending(Ok(saved_before_access_changed)),
        });
        workspace.heartbeat = pending(Ok(Update::Presence(
            PresenceResponse {
                access,
                revision: reduced.revision,
                participants: Vec::new(),
            },
            Some(reduced.clone()),
            PresenceDetail::Controls,
        )));

        let applied = workspace.tick(&ctx, VIEWING, false).unwrap();
        assert_eq!(applied.snapshot.plan, reduced.plan);
        assert_eq!(workspace.access(), access);
        assert!(!workspace.saving());
        workspace.defer_test_heartbeat();
        assert!(workspace.tick(&ctx, VIEWING, true).is_none());
        assert_eq!(workspace.access(), access);
    }

    #[test]
    fn access_denial_from_editor_requests_removes_the_project_immediately() {
        let ctx = Context::default();
        for (denial, reload) in [(SIGN_IN_REQUIRED, true), (PROJECT_UNAVAILABLE, false)] {
            let (mut workspace, original) = workspace();
            workspace.error = Some("Earlier conflict".into());
            if reload {
                workspace.reload = pending(Err(denial.into()));
            } else {
                workspace.saving = Some(SaveRequest {
                    pool_assignment: false,
                    submitted: original.plan,
                    response: pending(Err(denial.into())),
                });
            }

            let applied = workspace.tick(&ctx, VIEWING, false).unwrap();
            assert_eq!(applied.snapshot.access, ProjectAccess::default());
            assert_eq!(applied.snapshot.plan.name, "Shared project");
            assert_eq!(workspace.connection_error.as_deref(), Some(denial));
            assert!(workspace.error.is_none());
            assert!(workspace.tick(&ctx, VIEWING, true).is_none());
            assert!(!workspace.saving());
        }
    }

    fn workspace() -> (Workspace, EditorSnapshot) {
        let snapshot = EditorSnapshot {
            revision: 1,
            access: ProjectAccess::OWNER,
            plan: Plan::new("Original project", Default::default()),
        };
        let connection = EditorConnection {
            server: Server::offline_test(),
            project: "1".into(),
        };
        let mut workspace = Workspace::open(connection, &snapshot).unwrap();
        workspace.defer_test_heartbeat();
        (workspace, snapshot)
    }

    fn pending<T>(result: T) -> Option<mpsc::Receiver<T>> {
        let (send, receive) = mpsc::channel();
        send.send(result).unwrap();
        Some(receive)
    }
}
