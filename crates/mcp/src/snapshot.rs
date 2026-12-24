use jacaplan_core::{
    BaselineAssignment, BaselineTask, BaselineUsage, CalculatedField, CustomFieldId, CustomValue,
    EarnedValue, FieldScope, IndicatorIcon, LagKind, LevelScope, Plan, Resource, ResourceId,
    Schedule, Task, TaskId, Timing, project_records::ProjectRecordKind,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Eq, PartialEq)]
struct CustomCell<'a> {
    id: CustomFieldId,
    input: Option<&'a CustomValue>,
    value: Option<&'a CustomValue>,
    calculation: Option<&'a CalculatedField>,
    indicator: Option<IndicatorIcon>,
    indicator_mode: bool,
}

fn custom_values<'a>(
    plan: &'a Plan,
    schedule: &'a Schedule,
    scope: FieldScope,
    row: u32,
) -> impl Iterator<Item = CustomCell<'a>> + 'a {
    plan.custom_fields_for(scope)
        .map(move |(id, field)| CustomCell {
            id,
            input: field.values.get(&row),
            value: schedule.custom_value(plan, id, row),
            calculation: schedule.calculated_custom_value(id, row),
            indicator: schedule.custom_indicator(plan, id, row),
            indicator_mode: field.definition.indicators.is_some(),
        })
}

fn custom_snapshot(plan: &Plan, schedule: &Schedule, scope: FieldScope, row: u32) -> Value {
    json!(custom_values(plan, schedule, scope, row).filter_map(|cell| {
        if cell.calculation == Some(&CalculatedField::OutOfRange) {
            return Some(json!({
                "field": cell.id, "value": null, "display": "#Error", "default": false, "calculated": true,
                "error": "The calculation could not return a supported value for this row"
            }));
        }
        if cell.value.is_none() && cell.indicator.is_none() && cell.calculation.is_none() {
            return None;
        }
        Some(json!({
            "field": cell.id, "value": cell.value, "display": cell.value.map(ToString::to_string),
            "default": cell.value.is_some() && cell.calculation.is_none() && cell.input.is_none(),
            "calculated": cell.calculation.is_some(),
            "indicator_mode": cell.indicator_mode,
            "indicator": cell.indicator,
        }))
    }).collect::<Vec<_>>())
}

