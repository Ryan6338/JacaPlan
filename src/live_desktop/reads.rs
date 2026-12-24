use crate::App;
use jacaplan_core::{Resource, ResourceId, TaskId, server_api::ProjectAccess};
use jacaplan_mcp::{
    desktop::{PlanQuery, Response},
    snapshot,
};
use serde_json::{Value, json};

impl App {
    pub(super) fn live_tasks(
        &self,
        offset: usize,
        limit: usize,
        search: Option<String>,
    ) -> Response {
        let access = self.project_access();
        if !self.plan_window_visible() || !access.tasks.read {
            return Response::error(
                "tasks_unavailable",
                "Open an individual plan with task read access",
            );
        }
        let search = search.map(|search| search.trim().to_lowercase());
        let matches = self
            .session
            .plan()
            .tasks
            .iter()
            .enumerate()
            .filter(|(_, task)| matches_name(&task.name, search.as_deref()))
            .map(|(index, _)| self.live_task_summary(index, access));
        let (tasks, next) = page(matches, offset, limit);
        Response::data(
            json!({"revision": self.live_revision(), "tasks": tasks, "next_offset": next}),
        )
    }

    pub(super) fn live_resources(
        &self,
        offset: usize,
        limit: usize,
        search: Option<String>,
    ) -> Response {
        let access = self.project_access();
        if !self.plan_window_visible() || !access.resources.read {
            return Response::error(
                "resources_unavailable",
                "Open an individual plan with resource read access",
            );
        }
        let search = search.map(|search| search.trim().to_lowercase());
        let matches = self
            .session
            .plan()
            .resources
            .pool
            .values()
            .filter(|resource| matches_name(&resource.name, search.as_deref()))
            .map(|resource| self.live_resource_summary(resource, access));
        let (resources, next) = page(matches, offset, limit);
        Response::data(
            json!({"revision": self.live_revision(), "resources": resources, "next_offset": next}),
        )
    }

    pub(super) fn read_live_plan(&self, query: PlanQuery) -> Response {
        if !self.plan_window_visible() {
            return Response::error("plan_unavailable", "Open an individual plan in the desktop");
        }
        if query
            .task_ids
            .len()
            .saturating_add(query.resource_ids.len())
            > 50
        {
            return Response::error(
                "invalid_query",
                "Request at most 50 task and resource IDs in one call",
            );
        }
        let access = self.project_access();
        if !query.task_ids.is_empty() && !access.tasks.read {
            return Response::error("tasks_unavailable", "Task read access is required");
        }
        if !query.resource_ids.is_empty() && !access.resources.read {
            return Response::error("resources_unavailable", "Resource read access is required");
        }
        if query.resource_assignment_limit.is_some() && !access.can_read_schedule() {
            return Response::error(
                "schedule_unavailable",
                "Schedule read access is required to read bookings",
            );
        }
        let plan = self.session.plan();
        let schedule = self.session.schedule();
        let include_project = query
            .include_project
            .unwrap_or(query.task_ids.is_empty() && query.resource_ids.is_empty());
        let mut tasks = Vec::new();
        for id in query.task_ids {
            let Some(index) = plan.index(TaskId(id)) else {
                return Response::error("unknown_task", format!("No task with ID {id} exists"));
            };
            tasks.push(if access.can_read_schedule() {
                snapshot::task_details(plan, schedule, index)
            } else {
                json!({"task": self.live_task_summary(index, access), "predecessors": snapshot::predecessors(plan, &plan.tasks[index])})
            });
        }
        let mut resources = Vec::new();
        for id in query.resource_ids {
            let id = ResourceId(id);
            let Some(resource) = plan.resources.pool.get(&id) else {
                return Response::error(
                    "unknown_resource",
                    format!("No resource with ID {} exists", id.0),
                );
            };
            let summary = self.live_resource_summary(resource, access);
            resources.push(match query.resource_assignment_limit {
                Some(limit) => {
                    let mut details = snapshot::resource_details(
                        plan,
                        id,
                        schedule,
                        query.resource_assignment_offset,
                        limit.clamp(1, 50),
                    );
                    details["resource"] = summary;
                    details
                }
                None => json!({"resource": summary}),
            });
        }
        let project = include_project.then(|| {
            if access.can_read_schedule() {
                snapshot::project(plan, schedule)
            } else {
                json!({"name": plan.name, "task_count": access.tasks.read.then_some(plan.tasks.len()),
                    "resource_count": access.resources.read.then_some(plan.resources.pool.len())})
            }
        });
        Response::data(json!({"revision": self.live_revision(), "project": project,
            "tasks": tasks, "resources": resources, "access": access,
            "shared": self.workspace.is_some(), "dirty": self.dirty()}))
    }

    fn live_task_summary(&self, index: usize, access: ProjectAccess) -> Value {
        let plan = self.session.plan();
        let task = &plan.tasks[index];
        let timing = &self.session.schedule().rows[index];
        let dates = access.can_read_schedule() && timing.scheduled;
        json!({
            "id": task.id.0, "name": task.name, "depth": task.depth, "summary": plan.is_summary(index),
            "duration_minutes": task.duration.minutes(), "duration_basis": task.duration_basis,
            "start": dates.then(|| timing.start.datetime()), "finish": dates.then(|| timing.finish.datetime()),
            "critical": dates.then(|| timing.critical()),
            "percent_complete": access.resources.read.then_some(timing.percent_complete),
        })
    }

    fn live_resource_summary(&self, resource: &Resource, access: ProjectAccess) -> Value {
        if access.can_read_schedule() {
            snapshot::resource(self.session.plan(), resource, self.session.schedule())
        } else {
            json!({"id": resource.id, "name": resource.name, "kind": resource.kind, "group": resource.group,
                "max_units": resource.max_units, "standard_rate_cents": resource.standard_rate,
                "cost_per_use_cents": resource.cost_per_use, "material_label": resource.material_label})
        }
    }
}

fn matches_name(name: &str, search: Option<&str>) -> bool {
    search.is_none_or(|search| name.to_lowercase().contains(search))
}

fn page(
    rows: impl Iterator<Item = Value>,
    offset: usize,
    limit: usize,
) -> (Vec<Value>, Option<usize>) {
    let limit = limit.clamp(1, 200);
    let mut rows = rows.skip(offset).take(limit + 1).collect::<Vec<_>>();
    let next = (rows.len() > limit).then(|| offset.saturating_add(limit));
    rows.truncate(limit);
    (rows, next)
}
