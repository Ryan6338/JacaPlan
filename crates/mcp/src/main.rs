mod live;
mod master;

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{Local, NaiveDate};
use jacaplan_core::{
    BaselineAmount, EarnedValueReport, FULL_UNITS, MAX_BASELINE_SLOT, ResourceId, ResourcePeriod,
    Session, TaskId, TaskPathOptions,
};
use jacaplan_formats::{
    NATIVE_EXTENSION, NativeSaveConflict, NativeSnapshot, open_native_session_snapshot,
    open_native_snapshot, reports,
};
use jacaplan_mcp::{Aliases, NetworkLegendInput, NetworkPaperInput, Operation, snapshot, stage};
use master::{MasterLinkEdit, MasterPoolEdit, MasterQuery, MasterResourceQuery, MasterTaskQuery};
use rmcp::{
    ServerHandler, ServiceExt,
    handler::server::wrapper::Parameters,
    model::{CallToolResult, ContentBlock, ResourceContents, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
    transport::stdio,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
    sync::Mutex,
};

const MAX_PENDING: usize = 8;
const MAX_COMPLETED: usize = 32;

#[derive(Default)]
struct Edits {
    last_id: u64,
    pending: VecDeque<Preview>,
    completed: VecDeque<(Commit, Value)>,
}

struct Preview {
    id: u64,
    project_id: String,
    revision: String,
    snapshot: NativeSnapshot,
    changed: bool,
    aliases: Aliases,
    additions: Value,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Commit {
    project_id: String,
    preview_id: u64,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Project {
    project_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ReportQuery {
    project_id: String,
    /// Exact report name from get_project.
    name: String,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
struct Page {
    /// Zero-based offset. Use next_offset to continue.
    #[serde(default)]
    offset: usize,
    /// Defaults to 50, with a maximum of 200.
    limit: Option<usize>,
}

impl Page {
    fn limit(&self) -> usize {
        self.limit.unwrap_or(50).clamp(1, 200)
    }

    fn next(&self, count: usize) -> Option<usize> {
        let next = self.offset.saturating_add(self.limit());
        (next < count).then_some(next)
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
struct TaskQuery {
    project_id: String,
    /// Case-insensitive task name substring.
    search: Option<String>,
    #[serde(default)]
    critical_only: bool,
    #[serde(default, flatten)]
    page: Page,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ResourceQuery {
    project_id: String,
    #[serde(default, flatten)]
    page: Page,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TaskQueryById {
    project_id: String,
    task_id: u32,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct ResourceQueryById {
    project_id: String,
    resource_id: u32,
    #[serde(default, flatten)]
    page: Page,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum ResourceUsageScale {
    #[default]
    Day,
    Week,
    Month,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ResourceUsageQuery {
    project_id: String,
    resource_ids: Vec<u32>,
    /// Start date in YYYY-MM-DD. Defaults to the scheduled project start.
    from: Option<String>,
    #[serde(default)]
    scale: ResourceUsageScale,
    /// Number of periods from 1 to 200. Defaults to 14.
    periods: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NetworkPdfQuery {
    project_id: String,
    #[serde(default)]
    paper: Option<NetworkPaperInput>,
    #[serde(default)]
    legend: Option<NetworkLegendInput>,
    /// When false, use fixed page breaks that can cross cards.
    keep_cards_together: Option<bool>,
    /// Export one custom-sized sheet containing the whole diagram.
    single_sheet: Option<bool>,
    /// Task ID to trace with the saved Network task path settings.
    path_task: Option<u32>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AssignmentWorkQuery {
    project_id: String,
    resource_id: u32,
    task_id: u32,
    /// First date in YYYY-MM-DD. Defaults to the assignment start.
    start: Option<String>,
    /// Up to 366 consecutive days. Defaults to 14.
    days: Option<u16>,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct BaselineUsageQuery {
    project_id: String,
    /// Slot 0 is the unnumbered baseline.
    #[serde(default)]
    slot: u8,
    /// Supply a resource ID for a resource snapshot, or both IDs for an assignment.
    resource_id: Option<u32>,
    /// Supply a task ID for a task snapshot, or omit both IDs for the project summary.
    task_id: Option<u32>,
    #[serde(default, flatten)]
    page: Page,
}

#[derive(Debug, Deserialize, JsonSchema)]
struct EarnedValueQuery {
    project_id: String,
    /// Inclusive date in YYYY-MM-DD. Defaults to the project status date or today.
    through: Option<String>,
    /// Defaults to the project’s earned value baseline.
    slot: Option<u8>,
    #[serde(default, flatten)]
    page: Page,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ChangeSet {
    project_id: String,
    /// Revision returned by a project read before planning these changes.
    expected_revision: String,
    operations: Vec<Operation>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ScheduleRiskQuery {
    project_id: String,
    iterations: Option<u32>,
    seed: Option<u64>,
}

#[derive(Debug, thiserror::Error)]
#[error("{message}")]
struct ToolFailure {
    code: &'static str,
    message: &'static str,
}

fn fail(code: &'static str, message: &'static str) -> anyhow::Error {
    ToolFailure { code, message }.into()
}

fn result(value: Result<Value>, code: &'static str) -> CallToolResult {
    match value {
        Ok(value) => CallToolResult::structured(value),
        Err(error) => {
            let code = match error.downcast_ref::<NativeSaveConflict>() {
                Some(NativeSaveConflict::Changed) => "stale_revision",
                Some(NativeSaveConflict::Busy) => "project_busy",
                None => error
                    .downcast_ref::<ToolFailure>()
                    .map_or(code, |failure| failure.code),
            };
            CallToolResult::structured_error(json!({"code": code, "message": format!("{error:#}")}))
        }
    }
}

struct ProjectServer {
    projects: BTreeMap<String, PathBuf>,
    masters: BTreeMap<String, PathBuf>,
    edits: Mutex<Edits>,
}

#[tool_handler]
impl ServerHandler for ProjectServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build()).with_instructions(
            "Read configured projects and masters. Preview changes against the current revisions, then apply them. All dates are local to the project.",
        )
    }
}

#[tool_router]
impl ProjectServer {
    #[tool(
        description = "Read manufacturing handover evidence and review history for the selected project, including exact configuration pins and exceptions.",
        annotations(read_only_hint = true)
    )]
    fn get_manufacturing_handover(&self, Parameters(query): Parameters<Project>) -> CallToolResult {
        result(
            self.read(&query.project_id).map(|(session, revision)| {
                let plan = session.plan();
                let handovers: Vec<_> = plan
                    .engineering
                    .handovers()
                    .keys()
                    .filter_map(|id| plan.engineering.manufacturing_index(plan, *id))
                    .collect();
                json!({ "file_revision": revision, "handovers": handovers })
            }),
            "manufacturing_handover_unavailable",
        )
    }

    #[tool(
        description = "Read build and change cost attributions reconciled to existing project forecast, actuals and budget.",
        annotations(read_only_hint = true)
    )]
    fn get_build_costs(&self, Parameters(query): Parameters<Project>) -> CallToolResult {
        result(
            self.read(&query.project_id)
                .and_then(|(session, revision)| {
                    let costs =
                        jacaplan_core::build_costs::report(session.plan(), session.schedule())?;
                    Ok(json!({ "revision": revision, "costs": costs }))
                }),
            "build_costs_unavailable",
        )
    }

    #[tool(
        description = "Read the build and gate readiness report with source revision, dates, owners, evidence and milestone confidence.",
        annotations(read_only_hint = true)
    )]
    fn get_engineering_readiness(&self, Parameters(query): Parameters<Project>) -> CallToolResult {
        result(
            self.read(&query.project_id)
                .and_then(|(session, revision)| {
                    let report = jacaplan_core::engineering::readiness::calculate(
                        session.plan(),
                        session.schedule(),
                        chrono::Utc::now(),
                    )?;
                    Ok(json!({ "file_revision": revision, "readiness": report }))
                }),
            "readiness_unavailable",
        )
    }

    #[tool(
        description = "Simulate schedule risk on a copy using task risk classes and duration ranges. Reports finish and milestone percentiles, criticality and top drivers.",
        annotations(read_only_hint = true)
    )]
    async fn simulate_schedule_risk(
        &self,
        Parameters(query): Parameters<ScheduleRiskQuery>,
    ) -> CallToolResult {
        let read = self.read(&query.project_id);
        let simulation = tokio::task::spawn_blocking(move || -> Result<Value> {
            use jacaplan_core::schedule_risk::{self, Options};
            let (session, revision) = read?;
            let defaults = Options::default();
            let options = Options {
                iterations: query.iterations.unwrap_or(defaults.iterations),
                seed: query.seed.unwrap_or(defaults.seed),
            };
            let simulation = schedule_risk::simulate(session.plan(), options, |_| true)?;
            Ok(json!({ "revision": revision, "simulation": simulation }))
        })
        .await
        .map_err(anyhow::Error::from)
        .and_then(|result| result);
        result(simulation, "simulation_failed")
    }

    #[tool(
        description = "List the configured JacaPlan project IDs.",
        annotations(read_only_hint = true)
    )]
    fn list_projects(&self) -> CallToolResult {
        CallToolResult::structured(json!({"projects": self.projects.keys().collect::<Vec<_>>()}))
    }

    #[tool(
        description = "List the configured JacaPlan master IDs.",
        annotations(read_only_hint = true)
    )]
    fn list_masters(&self) -> CallToolResult {
        CallToolResult::structured(json!({"masters": self.masters.keys().collect::<Vec<_>>()}))
    }

    #[tool(
        description = "Read master dates, external links, pool summaries, unresolved items and revisions.",
        annotations(read_only_hint = true)
    )]
    fn get_master(&self, Parameters(query): Parameters<MasterQuery>) -> CallToolResult {
        result(self.master_summary(&query.master_id), "read_failed")
    }

    #[tool(
        description = "Read a page of tasks with dates calculated from master dependencies.",
        annotations(read_only_hint = true)
    )]
    fn list_master_tasks(&self, Parameters(query): Parameters<MasterTaskQuery>) -> CallToolResult {
        result(self.master_tasks(query), "read_failed")
    }

    #[tool(
        description = "Read pooled bookings and allocation conflicts for a shared resource.",
        annotations(read_only_hint = true)
    )]
    fn get_master_resource(
        &self,
        Parameters(query): Parameters<MasterResourceQuery>,
    ) -> CallToolResult {
        result(self.master_resource(query), "read_failed")
    }

    #[tool(
        description = "Preview a replacement list of master dependencies against the current revisions.",
        annotations(read_only_hint = true)
    )]
    fn preview_master_links(&self, Parameters(edit): Parameters<MasterLinkEdit>) -> CallToolResult {
        result(self.master_links(edit, false), "preview_failed")
    }

    #[tool(
        description = "Save the replacement list of master dependencies using current master and linked file revisions."
    )]
    fn apply_master_links(&self, Parameters(edit): Parameters<MasterLinkEdit>) -> CallToolResult {
        result(self.master_links(edit, true), "save_failed")
    }

    #[tool(
        description = "Preview leveling or clearing the shared resource pool against the current master and linked file revisions.",
        annotations(read_only_hint = true)
    )]
    fn preview_pool_leveling(
        &self,
        Parameters(edit): Parameters<MasterPoolEdit>,
    ) -> CallToolResult {
        result(self.master_leveling(edit, false), "preview_failed")
    }

    #[tool(
        description = "Save shared resource leveling settings in the master using current master and linked file revisions."
    )]
    fn apply_pool_leveling(&self, Parameters(edit): Parameters<MasterPoolEdit>) -> CallToolResult {
        result(self.master_leveling(edit, true), "save_failed")
    }

    #[tool(
        description = "Read project dates, status, forecast and actual costs, and the current revision.",
        annotations(read_only_hint = true)
    )]
    fn get_project(
        &self,
        Parameters(Project { project_id }): Parameters<Project>,
    ) -> CallToolResult {
        result(
            self.read(&project_id).map(|(session, revision)| {
                json!({
                    "project_id": project_id,
                    "revision": revision,
                    "project": snapshot::project(session.plan(), session.schedule()),
                })
            }),
            "read_failed",
        )
    }

    #[tool(
        description = "Export a saved custom report as an embedded PDF from the current project revision. Use get_project to find report names.",
        annotations(read_only_hint = true)
    )]
    fn export_report_pdf(&self, Parameters(query): Parameters<ReportQuery>) -> CallToolResult {
        let export = self.read(&query.project_id).and_then(|(session, revision)| {
            let plan = session.plan();
            let (index, report) = plan.reports.iter().enumerate()
                .find(|(_, report)| report.name == query.name)
                .ok_or_else(|| fail("unknown_report", "Choose a saved report by its name from get_project."))?;
            let pdf = reports::designed_report_pdf(plan, session.schedule(), report)?;
            let uri = format!("urn:jacaplan:report:{revision}:{index}");
            let mut response = CallToolResult::structured(json!({
                "revision": revision, "name": report.name, "mime_type": "application/pdf", "bytes": pdf.len(),
            }));
            response.content.push(ContentBlock::resource(ResourceContents::blob(STANDARD.encode(pdf), uri).with_mime_type("application/pdf")));
            Ok(response)
        });
        export.unwrap_or_else(|error| result(Err(error), "report_export_failed"))
    }

    #[tool(
        description = "Export a paginated Network diagram from the saved layout as an embedded PDF.",
        annotations(read_only_hint = true)
    )]
    fn export_network_pdf(&self, Parameters(query): Parameters<NetworkPdfQuery>) -> CallToolResult {
        let export = self
            .read(&query.project_id)
            .and_then(|(session, revision)| {
                let plan = session.plan();
                let legend = match query.legend {
                    None => plan.network_layout.print_legend,
                    Some(NetworkLegendInput::None) => reports::NetworkLegend::None,
                    Some(NetworkLegendInput::FirstPage) => reports::NetworkLegend::FirstPage,
                    Some(NetworkLegendInput::EveryPage) => reports::NetworkLegend::EveryPage,
                    Some(NetworkLegendInput::SeparatePage) => reports::NetworkLegend::SeparatePage,
                };
                let paper = match query.paper {
                    None => plan.network_layout.print_paper,
                    Some(NetworkPaperInput::A4Landscape) => reports::NetworkPaper::A4Landscape,
                    Some(NetworkPaperInput::A4Portrait) => reports::NetworkPaper::A4Portrait,
                    Some(NetworkPaperInput::LetterLandscape) => {
                        reports::NetworkPaper::LetterLandscape
                    }
                    Some(NetworkPaperInput::LetterPortrait) => {
                        reports::NetworkPaper::LetterPortrait
                    }
                };
                let keep_cards_together = query
                    .keep_cards_together
                    .unwrap_or(plan.network_layout.keep_cards_together);
                let pdf = reports::network_pdf(
                    plan,
                    session.schedule(),
                    &plan.network_layout,
                    reports::NetworkPdf {
                        legend,
                        paper,
                        keep_cards_together,
                        single_sheet: query.single_sheet.unwrap_or(false),
                        path_task: query.path_task.map(TaskId),
                    },
                )?;
                let uri = format!("urn:jacaplan:network:{revision}");
                let mut response = CallToolResult::structured(json!({
                    "revision": revision, "mime_type": "application/pdf", "bytes": pdf.len(),
                }));
                response.content.push(ContentBlock::resource(
                    ResourceContents::blob(STANDARD.encode(pdf), uri)
                        .with_mime_type("application/pdf"),
                ));
                Ok(response)
            });
        export.unwrap_or_else(|error| result(Err(error), "network_export_failed"))
    }

    #[tool(
        description = "List scheduled tasks and their work, cost, progress, and critical status.",
        annotations(read_only_hint = true)
    )]
    fn list_tasks(&self, Parameters(query): Parameters<TaskQuery>) -> CallToolResult {
        result(self.read(&query.project_id).map(|(session, revision)| {
            let plan = session.plan();
            let schedule = session.schedule();
            let search = query.search.map(|search| search.trim().to_lowercase());
            let matching = plan.tasks.iter().enumerate().filter(|(index, task)| {
                search.as_ref().is_none_or(|search| task.name.to_lowercase().contains(search))
                    && (!query.critical_only || schedule.rows[*index].critical())
            }).map(|(index, _)| index).collect::<Vec<_>>();
            let tasks = matching.iter().skip(query.page.offset).take(query.page.limit()).map(|&index| {
                snapshot::task(plan, schedule, index)
            }).collect::<Vec<_>>();
            json!({"revision": revision, "tasks": tasks, "next_offset": query.page.next(matching.len())})
        }), "read_failed")
    }

    #[tool(
        description = "Read a task's predecessor links, start driver, dates, splits, progress, and assignments.",
        annotations(read_only_hint = true)
    )]
    fn get_task(&self, Parameters(query): Parameters<TaskQueryById>) -> CallToolResult {
        result(
            self.read(&query.project_id)
                .and_then(|(session, revision)| {
                    let index = session
                        .plan()
                        .index(TaskId(query.task_id))
                        .ok_or_else(|| fail("unknown_task", "No task with that ID exists"))?;
                    let mut details =
                        snapshot::task_details(session.plan(), session.schedule(), index);
                    details["revision"] = json!(revision);
                    Ok(details)
                }),
            "read_failed",
        )
    }

    #[tool(
        description = "Trace a task’s predecessors, driving predecessors, successors, and driven successors.",
        annotations(read_only_hint = true)
    )]
    fn get_task_path(&self, Parameters(query): Parameters<TaskQueryById>) -> CallToolResult {
        result(
            self.read(&query.project_id)
                .and_then(|(session, revision)| {
                    let task = TaskId(query.task_id);
                    let plan = session.plan();
                    if plan.index(task).is_none() {
                        return Err(fail("unknown_task", "No task with that ID exists"));
                    }
                    let paths = session
                        .schedule()
                        .task_paths(plan, task, TaskPathOptions::ALL);
                    Ok(json!({"revision": revision, "task_id": task, "paths": paths}))
                }),
            "read_failed",
        )
    }

    #[tool(
        description = "List resources, rates, and workload summaries.",
        annotations(read_only_hint = true)
    )]
    fn list_resources(&self, Parameters(query): Parameters<ResourceQuery>) -> CallToolResult {
        result(self.read(&query.project_id).map(|(session, revision)| {
            let pool = &session.plan().resources.pool;
            let resources = pool.values().skip(query.page.offset).take(query.page.limit()).map(|resource| {
                snapshot::resource(session.plan(), resource, session.schedule())
            }).collect::<Vec<_>>();
            json!({"revision": revision, "resources": resources, "next_offset": query.page.next(pool.len())})
        }), "read_failed")
    }

    #[tool(
        description = "Read one resource and its paginated assignments and overallocation intervals.",
        annotations(read_only_hint = true)
    )]
    fn get_resource(&self, Parameters(query): Parameters<ResourceQueryById>) -> CallToolResult {
        result(
            self.read(&query.project_id)
                .and_then(|(session, revision)| {
                    let id = ResourceId(query.resource_id);
                    let resource = session.plan().resources.pool.get(&id).ok_or_else(|| {
                        fail("unknown_resource", "No resource with that ID exists")
                    })?;
                    let mut details = snapshot::resource_details(
                        session.plan(),
                        id,
                        session.schedule(),
                        query.page.offset,
                        query.page.limit(),
                    );
                    details["resource"] =
                        snapshot::resource(session.plan(), resource, session.schedule());
                    details["revision"] = json!(revision);
                    Ok(details)
                }),
            "read_failed",
        )
    }

    #[tool(
        description = "Read the Resource Graph data for a resource or group, including simultaneous peak units, work capacity, overallocation, and costs by day, week, or month.",
        annotations(read_only_hint = true)
    )]
    fn get_resource_usage(
        &self,
        Parameters(query): Parameters<ResourceUsageQuery>,
    ) -> CallToolResult {
        result(
            self.read(&query.project_id)
                .and_then(|(session, revision)| {
                    let plan = session.plan();
                    let schedule = session.schedule();
                    let resources = query
                        .resource_ids
                        .into_iter()
                        .map(ResourceId)
                        .collect::<BTreeSet<_>>();
                    ensure!(!resources.is_empty(), "Select at least one resource");
                    if resources
                        .iter()
                        .any(|id| !plan.resources.pool.contains_key(id))
                    {
                        return Err(fail(
                            "unknown_resource",
                            "At least one selected resource ID does not exist",
                        ));
                    }
                    let count = query.periods.unwrap_or(14);
                    ensure!((1..=200).contains(&count), "Choose from 1 to 200 periods");
                    let scale = match query.scale {
                        ResourceUsageScale::Day => ResourcePeriod::Day,
                        ResourceUsageScale::Week => ResourcePeriod::Week,
                        ResourceUsageScale::Month => ResourcePeriod::Month,
                    };
                    let start = query
                        .from
                        .as_deref()
                        .map(str::parse::<NaiveDate>)
                        .transpose()
                        .context("Expected a start date in YYYY-MM-DD")?
                        .unwrap_or_else(|| schedule.start.map_or(plan.start, |point| point.date));
                    let end = scale
                        .start(start)
                        .and_then(|from| scale.advance(from, count))
                        .and_then(|end| end.pred_opt())
                        .context("The period ends outside the date range")?;
                    let rows =
                        schedule
                            .resources
                            .resource_usage(plan, &resources, start..=end, scale)?;
                    let capacity = |units| units as f64 / f64::from(FULL_UNITS);
                    let periods = rows
                        .iter()
                        .map(|row| {
                            json!({
                                "from": row.from,
                                "through": row.through,
                                "work_minutes": row.work_minutes,
                                "actual_work_minutes": row.actual_work_minutes,
                                "overtime_minutes": row.overtime_minutes,
                                "cumulative_work_minutes": row.cumulative_work_minutes,
                                "work_capacity_minutes": capacity(row.capacity),
                                "remaining_availability_minutes": capacity(row.remaining_capacity),
                                "overallocation_minutes": capacity(row.excess),
                                "percent_allocation": row.percent_allocation(),
                                "peak_units": row.peak_units,
                                "available_units": row.available_units,
                                "cost_cents": row.cost_cents.to_string(),
                                "actual_cost_cents": row.actual_cost_cents.to_string(),
                                "cumulative_cost_cents": row.cumulative_cost_cents.to_string(),
                            })
                        })
                        .collect::<Vec<_>>();
                    Ok(json!({
                        "revision": revision,
                        "resource_ids": resources,
                        "unit_scale": FULL_UNITS,
                        "currency": plan.resources.currency,
                        "scale": scale,
                        "periods": periods,
                        "next_from": end.succ_opt(),
                    }))
                }),
            "read_failed",
        )
    }

    #[tool(
        description = "Read daily planned regular work, actual work, overtime, and cost for one assignment.",
        annotations(read_only_hint = true)
    )]
    fn get_assignment_work(
        &self,
        Parameters(query): Parameters<AssignmentWorkQuery>,
    ) -> CallToolResult {
        result(self.read(&query.project_id).and_then(|(session, revision)| {
            let days = query.days.unwrap_or(14);
            anyhow::ensure!((1..=366).contains(&days), "Choose a range from 1 to 366 days");
            let task = TaskId(query.task_id);
            let resource = ResourceId(query.resource_id);
            let row = session.schedule().resources.assignments.get(&resource)
                .and_then(|rows| rows.iter().find(|row| row.task == task))
                .ok_or_else(|| fail("unknown_assignment", "This assignment has no scheduled dates"))?;
            let start = query.start.as_deref().map(str::parse::<chrono::NaiveDate>)
                .transpose().context("Expected a start date in YYYY-MM-DD")?.unwrap_or(row.start.date);
            anyhow::ensure!(start.checked_add_days(chrono::Days::new(u64::from(days))).is_some(), "The period ends outside the date range");
            let details = session.plan().resources.tasks[&task].planning.assignments.get(&resource);
            let periods = (0..u64::from(days)).map(|offset| {
                let date = start.checked_add_days(chrono::Days::new(offset)).unwrap();
                let posted = details.and_then(|detail| detail.actual.get(&date)).copied().unwrap_or_default();
                let amount = row.daily.get(&date).copied().unwrap_or_default();
                json!({
                    "date": date,
                    "planned_regular_work_minutes": row.planned_regular_work(date, 1).minutes(),
                    "planned_overtime_minutes": amount.overtime.minutes().saturating_sub(posted.overtime.minutes()),
                    "actual_regular_work_minutes": posted.regular.minutes(),
                    "actual_overtime_work_minutes": posted.overtime.minutes(),
                    "cost_cents": amount.cost.to_string(),
                    "actual_cost_cents": amount.actual_cost.to_string(),
                })
            }).collect::<Vec<_>>();
            Ok(json!({
                "revision": revision,
                "task_id": task,
                "resource_id": resource,
                "work_contour": details.map_or(jacaplan_core::WorkContour::Flat, |detail| detail.contour),
                "periods": periods,
            }))
        }), "read_failed")
    }

    #[tool(
        description = "Read saved project, task, resource, or assignment work, cost, and paginated baseline periods.",
        annotations(read_only_hint = true)
    )]
    fn get_baseline_usage(
        &self,
        Parameters(query): Parameters<BaselineUsageQuery>,
    ) -> CallToolResult {
        result(self.read(&query.project_id).and_then(|(session, revision)| {
            let saved = session.plan().baseline_at(query.slot)
                .ok_or_else(|| fail("unknown_baseline", "This baseline slot has no saved data"))?;
            let not_saved = || fail("unknown_baseline_usage", "There is no saved usage for this row");
            let (usage, start, finish) = match (query.task_id.map(TaskId), query.resource_id.map(ResourceId)) {
                (None, None) => (&saved.usage, None, saved.finish),
                (Some(task), None) => {
                    let row = saved.tasks.get(&task).ok_or_else(not_saved)?;
                    (&row.usage, row.start, row.finish)
                }
                (None, Some(resource)) => (saved.resources.get(&resource).ok_or_else(not_saved)?, None, None),
                (Some(task), Some(resource)) => {
                    let row = saved.assignment(task, resource).ok_or_else(not_saved)?;
                    (&row.usage, row.start, row.finish)
                }
            };
            let periods: Vec<_> = usage.periods.iter().skip(query.page.offset).take(query.page.limit()).map(|period| {
                let mut row = json!({ "start": period.start, "finish": period.finish, "unit": period.unit });
                match period.amount {
                    BaselineAmount::Work(work) => row["work_minutes"] = json!(work.minutes()),
                    BaselineAmount::Cost(cost) => row["cost_cents"] = json!(cost.to_string()),
                }
                row
            }).collect();
            Ok(json!({
                "revision": revision, "slot": query.slot, "resource_id": query.resource_id, "task_id": query.task_id,
                "currency": saved.currency, "work_minutes": usage.work.minutes(), "cost_cents": usage.cost.to_string(),
                "start": start, "finish": finish,
                "periods": periods, "next_offset": query.page.next(usage.periods.len()),
            }))
        }), "read_failed")
    }

    #[tool(
        description = "Read project and paginated task earned value through a date, including planned and actual costs, variances and performance indices.",
        annotations(read_only_hint = true)
    )]
    fn get_earned_value(&self, Parameters(query): Parameters<EarnedValueQuery>) -> CallToolResult {
        result(
            self.read(&query.project_id)
                .and_then(|(session, revision)| {
                    let plan = session.plan();
                    let slot = query.slot.unwrap_or(plan.earned_value.baseline_slot);
                    if slot > MAX_BASELINE_SLOT {
                        return Err(fail(
                            "invalid_baseline_slot",
                            "Choose an earned value baseline from 0 through 10",
                        ));
                    }
                    let through = query
                        .through
                        .as_deref()
                        .map(|date| date.parse::<NaiveDate>())
                        .transpose()
                        .map_err(|_| {
                            fail(
                                "invalid_reporting_date",
                                "Use YYYY-MM-DD for the reporting date",
                            )
                        })?
                        .or(plan.resources.status_date)
                        .unwrap_or_else(|| Local::now().date_naive());
                    let report =
                        EarnedValueReport::calculate(plan, session.schedule(), through, slot);
                    let rows: Vec<_> = plan
                        .tasks
                        .iter()
                        .zip(report.tasks)
                        .enumerate()
                        .skip(query.page.offset)
                        .take(query.page.limit())
                        .map(|(index, (task, row))| {
                            let (method, physical) = plan.task_earned_value(task.id);
                            json!({
                                "task_id": task.id,
                                "name": task.name,
                                "summary": plan.is_summary(index),
                                "earned_value_method": (!plan.is_summary(index)).then_some(method),
                                "physical_percent_complete": physical,
                                "progress_used_percent": row.progress_used,
                                "values": snapshot::earned_value(row.values),
                            })
                        })
                        .collect();
                    Ok(json!({
                        "revision": revision,
                        "through": report.through,
                        "slot": report.slot,
                        "baseline_currency": report.baseline_currency,
                        "actual_currency": report.actual_currency,
                        "baselined_rows": report.baselined_rows,
                        "project": snapshot::earned_value(report.project),
                        "tasks": rows,
                        "next_offset": query.page.next(plan.tasks.len()),
                    }))
                }),
            "read_failed",
        )
    }

    #[tool(
        description = "Preview an ordered set of edits without writing the project. Refer to existing task/resource IDs or earlier additions using {\"ref\": \"alias\"}.",
        annotations(read_only_hint = true)
    )]
    fn preview_changes(&self, Parameters(changes): Parameters<ChangeSet>) -> CallToolResult {
        result(self.preview(changes), "invalid_edit")
    }

    #[tool(
        description = "Save the exact previewed batch if the saved project still has the revision that was previewed.",
        annotations(
            destructive_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    fn apply_changes(&self, Parameters(commit): Parameters<Commit>) -> CallToolResult {
        result(self.commit(commit), "save_failed")
    }
}