pub fn project(plan: &Plan, schedule: &Schedule) -> Value {
    let leveling = &plan.resources.leveling;
    let scope = match &leveling.scope {
        LevelScope::All => json!({"kind": "all"}),
        LevelScope::Resources(resources) => json!({"kind": "resources", "resources": resources}),
        LevelScope::Tasks(tasks) => json!({"kind": "tasks", "tasks": tasks}),
    };
    let scenario_revision = (!plan.scenarios.is_empty())
        .then(|| jacaplan_core::scenarios::Revision::of(plan).ok())
        .flatten();
    let recovery_scenarios = plan
        .scenarios
        .iter()
        .enumerate()
        .map(|(index, scenario)| {
            json!({
                "index": index,
                "scenario": scenario,
                "current": scenario_revision.as_ref().map(|revision| scenario.is_current(revision)),
            })
        })
        .collect::<Vec<_>>();
    let engineering = json!({
        "artefacts": plan.engineering.artefacts(),
        "relationships": plan.engineering.relationships(),
        "outcomes": plan.engineering.outcomes(),
        "learning_questions": plan.engineering.learning_questions(),
        "learning_findings": plan.engineering.learning_findings(),
        "learning_risk_actions": plan.engineering.learning_risk_actions(),
        "github": plan.engineering.github(),
        "release_targets": plan.engineering.releases(),
        "configurations": plan.engineering.configurations(),
        "builds": plan.engineering.builds().iter().map(|(&id, build)| json!({
            "id": id, "build": build, "readiness": plan.engineering.build_readiness(id, plan, schedule).ok(),
        })).collect::<Vec<_>>(),
        "build_issues": plan.engineering.build_issues(),
        "requirements": plan.engineering.requirements(),
        "requirement_revisions": plan.engineering.requirement_revisions(),
        "requirement_coverage": plan.engineering.requirement_coverage(None),
        "verification_activities": plan.engineering.verification_activities(),
        "verification_runs": plan.engineering.verification_runs(),
        "verification_reviews": plan.engineering.verification_reviews(),
        "stage_gates": plan.engineering.gates().iter().map(|(id, gate)| json!({
            "id": id, "gate": gate, "state": gate.review_state(),
            "learning_blockers": plan.engineering.learning_blockers(jacaplan_core::engineering::learning::ReadinessTarget::Gate(*id)),
        })).collect::<Vec<_>>(),
    });
    let mut project = json!({
        "name": plan.name,
        "start_date": if plan.finish_anchor.is_some() { schedule.start.map(|start| start.date) } else { Some(plan.start) },
        "scheduled_start": schedule.start.map(|start| start.datetime()),
        "finish_anchor": plan.finish_anchor,
        "scheduled_finish": schedule.finish.map(|finish| finish.datetime()),
        "status_date": plan.resources.status_date,
        "reschedule_remaining": plan.resources.reschedule_remaining,
        "reschedule_after_status_date": plan.resources.reschedule_after_status_date,
        "manual_actual_costs": plan.resources.manual_actual_costs,
        "fixed_cost": plan.fixed_cost(TaskId(0)),
        "actual_fixed_cost_cents": schedule.resources.fixed_costs.get(&TaskId(0)).map_or(0, |row| row.actual),
        "default_fixed_cost_accrual": plan.resources.default_fixed_cost_accrual,
        "earned_value_options": plan.earned_value,
        "leveling_active": plan.has_leveling(),
        "leveling_options": {
            "scope": scope,
            "within_slack": leveling.within_slack,
            "split": leveling.split,
            "independent": leveling.independent,
        },
        "overallocation_count": schedule.resources.overallocations.values().map(Vec::len).sum::<usize>(),
        "critical_path": plan.critical_path,
        "currency": plan.resources.currency,
        "forecast_cost_cents": schedule.resources.total_cost.to_string(),
        "actual_cost_cents": schedule.resources.actual_cost.to_string(),
        "task_count": plan.tasks.len(),
        "recurring_series_count": plan.recurring_tasks.len(),
        "resource_count": plan.resources.pool.len(),
        "network_layout": plan.network_layout,
        "reports": plan.reports.iter().map(|report| json!({"name": report.name, "pages": report.pages.len()})).collect::<Vec<_>>(),
        "custom_fields": plan.custom_fields.iter().map(|(id, field)| {
            let spec = id.spec().expect("validated custom field");
            json!({"id": id, "scope": spec.scope, "kind": spec.kind, "slot": spec.slot, "definition": field.definition})
        }).collect::<Vec<_>>(),
        "custom_values": custom_snapshot(plan, schedule, FieldScope::Task, 0),
        "baseline_saved_on": plan.baseline.as_ref().and_then(|baseline| baseline.saved_on),
        "baselines": plan.baselines().map(|(slot, saved)| json!({
            "slot": slot,
            "saved_on": saved.saved_on,
            "finish": saved.finish,
            "currency": saved.currency,
            "cost_cents": saved.usage.cost.to_string(),
            "work_minutes": saved.usage.work.minutes(),
            "period_count": saved.usage.periods.len(),
            "task_count": saved.tasks.len(),
            "resource_count": saved.resources.len(),
            "assignment_count": saved.assignments.values().map(BTreeMap::len).sum::<usize>(),
        })).collect::<Vec<_>>(),
        "interim_plans": plan.interim_plans.iter().map(|(slot, saved)| json!({
            "slot": slot,
            "saved_on": saved.saved_on,
            "start": saved.project.start,
            "finish": saved.project.finish,
            "task_count": saved.tasks.len(),
        })).collect::<Vec<_>>(),
    });
    project["engineering"] = engineering;
    let risk = &plan.schedule_risk;
    let current_risk = risk.current(plan);
    project["schedule_risk"] = json!({
        "profiles": risk.profiles,
        "class_ranges": risk.ranges,
        "result_state": if current_risk.is_some() { "current" } else if risk.saved.is_some() { "stale" } else { "not_run" },
        "last_recorded": risk.saved.as_ref().map(|saved| saved.recorded),
        "current_result": current_risk,
    });
    project["facility_reservations"] = json!(
        plan.resources
            .pool
            .iter()
            .filter_map(|(&id, asset)| {
                let occupancy = jacaplan_core::facilities::occupancy(plan, schedule, id)?;
                Some(json!({"resource": id, "name": asset.name, "occupancy": occupancy}))
            })
            .collect::<Vec<_>>()
    );
    project["capability_demand"] = json!(plan.resources.tasks.iter().filter_map(|(&task, settings)| {
        let demand = settings.planning.capability.as_ref()?;
        Some(json!({"task": task, "demand": demand, "coverage": jacaplan_core::facilities::capability_coverage(plan, task)}))
    }).collect::<Vec<_>>());
    project["change_impact"] = json!(plan.project_records.entries.iter().filter_map(|(id, record)| {
        let ProjectRecordKind::Change { status, decision, impact: Some(impact) } = &record.kind else { return None };
        Some(json!({"id": id, "title": record.title, "status": status, "decision": decision, "impact": impact,
            "affected": impact.applied.as_ref().map_or_else(|| impact.report(plan), |applied| applied.report.clone())}))
    }).collect::<Vec<_>>());
    project["supplier_commitments"] = json!(plan.project_records.entries.iter().filter_map(|(id, record)| {
        let ProjectRecordKind::Supplier(delivery) = &record.kind else { return None };
        Some(json!({
            "id": id, "title": record.title, "status": delivery.status(),
            "tasks": record.tasks, "delivery": delivery, "forecast": delivery.current_forecast(),
            "material_availability": delivery.flow.as_ref().and_then(|flow| flow.availability().ok()),
        }))
    }).collect::<Vec<_>>());
    project["recovery_scenarios"] = Value::Array(recovery_scenarios);
    project
}

