use chrono::NaiveDate;

use crate::{
    AssignmentAmount, CapacityPeriod, Dependency, Resource, Shift, TaskResources, WorkingCalendar,
    master::{PoolScope, PoolSharing, ProjectId, Subproject, calculate},
    server_api::TeamResource,
    team_capacity::{TeamProject, calculate_team_capacity},
};

use super::*;

#[test]
fn uninterrupted_asset_slot_moves_past_calibration_and_keeps_labour_separate() {
    let (mut session, chamber, test) = project("Environmental pilot");
    let setup = session
        .execute(Command::Add {
            after: None,
            name: "RF setup".into(),
            duration: "3h".parse().unwrap(),
            predecessors: Vec::new(),
        })
        .unwrap()
        .unwrap();
    let mut role = Resource::new(ResourceId(0), "RF role", ResourceKind::Work);
    role.planning.capacity_class = CapacityClass::Role;
    role.planning.capabilities.insert("rf".into());
    let role = add_resource(&mut session, role);
    let mut engineer = Resource::new(ResourceId(0), "Technician", ResourceKind::Work);
    engineer.planning.capabilities.insert("rf".into());
    let engineer = add_resource(&mut session, engineer);
    let mut settings = TaskResources::default();
    settings.planning.capability = Some(CapabilityDemand {
        capability: "RF".into(),
        override_assignment: None,
    });
    settings
        .assignments
        .insert(role, AssignmentAmount::WorkUnits(FULL_UNITS));
    session
        .execute(Command::SetTaskResources {
            id: setup,
            settings,
        })
        .unwrap();
    assert_eq!(
        capability_coverage(session.plan(), setup),
        Some(CapabilityCoverage::Unfilled)
    );
    session
        .execute(assign_capability(session.plan(), setup, engineer, None).unwrap())
        .unwrap();
    assert_eq!(
        capability_coverage(session.plan(), setup),
        Some(CapabilityCoverage::Assigned {
            people: vec![engineer]
        })
    );
    assert!(
        !session.plan().resources.tasks[&setup]
            .assignments
            .contains_key(&role)
    );
    let labour = session.schedule().resources.task_totals[&setup].0;
    assert_eq!(labour.minutes(), 180);

    let starting = occupancy(session.plan(), session.schedule(), chamber).unwrap();
    assert_eq!(starting.bookings.len(), 1);
    assert_eq!(
        (starting.bookings[0].span.finish - starting.bookings[0].span.start).num_hours(),
        48
    );
    assert!(starting.conflicts.is_empty());
    assert!(
        !session
            .schedule()
            .resources
            .assignments
            .contains_key(&chamber)
    );
    let outage = day(9);
    let mut definition = session.plan().resources.pool[&chamber].clone();
    definition.planning.capacity = vec![CapacityPeriod {
        from: outage,
        through: outage,
        units: 0,
    }];
    session.execute(Command::SaveResource(definition)).unwrap();
    let conflict = occupancy(session.plan(), session.schedule(), chamber).unwrap();
    assert!(
        conflict
            .conflicts
            .iter()
            .any(|conflict| conflict.available == 0 && conflict.tasks.contains(&test))
    );
    let next = next_available(session.plan(), session.schedule(), chamber, test).unwrap();
    assert_eq!(next.len(), 1);
    assert!(next[0].start.date() > outage);
    let before = session.plan().clone();
    let command = move_to_facility_slot(&session, chamber, test).unwrap();
    let (proposed, schedule) = session.preview(command.clone()).unwrap();
    assert_eq!(session.plan(), &before);
    assert!(
        occupancy(&proposed, &schedule, chamber)
            .unwrap()
            .conflicts
            .is_empty()
    );
    assert_eq!(schedule.resources.task_totals[&setup].0, labour);
    session.execute(command).unwrap();
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &before);
}

