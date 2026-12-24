use jacaplan_core::TaskId;
use jacaplan_formats::{open_native, open_native_snapshot, save_native_versioned};
use serde_json::{Value, json};
use std::{
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};
use tempfile::TempDir;

struct Client {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    next_id: u32,
}

impl Client {
    fn start(path: &Path) -> Self {
        Self::start_with(["--project".into(), format!("field={}", path.display())])
    }

    fn start_with(arguments: impl IntoIterator<Item = String>) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_jacaplan-mcp"))
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut client = Self {
            input: child.stdin.take().unwrap(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
            next_id: 1,
        };
        let response = client.request(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "clientInfo": {"name": "jacaplan-test", "version": "1"},
                "capabilities": {},
            }),
        );
        assert!(response["capabilities"]["tools"].is_object(), "{response}");
        client.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        client
    }

    fn send(&mut self, message: Value) {
        writeln!(self.input, "{message}").unwrap();
        self.input.flush().unwrap();
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        let mut line = String::new();
        loop {
            line.clear();
            assert_ne!(self.output.read_line(&mut line).unwrap(), 0, "MCP closed");
            let reply: Value = serde_json::from_str(&line).unwrap();
            if reply["id"] == id {
                assert!(reply.get("error").is_none(), "{reply}");
                return reply["result"].clone();
            }
        }
    }

    fn call(&mut self, name: &str, arguments: Value) -> Value {
        self.request("tools/call", json!({"name": name, "arguments": arguments}))
    }

    fn tool(&mut self, name: &str, arguments: Value) -> Value {
        let response = self.call(name, arguments);
        assert_eq!(response["isError"], false, "{response}");
        response["structuredContent"].clone()
    }

    fn error(&mut self, name: &str, arguments: Value, code: &str) {
        let response = self.call(name, arguments);
        assert_eq!(response["isError"], true, "{response}");
        assert_eq!(response["structuredContent"]["code"], code, "{response}");
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn sample() -> (TempDir, PathBuf) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("field.jplan");
    fs::write(
        &path,
        include_bytes!("../../../examples/parallel-tracks.jplan"),
    )
    .unwrap();
    (directory, path)
}

#[test]
fn live_tools_use_the_authenticated_desktop_session() {
    use jacaplan_mcp::desktop::{Input, Listener, Request, Response};

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("desktop.json");
    let listener = Listener::start(&path, |request| match request {
        Request::State => Response::data(json!({ "view": "gantt", "dirty": true })),
        Request::Input { input: Input::Text { text } } => Response::data(json!({ "typed": text })),
        Request::Controls { query } => Response::data(json!({"search": query.search})),
        Request::QueueInput { commands } => Response::data(json!({"commands": commands})),
        Request::StopQueue { queue_id } => Response::data(json!({"stopped": queue_id})),
        Request::Capture => Response::capture(vec![137, 80, 78, 71], 1260, 780),
        Request::Plan { query } => Response::data(json!({ "revision": "test-revision", "task_ids": query.task_ids })),
        Request::PreviewChanges { changes } => Response::data(json!({
            "revision": changes.expected_revision, "operations": changes.operations, "preview_id": "preview",
        })),
        _ => Response::error("unexpected_request", "Unexpected test request"),
    }).unwrap();
    let mut client = Client::start_with(["--live-desktop".into(), path.display().to_string()]);
    let tools = client.request("tools/list", json!({}));
    let tools = tools["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 15);
    assert!(tools.iter().all(|tool| tool["name"] != "apply_changes"));
    let edit_tool = tools
        .iter()
        .find(|tool| tool["name"] == "edit_live_plan")
        .unwrap();
    assert!(
        edit_tool["inputSchema"]
            .to_string()
            .contains("set_assignment")
    );
    let preview_tool = tools
        .iter()
        .find(|tool| tool["name"] == "preview_live_changes")
        .unwrap();
    assert_eq!(preview_tool["annotations"]["readOnlyHint"], true);
    assert!(
        !preview_tool["inputSchema"]
            .to_string()
            .contains("set_assignment")
    );
    let read = client.tool("get_live_plan", json!({"task_ids": [2, 4]}));
    assert_eq!(read["task_ids"], json!([2, 4]));
    let operations = json!([{"op": "edit_task", "task": 2, "name": "Confirm parts"}]);
    let preview = client.tool(
        "preview_live_changes",
        json!({"expected_revision": read["revision"], "operations": operations}),
    );
    assert_eq!(preview["operations"], operations);

    assert_eq!(client.tool("get_live_state", json!({}))["dirty"], true);
    let input = client.tool(
        "send_live_input",
        json!({"input": {"type": "text", "text": "Live edit"}}),
    );
    assert_eq!(input["typed"], "Live edit");
    assert_eq!(
        client.tool("get_live_controls", json!({"search": "Gantt"}))["search"],
        "Gantt"
    );
    let commands = json!([{"type": "control", "target": "Gantt", "action": "click"}, {"type": "key", "key": "F2"},
        {"type": "text", "text": "Review"}]);
    let queued = client.tool("queue_live_inputs", json!({"commands": commands}));
    assert_eq!(queued["commands"][0], commands[0]);
    assert_eq!(queued["commands"][1]["key"], "F2");
    assert_eq!(queued["commands"][2], commands[2]);
    assert_eq!(
        client.tool("stop_live_queue", json!({"queue_id": 4}))["stopped"],
        4
    );
    let capture = client.call("capture_live_window", json!({}));
    assert_eq!(capture["structuredContent"]["width"], 1260);
    let image = &capture["content"][1];
    assert_eq!(image["mimeType"], "image/png");
    assert_eq!(image["data"], "iVBORw==");

    let wrong_path = directory.path().join("wrong.json");
    let mut wrong_key: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let first_byte = wrong_key["secret"][0].as_u64().unwrap();
    wrong_key["secret"][0] = json!(first_byte ^ 1);
    fs::write(&wrong_path, wrong_key.to_string()).unwrap();
    let mut unpaired =
        Client::start_with(["--live-desktop".into(), wrong_path.display().to_string()]);
    unpaired.error("get_live_state", json!({}), "desktop_unavailable");
    drop(listener);
    assert!(!path.exists());
    client.error("get_live_state", json!({}), "desktop_unavailable");
}

#[test]
fn agents_can_read_declared_and_driving_task_paths() {
    let (_directory, path) = sample();
    let original = fs::read(&path).unwrap();
    let mut client = Client::start(&path);
    let query = json!({"project_id": "field", "task_id": 3});
    let task = client.tool("get_task", query.clone());
    let response = client.tool("get_task_path", query);
    assert_eq!(response["revision"], task["revision"]);
    assert_eq!(response["task_id"], 3);
    let paths = &response["paths"];
    let incoming = json!({"tasks": [2], "links": [{"predecessor": 2, "successor": 3}]});
    let outgoing = json!({"tasks": [7], "links": [{"predecessor": 3, "successor": 7}]});
    assert_eq!(paths["predecessors"], incoming);
    assert_eq!(paths["driving_predecessors"], incoming);
    assert_eq!(paths["successors"], outgoing);
    assert_eq!(paths["driven_successors"], outgoing);
    let release = client.tool(
        "get_task_path",
        json!({"project_id": "field", "task_id": 7}),
    );
    assert_eq!(
        release["paths"]["predecessors"]["tasks"],
        json!([2, 3, 5, 6])
    );
    assert_eq!(
        release["paths"]["driving_predecessors"]["tasks"],
        json!([2, 3])
    );
    client.error(
        "get_task_path",
        json!({"project_id": "field", "task_id": 100}),
        "unknown_task",
    );
    assert_eq!(fs::read(&path).unwrap(), original);
}

#[test]
fn agents_can_preview_and_save_a_network_layout_without_rescheduling() {
    use base64::{Engine, engine::general_purpose::STANDARD};

    let (_dir, path) = sample();
    let original = fs::read(&path).unwrap();
    let mut client = Client::start(&path);
    let project = client.tool("get_project", json!({"project_id":"field"}));
    let preview = client.tool("preview_changes", json!({
        "project_id": "field",
        "expected_revision": project["revision"],
        "operations": [{
            "op": "set_network_layout",
            "layout": {
                "arrangement": "centered_down",
                "grid": {"fit_columns": true, "fit_rows": true, "column_alignment": "end", "row_alignment": "center"},
                "manual": true,
                "positions": {"2": {"x": 130, "y": 160}},
                "link_labels": true,
                "routes": [{"source": 2, "target": 3, "corners": [{"x": 270, "y": 166}]}],
                "appearance": {"background": "#e8edf5", "pattern": "grid", "critical_link_color": "#982b50"},
                "print_paper": "letter_portrait",
                "print_legend": "every_page",
                "keep_cards_together": false,
                "card_templates": {
                    "templates": {"Risk review": {"columns": 1, "fields": ["duration", "empty", "progress"], "hide_field_labels": true, "border_shape": "capsule", "border_width": 3, "row_gridlines": true, "column_gridlines": false, "fill_pattern": "light_dots"}},
                    "assignments": {"critical": "Risk review"},
                    "overrides": {"2": "Risk review"}
                }
            }
        }]
    }));
    assert_eq!(fs::read(&path).unwrap(), original);
    let changes = &preview["changes"];
    assert_eq!(changes["affected_task_count"], 0);
    assert_eq!(
        changes["after"]["network_layout"]["arrangement"],
        "centered_down"
    );
    assert_eq!(
        changes["after"]["network_layout"]["keep_cards_together"],
        false
    );
    assert_eq!(
        changes["after"]["network_layout"]["grid"],
        json!({
            "fit_columns": true, "fit_rows": true, "column_alignment": "end", "row_alignment": "center"
        })
    );
    assert_eq!(
        changes["after"]["network_layout"]["positions"]["2"]["x"],
        130
    );
    assert_eq!(
        changes["after"]["network_layout"]["routes"][0]["corners"][0]["y"],
        166
    );
    assert_eq!(
        changes["after"]["network_layout"]["appearance"]["pattern"],
        "grid"
    );
    assert_eq!(
        changes["after"]["network_layout"]["card_templates"]["assignments"]["critical"],
        "Risk review"
    );
    let template =
        &changes["after"]["network_layout"]["card_templates"]["templates"]["Risk review"];
    assert_eq!(template["columns"], 1);
    assert_eq!(template["fields"], json!(["duration", "empty", "progress"]));
    assert_eq!(template["hide_field_labels"], true);
    assert_eq!(template["border_shape"], "capsule");
    assert_eq!(template["border_width"], 3);
    assert_eq!(template["row_gridlines"], true);
    assert_eq!(template["column_gridlines"], false);
    assert_eq!(template["fill_pattern"], "light_dots");
    assert_eq!(
        changes["after"]["network_layout"]["card_templates"]["overrides"]["2"],
        "Risk review"
    );
    assert_ne!(
        changes["before"]["network_layout"],
        changes["after"]["network_layout"]
    );
    client.tool(
        "apply_changes",
        json!({"project_id":"field","preview_id":preview["preview_id"]}),
    );
    let reopened = client.tool("get_project", json!({"project_id":"field"}));
    assert_eq!(
        reopened["project"]["network_layout"],
        changes["after"]["network_layout"]
    );
    let before_export = fs::read(&path).unwrap();
    let output = client.call("export_network_pdf", json!({"project_id": "field"}));
    assert_eq!(output["isError"], false);
    assert_eq!(
        output["structuredContent"]["revision"],
        reopened["revision"]
    );
    let resource = output["content"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["type"] == "resource")
        .unwrap();
    assert_eq!(resource["resource"]["mimeType"], "application/pdf");
    let bytes = STANDARD
        .decode(resource["resource"]["blob"].as_str().unwrap())
        .unwrap();
    assert!(bytes.starts_with(b"%PDF-"));
    let portrait_size = b"/MediaBox [0 0 612 792]";
    assert!(
        bytes
            .windows(portrait_size.len())
            .any(|bytes| bytes == portrait_size)
    );
    assert_eq!(fs::read(&path).unwrap(), before_export);
}

#[test]
fn agents_can_preview_apply_and_clear_graphical_indicators() {
    let (_dir, path) = sample();
    let original = fs::read(&path).unwrap();
    let mut client = Client::start(&path);
    let project = client.tool("get_project", json!({"project_id":"field"}));
    let proposal = client.tool("preview_changes", json!({
        "project_id":"field","expected_revision":project["revision"],
        "operations":[
            {"op":"save_custom_field","scope":"task","kind":"number","slot":1,"name":"Progress point",
             "indicators":{"tasks":[
                {"test":"greater_than","values":["[% Complete]"],"icon":"red_square"},
                {"test":"any_value","icon":"green_check"}
             ]}},
            {"op":"set_custom_field_value","field":188743767,"task":2,"value":"25"}
        ]
    }));
    assert_eq!(fs::read(&path).unwrap(), original);
    let affected = proposal["changes"]["affected_tasks"].as_array().unwrap();
    let task = affected
        .iter()
        .find(|task| task["after"]["id"] == 2)
        .unwrap();
    assert_eq!(task["after"]["custom_values"][0]["indicator"], "red_square");
    assert_eq!(task["after"]["custom_values"][0]["display"], "25");
    let applied = client.tool(
        "apply_changes",
        json!({"project_id":"field","preview_id":proposal["preview_id"]}),
    );
    let read = client.tool("get_task", json!({"project_id":"field","task_id":2}));
    assert_eq!(read["task"]["custom_values"][0]["indicator"], "red_square");

    let blank = client.tool("get_task", json!({"project_id":"field","task_id":3}));
    assert!(blank["task"]["custom_values"][0]["value"].is_null());
    assert_eq!(
        blank["task"]["custom_values"][0]["indicator"],
        "green_check"
    );
    let cleared = client.tool(
        "preview_changes",
        json!({
            "project_id":"field","expected_revision":applied["revision"],
            "operations":[{"op":"set_custom_field_indicators","field":188743767,"indicators":null}]
        }),
    );
    let changed = cleared["changes"]["affected_tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["after"]["id"] == 2)
        .unwrap();
    assert!(changed["after"]["custom_values"][0]["indicator"].is_null());
    assert_eq!(changed["after"]["custom_values"][0]["display"], "25");
}

#[test]
fn agents_can_configure_and_preview_custom_field_rollups() {
    let (_directory, path) = sample();
    let mut client = Client::start(&path);
    let project = client.tool("get_project", json!({"project_id":"field"}));
    let field = 188743767;
    let proposal = client.tool("preview_changes", json!({
        "project_id":"field","expected_revision":project["revision"],
        "operations":[
            {"op":"save_custom_field","scope":"task","kind":"number","slot":1,"name":"Points","rollup":"sum"},
            {"op":"set_custom_field_value","field":field,"task":2,"value":"8.5"},
            {"op":"set_custom_field_value","field":field,"task":3,"value":"4"}
        ]
    }));
    assert_eq!(
        proposal["changes"]["after"]["custom_values"][0]["display"],
        "12.5"
    );
    assert!(
        proposal["changes"]["affected_tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|task| {
                task["after"]["id"] == 1 && task["after"]["custom_values"][0]["calculated"] == true
            })
    );
    let applied = client.tool(
        "apply_changes",
        json!({"project_id":"field","preview_id":proposal["preview_id"]}),
    );
    let row = client.tool("get_task", json!({"project_id":"field","task_id":1}));
    assert_eq!(row["task"]["custom_values"][0]["display"], "12.5");
    assert_eq!(row["task"]["custom_values"][0]["default"], false);

    let edit = client.tool(
        "preview_changes",
        json!({
            "project_id":"field","expected_revision":applied["revision"],
            "operations":[{"op":"set_custom_field_value","field":field,"task":2,"value":"10"}]
        }),
    );
    assert_eq!(
        edit["changes"]["after"]["custom_values"][0]["display"],
        "14"
    );
    assert!(
        edit["changes"]["affected_tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|task| {
                task["after"]["id"] == 1 && task["after"]["custom_values"][0]["display"] == "14"
            })
    );
}