pub fn task(plan: &Plan, schedule: &Schedule, index: usize) -> Value {
    let task = &plan.tasks[index];
    let timing = &schedule.rows[index];
    let (work, cost) = schedule
        .resources
        .task_totals
        .get(&task.id)
        .copied()
        .unwrap_or_default();
    let progress = schedule
        .resources
        .task_progress
        .get(&task.id)
        .copied()
        .unwrap_or_default();
    let duration = if timing.scheduled {
        Some(timing.duration_input())
    } else if let Some(manual) = plan.manual_schedule(task.id) {
        manual.task_duration()
    } else {
        Some(task.duration_input())
    };
    json!({
        "id": task.id,
        "custom_values": custom_snapshot(plan, schedule, FieldScope::Task, task.id.0),
        "name": task.name,
        "outline_depth": task.depth,
        "summary": plan.is_summary(index),
        "recurring": plan.is_recurring(task.id),
        "milestone": timing.scheduled && timing.milestone,
        "active": timing.active,
        "mode": timing.mode,
        "placement": plan.placement(task.id),
        "start": timing.scheduled.then(|| timing.start.datetime()),
        "finish": timing.scheduled.then(|| timing.finish.datetime()),
        "duration_minutes": duration.map(|duration| duration.length.minutes()),
        "duration_basis": duration.map(|duration| duration.basis),
        "work_minutes": work.minutes(),
        "forecast_cost_cents": cost.to_string(),
        "fixed_cost": plan.fixed_cost(task.id),
        "actual_fixed_cost_cents": schedule.resources.fixed_costs.get(&task.id).map_or(0, |row| row.actual),
        "actual_cost_cents": progress.actual_cost.to_string(),
        "percent_complete": timing.percent_complete,
        "earned_value_method": (!plan.is_summary(index)).then_some(plan.task_earned_value(task.id).0),
        "physical_percent_complete": plan.task_earned_value(task.id).1,
        "critical": timing.critical(),
        "leveling_adjusted": timing.leveling_delay,
        "leveling_delay_minutes": timing.leveling_offset_minutes,
        "slack_minutes": timing.slack.map(|slack| {
            let minutes = slack.minutes() as i64;
            if timing.negative_slack { -minutes } else { minutes }
        }),
    })
}

