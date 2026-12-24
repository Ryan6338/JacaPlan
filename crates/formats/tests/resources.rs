mod support;

use chrono::NaiveDate;
use jacaplan_core::{
    AssignmentAmount, Calendar, Command, FULL_UNITS, Plan, Resource, ResourceId, ResourceKind,
    Session, TaskId, TaskResources, TaskType, WorkDuration,
};
use jacaplan_formats::{mspdi, open_native, save_native};
use std::collections::BTreeMap;

const A: ResourceId = ResourceId(1);
const B: ResourceId = ResourceId(2);
const MATERIAL: ResourceId = ResourceId(3);
const TRAVEL: ResourceId = ResourceId(4);
const FIRST: TaskId = TaskId(1);
const SECOND: TaskId = TaskId(2);
const THIRD: TaskId = TaskId(3);

fn jan(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 1, day).unwrap()
}

fn work(text: &str) -> WorkDuration {
    text.parse().unwrap()
}

fn session() -> Session {
    let mut session = Session::new(Plan::new("Workshop", jan(5))).unwrap();
    for (name, duration, predecessors) in [
        ("Fabricate", "1d", vec![]),
        ("Inspect", "1d", vec![]),
        ("Ship", "0d", vec![FIRST, SECOND]),
    ] {
        session
            .execute(Command::Add {
                after: None,
                name: name.into(),
                duration: work(duration),
                predecessors,
            })
            .unwrap();
    }
    for (name, kind, rate, fee) in [
        ("Technician A", ResourceKind::Work, 6_000, 2_000),
        ("Technician B", ResourceKind::Work, 0, 0),
        ("Panel", ResourceKind::Material, 1_200, 300),
        ("Travel", ResourceKind::Cost, 0, 0),
    ] {
        let mut resource = Resource::new(ResourceId(0), name, kind);
        resource.standard_rate = rate;
        resource.cost_per_use = fee;
        session.execute(Command::SaveResource(resource)).unwrap();
    }
    session
}

fn assign(session: &mut Session, id: TaskId, settings: TaskResources) {
    session
        .execute(Command::SetTaskResources { id, settings })
        .unwrap();
}

fn crew(assignments: impl IntoIterator<Item = (ResourceId, AssignmentAmount)>) -> TaskResources {
    TaskResources {
        assignments: assignments.into_iter().collect(),
        ..Default::default()
    }
}

#[test]
fn summary_priority_round_trips_through_native_and_project_xml() {
    let mut session = support::sample();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("priorities.jplan");
    for (id, priority, expected, count) in [(FIRST, 850, Some(850), 3), (SECOND, 200, None, 1)] {
        session
            .execute(Command::SetTaskPriority { id, priority })
            .unwrap();
        save_native(&path, session.plan()).unwrap();
        let reopened = open_native(&path).unwrap();
        assert_eq!(reopened.task_priority(0), expected);
        let xml = mspdi::export(&reopened).unwrap();
        assert_eq!(xml.matches("<Priority>850</Priority>").count(), count);
        let imported = mspdi::parse(&xml).unwrap();
        assert_eq!(imported.task_priority(0), expected);
        assert_eq!(imported.task_priority(1), Some(priority));
        assert_eq!(imported.task_priority(2), Some(850));
    }
}

