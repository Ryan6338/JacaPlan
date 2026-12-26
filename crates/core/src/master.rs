mod leveling;
mod pool;

pub use leveling::PoolLeveling;
pub(crate) use pool::for_each_load;
pub use pool::{
    PoolPrecedence, PoolScope, PoolSharing, SharedBooking, SharedFacilityUsage,
    SharedOverallocation, SharedResourceUsage,
};

use crate::{
    Command, DurationBasis, LagKind, Link, ManualSchedule, Plan, PlanError, Schedule, Session,
    Task, TaskId, Timing, WorkDuration, resource_schedule::PooledLeveling, schedule::resolved_lag,
    schedule_graph::ScheduleGraph, timetable::Timetable,
};
use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct ProjectId(pub u32);

impl std::fmt::Display for ProjectId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// A saved address through nested masters. Direct children retain their numeric addresses.
#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ProjectPath {
    Direct(ProjectId),
    Nested(Box<[ProjectId]>),
}

impl From<ProjectId> for ProjectPath {
    fn from(id: ProjectId) -> Self {
        Self::Direct(id)
    }
}

impl ProjectPath {
    pub fn ids(&self) -> &[ProjectId] {
        match self {
            Self::Direct(id) => std::slice::from_ref(id),
            Self::Nested(ids) => ids,
        }
    }

    pub fn valid(&self) -> bool {
        (matches!(self, Self::Direct(_)) || self.ids().len() >= 2)
            && self.ids().iter().all(|id| id.0 != 0)
    }

    pub fn under(&self, ancestor: &Self) -> bool {
        self.ids().starts_with(ancestor.ids())
    }

    pub fn within(&self, parent: Option<&Self>) -> Self {
        match parent {
            Some(parent) => Self::Nested(parent.ids().iter().chain(self.ids()).copied().collect()),
            None => self.clone(),
        }
    }
}

impl Ord for ProjectPath {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.ids()
            .cmp(other.ids())
            .then_with(|| matches!(self, Self::Nested(_)).cmp(&matches!(other, Self::Nested(_))))
    }
}

impl PartialOrd for ProjectPath {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl std::fmt::Display for ProjectPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (index, id) in self.ids().iter().enumerate() {
            if index != 0 {
                f.write_str("/")?;
            }
            write!(f, "{id}")?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TaskRef {
    pub project: ProjectPath,
    pub task: TaskId,
}

impl std::fmt::Display for TaskRef {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "project #{} task #{}", self.project, self.task)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExternalLink {
    pub predecessor: TaskRef,
    pub successor: TaskRef,
    #[serde(default)]
    pub link: Link,
}

/// Last accepted external predecessor inputs for an independently opened child.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct StandaloneLinks {
    pub master: std::path::PathBuf,
    pub entries: Vec<StandaloneLink>,
}

impl StandaloneLinks {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.master.as_os_str().is_empty()
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct StandaloneLink {
    pub link: ExternalLink,
    pub source_name: String,
    pub task_name: String,
    pub window: ExternalWindow,
}

impl StandaloneLink {
    pub fn boundary(&self) -> NaiveDateTime {
        if self.link.link.kind.from_finish() {
            self.window.finish
        } else {
            self.window.start
        }
    }
}

pub(crate) fn calculate_standalone(plan: &Plan) -> Result<Schedule, PlanError> {
    let mut indices = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut incoming = Vec::new();
    for record in &plan.external_links.entries {
        let link = &record.link;
        if !link.predecessor.project.valid()
            || !link.successor.project.valid()
            || link.predecessor.project == link.successor.project
            || record.window.finish < record.window.start
            || !seen.insert((&link.predecessor, &link.successor))
        {
            return Err(PlanError::Invalid(
                "Invalid or duplicate cached external predecessor.".into(),
            ));
        }
        if let Some(index) = plan.index(link.successor.task) {
            indices.insert(link.successor.clone(), index);
            incoming.push((Some(record.window), link));
        }
    }
    let (mut schedule, external_tasks) =
        schedule_project(plan, incoming, &indices, &BTreeMap::new())?;
    schedule.rows.truncate(plan.tasks.len());
    let sources: BTreeMap<_, _> = plan
        .external_links
        .entries
        .iter()
        .map(|entry| (&entry.link.predecessor, entry))
        .collect();
    for row in &mut schedule.rows {
        if let crate::StartReason::Predecessors { links, .. } = &row.reason {
            row.external_predecessors = links
                .iter()
                .filter_map(|dependency| {
                    let reference = external_tasks.get(&dependency.predecessor)?;
                    let source = sources[reference];
                    Some((
                        dependency.predecessor,
                        format!("{} · {}", source.task_name, source.source_name),
                    ))
                })
                .collect();
        }
    }
    Ok(schedule)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "status")]
pub enum ExternalLinkStatus {
    Inactive,
    Unscheduled,
    Satisfied {
        required: NaiveDateTime,
        scheduled: NaiveDateTime,
    },
    Conflict {
        required: NaiveDateTime,
        scheduled: NaiveDateTime,
    },
}

pub struct Subproject {
    pub plan: Plan,
    pub sharing: PoolSharing,
    pub pool: Option<PoolScope>,
}

#[derive(Clone)]
pub struct LinkedProject {
    plan: Arc<Plan>,
    schedule: Arc<Schedule>,
    external_tasks: BTreeMap<TaskId, TaskRef>,
}

impl LinkedProject {
    pub fn plan(&self) -> &Plan {
        &self.plan
    }