fn task_baselines(plan: &Plan, id: TaskId) -> impl Iterator<Item = (u8, &str, &BaselineTask)> {
    plan.baselines().filter_map(move |(slot, saved)| {
        saved
            .tasks
            .get(&id)
            .map(|row| (slot, saved.currency.as_str(), row))
    })
}

fn baselines_json(plan: &Plan, id: TaskId) -> Vec<Value> {
    task_baselines(plan, id)
        .map(|(slot, currency, row)| {
            json!({
                "slot": slot,
                "start": row.start,
                "finish": row.finish,
                "duration_minutes": row.duration.minutes(),
                "work_minutes": row.usage.work.minutes(),
                "cost_cents": row.usage.cost.to_string(),
                "period_count": row.usage.periods.len(),
                "currency": currency,
                "splits": row.splits,
            })
        })
        .collect()
}

fn task_interims(
    plan: &Plan,
    id: TaskId,
) -> impl Iterator<Item = (u8, jacaplan_core::InterimDates)> {
    plan.interim_plans
        .iter()
        .filter_map(move |(&slot, saved)| saved.tasks.get(&id).map(|&dates| (slot, dates)))
}

fn assignment_baselines(
    plan: &Plan,
    id: TaskId,
) -> impl Iterator<Item = (u8, &str, &BTreeMap<ResourceId, BaselineAssignment>)> {
    plan.baselines().filter_map(move |(slot, saved)| {
        saved
            .assignments
            .get(&id)
            .map(|rows| (slot, saved.currency.as_str(), rows))
    })
}

fn assignment_json(
    slot: u8,
    resource: ResourceId,
    currency: &str,
    row: &BaselineAssignment,
) -> Value {
    json!({
        "slot": slot, "resource_id": resource, "currency": currency, "start": row.start, "finish": row.finish,
        "work_minutes": row.usage.work.minutes(), "cost_cents": row.usage.cost.to_string(),
        "period_count": row.usage.periods.len(),
    })
}

fn assignments_json(plan: &Plan, id: TaskId) -> Vec<Value> {
    assignment_baselines(plan, id)
        .flat_map(|(slot, currency, rows)| {
            rows.iter()
                .map(move |(&resource, row)| assignment_json(slot, resource, currency, row))
        })
        .collect()
}

fn resource_baselines(
    plan: &Plan,
    id: ResourceId,
) -> impl Iterator<Item = (u8, &str, &BaselineUsage)> {
    plan.baselines().filter_map(move |(slot, saved)| {
        saved
            .resources
            .get(&id)
            .map(|usage| (slot, saved.currency.as_str(), usage))
    })
}

fn interims_json(plan: &Plan, id: TaskId) -> Vec<Value> {
    task_interims(plan, id)
        .map(|(slot, dates)| {
            json!({
                "slot": slot,
                "start": dates.start,
                "finish": dates.finish,
            })
        })
        .collect()
}

pub fn predecessors(plan: &Plan, task: &Task) -> Vec<Value> {
    plan.dependencies(task).map(|link| {
        let mut value = json!({"task_id": link.predecessor, "kind": link.link.kind.to_string().to_lowercase()});
        let field = if matches!(link.link.lag_kind, LagKind::Percent | LagKind::ElapsedPercent) { "lag_percent" } else { "lag_minutes" };
        value[field] = json!(link.link.lag);
        if matches!(link.link.lag_kind, LagKind::Elapsed | LagKind::ElapsedPercent) {
            value["elapsed"] = json!(true);
        }
        value
    }).collect()
}