#[test]
fn rates_materials_and_costs_roll_up_and_survive_native_and_xml_exchange() {
    let mut session = session();
    assign(
        &mut session,
        FIRST,
        crew([
            (A, AssignmentAmount::WorkUnits(FULL_UNITS / 2)),
            (MATERIAL, AssignmentAmount::MaterialQuantity(2_500)),
        ]),
    );
    assign(
        &mut session,
        THIRD,
        crew([(TRAVEL, AssignmentAmount::Cost(12_500))]),
    );
    let schedule = session.schedule();
    assert_eq!(schedule.resources.total_cost, 40_800);
    assert_eq!(schedule.resources.task_totals[&FIRST], (work("4h"), 28_300));
    assert_eq!(
        schedule
            .resources
            .daily_work(&schedule.resources.assignments[&A][0], jan(5)),
        work("4h")
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("resources.jplan");
    save_native(&path, session.plan()).unwrap();
    assert!(std::fs::read_to_string(&path).unwrap().contains(&format!(
        r#""version": {}"#,
        jacaplan_formats::NATIVE_VERSION
    )));
    assert_eq!(open_native(&path).unwrap(), *session.plan());
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<IsCostResource>1</IsCostResource>"));
    assert!(xml.contains("<FixedMaterial>1</FixedMaterial>"));
    let imported = mspdi::parse(&xml).unwrap();
    assert_eq!(imported, *session.plan());
    assert_eq!(
        Session::new(imported).unwrap().schedule(),
        session.schedule()
    );
    let without_digits = xml.replace("  <CurrencyDigits>2</CurrencyDigits>\n", "");
    assert_eq!(mspdi::parse(&without_digits).unwrap(), *session.plan());
    let actuals = xml.replacen(
        "<ResourceUID>1</ResourceUID>",
        "<ResourceUID>1</ResourceUID><ActualWork>PT4H0M0S</ActualWork>",
        1,
    );
    assert!(
        format!("{:#}", mspdi::parse(&actuals).unwrap_err())
            .contains("Source actual work does not match its timephased work totals")
    );
}

#[test]
fn resource_calendar_changes_dates_and_timephased_work() {
    let mut session = session();
    let mut resource = session.plan().resources.pool[&A].clone();
    resource.calendar = Some(Calendar {
        working_week: [true, false, true, true, true, false, false],
        holidays: BTreeMap::from([(jan(5), "Leave".into())]),
    });
    session.execute(Command::SaveResource(resource)).unwrap();
    assign(
        &mut session,
        FIRST,
        TaskResources {
            work: Some(work("12h")),
            ..crew([(A, AssignmentAmount::WorkUnits(FULL_UNITS))])
        },
    );
    let timing = &session.schedule().rows[0];
    assert_eq!(timing.start.date, jan(7));
    assert_eq!(
        timing.finish.datetime(),
        jan(8).and_hms_opt(12, 0, 0).unwrap()
    );
    assert!(timing.resource_delay);
    assert_eq!(session.schedule().rows[2].start, timing.finish);
    let resources = &session.schedule().resources;
    let assignment = &resources.assignments[&A][0];
    assert_eq!(resources.daily_work(assignment, jan(6)), work("0"));
    assert_eq!(resources.daily_work(assignment, jan(7)), work("8h"));
    assert_eq!(resources.daily_work(assignment, jan(8)), work("4h"));
    let xml = mspdi::export(session.plan()).unwrap();
    let imported = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(
        imported.plan().resources.pool[&A].calendar,
        session.plan().resources.pool[&A].calendar
    );
    assert_eq!(
        imported.schedule().resources.total_cost,
        resources.total_cost
    );
    assert_eq!(imported.schedule().rows, session.schedule().rows);
}

#[test]
fn effort_driven_team_changes_preserve_work_and_respect_fixed_duration() {
    let mut session = session();
    let mut settings = TaskResources {
        effort_driven: true,
        ..crew([(A, AssignmentAmount::WorkUnits(FULL_UNITS))])
    };
    assign(&mut session, FIRST, settings.clone());
    settings
        .assignments
        .insert(B, AssignmentAmount::WorkUnits(FULL_UNITS));
    assign(&mut session, FIRST, settings.clone());
    assert_eq!(session.schedule().rows[0].duration, work("4h"));
    assert_eq!(
        session.schedule().resources.task_totals[&FIRST].0,
        work("8h")
    );

    settings = session.plan().resources.tasks[&FIRST].clone();
    settings.task_type = TaskType::FixedDuration;
    assign(&mut session, FIRST, settings);
    assert_eq!(session.schedule().rows[0].duration, work("8h"));
    assert_eq!(
        session.schedule().resources.assignments[&A][0].units,
        Some(5_000)
    );
    session.execute(Command::RemoveResource(B)).unwrap();
    assert_eq!(
        session.schedule().resources.assignments[&A][0].work,
        work("8h")
    );
    assert_eq!(
        session.schedule().resources.assignments[&A][0].units,
        Some(10_000)
    );
    session.execute(Command::Undo).unwrap();
    assert_eq!(
        session.schedule().resources.assignments[&A][0].units,
        Some(5_000)
    );
}

#[test]
fn leveling_resolves_conflicts_and_recalculates_successors_transactionally() {
    let mut session = session();
    for id in [FIRST, SECOND] {
        assign(
            &mut session,
            id,
            crew([(A, AssignmentAmount::WorkUnits(FULL_UNITS))]),
        );
    }
    let before = session.schedule().clone();
    let conflict = &before.resources.overallocations[&A][0];
    assert_eq!(conflict.peak_units, 20_000);
    assert_eq!(conflict.tasks.len(), 2);
    session.execute(Command::LevelResources(true)).unwrap();
    let leveled = session.schedule();
    assert!(leveled.resources.overallocations.is_empty());
    assert_eq!(leveled.rows[1].start.date, jan(6));
    assert_eq!(leveled.rows[2].finish.date, jan(6));
    assert!(leveled.rows[1].leveling_delay);
    let xml = mspdi::export(session.plan()).unwrap();
    let imported = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(imported.plan().leveling_delay_minutes(SECOND), 1440);
    assert_eq!(imported.schedule().rows[2].finish, leveled.rows[2].finish);
    assert_eq!(imported.schedule().resources, leveled.resources);

    let original = session.plan().clone();
    let error = session
        .execute(Command::SetTaskResources {
            id: FIRST,
            settings: crew([(A, AssignmentAmount::WorkUnits(FULL_UNITS + 1))]),
        })
        .unwrap_err();
    assert!(error.to_string().contains("maximum units"));
    assert_eq!(*session.plan(), original);
    session.execute(Command::Undo).unwrap();
    assert_eq!(*session.schedule(), before);
    session.execute(Command::Redo).unwrap();
    session.execute(Command::LevelResources(false)).unwrap();
    assert_eq!(*session.schedule(), before);
}

#[test]
fn milestone_ownership_has_no_work_units_or_per_use_cost() {
    let mut session = session();
    let before = session.schedule().rows[2].start;
    let mut settings = crew([(A, AssignmentAmount::WorkUnits(FULL_UNITS))]);
    assign(&mut session, THIRD, settings.clone());
    let row = &session.schedule().resources.assignments[&A][0];
    assert_eq!(row.task, THIRD);
    assert_eq!((row.start, row.finish), (before, before));
    assert_eq!(row.units, None);
    assert!(row.work.is_zero());
    assert_eq!(row.cost, 0);
    let xml = mspdi::export(session.plan()).unwrap();
    assert_eq!(mspdi::parse(&xml).unwrap(), *session.plan());
    session
        .execute(Command::SetTaskProgress {
            id: THIRD,
            edit: jacaplan_core::TaskProgressEdit::Percent(Some(100)),
        })
        .unwrap();
    let completed = &session.schedule().resources.assignments[&A][0];
    assert!(completed.completed);
    assert_eq!(completed.actual_cost, 0);
    session.execute(Command::Undo).unwrap();
    settings.work = Some(work("1h"));
    assert!(
        session
            .execute(Command::SetTaskResources {
                id: THIRD,
                settings
            })
            .is_err()
    );
}

#[test]
fn recurring_milestones_keep_owners_without_labour() {
    use jacaplan_core::{NonworkingOccurrence, Recurrence, RecurrenceEnd, RecurrencePattern};
    let mut session = session();
    let recurrence = Recurrence {
        start: jan(5),
        every: 1,
        pattern: RecurrencePattern::Weekly {
            weekdays: [true, false, false, false, false, false, false],
        },
        end: RecurrenceEnd::Count { count: 2 },
        duration: "0d".parse().unwrap(),
        nonworking: NonworkingOccurrence::Skip,
        calendar: None,
        ignore_resource_calendars: false,
    };
    let series = session
        .execute(Command::AddRecurring {
            after: None,
            name: "Review".into(),
            recurrence,
        })
        .unwrap()
        .unwrap();
    let ids = session.plan().recurring_tasks[&series].occurrences.clone();
    let mut owner = session.plan().resources.pool[&A].clone();
    owner.calendar = Some(Calendar {
        working_week: [true, true, true, true, true, false, false],
        holidays: BTreeMap::from([(jan(5), "Leave".into())]),
    });
    session.execute(Command::SaveResource(owner)).unwrap();
    assign(
        &mut session,
        FIRST,
        crew([(A, AssignmentAmount::WorkUnits(FULL_UNITS))]),
    );
    assign(
        &mut session,
        series,
        crew([(A, AssignmentAmount::WorkUnits(FULL_UNITS))]),
    );
    session.execute(Command::LevelResources(true)).unwrap();
    assert!(session.schedule().resources.overallocations.is_empty());
    let rows = &session.schedule().resources.assignments[&A];
    assert_eq!(rows.len(), 3);
    for (date, id) in ids {
        let row = rows.iter().find(|row| row.task == id).unwrap();
        assert_eq!(row.start.date, date);
        assert_eq!(row.start, row.finish);
        assert_eq!(row.units, None);
        assert!(row.work.is_zero());
        assert_eq!(row.cost, 0);
    }
}

#[test]
fn task_deletion_keeps_assignments_consistent() {
    let mut session = session();
    assign(
        &mut session,
        SECOND,
        crew([(MATERIAL, AssignmentAmount::MaterialPerDay(2_000))]),
    );
    assert_eq!(session.schedule().resources.task_totals[&SECOND].1, 2_700);
    assert!(
        mspdi::export(session.plan())
            .unwrap_err()
            .to_string()
            .contains("Variable material")
    );
    session.execute(Command::Remove(SECOND)).unwrap();
    assert!(session.plan().resources.tasks.is_empty());
    assert!(session.schedule().resources.assignments.is_empty());
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.schedule().resources.task_totals[&SECOND].1, 2_700);
}