    /// Local rows in source order, with dates calculated from the current master links.
    pub fn rows(&self) -> &[Timing] {
        &self.schedule.rows[..self.plan.tasks.len()]
    }

    pub fn start(&self) -> Option<NaiveDateTime> {
        self.schedule.start.map(|start| start.datetime())
    }

    pub fn finish(&self) -> Option<NaiveDateTime> {
        self.schedule.finish.map(|finish| finish.datetime())
    }

    pub fn grid_edit(&self, plan: &Plan) -> crate::GridEdit<'_> {
        crate::GridEdit::new(plan, &self.schedule)
    }

    /// Uses the master dates when an edit needs the current timing of a source task.
    pub fn edit_source(
        &self,
        session: &mut Session,
        command: Command,
    ) -> Result<Option<TaskId>, PlanError> {
        if self.plan.tasks != session.plan().tasks {
            return Err(PlanError::Invalid(
                "Refresh the master before editing the changed source plan.".into(),
            ));
        }
        session.execute_with_schedule(command, Some(&self.schedule))
    }

    pub fn external_task(&self, id: TaskId) -> Option<TaskRef> {
        self.external_tasks.get(&id).cloned()
    }
}

pub struct MasterSchedule {
    pub projects: BTreeMap<ProjectPath, LinkedProject>,
    pub links: Vec<(ExternalLink, ExternalLinkStatus)>,
    pub shared_resources: Vec<SharedResourceUsage>,
    pub shared_facilities: Vec<SharedFacilityUsage>,
}

pub struct LinkedNetwork {
    pub plan: Plan,
    pub schedule: Schedule,
    pub external: BTreeMap<TaskId, TaskRef>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct OutlineSpan {
    pub projects: usize,
    pub tasks: usize,
    pub start: Option<NaiveDateTime>,
    pub finish: Option<NaiveDateTime>,
}

impl MasterSchedule {
    pub fn next_shared_facility_slot(
        &self,
        facility: &SharedFacilityUsage,
        task: &TaskRef,
    ) -> Option<Vec<crate::facilities::Span>> {
        let linked = self.projects.get(&task.project)?;
        let plan = linked.plan();
        let local = *facility.local_resources.get(&task.project)?;
        let requested = *plan
            .resources
            .tasks
            .get(&task.task)?
            .planning
            .facility_reservations
            .get(&local)?;
        let row = linked.schedule.rows.get(plan.index(task.task)?)?;
        let others: Vec<_> = facility
            .occupancy
            .bookings
            .iter()
            .filter(|booking| &booking.task != task)
            .cloned()
            .collect();
        crate::facilities::find_slot(plan, local, row.start.datetime(), requested, &others)
    }