pub fn task_details(plan: &Plan, schedule: &Schedule, index: usize) -> Value {
    let task_value = task(plan, schedule, index);
    let task = &plan.tasks[index];
    let timing = &schedule.rows[index];
    let settings = plan.resources.tasks.get(&task.id);
    let assignments = settings
        .into_iter()
        .flat_map(|settings| &settings.assignments)
        .map(|(&resource, amount)| {
            let details = plan.resources.tasks[&task.id].planning.assignments.get(&resource);
            json!({
            "resource_id": resource,
            "amount": amount,
            "work_contour": details.map_or(jacaplan_core::WorkContour::Flat, |details| details.contour),
            "actual_cost_inputs": details.and_then(|details| details.actual_costs.as_ref())
                .map(|costs| json!({"by_date": costs.by_date, "undated_cents": costs.undated, "overtime_cents": costs.overtime})),
            "completed_actual_cost": details.and_then(|details| details.completed_actual_cost.as_ref()).map(|cost| {
                use jacaplan_core::CompletedActualCost;
                match cost {
                    CompletedActualCost::Total { cents, overtime_cents } =>
                        json!({"kind":"total", "cents":cents, "overtime_cents":overtime_cents}),
                    CompletedActualCost::Timephased(costs) => json!({
                        "kind":"timephased", "by_date":costs.by_date, "undated_cents":costs.undated, "overtime_cents":costs.overtime,
                    }),
                }
            }),
        })})
        .collect::<Vec<_>>();

    json!({
        "task": task_value,
        "recurring_series": plan.recurring_tasks.get(&task.id),
        "recurring_summary_id": plan.recurring_parent(task.id).filter(|&id| id != task.id),
        "predecessors": predecessors(plan, task),
        "start_driver": plan.explain_start(timing),
        "manual_inputs": plan.manual_schedule(task.id),
        "constraint": timing.constraint,
        "summary_start_constraint": timing.summary_start_limit.map(|(task, at)| json!({"task_id": task, "at": at})),
        "deadline": timing.deadline,
        "deadline_missed": timing.deadline_missed,
        "baselines": baselines_json(plan, task.id),
        "assignment_baselines": assignments_json(plan, task.id),
        "interim_plans": interims_json(plan, task.id),
        "actual_start": timing.actual_start.map(|at| at.datetime()),
        "actual_finish": timing.actual_finish.map(|at| at.datetime()),
        "remaining_duration_minutes": timing.remaining_duration.minutes(),
        "manual_start": settings.and_then(|settings| settings.planning.manual_start),
        "manual_finish": settings.and_then(|settings| settings.planning.manual_finish),
        "splits": settings.map(|settings| settings.planning.splits.as_slice()).unwrap_or_default(),
        "leveling_splits": timing.leveling_splits,
        "assignments": assignments,
    })
}

pub fn resource(plan: &Plan, resource: &Resource, schedule: &Schedule) -> Value {
    let assignments = schedule
        .resources
        .assignments
        .get(&resource.id)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let overloads = schedule
        .resources
        .overallocations
        .get(&resource.id)
        .map(Vec::as_slice)
        .unwrap_or_default();
    json!({
        "id": resource.id,
        "custom_values": custom_snapshot(plan, schedule, FieldScope::Resource, resource.id.0),
        "name": resource.name,
        "kind": resource.kind,
        "group": resource.group,
        "material_label": resource.material_label,
        "max_units": resource.max_units,
        "standard_rate_cents": resource.standard_rate,
        "cost_per_use_cents": resource.cost_per_use,
        "work_minutes": assignments.iter().map(|row| row.work.minutes()).sum::<u64>(),
        "forecast_cost_cents": assignments.iter().map(|row| row.cost).sum::<u128>().to_string(),
        "assignment_count": assignments.len(),
        "overallocation_count": overloads.len(),
        "baselines": resource_baselines(plan, resource.id).map(|(slot, currency, usage)| json!({
            "slot": slot, "currency": currency, "work_minutes": usage.work.minutes(),
            "cost_cents": usage.cost.to_string(), "period_count": usage.periods.len(),
        })).collect::<Vec<_>>(),
    })
}

