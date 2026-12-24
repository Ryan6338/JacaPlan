use crate::{App, timeline, workspace};
use eframe::egui::Context;
use jacaplan_core::{
    Command, ResourceId, SessionDraft, TaskId, server_api::ProjectAccess, shared_workspace,
};
use jacaplan_mcp::{
    Aliases, Operation,
    desktop::{HistoryDirection, HistoryEdit, Response},
    snapshot, stage,
};
use serde_json::{Value, json};
use std::{collections::VecDeque, io, time::Instant};

const MAX_PREVIEWS: usize = 8;
const MAX_RECEIPTS: usize = 16;
const PREVIEW_TASK_DETAILS: usize = 20;

pub(super) struct Edits {
    window: String,
    last_preview: u64,
    previews: VecDeque<(String, Batch)>,
    receipts: VecDeque<(String, u64, Value)>,
}

impl Edits {
    pub(super) fn new() -> anyhow::Result<Self> {
        let mut session_id = [0; 16];
        getrandom::fill(&mut session_id)
            .map_err(|error| anyhow::anyhow!("Generating live revision prefix: {error}"))?;
        Ok(Self {
            window: format!("{:032x}", u128::from_be_bytes(session_id)),
            last_preview: 0,
            previews: VecDeque::new(),
            receipts: VecDeque::new(),
        })
    }

    fn revision(&self, revision: u64) -> String {
        format!("{}-{revision}", self.window)
    }

    fn remember_preview(&mut self, batch: Batch) -> String {
        self.last_preview += 1;
        let id = format!("{}-preview-{}", self.window, self.last_preview);
        if self.previews.len() == MAX_PREVIEWS {
            self.previews.pop_front();
        }
        self.previews.push_back((id.clone(), batch));
        id
    }

    fn take_preview(&mut self, id: &str) -> Option<Batch> {
        let index = self.previews.iter().position(|(stored, _)| stored == id)?;
        self.previews.remove(index).map(|(_, batch)| batch)
    }

    fn remember_receipt(&mut self, id: String, revision: u64, result: Value) {
        if self.receipts.len() == MAX_RECEIPTS {
            self.receipts.pop_front();
        }
        self.receipts.push_back((id, revision, result));
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct EditAccess {
    shared: Option<ProjectAccess>,
    project_details: bool,
    facilities: bool,
}

impl EditAccess {
    fn authorize(self, command: &Command) -> io::Result<()> {
        if !self.facilities
            && (matches!(command, Command::SaveResource(resource) if !resource.planning.capacity_class.is_default() || !resource.planning.capabilities.is_empty())
                || matches!(command, Command::SetTaskResources { settings, .. } if !settings.planning.facility_reservations.is_empty() || settings.planning.capability.is_some()))
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "This project server does not support facility reservations and capability demand",
            ));
        }
        if matches!(
            command,
            Command::SaveScenario { .. } | Command::RemoveScenario(_) | Command::ApplyScenario(_)
        ) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Recovery scenarios are unavailable in the desktop app",
            ));
        }
        if !self.project_details && workspace::requires_shared_project_details(command) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "This project server does not save these project details",
            ));
        }
        if self
            .shared
            .is_some_and(|access| !workspace::can_execute(access, command))
        {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "Your project access does not allow this edit",
            ));
        }
        Ok(())
    }
}

pub(super) struct EditBase {
    draft: SessionDraft,
    access: EditAccess,
}

#[derive(Clone, Copy)]
pub(super) enum Mode {
    Preview,
    Apply,
}

pub(super) struct Batch {
    draft: SessionDraft,
    access: EditAccess,
    aliases: Aliases,
    added_tasks: Vec<TaskId>,
    added_resources: Vec<ResourceId>,
    operation_count: usize,
    changes: Option<Value>,
}

