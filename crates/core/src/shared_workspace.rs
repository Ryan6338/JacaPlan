use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::{
    Command, Plan, Resource, ResourceId, Session, TaskId, backlog, server_api::ProjectAccess,
};

impl ProjectAccess {
    pub fn can_read_schedule(self) -> bool {
        self.tasks.read && self.resources.read && self.settings.read
    }

    pub fn can_read_reports(self) -> bool {
        self.reports.read && self.can_read_schedule()
    }

    pub fn can_export_plan(self) -> bool {
        self.can_read_reports() && self.timelines.read && self.links.read
    }

    pub fn can_read_recovery_scenarios(self) -> bool {
        self.can_export_plan()
    }

    pub fn can_edit_recovery_scenarios(self) -> bool {
        self.can_read_recovery_scenarios() && self.settings.edit
    }

    pub fn can_read_schedule_risk(self) -> bool {
        self.can_read_reports()
    }

    pub fn can_edit_schedule_risk(self) -> bool {
        self.can_read_schedule_risk() && self.settings.edit
    }

    pub fn can_read_build_costs(self) -> bool {
        self.can_read_reports() && self.can_read_engineering()
    }

    pub fn can_edit_build_costs(self) -> bool {
        self.can_read_build_costs() && self.links.edit && self.settings.edit
    }

    pub fn can_read_engineering(self) -> bool {
        self.links.read && self.tasks.read && self.settings.read
    }

    pub fn can_edit_engineering(self) -> bool {
        self.links.edit && self.can_read_engineering()
    }
}