#[test]
fn agents_can_read_grouped_resource_usage_without_changing_the_plan() {
    let (_directory, path) = sample();
    let mut client = Client::start(&path);
    let project = client.tool("get_project", json!({"project_id": "field"}));
    let preview = client.tool("preview_changes", json!({
        "project_id": "field", "expected_revision": project["revision"],
        "operations": [
            {"op":"add_resource","kind":"work","name":"Bench crew","alias":"bench","standard_rate_cents":6000},
            {"op":"set_assignment","task":2,"resource":{"ref":"bench"},"amount":{"kind":"work_units","value":10000}},
            {"op":"set_assignment","task":5,"resource":{"ref":"bench"},"amount":{"kind":"work_units","value":5000}}
        ]
    }));
    let applied = client.tool(
        "apply_changes",
        json!({"project_id":"field","preview_id":preview["preview_id"]}),
    );
    let resource = &applied["created"]["resources"]["bench"];
    let saved = fs::read(&path).unwrap();
    let result = client.tool(
        "get_resource_usage",
        json!({
            "project_id":"field","resource_ids":[resource],"from":"2026-01-09","periods":4
        }),
    );
    assert_eq!(result["revision"], applied["revision"]);
    assert_eq!(result["unit_scale"], 10_000);
    assert_eq!(result["next_from"], "2026-01-13");
    let friday = &result["periods"][0];
    assert_eq!(friday["peak_units"], 15_000);
    assert_eq!(friday["work_minutes"], 720);
    assert_eq!(friday["work_capacity_minutes"], 480.0);
    assert_eq!(friday["overallocation_minutes"], 240.0);
    assert_eq!(friday["percent_allocation"], 150.0);
    assert_eq!(friday["cost_cents"], "72000");
    let monday_holiday = &result["periods"][3];
    assert_eq!(monday_holiday["work_capacity_minutes"], 0.0);
    assert!(monday_holiday["percent_allocation"].is_null());
    assert_eq!(monday_holiday["cumulative_work_minutes"], 720);
    client.error(
        "get_resource_usage",
        json!({"project_id":"field","resource_ids":[400]}),
        "unknown_resource",
    );
    assert_eq!(fs::read(&path).unwrap(), saved);
}

