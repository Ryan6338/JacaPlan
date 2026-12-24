use jacaplan_mcp::Operation;
use jacaplan_mcp::desktop::{
    self, ApplyPreview, ChangeSet, ControlsQuery, HistoryEdit, Input, PlanQuery, Request, Response,
    View,
};
use rmcp::{
    ServerHandler,
    handler::server::wrapper::Parameters,
    model::{CallToolResult, ContentBlock, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;

pub(super) struct DesktopServer {
    path: PathBuf,
}

impl DesktopServer {
    pub(super) fn new(path: PathBuf) -> Self {
        Self { path }
    }

    async fn call(&self, request: Request) -> CallToolResult {
        let path = self.path.clone();
        match tokio::task::spawn_blocking(move || desktop::call(&path, request)).await {
            Ok(Ok(Response::Data { value })) => CallToolResult::structured(value),
            Ok(Ok(Response::Capture { png, width, height })) => {
                let mut result = CallToolResult::structured(json!({
                    "width": width, "height": height, "coordinate_space": "normalized",
                }));
                result.content.push(ContentBlock::image(png, "image/png"));
                result
            }
            Ok(Ok(Response::Error { code, message })) => {
                CallToolResult::structured_error(json!({"code": code, "message": message}))
            }
            Ok(Err(error)) => CallToolResult::structured_error(json!({
                "code": "desktop_unavailable", "message": format!("{error:#}"),
            })),
            Err(error) => CallToolResult::structured_error(json!({
                "code": "desktop_unavailable", "message": error.to_string(),
            })),
        }
    }
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct Page {
    /// Zero-based offset. Use next_offset to continue.
    offset: usize,
    /// Page size from 1 to 200. Defaults to 50.
    limit: Option<usize>,
    /// Case-insensitive name substring.
    search: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ShowView {
    view: View,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SelectTask {
    task_id: u32,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct WindowInput {
    input: Input,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct InputQueue {
    /// One to 100 GUI inputs in playback order. Prefer control inputs with widget IDs or exact unique labels from get_live_controls.
    commands: Vec<Input>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct StopQueue {
    /// The queue_id returned by queue_live_inputs or get_live_state.
    queue_id: u64,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct EditPlan {
    /// Revision returned by a live read of the plan you intend to edit.
    expected_revision: String,
    /// One to 100 operations in order. Later operations can refer to earlier additions by alias.
    #[schemars(with = "Vec<Operation>")]
    operations: Vec<Value>,
}

#[tool_handler]
impl ServerHandler for DesktopServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_instructions(
            "Check get_live_state first. When playback.gui_only is true, read get_live_controls for labeled widget IDs, values, focus and actions. Use queue_live_inputs with type control and a target ID or exact unique label. Read the controls again after opening a menu or dialog. Poll get_live_state for progress and target errors. In direct mode use edit_live_plan with a revision from get_live_plan, or preview_live_changes then apply_live_changes. The user sees edits in the desktop and can use its normal undo and save controls.",
        )
    }
}

#[tool_router]
impl DesktopServer {
    #[tool(
        description = "Read the active view, selected task, unsaved edit state, GUI-only mode, playback rate, and current or most recent queue progress.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn get_live_state(&self) -> CallToolResult {
        self.call(Request::State).await
    }

    #[tool(
        description = "Inspect the visible GUI as searchable text. Returns widget IDs, labels, roles, values, focus, enabled state, and supported actions. Use an ID or unique exact label as the target of a control input. Read again after navigation or opening a menu.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn get_live_controls(
        &self,
        Parameters(query): Parameters<ControlsQuery>,
    ) -> CallToolResult {
        self.call(Request::Controls { query }).await
    }

    #[tool(
        description = "Capture the current JacaPlan window as a PNG. Use normalized window coordinates for input.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn capture_live_window(&self) -> CallToolResult {
        self.call(Request::Capture).await
    }

    #[tool(
        description = "List a page of tasks and scheduled dates from the open plan, including unsaved changes.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_live_tasks(&self, Parameters(query): Parameters<Page>) -> CallToolResult {
        self.call(Request::Tasks {
            offset: query.offset,
            limit: query.limit.unwrap_or(50),
            search: query.search,
        })
        .await
    }

    #[tool(
        description = "List resources and workload summaries from the open plan, including unsaved changes.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn list_live_resources(&self, Parameters(query): Parameters<Page>) -> CallToolResult {
        self.call(Request::Resources {
            offset: query.offset,
            limit: query.limit.unwrap_or(50),
            search: query.search,
        })
        .await
    }

    #[tool(
        description = "Read project totals and selected task and resource details in one call. Returns one live revision for the entire read.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn get_live_plan(&self, Parameters(query): Parameters<PlanQuery>) -> CallToolResult {
        self.call(Request::Plan { query }).await
    }

    #[tool(
        description = "Preview the schedule impact of a batch against the current revision. Use the operation forms defined by edit_live_plan.",
        annotations(read_only_hint = true, open_world_hint = false)
    )]
    async fn preview_live_changes(
        &self,
        Parameters(changes): Parameters<ChangeSet>,
    ) -> CallToolResult {
        self.call(Request::PreviewChanges { changes }).await
    }

    #[tool(
        description = "Apply a previewed live batch as one desktop undo step while its source revision is current.",
        annotations(idempotent_hint = true, open_world_hint = false)
    )]
    async fn apply_live_changes(
        &self,
        Parameters(preview): Parameters<ApplyPreview>,
    ) -> CallToolResult {
        self.call(Request::ApplyPreview { preview }).await
    }

    #[tool(
        description = "Validate and apply a batch against the supplied live revision in one call. The complete batch becomes one desktop undo step.",
        annotations(open_world_hint = false)
    )]
    async fn edit_live_plan(&self, Parameters(edit): Parameters<EditPlan>) -> CallToolResult {
        let changes = ChangeSet {
            expected_revision: edit.expected_revision,
            operations: edit.operations,
        };
        self.call(Request::EditPlan { changes }).await
    }

    #[tool(
        description = "Undo or redo one entry in the desktop plan's history if the live revision still matches.",
        annotations(open_world_hint = false)
    )]
    async fn change_live_history(
        &self,
        Parameters(edit): Parameters<HistoryEdit>,
    ) -> CallToolResult {
        self.call(Request::ChangeHistory { edit }).await
    }

    #[tool(
        description = "Switch the visible JacaPlan window to a schedule view.",
        annotations(
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn show_live_view(&self, Parameters(query): Parameters<ShowView>) -> CallToolResult {
        self.call(Request::ShowView { view: query.view }).await
    }

    #[tool(
        description = "Select a task from list_live_tasks in the open Gantt view.",
        annotations(
            destructive_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn select_live_task(&self, Parameters(query): Parameters<SelectTask>) -> CallToolResult {
        self.call(Request::SelectTask {
            task_id: query.task_id,
        })
        .await
    }

    #[tool(
        description = "Send a click, scroll, key press, or text to the JacaPlan window and return its state after the input. A timeout can occur after delivery, so check the window before repeating an input.",
        annotations(open_world_hint = false)
    )]
    async fn send_live_input(&self, Parameters(query): Parameters<WindowInput>) -> CallToolResult {
        self.call(Request::Input { input: query.input }).await
    }

    #[tool(
        description = "Submit an ordered queue of GUI inputs in GUI-only mode. Returns a queue_id on acceptance. Only one queue runs at a time, at the user's chosen pace. Poll get_live_state for delivered count and inspect the window to verify the effect before submitting more.",
        annotations(open_world_hint = false)
    )]
    async fn queue_live_inputs(&self, Parameters(queue): Parameters<InputQueue>) -> CallToolResult {
        self.call(Request::QueueInput {
            commands: queue.commands,
        })
        .await
    }

    #[tool(
        description = "Stop the identified GUI queue and discard its remaining inputs. Previously delivered inputs keep their normal GUI effects.",
        annotations(idempotent_hint = true, open_world_hint = false)
    )]
    async fn stop_live_queue(&self, Parameters(queue): Parameters<StopQueue>) -> CallToolResult {
        self.call(Request::StopQueue {
            queue_id: queue.queue_id,
        })
        .await
    }
}