/// Builds a document suitable for the normal editor without disclosing hidden
/// collections, their relationships, or calculations derived from them.
pub fn visible_plan(plan: &Plan, access: ProjectAccess) -> Plan {
    if access.can_read_reports() && access.timelines.read {
        let mut visible = plan.clone();
        if !access.can_read_engineering() {
            visible.engineering = Default::default();
            visible.project_records.hide_change_impact();
        }
        if !access.can_read_recovery_scenarios() {
            visible.scenarios.clear();
        }
        if !access.can_read_build_costs() {
            visible.build_costs = Default::default();
        }
        return visible;
    }

    let mut visible = Plan::new(plan.name.clone(), Default::default());
    if access.settings.read {
        visible.start = plan.start;
        visible.finish_anchor = plan.finish_anchor;
        visible.calendar.clone_from(&plan.calendar);
        visible.calendar_style = plan.calendar_style;
        visible.critical_path = plan.critical_path;
        visible.project_records.clone_from(&plan.project_records);
        visible.localisation = plan.localisation;
    }
    if access.tasks.read {
        visible.tasks.clone_from(&plan.tasks);
        visible.next_id = plan.next_id;
        visible.task_rules.clone_from(&plan.task_rules);
        if !access.resources.read {
            for rules in visible.task_rules.values_mut() {
                rules.leveling_delay_minutes = 0;
                rules.fixed_cost = Default::default();
            }
        }
        visible.recurring_tasks.clone_from(&plan.recurring_tasks);
        visible.comments.clone_from(&plan.comments);
        visible.categories.clone_from(&plan.categories);
        visible.task_styles.clone_from(&plan.task_styles);
        visible.backlog.clone_from(&plan.backlog);
        visible.procurement.clone_from(&plan.procurement);
        if !access.resources.read {
            visible.backlog.hide_resource_details();
        }
    }
    if access.resources.read {
        visible.resources.clone_from(&plan.resources);
        if !access.tasks.read {
            visible.resources.tasks.clear();
            visible.resources.leveled = false;
        }
    }
    if access.can_read_schedule() {
        visible.baseline.clone_from(&plan.baseline);
        visible
            .numbered_baselines
            .clone_from(&plan.numbered_baselines);
        visible.interim_plans.clone_from(&plan.interim_plans);
        visible.earned_value = plan.earned_value;
        visible.custom_fields.clone_from(&plan.custom_fields);
        visible.gantt_views.clone_from(&plan.gantt_views);
        visible
            .gantt_column_presets
            .clone_from(&plan.gantt_column_presets);
    }
    if access.can_read_reports() {
        visible.reports.clone_from(&plan.reports);
        visible.report_budget.clone_from(&plan.report_budget);
        visible.report_week_start = plan.report_week_start;
        visible.schedule_risk.clone_from(&plan.schedule_risk);
    } else {
        for baseline in visible
            .baseline
            .iter_mut()
            .chain(visible.numbered_baselines.values_mut())
        {
            baseline.report_budget = None;
        }
    }
    if access.timelines.read {
        visible.timeline.clone_from(&plan.timeline);
        if !access.tasks.read {
            for timeline in &mut visible.timeline {
                timeline.entries.clear();
            }
        }
    }
    if access.can_read_engineering() {
        visible.engineering.clone_from(&plan.engineering);
    }
    if access.can_read_build_costs() {
        visible.build_costs.clone_from(&plan.build_costs);
    }
    if !access.can_read_engineering() || !access.can_read_schedule() {
        visible.project_records.hide_change_impact();
    }
    visible
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum MergeError {
    #[error("The edited project data is invalid.")]
    Invalid,
    #[error("Your project permissions do not allow this edit.")]
    Forbidden,
    #[error("A collaborator changed the same part of the project.")]
    Conflict,
}

pub fn merge_plans(
    access: ProjectAccess,
    base: &Plan,
    edited: &Plan,
    current: &Plan,
) -> Result<Plan, MergeError> {
    merge_plan(access, base, edited, current, false)
}

pub struct RecoveredEdit {
    pub plan: Plan,
    pub task_ids: BTreeMap<TaskId, TaskId>,
    pub resource_ids: BTreeMap<ResourceId, ResourceId>,
    pub backlog_ids: BTreeMap<backlog::ItemId, backlog::ItemId>,
}

/// Rebase a draft after the editor chooses the shared value for conflicts.
pub fn merge_compatible_changes(
    access: ProjectAccess,
    base: &Plan,
    edited: &Plan,
    current: &Plan,
) -> Result<Plan, MergeError> {
    recover_compatible_changes(access, base, edited, current).map(|recovered| recovered.plan)
}

/// Rebase a draft and return ID changes so the editor can retain its selection.
pub fn recover_compatible_changes(
    access: ProjectAccess,
    base: &Plan,
    edited: &Plan,
    current: &Plan,
) -> Result<RecoveredEdit, MergeError> {
    if let Some(rebased) = recover_added_rows(access, base, edited, current)? {
        return Ok(rebased);
    }
    let plan = merge_plan(access, base, edited, current, true)?;
    Ok(RecoveredEdit {
        plan,
        task_ids: BTreeMap::new(),
        resource_ids: BTreeMap::new(),
        backlog_ids: BTreeMap::new(),
    })
}

/// Replay independent additions only when the entire draft can be preserved.
pub fn recover_added_rows(
    access: ProjectAccess,
    base: &Plan,
    edited: &Plan,
    current: &Plan,
) -> Result<Option<RecoveredEdit>, MergeError> {
    let Some(mut rebased) = rebase_additions(access, base, edited, current) else {
        return Ok(None);
    };
    rebased.plan = merge_plan(access, current, &rebased.plan, current, false)?;
    Ok(Some(rebased))
}

fn rebase_additions(
    access: ProjectAccess,
    base: &Plan,
    edited: &Plan,
    current: &Plan,
) -> Option<RecoveredEdit> {
    let appended = edited.tasks.strip_prefix(base.tasks.as_slice())?;
    let backlog_items = edited.backlog.items().strip_prefix(base.backlog.items())?;
    let resources = edited
        .resources
        .pool
        .values()
        .filter(|resource| !base.resources.pool.contains_key(&resource.id))
        .collect::<Vec<_>>();
    if appended.is_empty() && resources.is_empty() && backlog_items.is_empty()
        || !appended.is_empty() && !(access.tasks.read && access.tasks.edit)
        || !resources.is_empty() && !(access.resources.read && access.resources.edit)
        || !backlog_items.is_empty()
            && !(access.tasks.read
                && access.tasks.edit
                && access.resources.read
                && access.resources.edit)
    {
        return None;
    }

    let mut replay = Session::new(base.clone()).ok()?;
    let mut combined = Session::new(current.clone()).ok()?;
    let mut resource_ids = BTreeMap::new();
    let mut matched_prefix = true;
    for resource in resources {
        if replay.next_resource_id() != resource.id {
            return None;
        }
        let mut addition = resource.clone();
        addition.id = ResourceId(0);
        let command = Command::SaveResource(addition);
        replay.execute(command.clone()).ok()?;
        matched_prefix &= current.resources.pool.get(&resource.id) == Some(resource);
        let assigned = if matched_prefix {
            resource.id
        } else {
            let id = combined.next_resource_id();
            combined.execute(command).ok()?;
            id
        };
        resource_ids.insert(resource.id, assigned);
    }

    let mut task_ids = BTreeMap::new();
    let mut matched_prefix = true;
    for task in appended {
        let addition = |predecessors| Command::AddLinked {
            after: None,
            name: task.name.clone(),
            duration: task.duration_input(),
            predecessors,
        };
        let mut predecessors: Vec<_> = edited.dependencies(task).collect();
        if replay.execute(addition(predecessors.clone())).ok()?? != task.id {
            return None;
        }
        matched_prefix &= current.index(task.id).is_some_and(|row| {
            let saved = &current.tasks[row];
            saved == task && current.dependencies(saved).eq(predecessors.iter().copied())
        });
        if matched_prefix {
            task_ids.insert(task.id, task.id);
            continue;
        }
        for dependency in &mut predecessors {
            if let Some(id) = task_ids.get(&dependency.predecessor) {
                dependency.predecessor = *id;
            }
        }
        let assigned = combined.execute(addition(predecessors)).ok()??;
        task_ids.insert(task.id, assigned);
    }

    let mut backlog_ids = BTreeMap::new();
    let mut matched_prefix = true;
    for item in backlog_items {
        let add = |details, block| Command::Backlog(backlog::Edit::Add { details, block });
        replay.execute(add(item.details.clone(), item.block)).ok()?;
        if replay.plan().backlog.items().last()?.id != item.id {
            return None;
        }
        let mut details = item.details.clone();
        details.owner = details
            .owner
            .map(|id| resource_ids.get(&id).copied().unwrap_or(id));
        let block = item
            .block
            .map(|id| task_ids.get(&id).copied().unwrap_or(id));
        matched_prefix &= current.backlog.item(item.id).is_some_and(|saved| {
            saved.details == details && saved.block == block && saved.history == item.history
        });
        let assigned = if matched_prefix {
            item.id
        } else {
            combined.execute(add(details, block)).ok()?;
            combined.plan().backlog.items().last()?.id
        };
        backlog_ids.insert(item.id, assigned);
    }

    // Replay is valid only if it accounts for the whole draft, including its links and settings.
    (replay.plan() == edited).then(|| RecoveredEdit {
        plan: combined.plan().clone(),
        task_ids,
        resource_ids,
        backlog_ids,
    })
}

/// Merge an open resource editor with the current resource using the same
/// field and permission rules as a shared project save.
pub fn merge_resource_edit(
    access: ProjectAccess,
    base: &Resource,
    edited: &Resource,
    current: &Resource,
) -> Result<Resource, MergeError> {
    if base.id != edited.id || base.id != current.id {
        return Err(MergeError::Invalid);
    }
    let encode = |value| serde_json::to_value(value).map_err(|_| MergeError::Invalid);
    let base = encode(base)?;
    let edited = encode(edited)?;
    let current = encode(current)?;
    let merged = merge_value(
        Some(&base),
        Some(&edited),
        Some(&current),
        &mut vec!["resources", "pool", "resource"],
        Merge {
            access,
            keep_shared: false,
        },
    )?
    .ok_or(MergeError::Invalid)?;
    serde_json::from_value(merged).map_err(|_| MergeError::Invalid)
}

#[derive(Clone, Copy)]
struct Merge {
    access: ProjectAccess,
    keep_shared: bool,
}

fn merge_plan(
    access: ProjectAccess,
    base: &Plan,
    edited: &Plan,
    current: &Plan,
    keep_shared: bool,
) -> Result<Plan, MergeError> {
    if base.build_costs != edited.build_costs {
        if !access.can_edit_build_costs() {
            return Err(MergeError::Forbidden);
        }
        if !access.resources.edit && base.build_costs.decisions != edited.build_costs.decisions {
            return Err(MergeError::Forbidden);
        }
        let visible = visible_plan(current, access);
        if base != &visible && edited != &visible {
            return Err(MergeError::Conflict);
        }
        crate::build_costs::validate_shared(base, edited).map_err(|_| MergeError::Invalid)?;
    }
    if base.schedule_risk != edited.schedule_risk {
        if !access.can_edit_schedule_risk() {
            let task_removed = base
                .tasks
                .iter()
                .any(|task| edited.index(task.id).is_none());
            let mut expected = base.schedule_risk.clone();
            expected
                .profiles
                .retain(|task, _| edited.index(*task).is_some());
            if !task_removed || expected != edited.schedule_risk {
                return Err(MergeError::Forbidden);
            }
        }
        crate::schedule_risk::validate(edited).map_err(|_| MergeError::Invalid)?;
        if base.schedule_risk.saved != edited.schedule_risk.saved
            && edited
                .schedule_risk
                .saved
                .as_ref()
                .is_some_and(|run| !run.simulation.is_current(edited))
        {
            return Err(MergeError::Invalid);
        }
        let visible = visible_plan(current, access);
        if base != &visible && edited != &visible {
            return Err(MergeError::Conflict);
        }
    }
    if edited.scenarios != base.scenarios {
        if !access.can_edit_recovery_scenarios() {
            return Err(MergeError::Forbidden);
        }
        crate::scenarios::validate_saved(&edited.scenarios).map_err(|_| MergeError::Invalid)?;
        let added = edited
            .scenarios
            .iter()
            .filter(|scenario| !base.scenarios.contains(scenario));
        let source = Session::new(edited.clone()).map_err(|_| MergeError::Invalid)?;
        for scenario in added {
            let verified = crate::scenarios::Scenario::preview(scenario.proposal.clone(), &source)
                .map_err(|_| MergeError::Invalid)?;
            if *scenario != verified {
                return Err(MergeError::Invalid);
            }
        }
    }
    if !edited
        .project_records
        .preserves_applied_impacts(&base.project_records)
    {
        return Err(MergeError::Invalid);
    }
    if edited
        .project_records
        .changed_impacts(&base.project_records)
        && !(access.can_edit_engineering() && access.can_read_schedule())
    {
        return Err(MergeError::Forbidden);
    }
    if edited
        .project_records
        .adds_applied_impact(&base.project_records)
    {
        if !(access.tasks.edit && access.settings.edit && access.can_read_schedule()) {
            return Err(MergeError::Forbidden);
        }
        if base != &visible_plan(current, access) {
            return Err(MergeError::Conflict);
        }
        crate::project_records::ProjectRecords::validate_new_applied_impacts(base, edited)
            .map_err(|_| MergeError::Invalid)?;
    }
    if base.engineering.handoffs() != edited.engineering.handoffs() {
        return Err(MergeError::Forbidden);
    }
    if base.engineering != edited.engineering {
        if !access.can_edit_engineering() {
            return Err(MergeError::Forbidden);
        }
        edited
            .engineering
            .check_history(&base.engineering)
            .map_err(|_| MergeError::Invalid)?;
        edited
            .engineering
            .validates_new_releases(&base.engineering)
            .map_err(|_| MergeError::Invalid)?;
        edited
            .engineering
            .validates_new_executions(&base.engineering, edited)
            .map_err(|_| MergeError::Invalid)?;
        edited
            .engineering
            .validates_new_verification_history(&base.engineering)
            .map_err(|_| MergeError::Invalid)?;
        edited
            .engineering
            .validate_new_manufacturing(&base.engineering, edited)
            .map_err(|_| MergeError::Invalid)?;
        let learning_actions = &edited.engineering.learning_risk_actions()
            [base.engineering.learning_risk_actions().len()..];
        if !learning_actions.is_empty() {
            if !access.settings.edit {
                return Err(MergeError::Forbidden);
            }
            let expected: BTreeMap<_, _> = learning_actions
                .iter()
                .map(|action| (action.risk, action.status))
                .collect();
            for (risk, status) in expected {
                if !matches!(edited.project_records.entries.get(&risk).map(|record| &record.kind),
                    Some(crate::project_records::ProjectRecordKind::Risk { status: actual }) if *actual == status)
                {
                    return Err(MergeError::Invalid);
                }
            }
        }
        for (id, gate) in edited.engineering.gates() {
            let prior = base
                .engineering
                .gates()
                .get(id)
                .map_or(0, |gate| gate.decisions.len());
            for decision in &gate.decisions[prior..] {
                decision
                    .validate_linked_tasks(edited)
                    .map_err(|_| MergeError::Invalid)?;
                use crate::engineering::{gates::DecisionResult, learning::ReadinessTarget};
                if matches!(
                    decision.result,
                    DecisionResult::Proceed | DecisionResult::ProceedWithExceptions { .. }
                ) && !edited
                    .engineering
                    .learning_blockers(ReadinessTarget::Gate(*id))
                    .is_empty()
                {
                    return Err(MergeError::Invalid);
                }
            }
        }
        if current.engineering != base.engineering && current.engineering != edited.engineering {
            return Err(MergeError::Conflict);
        }
        if base.engineering.github() != edited.engineering.github() {
            let visible = visible_plan(current, access);
            if base != &visible && edited != &visible {
                return Err(MergeError::Conflict);
            }
        }
        // A row ID minted independently by two clients cannot identify the same target.
        for relationship in edited
            .engineering
            .relationships()
            .difference(base.engineering.relationships())
        {
            if [relationship.from, relationship.to]
                .into_iter()
                .any(|target| !target.exists_in(base) && target.exists_in(current))
            {
                return Err(MergeError::Conflict);
            }
        }
    }
    let base = project_json(base)?;
    let graph_edit_valid = edited.engineering.validate(edited).is_ok();
    let mut edited = project_json(edited)?;
    if !access.can_edit_schedule_risk()
        && let Some(previous) = base.get("schedule_risk")
    {
        edited["schedule_risk"] = previous.clone();
    }
    let next_engineering_id = current.engineering.next_id;
    let current_records = &current.project_records;
    let current = project_json(current)?;
    let merged = merge_value(
        Some(&base),
        Some(&edited),
        Some(&current),
        &mut Vec::new(),
        Merge {
            access,
            keep_shared,
        },
    )?
    .ok_or(MergeError::Invalid)?;
    let mut plan: Plan = serde_json::from_value(merged).map_err(|_| MergeError::Invalid)?;
    if !plan.schedule_risk.is_default() {
        let tasks: std::collections::BTreeSet<_> = plan.tasks.iter().map(|task| task.id).collect();
        plan.schedule_risk
            .profiles
            .retain(|task, _| tasks.contains(task));
        crate::schedule_risk::validate(&plan).map_err(|_| MergeError::Conflict)?;
    }
    plan.engineering.next_id = plan.engineering.next_id.max(next_engineering_id);
    if plan.name.trim().is_empty() || plan.name.len() > 255 {
        return Err(MergeError::Invalid);
    }
    if !graph_edit_valid {
        return Err(MergeError::Invalid);
    }
    if !plan
        .project_records
        .preserves_applied_impacts(current_records)
    {
        return Err(MergeError::Conflict);
    }
    plan.engineering
        .validate(&plan)
        .map_err(|_| MergeError::Conflict)?;
    plan.project_records
        .validate_impacts(&plan)
        .map_err(|_| MergeError::Conflict)?;
    Ok(plan)
}

fn project_json(plan: &Plan) -> Result<Value, MergeError> {
    let mut value = serde_json::to_value(plan).map_err(|_| MergeError::Invalid)?;
    let root = value.as_object_mut().ok_or(MergeError::Invalid)?;
    root.insert(
        "resources".into(),
        serde_json::to_value(&plan.resources).map_err(|_| MergeError::Invalid)?,
    );
    Ok(value)
}

fn merge_value<'a>(
    base: Option<&'a Value>,
    edited: Option<&'a Value>,
    current: Option<&'a Value>,
    path: &mut Vec<&'a str>,
    merge: Merge,
) -> Result<Option<Value>, MergeError> {
    if base == edited {
        return Ok(current.cloned());
    }
    if merge.keep_shared
        && base != current
        && edited != current
        && (base.is_none() || edited.is_none() || current.is_none())
    {
        return Ok(current.cloned());
    }
    if let Some(edited) = edited.and_then(Value::as_object)
        && base.is_none_or(Value::is_object)
        && current.is_none_or(Value::is_object)
    {
        let base = base.and_then(Value::as_object);
        let current = current.and_then(Value::as_object);
        return merge_object(base, Some(edited), current, path, merge)
            .map(|object| Some(Value::Object(object)));
    }
    if edited.is_none()
        && let Some(base) = base.and_then(Value::as_object)
        && let Some(current) = current.and_then(Value::as_object)
    {
        let object = merge_object(Some(base), None, Some(current), path, merge)?;
        return Ok((!object.is_empty()).then_some(Value::Object(object)));
    }
    if path.as_slice() == ["backlog", "items"]
        && let (Some(base), Some(edited), Some(current)) = (
            base.and_then(Value::as_array),
            edited.and_then(Value::as_array),
            current.and_then(Value::as_array),
        )
    {
        return match merge_backlog_items(base, edited, current, path, merge) {
            Err(MergeError::Conflict) if merge.keep_shared => {
                Ok(Some(Value::Array(current.clone())))
            }
            result => result.map(Some),
        };
    }
    let stable_key = match path.as_slice() {
        ["tasks"] | ["categories", "list"] => Some("id"),
        ["reports" | "timeline"] => Some("name"),
        _ => None,
    };
    if let Some(stable_key) = stable_key
        && let (Some(base), Some(edited), Some(current)) = (
            base.and_then(Value::as_array),
            edited.and_then(Value::as_array),
            current.and_then(Value::as_array),
        )
        && same_item_order(base, edited, stable_key)
        && same_item_order(base, current, stable_key)
    {
        path.push("item");
        let tasks = base
            .iter()
            .zip(edited)
            .zip(current)
            .map(|((base, edited), current)| {
                merge_value(Some(base), Some(edited), Some(current), path, merge)?
                    .ok_or(MergeError::Invalid)
            })
            .collect::<Result<Vec<_>, _>>()?;
        path.pop();
        return Ok(Some(Value::Array(tasks)));
    }
    if !can_change(path, merge.access) {
        return Err(MergeError::Forbidden);
    }
    if current == base || current == edited {
        return Ok(edited.cloned());
    }
    if merge.keep_shared {
        return Ok(current.cloned());
    }
    Err(MergeError::Conflict)
}