impl Batch {
    pub(super) fn prepare(
        base: EditBase,
        operations: Vec<Value>,
        mode: Mode,
        deadline: Instant,
    ) -> Result<Self, Response> {
        let EditBase { draft, access } = base;
        let operation_count = operations.len();
        let operations = operations
            .into_iter()
            .map(|operation| serde_json::from_value::<Operation>(operation).map_err(Into::into));
        let (draft, aliases) = stage(draft, operations, |command| {
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "The edit batch ran out of time",
                )
                .into());
            }
            Ok(access.authorize(command)?)
        })
        .map_err(|error| {
            let code = match error.downcast_ref::<io::Error>().map(io::Error::kind) {
                Some(io::ErrorKind::PermissionDenied) => "edit_forbidden",
                Some(io::ErrorKind::TimedOut) => "desktop_timeout",
                _ => "invalid_edit",
            };
            Response::error(code, format!("{error:#}"))
        })?;
        let before = draft.original();
        let after = (draft.session().plan(), draft.session().schedule());
        if let Some(access) = access.shared {
            shared_workspace::merge_plans(access, before.0, after.0, before.0).map_err(
                |error| {
                    let code = if error == shared_workspace::MergeError::Forbidden {
                        "edit_forbidden"
                    } else {
                        "invalid_edit"
                    };
                    Response::error(code, error.to_string())
                },
            )?;
        }
        let added_tasks = after
            .0
            .tasks
            .iter()
            .filter(|task| task.id.0 >= before.0.next_id)
            .map(|task| task.id)
            .collect();
        let added_resources = after
            .0
            .resources
            .pool
            .keys()
            .copied()
            .filter(|id| id.0 >= before.0.resources.next_id)
            .collect();
        let changes = matches!(mode, Mode::Preview)
            .then(|| snapshot::diff_with_limit(before, after, PREVIEW_TASK_DETAILS));
        Ok(Self {
            draft,
            access,
            aliases,
            added_tasks,
            added_resources,
            operation_count,
            changes,
        })
    }
}

impl App {
    pub(super) fn live_revision(&self) -> Option<String> {
        self.live_desktop
            .as_ref()
            .map(|bridge| bridge.edits.revision(self.session.revision()))
    }

    fn live_edit_access(&self) -> EditAccess {
        EditAccess {
            shared: self.workspace.as_ref().map(workspace::Workspace::access),
            project_details: self.supports_project_details(),
            facilities: self
                .workspace
                .as_ref()
                .is_none_or(workspace::Workspace::supports_facilities),
        }
    }

    fn require_editable_window(&self, ctx: &Context) -> Result<(), Response> {
        if !self.plan_window_visible() {
            return Err(Response::error(
                "plan_unavailable",
                "Open an individual plan in the desktop",
            ));
        }
        if self.shared_projects.is_open()
            || self.modal_open()
            || self.edit.is_some()
            || self.new_task_row.is_some()
            || self.resource_view.table.editing()
            || self.dragging_task(ctx).is_some()
            || timeline::TimelineView::dragging(ctx)
            || self.report_designer.editing()
        {
            return Err(Response::error(
                "desktop_busy",
                "Finish the current desktop edit or dialog, then retry",
            ));
        }
        Ok(())
    }

    fn stale_live_revision(&self) -> Response {
        let revision = self.live_revision().unwrap_or_default();
        Response::error(
            "stale_revision",
            format!(
                "The open plan changed. Read the latest state before editing revision {revision}"
            ),
        )
    }

    pub(super) fn begin_live_edit(
        &self,
        ctx: &Context,
        expected_revision: &str,
    ) -> Result<EditBase, Response> {
        self.require_editable_window(ctx)?;
        if self.live_revision().as_deref() != Some(expected_revision) {
            return Err(self.stale_live_revision());
        }
        Ok(EditBase {
            draft: self.session.draft(),
            access: self.live_edit_access(),
        })
    }

    pub(super) fn finish_live_edit(
        &mut self,
        ctx: &Context,
        mut batch: Batch,
        mode: Mode,
    ) -> Response {
        if let Err(response) = self.require_editable_window(ctx) {
            return response;
        }
        if let Err(response) = self.check_live_batch(&batch) {
            return response;
        }
        match mode {
            Mode::Apply => self.commit_live_batch(batch, None),
            Mode::Preview => {
                let revision = self.live_revision();
                let changes = batch.changes.take();
                let created = json!(&batch.aliases);
                let operation_count = batch.operation_count;
                let preview_id = self
                    .live_desktop
                    .as_mut()
                    .expect("live bridge is open")
                    .edits
                    .remember_preview(batch);
                Response::data(json!({"revision": revision, "preview_id": preview_id,
                    "operation_count": operation_count, "changes": changes, "created": created}))
            }
        }
    }

    pub(super) fn apply_live_preview(&mut self, ctx: &Context, id: &str) -> Response {
        if let Err(response) = self.require_editable_window(ctx) {
            return response;
        }
        let edits = &mut self
            .live_desktop
            .as_mut()
            .expect("live bridge is open")
            .edits;
        if let Some((_, revision, result)) = edits.receipts.iter().find(|(stored, ..)| stored == id)
        {
            return if *revision == self.session.revision() {
                Response::data(result.clone())
            } else {
                self.stale_live_revision()
            };
        }
        let Some(batch) = edits.take_preview(id) else {
            return Response::error(
                "unknown_preview",
                "Preview the changes again in the current desktop session",
            );
        };
        if let Err(response) = self.check_live_batch(&batch) {
            return response;
        }
        self.commit_live_batch(batch, Some(id))
    }

