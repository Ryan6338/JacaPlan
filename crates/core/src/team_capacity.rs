use std::collections::BTreeMap;

use chrono::{NaiveDateTime, NaiveTime, TimeDelta};

use crate::{
    Calendar, Plan, PlanError, ResourceId, Schedule,
    master::{ProjectId, TaskRef, for_each_load},
    planning::standard_shifts,
    server_api::{TeamBooking, TeamCapacity, TeamLoad, TeamResource},
};

pub struct TeamProject {
    pub id: String,
    pub plan: Plan,
    /// Local assignment resource IDs mapped to workspace resource IDs.
    pub bindings: BTreeMap<ResourceId, ResourceId>,
    /// A project without this permission contributes only to aggregate load.
    pub details: bool,
}

/// Checks each project's existing schedule against the team's calendar and capacity.
pub fn calculate_team_capacity(
    resources: Vec<TeamResource>,
    projects: Vec<TeamProject>,
) -> Result<Vec<TeamCapacity>, PlanError> {
    let mut usages: BTreeMap<_, _> = resources
        .into_iter()
        .map(|resource| {
            (
                resource.resource.id,
                TeamCapacity {
                    resource,
                    bookings: Vec::new(),
                    load: Vec::new(),
                    overallocations: Vec::new(),
                    unresolved_reservations: 0,
                },
            )
        })
        .collect();
    let mut events = BTreeMap::<ResourceId, BTreeMap<NaiveDateTime, Vec<(TaskRef, i64)>>>::new();
    for (index, project) in projects.into_iter().enumerate() {
        let bindings: Vec<_> = project
            .bindings
            .into_iter()
            .filter(|(local, shared)| {
                project
                    .plan
                    .resources
                    .pool
                    .get(local)
                    .zip(usages.get(shared))
                    .is_some_and(|(alias, usage)| {
                        alias.kind == usage.resource.resource.kind
                            && alias.planning.capacity_class.reservable()
                                == usage.resource.resource.planning.capacity_class.reservable()
                    })
            })
            .collect();
        if bindings.is_empty() {
            continue;
        }

        let project_id = ProjectId(u32::try_from(index + 1).map_err(|_| {
            PlanError::Invalid("Too many projects have assignments in the team pool.".into())
        })?);
        let schedule = Schedule::calculate_for_master(&project.plan, project.plan.tasks.len())?;
        let task_names = project.details.then(|| {
            project
                .plan
                .tasks
                .iter()
                .map(|task| (task.id, task.name.as_str()))
                .collect::<BTreeMap<_, _>>()
        });
        for (local, shared) in bindings {
            if let Some(usage) = usages.get_mut(&shared)
                && usage.resource.resource.planning.capacity_class.reservable()
            {
                let (slots, unresolved) =
                    crate::facilities::bookings(&project.plan, &schedule, local);
                usage.unresolved_reservations = usage
                    .unresolved_reservations
                    .saturating_add(u32::try_from(unresolved.len()).unwrap_or(u32::MAX));
                let distribution = events.entry(shared).or_default();
                for booking in slots {
                    let task = TaskRef {
                        project: project_id.into(),
                        task: booking.task,
                    };
                    let units = i64::from(booking.units) * i64::from(crate::FULL_UNITS);
                    distribution
                        .entry(booking.span.start)
                        .or_default()
                        .push((task.clone(), units));
                    distribution
                        .entry(booking.span.finish)
                        .or_default()
                        .push((task, -units));
                    if let Some(task_names) = &task_names {
                        let minutes = (booking.span.finish - booking.span.start).num_minutes();
                        usage.bookings.push(TeamBooking {
                            project: Some(project.id.clone()),
                            project_name: Some(project.plan.name.clone()),
                            task: Some(booking.task),
                            task_name: task_names.get(&booking.task).map(|name| (*name).to_owned()),
                            start: booking.span.start,
                            finish: booking.span.finish,
                            work: crate::WorkDuration::ZERO,
                            occupied: u64::try_from(minutes)
                                .ok()
                                .map(crate::WorkDuration::from_minutes),
                        });
                    }
                }
                continue;
            }
            if let Some(points) = schedule.resources.allocation_events.get(&local) {
                let resource = events.entry(shared).or_default();
                for &(at, task, change) in points {
                    resource.entry(at.datetime()).or_default().push((
                        TaskRef {
                            project: project_id.into(),
                            task,
                        },
                        change,
                    ));
                }
            }
            if let Some((rows, names)) = schedule
                .resources
                .assignments
                .get(&local)
                .zip(task_names.as_ref())
            {
                usages
                    .get_mut(&shared)
                    .unwrap()
                    .bookings
                    .extend(rows.iter().map(|row| TeamBooking {
                        project: Some(project.id.clone()),
                        project_name: Some(project.plan.name.clone()),
                        task: Some(row.task),
                        task_name: names.get(&row.task).map(|name| (*name).to_owned()),
                        start: row.start.datetime(),
                        finish: row.finish.datetime(),
                        work: row.work,
                        occupied: None,
                    }));
            }
        }
    }

    let default_calendar = Calendar::default();
    Ok(usages
        .into_values()
        .map(|mut usage| {
            usage.bookings.sort_by_key(|booking| booking.start);
            if let Some(events) = events.remove(&usage.resource.resource.id) {
                for_each_load(
                    events,
                    |at, finish| capacity_until(&usage.resource, &default_calendar, at, finish),
                    |start, finish, units, capacity, _| {
                        if let Some(previous) = usage.load.last_mut().filter(|previous| {
                            previous.finish == start
                                && previous.units == units
                                && previous.capacity == capacity
                        }) {
                            previous.finish = finish;
                        } else {
                            usage.load.push(TeamLoad {
                                start,
                                finish,
                                units,
                                capacity,
                            });
                        }
                    },
                );
                usage.overallocations = usage
                    .load
                    .iter()
                    .filter(|span| span.units > u64::from(span.capacity))
                    .cloned()
                    .collect();
            }
            usage
        })
        .collect())
}