fn merge_backlog_items<'a>(
    base: &'a [Value],
    edited: &'a [Value],
    current: &'a [Value],
    path: &mut Vec<&'a str>,
    merge: Merge,
) -> Result<Value, MergeError> {
    let (base_order, base) = index_backlog_items(base)?;
    let (edited_order, edited) = index_backlog_items(edited)?;
    let (current_order, current) = index_backlog_items(current)?;
    let (order, retained) = if edited_order == base_order {
        (current_order, &current)
    } else {
        if !can_change(path, merge.access) {
            return Err(MergeError::Forbidden);
        }
        if current_order != base_order && current_order != edited_order {
            return Err(MergeError::Conflict);
        }
        (edited_order, &edited)
    };
    for (&id, &original) in &base {
        if !retained.contains_key(&id)
            && [edited.get(&id), current.get(&id)]
                .into_iter()
                .flatten()
                .any(|&item| item != original)
        {
            return Err(MergeError::Conflict);
        }
    }
    path.push("item");
    let merged = order
        .into_iter()
        .map(|id| {
            merge_value(
                base.get(&id).copied(),
                edited.get(&id).copied(),
                current.get(&id).copied(),
                path,
                merge,
            )?
            .ok_or(MergeError::Invalid)
        })
        .collect::<Result<Vec<_>, _>>();
    path.pop();
    merged.map(Value::Array)
}