#[test]
fn agents_can_read_preview_and_save_a_linked_plan() {
    let (_directory, path) = sample();
    let original = fs::read(&path).unwrap();
    let mut client = Client::start(&path);
    let tools = client.request("tools/list", json!({}));
    let tools = tools["tools"].as_array().unwrap();
    assert!(tools.iter().any(
        |tool| tool["name"] == "preview_changes" && tool["annotations"]["readOnlyHint"] == true
    ));
    assert!(
        tools.iter().any(|tool| tool["name"] == "apply_changes"
            && tool["annotations"]["destructiveHint"] == true)
    );
    assert_eq!(
        client.tool("list_projects", json!({}))["projects"],
        json!(["field"])
    );
    let project = client.tool("get_project", json!({"project_id": "field"}));
    let revision = project["revision"].clone();
    let first_page = client.tool("list_tasks", json!({"project_id": "field", "limit": 1}));
    assert_eq!(first_page["tasks"].as_array().unwrap().len(), 1);
    assert_eq!(first_page["next_offset"], 1);
    let preview = client.tool("preview_changes", json!({
        "project_id": "field", "expected_revision": revision,
        "operations": [
            {"op":"add_resource", "name":"QA", "alias":"qa", "kind":"work", "standard_rate_cents":1000},
            {"op":"add_task", "name":"Review", "alias":"review", "duration_minutes":120},
            {"op":"add_task", "name":"Release", "alias":"release", "duration_minutes":0,
             "predecessors":[{"task":{"ref":"review"}, "kind":"fs", "lag_minutes":30}]},
            {"op":"set_assignment", "task":{"ref":"review"}, "resource":{"ref":"qa"},
             "amount":{"kind":"work_units", "value":10000}}
        ]
    }));
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(
        preview["changes"]["added_task_ids"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        preview["changes"]["added_resource_ids"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let args = json!({"project_id":"field", "preview_id":preview["preview_id"]});
    let applied = client.tool("apply_changes", args.clone());
    assert_eq!(
        applied["added"]["task_ids"],
        preview["changes"]["added_task_ids"]
    );
    assert_eq!(
        applied["added"]["resource_ids"],
        preview["changes"]["added_resource_ids"]
    );
    let revised = fs::read(&path).unwrap();
    assert_ne!(revised, original);
    assert_eq!(client.tool("apply_changes", args), applied);
    assert_eq!(fs::read(&path).unwrap(), revised);

    let release = applied["created"]["tasks"]["release"].clone();
    let review = applied["created"]["tasks"]["review"].clone();
    let qa = applied["created"]["resources"]["qa"].clone();
    let task = client.tool("get_task", json!({"project_id":"field", "task_id":release}));
    assert_eq!(
        task["predecessors"],
        json!([{"task_id":review,"kind":"fs","lag_minutes":30}])
    );
    assert_eq!(task["task"]["milestone"], true);
    let resource = client.tool(
        "get_resource",
        json!({"project_id":"field","resource_id":qa}),
    );
    assert_eq!(resource["assignments"][0]["task_id"], review);
    assert_eq!(resource["assignments"][0]["work_minutes"], 120);
    assert_eq!(
        open_native(&path).unwrap().tasks.last().unwrap().name,
        "Release"
    );
}

#[test]
fn invalid_busy_and_stale_edits_leave_the_saved_plan_intact() {
    let (_directory, path) = sample();
    let (mut original, revision) = open_native_snapshot(&path).unwrap();
    let original_bytes = fs::read(&path).unwrap();
    let mut first = Client::start(&path);
    let mut second = Client::start(&path);

    first.error(
        "get_project",
        json!({"project_id":"../unconfigured.jplan"}),
        "unknown_project",
    );
    first.error(
        "preview_changes",
        json!({
            "project_id":"field", "expected_revision": revision,
            "operations":[
                {"op":"add_task", "name":"Never saved", "duration_minutes":480},
                {"op":"remove_task", "task":999999}
            ]
        }),
        "invalid_edit",
    );
    assert_eq!(fs::read(&path).unwrap(), original_bytes);

    let preview_args = json!({
        "project_id":"field", "expected_revision": revision,
        "operations":[{"op":"edit_task", "task":2, "name":"Agent update"}]
    });
    let first_preview = first.tool("preview_changes", preview_args.clone());
    let second_preview = second.tool("preview_changes", preview_args.clone());
    let first_apply = json!({"project_id":"field","preview_id":first_preview["preview_id"]});
    let second_apply = json!({"project_id":"field","preview_id":second_preview["preview_id"]});

    let lock_path = path.with_file_name(".field.jplan.jacaplan.lock");
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(lock_path)
        .unwrap();
    lock.try_lock().unwrap();
    first.error("apply_changes", first_apply.clone(), "project_busy");
    assert_eq!(fs::read(&path).unwrap(), original_bytes);
    drop(lock);

    first.tool("apply_changes", first_apply);
    let saved = fs::read(&path).unwrap();
    second.error("apply_changes", second_apply, "stale_revision");
    second.error("preview_changes", preview_args, "stale_revision");
    original.name = "Concurrent desktop save".into();
    assert!(save_native_versioned(&path, &original, Some(&revision)).is_err());
    assert_eq!(fs::read(&path).unwrap(), saved);
    assert_eq!(open_native(&path).unwrap().tasks[1].name, "Agent update");
}

#[test]
fn agents_can_preview_and_resolve_a_manual_placeholder() {
    let (_directory, path) = sample();
    let mut client = Client::start(&path);
    let revision = client.tool("get_project", json!({"project_id": "field"}))["revision"].clone();
    let preview = client.tool("preview_changes", json!({
        "project_id": "field", "expected_revision": revision,
        "operations": [
            {"op":"add_task", "name":"Held task", "duration_minutes":480, "alias":"held"},
            {"op":"set_task_mode", "task":{"ref":"held"}, "mode":{"kind":"manual", "start":"Awaiting access", "duration":"1d"}}
        ]
    }));
    let saved = client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    let id = &saved["created"]["tasks"]["held"];
    let read = client.tool("get_task", json!({"project_id":"field", "task_id":id}));
    assert_eq!(read["task"]["mode"], "placeholder");
    assert_eq!(read["manual_inputs"]["start"], "Awaiting access");
    assert!(read["task"]["finish"].is_null());
    let preview = client.tool("preview_changes", json!({
        "project_id":"field", "expected_revision":read["revision"],
        "operations":[{"op":"set_task_date", "task":id, "edge":"start", "at":"2026-01-13T08:00"}]
    }));
    client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    let read = client.tool("get_task", json!({"project_id":"field", "task_id":id}));
    assert_eq!(read["task"]["mode"], "manual");
    assert_eq!(read["task"]["finish"], "2026-01-13T17:00:00");
}

#[test]
fn agents_can_change_the_schedule_direction_and_task_placement() {
    let (_directory, path) = sample();
    let mut client = Client::start(&path);
    let original = client.tool("get_project", json!({"project_id":"field"}));
    let preview = client.tool("preview_changes", json!({
        "project_id":"field", "expected_revision":original["revision"],
        "operations":[
            {"op":"set_project_anchor", "anchor":{"kind":"finish", "at":"2026-01-23T17:00"}},
            {"op":"add_task", "name":"Early review", "duration_minutes":60, "duration_basis":"elapsed", "alias":"review"},
            {"op":"edit_task", "task":{"ref":"review"}, "duration_minutes":90},
            {"op":"set_task_placement", "task":{"ref":"review"}, "placement":"as_soon_as_possible"}
        ]
    }));
    let saved = client.tool(
        "apply_changes",
        json!({
            "project_id":"field", "preview_id":preview["preview_id"]
        }),
    );
    let read = client.tool("get_project", json!({"project_id":"field"}));
    assert_eq!(read["project"]["finish_anchor"], "2026-01-23T17:00:00");
    assert_eq!(read["project"]["scheduled_finish"], "2026-01-23T17:00:00");
    let task = client.tool(
        "get_task",
        json!({
            "project_id":"field", "task_id":saved["created"]["tasks"]["review"]
        }),
    );
    assert_eq!(task["task"]["placement"], "as_soon_as_possible");
    assert_eq!(task["task"]["duration_basis"], "elapsed");
    assert_eq!(task["task"]["duration_minutes"], 90);
    assert_eq!(task["task"]["start"], read["project"]["scheduled_start"]);

    let preview = client.tool("preview_changes", json!({
        "project_id":"field", "expected_revision":read["revision"],
        "operations":[{"op":"set_project_anchor", "anchor":{"kind":"start", "date":"2026-02-02"}}]
    }));
    client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    let read = client.tool("get_project", json!({"project_id":"field"}));
    assert!(read["project"]["finish_anchor"].is_null());
    assert_eq!(read["project"]["start_date"], "2026-02-02");
}

#[test]
fn agents_can_preview_apply_and_clear_finish_date_leveling() {
    let (_directory, path) = sample();
    let mut client = Client::start(&path);
    let original = client.tool("get_project", json!({"project_id":"field"}));
    let preview = client.tool(
        "preview_changes",
        json!({
            "project_id":"field", "expected_revision":original["revision"],
            "operations":[
                {"op":"set_project_anchor", "anchor":{"kind":"finish", "at":"2026-01-23T17:00"}},
                {"op":"add_task", "name":"First check", "duration_minutes":60, "alias":"first"},
                {"op":"add_task", "name":"Second check", "duration_minutes":60, "alias":"second"},
                {"op":"add_resource", "name":"Verifier", "kind":"work", "alias":"verifier"},
                {"op":"set_assignment", "task":{"ref":"first"}, "resource":{"ref":"verifier"},
                 "amount":{"kind":"work_units", "value":10000}},
                {"op":"set_assignment", "task":{"ref":"second"}, "resource":{"ref":"verifier"},
                 "amount":{"kind":"work_units", "value":10000}}
            ]
        }),
    );
    let seeded = client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    let saved = fs::read(&path).unwrap();
    let verifier = &seeded["created"]["resources"]["verifier"];
    let second = &seeded["created"]["tasks"]["second"];
    client.error(
        "preview_changes",
        json!({
            "project_id":"field", "expected_revision":seeded["revision"],
            "operations":[{"op":"apply_leveling", "scope":{"kind":"resources", "resources":[0]}}]
        }),
        "invalid_edit",
    );
    let preview = client.tool("preview_changes", json!({
        "project_id":"field", "expected_revision":seeded["revision"],
        "operations":[{"op":"apply_leveling", "scope":{"kind":"resources", "resources":[verifier]}}]
    }));
    assert_eq!(fs::read(&path).unwrap(), saved);
    assert_eq!(preview["changes"]["before"]["overallocation_count"], 1);
    assert_eq!(preview["changes"]["after"]["overallocation_count"], 0);
    assert_eq!(
        preview["changes"]["after"]["leveling_options"]["scope"],
        json!({"kind":"resources", "resources":[verifier]})
    );
    client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    let leveled = client.tool("get_task", json!({"project_id":"field", "task_id":second}));
    assert!(open_native(&path).unwrap().resources.leveled);
    assert_eq!(leveled["task"]["leveling_adjusted"], true);
    assert_eq!(leveled["task"]["start"], "2026-01-23T15:00:00");

    let preview = client.tool(
        "preview_changes",
        json!({
            "project_id":"field", "expected_revision":leveled["revision"],
            "operations":[{"op":"clear_leveling"}]
        }),
    );
    assert_eq!(preview["changes"]["after"]["leveling_active"], false);
    assert_eq!(preview["changes"]["after"]["overallocation_count"], 1);
    client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    let cleared = client.tool("get_task", json!({"project_id":"field", "task_id":second}));
    assert!(!open_native(&path).unwrap().resources.leveled);
    assert_eq!(cleared["task"]["start"], "2026-01-23T16:00:00");

    let preview = client.tool("preview_changes", json!({
        "project_id":"field", "expected_revision":cleared["revision"],
        "operations":[{"op":"set_assignment_leveling_delay", "task":second, "resource":verifier, "minutes":-60}]
    }));
    assert_eq!(preview["changes"]["after"]["overallocation_count"], 0);
    client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    let resource = client.tool(
        "get_resource",
        json!({"project_id":"field", "resource_id":verifier}),
    );
    let assignment = resource["assignments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| &row["task_id"] == second)
        .unwrap();
    assert_eq!(assignment["leveling_delay_minutes"], -60);
    assert_eq!(assignment["start"], "2026-01-23T15:00:00");
}

#[test]
fn agents_can_link_a_summary_and_set_its_schedule_constraints() {
    let (_directory, path) = sample();
    let mut client = Client::start(&path);
    let original = client.tool("get_project", json!({"project_id":"field"}));
    let preview = client.tool("preview_changes", json!({
        "project_id":"field", "expected_revision":original["revision"],
        "operations":[
            {"op":"edit_task", "task":4, "predecessors":[{"task":2, "kind":"fs"}]},
            {"op":"set_task_constraint", "task":4, "constraint":{"kind":"start_no_earlier", "at":"2026-01-14T08:00"}},
            {"op":"set_task_deadline", "task":4, "at":"2026-01-16T17:00"}
        ]
    }));
    client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    let summary = client.tool("get_task", json!({"project_id":"field", "task_id":4}));
    assert_eq!(summary["predecessors"][0]["task_id"], 2);
    assert_eq!(summary["constraint"]["kind"], "start_no_earlier");
    assert_eq!(summary["deadline"], "2026-01-16T17:00:00");
    let child = client.tool("get_task", json!({"project_id":"field", "task_id":5}));
    assert_eq!(child["task"]["start"], "2026-01-14T08:00:00");
    assert_eq!(child["summary_start_constraint"]["task_id"], 4);
    let saved = fs::read(&path).unwrap();
    client.error(
        "preview_changes",
        json!({
            "project_id":"field", "expected_revision":summary["revision"],
            "operations":[{"op":"edit_task", "task":4, "predecessors":[{"task":5, "kind":"fs"}]}]
        }),
        "invalid_edit",
    );
    assert_eq!(fs::read(&path).unwrap(), saved);
}

#[test]
fn agents_can_edit_the_start_delay_and_pauses_on_one_assignment() {
    let (_directory, path) = sample();
    let mut client = Client::start(&path);
    let original = client.tool("get_project", json!({"project_id":"field"}));
    let preview = client.tool("preview_changes", json!({
        "project_id":"field", "expected_revision":original["revision"],
        "operations":[
            {"op":"set_project_anchor", "anchor":{"kind":"start", "date":"2026-01-12"}},
            {"op":"add_task", "name":"Inspect installation", "duration_minutes":60, "alias":"inspect"},
            {"op":"add_resource", "name":"Inspector", "kind":"work", "alias":"inspector"},
            {"op":"set_assignment", "task":{"ref":"inspect"}, "resource":{"ref":"inspector"},
             "amount":{"kind":"work_units", "value":10000}},
            {"op":"set_assignment_timing", "task":{"ref":"inspect"}, "resource":{"ref":"inspector"},
             "start_delay_minutes":30,
                 "splits":[{"pause":"2026-01-13T09:00", "resume":"2026-01-13T09:15"}]}
        ]
    }));
    let applied = client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    let resource = client.tool(
        "get_resource",
        json!({"project_id":"field", "resource_id":applied["created"]["resources"]["inspector"]}),
    );
    let row = &resource["assignments"][0];
    assert_eq!(row["start"], "2026-01-13T08:30:00");
    assert_eq!(row["finish"], "2026-01-13T09:45:00");
    assert_eq!(row["start_delay_minutes"], 30);
    assert_eq!(
        row["splits"],
        json!([{"pause":"2026-01-13T09:00:00", "resume":"2026-01-13T09:15:00"}])
    );
    assert_eq!(row["work_minutes"], 60);
}

#[test]
fn agents_can_capture_compare_and_clear_numbered_baselines() {
    let (_directory, path) = sample();
    let mut client = Client::start(&path);
    let original = client.tool("get_project", json!({"project_id":"field"}));
    let preview = client.tool(
        "preview_changes",
        json!({
            "project_id":"field", "expected_revision":original["revision"],
            "operations":[
                {"op":"capture_baseline", "saved_on":"2026-01-09"},
                {"op":"edit_task", "task":2, "duration_minutes":120},
                {"op":"capture_baseline", "slot":10, "saved_on":"2026-01-13"}
            ]
        }),
    );
    assert_eq!(
        preview["changes"]["after"]["baselines"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(open_native(&path).unwrap().baselines().next().is_none());
    client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    let row = client.tool("get_task", json!({"project_id":"field", "task_id":2}));
    assert_eq!(row["baselines"][0]["slot"], 0);
    assert_eq!(row["baselines"][0]["duration_minutes"], 480);
    assert_eq!(row["baselines"][1]["slot"], 10);
    assert_eq!(row["baselines"][1]["duration_minutes"], 120);
    let preview = client.tool(
        "preview_changes",
        json!({
            "project_id":"field", "expected_revision":row["revision"],
            "operations":[{"op":"clear_baseline", "slot":10}]
        }),
    );
    client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    let plan = open_native(&path).unwrap();
    assert!(plan.baseline_at(0).is_some());
    assert!(plan.baseline_at(10).is_none());
}

#[test]
fn agents_can_preview_selected_baseline_rows_and_parent_rollups() {
    let (_directory, path) = sample();
    let mut client = Client::start(&path);
    let original = client.tool("get_project", json!({"project_id":"field"}));
    let preview = client.tool(
        "preview_changes",
        json!({
            "project_id":"field", "expected_revision":original["revision"],
            "operations":[
                {"op":"capture_baseline", "slot":3, "saved_on":"2026-01-09"},
                {"op":"edit_task", "task":2, "duration_minutes":120},
                {"op":"edit_task", "task":3, "duration_minutes":60}
            ]
        }),
    );
    client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    let row = client.tool("get_task", json!({"project_id":"field", "task_id":3}));
    assert_eq!(row["baselines"][0]["duration_minutes"], 1440);
    let preview = client.tool(
        "preview_changes",
        json!({
            "project_id":"field", "expected_revision":row["revision"],
            "operations":[
                {"op":"capture_baseline", "slot":3, "saved_on":"2026-01-13", "tasks":[3], "rollup_to_all_summaries":true}
            ]
        }),
    );
    let affected = preview["changes"]["affected_tasks"].as_array().unwrap();
    assert_eq!(affected.len(), 2);
    assert_eq!(affected[0]["after"]["id"], 1);
    assert_eq!(affected[1]["after"]["id"], 3);
    assert_eq!(
        affected[1]["before"]["baselines"][0]["duration_minutes"],
        1440
    );
    assert_eq!(affected[1]["after"]["baselines"][0]["duration_minutes"], 60);
    let before = open_native(&path).unwrap();
    assert_eq!(
        before.baseline_at(3).unwrap().tasks[&TaskId(3)]
            .duration
            .minutes(),
        1440
    );
    client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    let row = client.tool("get_task", json!({"project_id":"field", "task_id":2}));
    assert_eq!(row["baselines"][0]["duration_minutes"], 480);

    let preview = client.tool(
        "preview_changes",
        json!({
            "project_id":"field", "expected_revision":row["revision"],
            "operations":[{"op":"clear_baseline", "slot":3, "tasks":[3]}]
        }),
    );
    let affected = preview["changes"]["affected_tasks"].as_array().unwrap();
    assert_eq!(affected.len(), 1);
    assert_eq!(affected[0]["after"]["id"], 3);
    assert_eq!(affected[0]["after"]["baselines"], json!([]));
    client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    let after = open_native(&path).unwrap();
    assert!(!after.baseline_at(3).unwrap().tasks.contains_key(&TaskId(3)));
    assert!(after.baseline_at(3).unwrap().tasks.contains_key(&TaskId(1)));
}

#[test]
fn agents_can_preview_copy_and_clear_interim_dates() {
    let (_directory, path) = sample();
    let mut client = Client::start(&path);
    let original = client.tool("get_project", json!({"project_id":"field"}));
    let preview = client.tool("preview_changes", json!({
        "project_id":"field", "expected_revision":original["revision"],
        "operations":[
            {"op":"capture_baseline", "slot":6, "saved_on":"2026-01-09"},
            {"op":"edit_task", "task":2, "duration_minutes":120},
            {"op":"save_interim_plan", "slot":1, "saved_on":"2026-01-14", "source":{"kind":"baseline","slot":6}, "tasks":[2]},
            {"op":"save_interim_plan", "slot":10, "saved_on":"2026-01-15"},
            {"op":"save_interim_plan", "slot":10, "saved_on":"2026-01-16", "source":{"kind":"interim","slot":1}, "tasks":[2]}
        ]
    }));
    assert_eq!(
        preview["changes"]["after"]["interim_plans"][0]["task_count"],
        1
    );
    assert_eq!(
        preview["changes"]["after"]["interim_plans"][1]["task_count"],
        7
    );
    let changes = preview["changes"]["affected_tasks"].as_array().unwrap();
    let task = changes.iter().find(|row| row["after"]["id"] == 2).unwrap();
    assert_eq!(
        task["after"]["interim_plans"][0]["finish"],
        "2026-01-09T17:00:00"
    );
    assert_eq!(
        task["after"]["interim_plans"][1]["finish"],
        "2026-01-09T17:00:00"
    );
    assert!(open_native(&path).unwrap().interim_plans.is_empty());
    client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    let row = client.tool("get_task", json!({"project_id":"field", "task_id":2}));
    assert_eq!(row["interim_plans"][0]["slot"], 1);
    assert_eq!(row["interim_plans"][1]["slot"], 10);
    let preview = client.tool(
        "preview_changes",
        json!({
            "project_id":"field", "expected_revision":row["revision"],
            "operations":[{"op":"clear_interim_plan", "slot":10, "tasks":[2]}]
        }),
    );
    assert_eq!(preview["changes"]["affected_task_count"], 1);
    assert_eq!(
        preview["changes"]["affected_tasks"][0]["after"]["interim_plans"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    let plan = open_native(&path).unwrap();
    assert_eq!(plan.interim_plans[&1].tasks.len(), 1);
    assert_eq!(plan.interim_plans[&10].tasks.len(), 6);
}

#[test]
fn agents_can_read_paginated_historical_assignment_baselines() {
    let (_directory, path) = sample();
    let mut client = Client::start(&path);
    let original = client.tool("get_project", json!({"project_id":"field"}));
    let preview = client.tool("preview_changes", json!({
        "project_id":"field", "expected_revision":original["revision"],
        "operations":[
            {"op":"add_resource", "name":"Bench crew", "alias":"bench", "kind":"work", "standard_rate_cents":2500},
            {"op":"set_assignment", "task":2, "resource":{"ref":"bench"}, "amount":{"kind":"work_units","value":10000}},
            {"op":"capture_baseline", "slot":5, "saved_on":"2026-01-09"},
            {"op":"set_assignment", "task":2, "resource":{"ref":"bench"}, "amount":null}
        ]
    }));
    assert_eq!(
        preview["changes"]["changed_resource_baseline_ids"],
        json!([1])
    );
    assert_eq!(
        preview["changes"]["after"]["baselines"][0]["assignment_count"],
        1
    );
    assert!(open_native(&path).unwrap().baseline_at(5).is_none());
    client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );

    let resource = client.tool(
        "get_resource",
        json!({"project_id":"field", "resource_id":1}),
    );
    assert_eq!(resource["resource"]["work_minutes"], 0);
    assert_eq!(resource["resource"]["baselines"][0]["work_minutes"], 480);
    assert_eq!(resource["resource"]["baselines"][0]["cost_cents"], "20000");
    let task = client.tool("get_task", json!({"project_id":"field", "task_id":2}));
    assert_eq!(
        task["assignment_baselines"][0]["start"],
        "2026-01-09T08:00:00"
    );
    assert_eq!(task["assignment_baselines"][0]["period_count"], 2);

    let first = client.tool(
        "get_baseline_usage",
        json!({"project_id":"field", "slot":5, "resource_id":1, "task_id":2, "limit":1}),
    );
    assert_eq!(first["periods"][0]["work_minutes"], 480);
    assert_eq!(first["next_offset"], 1);
    let second = client.tool("get_baseline_usage", json!({"project_id":"field", "slot":5, "resource_id":1, "task_id":2, "offset":first["next_offset"], "limit":1}));
    assert_eq!(second["periods"][0]["cost_cents"], "20000");
    assert!(second["next_offset"].is_null());
    let task_usage = client.tool(
        "get_baseline_usage",
        json!({"project_id":"field","slot":5,"task_id":2}),
    );
    let project_usage = client.tool(
        "get_baseline_usage",
        json!({"project_id":"field","slot":5,"limit":1}),
    );
    assert_eq!(task_usage["periods"][0], first["periods"][0]);
    assert_eq!(task_usage["periods"][1], second["periods"][0]);
    assert_eq!(project_usage["periods"][0], task_usage["periods"][0]);
    assert_eq!(project_usage["cost_cents"], "20000");
    assert_eq!(project_usage["next_offset"], 1);
}

#[test]
fn agents_can_export_a_saved_report_and_preview_outline_changes() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use jacaplan_core::{Command, Session, report::ReportTemplate};
    use jacaplan_formats::{reports::designed_report_pdf, save_native};

    let (_directory, path) = sample();
    let mut session = Session::new(open_native(&path).unwrap()).unwrap();
    let report = ReportTemplate::Overview.create("Pilot overview".into());
    session
        .execute(Command::SaveReport {
            index: None,
            report: report.clone(),
        })
        .unwrap();
    save_native(&path, session.plan()).unwrap();
    let original = fs::read(&path).unwrap();
    let mut client = Client::start(&path);
    let project = client.tool("get_project", json!({"project_id":"field"}));
    assert_eq!(
        project["project"]["reports"],
        json!([{"name":"Pilot overview", "pages":1}])
    );
    let result = client.call(
        "export_report_pdf",
        json!({"project_id":"field", "name":"Pilot overview"}),
    );
    assert_eq!(result["isError"], false);
    assert_eq!(result["structuredContent"]["revision"], project["revision"]);
    let pdf = result["content"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["type"] == "resource")
        .unwrap();
    assert_eq!(pdf["resource"]["mimeType"], "application/pdf");
    let bytes = STANDARD
        .decode(pdf["resource"]["blob"].as_str().unwrap())
        .unwrap();
    assert_eq!(
        bytes,
        designed_report_pdf(session.plan(), session.schedule(), &report).unwrap()
    );
    client.error(
        "export_report_pdf",
        json!({"project_id":"field", "name":"Missing"}),
        "unknown_report",
    );
    assert_eq!(fs::read(&path).unwrap(), original);

    let preview = client.tool("preview_changes", json!({
        "project_id":"field", "expected_revision":project["revision"],
        "operations":[
            {"op":"add_task", "name":"Pilot phase", "duration_minutes":480, "alias":"phase"},
            {"op":"add_task", "name":"Pilot check", "duration_minutes":480, "alias":"check", "predecessors":[{"task":7,"kind":"fs"}]},
            {"op":"indent_task", "task":{"ref":"check"}}
        ]
    }));
    assert_eq!(fs::read(&path).unwrap(), original);
    let check = &preview["created"]["tasks"]["check"];
    client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    let task = client.tool("get_task", json!({"project_id":"field", "task_id":check}));
    assert_eq!(task["task"]["outline_depth"], 1);
    assert_eq!(task["predecessors"][0]["task_id"], 7);
    let preview = client.tool(
        "preview_changes",
        json!({
            "project_id":"field", "expected_revision":task["revision"],
            "operations":[{"op":"outdent_task", "task":check}]
        }),
    );
    client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    let task = client.tool("get_task", json!({"project_id":"field", "task_id":check}));
    assert_eq!(task["task"]["outline_depth"], 0);
    assert_eq!(task["predecessors"][0]["task_id"], 7);
}

#[test]
fn agents_can_create_and_update_recurring_tasks_with_assignments_and_progress() {
    let (_directory, path) = sample();
    let mut client = Client::start(&path);
    let original = client.tool("get_project", json!({"project_id":"field"}));
    let recurrence = |count| {
        json!({
            "start":"2026-01-09", "duration_minutes":60, "every":1,
            "pattern":{"kind":"daily","working_days":true}, "end":{"kind":"count","count":count}
        })
    };
    let preview = client.tool("preview_changes", json!({
        "project_id":"field", "expected_revision":original["revision"],
        "operations":[
            {"op":"add_resource","kind":"work","name":"Coordinator","alias":"coordinator"},
            {"op":"add_recurring_task","name":"Coordination","alias":"coordination","recurrence":recurrence(3)},
            {"op":"set_assignment","task":{"ref":"coordination"},"resource":{"ref":"coordinator"},
             "amount":{"kind":"work_units","value":10000}}
        ]
    }));
    assert_eq!(
        preview["changes"]["added_task_ids"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    assert_eq!(preview["changes"]["after"]["recurring_series_count"], 1);
    assert!(open_native(&path).unwrap().recurring_tasks.is_empty());
    let applied = client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    let summary = &applied["created"]["tasks"]["coordination"];
    let mut record = client.tool("get_task", json!({"project_id":"field", "task_id":summary}));
    let occurrences = &record["recurring_series"]["occurrences"];
    assert_eq!(occurrences.as_object().unwrap().len(), 3);
    let kept = occurrences["2026-01-14"].clone();
    let preview = client.tool("preview_changes", json!({
        "project_id":"field", "expected_revision":record["revision"],
        "operations":[
            {"op":"set_task_progress","task":kept,"progress":{"field":"percent","value":50}},
            {"op":"edit_recurring_task","task":summary,"name":"Project coordination","recurrence":recurrence(2)}
        ]
    }));
    assert_eq!(preview["changes"]["removed_task_ids"], json!([]));
    client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    record = client.tool("get_task", json!({"project_id":"field", "task_id":kept}));
    assert_eq!(&record["recurring_summary_id"], summary);
    assert_eq!(record["task"]["percent_complete"], 50);
    assert_eq!(record["assignments"][0]["resource_id"], 1);
    assert_eq!(open_native(&path).unwrap().recurring_tasks.len(), 1);
}

#[test]
fn agents_can_set_physical_progress_and_read_earned_value_by_status_date() {
    let (_directory, path) = sample();
    let mut client = Client::start(&path);
    let original = client.tool("get_project", json!({"project_id":"field"}));
    let preview = client.tool(
        "preview_changes",
        json!({
            "project_id":"field", "expected_revision":original["revision"],
            "operations":[
                {"op":"add_resource","kind":"work","name":"Technician","alias":"worker","standard_rate_cents":10000},
                {"op":"set_assignment","task":2,"resource":{"ref":"worker"},"amount":{"kind":"work_units","value":10000}},
                {"op":"capture_baseline", "slot":4,"saved_on":"2026-01-08", "tasks":[2]},
                {"op":"set_earned_value_options","baseline_slot":4,"default_method":"physical_percent_complete"},
                {"op":"set_task_earned_value","task":2,"method":"physical_percent_complete","physical_percent_complete":25},
                {"op":"set_status_date","date":"2026-01-09"}
            ]
        }),
    );
    assert_eq!(
        preview["changes"]["after"]["earned_value_options"]["baseline_slot"],
        4
    );
    assert_eq!(open_native(&path).unwrap().earned_value.baseline_slot, 0);
    client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    let report = client.tool(
        "get_earned_value",
        json!({"project_id":"field","limit":1,"offset":1}),
    );
    assert_eq!(report["through"], "2026-01-09");
    assert_eq!(report["slot"], 4);
    assert_eq!(report["next_offset"], 2);
    assert_eq!(report["baselined_rows"], 1);
    assert_eq!(report["project"]["planned_value_cents"], "80000");
    assert_eq!(report["project"]["earned_value_cents"], "20000");
    assert_eq!(report["project"]["earned_value_is_estimate"], false);
    assert_eq!(report["tasks"][0]["task_id"], 2);
    assert_eq!(report["tasks"][0]["progress_used_percent"], 25);
    let detail = client.tool("get_task", json!({"project_id":"field","task_id":2}));
    assert_eq!(detail["task"]["percent_complete"], 0);
    assert_eq!(detail["task"]["physical_percent_complete"], 25);
    let override_date = client.tool(
        "get_earned_value",
        json!({"project_id":"field","through":"2026-01-08"}),
    );
    assert_eq!(override_date["project"]["planned_value_cents"], "0");
    client.error(
        "get_earned_value",
        json!({"project_id":"field","slot":11}),
        "invalid_baseline_slot",
    );
}

#[test]
fn agents_can_save_manually_posted_costs_and_read_them_by_date() {
    let (_directory, path) = sample();
    let mut client = Client::start(&path);
    let original = client.tool("get_project", json!({"project_id":"field"}));
    let preview = client.tool(
        "preview_changes",
        json!({
            "project_id":"field", "expected_revision":original["revision"],
            "operations":[
                {"op":"add_resource","kind":"work","name":"Technician","alias":"worker","standard_rate_cents":10000},
                {"op":"set_assignment","task":2,"resource":{"ref":"worker"},"amount":{"kind":"work_units","value":10000}},
                {"op":"set_manual_actual_costs","enabled":true},
                {"op":"set_assignment_actual_costs","task":2,"resource":{"ref":"worker"},
                 "costs":{"by_date":{"2026-01-09":12345}}}
            ]
        }),
    );
    assert_eq!(preview["changes"]["after"]["manual_actual_costs"], true);
    assert_eq!(preview["changes"]["after"]["actual_cost_cents"], "12345");
    assert!(!open_native(&path).unwrap().resources.manual_actual_costs);
    client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    assert!(open_native(&path).unwrap().resources.manual_actual_costs);
    let detail = client.tool("get_task", json!({"project_id":"field","task_id":2}));
    assert_eq!(
        detail["assignments"][0]["actual_cost_inputs"]["by_date"]["2026-01-09"],
        12_345
    );
    for (through, amount) in [("2026-01-08", "0"), ("2026-01-09", "12345")] {
        let report = client.tool(
            "get_earned_value",
            json!({"project_id":"field", "through":through}),
        );
        assert_eq!(report["project"]["actual_cost_cents"], amount);
    }
}

#[test]
fn agents_can_override_a_completed_assignment_and_restore_the_calculated_cost() {
    let (_directory, path) = sample();
    let mut client = Client::start(&path);
    let project = client.tool("get_project", json!({"project_id":"field"}));
    let preview = client.tool("preview_changes", json!({
        "project_id":"field", "expected_revision":project["revision"],
        "operations":[
            {"op":"add_resource","kind":"work","name":"Technician","alias":"worker","standard_rate_cents":1000},
            {"op":"set_assignment","task":2,"resource":{"ref":"worker"},"amount":{"kind":"work_units","value":10000}},
            {"op":"set_assignment_actual","task":2,"resource":{"ref":"worker"},"date":"2026-01-09","regular_minutes":480,"overtime_minutes":0},
            {"op":"set_task_progress","task":2,"progress":{"field":"percent","value":100}},
            {"op":"set_completed_assignment_actual_cost","task":2,"resource":{"ref":"worker"},
                "cost":{"kind":"total","cents":12345}}
        ]
    }));
    assert_eq!(preview["changes"]["after"]["actual_cost_cents"], "12345");
    assert_eq!(preview["changes"]["after"]["manual_actual_costs"], false);
    client.tool(
        "apply_changes",
        json!({"project_id":"field","preview_id":preview["preview_id"]}),
    );
    let resource = preview["changes"]["added_resource_ids"][0].clone();
    let detail = client.tool("get_task", json!({"project_id":"field","task_id":2}));
    assert_eq!(
        detail["assignments"][0]["completed_actual_cost"]["cents"],
        12_345
    );
    let values = client.tool(
        "get_resource",
        json!({"project_id":"field","resource_id":resource}),
    );
    assert_eq!(values["assignments"][0]["completed"], true);
    assert_eq!(values["assignments"][0]["actual_cost_cents"], "12345");
    let project = client.tool("get_project", json!({"project_id":"field"}));
    let preview = client.tool(
        "preview_changes",
        json!({
            "project_id":"field","expected_revision":project["revision"],
            "operations":[{"op":"set_completed_assignment_actual_cost","task":2,
                "resource":resource, "cost":null}]
        }),
    );
    assert_eq!(preview["changes"]["after"]["actual_cost_cents"], "8000");
    client.tool(
        "apply_changes",
        json!({"project_id":"field","preview_id":preview["preview_id"]}),
    );
    let detail = client.tool("get_task", json!({"project_id":"field","task_id":2}));
    assert!(detail["assignments"][0]["completed_actual_cost"].is_null());
}

#[test]
fn agents_edit_fixed_costs_and_defaults_in_a_single_preview() {
    let (_directory, path) = sample();
    let mut client = Client::start(&path);
    let original = client.tool("get_project", json!({"project_id":"field"}));
    let preview = client.tool(
        "preview_changes",
        json!({
            "project_id":"field", "expected_revision":original["revision"],
            "operations":[
                {"op":"set_default_fixed_cost_accrual","accrual":"end"},
                {"op":"add_task","alias":"permit","name":"Permit","duration_minutes":60},
                {"op":"set_fixed_cost","task":{"ref":"permit"},"cents":25000},
                {"op":"set_fixed_cost","cents":3000,"accrual":"start"}
            ]
        }),
    );
    assert_eq!(preview["changes"]["after"]["forecast_cost_cents"], "28000");
    assert_eq!(preview["changes"]["after"]["fixed_cost"]["cents"], 3_000);
    assert!(
        open_native(&path)
            .unwrap()
            .resources
            .project_fixed_cost
            .is_default()
    );
    client.tool(
        "apply_changes",
        json!({"project_id":"field","preview_id":preview["preview_id"]}),
    );
    let task = preview["changes"]["added_task_ids"][0].clone();
    let detail = client.tool("get_task", json!({"project_id":"field","task_id":task}));
    assert_eq!(detail["task"]["forecast_cost_cents"], "25000");
    assert_eq!(
        detail["task"]["fixed_cost"],
        json!({"cents":25000,"accrual":"finish"})
    );
    assert_eq!(detail["task"]["actual_fixed_cost_cents"], 0);
    assert_eq!(
        open_native(&path)
            .unwrap()
            .resources
            .project_fixed_cost
            .cents,
        3_000
    );
}

#[test]
fn agents_can_define_edit_and_read_custom_fields() {
    let (_directory, path) = sample();
    let mut client = Client::start(&path);
    let revision = client.tool("get_project", json!({"project_id": "field"}))["revision"].clone();
    let original = fs::read(&path).unwrap();
    let preview = client.tool("preview_changes", json!({
        "project_id": "field", "expected_revision": revision,
        "operations": [
            {"op":"save_custom_field", "scope":"task", "kind":"text", "name":"Gate",
             "lookup":["Pending","Ready"], "restricted":true, "default":"Pending"},
            {"op":"save_custom_field", "scope":"resource", "kind":"number", "name":"Score"},
            {"op":"add_resource", "kind":"work", "name":"QA crew", "alias":"qa"},
            {"op":"set_custom_field_value", "field":188743731, "task":2, "value":"Ready"},
            {"op":"set_custom_field_value", "field":205521008, "resource":{"ref":"qa"}, "value":"7.5"}
        ]
    }));
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(
        preview["changes"]["after"]["custom_fields"][0]["id"],
        188743731
    );
    assert!(
        preview["changes"]["affected_tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| {
                row["after"]["id"] == 2 && row["after"]["custom_values"][0]["display"] == "Ready"
            })
    );
    let applied = client.tool(
        "apply_changes",
        json!({
            "project_id": "field", "preview_id": preview["preview_id"],
        }),
    );
    let task = client.tool("get_task", json!({"project_id": "field", "task_id": 2}));
    assert_eq!(task["task"]["custom_values"][0]["value"]["value"], "Ready");
    assert_eq!(task["task"]["custom_values"][0]["default"], false);
    let resource = client.tool(
        "get_resource",
        json!({
            "project_id": "field", "resource_id": applied["created"]["resources"]["qa"],
        }),
    );
    assert_eq!(resource["resource"]["custom_values"][0]["display"], "7.5");
    let plan = open_native(&path).unwrap();
    assert_eq!(plan.custom_fields.len(), 2);
    assert_eq!(
        plan.custom_value(jacaplan_core::CustomFieldId(188743731), 3)
            .unwrap()
            .to_string(),
        "Pending"
    );
}

#[test]
fn agents_can_plan_a_booking_and_move_it_to_another_resource() {
    let (_directory, path) = sample();
    let mut client = Client::start(&path);
    let revision = client.tool("get_project", json!({"project_id":"field"}))["revision"].clone();
    let preview = client.tool("preview_changes", json!({
        "project_id":"field", "expected_revision":revision,
        "operations":[
            {"op":"add_resource","alias":"avery","name":"Avery","kind":"work","max_units":5000},
            {"op":"add_resource","alias":"braxton","name":"Braxton","kind":"work"},
            {"op":"move_team_assignment","task":2,"to":{"ref":"avery"},"start":"2026-01-13T08:00"},
            {"op":"move_team_assignment","task":2,"from":{"ref":"avery"},"to":{"ref":"braxton"}}
        ],
    }));
    assert_eq!(open_native(&path).unwrap().resources.pool.len(), 0);
    assert!(
        preview["changes"]["affected_tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|change| change["after"]["id"] == 2
                && change["after"]["start"] == "2026-01-13T08:00:00")
    );
    let result = client.tool(
        "apply_changes",
        json!({"project_id":"field", "preview_id":preview["preview_id"]}),
    );
    let braxton = &result["created"]["resources"]["braxton"];
    let task = client.tool("get_task", json!({"project_id":"field", "task_id":2}));
    assert_eq!(task["assignments"][0]["resource_id"], *braxton);
    assert_eq!(task["assignments"][0]["amount"], json!({"work_units":5000}));
    assert_eq!(task["assignments"].as_array().unwrap().len(), 1);
    assert_eq!(
        open_native(&path)
            .unwrap()
            .assignment_settings(TaskId(2))
            .assignments
            .len(),
        1
    );
}

#[test]
fn agents_can_preview_and_apply_a_work_contour() {
    let (_directory, path) = sample();
    let mut client = Client::start(&path);
    let revision = client.tool("get_project", json!({"project_id":"field"}))["revision"].clone();
    let preview = client.tool("preview_changes", json!({
        "project_id":"field", "expected_revision":revision,
        "operations":[
            {"op":"add_resource","alias":"worker","name":"Contour worker","kind":"work"},
            {"op":"set_assignment","task":2,"resource":{"ref":"worker"},"amount":{"kind":"work_units","value":10000}},
            {"op":"set_assignment_contour","task":2,"resource":{"ref":"worker"},"contour":"turtle"}
        ],
    }));
    assert_eq!(open_native(&path).unwrap().resources.pool.len(), 0);
    assert!(
        preview["changes"]["affected_tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| { row["after"]["id"] == 2 && row["after"]["duration_minutes"] == 686 })
    );
    client.tool(
        "apply_changes",
        json!({"project_id":"field","preview_id":preview["preview_id"]}),
    );
    let task = client.tool("get_task", json!({"project_id":"field","task_id":2}));
    assert_eq!(task["assignments"][0]["work_contour"], "turtle");
    assert_eq!(task["task"]["work_minutes"], 480);
    let plan = open_native(&path).unwrap();
    assert_eq!(
        plan.assignment_settings(TaskId(2)).planning.assignments[&jacaplan_core::ResourceId(1)]
            .contour,
        jacaplan_core::WorkContour::Turtle
    );
}

#[test]
fn agents_can_edit_and_read_planned_work_by_date() {
    let (_directory, path) = sample();
    let mut client = Client::start(&path);
    let revision = client.tool("get_project", json!({"project_id":"field"}))["revision"].clone();
    let preview = client.tool("preview_changes", json!({
        "project_id":"field", "expected_revision":revision,
        "operations":[
            {"op":"add_resource","alias":"worker","name":"Planner worker","kind":"work","standard_rate_cents":6000},
            {"op":"set_assignment","task":2,"resource":{"ref":"worker"},"amount":{"kind":"work_units","value":10000}},
            {"op":"set_assignment_period_work","task":2,"resource":{"ref":"worker"},"date":"2026-01-09","work_minutes":311}
        ],
    }));
    assert_eq!(open_native(&path).unwrap().resources.pool.len(), 0);
    client.tool(
        "apply_changes",
        json!({"project_id":"field","preview_id":preview["preview_id"]}),
    );
    let planned = client.tool(
        "get_assignment_work",
        json!({
            "project_id":"field", "task_id":2, "resource_id":1, "start":"2026-01-09", "days":2,
        }),
    );
    assert_eq!(planned["periods"][0]["planned_regular_work_minutes"], 311);
    assert_eq!(planned["periods"][0]["actual_regular_work_minutes"], 0);
    assert_eq!(planned["periods"][0]["cost_cents"], "31100");
    assert_eq!(planned["periods"][1]["planned_regular_work_minutes"], 0);
    assert_eq!(planned["work_contour"], "contoured");
    assert!(
        open_native(&path).unwrap().resources.tasks[&TaskId(2)]
            .planning
            .assignments[&jacaplan_core::ResourceId(1)]
            .work_profile
            .is_some()
    );
}

#[test]
fn agents_can_preview_apply_and_clear_custom_field_formulas() {
    let (_dir, path) = sample();
    let original = fs::read(&path).unwrap();
    let mut client = Client::start(&path);
    let project = client.tool("get_project", json!({"project_id":"field"}));
    let field = 188743767;
    let proposal = client.tool("preview_changes", json!({
        "project_id":"field","expected_revision":project["revision"],
        "operations":[
            {"op":"save_custom_field","scope":"task","kind":"number","slot":1,"name":"Duration hours"},
            {"op":"set_custom_field_value","field":field,"task":2,"value":"42"},
            {"op":"set_custom_field_formula","field":field,
             "formula":{"expression":"[Duration]/60","summary":true}}
        ]
    }));
    assert_eq!(fs::read(&path).unwrap(), original);
    let preview = proposal["changes"]["affected_tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|task| task["after"]["id"] == 2)
        .unwrap();
    assert_eq!(preview["after"]["custom_values"][0]["display"], "8");
    assert_eq!(preview["after"]["custom_values"][0]["calculated"], true);
    assert_eq!(
        proposal["changes"]["after"]["custom_values"][0]["display"],
        "32"
    );
    let applied = client.tool(
        "apply_changes",
        json!({
            "project_id":"field","preview_id":proposal["preview_id"]
        }),
    );
    let task = client.tool("get_task", json!({"project_id":"field","task_id":2}));
    assert_eq!(task["task"]["custom_values"][0]["display"], "8");
    let cleared = client.tool(
        "preview_changes",
        json!({
            "project_id":"field","expected_revision":applied["revision"],
            "operations":[{"op":"set_custom_field_formula","field":field,"formula":null}]
        }),
    );
    let preview = cleared["changes"]["affected_tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|task| task["after"]["id"] == 2)
        .unwrap();
    assert_eq!(preview["after"]["custom_values"][0]["display"], "42");
    assert_eq!(preview["after"]["custom_values"][0]["calculated"], false);
}

#[test]
fn agents_can_read_preview_and_save_master_links_using_only_configured_sources() {
    use jacaplan_formats::master;
    let (directory, design) = sample();
    let assembly = directory.path().join("assembly.jplan");
    let mut source = open_native(&design).unwrap();
    source.name = "Assembly".into();
    save_native_versioned(&assembly, &source, None).unwrap();
    let path = directory.path().join("launch.jmaster");
    let mut master = master::MasterFile::new("Launch program");
    let predecessor = master.add_project(design.clone()).unwrap();
    let successor = master.add_project(assembly.clone()).unwrap();
    master::save(&path, &master, None).unwrap();
    let master_flag = format!("launch={}", path.display());
    let design_flag = format!("design={}", design.display());
    let mut limited = Client::start_with([
        "--project".into(),
        design_flag.clone(),
        "--master".into(),
        master_flag.clone(),
    ]);
    let denied = limited.tool("get_master", json!({"master_id":"launch"}));
    assert_eq!(denied["complete"], false);
    assert_eq!(denied["subprojects"][1]["available"], false);
    assert!(denied["subprojects"][1]["name"].is_null());

    let before = fs::read(&path).unwrap();
    let mut client = Client::start_with([
        "--project".into(),
        design_flag,
        "--project".into(),
        format!("assembly={}", assembly.display()),
        "--master".into(),
        master_flag,
    ]);
    assert_eq!(
        client.tool("list_masters", json!({}))["masters"],
        json!(["launch"])
    );
    let opened = client.tool("get_master", json!({"master_id":"launch"}));
    assert_eq!(opened["complete"], true);
    let proposed = json!({
        "master_id":"launch","expected_revision":opened["revision"],
        "source_revisions":opened["source_revisions"],
        "links":[{"predecessor":{"subproject":predecessor.0,"task":2},
                  "successor":{"subproject":successor.0,"task":2},"dependency":"FS"}]
    });
    let preview = client.tool("preview_master_links", proposed.clone());
    assert_eq!(preview["links"][0]["schedule"]["status"], "satisfied");
    assert_eq!(
        preview["links"][0]["schedule"]["scheduled"],
        "2026-01-13T08:00:00"
    );
    assert_eq!(fs::read(&path).unwrap(), before);

    let applied = client.tool("apply_master_links", proposed);
    assert_ne!(opened["revision"], applied["revision"]);
    let reopened = master::open(&path).unwrap().0;
    assert_eq!(reopened.links.len(), 1);
    let tasks = client.tool(
        "list_master_tasks",
        json!({"master_id":"launch","subproject":successor.0,"offset":1,"limit":1}),
    );
    assert_eq!(tasks["tasks"][0]["id"], 2);
    assert_eq!(tasks["tasks"][0]["start"], "2026-01-13T08:00:00");
    assert_eq!(tasks["next_offset"], 2);

    source.name = "Assembly update".into();
    save_native_versioned(&assembly, &source, None).unwrap();
    client.error(
        "apply_master_links",
        json!({
            "master_id":"launch", "expected_revision":applied["revision"],
            "source_revisions":applied["source_revisions"], "links":[]
        }),
        "stale_revision",
    );
    assert_eq!(master::open(&path).unwrap().0.links.len(), 1);
}

#[test]
fn agents_can_follow_nested_master_addresses_and_detect_stale_branch_revisions() {
    use jacaplan_core::{AssignmentAmount, Plan, Resource, ResourceId, ResourceKind};
    use jacaplan_formats::master;

    let (directory, integration) = sample();
    let path = directory.path();
    let build = path.join("build.jplan");
    let pool = path.join("pool.jplan");
    let mut plan = open_native(&integration).unwrap();
    plan.name = "Build workstream".into();
    let crew = ResourceId(1);
    plan.resources
        .pool
        .insert(crew, Resource::new(crew, "Engineering", ResourceKind::Work));
    plan.resources.next_id = 2;
    plan.resources
        .tasks
        .entry(TaskId(2))
        .or_default()
        .assignments
        .insert(crew, AssignmentAmount::WorkUnits(10_000));
    save_native_versioned(&build, &plan, None).unwrap();

    let mut staffing = Plan::new("Regional pool", plan.start);
    let mut shared = Resource::new(crew, "Engineering", ResourceKind::Work);
    shared.standard_rate = 2_000;
    staffing.resources.pool.insert(crew, shared);
    staffing.resources.next_id = 2;
    save_native_versioned(&pool, &staffing, None).unwrap();

    let mut branch = master::MasterFile::new("Manufacturing");
    branch.add_project("build.jplan".into()).unwrap();
    branch.pool = Some("pool.jplan".into());
    branch.projects[0].sharing.bindings.insert(crew, crew);
    let branch_path = path.join("manufacturing.jmaster");
    let branch_revision = master::save(&branch_path, &branch, None).unwrap();
    let mut program = master::MasterFile::new("Program");
    program.add_project("manufacturing.jmaster".into()).unwrap();
    program.add_project(integration.clone()).unwrap();
    let program_path = path.join("program.jmaster");
    master::save(&program_path, &program, None).unwrap();

    let arguments = [
        "--project".into(),
        format!("integration={}", integration.display()),
        "--project".into(),
        format!("build={}", build.display()),
        "--project".into(),
        format!("pool={}", pool.display()),
        "--master".into(),
        format!("program={}", program_path.display()),
    ];
    let mut limited = Client::start_with(arguments.clone());
    let view = limited.tool("get_master", json!({"master_id":"program"}));
    assert_eq!(view["complete"], false);
    assert_eq!(view["subprojects"][0]["kind"], "master");
    assert_eq!(view["subprojects"][0]["available"], false);
    assert!(view["source_revisions"]["1/1"].is_null());

    let mut client = Client::start_with(arguments.into_iter().chain([
        "--master".into(),
        format!("manufacturing={}", branch_path.display()),
    ]));
    let before = client.tool("get_master", json!({"master_id":"program"}));
    assert_eq!(before["complete"], true);
    assert_eq!(before["subprojects"][0]["name"], "Manufacturing");
    assert_eq!(before["subprojects"][1]["id"], json!([1, 1]));
    assert_eq!(before["subprojects"][1]["name"], "Build workstream");
    assert_eq!(before["source_revisions"]["master:1"], branch_revision);
    assert!(before["source_revisions"]["pool:1"].is_string());
    assert_eq!(before["shared_resources"][0]["pool"], 1);
    let resource = client.tool(
        "get_master_resource",
        json!({
            "master_id":"program", "pool":1, "resource_id":1
        }),
    );
    assert_eq!(resource["bookings"][0]["task"]["project"], json!([1, 1]));
    assert_eq!(resource["bookings"][0]["cost_in_minor_units"], "16000");
    let changes = json!({
        "master_id": "program", "expected_revision": before["revision"],
        "source_revisions": before["source_revisions"],
        "links": [{"predecessor":{"subproject":2,"task":2},
                   "successor":{"subproject":[1,1],"task":2},"dependency":"FS"}]
    });
    let preview = client.tool("preview_master_links", changes.clone());
    assert_eq!(
        preview["links"][0]["schedule"]["scheduled"],
        "2026-01-13T08:00:00"
    );
    assert!(master::open(&program_path).unwrap().0.links.is_empty());
    let applied = client.tool("apply_master_links", changes);
    assert_eq!(
        applied["links"][0]["link"]["successor"]["project"],
        json!([1, 1])
    );
    let rows = client.tool(
        "list_master_tasks",
        json!({
            "master_id":"program","subproject":[1,1],"offset":1,"limit":1
        }),
    );
    assert_eq!(rows["tasks"][0]["start"], "2026-01-13T08:00:00");

    branch.name = "Revised manufacturing".into();
    master::save(&branch_path, &branch, Some(&branch_revision)).unwrap();
    client.error(
        "apply_master_links",
        json!({
            "master_id":"program", "expected_revision":applied["revision"],
            "source_revisions":applied["source_revisions"], "links":[]
        }),
        "stale_revision",
    );
}
