use super::find;
use crate::{
    LevelScope, Plan, PlanError, Resource, ResourceId, Schedule, TaskId, TaskResources, TaskType,
};

pub(super) fn save(
    plan: &mut Plan,
    mut resource: Resource,
    next_resource_id: u32,
) -> Result<(), PlanError> {
    if resource.id == ResourceId(0) {
        resource.id = ResourceId(next_resource_id);
        plan.resources.next_id = next_resource_id
            .checked_add(1)
            .ok_or_else(|| PlanError::Invalid("Resource IDs exhausted".into()))?;
    } else if !plan.resources.pool.contains_key(&resource.id) {
        return Err(PlanError::Invalid(format!(
            "Resource #{} does not exist",
            resource.id
        )));
    }
    plan.backlog.clear_invalid_owners(&resource);
    plan.resources.pool.insert(resource.id, resource);
    Ok(())
}

pub(super) fn remove(
    plan: &mut Plan,
    schedule: &Schedule,
    id: ResourceId,
) -> Result<(), PlanError> {
    if plan.resources.tasks.values().any(|task| {
        task.planning
            .assignments
            .get(&id)
            .is_some_and(crate::AssignmentProgress::has_postings)
    }) {
        return Err(PlanError::Invalid(
            "Clear this resource's posted work and costs before deleting it".into(),
        ));
    }
    if let LevelScope::Resources(resources) = &mut plan.resources.leveling.scope {
        resources.remove(&id);
        if resources.is_empty() {
            plan.resources.leveling.scope = LevelScope::All;
            plan.resources.leveled = false;
        }
    }
    if plan.resources.pool.remove(&id).is_none() {
        return Err(PlanError::Invalid(format!("Resource #{id} does not exist")));
    }
    plan.report_budget.assignments.remove(&id);
    plan.backlog.remove_owner(id);
    plan.remove_custom_values(crate::FieldScope::Resource, |row| row == id.0);
    for series in plan.recurring_tasks.values_mut() {
        series.assignments.remove(&id);
    }
    for (&task, settings) in &mut plan.resources.tasks {
        let old = settings.clone();
        if settings.assignments.remove(&id).is_some() {
            settings.planning.assignments.remove(&id);
            reconcile_work(settings, &old, schedule, task);
        }
    }
    plan.resources
        .tasks
        .retain(|_, settings| *settings != TaskResources::default());
    Ok(())
}

pub(super) fn set_task_resources(
    plan: &mut Plan,
    schedule: &Schedule,
    id: TaskId,
    mut settings: TaskResources,
) -> Result<(), PlanError> {
    find(plan, id)?;
    if plan.recurring_tasks.contains_key(&id) {
        crate::recurrence::set_assignments(plan, schedule, id, settings.assignments)?;
        return Ok(());
    }
    let old = plan.resources.tasks.get(&id).cloned().unwrap_or_default();
    if old.planning.assignments.iter().any(|(resource, detail)| {
        detail.has_postings() && !settings.assignments.contains_key(resource)
    }) {
        return Err(PlanError::Invalid(
            "Clear posted work and costs before removing or replacing an assignment".into(),
        ));
    }
    settings.planning.assignments.retain(|resource, detail| {
        settings.assignments.contains_key(resource)
            && *detail != crate::AssignmentProgress::default()
    });
    reconcile_work(&mut settings, &old, schedule, id);
    if settings.planning.actual_finish.is_some() {
        settings.planning.check_finish_forecast(id)?;
    }
    if settings == TaskResources::default() {
        plan.resources.tasks.remove(&id);
    } else {
        plan.resources.tasks.insert(id, settings);
    }
    Ok(())
}

fn reconcile_work(
    settings: &mut TaskResources,
    old: &TaskResources,
    schedule: &Schedule,
    id: TaskId,
) {
    if settings.task_type == TaskType::FixedWork {
        settings.effort_driven = true;
    }
    let old_workers: Vec<_> = old.work_resources().collect();
    let new_workers: Vec<_> = settings.work_resources().collect();
    let same_team = old_workers
        .iter()
        .map(|(id, _)| id)
        .eq(new_workers.iter().map(|(id, _)| id));
    let prior_work = || {
        schedule
            .resources
            .task_totals
            .get(&id)
            .map(|total| total.0)
            .filter(|work| !work.is_zero())
    };
    if new_workers.is_empty() {
        settings.work = None;
    } else if settings.work == old.work && !same_team {
        settings.work = if settings.effort_driven && !old_workers.is_empty() {
            prior_work()
        } else {
            None
        };
    } else if settings.work == old.work
        && settings.task_type == TaskType::FixedDuration
        && old_workers != new_workers
    {
        settings.work = None;
    } else if settings.task_type == TaskType::FixedWork
        && settings.work.is_none()
        && !old_workers.is_empty()
    {
        settings.work = prior_work();
    }
}