type BacklogItems<'a> = (Vec<u64>, BTreeMap<u64, &'a Value>);

fn index_backlog_items(items: &[Value]) -> Result<BacklogItems<'_>, MergeError> {
    let mut order = Vec::with_capacity(items.len());
    let mut indexed = BTreeMap::new();
    for item in items {
        let id = item["id"].as_u64().ok_or(MergeError::Invalid)?;
        if indexed.insert(id, item).is_some() {
            return Err(MergeError::Invalid);
        }
        order.push(id);
    }
    Ok((order, indexed))
}

fn merge_object<'a>(
    base: Option<&'a Map<String, Value>>,
    edited: Option<&'a Map<String, Value>>,
    current: Option<&'a Map<String, Value>>,
    path: &mut Vec<&'a str>,
    merge: Merge,
) -> Result<Map<String, Value>, MergeError> {
    let mut result = current.cloned().unwrap_or_default();
    for key in base.into_iter().flat_map(Map::keys).chain(
        edited
            .into_iter()
            .flat_map(Map::keys)
            .filter(|key| !base.is_some_and(|base| base.contains_key(*key))),
    ) {
        path.push(key);
        let value = merge_value(
            base.and_then(|values| values.get(key)),
            edited.and_then(|values| values.get(key)),
            current.and_then(|values| values.get(key)),
            path,
            merge,
        )?;
        path.pop();
        if let Some(value) = value {
            result.insert(key.clone(), value);
        } else {
            result.remove(key);
        }
    }
    Ok(result)
}