impl ProjectServer {
    fn path(&self, project_id: &str) -> Result<&Path> {
        let path = self.projects.get(project_id).ok_or_else(|| {
            fail(
                "unknown_project",
                "Choose a configured ID from list_projects",
            )
        })?;
        ensure!(
            path.symlink_metadata()?.is_file() && path.canonicalize()? == *path,
            "The configured project path has changed. Restore the file or restart with its current path."
        );
        Ok(path)
    }

    fn read(&self, project_id: &str) -> Result<(Session, String)> {
        open_native_session_snapshot(self.path(project_id)?)
    }

    fn preview(&self, changes: ChangeSet) -> Result<Value> {
        let (before, revision) = self.read(&changes.project_id)?;
        if revision != changes.expected_revision {
            return Err(NativeSaveConflict::Changed.into());
        }
        let (draft, aliases) = stage(
            before.draft(),
            changes.operations.into_iter().map(Ok),
            |_| Ok(()),
        )?;
        let after = draft.session();
        let diff = snapshot::diff(
            (before.plan(), before.schedule()),
            (after.plan(), after.schedule()),
        );
        let additions = json!({
            "task_ids": diff["added_task_ids"],
            "resource_ids": diff["added_resource_ids"],
        });
        let mut edits = self
            .edits
            .lock()
            .map_err(|_| anyhow::anyhow!("The preview store is unavailable"))?;
        edits.last_id += 1;
        let id = edits.last_id;
        let value = json!({
            "project_id": changes.project_id,
            "revision": revision,
            "preview_id": id,
            "created": aliases,
            "changes": diff,
        });
        if edits.pending.len() == MAX_PENDING {
            edits.pending.pop_front();
        }
        edits.pending.push_back(Preview {
            id,
            project_id: changes.project_id,
            revision,
            snapshot: NativeSnapshot::from_session(after)?,
            changed: after.plan() != before.plan(),
            aliases,
            additions,
        });
        Ok(value)
    }