    fn check_live_batch(&self, batch: &Batch) -> Result<(), Response> {
        if self.session.revision() != batch.draft.session().revision()
            || self.live_edit_access() != batch.access
        {
            return Err(self.stale_live_revision());
        }
        Ok(())
    }

    fn commit_live_batch(&mut self, batch: Batch, preview_id: Option<&str>) -> Response {
        let Batch {
            draft,
            aliases,
            added_tasks,
            added_resources,
            operation_count,
            ..
        } = batch;
        let Some(changed) = self.session.commit_draft(draft) else {
            return self.stale_live_revision();
        };
        if changed {
            self.refresh_after_command(false, added_tasks.iter().copied().max());
            self.status = Some("Applied an MCP edit batch.".into());
        }
        let receipt = json!({"revision": self.live_revision(), "changed": changed, "dirty": self.dirty(),
            "preview_id": preview_id, "operation_count": operation_count, "created": aliases,
            "added_task_ids": added_tasks, "added_resource_ids": added_resources});
        if let Some(id) = preview_id
            && let Some(bridge) = &mut self.live_desktop
        {
            bridge
                .edits
                .remember_receipt(id.into(), self.session.revision(), receipt.clone());
        }
        Response::data(receipt)
    }

    pub(super) fn change_live_history(&mut self, ctx: &Context, edit: HistoryEdit) -> Response {
        if let Err(response) = self.require_editable_window(ctx) {
            return response;
        }
        if self.live_revision().as_deref() != Some(&edit.expected_revision) {
            return self.stale_live_revision();
        }
        let command = match edit.direction {
            HistoryDirection::Undo => Command::Undo,
            HistoryDirection::Redo => Command::Redo,
        };
        if let Err(error) = self.live_edit_access().authorize(&command) {
            return Response::error("edit_forbidden", error.to_string());
        }
        let previous = self.session.revision();
        if !self.command(command) {
            return Response::error(
                "history_failed",
                "The desktop could not change the current history entry",
            );
        }
        Response::data(
            json!({"revision": self.live_revision(), "changed": previous != self.session.revision(),
            "dirty": self.dirty(), "can_undo": self.session.can_undo(), "can_redo": self.session.can_redo()}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jacaplan_core::{Session, server_api::AreaAccess};
    use std::time::Duration;

    #[test]
    fn live_desktop_rejects_recovery_scenario_operations() {
        let app = App::new();
        for operation in [
            json!({"op": "save_recovery_scenario", "name": "Alternative", "edits": []}),
            json!({"op": "apply_recovery_scenario", "index": 0}),
            json!({"op": "remove_recovery_scenario", "index": 0}),
        ] {
            let result = Batch::prepare(
                EditBase {
                    draft: app.session.draft(),
                    access: app.live_edit_access(),
                },
                vec![operation],
                Mode::Apply,
                Instant::now() + Duration::from_secs(5),
            );
            assert!(
                matches!(result, Err(Response::Error { code, .. }) if code == "edit_forbidden")
            );
        }
    }

    #[test]
    fn mixed_permission_batch_rejects_all_operations_before_touching_the_shared_plan() {
        let access = ProjectAccess {
            tasks: AreaAccess {
                read: true,
                edit: true,
            },
            ..ProjectAccess::default()
        };
        let app = crate::tests::example_app();
        let visible = shared_workspace::visible_plan(app.session.plan(), access);
        let session = Session::new(visible.clone()).unwrap();
        let base = || EditBase {
            draft: session.draft(),
            access: EditAccess {
                shared: Some(access),
                project_details: true,
                facilities: false,
            },
        };
        let rename = json!({"op": "edit_task", "task": 2, "name": "New task name"});
        let add_resource = json!({"op": "add_resource", "name": "Work crew", "kind": "work"});
        let deadline = || Instant::now() + Duration::from_secs(5);
        let result = Batch::prepare(
            base(),
            vec![rename.clone(), add_resource],
            Mode::Apply,
            deadline(),
        );
        assert!(matches!(result, Err(Response::Error { code, .. }) if code == "edit_forbidden"));
        assert_eq!(session.plan(), &visible);

        let batch = Batch::prepare(base(), vec![rename], Mode::Apply, deadline()).unwrap();
        assert_eq!(batch.draft.session().plan().tasks[1].name, "New task name");
        assert_eq!(session.plan(), &visible);
    }
}