pub fn resource_details(
    plan: &Plan,
    id: ResourceId,
    schedule: &Schedule,
    offset: usize,
    limit: usize,
) -> Value {
    let assignments = schedule
        .resources
        .assignments
        .get(&id)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let overloads = schedule
        .resources
        .overallocations
        .get(&id)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let next = offset.saturating_add(limit);
    json!({
        "assignments": assignments.iter().skip(offset).take(limit).map(|row| json!({
            "task_id": row.task,
            "start": row.start.datetime(),
            "finish": row.finish.datetime(),
            "start_delay_minutes": row.start_delay_minutes,
            "splits": row.splits,
            "leveling_delay_minutes": row.leveling_delay_minutes,
            "leveling_splits": row.leveling_splits,
            "assigned_units": row.units,
            "work_contour": plan.resources.tasks[&row.task].planning.assignments.get(&id)
                .map_or(jacaplan_core::WorkContour::Flat, |details| details.contour),
            "work_minutes": row.work.minutes(),
            "actual_work_minutes": row.actual_work.minutes(),
            "completed": row.completed,
            "remaining_work_minutes": row.remaining_work.minutes(),
            "overtime_minutes": row.overtime_work.minutes(),
            "forecast_cost_cents": row.cost.to_string(),
            "actual_cost_cents": row.actual_cost.to_string(),
            "undated_actual_cost_cents": row.undated_actual_cost,
            "baselines": assignment_baselines(plan, row.task).filter_map(|(slot, currency, rows)| rows.get(&id)
                .map(|saved| assignment_json(slot, id, currency, saved))).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "overallocations": overloads.iter().skip(offset).take(limit).map(|row| json!({
            "start": row.start.datetime(),
            "finish": row.finish.datetime(),
            "peak_units": row.peak_units,
            "task_ids": row.tasks,
        })).collect::<Vec<_>>(),
        "next_offset": (next < assignments.len().max(overloads.len())).then_some(next),
    })
}

pub fn diff(before: (&Plan, &Schedule), after: (&Plan, &Schedule)) -> Value {
    diff_with_limit(before, after, 100)
}

pub fn diff_with_limit(
    before: (&Plan, &Schedule),
    after: (&Plan, &Schedule),
    task_detail_limit: usize,
) -> Value {
    let old = before.0.task_indices();
    let new = after.0.task_indices();
    let added = new
        .keys()
        .filter(|id| !old.contains_key(id))
        .collect::<Vec<_>>();
    let removed = old
        .keys()
        .filter(|id| !new.contains_key(id))
        .collect::<Vec<_>>();
    let mut affected = 0;
    let mut details = Vec::new();
    for (id, &old_index) in &old {
        let Some(&new_index) = new.get(id) else {
            continue;
        };
        let old_task: &Task = &before.0.tasks[old_index];
        let new_task: &Task = &after.0.tasks[new_index];
        let old_timing: &Timing = &before.1.rows[old_index];
        let new_timing: &Timing = &after.1.rows[new_index];
        let baselines_changed = task_baselines(before.0, *id).ne(task_baselines(after.0, *id));
        let interims_changed = task_interims(before.0, *id).ne(task_interims(after.0, *id));
        let assignments_changed =
            assignment_baselines(before.0, *id).ne(assignment_baselines(after.0, *id));
        let previous_series = before.0.recurring_tasks.get(id);
        let updated_series = after.0.recurring_tasks.get(id);
        if old_task == new_task
            && old_timing == new_timing
            && before.0.task_rules.get(id) == after.0.task_rules.get(id)
            && before.0.resources.tasks.get(id) == after.0.resources.tasks.get(id)
            && before.1.resources.task_totals.get(id) == after.1.resources.task_totals.get(id)
            && before.1.resources.task_progress.get(id) == after.1.resources.task_progress.get(id)
            && !baselines_changed
            && !interims_changed
            && !assignments_changed
            && custom_values(before.0, before.1, FieldScope::Task, id.0).eq(custom_values(
                after.0,
                after.1,
                FieldScope::Task,
                id.0,
            ))
            && previous_series == updated_series
        {
            continue;
        }
        affected += 1;
        if details.len() < task_detail_limit {
            let mut old_values = task(before.0, before.1, old_index);
            let mut new_values = task(after.0, after.1, new_index);
            if baselines_changed {
                old_values["baselines"] = json!(baselines_json(before.0, *id));
                new_values["baselines"] = json!(baselines_json(after.0, *id));
            }
            if interims_changed {
                old_values["interim_plans"] = json!(interims_json(before.0, *id));
                new_values["interim_plans"] = json!(interims_json(after.0, *id));
            }
            if assignments_changed {
                old_values["assignment_baselines"] = json!(assignments_json(before.0, *id));
                new_values["assignment_baselines"] = json!(assignments_json(after.0, *id));
            }
            if previous_series != updated_series {
                old_values["recurring_series"] = json!(previous_series);
                new_values["recurring_series"] = json!(updated_series);
            }
            details.push(json!({"before": old_values, "after": new_values}));
        }
    }
    let old_resources = &before.0.resources.pool;
    let new_resources = &after.0.resources.pool;
    let changed_resource_baselines: Vec<_> = [before.0, after.0]
        .into_iter()
        .flat_map(|plan| {
            plan.baselines()
                .flat_map(|(_, saved)| saved.resources.keys().copied())
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|&id| resource_baselines(before.0, id).ne(resource_baselines(after.0, id)))
        .collect();
    json!({
        "before": project(before.0, before.1),
        "after": project(after.0, after.1),
        "added_task_ids": added,
        "removed_task_ids": removed,
        "affected_task_count": affected,
        "affected_tasks": details,
        "added_resource_ids": new_resources.keys().filter(|id| !old_resources.contains_key(id)).collect::<Vec<_>>(),
        "removed_resource_ids": old_resources.keys().filter(|id| !new_resources.contains_key(id)).collect::<Vec<_>>(),
        "edited_resource_ids": old_resources.iter().filter_map(|(id, old)| {
            let new = new_resources.get(id)?;
            (new != old || custom_values(before.0, before.1, FieldScope::Resource, id.0).ne(custom_values(after.0, after.1, FieldScope::Resource, id.0))).then_some(id)
        }).collect::<Vec<_>>(),
        "changed_resource_baseline_ids": changed_resource_baselines,
    })
}

pub fn earned_value(value: EarnedValue) -> Value {
    json!({
        "budget_at_completion_cents": value.budget.map(|v| v.to_string()),
        "planned_value_cents": value.planned.map(|v| v.to_string()),
        "earned_value_cents": value.earned.map(|v| v.to_string()),
        "earned_value_is_estimate": value.earned_is_estimate,
        "actual_cost_cents": value.actual.map(|amount| amount.to_string()),
        "schedule_variance_cents": value.schedule_variance.map(|v| v.to_string()),
        "cost_variance_cents": value.cost_variance.map(|v| v.to_string()),
        "schedule_performance_index": value.schedule_index,
        "cost_performance_index": value.cost_index,
        "estimate_at_completion_cents": value.estimate_at_completion.map(|v| v.to_string()),
        "estimate_to_complete_cents": value.estimate_to_complete.map(|v| v.to_string()),
        "variance_at_completion_cents": value.variance_at_completion.map(|v| v.to_string()),
        "to_complete_performance_index": value.to_complete_index,
    })
}

#[test]
fn marked_duration_tasks_are_milestones_in_snapshots() {
    let mut session = jacaplan_formats::parse_native_session(include_bytes!(
        "../../../examples/parallel-tracks.jplan"
    ))
    .unwrap();
    let id = TaskId(2);
    let row = session.plan().index(id).unwrap();
    for marked in [true, false] {
        session
            .execute(jacaplan_core::Command::SetTaskMilestone { id, marked })
            .unwrap();
        assert_eq!(
            task(session.plan(), session.schedule(), row)["milestone"],
            marked
        );
        assert!(!session.schedule().rows[row].duration.is_zero());
    }
}