    fn commit(&self, commit: Commit) -> Result<Value> {
        let mut edits = self
            .edits
            .lock()
            .map_err(|_| anyhow::anyhow!("The preview store is unavailable"))?;
        if let Some((_, value)) = edits
            .completed
            .iter()
            .find(|(previous, _)| *previous == commit)
        {
            return Ok(value.clone());
        }
        let index = edits
            .pending
            .iter()
            .position(|preview| {
                preview.id == commit.preview_id && preview.project_id == commit.project_id
            })
            .ok_or_else(|| {
                fail(
                    "unknown_preview",
                    "Preview this project again before applying changes",
                )
            })?;
        let preview = &edits.pending[index];
        let path = self.path(&commit.project_id)?;
        let revision = if preview.changed {
            preview.snapshot.save(path, Some(&preview.revision))?
        } else {
            let (_, current) = open_native_snapshot(path)?;
            if current != preview.revision {
                return Err(NativeSaveConflict::Changed.into());
            }
            current
        };
        let value = json!({
            "project_id": commit.project_id,
            "revision": revision,
            "changed": preview.changed,
            "created": preview.aliases,
            "added": preview.additions,
        });
        edits.pending.remove(index);
        if edits.completed.len() == MAX_COMPLETED {
            edits.completed.pop_front();
        }
        edits.completed.push_back((commit, value.clone()));
        Ok(value)
    }
}