#[test]
fn a_duration_edit_can_restore_the_original_estimate_after_entering_work() {
    let mut session = session();
    assign(
        &mut session,
        FIRST,
        TaskResources {
            work: Some(work("16h")),
            ..crew([(A, AssignmentAmount::WorkUnits(FULL_UNITS))])
        },
    );
    assert_eq!(session.schedule().rows[0].duration, work("2d"));
    session
        .execute(Command::EditFields {
            id: FIRST,
            name: "Fabricate".into(),
            duration: Some(work("1d")),
            predecessors: vec![],
        })
        .unwrap();
    assert_eq!(session.schedule().rows[0].duration, work("1d"));
    assert_eq!(
        session.schedule().resources.task_totals[&FIRST].0,
        work("8h")
    );
}

#[test]
fn resource_graph_distinguishes_simultaneous_peaks_from_period_allocation() {
    use jacaplan_core::{CapacityPeriod, ConstraintKind, DateConstraint, ResourcePeriod};

    let mut session = session();
    let mut worker = session.plan().resources.pool[&A].clone();
    worker.planning.capacity.push(CapacityPeriod {
        from: jan(6),
        through: jan(6),
        units: FULL_UNITS / 2,
    });
    session.execute(Command::SaveResource(worker)).unwrap();
    for id in [FIRST, SECOND] {
        session
            .execute(Command::Edit {
                id,
                name: format!("Morning job {id}"),
                duration: work("4h"),
                predecessors: Vec::new(),
            })
            .unwrap();
        assign(
            &mut session,
            id,
            crew([(A, AssignmentAmount::WorkUnits(FULL_UNITS))]),
        );
    }
    let afternoon = session
        .execute(Command::Add {
            after: None,
            name: "Afternoon job".into(),
            duration: work("4h"),
            predecessors: Vec::new(),
        })
        .unwrap()
        .unwrap();
    session
        .execute(Command::SetTaskRules {
            id: afternoon,
            constraint: Some(DateConstraint {
                kind: ConstraintKind::MustStart,
                at: jan(5).and_hms_opt(13, 0, 0).unwrap(),
            }),
            deadline: None,
        })
        .unwrap();
    assign(
        &mut session,
        afternoon,
        crew([(B, AssignmentAmount::WorkUnits(FULL_UNITS))]),
    );

    let plan = session.plan();
    let schedule = &session.schedule().resources;
    let full = u64::from(FULL_UNITS);
    let person = schedule
        .resource_usage(
            plan,
            &[A].into_iter().collect(),
            jan(5)..=jan(6),
            ResourcePeriod::Day,
        )
        .unwrap();
    assert_eq!(person[0].peak_units, 2 * full);
    assert_eq!(person[0].available_units, full);
    assert_eq!(person[0].work_minutes, 480);
    assert_eq!(person[0].percent_allocation(), Some(100.0));
    assert_eq!(person[0].excess, 240 * full);
    assert_eq!(person[0].remaining_capacity, 0);
    assert_eq!(person[0].cost_cents, 52_000);
    assert_eq!(person[1].available_units, full / 2);
    assert_eq!(person[1].remaining_capacity, 240 * full);

    let team_ids = [A, B].into_iter().collect();
    let team = schedule
        .resource_usage(plan, &team_ids, jan(5)..=jan(11), ResourcePeriod::Week)
        .unwrap();
    assert_eq!((team[0].from, team[0].through), (jan(5), jan(11)));
    assert_eq!(team[0].peak_units, 2 * full);
    assert_eq!(team[0].available_units, 2 * full);
    assert_eq!(team[0].excess, 240 * full);
    assert_eq!(team[0].work_minutes, 720);
    assert_eq!(team[0].capacity, (36 + 40) * 60 * full);
    assert_eq!(team[0].remaining_capacity, (36 + 40 - 12) * 60 * full);

    let from = jan(31);
    let through = NaiveDate::from_ymd_opt(2026, 2, 2).unwrap();
    let months = schedule
        .resource_usage(plan, &team_ids, from..=through, ResourcePeriod::Month)
        .unwrap();
    assert_eq!(months.len(), 2);
    assert_eq!((months[0].from, months[0].through), (from, from));
    assert_eq!(months[0].percent_allocation(), None);
    assert_eq!(months[0].cumulative_work_minutes, 720);
    assert_eq!(months[1].capacity, 16 * 60 * full);
    assert_eq!(months[1].cumulative_cost_cents, 52_000);

    let reopened = Session::new(mspdi::parse(&mspdi::export(plan).unwrap()).unwrap()).unwrap();
    assert_eq!(
        reopened
            .schedule()
            .resources
            .resource_usage(
                reopened.plan(),
                &team_ids,
                jan(5)..=jan(11),
                ResourcePeriod::Week
            )
            .unwrap(),
        team,
    );
    session
        .execute(Command::SetTaskActive {
            id: SECOND,
            active: false,
        })
        .unwrap();
    let latest = session
        .schedule()
        .resources
        .resource_usage(
            session.plan(),
            &team_ids,
            jan(5)..=jan(5),
            ResourcePeriod::Day,
        )
        .unwrap();
    assert_eq!(latest[0].peak_units, full);
    assert_eq!(latest[0].excess, 0);
}