    pub fn linked_network(&self, project: &ProjectPath) -> Option<LinkedNetwork> {
        let local = self.projects.get(project)?;
        let mut plan = local.plan().clone();
        let mut schedule = (*local.schedule).clone();
        schedule.rows.truncate(plan.tasks.len());
        let links: Vec<_> = self
            .links
            .iter()
            .filter_map(|(link, status)| {
                let incoming = &link.successor.project == project;
                let outgoing = &link.predecessor.project == project;
                (incoming != outgoing
                    && matches!(
                        status,
                        ExternalLinkStatus::Satisfied { .. } | ExternalLinkStatus::Conflict { .. }
                    ))
                .then_some((link, incoming))
            })
            .collect();
        let last_rank = schedule
            .rows
            .iter()
            .filter_map(|row| row.dependency_rank)
            .max()
            .unwrap_or(0);
        let incoming_sources: BTreeSet<_> = links
            .iter()
            .filter_map(|(link, incoming)| incoming.then_some(&link.predecessor))
            .collect();
        let mut external_ids = BTreeMap::<TaskRef, (TaskId, usize)>::new();
        let mut external = BTreeMap::new();
        for (link, incoming) in links {
            let (reference, local_task) = if incoming {
                (&link.predecessor, link.successor.task)
            } else {
                (&link.successor, link.predecessor.task)
            };
            let Some(local_index) = plan.index(local_task) else {
                continue;
            };
            let (external_id, external_index) = if let Some(&pair) = external_ids.get(reference) {
                pair
            } else {
                let Some(source) = self.projects.get(&reference.project) else {
                    continue;
                };
                let Some(source_index) = source.plan.index(reference.task) else {
                    continue;
                };
                let source_task = &source.plan.tasks[source_index];
                let id = TaskId(plan.next_id);
                plan.next_id = plan.next_id.checked_add(1)?;
                let index = plan.tasks.len();
                let mut timing = source.rows()[source_index].clone();
                timing.task = id;
                timing.dependency_rank = Some(if incoming_sources.contains(reference) {
                    0
                } else {
                    last_rank + 1
                });
                timing.reason = crate::StartReason::ProjectStart {
                    date: timing.start.date,
                    skipped: Vec::new(),
                };
                plan.tasks.push(Task {
                    id,
                    name: format!("{} · {}", source_task.name, source.plan.name),
                    depth: 0,
                    duration: timing.duration,
                    duration_basis: timing.duration_basis,
                    predecessors: Vec::new(),
                });
                schedule.rows.push(timing);
                external_ids.insert(reference.clone(), (id, index));
                external.insert(id, reference.clone());
                (id, index)
            };
            if incoming {
                add_dependency(&mut plan, local_index, external_id, link.link);
            } else {
                add_dependency(&mut plan, external_index, local_task, link.link);
            }
        }
        let remap = |id: TaskId| {
            local
                .external_tasks
                .get(&id)
                .and_then(|reference| external_ids.get(reference))
                .map_or(id, |&(mapped, _)| mapped)
        };
        for timing in schedule.rows.iter_mut().take(local.plan.tasks.len()) {
            if let crate::StartReason::Predecessors { links, .. } = &mut timing.reason {
                for link in links {
                    link.predecessor = remap(link.predecessor);
                }
            }
        }
        for driver in &mut schedule.drivers {
            driver.link.predecessor = remap(driver.link.predecessor);
        }
        Some(LinkedNetwork {
            plan,
            schedule,
            external,
        })
    }

