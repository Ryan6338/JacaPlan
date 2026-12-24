use super::{LinkedProject, ProjectPath, Subproject, TaskRef};
use crate::{
    Plan, PlanError, Resource, ResourceId, WorkDuration, WorkingCalendar,
    resource_schedule::CapacityBooking,
};
use chrono::{NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PoolPrecedence {
    #[default]
    Pool,
    Sharer,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PoolSharing {
    pub precedence: PoolPrecedence,
    /// A saved sharer resource ID mapped to its corresponding pool resource ID.
    pub bindings: BTreeMap<ResourceId, ResourceId>,
}

impl PoolSharing {
    pub fn is_default(&self) -> bool {
        self.precedence == PoolPrecedence::Pool && self.bindings.is_empty()
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct SharedOverallocation {
    pub start: NaiveDateTime,
    pub finish: NaiveDateTime,
    pub units: u64,
    pub capacity: u32,
    pub tasks: BTreeSet<TaskRef>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SharedBooking {
    pub task: TaskRef,
    pub start: NaiveDateTime,
    pub finish: NaiveDateTime,
    pub work: WorkDuration,
    pub cost: u128,
}

/// The master that first links a pool in the current outline.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum PoolScope {
    Root,
    Nested(ProjectPath),
}

impl PoolScope {
    pub fn owner(&self) -> Option<&ProjectPath> {
        match self {
            Self::Root => None,
            Self::Nested(path) => Some(path),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SharedResourceUsage {
    pub pool: PoolScope,
    pub resource: ResourceId,
    pub name: String,
    pub bookings: Vec<SharedBooking>,
    pub overallocations: Vec<SharedOverallocation>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SharedFacilityUsage {
    pub pool: PoolScope,
    pub resource: ResourceId,
    pub name: String,
    pub occupancy: crate::facilities::Occupancy<TaskRef>,
    pub(super) local_resources: BTreeMap<ProjectPath, ResourceId>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Definition {
    resource: Resource,
    base: Option<WorkingCalendar>,
}

impl Definition {
    fn from(plan: &Plan, id: ResourceId) -> Result<Self, PlanError> {
        let mut resource =
            plan.resources.pool.get(&id).cloned().ok_or_else(|| {
                PlanError::Invalid(format!("{} has no resource #{id}.", plan.name))
            })?;
        let base = resource
            .planning
            .base_calendar
            .take()
            .map(|name| {
                plan.resources.calendars.get(&name).cloned().ok_or_else(|| {
                    PlanError::Invalid(format!("{} has no base calendar {name}.", plan.name))
                })
            })
            .transpose()?;
        resource.id = ResourceId(0);
        Ok(Self { resource, base })
    }

    fn apply(&self, plan: &mut Plan, local: ResourceId, shared: ResourceId) {
        let mut resource = self.resource.clone();
        resource.id = local;
        if let Some(base) = &self.base {
            let mut names = std::iter::once(format!("Pool resource {shared}"))
                .chain((1..).map(|index| format!("Pool resource {shared} ({index})")));
            let name = names
                .find(|name| {
                    plan.resources
                        .calendars
                        .get(name)
                        .is_none_or(|calendar| calendar == base)
                })
                .expect("unused calendar name");
            plan.resources
                .calendars
                .entry(name.clone())
                .or_insert_with(|| base.clone());
            resource.planning.base_calendar = Some(name);
        }
        plan.resources.pool.insert(local, resource);
    }
}

#[derive(Default)]
pub(super) struct PreparedPool {
    definitions: BTreeMap<(PoolScope, ResourceId), Definition>,
    sharers: BTreeMap<(PoolScope, ResourceId), Vec<(ProjectPath, ResourceId)>>,
}

pub(super) fn prepare(
    sources: &mut BTreeMap<ProjectPath, Subproject>,
    pools: &BTreeMap<PoolScope, &Plan>,
) -> Result<PreparedPool, PlanError> {
    let mut sharers = BTreeMap::<(PoolScope, ResourceId), Vec<_>>::new();
    let mut updates = BTreeMap::<(PoolScope, ResourceId), Definition>::new();
    let mut definitions = BTreeMap::<(PoolScope, ResourceId), Definition>::new();
    for (project, source) in sources.iter() {
        let mut shared_ids = BTreeSet::new();
        for (&local, &shared) in &source.sharing.bindings {
            let scope = source.pool.as_ref().ok_or_else(|| {
                PlanError::Invalid(
                    "The master has resource bindings and needs a shared resource pool.".into(),
                )
            })?;
            let pool = pools.get(scope).ok_or_else(|| {
                PlanError::Invalid("The shared resource pool is unavailable.".into())
            })?;
            let key = (scope.clone(), shared);
            if !shared_ids.insert(shared) {
                return Err(PlanError::Invalid(format!(
                    "{} maps more than one resource to pool resource #{shared}.",
                    source.plan.name
                )));
            }
            if pool.resources.currency != source.plan.resources.currency {
                return Err(PlanError::Invalid(format!(
                    "{} and the resource pool need the same currency for shared rates.",
                    source.plan.name
                )));
            }
            let definition = Definition::from(&source.plan, local)?;
            let pool_definition = Definition::from(pool, shared)?;
            if pool_definition.resource.kind != definition.resource.kind {
                return Err(PlanError::Invalid(format!(
                    "The resource types differ for {} resource #{local} and pool resource #{shared}.",
                    source.plan.name
                )));
            }
            definitions.entry(key.clone()).or_insert(pool_definition);
            sharers
                .entry(key.clone())
                .or_default()
                .push((project.clone(), local));
            if source.sharing.precedence == PoolPrecedence::Sharer {
                if updates
                    .get(&key)
                    .is_some_and(|existing| existing != &definition)
                {
                    return Err(PlanError::Invalid(format!(
                        "Sharers specify conflicting definitions for pool resource #{shared}."
                    )));
                }
                updates.insert(key, definition);
            }
        }
    }
    definitions.extend(updates);
    for (key, members) in &sharers {
        let definition = &definitions[key];
        for (project, local) in members {
            definition.apply(
                &mut sources.get_mut(project).expect("mapped project").plan,
                *local,
                key.1,
            );
        }
    }
    Ok(PreparedPool {
        definitions,
        sharers,
    })
}

impl PreparedPool {
    pub(super) fn facilities(
        &self,
        projects: &BTreeMap<ProjectPath, LinkedProject>,
    ) -> Vec<SharedFacilityUsage> {
        self.sharers
            .iter()
            .filter_map(|(key, members)| {
                let resource = &self.definitions.get(key)?.resource;
                if !resource.planning.capacity_class.reservable() {
                    return None;
                }
                let (reference, reference_id) = members.first()?;
                let canonical = projects.get(reference)?.plan();
                let mut bookings = Vec::new();
                let mut unresolved = BTreeSet::new();
                for (path, local) in members {
                    let linked = projects.get(path)?;
                    let (slots, missing) =
                        crate::facilities::bookings(linked.plan(), &linked.schedule, *local);
                    bookings.extend(slots.into_iter().map(|booking| crate::facilities::Booking {
                        task: TaskRef {
                            project: path.clone(),
                            task: booking.task,
                        },
                        span: booking.span,
                        units: booking.units,
                    }));
                    unresolved.extend(missing.into_iter().map(|task| TaskRef {
                        project: path.clone(),
                        task,
                    }));
                }
                bookings.sort_by(|left, right| {
                    left.span
                        .cmp(&right.span)
                        .then_with(|| left.task.cmp(&right.task))
                });
                let conflicts = crate::facilities::conflicts(canonical, *reference_id, &bookings);
                Some(SharedFacilityUsage {
                    pool: key.0.clone(),
                    resource: key.1,
                    name: resource.name.clone(),
                    occupancy: crate::facilities::Occupancy {
                        bookings,
                        conflicts,
                        unresolved,
                    },
                    local_resources: members.iter().cloned().collect(),
                })
            })
            .collect()
    }

    pub(super) fn local_resource(
        &self,
        pool: &PoolScope,
        resource: ResourceId,
        project: &ProjectPath,
    ) -> Option<ResourceId> {
        self.sharers[&(pool.clone(), resource)]
            .iter()
            .find_map(|(sharer, local)| (sharer == project).then_some(*local))
    }

    pub(super) fn bookings(
        &self,
        projects: &BTreeMap<ProjectPath, LinkedProject>,
        target: &TaskRef,
        resources: &BTreeSet<ResourceId>,
    ) -> Vec<CapacityBooking> {
        let mut bookings = Vec::new();
        for &resource in resources {
            let local = [(target.project.clone(), resource)];
            let members = self
                .sharers
                .values()
                .find(|sharers| sharers.contains(&local[0]))
                .map_or(local.as_slice(), Vec::as_slice);
            let mut events = BTreeMap::<NaiveDateTime, i64>::new();
            for (project, id) in members {
                if let Some(points) = projects[project]
                    .schedule
                    .resources
                    .allocation_events
                    .get(id)
                {
                    for &(at, task, quantity) in points {
                        if *project != target.project || task != target.task {
                            *events.entry(at.datetime()).or_default() += quantity;
                        }
                    }
                }
            }
            let mut used = 0i64;
            let mut prior = None;
            for (at, quantity) in events {
                if let Some(start) = prior
                    && used > 0
                {
                    bookings.push(CapacityBooking {
                        resource,
                        start,
                        finish: at,
                        units: used as u64,
                    });
                }
                prior = Some(at);
                used += quantity;
            }
        }
        bookings
    }

    pub(super) fn usage(
        &self,
        projects: &BTreeMap<ProjectPath, LinkedProject>,
    ) -> Vec<SharedResourceUsage> {
        let mut usages = Vec::new();
        for (key, members) in &self.sharers {
            let resource = &self.definitions[key].resource;
            if resource.planning.capacity_class.reservable() {
                continue;
            }
            let mut bookings = Vec::new();
            let mut events = BTreeMap::<NaiveDateTime, Vec<(TaskRef, i64)>>::new();
            for (project, local) in members {
                let scheduled = &projects[project].schedule.resources;
                if let Some(rows) = scheduled.assignments.get(local) {
                    bookings.extend(rows.iter().map(|row| SharedBooking {
                        task: TaskRef {
                            project: project.clone(),
                            task: row.task,
                        },
                        start: row.start.datetime(),
                        finish: row.finish.datetime(),
                        work: row.work,
                        cost: row.cost,
                    }));
                }
                if let Some(points) = scheduled.allocation_events.get(local) {
                    for &(at, task, change) in points {
                        events.entry(at.datetime()).or_default().push((
                            TaskRef {
                                project: project.clone(),
                                task,
                            },
                            change,
                        ));
                    }
                }
            }
            bookings.sort_by(|a, b| a.start.cmp(&b.start).then_with(|| a.task.cmp(&b.task)));
            usages.push(SharedResourceUsage {
                pool: key.0.clone(),
                resource: key.1,
                name: resource.name.clone(),
                bookings,
                overallocations: overallocations(resource, events),
            });
        }
        usages
    }
}

fn overallocations(
    resource: &Resource,
    events: BTreeMap<NaiveDateTime, Vec<(TaskRef, i64)>>,
) -> Vec<SharedOverallocation> {
    let mut conflicts: Vec<SharedOverallocation> = Vec::new();
    for_each_load(
        events,
        |start, finish| (finish, resource.capacity_on(start.date())),
        |start, finish, units, capacity, active| {
            if units <= u64::from(capacity) {
                return;
            }
            let tasks = active.keys().cloned().collect();
            let prior = conflicts.last_mut().filter(|last| {
                last.finish == start
                    && last.capacity == capacity
                    && last.units == units
                    && last.tasks == tasks
            });
            if let Some(prior) = prior {
                prior.finish = finish;
            } else {
                conflicts.push(SharedOverallocation {
                    start,
                    finish,
                    units,
                    capacity,
                    tasks,
                });
            }
        },
    );
    conflicts
}

pub(crate) fn for_each_load(
    events: BTreeMap<NaiveDateTime, Vec<(TaskRef, i64)>>,
    mut available: impl FnMut(NaiveDateTime, NaiveDateTime) -> (NaiveDateTime, u32),
    mut visit: impl FnMut(NaiveDateTime, NaiveDateTime, u64, u32, &BTreeMap<TaskRef, i64>),
) {
    let mut active = BTreeMap::<TaskRef, i64>::new();
    let mut previous = None;
    let mut units = 0i64;
    for (at, deltas) in events {
        if let Some(mut from) = previous {
            while units > 0 && from < at {
                let date = NaiveDateTime::date(&from);
                let midnight = date
                    .succ_opt()
                    .map_or(at, |date| date.and_time(NaiveTime::MIN));
                let (finish, capacity) = available(from, at.min(midnight));
                visit(from, finish, units as u64, capacity, &active);
                from = finish;
            }
        }
        for (task, delta) in deltas {
            units += delta;
            *active.entry(task).or_default() += delta;
        }
        active.retain(|_, units| *units > 0);
        previous = Some(at);
    }
}