#[test]
fn project_xml_availability_import_preserves_gaps_and_open_periods() {
    let xml = r#"<Project xmlns="http://schemas.microsoft.com/project">
        <Name>Resource availability</Name>
        <StartDate>2026-01-05T08:00:00</StartDate>
        <Resources><Resource>
            <UID>1</UID><Name>Installer</Name><Type>1</Type><MaxUnits>1.25</MaxUnits>
            <AvailabilityPeriods>
                <AvailabilityPeriod><AvailableTo>2026-01-06T23:59:00</AvailableTo><AvailableUnits>0.5</AvailableUnits></AvailabilityPeriod>
                <AvailabilityPeriod><AvailableFrom>2026-01-09T00:00:00</AvailableFrom><AvailableUnits>1.125</AvailableUnits></AvailabilityPeriod>
            </AvailabilityPeriods>
        </Resource></Resources>
    </Project>"#;
    let plan = mspdi::parse(xml).unwrap();
    let resource = &plan.resources.pool[&A];
    assert_eq!(resource.max_units, 12_500);
    assert_eq!(resource.capacity_on(jan(6)), 5_000);
    assert_eq!(resource.capacity_on(jan(7)), 0);
    assert_eq!(resource.capacity_on(jan(8)), 0);
    assert_eq!(resource.capacity_on(jan(9)), 11_250);
    assert_eq!(resource.capacity_on(jan(10)), 11_250);
    let exported = mspdi::export(&plan).unwrap();
    assert!(exported.contains("<AvailableUnits>0.0000</AvailableUnits>"));
    assert_eq!(mspdi::parse(&exported).unwrap(), plan);

    let overlapping = xml.replace("2026-01-09T00:00:00", "2026-01-06T00:00:00");
    assert!(mspdi::parse(&overlapping).is_err());
    let intraday = xml.replace("2026-01-09T00:00:00", "2026-01-09T08:00:00");
    assert!(mspdi::parse(&intraday).is_err());
}