    pub fn span(&self, root: &ProjectPath) -> OutlineSpan {
        let mut span = OutlineSpan::default();
        for (_, project) in self
            .projects
            .range(root.clone()..)
            .take_while(|(path, _)| path.under(root))
        {
            span.projects += 1;
            span.tasks += project.rows().len();
            if let Some(start) = project.start() {
                span.start = Some(span.start.map_or(start, |previous| previous.min(start)));
            }
            if let Some(finish) = project.finish() {
                span.finish = Some(span.finish.map_or(finish, |previous| previous.max(finish)));
            }
        }
        span
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ExternalWindow {
    pub start: NaiveDateTime,
    pub finish: NaiveDateTime,
    pub duration: WorkDuration,
}

type Window = ExternalWindow;

impl ExternalWindow {
    pub fn of(timing: &Timing) -> Option<Self> {
        timing.scheduled.then(|| Self {
            start: timing.start.datetime(),
            finish: timing.finish.datetime(),
            duration: timing.duration,
        })
    }

    fn lag(self, mut link: Link) -> Result<Link, PlanError> {
        let elapsed = self.finish.signed_duration_since(self.start).num_minutes() as u64;
        let (minutes, elapsed) = resolved_lag(self.duration.minutes(), elapsed, link)?;
        link.lag = minutes;
        link.lag_kind = if elapsed {
            LagKind::Elapsed
        } else {
            LagKind::Working
        };
        Ok(link)
    }
}

pub fn calculate(
    sources: BTreeMap<ProjectPath, Subproject>,
    links: &[ExternalLink],
    pools: &BTreeMap<PoolScope, &Plan>,
) -> Result<MasterSchedule, PlanError> {
    calculate_with_leveling(sources, links, pools, &BTreeMap::new(), &BTreeMap::new())
}

pub fn calculate_with_leveling(
    mut sources: BTreeMap<ProjectPath, Subproject>,
    links: &[ExternalLink],
    pools: &BTreeMap<PoolScope, &Plan>,
    options: &BTreeMap<Option<ProjectPath>, PoolLeveling>,
    priorities: &BTreeMap<ProjectPath, u16>,
) -> Result<MasterSchedule, PlanError> {
    if !options.values().all(PoolLeveling::valid) {
        return Err(PlanError::Invalid(
            "Invalid shared resource leveling date range.".into(),
        ));
    }
    let pool = pool::prepare(&mut sources, pools)?;
    let mut projects = BTreeMap::new();
    let mut indices = BTreeMap::new();
    for (id, source) in sources {
        let plan = source.plan;
        let schedule = Schedule::calculate_for_master(&plan, plan.tasks.len())
            .map_err(|error| in_project(&plan, error))?;
        indices.extend(plan.tasks.iter().enumerate().map(|(index, task)| {
            (
                TaskRef {
                    project: id.clone(),
                    task: task.id,
                },
                index,
            )
        }));
        projects.insert(
            id,
            LinkedProject {
                plan: Arc::new(plan),
                schedule: Arc::new(schedule),
                external_tasks: BTreeMap::new(),
            },
        );
    }

    let mut incoming = BTreeMap::<ProjectPath, Vec<_>>::new();
    let mut endpoints = BTreeSet::new();
    for link in links {
        if link.predecessor.project == link.successor.project
            || !endpoints.insert((&link.predecessor, &link.successor))
        {
            return Err(PlanError::Invalid(format!(
                "Invalid or duplicate external link from {} to {}.",
                link.predecessor, link.successor,
            )));
        }
        for reference in [&link.predecessor, &link.successor] {
            if !indices.contains_key(reference) {
                return Err(PlanError::Invalid(format!("Missing {reference}.")));
            }
        }
        incoming
            .entry(link.successor.project.clone())
            .or_default()
            .push(link.clone());
    }
    if !links.is_empty() {
        verify_graph(&projects, links)?;
        propagate(
            &mut projects,
            &indices,
            &incoming,
            links.len(),
            &BTreeMap::new(),
        )?;
    }
    let mut shared_resources = pool.usage(&projects);
    if !options.is_empty() {
        leveling::Leveler {
            pool: &pool,
            indices: &indices,
            incoming: &incoming,
            links,
            priorities,
        }
        .apply(options, &mut projects, &mut shared_resources);
    }
    let statuses = links
        .iter()
        .map(|link| {
            let pred = &projects[&link.predecessor.project].rows()[indices[&link.predecessor]];
            let target = &projects[&link.successor.project];
            let successor = &target.rows()[indices[&link.successor]];
            link_status(link.link, pred, &target.plan, successor)
                .map(|status| (link.clone(), status))
        })
        .collect::<Result<_, _>>()?;
    let shared_facilities = pool.facilities(&projects);
    Ok(MasterSchedule {
        projects,
        links: statuses,
        shared_resources,
        shared_facilities,
    })
}

fn in_project(plan: &Plan, error: PlanError) -> PlanError {
    PlanError::Invalid(format!("{}: {error}", plan.name))
}

fn verify_graph(
    projects: &BTreeMap<ProjectPath, LinkedProject>,
    links: &[ExternalLink],
) -> Result<(), PlanError> {
    let start = projects
        .values()
        .map(|project| project.plan.start)
        .min()
        .expect("links have endpoints");
    let mut outline = Plan::new("Master project", start);
    let mut names = BTreeMap::new();
    let mut indices = HashMap::new();
    let mut active = Vec::new();
    let mut modes = Vec::new();
    for (project, linked) in projects {
        for task in &linked.plan.tasks {
            let id = TaskId(outline.next_id);
            outline.next_id += 1;
            names.insert(
                TaskRef {
                    project: project.clone(),
                    task: task.id,
                },
                id,
            );
            indices.insert(id, outline.tasks.len());
            outline.tasks.push(Task {
                id,
                name: format!("{} / {} [#{}]", linked.plan.name, task.name, task.id),
                predecessors: Vec::new(),
                ..task.clone()
            });
        }
        active.extend(linked.rows().iter().map(|timing| timing.active));
        modes.extend(linked.rows().iter().map(|timing| timing.mode));
    }
    for (project, linked) in projects {
        for task in &linked.plan.tasks {
            let successor = names[&TaskRef {
                project: project.clone(),
                task: task.id,
            }];
            let mut connected = std::collections::BTreeSet::new();
            for dependency in linked
                .plan
                .dependencies(task)
                .chain(linked.schedule.procurement.dependencies(task.id))
            {
                if !connected.insert(dependency.predecessor) {
                    continue;
                }
                let predecessor = names[&TaskRef {
                    project: project.clone(),
                    task: dependency.predecessor,
                }];
                add_dependency(
                    &mut outline,
                    indices[&successor],
                    predecessor,
                    dependency.link,
                );
            }
        }
    }
    for link in links {
        add_dependency(
            &mut outline,
            indices[&names[&link.successor]],
            names[&link.predecessor],
            link.link,
        );
    }
    let graph = ScheduleGraph::new(&outline, &indices, &active, &modes)?;
    graph.order(&outline, &vec![0; outline.tasks.len()])?;
    Ok(())
}

fn add_dependency(plan: &mut Plan, row: usize, predecessor: TaskId, link: Link) {
    let task = &mut plan.tasks[row];
    task.predecessors.push(predecessor);
    if link != Link::default() {
        plan.task_rules
            .entry(task.id)
            .or_default()
            .links
            .insert(predecessor, link);
    }
}

fn propagate(
    projects: &mut BTreeMap<ProjectPath, LinkedProject>,
    indices: &BTreeMap<TaskRef, usize>,
    incoming: &BTreeMap<ProjectPath, Vec<ExternalLink>>,
    link_count: usize,
    pooled: &BTreeMap<ProjectPath, BTreeMap<TaskId, PooledLeveling>>,
) -> Result<(), PlanError> {
    let mut previous = BTreeMap::new();
    // Each pass carries changes across at least one edge in the acyclic task graph.
    for _ in 0..=link_count {
        let mut changed = false;
        for (project, links) in incoming {
            let windows: Vec<_> = links
                .iter()
                .map(|link| {
                    let predecessor = &link.predecessor;
                    Window::of(&projects[&predecessor.project].rows()[indices[predecessor]])
                })
                .collect();
            if previous.get(project) == Some(&windows) {
                continue;
            }
            previous.insert(project.clone(), windows.clone());
            let linked = projects.get_mut(project).expect("linked project");
            let empty = BTreeMap::new();
            let (schedule, external_tasks) = schedule_project(
                &linked.plan,
                windows.into_iter().zip(links),
                indices,
                pooled.get(project).unwrap_or(&empty),
            )
            .map_err(|error| in_project(&linked.plan, error))?;
            linked.schedule = Arc::new(schedule);
            linked.external_tasks = external_tasks;
            changed = true;
        }
        if !changed {
            return Ok(());
        }
    }
    Err(PlanError::Invalid("External dependencies did not settle. Review cross-project links that interact with fixed dates or leveling.".into()))
}

fn schedule_project<'a>(
    local: &Plan,
    incoming: impl IntoIterator<Item = (Option<Window>, &'a ExternalLink)>,
    indices: &BTreeMap<TaskRef, usize>,
    pooled: &BTreeMap<TaskId, PooledLeveling>,
) -> Result<(Schedule, BTreeMap<TaskId, TaskRef>), PlanError> {
    let mut plan = local.clone();
    let mut anchor_ids = BTreeMap::new();
    let mut external_tasks = BTreeMap::new();
    for (window, link) in incoming {
        let Some(window) = window else { continue };
        let from_finish = link.link.kind.from_finish();
        let key = (&link.predecessor, from_finish);
        let predecessor = if let Some(&id) = anchor_ids.get(&key) {
            id
        } else {
            let id = TaskId(plan.next_id);
            plan.next_id = plan.next_id.checked_add(1).ok_or_else(|| {
                PlanError::Invalid("No task IDs remain for external links.".into())
            })?;
            plan.tasks.push(Task {
                id,
                name: format!("External {}", link.predecessor),
                depth: 0,
                duration: WorkDuration::ZERO,
                duration_basis: DurationBasis::Elapsed,
                predecessors: Vec::new(),
            });
            let mut input = ManualSchedule {
                duration: "0em".into(),
                ..Default::default()
            };
            let boundary = if from_finish {
                window.finish
            } else {
                window.start
            };
            input.set_date(false, Some(boundary));
            input.set_date(true, Some(boundary));
            plan.task_rules.entry(id).or_default().manual = Some(input);
            anchor_ids.insert(key, id);
            external_tasks.insert(id, link.predecessor.clone());
            id
        };
        add_dependency(
            &mut plan,
            indices[&link.successor],
            predecessor,
            window.lag(link.link)?,
        );
    }
    let schedule = Schedule::calculate_with_pool(&plan, local.tasks.len(), pooled)?;
    Ok((schedule, external_tasks))
}

fn link_status(
    link: Link,
    predecessor: &Timing,
    plan: &Plan,
    successor: &Timing,
) -> Result<ExternalLinkStatus, PlanError> {
    if !(predecessor.active && successor.active) {
        return Ok(ExternalLinkStatus::Inactive);
    }
    let Some(window) = Window::of(predecessor).filter(|_| successor.scheduled) else {
        return Ok(ExternalLinkStatus::Unscheduled);
    };
    let link = window.lag(link)?;
    let source = if link.kind.from_finish() {
        window.finish
    } else {
        window.start
    };
    let calendar = Timetable::from_epoch(plan, chrono::NaiveDate::from_ymd_opt(1, 1, 1).unwrap());
    let start = calendar.minute(source);
    let required = calendar
        .point(if link.lag_kind == LagKind::Elapsed {
            start.saturating_add_signed(link.lag)
        } else {
            calendar.shift(start, link.lag)?
        })?
        .datetime();
    let scheduled = if link.kind.to_finish() {
        successor.finish
    } else {
        successor.start
    }
    .datetime();
    Ok(if scheduled < required {
        ExternalLinkStatus::Conflict {
            required,
            scheduled,
        }
    } else {
        ExternalLinkStatus::Satisfied {
            required,
            scheduled,
        }
    })
}