const USAGE: &str = "Usage: jacaplan-mcp [--project <id>=<absolute-path.jplan> ...] [--master <id>=<absolute-path.jmaster> ...]\n       jacaplan-mcp --live-desktop <absolute-session-file>";

#[derive(Default)]
struct Configuration {
    projects: BTreeMap<String, PathBuf>,
    masters: BTreeMap<String, PathBuf>,
}

fn configuration(arguments: impl IntoIterator<Item = String>) -> Result<Option<Configuration>> {
    let mut arguments = arguments.into_iter();
    let mut configuration = Configuration::default();
    while let Some(flag) = arguments.next() {
        if flag == "--help" || flag == "-h" {
            return Ok(None);
        }
        let (files, extension) = match flag.as_str() {
            "--project" => (&mut configuration.projects, NATIVE_EXTENSION),
            "--master" => (
                &mut configuration.masters,
                jacaplan_formats::master::EXTENSION,
            ),
            _ => bail!("{USAGE}"),
        };
        let argument = arguments.next().context(USAGE)?;
        let (id, path) = argument.split_once('=').context(USAGE)?;
        ensure!(
            !id.is_empty()
                && id.len() <= 64
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')),
            "Project and master IDs must be 1–64 ASCII letters, numbers, hyphens, or underscores"
        );
        let path = Path::new(path);
        ensure!(path.is_absolute(), "{id} needs an absolute path");
        let path = path
            .canonicalize()
            .with_context(|| format!("Finding {id}"))?;
        ensure!(
            path.is_file()
                && path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case(extension)),
            "{id} must be an existing .{extension} file"
        );
        ensure!(
            !files.contains_key(id) && !files.values().any(|value| *value == path),
            "Duplicate ID or path"
        );
        files.insert(id.to_owned(), path);
    }
    ensure!(
        !configuration.projects.is_empty() || !configuration.masters.is_empty(),
        "{USAGE}"
    );
    Ok(Some(configuration))
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut arguments = std::env::args().skip(1).peekable();
    if arguments.peek().is_some_and(|arg| arg == "--live-desktop") {
        arguments.next();
        let path = PathBuf::from(arguments.next().context(USAGE)?);
        ensure!(path.is_absolute() && arguments.next().is_none(), "{USAGE}");
        live::DesktopServer::new(path)
            .serve(stdio())
            .await?
            .waiting()
            .await?;
        return Ok(());
    }
    let Some(configuration) = configuration(arguments)? else {
        println!("{USAGE}");
        return Ok(());
    };
    let server = ProjectServer {
        projects: configuration.projects,
        masters: configuration.masters,
        edits: Mutex::default(),
    };
    server.serve(stdio()).await?.waiting().await?;
    Ok(())
}