fn same_item_order(first: &[Value], second: &[Value], key: &str) -> bool {
    first.len() == second.len() && first.iter().zip(second).all(|(a, b)| a[key] == b[key])
}

fn can_change(path: &[&str], access: ProjectAccess) -> bool {
    let tasks = access.tasks.read && access.tasks.edit;
    let resources = access.resources.read && access.resources.edit;
    let settings = access.settings.read && access.settings.edit;
    match path {
        ["task_rules", _, "leveling_delay_minutes" | "fixed_cost", ..] => tasks && resources,
        [
            "tasks" | "next_id" | "task_rules" | "recurring_tasks" | "backlog" | "comments"
            | "categories" | "task_styles" | "procurement",
            ..,
        ] => tasks,
        ["resources", "tasks", ..] => resources && access.tasks.read,
        ["resources", ..] => resources,
        [
            "name" | "start" | "calendar" | "finish_anchor" | "calendar_style" | "critical_path"
            | "project_records" | "localisation",
            ..,
        ] => settings,
        [
            "baseline"
            | "numbered_baselines"
            | "interim_plans"
            | "earned_value"
            | "custom_fields"
            | "gantt_views"
            | "gantt_column_presets",
            ..,
        ] => settings && access.can_read_schedule() && access.reports.read,
        ["reports" | "report_budget" | "report_week_start", ..] => {
            access.reports.edit && access.can_read_reports()
        }
        ["timeline", ..] => access.timelines.read && access.timelines.edit && access.tasks.read,
        ["engineering", ..] => access.can_edit_engineering(),
        ["scenarios", ..] => access.can_edit_recovery_scenarios(),
        ["schedule_risk", ..] => access.can_edit_schedule_risk(),
        ["build_costs", ..] => access.can_edit_build_costs(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Command, Session,
        backlog::{Details, Edit, ItemId, Status},
    };

    #[test]
    fn shared_recovery_scenarios_keep_authorization_and_compare_the_saved_source() {
        use crate::{WorkDuration, scenarios};
        let start = chrono::NaiveDate::from_ymd_opt(2026, 6, 8).unwrap();
        let mut session = Session::new(Plan::new("Shared recovery", start)).unwrap();
        let task = session
            .execute(Command::Add {
                after: None,
                name: "Expedite enclosure".into(),
                duration: WorkDuration::DAY,
                predecessors: Vec::new(),
            })
            .unwrap()
            .unwrap();
        let source = session.plan().clone();
        session
            .execute(Command::SaveScenario {
                index: None,
                proposal: scenarios::Proposal {
                    name: "Expedite fabrication".into(),
                    assumptions: "Supplier confirms extra shift".into(),
                    edits: vec![scenarios::Edit::Duration {
                        task,
                        duration: "4h".parse().unwrap(),
                    }],
                },
            })
            .unwrap();
        let saved = session.plan().clone();
        assert_eq!(
            merge_plans(ProjectAccess::OWNER, &source, &saved, &source).unwrap(),
            saved
        );
        let task_editor = ProjectAccess {
            tasks: crate::server_api::AreaAccess {
                read: true,
                edit: true,
            },
            ..Default::default()
        };
        assert!(visible_plan(&saved, task_editor).scenarios.is_empty());
        let reader = ProjectAccess {
            settings: crate::server_api::AreaAccess {
                read: true,
                edit: false,
            },
            ..ProjectAccess::OWNER
        };
        assert_eq!(visible_plan(&saved, reader).scenarios, saved.scenarios);
        assert_eq!(
            merge_plans(reader, &source, &saved, &source).unwrap_err(),
            MergeError::Forbidden
        );
        assert!(saved.scenarios[0].can_apply(reader));

        let mut forged = saved.clone();
        forged.scenarios[0].comparison.milestones.clear();
        forged.scenarios[0].comparison.finish.after = None;
        assert_eq!(
            merge_plans(ProjectAccess::OWNER, &source, &forged, &source).unwrap_err(),
            MergeError::Invalid
        );
        session.execute(Command::ApplyScenario(0)).unwrap();
        assert_eq!(
            session.plan().tasks[0].duration_input(),
            "4h".parse().unwrap()
        );
        assert_eq!(session.plan().scenarios, saved.scenarios);
    }

    #[test]
    fn resource_draft_conflicts_keep_the_shared_record_protected() {
        use crate::{ResourceId, ResourceKind};

        let base = Resource::new(ResourceId(1), "Original", ResourceKind::Work);
        let mut local = base.clone();
        local.name = "Local draft".into();
        let mut remote = base.clone();
        remote.group = "Shared group".into();
        let merged = merge_resource_edit(ProjectAccess::OWNER, &base, &local, &remote).unwrap();
        assert_eq!(merged.name, local.name);
        assert_eq!(merged.group, remote.group);
        let mut viewer = ProjectAccess::OWNER;
        viewer.resources.edit = false;
        assert_eq!(
            merge_resource_edit(viewer, &base, &local, &remote),
            Err(MergeError::Forbidden)
        );
        remote.name = "Shared name".into();
        assert_eq!(
            merge_resource_edit(ProjectAccess::OWNER, &base, &local, &remote),
            Err(MergeError::Conflict)
        );
    }

    #[test]
    fn backlog_merge_keeps_independent_changes_and_the_new_priority_order() {
        let base = backlog();
        let first = ItemId(1);
        let second = ItemId(2);
        let mut local = Session::new(base.plan().clone()).unwrap();
        update(&mut local, first, "Inspect cabinet", Status::Ready);
        let mut remote = Session::new(base.plan().clone()).unwrap();
        update(&mut remote, second, "Review documents", Status::InProgress);
        remote
            .execute(Command::Backlog(Edit::Reorder {
                id: second,
                anchor: first,
                after: false,
            }))
            .unwrap();

        for (draft, current) in [(&local, &remote), (&remote, &local)] {
            let merged = merge_plans(
                ProjectAccess::OWNER,
                base.plan(),
                draft.plan(),
                current.plan(),
            )
            .unwrap();
            assert_eq!(merged.backlog.items()[0].id, second);
            assert_eq!(
                merged.backlog.item(first).unwrap().details.title,
                "Inspect cabinet"
            );
            assert_eq!(
                merged.backlog.item(second).unwrap().details.status,
                Status::InProgress
            );
        }
    }

    #[test]
    fn backlog_merge_checks_conflicts_and_permissions_per_changed_field() {
        let base = backlog();
        let item = ItemId(1);
        let mut local = Session::new(base.plan().clone()).unwrap();
        update(&mut local, item, "Local title", Status::Ready);
        let mut remote = Session::new(base.plan().clone()).unwrap();
        update(&mut remote, item, "Inspect panel", Status::Blocked);
        let combined = merge_plans(
            ProjectAccess::OWNER,
            base.plan(),
            local.plan(),
            remote.plan(),
        )
        .unwrap();
        let details = &combined.backlog.item(item).unwrap().details;
        assert_eq!(details.title, "Local title");
        assert_eq!(details.status, Status::Blocked);

        let mut viewer = ProjectAccess::OWNER;
        viewer.tasks.edit = false;
        assert!(matches!(
            merge_plans(viewer, base.plan(), local.plan(), remote.plan()),
            Err(MergeError::Forbidden)
        ));
        update(&mut remote, item, "Shared title", Status::Blocked);
        assert!(matches!(
            merge_plans(
                ProjectAccess::OWNER,
                base.plan(),
                local.plan(),
                remote.plan()
            ),
            Err(MergeError::Conflict)
        ));
    }

    #[test]
    fn backlog_recovery_retains_a_newly_added_owner_after_both_ids_change() {
        use crate::ResourceKind;

        let base = Plan::new("Shared", "2026-01-09".parse().unwrap());
        let populate = |resource: &str, item: &str| {
            let mut session = Session::new(base.clone()).unwrap();
            let owner = session.next_resource_id();
            session
                .execute(Command::SaveResource(Resource::new(
                    ResourceId(0),
                    resource,
                    ResourceKind::Work,
                )))
                .unwrap();
            session
                .execute(Command::Backlog(Edit::Add {
                    details: Details {
                        title: item.into(),
                        owner: Some(owner),
                        ..Details::default()
                    },
                    block: None,
                }))
                .unwrap();
            session
        };
        let local = populate("Local engineer", "Local review");
        let remote = populate("Peer engineer", "Peer review");
        let recovered =
            recover_added_rows(ProjectAccess::OWNER, &base, local.plan(), remote.plan())
                .unwrap()
                .unwrap();
        let original = &local.plan().backlog.items()[0];
        let assigned = recovered.backlog_ids[&original.id];
        let local_item = recovered.plan.backlog.item(assigned).unwrap();
        assert_ne!(assigned, original.id);
        assert_eq!(local_item.details.title, "Local review");
        assert_eq!(
            local_item.details.owner,
            Some(recovered.resource_ids[&original.details.owner.unwrap()])
        );
        assert_eq!(
            recovered.plan.backlog.items()[0],
            remote.plan().backlog.items()[0]
        );
    }

    #[test]
    fn automatic_recovery_does_not_drop_a_conflicting_project_setting() {
        let base = Plan::new("Shared", "2026-01-09".parse().unwrap());
        let mut local = Session::new(base.clone()).unwrap();
        local
            .execute(Command::Add {
                after: None,
                name: "Local task".into(),
                duration: crate::WorkDuration::DAY,
                predecessors: Vec::new(),
            })
            .unwrap();
        let mut draft = local.plan().clone();
        draft.name = "Local name".into();
        let mut current = base.clone();
        current.name = "Shared name".into();
        assert!(
            recover_added_rows(ProjectAccess::OWNER, &base, &draft, &current)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn task_recovery_does_not_duplicate_an_addition_already_saved() {
        let base = Plan::new("Shared", "2026-01-09".parse().unwrap());
        let mut local = Session::new(base.clone()).unwrap();
        let add = |name: &str| Command::AddLinked {
            after: None,
            name: name.into(),
            duration: crate::WorkDuration::DAY.into(),
            predecessors: Vec::new(),
        };
        let first = local.execute(add("First draft task")).unwrap().unwrap();
        let mut stored = Session::new(local.plan().clone()).unwrap();
        stored.execute(add("Peer task")).unwrap();
        let second = local.execute(add("Second draft task")).unwrap().unwrap();
        let recovered =
            recover_compatible_changes(ProjectAccess::OWNER, &base, local.plan(), stored.plan())
                .unwrap();
        let names: Vec<_> = recovered
            .plan
            .tasks
            .iter()
            .map(|task| task.name.as_str())
            .collect();
        assert_eq!(
            names,
            ["First draft task", "Peer task", "Second draft task"]
        );
        assert_eq!(recovered.task_ids[&first], first);
        assert_ne!(recovered.task_ids[&second], second);
    }

    #[test]
    fn recovery_keeps_both_new_resources_without_combining_their_fields() {
        use crate::ResourceKind;

        let base = Plan::new("Shared", Default::default());
        let mut local = Session::new(base.clone()).unwrap();
        let mut remote = Session::new(base.clone()).unwrap();
        let mut draft = Resource::new(ResourceId(0), "Local resource", ResourceKind::Work);
        draft.group = "Local group".into();
        local.execute(Command::SaveResource(draft)).unwrap();
        let shared = Resource::new(ResourceId(0), "Shared resource", ResourceKind::Work);
        remote.execute(Command::SaveResource(shared)).unwrap();

        let recovered =
            recover_compatible_changes(ProjectAccess::OWNER, &base, local.plan(), remote.plan())
                .unwrap();
        let original = local.plan().resources.pool.values().next().unwrap();
        let new_id = recovered.resource_ids[&original.id];
        assert_ne!(new_id, original.id);
        assert_eq!(recovered.plan.resources.pool.len(), 2);
        assert_eq!(
            recovered.plan.resources.pool[&original.id],
            remote.plan().resources.pool[&original.id]
        );
        assert_eq!(
            recovered.plan.resources.pool[&new_id],
            Resource {
                id: new_id,
                ..original.clone()
            }
        );
    }

    fn backlog() -> Session {
        let mut session = Session::new(Plan::new("Shared", Default::default())).unwrap();
        for title in ["Inspect panel", "Review documents"] {
            session
                .execute(Command::Backlog(Edit::Add {
                    details: Details {
                        title: title.into(),
                        ..Details::default()
                    },
                    block: None,
                }))
                .unwrap();
        }
        session
    }

    fn update(session: &mut Session, id: ItemId, title: &str, status: Status) {
        session
            .execute(Command::Backlog(Edit::Update {
                id,
                details: Details {
                    title: title.into(),
                    status,
                    ..Details::default()
                },
            }))
            .unwrap();
    }
}
