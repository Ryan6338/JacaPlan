use std::collections::BTreeSet;

use chrono::{Days, Duration, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};

use crate::{
    Command, ConstraintKind, DateConstraint, Plan, PlanError, ResourceId, ResourceKind, Schedule,
    Session, TaskId, WorkDuration, resources::FULL_UNITS,
};

const SEARCH_DAYS: u64 = 366;

#[cfg(test)]
mod tests;

pub(crate) fn zero_count(count: &u32) -> bool {
    *count == 0
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CapacityClass {
    #[default]
    Person,
    Role,
    Facility,
    ExternalService,
}

impl CapacityClass {
    pub fn reservable(self) -> bool {
        matches!(self, Self::Facility | Self::ExternalService)
    }
    pub fn is_default(&self) -> bool {
        *self == Self::Person
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Person => "Person",
            Self::Role => "Role",
            Self::Facility => "Facility",
            Self::ExternalService => "External service",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Reservation {
    pub units: u32,
    pub length: WorkDuration,
    pub contiguous: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CapabilityDemand {
    pub capability: String,
    pub override_assignment: Option<CapabilityOverride>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CapabilityOverride {
    pub person: ResourceId,
    pub reason: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CapabilityCoverage {
    Unfilled,
    Assigned { people: Vec<ResourceId> },
    Override { person: ResourceId, reason: String },
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Span {
    pub start: NaiveDateTime,
    pub finish: NaiveDateTime,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Booking<T> {
    pub task: T,
    pub span: Span,
    pub units: u32,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Conflict<T> {
    pub span: Span,
    pub available: u32,
    pub demanded: u64,
    pub tasks: BTreeSet<T>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Occupancy<T> {
    pub bookings: Vec<Booking<T>>,
    pub conflicts: Vec<Conflict<T>>,
    pub unresolved: BTreeSet<T>,
}

pub fn capability_coverage(plan: &Plan, task: TaskId) -> Option<CapabilityCoverage> {
    let settings = plan.resources.tasks.get(&task)?;
    let demand = settings.planning.capability.as_ref()?;
    let unit = demand.capability.trim();
    let people: Vec<_> = settings
        .work_resources()
        .filter_map(|(id, _)| {
            plan.resources.pool.get(&id).and_then(|resource| {
                (resource.planning.capacity_class == CapacityClass::Person
                    && !resource.budget
                    && resource
                        .planning
                        .capabilities
                        .iter()
                        .any(|tag| tag.eq_ignore_ascii_case(unit)))
                .then_some(id)
            })
        })
        .collect();
    if !people.is_empty() {
        Some(CapabilityCoverage::Assigned { people })
    } else if let Some(override_assignment) = &demand.override_assignment {
        Some(CapabilityCoverage::Override {
            person: override_assignment.person,
            reason: override_assignment.reason.clone(),
        })
    } else {
        Some(CapabilityCoverage::Unfilled)
    }
}

pub fn assign_capability(
    plan: &Plan,
    task: TaskId,
    person: ResourceId,
    reason: Option<String>,
) -> Result<Command, PlanError> {
    let mut settings = plan
        .resources
        .tasks
        .get(&task)
        .cloned()
        .ok_or_else(|| invalid("Record a capability demand for this task first."))?;
    let demand = settings
        .planning
        .capability
        .as_mut()
        .ok_or_else(|| invalid("Record a capability demand for this task first."))?;
    let resource = plan
        .resources
        .pool
        .get(&person)
        .filter(|resource| {
            resource.kind == ResourceKind::Work
                && resource.planning.capacity_class == CapacityClass::Person
                && !resource.budget
        })
        .ok_or_else(|| invalid("Choose a named person."))?;
    let matched = |tags: &BTreeSet<String>| {
        tags.iter()
            .any(|tag| tag.eq_ignore_ascii_case(demand.capability.trim()))
    };
    demand.override_assignment = if matched(&resource.planning.capabilities) {
        None
    } else {
        let reason = reason
            .filter(|reason| !reason.trim().is_empty())
            .ok_or_else(|| {
                invalid("Record a reason to assign someone without the required capability.")
            })?;
        Some(CapabilityOverride { person, reason })
    };
    let placeholders: Vec<_> = settings
        .assignments
        .keys()
        .copied()
        .filter(|id| {
            plan.resources.pool.get(id).is_some_and(|resource| {
                resource.planning.capacity_class == CapacityClass::Role
                    && matched(&resource.planning.capabilities)
            })
        })
        .collect();
    for role in placeholders {
        if settings
            .planning
            .assignments
            .get(&role)
            .is_some_and(|assignment| assignment.has_postings())
        {
            return Err(invalid(
                "A matching role has posted work. Preserve its actuals and review the assignments in Resources.",
            ));
        }
        settings.assignments.remove(&role);
        settings.planning.assignments.remove(&role);
    }
    settings
        .assignments
        .entry(person)
        .or_insert(crate::AssignmentAmount::WorkUnits(
            resource.max_units.clamp(1, FULL_UNITS),
        ));
    Ok(Command::SetTaskResources { id: task, settings })
}

pub fn occupancy(
    plan: &Plan,
    schedule: &Schedule,
    resource: ResourceId,
) -> Option<Occupancy<TaskId>> {
    let definition = plan.resources.pool.get(&resource)?;
    if !definition.planning.capacity_class.reservable() {
        return None;
    }
    let (bookings, unresolved) = bookings(plan, schedule, resource);
    let conflicts = conflicts(plan, resource, &bookings);
    Some(Occupancy {
        bookings,
        conflicts,
        unresolved,
    })
}

pub fn next_available(
    plan: &Plan,
    schedule: &Schedule,
    resource: ResourceId,
    task: TaskId,
) -> Option<Vec<Span>> {
    let row = schedule.rows.get(plan.index(task)?)?;
    let reservation = *plan
        .resources
        .tasks
        .get(&task)?
        .planning
        .facility_reservations
        .get(&resource)?;
    let (bookings, _) = bookings(plan, schedule, resource);
    let others: Vec<_> = bookings
        .into_iter()
        .filter(|booking| booking.task != task)
        .collect();
    find_slot(plan, resource, row.start.datetime(), reservation, &others)
}

pub fn move_to_facility_slot(
    session: &Session,
    resource: ResourceId,
    task: TaskId,
) -> Result<Command, PlanError> {
    let plan = session.plan();
    let index = plan.index(task).ok_or(PlanError::MissingTask(task))?;
    let row = &session.schedule().rows[index];
    if row.actual_start.is_some()
        || row.percent_complete > 0
        || row.mode != crate::TaskMode::Automatic
        || plan.resources.tasks.get(&task).is_some_and(|settings| {
            settings
                .planning
                .assignments
                .values()
                .any(|assignment| assignment.has_postings())
        })
    {
        return Err(invalid(
            "Choose an unstarted automatic task for the schedule preview.",
        ));
    }
    if plan
        .task_rules
        .get(&task)
        .is_some_and(|rules| rules.constraint.is_some())
    {
        return Err(invalid(
            "The task has a date constraint. Review it in Gantt before moving the reservation.",
        ));
    }
    let start = next_available(plan, session.schedule(), resource, task)
        .and_then(|segments| segments.first().copied())
        .ok_or_else(|| invalid("No feasible facility slot was found within 366 days."))?
        .start;
    let command = Command::SetTaskRules {
        id: task,
        constraint: Some(DateConstraint {
            kind: ConstraintKind::StartNoEarlier,
            at: start,
        }),
        deadline: plan.task_rules.get(&task).and_then(|rules| rules.deadline),
    };
    let (draft, schedule) = session.preview(command.clone())?;
    let settings = draft
        .resources
        .tasks
        .get(&task)
        .ok_or_else(|| invalid("The task has no facility reservations."))?;
    for &asset in settings.planning.facility_reservations.keys() {
        let planned = occupancy(&draft, &schedule, asset)
            .ok_or_else(|| invalid("This facility is unavailable."))?;
        if planned.unresolved.contains(&task)
            || planned
                .conflicts
                .iter()
                .any(|conflict| conflict.tasks.contains(&task))
        {
            return Err(invalid(
                "The task calendar, dependencies, or another facility reservation prevents this slot.",
            ));
        }
    }
    Ok(command)
}

pub(crate) fn bookings(
    plan: &Plan,
    schedule: &Schedule,
    resource: ResourceId,
) -> (Vec<Booking<TaskId>>, BTreeSet<TaskId>) {
    let mut result = Vec::new();
    let mut unresolved = BTreeSet::new();
    for (&task, settings) in &plan.resources.tasks {
        let Some(&request) = settings.planning.facility_reservations.get(&resource) else {
            continue;
        };
        let Some(row) = plan
            .index(task)
            .and_then(|index| schedule.rows.get(index))
            .filter(|row| row.scheduled && row.active)
        else {
            unresolved.insert(task);
            continue;
        };
        let start = row.start.datetime();
        let segments = if request.contiguous {
            finish_after(start, request.length.minutes()).map(|finish| vec![Span { start, finish }])
        } else {
            find_slot::<TaskId>(plan, resource, start, request, &[])
        };
        if let Some(segments) = segments {
            result.extend(segments.into_iter().map(|span| Booking {
                task,
                span,
                units: request.units,
            }));
        } else {
            unresolved.insert(task);
        }
    }
    result.sort_by_key(|booking| (booking.span, booking.task));
    (result, unresolved)
}

pub(crate) fn conflicts<T: Clone + Ord>(
    plan: &Plan,
    resource: ResourceId,
    bookings: &[Booking<T>],
) -> Vec<Conflict<T>> {
    let mut spans: Vec<_> = bookings.iter().map(|booking| booking.span).collect();
    spans.sort_unstable();
    let mut ranges: Vec<Span> = Vec::new();
    for span in spans {
        if let Some(last) = ranges.last_mut().filter(|last| last.finish >= span.start) {
            last.finish = last.finish.max(span.finish);
        } else {
            ranges.push(span);
        }
    }
    ranges
        .into_iter()
        .flat_map(|range| windows(plan, resource, range, bookings))
        .filter(|window| window.demanded > u64::from(window.available))
        .collect()
}

pub(crate) fn find_slot<T: Clone + Ord>(
    plan: &Plan,
    resource: ResourceId,
    start: NaiveDateTime,
    request: Reservation,
    others: &[Booking<T>],
) -> Option<Vec<Span>> {
    let finish = start.checked_add_days(Days::new(SEARCH_DAYS))?;
    let periods = windows(plan, resource, Span { start, finish }, others);
    let mut segments: Vec<Span> = Vec::new();
    let mut remaining = request.length.minutes();
    for period in periods {
        if u64::from(period.available).saturating_sub(period.demanded) < u64::from(request.units) {
            if request.contiguous {
                segments.clear();
                remaining = request.length.minutes();
            }
            continue;
        }
        let usable = (period.span.finish - period.span.start).num_minutes() as u64;
        let end = finish_after(period.span.start, usable.min(remaining))?;
        if let Some(previous) = segments
            .last_mut()
            .filter(|previous| previous.finish == period.span.start)
        {
            previous.finish = end;
        } else {
            segments.push(Span {
                start: period.span.start,
                finish: end,
            });
        }
        remaining = remaining.saturating_sub(usable);
        if remaining == 0 {
            return Some(segments);
        }
    }
    None
}

fn windows<T: Clone + Ord>(
    plan: &Plan,
    resource: ResourceId,
    bounds: Span,
    bookings: &[Booking<T>],
) -> Vec<Conflict<T>> {
    let Some(asset) = plan.resources.pool.get(&resource) else {
        return Vec::new();
    };
    let mut windows: Vec<Conflict<T>> = Vec::new();
    let mut day = bounds.start.date();
    while day.and_time(NaiveTime::MIN) < bounds.finish {
        let Some(tomorrow) = day.succ_opt() else {
            break;
        };
        let start = bounds.start.max(day.and_time(NaiveTime::MIN));
        let finish = bounds.finish.min(tomorrow.and_time(NaiveTime::MIN));
        let shifts: Vec<_> = plan
            .resource_shifts(resource, day)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|shift| {
                let midnight = day.and_time(NaiveTime::MIN);
                Some(Span {
                    start: finish_after(midnight, shift.start.into())?,
                    finish: finish_after(midnight, shift.finish.into())?,
                })
            })
            .collect();
        let active: Vec<_> = bookings
            .iter()
            .filter(|booking| booking.span.start < finish && start < booking.span.finish)
            .collect();
        let boundaries: BTreeSet<_> = std::iter::once(start)
            .chain(std::iter::once(finish))
            .chain(shifts.iter().flat_map(|shift| [shift.start, shift.finish]))
            .chain(
                active
                    .iter()
                    .flat_map(|booking| [booking.span.start, booking.span.finish]),
            )
            .filter(|boundary| start <= *boundary && *boundary <= finish)
            .collect();
        let mut previous = start;
        for end in boundaries.into_iter().skip(1) {
            let available = if shifts
                .iter()
                .any(|shift| shift.start <= previous && end <= shift.finish)
            {
                asset.capacity_on(day) / FULL_UNITS
            } else {
                0
            };
            let mut demanded = 0u64;
            let mut tasks = BTreeSet::new();
            for booking in &active {
                if booking.span.start <= previous && end <= booking.span.finish {
                    demanded += u64::from(booking.units);
                    tasks.insert(booking.task.clone());
                }
            }
            if let Some(last) = windows.last_mut().filter(|last| {
                last.span.finish == previous
                    && last.available == available
                    && last.demanded == demanded
                    && last.tasks == tasks
            }) {
                last.span.finish = end;
            } else {
                windows.push(Conflict {
                    span: Span {
                        start: previous,
                        finish: end,
                    },
                    available,
                    demanded,
                    tasks,
                });
            }
            previous = end;
        }
        day = tomorrow;
    }
    windows
}

fn finish_after(start: NaiveDateTime, minutes: u64) -> Option<NaiveDateTime> {
    start.checked_add_signed(Duration::try_minutes(i64::try_from(minutes).ok()?)?)
}

fn invalid(message: impl Into<String>) -> PlanError {
    PlanError::Invalid(message.into())
}