#[test]
fn two_projects_share_facility_occupancy_without_leaking_a_private_booking() {
    let (first, chamber, _) = project("Public test");
    let (second, _, _) = project("Restricted test");
    let shared = first.plan().clone();
    let source = |session: &Session, asset| Subproject {
        plan: session.plan().clone(),
        pool: Some(PoolScope::Root),
        sharing: PoolSharing {
            bindings: [(chamber, asset)].into(),
            ..Default::default()
        },
    };
    let pooled = |a, b, pool: &Plan| {
        calculate(
            [(ProjectId(1).into(), a), (ProjectId(2).into(), b)].into(),
            &[],
            &[(PoolScope::Root, pool)].into(),
        )
        .unwrap()
    };
    let master = pooled(source(&first, chamber), source(&second, chamber), &shared);
    assert!(master.shared_resources.is_empty());
    let shared_facility = &master.shared_facilities[0].occupancy;
    assert_eq!(shared_facility.conflicts.len(), 1);
    assert_eq!(shared_facility.conflicts[0].tasks.len(), 2);
    let first_conflict = shared_facility.conflicts[0].tasks.first().unwrap();
    let slot = master
        .next_shared_facility_slot(&master.shared_facilities[0], first_conflict)
        .unwrap();
    assert!(slot[0].start >= shared_facility.conflicts[0].span.finish);

    let second_chamber = ResourceId(chamber.0 + 1);
    let mut separate = shared.clone();
    let mut equipment = separate.resources.pool[&chamber].clone();
    equipment.id = second_chamber;
    equipment.name = "Chamber two".into();
    separate.resources.pool.insert(second_chamber, equipment);
    separate.resources.next_id = second_chamber.0 + 1;
    let master = pooled(
        source(&first, chamber),
        source(&second, second_chamber),
        &separate,
    );
    assert!(
        master
            .shared_facilities
            .iter()
            .all(|facility| facility.occupancy.conflicts.is_empty())
    );

    let team_asset = TeamResource {
        resource: shared.resources.pool[&chamber].clone(),
        revision: 0,
        member: None,
        active: true,
        calendar: None,
    };
    let sources = [(&first, true, "public"), (&second, false, "hidden")]
        .into_iter()
        .map(|(session, details, id)| TeamProject {
            id: id.into(),
            plan: session.plan().clone(),
            bindings: [(chamber, chamber)].into(),
            details,
        })
        .collect();
    let mut capacities = calculate_team_capacity(vec![team_asset], sources).unwrap();
    let team = capacities.remove(0);
    assert_eq!(team.overallocations.len(), 1);
    assert_eq!(team.bookings.len(), 1);
    assert_eq!(
        team.bookings[0].project_name.as_deref(),
        Some("Public test")
    );
    assert!(team.bookings[0].work.is_zero());
    assert_eq!(team.bookings[0].occupied.unwrap().minutes(), 48 * 60);
}

fn project(name: &str) -> (Session, ResourceId, TaskId) {
    // Original synthetic test facility operating continuously unless calibration blocks it.
    let mut session = Session::new(Plan::new(name, day(8))).unwrap();
    let mut asset = Resource::new(ResourceId(0), "Environmental chamber", ResourceKind::Work);
    asset.planning.capacity_class = CapacityClass::Facility;
    asset.planning.calendar = WorkingCalendar {
        week: std::array::from_fn(|_| {
            Some(vec![Shift {
                start: 0,
                finish: 1440,
            }])
        }),
        exceptions: Vec::new(),
    };
    let chamber = add_resource(&mut session, asset);
    let task = session
        .execute(Command::AddLinked {
            after: None,
            name: "48-hour soak".into(),
            duration: "2ed".parse().unwrap(),
            predecessors: Vec::<Dependency>::new(),
        })
        .unwrap()
        .unwrap();
    let mut settings = TaskResources::default();
    settings.planning.facility_reservations.insert(
        chamber,
        Reservation {
            units: 1,
            length: WorkDuration::from_minutes(48 * 60),
            contiguous: true,
        },
    );
    session
        .execute(Command::SetTaskResources { id: task, settings })
        .unwrap();
    (session, chamber, task)
}

fn add_resource(session: &mut Session, resource: Resource) -> ResourceId {
    session.execute(Command::SaveResource(resource)).unwrap();
    *session.plan().resources.pool.keys().next_back().unwrap()
}

fn day(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 6, day).unwrap()
}