fn capacity_until(
    entry: &TeamResource,
    default_calendar: &Calendar,
    at: NaiveDateTime,
    finish: NaiveDateTime,
) -> (NaiveDateTime, u32) {
    let date = at.date();
    let day = date.and_time(NaiveTime::MIN);
    let resource = &entry.resource;
    let usual = standard_shifts();
    let shifts = resource
        .planning
        .calendar
        .shifts(date)
        .or_else(|| entry.calendar.as_ref()?.shifts(date))
        .unwrap_or_else(|| {
            if resource
                .calendar
                .as_ref()
                .unwrap_or(default_calendar)
                .is_working(date)
            {
                &usual
            } else {
                &[]
            }
        });
    for shift in shifts {
        let close = day + TimeDelta::minutes(i64::from(shift.finish));
        if at < close {
            let open = day + TimeDelta::minutes(i64::from(shift.start));
            if at < open {
                return (finish.min(open), 0);
            }
            return (finish.min(close), resource.capacity_on(date));
        }
    }
    let through = if resource.planning.capacity_class.reservable() {
        date.succ_opt().map_or(finish, |tomorrow| {
            finish.min(tomorrow.and_time(NaiveTime::MIN))
        })
    } else {
        finish
    };
    (through, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        AssignmentAmount, CapacityPeriod, Command, FULL_UNITS, Resource, ResourceKind, Session,
        Shift, TaskResources, WorkDuration, WorkingCalendar,
    };
    use chrono::NaiveDate;

    const ENGINEER: ResourceId = ResourceId(7);

    #[test]
    fn a_private_booking_at_capacity_shows_anonymous_load() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let usage =
            calculate_team_capacity(vec![engineer()], vec![project("Private rig", day, false)])
                .unwrap()
                .pop()
                .unwrap();
        assert!(usage.bookings.is_empty());
        assert!(usage.overallocations.is_empty());
        assert!(!usage.load.is_empty());
        assert!(usage.load.iter().all(|span| {
            span.start.date() == day
                && span.units == u64::from(FULL_UNITS)
                && span.capacity == FULL_UNITS
        }));
    }

    #[test]
    fn an_unreadable_projects_booking_counts_without_exposing_its_details() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let usage = calculate_team_capacity(
            vec![engineer()],
            vec![
                project("Navigation prototype", day, true),
                project("Restricted rig", day, false),
            ],
        )
        .unwrap()
        .pop()
        .unwrap();
        assert_eq!(usage.bookings.len(), 1);
        assert_eq!(
            usage.bookings[0].project.as_deref(),
            Some("Navigation prototype")
        );
        assert_eq!(usage.overallocations.len(), 2);
        assert!(usage.overallocations.iter().all(|conflict| {
            conflict.units == u64::from(FULL_UNITS) * 2 && conflict.capacity == FULL_UNITS
        }));
    }

    #[test]
    fn central_shifts_and_dated_capacity_flag_bookings_at_their_original_dates() {
        let day = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let mut engineer = engineer();
        let mut calendar = WorkingCalendar::default();
        calendar.week[0] = Some(vec![
            Shift {
                start: 9 * 60,
                finish: 12 * 60,
            },
            Shift {
                start: 13 * 60,
                finish: 17 * 60,
            },
        ]);
        engineer.calendar = Some(calendar);
        engineer.resource.planning.capacity.push(CapacityPeriod {
            from: day,
            through: day,
            units: FULL_UNITS / 2,
        });
        let usage = calculate_team_capacity(
            vec![engineer],
            vec![project("Navigation prototype", day, true)],
        )
        .unwrap()
        .pop()
        .unwrap();
        let at = |hour| day.and_hms_opt(hour, 0, 0).unwrap();
        assert_eq!(usage.bookings[0].start, at(8));
        assert_eq!(usage.bookings[0].finish, at(17));
        assert_eq!(
            usage
                .overallocations
                .iter()
                .map(|conflict| (conflict.start, conflict.finish, conflict.capacity))
                .collect::<Vec<_>>(),
            [
                (at(8), at(9), 0),
                (at(9), at(12), 5_000),
                (at(13), at(17), 5_000)
            ]
        );
    }

    fn engineer() -> TeamResource {
        TeamResource {
            revision: 0,
            resource: Resource::new(ENGINEER, "Casey", ResourceKind::Work),
            member: None,
            active: true,
            calendar: None,
        }
    }

    fn project(name: &str, start: NaiveDate, details: bool) -> TeamProject {
        let mut session = Session::new(Plan::new(name, start)).unwrap();
        let task = session
            .execute(Command::AddLinked {
                name: "Integrate controller".into(),
                duration: WorkDuration::DAY.into(),
                predecessors: Vec::new(),
                after: None,
            })
            .unwrap()
            .unwrap();
        let local = session.next_resource_id();
        session
            .execute(Command::SaveResource(Resource::new(
                ResourceId(0),
                "Casey",
                ResourceKind::Work,
            )))
            .unwrap();
        session
            .execute(Command::SetTaskResources {
                id: task,
                settings: TaskResources {
                    assignments: BTreeMap::from([(local, AssignmentAmount::WorkUnits(FULL_UNITS))]),
                    ..TaskResources::default()
                },
            })
            .unwrap();
        TeamProject {
            id: name.into(),
            plan: session.plan().clone(),
            bindings: BTreeMap::from([(local, ENGINEER)]),
            details,
        }
    }
}
