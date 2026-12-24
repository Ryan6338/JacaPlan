#[path = "planning/baselines.rs"]
mod baselines;

mod support;

use chrono::{NaiveDate, Timelike};
use jacaplan_core::{
    Accrual, ActualWork, AssignmentAmount, AssignmentProgress, CalendarException, CapacityPeriod,
    Command, FULL_UNITS, LevelOptions, LevelScope, Plan, RateTable, Rates, Repeat, RepeatUnit,
    Resource, ResourceId, ResourceKind, Session, Shift, TaskId, TaskResources, TaskType,
    WorkDuration, WorkingCalendar,
};
use jacaplan_formats::{mspdi, open_native, save_native};
use std::collections::{BTreeMap, BTreeSet};

const A: ResourceId = ResourceId(1);
const B: ResourceId = ResourceId(2);
const FIRST: TaskId = TaskId(1);
const SECOND: TaskId = TaskId(2);
const THIRD: TaskId = TaskId(3);

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 1, day).unwrap()
}
fn at(day: u32, hour: u32) -> chrono::NaiveDateTime {
    date(day).and_hms_opt(hour, 0, 0).unwrap()
}
fn work(value: &str) -> WorkDuration {
    value.parse().unwrap()
}

fn session() -> Session {
    let mut session = Session::new(Plan::new("Plant upgrade", date(5))).unwrap();
    for name in ["Machinist", "Electrician"] {
        session
            .execute(Command::SaveResource(Resource::new(
                ResourceId(0),
                name,
                ResourceKind::Work,
            )))
            .unwrap();
    }
    session
}

fn add(session: &mut Session, name: &str, hours: &str, predecessors: &[TaskId]) {
    session
        .execute(Command::Add {
            after: None,
            name: name.into(),
            duration: work(hours),
            predecessors: predecessors.to_vec(),
        })
        .unwrap();
}

fn assign(session: &mut Session, id: TaskId, settings: TaskResources) {
    session
        .execute(Command::SetTaskResources { id, settings })
        .unwrap();
}

fn crew(ids: &[ResourceId]) -> TaskResources {
    TaskResources {
        assignments: ids
            .iter()
            .map(|&id| (id, AssignmentAmount::WorkUnits(FULL_UNITS)))
            .collect(),
        ..TaskResources::default()
    }
}

#[test]
fn bulk_handoff_keeps_history_and_leaves_unselected_or_ineligible_assignments() {
    let mut session = session();
    for (name, duration) in [
        ("Partly complete", "8h"),
        ("Future", "4h"),
        ("Both resources", "2h"),
    ] {
        add(&mut session, name, duration, &[]);
    }
    let mut tracked = crew(&[A]);
    tracked
        .planning
        .assignments
        .entry(A)
        .or_default()
        .actual
        .insert(
            date(5),
            ActualWork {
                regular: work("2h"),
                overtime: work("1h"),
            },
        );
    tracked.planning.assignments.entry(A).or_default().remaining = Some(work("5h"));
    assign(&mut session, FIRST, tracked);
    assign(&mut session, SECOND, crew(&[A]));
    assign(&mut session, THIRD, crew(&[A, B]));
    assert!(
        session
            .team_replacement_issue(THIRD, A, B)
            .unwrap()
            .contains("already assigned")
    );
    let before = session.plan().clone();
    let command = Command::ReplaceTeamResource {
        tasks: BTreeSet::from([FIRST, SECOND]),
        from: A,
        to: B,
    };
    assert!(session.preview(command.clone()).is_ok());
    assert_eq!(session.plan(), &before);
    session.execute(command).unwrap();
    let current = session.plan();
    assert_eq!(
        current.resources.tasks[&FIRST].planning.assignments[&A].actual,
        before.resources.tasks[&FIRST].planning.assignments[&A].actual
    );
    assert_eq!(
        current.resources.tasks[&FIRST].planning.assignments[&A].remaining,
        Some(WorkDuration::ZERO)
    );
    assert_eq!(
        current.resources.tasks[&FIRST].planning.assignments[&B].remaining,
        Some(work("5h"))
    );
    assert!(
        !current.resources.tasks[&SECOND]
            .assignments
            .contains_key(&A)
    );
    assert_eq!(
        current.resources.tasks[&THIRD],
        before.resources.tasks[&THIRD]
    );
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &before);
}

#[test]
fn hourly_usage_keeps_scheduled_work_and_uses_the_rate_at_the_exact_hour() {
    let mut session = session();
    add(&mut session, "Scheduled work", "2d", &[]);
    let mut resource = session.plan().resources.pool[&A].clone();
    resource.planning.rates.insert(
        RateTable::A,
        BTreeMap::from([
            (
                at(5, 0),
                Rates {
                    standard: 6_000,
                    ..Default::default()
                },
            ),
            (
                at(6, 13),
                Rates {
                    standard: 12_000,
                    ..Default::default()
                },
            ),
        ]),
    );
    session.execute(Command::SaveResource(resource)).unwrap();
    let mut settings = crew(&[A]);
    settings
        .planning
        .assignments
        .entry(A)
        .or_default()
        .actual
        .insert(
            date(5),
            ActualWork {
                regular: work("1h"),
                overtime: WorkDuration::ZERO,
            },
        );
    assign(&mut session, FIRST, settings);
    let before = session.plan().clone();
    let period = |hour, value| Command::SetAssignmentHourActual {
        task: FIRST,
        resource: A,
        hour: at(6, hour),
        overtime: false,
        work: work(value),
    };
    assert!(
        session
            .preview(period(12, "30m"))
            .unwrap_err()
            .to_string()
            .contains("no working time")
    );
    session.execute(period(13, "30m")).unwrap();
    let progress = &session.plan().resources.tasks[&FIRST].planning.assignments[&A];
    assert_eq!(progress.undated_time_of_day(date(5)).regular, work("1h"));
    assert!(progress.undated_time_of_day(date(6)).regular.is_zero());
    let timing = &session.schedule().resources.assignments[&A][0];
    assert_eq!(timing.actual_work, work("90m"));
    assert_eq!(timing.actual_cost, 12_000);
    assert_eq!(timing.actual_hours[&at(6, 13)].regular, work("30m"));
    assert_eq!(timing.actual_stop.unwrap().datetime(), at(6, 14));
    let hour = timing.remaining_work_segments[0].0.datetime();
    let hour = hour.date().and_hms_opt(hour.time().hour(), 0, 0).unwrap();
    session
        .execute(Command::SetAssignmentHourWork {
            task: FIRST,
            resource: Some(A),
            hour,
            work: work("15m"),
        })
        .unwrap();
    assert_eq!(
        session.schedule().resources.assignments[&A][0]
            .planned_regular_between(hour, hour + chrono::TimeDelta::hours(1)),
        work("15m")
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hourly.jplan");
    save_native(&path, session.plan()).unwrap();
    assert_eq!(open_native(&path).unwrap(), *session.plan());
    assert!(
        mspdi::export(session.plan())
            .unwrap_err()
            .to_string()
            .contains("hourly actuals")
    );
    session.execute(Command::Undo).unwrap();
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &before);
}

#[test]
fn usage_workbook_contains_numeric_period_totals_and_removed_baseline_assignments() {
    use calamine::{DataType, Reader};

    let mut session = session();
    for (name, duration) in [("Plant refurbishment", "12h"), ("Forecast-only crew", "2h")] {
        add(&mut session, name, duration, &[]);
    }
    let mut resource = session.plan().resources.pool[&A].clone();
    resource.planning.rates.insert(
        RateTable::A,
        BTreeMap::from([
            (
                at(5, 0),
                Rates {
                    standard: 6_000,
                    overtime: 9_000,
                    ..Default::default()
                },
            ),
            (
                at(6, 0),
                Rates {
                    standard: 12_000,
                    overtime: 18_000,
                    ..Default::default()
                },
            ),
        ]),
    );
    session.execute(Command::SaveResource(resource)).unwrap();
    let mut settings = crew(&[A]);
    let progress = settings.planning.assignments.entry(A).or_default();
    progress.actual.insert(
        date(5),
        ActualWork {
            regular: work("2h"),
            overtime: work("1h"),
        },
    );
    progress.remaining = Some(work("9h"));
    assign(&mut session, FIRST, settings);
    assign(&mut session, SECOND, crew(&[B]));
    session.execute(Command::CaptureBaseline(date(5))).unwrap();
    assign(&mut session, SECOND, crew(&[]));
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("timephased.xlsx");
    jacaplan_formats::usage_workbook::save(&path, session.plan(), session.schedule()).unwrap();
    let mut workbook = calamine::open_workbook_auto(&path).unwrap();
    let sheet = workbook.worksheet_range("Usage").unwrap();
    let rows: Vec<_> = sheet.rows().skip(1).collect();
    let groups: Vec<_> = rows
        .iter()
        .filter(|row| row[0].as_string().as_deref() == Some("Current assignment"))
        .collect();
    let total = |index: usize| {
        groups
            .iter()
            .map(|row| row[index].as_f64().unwrap_or(0.0))
            .sum::<f64>()
    };
    let timing = &session.schedule().resources.assignments[&A][0];
    assert_eq!(total(12), timing.work.minutes() as f64);
    assert_eq!(total(13), timing.actual_work.minutes() as f64);
    assert_eq!(total(14), timing.remaining_work.minutes() as f64);
    assert_eq!(total(15), timing.overtime_work.minutes() as f64);
    assert_eq!(total(16), timing.cost as f64);
    assert_eq!(total(17), timing.actual_cost as f64);
    assert!(groups.iter().any(|row| row[10].as_date() == Some(date(5))));
    assert!(rows.iter().any(
        |row| row[0].as_string().as_deref() == Some("Baseline assignment")
            && row[1].as_f64() == Some(2.0)
            && row[4].as_f64() == Some(2.0)
            && row[6].as_f64() == Some(0.0)
    ));
}

fn edit_settings(session: &mut Session, id: TaskId, change: impl FnOnce(&mut TaskResources)) {
    let mut settings = session
        .plan()
        .resources
        .tasks
        .get(&id)
        .cloned()
        .unwrap_or_default();
    change(&mut settings);
    assign(session, id, settings);
}

fn shift(from: u16, to: u16) -> Shift {
    Shift {
        start: from * 60,
        finish: to * 60,
    }
}

#[test]
fn project_fixed_cost_default_applies_only_to_new_tasks_and_survives_xml() {
    let mut session = session();
    add(&mut session, "Existing", "1h", &[]);
    session
        .execute(Command::SetDefaultFixedCostAccrual(Accrual::Start))
        .unwrap();
    add(&mut session, "New", "1h", &[]);
    assert_eq!(session.plan().fixed_cost(FIRST).accrual, Accrual::Prorated);
    assert_eq!(session.plan().fixed_cost(SECOND).accrual, Accrual::Start);
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<DefaultFixedCostAccrual>1</DefaultFixedCostAccrual>"));
    let plan = mspdi::parse(&xml).unwrap();
    assert_eq!(plan.resources.default_fixed_cost_accrual, Accrual::Start);
    assert_eq!(plan.fixed_cost(FIRST).accrual, Accrual::Prorated);
    assert_eq!(plan.fixed_cost(SECOND).accrual, Accrual::Start);
}

#[test]
fn manual_actual_costs_preserve_work_and_round_trip_in_native_and_project_xml() {
    use jacaplan_core::{AssignmentActualCosts, EarnedValueReport};

    let mut session = session();
    let mut worker = session.plan().resources.pool[&A].clone();
    worker.standard_rate = 10_000;
    session.execute(Command::SaveResource(worker)).unwrap();
    add(&mut session, "Installation", "16h", &[]);
    assign(&mut session, FIRST, crew(&[A]));
    session.execute(Command::CaptureBaseline(date(5))).unwrap();
    edit_settings(&mut session, FIRST, |settings| {
        settings.planning.assignments.insert(
            A,
            AssignmentProgress {
                actual: [date(5), date(6)]
                    .into_iter()
                    .map(|date| {
                        (
                            date,
                            ActualWork {
                                regular: work("4h"),
                                overtime: WorkDuration::ZERO,
                            },
                        )
                    })
                    .collect(),
                remaining: Some(work("8h")),
                ..Default::default()
            },
        );
    });
    let before = session.schedule().resources.assignments[&A][0].clone();
    assert_eq!(before.actual_cost, 80_000);
    let read = |session: &Session| {
        session.plan().resources.tasks[&FIRST].planning.assignments[&A]
            .actual_costs
            .clone()
    };
    let set = |session: &mut Session, costs| {
        session.execute(Command::SetAssignmentActualCosts {
            task: FIRST,
            resource: A,
            costs: Some(costs),
        })
    };
    let report = |session: &Session, day| {
        EarnedValueReport::calculate(session.plan(), session.schedule(), date(day), 0).project
    };
    let mut costs = AssignmentActualCosts {
        by_date: BTreeMap::from([(date(5), 12_345), (date(6), 23_456)]),
        undated: 0,
        overtime: 1_234,
    };
    assert!(set(&mut session, costs.clone()).is_err());
    session
        .execute(Command::SetManualActualCosts(true))
        .unwrap();
    assert_eq!(
        read(&session).unwrap().by_date,
        BTreeMap::from([(date(5), 40_000), (date(6), 40_000)])
    );
    set(&mut session, costs.clone()).unwrap();
    let row = &session.schedule().resources.assignments[&A][0];
    assert_eq!(row.actual_work, before.actual_work);
    assert_eq!(row.remaining_work_segments, before.remaining_work_segments);
    assert_eq!(row.actual_cost, 35_801);
    assert_eq!(row.actual_overtime_cost, 1_234);
    assert_eq!(row.cost, 115_801);
    assert_eq!(report(&session, 5).actual, Some(12_345));
    assert_eq!(report(&session, 6).actual, Some(35_801));

    let mut invalid = costs.clone();
    invalid.overtime = 100_000;
    assert!(set(&mut session, invalid).is_err());
    assert_eq!(read(&session), Some(costs.clone()));

    session
        .execute(Command::SetManualActualCosts(false))
        .unwrap();
    assert_eq!(report(&session, 6).actual, Some(80_000));
    let xml = mspdi::export(session.plan()).unwrap();
    let dormant = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(read(&dormant), Some(costs.clone()));
    session
        .execute(Command::SetManualActualCosts(true))
        .unwrap();
    assert_eq!(report(&session, 6).actual, Some(35_801));

    costs.undated = 299;
    set(&mut session, costs.clone()).unwrap();
    assert_eq!(session.schedule().resources.actual_cost, 36_100);
    assert_eq!(report(&session, 6).actual, None);
    assert_eq!(report(&session, 6).cost_variance, None);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("manual-costs.jplan");
    save_native(&path, session.plan()).unwrap();
    assert_eq!(&open_native(&path).unwrap(), session.plan());
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<EditableActualCosts>1</EditableActualCosts>"));
    assert!(xml.contains("<ActualOvertimeCost>1234</ActualOvertimeCost>"));
    assert_eq!(xml.matches("<Type>6</Type>").count(), 2);
    let imported = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(read(&imported), Some(costs));
    assert_eq!(imported.schedule().resources.actual_cost, 36_100);
    assert_eq!(report(&imported, 6), report(&session, 6));
    assert!(mspdi::parse(&xml.replace("<Value>12345</Value>", "<Value>12346</Value>")).is_err());

    let parsed = roxmltree::Document::parse(&xml).unwrap();
    let periods = parsed
        .descendants()
        .filter(|row| {
            row.has_tag_name("TimephasedData")
                && row
                    .children()
                    .any(|field| field.has_tag_name("Type") && field.text() == Some("6"))
        })
        .map(|row| row.range())
        .collect::<Vec<_>>();
    let mut grouped = xml.clone();
    let period = grouped[periods[0].clone()]
        .replace("2026-01-06T00:00:00", "2026-01-07T00:00:00")
        .replace("<Value>12345</Value>", "<Value>35801</Value>");
    grouped.replace_range(periods[0].start..periods[1].end, &period);
    let grouped = Session::new(mspdi::parse(&grouped).unwrap()).unwrap();
    let dated = read(&grouped).unwrap().by_date;
    assert_eq!(
        dated.keys().copied().collect::<Vec<_>>(),
        [date(5), date(6)]
    );
    assert_eq!(dated.values().sum::<u64>(), 35_801);
    assert!(dated[&date(5)].abs_diff(dated[&date(6)]) <= 1);
}

#[test]
fn manually_posted_cost_resource_expenses_keep_a_separate_remaining_estimate() {
    use jacaplan_core::{AssignmentActualCosts, TaskProgressEdit};

    let mut session = session();
    let cost = ResourceId(3);
    session
        .execute(Command::SaveResource(Resource::new(
            ResourceId(0),
            "Permit fee",
            ResourceKind::Cost,
        )))
        .unwrap();
    add(&mut session, "Permit", "8h", &[]);
    edit_settings(&mut session, FIRST, |settings| {
        settings
            .assignments
            .insert(cost, AssignmentAmount::Cost(70_000));
    });
    session
        .execute(Command::SetManualActualCosts(true))
        .unwrap();
    let posted = AssignmentActualCosts {
        undated: 12_345,
        ..Default::default()
    };
    session
        .execute(Command::SetAssignmentActualCosts {
            task: FIRST,
            resource: cost,
            costs: Some(posted.clone()),
        })
        .unwrap();
    assert!(session.execute(Command::RemoveResource(cost)).is_err());
    assert_eq!(
        session.schedule().resources.assignments[&cost][0].cost,
        82_345
    );
    for complete in [false, true] {
        if complete {
            session
                .execute(Command::SetTaskProgress {
                    id: FIRST,
                    edit: TaskProgressEdit::Percent(Some(100)),
                })
                .unwrap();
            assert_eq!(
                session.schedule().resources.assignments[&cost][0].cost,
                12_345
            );
        }
        let xml = mspdi::export(session.plan()).unwrap();
        let imported = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
        let row = &imported.schedule().resources.assignments[&cost][0];
        assert_eq!(
            row.cost,
            session.schedule().resources.assignments[&cost][0].cost
        );
        assert_eq!(row.actual_cost, 12_345);
        assert_eq!(row.undated_actual_cost, 12_345);
        let settings = &imported.plan().resources.tasks[&FIRST];
        assert_eq!(settings.assignments[&cost], AssignmentAmount::Cost(70_000));
        assert_eq!(
            settings.planning.assignments[&cost].actual_costs,
            Some(posted.clone())
        );
    }
}

#[test]
fn completed_assignment_actual_costs_override_rates_while_other_work_is_open() {
    use jacaplan_core::{CompletedActualCost, CompletedActualCostEdit, EarnedValueReport};

    let mut session = session();
    let mut worker = session.plan().resources.pool[&A].clone();
    worker.standard_rate = 10_000;
    session.execute(Command::SaveResource(worker)).unwrap();
    add(&mut session, "Installation", "16h", &[]);
    assign(&mut session, FIRST, crew(&[A, B]));
    session.execute(Command::CaptureBaseline(date(5))).unwrap();
    let set = |session: &mut Session, resource, edit| {
        session.execute(Command::SetCompletedAssignmentActualCost {
            task: FIRST,
            resource,
            edit,
        })
    };
    let amount = |cents| {
        CompletedActualCostEdit::Replace(Some(CompletedActualCost::Total {
            cents,
            overtime_cents: None,
        }))
    };
    assert!(set(&mut session, A, amount(12_345)).is_err());
    edit_settings(&mut session, FIRST, |settings| {
        settings.planning.assignments.insert(
            A,
            AssignmentProgress {
                remaining: Some(WorkDuration::ZERO),
                actual_start: Some(at(5, 8)),
                actual_finish: Some(at(6, 12)),
                actual: [date(5), date(6)]
                    .into_iter()
                    .map(|day| {
                        (
                            day,
                            ActualWork {
                                regular: work("4h"),
                                overtime: WorkDuration::ZERO,
                            },
                        )
                    })
                    .collect(),
                ..Default::default()
            },
        );
    });
    let reference = session.schedule().resources.assignments[&A][0].clone();
    assert!(reference.completed);
    assert_eq!(reference.actual_cost, 80_000);
    assert!(!session.schedule().resources.assignments[&B][0].completed);
    assert!(session.schedule().rows[0].percent_complete < 100);
    assert!(set(&mut session, B, amount(90_000)).is_err());

    let read = |session: &Session, day| {
        EarnedValueReport::calculate(session.plan(), session.schedule(), date(day), 0)
            .project
            .actual
    };
    set(&mut session, A, amount(12_345)).unwrap();
    assert_eq!(read(&session, 4), Some(0));
    assert_eq!(read(&session, 5), Some(6_173));
    assert_eq!(read(&session, 6), Some(12_345));
    assert_eq!(session.schedule().resources.actual_cost, 12_345);
    assert_eq!(session.schedule().resources.total_cost, 12_345);
    let overridden = &session.schedule().resources.assignments[&A][0];
    assert_eq!(overridden.work, reference.work);
    assert_eq!(overridden.finish, reference.finish);
    assert_eq!(overridden.actual_work, reference.actual_work);

    let xml = mspdi::export(session.plan()).unwrap();
    assert!(!xml.contains("<EditableActualCosts>1</EditableActualCosts>"));
    assert!(xml.contains("<ActualCost>12345</ActualCost>"));
    let standard = |xml: &str| {
        xml.lines()
            .filter(|line| !line.starts_with("<?jacaplan-actual-cost-inputs"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let plain = Session::new(mspdi::parse(&standard(&xml)).unwrap()).unwrap();
    assert_eq!(read(&plain, 5), Some(6_173));
    assert_eq!(read(&plain, 6), Some(12_345));

    set(
        &mut session,
        A,
        CompletedActualCostEdit::Day {
            date: date(6),
            cents: 7_000,
        },
    )
    .unwrap();
    assert_eq!(read(&session, 6), Some(13_173));
    let xml = mspdi::export(session.plan()).unwrap();
    assert_eq!(xml.matches("<Type>6</Type>").count(), 2);
    for contents in [&xml, &standard(&xml)] {
        let reopened = Session::new(mspdi::parse(contents).unwrap()).unwrap();
        assert_eq!(read(&reopened, 5), Some(6_173));
        assert_eq!(read(&reopened, 6), Some(13_173));
    }
    let path = tempfile::tempdir().unwrap();
    let native = path.path().join("assignment-override.jplan");
    save_native(&native, session.plan()).unwrap();
    assert_eq!(&open_native(&native).unwrap(), session.plan());

    session
        .execute(Command::SetManualActualCosts(true))
        .unwrap();
    assert_eq!(read(&session, 6), Some(13_173));
    assert!(set(&mut session, A, amount(31_000)).is_err());
    session
        .execute(Command::SetManualActualCosts(false))
        .unwrap();
    assert_eq!(read(&session, 6), Some(13_173));
    set(&mut session, A, CompletedActualCostEdit::Replace(None)).unwrap();
    assert_eq!(read(&session, 6), Some(80_000));
}

#[test]
fn a_zero_actual_cost_override_preserves_the_cost_resource_estimate() {
    use jacaplan_core::{CompletedActualCost, CompletedActualCostEdit, TaskProgressEdit};

    let mut session = session();
    let fee = ResourceId(3);
    session
        .execute(Command::SaveResource(Resource::new(
            ResourceId(0),
            "Permit fee",
            ResourceKind::Cost,
        )))
        .unwrap();
    add(&mut session, "Permit", "0h", &[]);
    edit_settings(&mut session, FIRST, |settings| {
        settings
            .assignments
            .insert(fee, AssignmentAmount::Cost(5_000));
    });
    assert!(!session.schedule().resources.assignments[&fee][0].completed);
    session
        .execute(Command::SetTaskProgress {
            id: FIRST,
            edit: TaskProgressEdit::Percent(Some(100)),
        })
        .unwrap();
    let event = |edit| Command::SetCompletedAssignmentActualCost {
        task: FIRST,
        resource: fee,
        edit,
    };
    session
        .execute(event(CompletedActualCostEdit::Replace(Some(
            CompletedActualCost::Total {
                cents: 0,
                overtime_cents: None,
            },
        ))))
        .unwrap();
    let xml = mspdi::export(session.plan()).unwrap();
    let mut imported = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(imported.schedule().resources.total_cost, 0);
    assert_eq!(
        imported.plan().resources.tasks[&FIRST].assignments[&fee],
        AssignmentAmount::Cost(5_000)
    );
    imported
        .execute(Command::SetTaskProgress {
            id: FIRST,
            edit: TaskProgressEdit::ActualFinish(None),
        })
        .unwrap();
    assert_eq!(imported.schedule().resources.total_cost, 5_000);
    assert_eq!(imported.schedule().resources.actual_cost, 0);
    imported.execute(Command::Undo).unwrap();
    imported
        .execute(event(CompletedActualCostEdit::Replace(None)))
        .unwrap();
    assert_eq!(imported.schedule().resources.actual_cost, 5_000);
}

#[test]
fn recurring_tasks_keep_actuals_ids_and_assignment_defaults_across_edits() {
    use jacaplan_core::{
        NonworkingOccurrence, Recurrence, RecurrenceEnd, RecurrencePattern, TaskProgressEdit,
    };

    let mut plan = session().plan().clone();
    plan.calendar.holidays.insert(date(8), "Closed".into());
    let mut session = Session::new(plan).unwrap();
    let mut recurrence = Recurrence {
        start: date(5),
        every: 1,
        pattern: RecurrencePattern::Weekly {
            weekdays: [true, false, false, true, false, false, false],
        },
        end: RecurrenceEnd::Count { count: 4 },
        duration: "2h".parse().unwrap(),
        nonworking: NonworkingOccurrence::Skip,
        calendar: None,
        ignore_resource_calendars: false,
    };
    let summary = session
        .execute(Command::AddRecurring {
            after: None,
            name: "Coordination".into(),
            recurrence: recurrence.clone(),
        })
        .unwrap()
        .unwrap();
    let created = session.plan().recurring_tasks[&summary].occurrences.clone();
    assert_eq!(summary, FIRST);
    assert_eq!(
        created.keys().copied().collect::<Vec<_>>(),
        [date(5), date(12), date(15), date(19)]
    );
    assert_eq!(session.schedule().rows[0].start.datetime(), at(5, 8));
    assert_eq!(session.schedule().rows[0].finish.datetime(), at(19, 10));
    let started = created[&date(5)];
    let omitted = created[&date(12)];
    let retained = created[&date(15)];

    assign(&mut session, summary, crew(&[A]));
    for &id in created.values() {
        assert_eq!(session.plan().resources.tasks[&id].planning.priority, 1000);
        assert_eq!(
            session.plan().resources.tasks[&id].assignments,
            crew(&[A]).assignments
        );
    }
    session
        .execute(Command::SetTaskProgress {
            id: started,
            edit: TaskProgressEdit::Percent(Some(50)),
        })
        .unwrap();
    let original = session.plan().clone();
    let first_row = session.schedule().rows[1].clone();
    assert!(first_row.actual_start.is_some());
    session.execute(Command::Remove(omitted)).unwrap();
    recurrence.pattern = RecurrencePattern::Weekly {
        weekdays: [false, false, false, true, false, false, false],
    };
    recurrence.end = RecurrenceEnd::Count { count: 2 };
    recurrence.duration = "3h".parse().unwrap();
    session
        .execute(Command::UpdateRecurring {
            id: summary,
            name: "Coordination review".into(),
            recurrence: recurrence.clone(),
        })
        .unwrap();
    let series = &session.plan().recurring_tasks[&summary];
    assert_eq!(series.occurrences[&date(5)], started);
    assert_eq!(series.occurrences[&date(15)], retained);
    let new = series.occurrences[&date(22)];
    assert!(series.skipped.contains(&date(12)));
    assert!(session.plan().index(omitted).is_none());
    assert_eq!(
        session.schedule().rows[1].actual_start,
        first_row.actual_start
    );
    assert_eq!(session.schedule().rows[1].percent_complete, 50);
    assert_eq!(session.plan().tasks[1].duration, work("2h"));
    assert_eq!(session.plan().tasks[2].duration, work("3h"));
    assert_eq!(
        session.plan().resources.tasks[&new].assignments,
        crew(&[A]).assignments
    );

    assign(&mut session, summary, crew(&[B]));
    assert_eq!(
        session.plan().resources.tasks[&started].assignments,
        crew(&[A]).assignments
    );
    assert_eq!(
        session.plan().resources.tasks[&new].assignments,
        crew(&[B]).assignments
    );
    let before_insert = session.plan().clone();
    let independent = session
        .execute(Command::Add {
            after: Some(retained),
            name: "Release".into(),
            duration: WorkDuration::ZERO,
            predecessors: vec![summary],
        })
        .unwrap()
        .unwrap();
    assert_eq!(session.plan().tasks.last().unwrap().id, independent);
    assert_eq!(session.plan().tasks.last().unwrap().depth, 0);
    assert_eq!(
        session.schedule().rows.last().unwrap().start.datetime(),
        at(22, 11)
    );
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &before_insert);
    for _ in 0..3 {
        session.execute(Command::Undo).unwrap();
    }
    assert_eq!(session.plan(), &original);
}

#[test]
fn recurring_patterns_use_positional_dates_and_keep_early_dates_in_finish_schedules() {
    use jacaplan_core::{
        MonthItem, MonthOccurrence, MonthPosition, NonworkingOccurrence, Recurrence, RecurrenceEnd,
        RecurrencePattern,
    };

    let mut session = Session::new(Plan::new("Calendar rules", date(5))).unwrap();
    let evenings = WorkingCalendar {
        week: std::array::from_fn(|_| Some(vec![shift(18, 22)])),
        ..WorkingCalendar::default()
    };
    session
        .execute(Command::SetCalendars {
            calendars: BTreeMap::from([("Evening".into(), evenings)]),
            active: None,
        })
        .unwrap();
    let create = |name: &str, pattern, end| Command::AddRecurring {
        after: None,
        name: name.into(),
        recurrence: Recurrence {
            start: date(5),
            every: 1,
            pattern,
            end,
            duration: "2h".parse().unwrap(),
            nonworking: NonworkingOccurrence::NextWorkingDay,
            calendar: Some("Evening".into()),
            ignore_resource_calendars: true,
        },
    };
    let month = |month, day| NaiveDate::from_ymd_opt(2026, month, day).unwrap();
    let monthly = session
        .execute(create(
            "Month-end",
            RecurrencePattern::Monthly {
                on: MonthOccurrence::Position {
                    position: MonthPosition::Last,
                    item: MonthItem::Friday,
                },
            },
            RecurrenceEnd::Date {
                through: month(3, 31),
            },
        ))
        .unwrap()
        .unwrap();
    assert_eq!(
        session.plan().recurring_tasks[&monthly]
            .occurrences
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        [month(1, 30), month(2, 27), month(3, 27)]
    );
    let yearly = session
        .execute(create(
            "Annual review",
            RecurrencePattern::Yearly {
                month: 2,
                on: MonthOccurrence::Day { day: 29 },
            },
            RecurrenceEnd::Count { count: 2 },
        ))
        .unwrap()
        .unwrap();
    assert_eq!(
        session.plan().recurring_tasks[&yearly]
            .occurrences
            .keys()
            .map(|date| date.to_string())
            .collect::<Vec<_>>(),
        ["2028-02-29", "2032-02-29"]
    );
    let late_anchor = NaiveDate::from_ymd_opt(2032, 3, 31)
        .unwrap()
        .and_hms_opt(22, 0, 0)
        .unwrap();
    session
        .execute(Command::SetProjectAnchor {
            finish: Some(late_anchor),
        })
        .unwrap();
    let index = session
        .plan()
        .index(session.plan().recurring_tasks[&monthly].occurrences[&month(1, 30)])
        .unwrap();
    assert_eq!(
        session.schedule().rows[index].start.datetime(),
        month(1, 30).and_hms_opt(18, 0, 0).unwrap()
    );
    assert_eq!(
        session.schedule().rows[index].finish.datetime(),
        month(1, 30).and_hms_opt(20, 0, 0).unwrap()
    );
}

#[test]
fn recurring_occurrences_move_to_working_time_and_hold_their_dates_when_leveled() {
    use jacaplan_core::{NonworkingOccurrence, Recurrence, RecurrenceEnd, RecurrencePattern};

    let mut draft = session().plan().clone();
    draft.start = date(9);
    let mut session = Session::new(draft).unwrap();
    add(&mut session, "Installation", "2d", &[]);
    assign(&mut session, FIRST, crew(&[A]));
    let summary = session
        .execute(Command::AddRecurring {
            after: None,
            name: "Calibration".into(),
            recurrence: Recurrence {
                start: date(10),
                every: 1,
                pattern: RecurrencePattern::Daily {
                    working_days: false,
                },
                end: RecurrenceEnd::Count { count: 1 },
                duration: "2h".parse().unwrap(),
                nonworking: NonworkingOccurrence::NextWorkingDay,
                calendar: None,
                ignore_resource_calendars: false,
            },
        })
        .unwrap()
        .unwrap();
    assign(&mut session, summary, crew(&[A]));
    let occurrence = session.plan().recurring_tasks[&summary].occurrences[&date(10)];
    let index = session.plan().index(occurrence).unwrap();
    let installed = session.schedule().rows[0].finish;
    assert_eq!(session.schedule().rows[index].start.datetime(), at(12, 8));
    assert!(!session.schedule().resources.overallocations.is_empty());
    session
        .execute(Command::ApplyLeveling(LevelOptions::default()))
        .unwrap();
    assert_eq!(session.schedule().rows[index].start.datetime(), at(12, 8));
    assert_eq!(session.schedule().rows[index].finish.datetime(), at(12, 10));
    assert!(session.schedule().rows[0].finish > installed);
    assert!(session.schedule().resources.overallocations.is_empty());
}

#[test]
fn recurring_task_xml_preserves_occurrences_and_native_series_metadata() {
    use jacaplan_core::{NonworkingOccurrence, Recurrence, RecurrenceEnd, RecurrencePattern};

    let mut session = Session::new(Plan::new("Inspect batches", date(5))).unwrap();
    let summary = session
        .execute(Command::AddRecurring {
            after: None,
            name: "Inspection".into(),
            recurrence: Recurrence {
                start: date(5),
                every: 2,
                pattern: RecurrencePattern::Daily { working_days: true },
                end: RecurrenceEnd::Count { count: 4 },
                duration: "1h".parse().unwrap(),
                nonworking: NonworkingOccurrence::NextWorkingDay,
                calendar: None,
                ignore_resource_calendars: false,
            },
        })
        .unwrap()
        .unwrap();
    let plan = session.plan();
    assert_eq!(
        plan.recurring_tasks[&summary]
            .occurrences
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        [date(5), date(7), date(9), date(13)]
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("series.jplan");
    save_native(&path, plan).unwrap();
    assert!(std::fs::read_to_string(&path).unwrap().contains(&format!(
        r#""version": {}"#,
        jacaplan_formats::NATIVE_VERSION
    )));
    assert_eq!(&open_native(&path).unwrap(), plan);

    let xml = mspdi::export(plan).unwrap();
    assert!(xml.contains("<?jacaplan-recurring-tasks "));
    assert_eq!(xml.matches("<Recurring>1</Recurring>").count(), 5);
    let imported = mspdi::parse(&xml).unwrap();
    assert_eq!(imported.recurring_tasks, plan.recurring_tasks);
    assert_eq!(
        Session::new(imported).unwrap().schedule(),
        session.schedule()
    );
    let without_definition = xml
        .lines()
        .filter(|line| !line.starts_with("<?jacaplan-recurring-tasks"))
        .collect::<Vec<_>>()
        .join("\n");
    let imported = mspdi::parse(&without_definition).unwrap();
    assert!(imported.recurring_tasks.is_empty());
    assert!(
        imported
            .tasks
            .iter()
            .all(|task| imported.is_recurring(task.id))
    );
}

#[test]
fn unassigned_splits_preserve_exact_pauses_without_creating_a_resource() {
    use jacaplan_core::{Schedule, TaskSplit};
    let mut plan = Plan::new("Inspection window", date(9));
    plan.calendar
        .holidays
        .insert(date(12), "Site closed".into());
    let mut session = Session::new(plan).unwrap();
    add(&mut session, "Inspect", "2d", &[]);
    let gaps = vec![
        TaskSplit {
            pause: at(9, 10),
            resume: at(9, 11),
        },
        TaskSplit {
            pause: date(9).and_hms_opt(12, 15, 0).unwrap(),
            resume: date(9).and_hms_opt(12, 45, 0).unwrap(),
        },
        TaskSplit {
            pause: at(9, 16),
            resume: at(13, 9),
        },
    ];
    session
        .execute(Command::SetTaskSplits {
            id: FIRST,
            splits: gaps.clone(),
        })
        .unwrap();
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<ResourceUID>-65535</ResourceUID>"));
    let imported = mspdi::parse(&xml).unwrap();
    assert!(imported.resources.pool.is_empty());
    assert!(imported.resources.tasks[&FIRST].assignments.is_empty());
    assert_eq!(imported.resources.tasks[&FIRST].planning.splits, gaps);
    assert_eq!(Schedule::calculate(&imported).unwrap(), *session.schedule());
}

#[test]
fn project_daily_work_buckets_distinguish_working_pauses_from_weekends() {
    use jacaplan_core::{Schedule, TaskSplit};
    let text = r#"
        <Project>
          <StartDate>2026-01-09T08:00:00</StartDate>
          <FinishDate>2026-01-13T17:00:00</FinishDate>
          <Tasks><Task><UID>1</UID><Name>Inspection</Name><OutlineLevel>1</OutlineLevel>
            <Start>2026-01-09T08:00:00</Start><Finish>2026-01-13T17:00:00</Finish><Duration>PT16H0M0S</Duration>
          </Task></Tasks>
          <Assignments><Assignment><UID>1</UID><TaskUID>1</TaskUID><ResourceUID>-65535</ResourceUID>
            <Work>PT0H0M0S</Work><WorkContour>8</WorkContour>
            <TimephasedData><Type>1</Type><UID>1</UID><Start>2026-01-09T08:00:00</Start><Finish>2026-01-09T17:00:00</Finish><Unit>2</Unit><Value>PT8H0M0S</Value></TimephasedData>
            <TimephasedData><Type>1</Type><UID>1</UID><Start>2026-01-09T17:00:00</Start><Finish>2026-01-11T17:00:00</Finish><Unit>2</Unit></TimephasedData>
            <TimephasedData><Type>1</Type><UID>1</UID><Start>2026-01-11T17:00:00</Start><Finish>2026-01-12T17:00:00</Finish><Unit>2</Unit><Value>PT0H0M0S</Value></TimephasedData>
            <TimephasedData><Type>1</Type><UID>1</UID><Start>2026-01-12T17:00:00</Start><Finish>2026-01-13T17:00:00</Finish><Unit>2</Unit><Value>PT8H0M0S</Value></TimephasedData>
          </Assignment></Assignments>
        </Project>"#;
    let opened = mspdi::parse(text).unwrap();
    assert_eq!(
        opened.resources.tasks[&FIRST].planning.splits,
        vec![TaskSplit {
            pause: at(9, 17),
            resume: at(13, 8)
        }]
    );
    assert_eq!(
        Schedule::calculate(&opened).unwrap().rows[0]
            .bar_segments()
            .count(),
        2
    );
}

#[test]
fn summary_links_schedule_nested_phases_in_both_directions_and_round_trip() {
    use jacaplan_core::Schedule;

    let mut session = Session::new(Plan::new("Two phases", date(5))).unwrap();
    add(&mut session, "Approval", "1d", &[]);
    add(&mut session, "Build phase", "1d", &[FIRST]);
    add(&mut session, "Prepare", "1d", &[]);
    session.execute(Command::Indent(THIRD)).unwrap();
    add(&mut session, "Production", "1d", &[]);
    session.execute(Command::Indent(TaskId(4))).unwrap();
    session
        .execute(Command::Add {
            after: Some(TaskId(4)),
            name: "Build".into(),
            duration: work("2d"),
            predecessors: Vec::new(),
        })
        .unwrap();
    session.execute(Command::Indent(TaskId(5))).unwrap();
    add(&mut session, "Test phase", "1d", &[SECOND]);
    add(&mut session, "Verify", "2d", &[]);
    session.execute(Command::Indent(TaskId(7))).unwrap();
    add(&mut session, "Release", "0", &[TaskId(6)]);

    let rows = &session.schedule().rows;
    assert_eq!(rows[1].start.datetime(), at(6, 8));
    assert_eq!(rows[1].finish.datetime(), at(7, 17));
    assert_eq!(rows[2].start.datetime(), at(6, 8));
    assert_eq!(rows[4].start.datetime(), at(6, 8));
    assert_eq!(rows[5].start.datetime(), at(8, 8));
    assert_eq!(rows[6].finish.datetime(), at(9, 17));
    assert!(rows[5].critical_link_from(SECOND, &rows[1]));
    assert!(
        session
            .plan()
            .explain_start(&rows[6])
            .contains("Build phase")
    );

    let path = tempfile::tempdir().unwrap();
    let file = path.path().join("phases.jplan");
    save_native(&file, session.plan()).unwrap();
    assert_eq!(*session.plan(), open_native(&file).unwrap());
    let xml = mspdi::export(session.plan()).unwrap();
    let imported = mspdi::parse(&xml).unwrap();
    assert_eq!(imported, *session.plan());
    assert_eq!(Schedule::calculate(&imported).unwrap(), *session.schedule());

    session
        .execute(Command::SetProjectAnchor {
            finish: Some(at(13, 17)),
        })
        .unwrap();
    let rows = &session.schedule().rows;
    assert_eq!(rows[0].start.datetime(), at(7, 8));
    assert_eq!(rows[1].start.datetime(), at(8, 8));
    assert_eq!(rows[5].start.datetime(), at(12, 8));
    assert_eq!(rows[7].finish.datetime(), at(13, 17));
    let xml = mspdi::export(session.plan()).unwrap();
    assert_eq!(
        Schedule::calculate(&mspdi::parse(&xml).unwrap()).unwrap(),
        *session.schedule()
    );

    session.execute(Command::Undo).unwrap();
    let before = session.plan().clone();
    let link = |id, predecessor| Command::EditLinked {
        id,
        name: "Invalid dependency".into(),
        duration: None,
        dates: None,
        predecessors: vec![jacaplan_core::Dependency {
            predecessor,
            link: Default::default(),
        }],
    };
    let direct = session.execute(link(SECOND, TaskId(5))).unwrap_err();
    assert!(direct.to_string().contains("own subtask"));
    let indirect = session.execute(link(TaskId(5), TaskId(8))).unwrap_err();
    assert!(indirect.to_string().contains("Circular dependencies"));
    assert_eq!(*session.plan(), before);

    session
        .execute(Command::SetTaskActive {
            id: SECOND,
            active: false,
        })
        .unwrap();
    let rows = &session.schedule().rows;
    assert!(!rows[1].scheduled && !rows[4].scheduled);
    assert_eq!(rows[5].start.datetime(), at(5, 8));
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.schedule().rows[5].start.datetime(), at(8, 8));
}

#[test]
fn links_use_summary_start_finish_and_rollup_duration() {
    let mut session = Session::new(Plan::new("Summary edges", date(5))).unwrap();
    add(&mut session, "External", "4h", &[]);
    add(&mut session, "Phase", "1d", &[]);
    add(&mut session, "Short", "1h", &[]);
    session.execute(Command::Indent(THIRD)).unwrap();
    add(&mut session, "Long", "2h", &[]);
    session.execute(Command::Indent(TaskId(4))).unwrap();
    let edit = |predecessor: &str| Command::EditLinked {
        id: SECOND,
        name: "Phase".into(),
        duration: None,
        dates: None,
        predecessors: vec![predecessor.parse().unwrap()],
    };
    session.execute(edit("1FF")).unwrap();
    let rows = &session.schedule().rows;
    assert_eq!(rows[2].start.datetime(), at(5, 8));
    assert_eq!(rows[3].start.datetime(), at(5, 10));
    assert_eq!(rows[1].finish.datetime(), at(5, 12));
    session
        .execute(Command::AddLinked {
            after: None,
            name: "Outward start with lag".into(),
            duration: "1h".parse().unwrap(),
            predecessors: vec!["2SS+50%".parse().unwrap()],
        })
        .unwrap();
    assert_eq!(session.schedule().rows[4].start.datetime(), at(5, 10));
    session
        .execute(Command::SetTaskRules {
            id: FIRST,
            constraint: Some(jacaplan_core::DateConstraint {
                kind: jacaplan_core::ConstraintKind::MustStart,
                at: at(5, 15),
            }),
            deadline: None,
        })
        .unwrap();
    session.execute(edit("1SF")).unwrap();
    assert_eq!(session.schedule().rows[2].start.datetime(), at(5, 8));
    assert_eq!(session.schedule().rows[3].start.datetime(), at(5, 13));
    assert_eq!(session.schedule().rows[1].finish.datetime(), at(5, 15));
    assert!(!session.schedule().rows[1].dependency_conflict);
}

#[test]
fn a_summary_start_constraint_drives_subtasks_and_preserves_fixed_dates() {
    use jacaplan_core::{ConstraintKind, DateConstraint, Schedule};

    let mut session = Session::new(Plan::new("Phase boundary", date(5))).unwrap();
    add(&mut session, "Build phase", "1d", &[]);
    add(&mut session, "Fixed setup", "2h", &[]);
    session.execute(Command::Indent(SECOND)).unwrap();
    add(&mut session, "Build", "1d", &[]);
    session.execute(Command::Indent(THIRD)).unwrap();

    session
        .execute(Command::SetTaskRules {
            id: FIRST,
            constraint: Some(DateConstraint {
                kind: ConstraintKind::StartNoEarlier,
                at: at(7, 8),
            }),
            deadline: Some(at(8, 17)),
        })
        .unwrap();
    let rows = &session.schedule().rows;
    assert_eq!(rows[0].start.datetime(), at(7, 8));
    assert_eq!(rows[2].start.datetime(), at(7, 8));
    assert_eq!(rows[2].summary_start_limit, Some((FIRST, at(7, 8))));
    assert!(
        session
            .plan()
            .explain_start(&rows[2])
            .contains("Build phase sets an earliest start")
    );

    session
        .execute(Command::SetTaskRules {
            id: SECOND,
            constraint: Some(DateConstraint {
                kind: ConstraintKind::MustStart,
                at: at(6, 8),
            }),
            deadline: None,
        })
        .unwrap();
    let rows = &session.schedule().rows;
    assert_eq!(rows[0].start.datetime(), at(6, 8));
    assert_eq!(rows[1].start.datetime(), at(6, 8));
    assert!(rows[0].constraint_conflict && rows[1].constraint_conflict);
    assert!(!rows[2].constraint_conflict);
    let xml = mspdi::export(session.plan()).unwrap();
    let imported = mspdi::parse(&xml).unwrap();
    assert_eq!(imported, *session.plan());
    assert_eq!(Schedule::calculate(&imported).unwrap(), *session.schedule());
}

#[test]
fn elapsed_tasks_cross_nonworking_days_and_round_trip_with_assignments() {
    use jacaplan_core::{DurationBasis, Schedule};

    let mut plan = Plan::new("Concrete hand-over", date(9));
    plan.calendar
        .holidays
        .insert(date(12), "Site closed".into());
    let mut session = Session::new(plan).unwrap();
    session
        .execute(Command::SaveResource(Resource::new(
            ResourceId(0),
            "Monitoring",
            ResourceKind::Work,
        )))
        .unwrap();
    add(&mut session, "Pour", "4h", &[]);
    session
        .execute(Command::AddLinked {
            after: None,
            name: "Cure and monitor".into(),
            duration: "3ed".parse().unwrap(),
            predecessors: vec!["1".parse().unwrap()],
        })
        .unwrap();
    add(&mut session, "Inspect", "1h", &[SECOND]);
    assign(&mut session, SECOND, crew(&[A]));

    let schedule = session.schedule();
    let timing = &schedule.rows[1];
    assert_eq!(timing.duration_basis, DurationBasis::Elapsed);
    assert_eq!(timing.start.datetime(), at(9, 12));
    assert_eq!(timing.finish.datetime(), at(12, 12));
    assert_eq!(schedule.rows[2].start.datetime(), at(13, 8));
    assert!(timing.split_gaps.is_empty());
    let assignment = &schedule.resources.assignments[&A][0];
    assert_eq!(assignment.work, work("72h"));

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("elapsed.jplan");
    save_native(&path, session.plan()).unwrap();
    assert_eq!(open_native(&path).unwrap(), *session.plan());
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<DurationFormat>8</DurationFormat>"));
    let imported = mspdi::parse(&xml).unwrap();
    assert_eq!(imported.tasks[1].duration_basis, DurationBasis::Elapsed);
    assert_eq!(Schedule::calculate(&imported).unwrap(), *schedule);
    let inherited = xml
        .replacen("<DurationFormat>8</DurationFormat>", "", 1)
        .replacen(
            "<DurationFormat>7</DurationFormat>",
            "<DurationFormat>8</DurationFormat>",
            1,
        );
    assert_eq!(mspdi::parse(&inherited).unwrap(), imported);
}

#[test]
fn elapsed_tasks_support_finish_anchors_and_chart_segment_edits() {
    use jacaplan_core::{DurationBasis, TaskSplit};

    let mut session = Session::new(Plan::new("Elapsed from finish", date(19))).unwrap();
    session
        .execute(Command::AddLinked {
            after: None,
            name: "Wait for cure".into(),
            duration: "2ed".parse().unwrap(),
            predecessors: Vec::new(),
        })
        .unwrap();
    session
        .execute(Command::SetProjectAnchor {
            finish: Some(at(11, 12)),
        })
        .unwrap();
    let timing = &session.schedule().rows[0];
    assert_eq!(timing.start.datetime(), at(9, 12));
    assert_eq!(timing.finish.datetime(), at(11, 12));
    assert!(timing.critical());
    session
        .execute(Command::SetTaskDate {
            id: FIRST,
            finish: false,
            at: Some(at(9, 12)),
        })
        .unwrap();
    session
        .execute(Command::SetTaskSplits {
            id: FIRST,
            splits: vec![TaskSplit {
                pause: at(10, 12),
                resume: at(10, 18),
            }],
        })
        .unwrap();
    assert_eq!(session.schedule().rows[0].finish.datetime(), at(11, 18));
    session
        .execute(Command::ResizeTaskSegment {
            id: FIRST,
            segment: 1,
            finish: true,
            at: at(11, 20),
        })
        .unwrap();
    let timing = &session.schedule().rows[0];
    assert_eq!(timing.duration, work("50h"));
    assert_eq!(timing.duration_basis, DurationBasis::Elapsed);
    assert_eq!(timing.finish.datetime(), at(11, 20));
    assert!(timing.negative_slack);
    assert_eq!(timing.bar_segments().count(), 2);
}

#[test]
fn manual_elapsed_duration_infers_missing_dates_and_survives_a_mode_change() {
    use jacaplan_core::{DurationBasis, ManualSchedule, Schedule, TaskMode, TaskProgressEdit};

    let mut session = session();
    add(&mut session, "Review window", "1d", &[]);
    let input = ManualSchedule {
        start: String::new(),
        finish: "2026-01-11 16:00".into(),
        duration: "1.5ed".into(),
    };
    session
        .execute(Command::SetManualSchedule {
            id: FIRST,
            schedule: Some(input.clone()),
        })
        .unwrap();
    let timing = &session.schedule().rows[0];
    assert_eq!(timing.mode, TaskMode::Manual);
    assert_eq!(timing.duration_basis, DurationBasis::Elapsed);
    assert_eq!(timing.start.datetime(), at(10, 4));
    assert_eq!(timing.finish.datetime(), at(11, 16));
    let xml = mspdi::export(session.plan()).unwrap();
    let imported = mspdi::parse(&xml).unwrap();
    assert_eq!(imported.manual_schedule(FIRST), Some(&input));
    session
        .execute(Command::SetManualSchedule {
            id: FIRST,
            schedule: None,
        })
        .unwrap();
    let timing = &session.schedule().rows[0];
    assert_eq!(timing.mode, TaskMode::Automatic);
    assert_eq!(timing.duration_basis, DurationBasis::Elapsed);
    assert_eq!(timing.start.datetime(), at(5, 8));
    assert_eq!(timing.finish.datetime(), at(6, 20));
    session
        .execute(Command::SetTaskProgress {
            id: FIRST,
            edit: TaskProgressEdit::Percent(Some(50)),
        })
        .unwrap();
    let timing = &session.schedule().rows[0];
    assert_eq!(timing.actual_duration, work("18h"));
    assert_eq!(timing.remaining_start.unwrap().datetime(), at(6, 2));
    assert_eq!(timing.remaining_duration, work("18h"));
    assert_eq!(timing.finish.datetime(), at(6, 20));
    let imported = mspdi::parse(&mspdi::export(session.plan()).unwrap()).unwrap();
    assert_eq!(Schedule::calculate(&imported).unwrap(), *session.schedule());
}

#[test]
fn finish_anchor_works_back_through_holidays_and_exchanges_project_xml() {
    use jacaplan_core::{Schedule, SchedulePlacement};

    let mut plan = Plan::new("Hand-over", date(19));
    plan.calendar.holidays.insert(date(9), "Site closed".into());
    let mut session = Session::new(plan).unwrap();
    add(&mut session, "Build", "1d", &[]);
    add(&mut session, "Verify", "1d", &[FIRST]);
    add(&mut session, "Order parts", "2h", &[]);
    session
        .execute(Command::SetTaskPlacement {
            id: THIRD,
            placement: SchedulePlacement::AsSoonAsPossible,
        })
        .unwrap();
    let forward = session.schedule().clone();
    session
        .execute(Command::SetProjectAnchor {
            finish: Some(at(12, 17)),
        })
        .unwrap();

    let schedule = session.schedule();
    assert_eq!(schedule.start.unwrap().datetime(), at(8, 8));
    assert_eq!(schedule.finish.unwrap().datetime(), at(12, 17));
    assert_eq!(schedule.rows[0].finish.datetime(), at(8, 17));
    assert_eq!(schedule.rows[1].start.datetime(), at(12, 8));
    assert_eq!(schedule.rows[2].finish.datetime(), at(8, 10));
    assert!(schedule.rows[0].critical());
    assert!(schedule.rows[1].critical_link_from(FIRST, &schedule.rows[0]));
    assert!(!schedule.rows[2].critical());

    let path = tempfile::tempdir().unwrap();
    let file = path.path().join("handover.jplan");
    save_native(&file, session.plan()).unwrap();
    assert_eq!(open_native(&file).unwrap(), *session.plan());
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<ScheduleFromStart>0</ScheduleFromStart>"));
    assert!(xml.contains("<StartDate>2026-01-08T08:00:00</StartDate>"));
    assert!(xml.contains("<FinishDate>2026-01-12T17:00:00</FinishDate>"));
    let imported = mspdi::parse(&xml).unwrap();
    assert_eq!(imported.finish_anchor, Some(at(12, 17)));
    assert_eq!(
        imported.placement(THIRD),
        SchedulePlacement::AsSoonAsPossible
    );
    assert_eq!(Schedule::calculate(&imported).unwrap(), *schedule);

    session.execute(Command::Undo).unwrap();
    assert_eq!(*session.schedule(), forward);
    session.execute(Command::Redo).unwrap();
    assert_eq!(session.schedule().start.unwrap().datetime(), at(8, 8));
    session
        .execute(Command::SetProjectAnchor { finish: None })
        .unwrap();
    assert_eq!(session.plan().start, date(8));
}

#[test]
fn flexible_placement_respects_link_edges_and_retains_fixed_dates() {
    use jacaplan_core::{
        ConstraintKind, DateConstraint, Dependency, LagKind, Link, LinkType, SchedulePlacement,
    };

    let mut session = session();
    add(&mut session, "Finish driver", "4h", &[]);
    add(&mut session, "Late review", "1h", &[]);
    session
        .execute(Command::SetTaskPlacement {
            id: SECOND,
            placement: SchedulePlacement::AsLateAsPossible,
        })
        .unwrap();
    assert_eq!(session.schedule().rows[1].start.datetime(), at(5, 11));
    let xml = mspdi::export(session.plan()).unwrap();
    assert_eq!(mspdi::parse(&xml).unwrap(), *session.plan());

    for (kind, lag, lag_kind, predecessor_start) in [
        (LinkType::FinishStart, -60, LagKind::Working, at(12, 15)),
        (LinkType::StartStart, 120, LagKind::Working, at(12, 14)),
        (LinkType::FinishFinish, 50, LagKind::Percent, at(12, 14)),
        (LinkType::StartFinish, 120, LagKind::Elapsed, at(12, 15)),
    ] {
        let mut plan = Session::new(Plan::new("Typed links", date(19))).unwrap();
        add(&mut plan, "Predecessor", "2h", &[]);
        plan.execute(Command::AddLinked {
            after: None,
            name: "Successor".into(),
            duration: work("1h").into(),
            predecessors: vec![Dependency {
                predecessor: FIRST,
                link: Link {
                    kind,
                    lag,
                    lag_kind,
                },
            }],
        })
        .unwrap();
        plan.execute(Command::SetProjectAnchor {
            finish: Some(at(12, 17)),
        })
        .unwrap();
        let rows = &plan.schedule().rows;
        assert_eq!(rows[0].start.datetime(), predecessor_start, "{kind}");
        assert_eq!(rows[1].start.datetime(), at(12, 16), "{kind}");
        assert!(!rows[1].dependency_conflict, "{kind}");
    }

    session
        .execute(Command::SetTaskRules {
            id: FIRST,
            constraint: Some(DateConstraint {
                kind: ConstraintKind::MustStart,
                at: at(13, 8),
            }),
            deadline: None,
        })
        .unwrap();
    session
        .execute(Command::SetProjectAnchor {
            finish: Some(at(12, 17)),
        })
        .unwrap();
    let schedule = session.schedule();
    assert_eq!(schedule.rows[0].start.datetime(), at(13, 8));
    assert_eq!(schedule.rows[0].finish.datetime(), at(13, 12));
    assert!(schedule.rows[0].negative_slack);
    assert_eq!(schedule.rows[1].finish.datetime(), at(12, 17));
}

#[test]
fn alternate_shifts_recurring_exceptions_and_dated_capacity_apply_together() {
    let mut session = session();
    let mut nights = WorkingCalendar::default();
    nights.week[0] = Some(vec![shift(18, 22)]);
    nights.week[1] = Some(vec![shift(18, 22)]);
    nights.exceptions.push(CalendarException {
        name: "Weekly maintenance".into(),
        from: date(5),
        through: date(26),
        repeat: Some(Repeat {
            every: 1,
            unit: RepeatUnit::Weeks,
            occurrences: None,
        }),
        shifts: vec![shift(20, 22)],
    });
    let mut task_calendar = WorkingCalendar::default();
    task_calendar.week[0] = Some(vec![shift(19, 22)]);
    task_calendar.week[1] = Some(vec![shift(19, 22)]);
    session
        .execute(Command::SetCalendars {
            calendars: BTreeMap::from([
                ("Nights".into(), nights),
                ("Task nights".into(), task_calendar),
            ]),
            active: None,
        })
        .unwrap();
    let mut resource = session.plan().resources.pool[&A].clone();
    resource.planning.base_calendar = Some("Nights".into());
    resource.planning.capacity.push(CapacityPeriod {
        from: date(5),
        through: date(5),
        units: FULL_UNITS / 2,
    });
    session.execute(Command::SaveResource(resource)).unwrap();
    add(&mut session, "Night work", "2h", &[]);
    let mut settings = crew(&[A]);
    settings.planning.calendar = Some("Task nights".into());
    assign(&mut session, FIRST, settings);
    assert_eq!(session.schedule().rows[0].start.datetime(), at(5, 20));
    assert_eq!(session.schedule().rows[0].finish.datetime(), at(5, 22));
    assert_eq!(
        session.schedule().resources.overallocations[&A][0]
            .start
            .datetime(),
        at(5, 20)
    );
    session
        .execute(Command::ApplyLeveling(LevelOptions::default()))
        .unwrap();
    assert_eq!(session.schedule().rows[0].start.datetime(), at(6, 19));
    assert_eq!(session.schedule().rows[0].finish.datetime(), at(6, 21));
    assert!(session.schedule().resources.overallocations.is_empty());
    session.execute(Command::LevelResources(false)).unwrap();
    edit_settings(&mut session, FIRST, |settings| {
        settings.planning.ignore_resource_calendar = true
    });
    assert_eq!(session.schedule().rows[0].start.datetime(), at(5, 19));

    let path = tempfile::tempdir().unwrap();
    let plan = path.path().join("p0.jplan");
    save_native(&plan, session.plan()).unwrap();
    assert!(std::fs::read_to_string(&plan).unwrap().contains(&format!(
        r#""version": {}"#,
        jacaplan_formats::NATIVE_VERSION
    )));
    let imported = Session::new(open_native(&plan).unwrap()).unwrap();
    assert_eq!(session.plan(), imported.plan());
    assert_eq!(session.schedule(), imported.schedule());
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<AvailableUnits>0.5000</AvailableUnits>"));
    let from_xml = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(
        from_xml.plan().resources.pool[&A].planning.capacity,
        session.plan().resources.pool[&A].planning.capacity,
    );
    assert_eq!(from_xml.schedule(), session.schedule());
}

#[test]
fn project_xml_preserves_task_and_resource_calendar_dates() {
    use jacaplan_core::{ConstraintKind, DateConstraint, Schedule};

    let mut session = session();
    let mut site = WorkingCalendar {
        week: std::array::from_fn(|day| Some(if day < 5 { vec![shift(8, 17)] } else { vec![] })),
        ..Default::default()
    };
    site.exceptions.push(CalendarException {
        name: "Restricted access".into(),
        from: date(5),
        through: date(9),
        repeat: None,
        shifts: vec![shift(8, 9)],
    });
    let mut field = WorkingCalendar::default();
    field.week[0] = Some(vec![shift(7, 11)]);
    field.exceptions.push(CalendarException {
        name: "Field access".into(),
        from: date(6),
        through: date(6),
        repeat: None,
        shifts: vec![shift(9, 11)],
    });
    let rotation = WorkingCalendar {
        week: std::array::from_fn(|day| {
            Some(if day < 5 {
                vec![shift(if day == 0 { 7 } else { 8 }, 12)]
            } else {
                vec![]
            })
        }),
        ..Default::default()
    };
    session
        .execute(Command::SetCalendars {
            calendars: BTreeMap::from([
                ("Site hours".into(), site),
                ("Field hours".into(), field),
                ("Crew rotation".into(), rotation),
            ]),
            active: Some("Site hours".into()),
        })
        .unwrap();
    for id in [A, B] {
        let mut resource = session.plan().resources.pool[&id].clone();
        resource.planning.base_calendar = Some("Crew rotation".into());
        if id == A {
            resource.planning.calendar.exceptions = vec![
                CalendarException {
                    name: "Late start".into(),
                    from: date(5),
                    through: date(5),
                    repeat: None,
                    shifts: vec![shift(10, 12)],
                },
                CalendarException {
                    name: "Equipment service".into(),
                    from: date(6),
                    through: date(31),
                    repeat: Some(Repeat {
                        every: 2,
                        unit: RepeatUnit::Weeks,
                        occurrences: None,
                    }),
                    shifts: vec![shift(9, 10)],
                },
            ];
        }
        session.execute(Command::SaveResource(resource)).unwrap();
    }
    add(&mut session, "Shared shift", "2h", &[]);
    add(&mut session, "Task calendar only", "1h", &[FIRST]);
    add(&mut session, "Early shift", "1h", &[]);
    add(&mut session, "Inherited onsite hours", "2h", &[]);
    for (id, resource, ignore) in [(FIRST, A, false), (SECOND, A, true)] {
        let mut settings = crew(&[resource]);
        settings.planning.calendar = Some("Field hours".into());
        settings.planning.ignore_resource_calendar = ignore;
        assign(&mut session, id, settings);
    }
    assign(&mut session, THIRD, crew(&[B]));
    let last = TaskId(4);
    edit_settings(&mut session, last, |settings| {
        settings.planning.calendar = Some("Field hours".into());
    });
    session
        .execute(Command::SetTaskRules {
            id: last,
            constraint: Some(DateConstraint {
                kind: ConstraintKind::StartNoEarlier,
                at: at(7, 0),
            }),
            deadline: None,
        })
        .unwrap();

    let expected = [
        (at(5, 10), at(6, 10)),
        (at(6, 10), at(6, 11)),
        (at(5, 7), at(5, 8)),
        (at(7, 8), at(8, 9)),
    ];
    let dates: Vec<_> = session
        .schedule()
        .rows
        .iter()
        .map(|row| (row.start.datetime(), row.finish.datetime()))
        .collect();
    assert_eq!(dates, expected);
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<IgnoreResourceCalendar>1</IgnoreResourceCalendar>"));
    let imported = mspdi::parse(&xml).unwrap();
    assert_eq!(
        imported.resources.project_calendar.as_deref(),
        Some("Site hours")
    );
    assert_eq!(
        imported.resources.tasks[&FIRST]
            .planning
            .calendar
            .as_deref(),
        Some("Field hours")
    );
    assert_eq!(
        imported.resources.pool[&A]
            .planning
            .base_calendar
            .as_deref(),
        Some("Crew rotation")
    );
    assert_eq!(
        imported.resources.pool[&A].planning.calendar,
        session.plan().resources.pool[&A].planning.calendar
    );
    assert_eq!(Schedule::calculate(&imported).unwrap(), *session.schedule());
    assert_eq!(
        mspdi::parse(&mspdi::export(&imported).unwrap()).unwrap(),
        imported
    );
}

#[test]
fn project_xml_imports_dated_work_weeks_and_weekly_masks() {
    use jacaplan_core::Schedule;

    let xml = r#"
        <Project xmlns="http://schemas.microsoft.com/project">
          <StartDate>2026-01-05T08:00:00</StartDate><CalendarUID>12</CalendarUID>
          <WeekStartDay>1</WeekStartDay>
          <Calendars><Calendar><UID>12</UID><Name>Site</Name><IsBaseCalendar>1</IsBaseCalendar>
            <WeekDays><WeekDay><DayType>0</DayType><DayWorking>0</DayWorking><TimePeriod>
              <FromDate>2026-01-05T00:00:00</FromDate><ToDate>2026-01-05T23:59:00</ToDate>
            </TimePeriod></WeekDay></WeekDays>
            <Exceptions><Exception><TimePeriod><FromDate>2026-01-07T00:00:00</FromDate>
              <ToDate>2026-01-30T23:59:00</ToDate></TimePeriod><Name>Service shutdowns</Name>
              <Type>6</Type><Period>2</Period><DaysOfWeek>10</DaysOfWeek><DayWorking>0</DayWorking>
            </Exception></Exceptions>
            <WorkWeeks><WorkWeek><TimePeriod><FromDate>2026-01-06T00:00:00</FromDate>
              <ToDate>2026-01-13T23:59:00</ToDate></TimePeriod><Name>Winter hours</Name>
              <WeekDay><DayType>3</DayType><DayWorking>1</DayWorking><WorkingTimes><WorkingTime>
                <FromTime>14:00:00</FromTime><ToTime>16:00:00</ToTime>
              </WorkingTime></WorkingTimes></WeekDay>
            </WorkWeek></WorkWeeks>
          </Calendar></Calendars>
          <Tasks>
            <Task><UID>1</UID><Name>Prepare</Name><Duration>PT8H0M0S</Duration>
              <Start>2026-01-05T08:00:00</Start><Finish>2026-01-05T17:00:00</Finish>
            </Task>
            <Task><UID>2</UID><Name>Operate</Name><Duration>PT4H0M0S</Duration>
              <Start>2026-01-06T14:00:00</Start><Finish>2026-01-08T10:00:00</Finish>
              <PredecessorLink><PredecessorUID>1</PredecessorUID><Type>1</Type></PredecessorLink>
            </Task>
          </Tasks>
        </Project>"#;
    let imported = mspdi::parse(xml).unwrap();
    let profile = &imported.resources.calendars["Site"];
    assert_eq!(profile.shifts(date(13)), Some([shift(14, 16)].as_slice()));
    assert_eq!(profile.working_on(date(7)), Some(false));
    assert_eq!(profile.working_on(date(12)), None);
    assert_eq!(profile.working_on(date(19)), Some(false));
    assert_eq!(profile.working_on(date(20)), None);
    assert_eq!(profile.working_on(date(21)), Some(false));
    let exported = mspdi::parse(&mspdi::export(&imported).unwrap()).unwrap();
    assert_eq!(
        Schedule::calculate(&exported).unwrap(),
        Schedule::calculate(&imported).unwrap()
    );
}

#[test]
fn project_xml_preserves_daily_and_fixed_date_calendar_recurrence() {
    let day = |year, month, day| NaiveDate::from_ymd_opt(year, month, day).unwrap();
    let exceptions: Vec<_> = [
        ("Alternate days", date(5), date(11), 2, RepeatUnit::Days),
        (
            "Every other month",
            date(15),
            day(2026, 6, 15),
            2,
            RepeatUnit::Months,
        ),
        (
            "Leap day",
            day(2028, 2, 29),
            day(2036, 2, 29),
            4,
            RepeatUnit::Years,
        ),
    ]
    .into_iter()
    .map(|(name, from, through, every, unit)| CalendarException {
        name: name.into(),
        from,
        through,
        repeat: Some(Repeat {
            every,
            unit,
            occurrences: None,
        }),
        shifts: vec![shift(6, 10)],
    })
    .collect();
    let mut plan = Plan::new("Maintenance windows", date(5));
    plan.resources.project_calendar = Some("Maintenance".into());
    plan.resources.calendars.insert(
        "Maintenance".into(),
        WorkingCalendar {
            exceptions: exceptions.clone(),
            ..Default::default()
        },
    );

    let xml = mspdi::export(&plan).unwrap();
    assert!(xml.contains("<Type>7</Type>"));
    let opened = mspdi::parse(&xml).unwrap();
    let profile = &opened.resources.calendars["Maintenance"];
    assert_eq!(profile.exceptions, exceptions);
    for occurrence in [date(7), day(2026, 3, 15), day(2032, 2, 29)] {
        assert_eq!(profile.shifts(occurrence), Some([shift(6, 10)].as_slice()));
    }
    for other_day in [date(6), day(2026, 4, 15), day(2032, 3, 1)] {
        assert_ne!(profile.shifts(other_day), Some([shift(6, 10)].as_slice()));
    }
}

#[test]
fn positional_and_counted_calendar_exceptions_preserve_scheduled_dates() {
    use jacaplan_core::{ConstraintKind, DateConstraint, MonthItem, MonthPosition, Schedule};

    let mut session = session();
    let day = |year, month, day| NaiveDate::from_ymd_opt(year, month, day).unwrap();
    let exact = |month, day_of_month, hour| {
        day(2026, month, day_of_month)
            .and_hms_opt(hour, 0, 0)
            .unwrap()
    };
    let yearly = Repeat {
        every: 1,
        unit: RepeatUnit::YearlyPosition {
            month: 11,
            position: MonthPosition::Fourth,
            item: MonthItem::Thursday,
        },
        occurrences: Some(2),
    };
    let exceptions = vec![
        CalendarException {
            name: "Monthly maintenance".into(),
            from: date(1),
            through: day(2026, 12, 31),
            repeat: Some(Repeat {
                every: 1,
                unit: RepeatUnit::MonthlyPosition {
                    position: MonthPosition::Last,
                    item: MonthItem::Monday,
                },
                occurrences: None,
            }),
            shifts: vec![],
        },
        CalendarException {
            name: "November reduced hours".into(),
            from: date(1),
            through: day(2027, 11, 25),
            repeat: Some(yearly),
            shifts: vec![shift(10, 12)],
        },
        CalendarException {
            name: "Calibration".into(),
            from: date(3),
            through: date(13),
            repeat: Some(Repeat {
                every: 3,
                unit: RepeatUnit::Weekdays,
                occurrences: Some(3),
            }),
            shifts: vec![],
        },
        CalendarException {
            name: "Month-end dispatch".into(),
            from: day(2026, 2, 1),
            through: day(2026, 3, 31),
            repeat: Some(Repeat {
                every: 1,
                unit: RepeatUnit::MonthlyPosition {
                    position: MonthPosition::Last,
                    item: MonthItem::Weekday,
                },
                occurrences: None,
            }),
            shifts: vec![shift(6, 8)],
        },
    ];
    let profile = WorkingCalendar {
        exceptions: exceptions.clone(),
        ..WorkingCalendar::default()
    };
    assert_eq!(yearly.occurrence_date(date(1), 2), Some(day(2027, 11, 25)));
    for day in [5, 8, 13, 26] {
        assert_eq!(profile.working_on(date(day)), Some(false));
    }
    assert_eq!(profile.working_on(date(16)), None);
    session
        .execute(Command::SetCalendars {
            calendars: BTreeMap::from([("Site".into(), profile)]),
            active: Some("Site".into()),
        })
        .unwrap();
    for name in [
        "Calibration follow-up",
        "After maintenance",
        "Holiday coverage",
        "Dispatch",
    ] {
        add(&mut session, name, "1h", &[]);
    }
    for (id, boundary) in [
        (SECOND, at(26, 8)),
        (THIRD, exact(11, 26, 0)),
        (TaskId(4), exact(2, 27, 0)),
    ] {
        session
            .execute(Command::SetTaskRules {
                id,
                constraint: Some(DateConstraint {
                    kind: ConstraintKind::StartNoEarlier,
                    at: boundary,
                }),
                deadline: None,
            })
            .unwrap();
    }
    let starts = session
        .schedule()
        .rows
        .iter()
        .map(|row| row.start.datetime())
        .collect::<Vec<_>>();
    assert_eq!(
        starts,
        [at(6, 8), at(27, 8), exact(11, 26, 10), exact(2, 27, 6)]
    );

    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<MonthItem>7</MonthItem>\n          <MonthPosition>3</MonthPosition>\n          <Month>10</Month>"));
    assert!(xml.contains("<EnteredByOccurrences>1</EnteredByOccurrences>"));
    assert!(xml.contains("<Type>8</Type>"));
    let imported = mspdi::parse(&xml).unwrap();
    assert_eq!(imported.resources.calendars["Site"].exceptions, exceptions);
    assert_eq!(Schedule::calculate(&imported).unwrap(), *session.schedule());
    let dir = tempfile::tempdir().unwrap();
    let native = dir.path().join("recurrence.jplan");
    save_native(&native, session.plan()).unwrap();
    assert!(std::fs::read_to_string(&native).unwrap().contains(&format!(
        r#""version": {}"#,
        jacaplan_formats::NATIVE_VERSION
    )));
    assert_eq!(open_native(&native).unwrap(), *session.plan());
}

#[test]
fn project_xml_occurrence_count_limits_weekday_sets_and_supports_missing_end_dates() {
    let xml = r#"<Project>
      <StartDate>2026-01-05</StartDate><CalendarUID>1</CalendarUID><WeekStartDay>1</WeekStartDay>
      <Calendars><Calendar><UID>1</UID><Name>Site</Name><Exceptions>
        <Exception><EnteredByOccurrences>1</EnteredByOccurrences>
          <TimePeriod><FromDate>2026-01-03T00:00:00</FromDate></TimePeriod>
          <Occurrences>3</Occurrences><Name>Calibration</Name><Type>8</Type><Period>3</Period><DayWorking>0</DayWorking>
        </Exception>
        <Exception><EnteredByOccurrences>1</EnteredByOccurrences>
          <TimePeriod><FromDate>2026-01-07T00:00:00</FromDate><ToDate>2026-01-30T23:59:00</ToDate></TimePeriod>
          <Occurrences>3</Occurrences><Name>Inspections</Name><Type>6</Type><Period>2</Period><DaysOfWeek>10</DaysOfWeek><DayWorking>0</DayWorking>
        </Exception>
        <Exception><TimePeriod><FromDate>2026-01-01T00:00:00</FromDate><ToDate>2026-02-28T23:59:00</ToDate></TimePeriod>
          <Name>Weekend support</Name><Type>5</Type><Period>1</Period><MonthItem>2</MonthItem><MonthPosition>4</MonthPosition>
          <DayWorking>1</DayWorking><WorkingTimes><WorkingTime><FromTime>07:00:00</FromTime><ToTime>09:00:00</ToTime></WorkingTime></WorkingTimes>
        </Exception>
      </Exceptions></Calendar></Calendars>
    </Project>"#;
    let plan = mspdi::parse(xml).unwrap();
    let profile = &plan.resources.calendars["Site"];
    assert_eq!(profile.exceptions[0].through, date(13));
    assert_eq!(profile.exceptions[0].repeat.unwrap().occurrences, Some(3));
    for day in [5, 7, 8, 13, 19, 21] {
        assert_eq!(profile.working_on(date(day)), Some(false));
    }
    for day in [6, 12, 16, 23, 26, 30] {
        assert_eq!(profile.working_on(date(day)), None);
    }
    let february_end = NaiveDate::from_ymd_opt(2026, 2, 28).unwrap();
    assert_eq!(profile.shifts(date(31)), Some([shift(7, 9)].as_slice()));
    assert_eq!(profile.shifts(february_end), Some([shift(7, 9)].as_slice()));
    assert!(
        format!(
            "{:#}",
            mspdi::parse(&xml.replace("<MonthPosition>4", "<MonthPosition>5")).unwrap_err()
        )
        .contains("Invalid calendar MonthPosition")
    );
}

#[test]
fn no_common_shifts_is_a_transactional_validation_error() {
    let mut session = session();
    let mut nights = WorkingCalendar {
        week: std::array::from_fn(|_| Some(vec![])),
        ..Default::default()
    };
    nights.week[0] = Some(vec![shift(20, 22)]);
    let mut morning = WorkingCalendar {
        week: std::array::from_fn(|_| Some(vec![])),
        ..Default::default()
    };
    morning.week[0] = Some(vec![shift(8, 10)]);
    session
        .execute(Command::SetCalendars {
            calendars: BTreeMap::from([("Nights".into(), nights), ("Morning".into(), morning)]),
            active: None,
        })
        .unwrap();
    let mut resource = session.plan().resources.pool[&A].clone();
    resource.planning.base_calendar = Some("Nights".into());
    session.execute(Command::SaveResource(resource)).unwrap();
    add(&mut session, "Work", "2h", &[]);
    let mut settings = crew(&[A]);
    settings.planning.calendar = Some("Morning".into());
    let before = session.plan().clone();
    let error = session
        .execute(Command::SetTaskResources {
            id: FIRST,
            settings,
        })
        .unwrap_err();
    assert!(error.to_string().contains("no working time in common"));
    assert_eq!(session.plan(), &before);
}

#[test]
fn progress_reschedules_remaining_work_without_moving_posted_actuals() {
    let mut session = session();
    add(&mut session, "In progress", "8h", &[]);
    add(&mut session, "Follow-up", "2h", &[FIRST]);
    let mut resource = session.plan().resources.pool[&A].clone();
    resource.standard_rate = 6_000;
    resource.planning.overtime_rate = 9_000;
    session.execute(Command::SaveResource(resource)).unwrap();
    let mut settings = crew(&[A]);
    settings.planning.actual_start = Some(at(5, 8));
    settings.planning.remaining_duration = Some(work("4h"));
    settings.planning.percent_complete = Some(50);
    settings.planning.assignments.insert(
        A,
        AssignmentProgress {
            actual: BTreeMap::from([(
                date(5),
                ActualWork {
                    regular: work("3h"),
                    overtime: work("1h"),
                },
            )]),
            remaining: Some(work("4h")),
            ..Default::default()
        },
    );
    assign(&mut session, FIRST, settings);
    session
        .execute(Command::SetStatus {
            date: Some(date(7)),
            reschedule: jacaplan_core::StatusReschedule::FromStatusDate,
        })
        .unwrap();
    let schedule = session.schedule();
    let timing = &schedule.rows[0];
    assert_eq!(timing.start.datetime(), at(5, 8));
    assert_eq!(timing.actual_start.unwrap().datetime(), at(5, 8));
    assert_eq!(timing.remaining_start.unwrap().datetime(), at(7, 8));
    assert_eq!(timing.finish.datetime(), at(7, 12));
    assert_eq!(timing.percent_complete, 50);
    assert_eq!(timing.actual_duration, work("4h"));
    assert_eq!(timing.duration, work("8h"));
    assert_eq!(schedule.rows[1].start.datetime(), at(7, 13));
    let assignment = &schedule.resources.assignments[&A][0];
    assert_eq!(assignment.actual_work, work("4h"));
    assert_eq!(assignment.remaining_work, work("4h"));
    assert_eq!(assignment.overtime_work, work("1h"));
    assert_eq!(assignment.actual_cost, 27_000);
    assert_eq!(assignment.cost, 51_000);
    assert_eq!(assignment.daily[&date(5)].actual, work("4h"));
    assert_eq!(assignment.daily[&date(7)].work, work("4h"));
    assert!(session.execute(Command::RemoveResource(A)).is_err());
    edit_settings(&mut session, FIRST, |settings| {
        settings.planning.actual_finish = Some(at(5, 12));
        settings.planning.remaining_duration = Some(work("0h"));
        settings.planning.percent_complete = Some(100);
        settings.planning.assignments.get_mut(&A).unwrap().remaining = Some(work("0h"));
    });
    assert_eq!(session.schedule().rows[0].finish.datetime(), at(5, 12));
    assert_eq!(session.schedule().rows[0].remaining_start, None);
    assert_eq!(session.schedule().rows[1].start.datetime(), at(7, 8));
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.schedule().rows[0].finish.datetime(), at(7, 12));
}

#[test]
fn inclusive_status_rescheduling_uses_the_next_shared_period_and_preserves_postings() {
    use jacaplan_core::{Calendar, StatusReschedule, TaskProgressEdit};

    let mut session = session();
    let closed_on = |name: &str, day| WorkingCalendar {
        exceptions: vec![CalendarException {
            name: name.into(),
            from: date(day),
            through: date(day),
            repeat: None,
            shifts: vec![],
        }],
        ..Default::default()
    };
    session
        .execute(Command::SetCalendars {
            calendars: BTreeMap::from([
                ("Site".into(), closed_on("Site closed", 12)),
                ("Field".into(), closed_on("Field closed", 13)),
            ]),
            active: Some("Site".into()),
        })
        .unwrap();
    let mut worker = session.plan().resources.pool[&A].clone();
    worker.calendar = Some(Calendar {
        holidays: BTreeMap::from([(date(14), "Worker unavailable".into())]),
        ..Default::default()
    });
    worker.standard_rate = 6_000;
    session.execute(Command::SaveResource(worker)).unwrap();
    add(&mut session, "Started work", "1d", &[]);
    add(&mut session, "Unstarted work", "2h", &[]);
    add(&mut session, "Completed gate", "0h", &[]);
    add(&mut session, "Outstanding gate", "0h", &[THIRD]);
    let mut started = crew(&[A]);
    started.planning.calendar = Some("Field".into());
    started.planning.actual_start = Some(at(9, 8));
    started.planning.remaining_duration = Some(work("4h"));
    started.planning.assignments.insert(
        A,
        AssignmentProgress {
            actual: BTreeMap::from([(
                date(9),
                ActualWork {
                    regular: work("2h"),
                    overtime: WorkDuration::ZERO,
                },
            )]),
            remaining: Some(work("4h")),
            ..Default::default()
        },
    );
    assign(&mut session, FIRST, started);
    let mut unstarted = crew(&[A]);
    unstarted.planning.calendar = Some("Field".into());
    assign(&mut session, SECOND, unstarted);
    session
        .execute(Command::SetTaskProgress {
            id: THIRD,
            edit: TaskProgressEdit::ActualFinish(Some(at(5, 8))),
        })
        .unwrap();
    session.execute(Command::CaptureBaseline(date(9))).unwrap();
    let before = session.plan().clone();
    session
        .execute(Command::SetStatus {
            date: Some(date(9)),
            reschedule: StatusReschedule::AfterStatusDate,
        })
        .unwrap();
    let schedule = session.schedule();
    assert_eq!(schedule.rows[0].actual_start.unwrap().datetime(), at(9, 8));
    assert_eq!(
        schedule.rows[0].remaining_start.unwrap().datetime(),
        at(15, 8)
    );
    assert_eq!(schedule.rows[1].start.datetime(), at(15, 8));
    assert_eq!(schedule.rows[2].finish.datetime(), at(5, 8));
    assert_eq!(schedule.rows[3].start.datetime(), at(13, 8));
    let assignment = &schedule.resources.assignments[&A][0];
    assert_eq!(assignment.actual_work, work("2h"));
    assert_eq!(assignment.actual_cost, 12_000);
    assert_eq!(assignment.daily[&date(9)].actual, work("2h"));
    assert_eq!(session.plan().resources.tasks, before.resources.tasks);
    assert_eq!(session.plan().baseline, before.baseline);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("inclusive.jplan");
    save_native(&path, session.plan()).unwrap();
    let reopened = Session::new(open_native(&path).unwrap()).unwrap();
    assert_eq!(
        reopened.plan().resources.status_reschedule(),
        StatusReschedule::AfterStatusDate
    );
    assert_eq!(reopened.schedule(), session.schedule());
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &before);
}

#[test]
fn confirming_a_finish_clears_only_remaining_estimates_and_is_one_undo_step() {
    use jacaplan_core::{PlanError, TaskProgressEdit};

    let mut session = session();
    add(&mut session, "Supplier readiness review", "1d", &[]);
    let mut worker = session.plan().resources.pool[&A].clone();
    worker.standard_rate = 6_000;
    worker.planning.overtime_rate = 9_000;
    session.execute(Command::SaveResource(worker)).unwrap();
    let actual = BTreeMap::from([(
        date(5),
        ActualWork {
            regular: work("3h"),
            overtime: work("1h"),
        },
    )]);
    let mut settings = crew(&[A]);
    settings.planning.actual_start = Some(at(5, 8));
    settings.planning.remaining_duration = Some(work("4h"));
    settings.planning.assignments.insert(
        A,
        AssignmentProgress {
            actual: actual.clone(),
            remaining: Some(work("4h")),
            overtime: work("1h"),
            ..Default::default()
        },
    );
    assign(&mut session, FIRST, settings);
    session.execute(Command::CaptureBaseline(date(5))).unwrap();
    let before = session.plan().clone();

    let mut finish = Command::SetTaskProgress {
        id: FIRST,
        edit: TaskProgressEdit::ActualFinish(Some(at(5, 12))),
    };
    assert!(
        matches!(session.execute(finish.clone()), Err(PlanError::FinishWithRemainingForecast {
        task: FIRST, duration: Some(duration), assignments: 1,
    }) if duration == work("4h"))
    );
    assert_eq!(session.plan(), &before);
    finish.confirm_clear_forecast(FIRST);
    session.execute(finish).unwrap();
    let timing = &session.schedule().rows[0];
    assert_eq!(timing.actual_finish.unwrap().datetime(), at(5, 12));
    assert_eq!(timing.remaining_start, None);
    assert_eq!(timing.percent_complete, 100);
    let saved = &session.plan().resources.tasks[&FIRST];
    assert_eq!(saved.planning.remaining_duration, None);
    assert_eq!(saved.planning.assignments[&A].remaining, None);
    assert_eq!(saved.planning.assignments[&A].overtime, WorkDuration::ZERO);
    assert_eq!(saved.planning.assignments[&A].actual, actual);
    assert_eq!(session.schedule().resources.actual_cost, 27_000);
    assert_eq!(session.plan().baseline, before.baseline);
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &before);
}

#[test]
fn assignment_actuals_and_overtime_round_trip_without_moving_the_forecast() {
    use jacaplan_core::{RateDetail, RateUnit, Schedule};

    let mut session = session();
    let mut worker = session.plan().resources.pool[&A].clone();
    worker.standard_rate = 6_000;
    worker.planning.overtime_rate = 9_000;
    worker.planning.rates.insert(
        RateTable::B,
        BTreeMap::from([
            (
                NaiveDate::from_ymd_opt(1984, 1, 1)
                    .unwrap()
                    .and_hms_opt(0, 0, 0)
                    .unwrap(),
                Rates {
                    standard: 6_000,
                    overtime: 9_000,
                    per_use: 2_000,
                    ..Rates::default()
                },
            ),
            (
                at(5, 9),
                Rates {
                    standard: 8_000,
                    overtime: 10_000,
                    ..Rates::default()
                },
            ),
            (
                at(5, 14),
                Rates {
                    standard: 10_000,
                    overtime: 11_250,
                    overtime_detail: RateDetail {
                        fraction: 750,
                        display_unit: RateUnit::Week,
                    },
                    ..Rates::default()
                },
            ),
        ]),
    );
    session.execute(Command::SaveResource(worker)).unwrap();
    let mut inspector = session.plan().resources.pool[&B].clone();
    inspector.standard_rate = 5_000;
    inspector.planning.accrual = Accrual::Finish;
    session.execute(Command::SaveResource(inspector)).unwrap();
    add(&mut session, "Install", "7h", &[]);
    add(&mut session, "Inspect", "4h", &[]);

    let mut installation = crew(&[A]);
    installation.planning.actual_start = Some(at(5, 8));
    installation.planning.remaining_duration = Some(work("5h"));
    installation.planning.percent_complete = Some(29);
    installation.planning.assignments.insert(
        A,
        AssignmentProgress {
            actual: BTreeMap::from([(
                date(5),
                ActualWork {
                    regular: work("90m"),
                    overtime: work("30m"),
                },
            )]),
            actual_start: Some(at(5, 8)),
            actual_stop: Some(at(5, 10)),
            resume: Some(at(5, 13)),
            remaining: Some(work("6h")),
            overtime: work("1h"),
            rate_table: RateTable::B,
            ..Default::default()
        },
    );
    assign(&mut session, FIRST, installation);

    let mut inspection = crew(&[B]);
    inspection.planning.actual_start = Some(at(5, 8));
    inspection.planning.actual_finish = Some(at(5, 12));
    inspection.planning.remaining_duration = Some(work("0h"));
    inspection.planning.percent_complete = Some(100);
    inspection.planning.assignments.insert(
        B,
        AssignmentProgress {
            actual: BTreeMap::from([(
                date(5),
                ActualWork {
                    regular: work("4h"),
                    ..Default::default()
                },
            )]),
            actual_start: Some(at(5, 8)),
            actual_stop: Some(at(5, 12)),
            actual_finish: Some(at(5, 12)),
            remaining: Some(work("0h")),
            ..Default::default()
        },
    );
    assign(&mut session, SECOND, inspection);

    let schedule = session.schedule();
    assert_eq!(
        schedule.rows[0].remaining_start.unwrap().datetime(),
        at(5, 13)
    );
    assert_eq!(schedule.rows[0].finish.datetime(), at(6, 9));
    assert_eq!(schedule.rows[1].finish.datetime(), at(5, 12));
    let posted = &schedule.resources.assignments[&A][0];
    assert_eq!(posted.daily[&date(5)].actual, work("2h"));
    assert_eq!(posted.actual_cost, 17_500);
    assert_eq!(posted.cost, 76_751);
    assert_eq!(posted.daily[&date(5)].cost, 55_500);
    assert_eq!(posted.daily[&date(6)].cost, 21_251);
    assert_eq!(posted.actual_overtime_cost, 5_000);
    assert_eq!(posted.remaining_overtime_cost, 11_251);
    assert_eq!(posted.remaining_work, work("6h"));
    assert_eq!(posted.overtime_work, work("90m"));
    assert_eq!(schedule.resources.assignments[&B][0].actual_cost, 20_000);

    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<ActualOvertimeWork>PT0H30M0S</ActualOvertimeWork>"));
    assert!(xml.contains("<TimephasedData>\n        <Type>3</Type>"));
    assert!(xml.contains("<CostRateTable>1</CostRateTable>"));
    assert!(xml.contains("<CostPerUse>2000</CostPerUse>"));
    assert!(xml.contains("<OvertimeRate>112.50750</OvertimeRate>"));
    assert!(xml.contains("<OvertimeRateFormat>4</OvertimeRateFormat>"));
    let imported = mspdi::parse(&xml).unwrap();
    assert_eq!(&imported, session.plan());
    assert_eq!(&Schedule::calculate(&imported).unwrap(), schedule);

    let path = tempfile::tempdir().unwrap();
    let native = path.path().join("tracked.jplan");
    save_native(&native, &imported).unwrap();
    assert_eq!(open_native(&native).unwrap(), imported);

    let (tasks, assignments) = xml.split_once("  <Assignments>").unwrap();
    let bad_assignments = assignments.replacen(
        "<ActualOvertimeWork>PT0H30M0S</ActualOvertimeWork>",
        "<ActualOvertimeWork>PT0H40M0S</ActualOvertimeWork>",
        1,
    );
    let bad = format!("{tasks}  <Assignments>{bad_assignments}");
    assert!(format!("{:#}", mspdi::parse(&bad).unwrap_err()).contains("timephased work totals"));
}

fn conflict() -> Session {
    let mut session = session();
    add(&mut session, "Unassigned prep", "2h", &[]);
    add(&mut session, "Protected booking", "2h", &[FIRST]);
    add(&mut session, "Flexible work", "6h", &[]);
    let mut blocker = crew(&[A]);
    blocker.planning.priority = 1000;
    assign(&mut session, SECOND, blocker);
    assign(&mut session, THIRD, crew(&[A, B]));
    session
}

#[test]
fn protected_tasks_stay_contiguous_in_the_same_run_that_allows_splits() {
    for independent in [false, true] {
        let mut session = conflict();
        let options = LevelOptions {
            split: true,
            independent,
            ..Default::default()
        };
        let (_, unprotected) = session
            .preview(Command::ApplyLeveling(options.clone()))
            .unwrap();
        if independent {
            assert!(
                !unprotected.resources.assignments[&A][1]
                    .leveling_splits
                    .is_empty()
            );
        } else {
            assert!(!unprotected.rows[2].split_gaps.is_empty());
        }
        session
            .execute(Command::SetTaskLevelingProtection {
                id: THIRD,
                protect: true,
            })
            .unwrap();
        let before = session.plan().clone();
        let (_, preview) = session
            .preview(Command::ApplyLeveling(options.clone()))
            .unwrap();
        assert_eq!(session.plan(), &before);
        assert!(
            preview.resources.assignments[&A][1]
                .leveling_splits
                .is_empty()
        );
        assert!(preview.rows[2].split_gaps.is_empty());
        session.execute(Command::ApplyLeveling(options)).unwrap();
        assert!(session.plan().task_rules[&THIRD].prevent_leveling_split);
        let xml = mspdi::export(session.plan()).unwrap();
        assert!(mspdi::parse(&xml).unwrap().task_rules[&THIRD].prevent_leveling_split);
        session.execute(Command::Undo).unwrap();
        assert_eq!(session.plan(), &before);
    }
}

#[test]
fn scoped_leveling_can_preserve_slack_or_split_individual_assignments() {
    let mut session = conflict();
    let baseline = session.schedule().finish;
    session
        .execute(Command::ApplyLeveling(LevelOptions {
            scope: LevelScope::Tasks(BTreeSet::from([THIRD])),
            within_slack: true,
            split: true,
            ..Default::default()
        }))
        .unwrap();
    assert_eq!(session.schedule().finish, baseline);
    assert!(!session.schedule().resources.overallocations.is_empty());

    session
        .execute(Command::ApplyLeveling(LevelOptions {
            scope: LevelScope::Resources(BTreeSet::from([A])),
            split: true,
            independent: true,
            ..Default::default()
        }))
        .unwrap();
    let schedule = session.schedule();
    assert!(schedule.resources.overallocations.is_empty());
    assert_eq!(schedule.rows[1].start.datetime(), at(5, 10));
    assert_eq!(schedule.rows[2].start.datetime(), at(5, 8));
    assert_eq!(schedule.rows[2].finish.datetime(), at(5, 17));
    let crew_b = &schedule.resources.assignments[&B][0];
    assert_eq!(crew_b.start.datetime(), at(5, 8));
    assert_eq!(crew_b.finish.datetime(), at(5, 15));
    let segments = &schedule.rows[2].work_segments;
    assert_eq!(segments.last().unwrap().1.datetime(), at(5, 17));
    assert!(schedule.rows[2].split_gaps.is_empty());
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<?jacaplan-leveling-pauses"));
    let mut imported = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(imported.schedule().resources, schedule.resources);
    assert!(imported.schedule().rows[2].split_gaps.is_empty());
    assert_eq!(
        imported.plan().resources.tasks[&THIRD].planning.assignments[&A]
            .leveling_splits
            .len(),
        1
    );
    imported.execute(Command::LevelResources(false)).unwrap();
    assert!(!imported.plan().has_leveling());
    assert!(!imported.schedule().resources.overallocations.is_empty());
    assert_eq!(&imported.schedule().resources.assignments[&B][0], crew_b);

    let standard = xml
        .lines()
        .filter(|line| !line.starts_with("<?jacaplan-leveling-pauses"))
        .collect::<Vec<_>>()
        .join("\n");
    // The electrician's schedule is inferable from its dates and work even if only the machinist has a profile.
    let (header, body) = standard.split_once("<Assignments>").unwrap();
    let mut without_peer_profile = format!("{header}<Assignments>");
    for block in body.split_inclusive("</Assignment>") {
        if block.contains("<ResourceUID>2</ResourceUID>") {
            let (before, following) = block.split_once("<TimephasedData>").unwrap();
            without_peer_profile.push_str(&before.replace("<WorkContour>8</WorkContour>", ""));
            without_peer_profile.push_str(following.rsplit_once("</TimephasedData>").unwrap().1);
        } else {
            without_peer_profile.push_str(block);
        }
    }
    for source in [standard, without_peer_profile] {
        let mut external = Session::new(mspdi::parse(&source).unwrap()).unwrap();
        let planned = &external.plan().resources.tasks[&THIRD].planning;
        assert!(planned.splits.is_empty());
        assert!(planned.assignments[&A].leveling_splits.is_empty());
        assert_eq!(
            planned.assignments[&A].splits,
            schedule.resources.assignments[&A][1].leveling_splits
        );
        assert_eq!(
            external.schedule().resources.assignments[&A][1].remaining_work_segments,
            schedule.resources.assignments[&A][1].remaining_work_segments
        );
        let reopened = mspdi::parse(&mspdi::export(external.plan()).unwrap()).unwrap();
        assert_eq!(reopened, *external.plan());
        let before = external.schedule().clone();
        external.execute(Command::LevelResources(false)).unwrap();
        assert_eq!(*external.schedule(), before);
    }

    session
        .execute(Command::ApplyLeveling(LevelOptions {
            split: true,
            ..Default::default()
        }))
        .unwrap();
    assert!(session.schedule().resources.overallocations.is_empty());
    let segments = &session.schedule().rows[2].work_segments;
    assert_eq!(segments[0].1.datetime(), at(5, 10));
    assert_eq!(segments[1].0.datetime(), at(5, 13));
    let gaps = &session.schedule().rows[2].split_gaps;
    assert_eq!(gaps.len(), 1);
    assert_eq!(gaps[0].0.datetime(), at(5, 10));
    assert_eq!(gaps[0].1.datetime(), at(5, 13));
    let xml = mspdi::export(session.plan()).unwrap();
    let imported = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(imported.schedule().rows[2].split_gaps, *gaps);
    assert_eq!(
        imported.plan().resources.tasks[&THIRD]
            .planning
            .leveling_splits
            .len(),
        1
    );

    edit_settings(&mut session, THIRD, |settings| {
        settings.task_type = TaskType::FixedDuration
    });
    let timing = &session.schedule().rows[2];
    assert_eq!(timing.finish.datetime(), at(5, 17));
    assert_eq!(timing.remaining_duration, work("6h"));
    assert!(session.schedule().resources.overallocations.is_empty());
}

#[test]
fn project_xml_exchanges_ordinary_assignment_delays_in_working_minutes() {
    for from_finish in [false, true] {
        let mut session = session();
        add(&mut session, "Install equipment", "6h", &[]);
        let mut settings = crew(&[A, B]);
        settings.planning.assignments.insert(
            B,
            AssignmentProgress {
                start_delay_minutes: 240,
                remaining: Some(work("2h")),
                ..Default::default()
            },
        );
        assign(&mut session, FIRST, settings);
        if from_finish {
            session
                .execute(Command::SetProjectAnchor {
                    finish: Some(at(5, 15)),
                })
                .unwrap();
        }
        assert_eq!(session.schedule().rows[0].start.datetime(), at(5, 8));
        assert_eq!(session.schedule().rows[0].finish.datetime(), at(5, 15));
        assert_eq!(
            session.schedule().resources.assignments[&B][0]
                .start
                .datetime(),
            at(5, 13)
        );
        let xml = mspdi::export(session.plan()).unwrap();
        assert!(xml.contains("<Delay>2400</Delay>"));
        let without_remaining_fields = xml
            .lines()
            .filter(|line| !line.contains("<RemainingWork>"))
            .collect::<Vec<_>>()
            .join("\n");
        let parsed = mspdi::parse(&without_remaining_fields).unwrap();
        let path = tempfile::tempdir().unwrap();
        let native = path.path().join("delayed-worker.jplan");
        save_native(&native, &parsed).unwrap();
        let mut reopened = Session::new(open_native(&native).unwrap()).unwrap();
        let before = reopened.schedule().clone();
        assert_eq!(before.resources, session.schedule().resources);
        assert!(!reopened.plan().has_leveling());
        reopened.execute(Command::LevelResources(false)).unwrap();
        assert_eq!(*reopened.schedule(), before);
        assert_eq!(
            reopened.plan().resources.tasks[&FIRST].planning.assignments[&B].start_delay_minutes,
            240
        );

        let invalid = xml.replace("<Delay>2400</Delay>", "<Delay>2401</Delay>");
        assert!(
            format!("{:#}", mspdi::parse(&invalid).unwrap_err())
                .contains("assignment Delay exceeds minute precision")
        );
    }
}

#[test]
fn clearing_an_assignment_leveling_delay_keeps_its_start_delay() {
    let mut session = session();
    add(&mut session, "Inspect equipment", "2h", &[]);
    let mut settings = crew(&[A]);
    settings.planning.assignments.insert(
        A,
        AssignmentProgress {
            start_delay_minutes: 60,
            leveling_delay_minutes: 60,
            ..Default::default()
        },
    );
    assign(&mut session, FIRST, settings);
    let xml = mspdi::export(session.plan()).unwrap();
    let mut imported = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(imported.schedule().rows[0].start.datetime(), at(5, 8));
    assert_eq!(
        imported.schedule().resources.assignments[&A][0]
            .start
            .datetime(),
        at(5, 10)
    );
    imported.execute(Command::LevelResources(false)).unwrap();
    let row = &imported.schedule().resources.assignments[&A][0];
    assert_eq!(row.start_delay_minutes, 60);
    assert_eq!(row.leveling_delay_minutes, 0);
    assert_eq!(row.start.datetime(), at(5, 9));
    assert_eq!(row.finish.datetime(), at(5, 11));
}

#[test]
fn finish_date_leveling_moves_lower_priority_work_and_its_predecessor_earlier() {
    let mut session = session();
    add(&mut session, "Priority booking", "4h", &[]);
    add(&mut session, "Prepare work", "2h", &[]);
    add(&mut session, "Flexible work", "4h", &[SECOND]);
    let mut booking = crew(&[A]);
    booking.planning.priority = 800;
    assign(&mut session, FIRST, booking);
    assign(&mut session, THIRD, crew(&[A]));
    session
        .execute(Command::SetProjectAnchor {
            finish: Some(at(7, 17)),
        })
        .unwrap();
    let original = session.schedule().clone();
    assert_eq!(original.rows[2].start.datetime(), at(7, 13));
    assert!(!original.resources.overallocations.is_empty());

    session
        .execute(Command::ApplyLeveling(LevelOptions {
            within_slack: true,
            ..Default::default()
        }))
        .unwrap();
    assert!(!session.schedule().resources.overallocations.is_empty());
    assert_eq!(session.schedule().start, original.start);

    session
        .execute(Command::ApplyLeveling(LevelOptions::default()))
        .unwrap();
    let leveled = session.schedule().clone();
    assert!(leveled.resources.overallocations.is_empty());
    assert_eq!(leveled.finish, original.finish);
    assert_eq!(leveled.rows[0].start.datetime(), at(7, 13));
    assert_eq!(leveled.rows[1].start.datetime(), at(6, 15));
    assert_eq!(leveled.rows[1].finish.datetime(), at(6, 17));
    assert_eq!(leveled.rows[2].start.datetime(), at(7, 8));
    assert_eq!(leveled.rows[2].finish.datetime(), at(7, 12));
    assert!(leveled.rows[2].leveling_delay);
    assert!(!leveled.rows[2].dependency_conflict);
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<LevelingDelay>-3000</LevelingDelay>"));
    assert!(xml.contains("<LevelingDelayFormat>4</LevelingDelayFormat>"));
    let mut imported = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(imported.plan().leveling_delay_minutes(THIRD), -300);
    assert_eq!(imported.schedule().rows[1].start, leveled.rows[1].start);
    assert_eq!(imported.schedule().rows[2].finish, leveled.rows[2].finish);
    assert_eq!(imported.schedule().resources, leveled.resources);
    imported.execute(Command::LevelResources(false)).unwrap();
    assert!(!imported.plan().has_leveling());
    assert_eq!(imported.schedule().rows[2].start, original.rows[2].start);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("finish-date-leveled.jplan");
    save_native(&path, session.plan()).unwrap();
    let reopened = Session::new(open_native(&path).unwrap()).unwrap();
    assert_eq!(*reopened.schedule(), leveled);
    session.execute(Command::LevelResources(false)).unwrap();
    assert_eq!(*session.schedule(), original);
    session.execute(Command::Undo).unwrap();
    assert_eq!(*session.schedule(), leveled);
    session
        .execute(Command::SetProjectAnchor { finish: None })
        .unwrap();
    assert!(!session.plan().resources.leveled);
}

#[test]
fn project_xml_preserves_elapsed_leveling_delays_across_the_weekend() {
    let mut plan = session().plan().clone();
    plan.start = date(9);
    let mut session = Session::new(plan).unwrap();
    add(&mut session, "Crew work", "2h", &[]);
    add(&mut session, "Workshop booking", "1d", &[]);
    add(&mut session, "Review", "1h", &[FIRST]);
    let mut booking = crew(&[A]);
    booking.planning.priority = 750;
    assign(&mut session, FIRST, crew(&[A]));
    assign(&mut session, SECOND, booking);
    session
        .execute(Command::ApplyLeveling(LevelOptions::default()))
        .unwrap();
    let expected = session.schedule();
    assert_eq!(expected.rows[0].start.datetime(), at(12, 8));
    assert_eq!(expected.rows[2].start.datetime(), at(12, 10));

    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<Priority>750</Priority>"));
    assert!(xml.contains("<LevelingDelay>43200</LevelingDelay>"));
    let xml = xml.replace(
        "<LevelingDelayFormat>4</LevelingDelayFormat>",
        "<LevelingDelayFormat>8</LevelingDelayFormat>",
    );
    let imported = mspdi::parse(&xml).unwrap();
    assert_eq!(imported.leveling_delay_minutes(FIRST), 4320);
    assert_eq!(imported.resources.tasks[&SECOND].planning.priority, 750);
    assert!(imported.has_leveling());
    let dir = tempfile::tempdir().unwrap();
    let native = dir.path().join("imported-leveling.jplan");
    save_native(&native, &imported).unwrap();
    let mut reopened = Session::new(open_native(&native).unwrap()).unwrap();
    assert_eq!(
        reopened.schedule().resources.total_cost,
        expected.resources.total_cost
    );
    assert!(reopened.schedule().resources.overallocations.is_empty());
    assert_eq!(reopened.schedule().rows[2].start, expected.rows[2].start);

    let subminute = xml.replace(
        "<LevelingDelay>43200</LevelingDelay>",
        "<LevelingDelay>43201</LevelingDelay>",
    );
    assert!(
        mspdi::parse(&subminute)
            .unwrap_err()
            .to_string()
            .contains("exceeds minute precision")
    );
    let wrong_direction = xml.replace(
        "<LevelingDelay>43200</LevelingDelay>",
        "<LevelingDelay>-43200</LevelingDelay>",
    );
    assert!(
        mspdi::parse(&wrong_direction)
            .unwrap_err()
            .to_string()
            .contains("schedule direction")
    );
    reopened.execute(Command::LevelResources(false)).unwrap();
    assert_eq!(reopened.schedule().rows[0].start.datetime(), at(9, 8));
    assert_eq!(reopened.schedule().rows[2].start.datetime(), at(9, 10));
    reopened.execute(Command::Undo).unwrap();
    assert_eq!(reopened.plan().leveling_delay_minutes(FIRST), 4320);
    reopened
        .execute(Command::SetProjectAnchor {
            finish: Some(at(12, 17)),
        })
        .unwrap();
    assert!(!reopened.plan().has_leveling());
}

#[test]
fn project_xml_preserves_working_time_delays_on_individual_assignments() {
    for from_finish in [false, true] {
        let mut session = session();
        add(&mut session, "Protected resource booking", "4h", &[]);
        add(&mut session, "Two-person crew", "4h", &[]);
        let mut booking = crew(&[A]);
        booking.planning.priority = 1000;
        assign(&mut session, FIRST, booking);
        assign(&mut session, SECOND, crew(&[A, B]));
        if from_finish {
            session
                .execute(Command::SetProjectAnchor {
                    finish: Some(at(5, 17)),
                })
                .unwrap();
        }
        session
            .execute(Command::ApplyLeveling(LevelOptions {
                independent: true,
                ..Default::default()
            }))
            .unwrap();
        let expected = session.schedule();
        let delay = if from_finish { -240 } else { 240 };
        let moved = &expected.resources.assignments[&A][1];
        let booked = &expected.resources.assignments[&B][0];
        assert_eq!(moved.leveling_delay_minutes, delay);
        assert_eq!(moved.work, work("4h"));
        assert_eq!(booked.work, work("4h"));
        assert_eq!(
            moved.start.datetime(),
            at(5, if from_finish { 8 } else { 13 })
        );
        assert_eq!(
            booked.start.datetime(),
            at(5, if from_finish { 13 } else { 8 })
        );
        assert_eq!(expected.rows[1].leveling_offset_minutes, 0);
        assert!(expected.resources.overallocations.is_empty());
        let xml = mspdi::export(session.plan()).unwrap();
        assert!(xml.contains(&format!("<LevelingDelay>{}</LevelingDelay>", delay * 10)));
        assert!(xml.contains("<LevelingDelayFormat>3</LevelingDelayFormat>"));
        assert_eq!(xml.matches("<LevelingDelay>").count(), 1);

        let xml = xml.replace(
            "<LevelingDelayFormat>3</LevelingDelayFormat>",
            "<LevelingDelayFormat>7</LevelingDelayFormat>",
        );
        let imported = mspdi::parse(&xml).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let native = dir.path().join("leveled-assignment.jplan");
        save_native(&native, &imported).unwrap();
        let mut reopened = Session::new(open_native(&native).unwrap()).unwrap();
        assert!(reopened.plan().has_leveling());
        assert_eq!(reopened.schedule().resources, expected.resources);
        assert_eq!(
            reopened.schedule().rows[1].work_segments,
            expected.rows[1].work_segments
        );

        reopened.execute(Command::LevelResources(false)).unwrap();
        assert!(!reopened.plan().has_leveling());
        let crew_start = reopened.schedule().rows[1].start.datetime();
        assert_eq!(crew_start, at(5, if from_finish { 13 } else { 8 }));
        assert_eq!(
            reopened.schedule().resources.assignments[&A][1].work,
            work("4h")
        );
        assert!(!reopened.schedule().resources.overallocations.is_empty());
        reopened.execute(Command::Undo).unwrap();
        assert_eq!(reopened.schedule().resources, expected.resources);
    }
}

#[test]
fn project_xml_applies_an_assignment_delay_after_a_whole_task_delay() {
    let mut session = session();
    add(&mut session, "Two work assignments", "2h", &[]);
    assign(&mut session, FIRST, crew(&[A, B]));
    let mut plan = session.plan().clone();
    plan.task_rules
        .entry(FIRST)
        .or_default()
        .leveling_delay_minutes = 60;
    plan.resources
        .tasks
        .get_mut(&FIRST)
        .unwrap()
        .planning
        .assignments
        .entry(A)
        .or_default()
        .leveling_delay_minutes = 60;
    let imported = Session::new(mspdi::parse(&mspdi::export(&plan).unwrap()).unwrap()).unwrap();
    let schedule = imported.schedule();
    assert_eq!(
        schedule.resources.assignments[&A][0].start.datetime(),
        at(5, 10)
    );
    assert_eq!(
        schedule.resources.assignments[&A][0].finish.datetime(),
        at(5, 12)
    );
    assert_eq!(
        schedule.resources.assignments[&B][0].start.datetime(),
        at(5, 9)
    );
    assert_eq!(
        schedule.resources.assignments[&B][0].finish.datetime(),
        at(5, 11)
    );
    assert_eq!(schedule.rows[0].leveling_offset_minutes, 60);
    assert_eq!(
        schedule.resources.assignments[&A][0].leveling_delay_minutes,
        60
    );
}

#[test]
fn finish_date_leveling_supports_group_splits_and_independent_assignments() {
    use jacaplan_core::{ConstraintKind, DateConstraint};

    let mut session = session();
    add(&mut session, "Pinned booking", "1h", &[]);
    add(&mut session, "Flexible crew", "3h", &[]);
    add(&mut session, "Reference work", "1d", &[]);
    assign(&mut session, FIRST, crew(&[A]));
    assign(&mut session, SECOND, crew(&[A, B]));
    session
        .execute(Command::SetProjectAnchor {
            finish: Some(at(7, 17)),
        })
        .unwrap();
    session
        .execute(Command::SetTaskRules {
            id: FIRST,
            constraint: Some(DateConstraint {
                kind: ConstraintKind::MustStart,
                at: at(7, 14),
            }),
            deadline: None,
        })
        .unwrap();

    for independent in [false, true] {
        session
            .execute(Command::ApplyLeveling(LevelOptions {
                scope: LevelScope::Resources(BTreeSet::from([A])),
                within_slack: true,
                split: true,
                independent,
                ..LevelOptions::default()
            }))
            .unwrap();
        let schedule = session.schedule();
        assert!(schedule.resources.overallocations.is_empty());
        assert_eq!(schedule.start.unwrap().datetime(), at(7, 8));
        assert_eq!(schedule.rows[0].start.datetime(), at(7, 14));
        assert_eq!(schedule.rows[1].start.datetime(), at(7, 13));
        assert_eq!(schedule.rows[1].finish.datetime(), at(7, 17));
        assert_eq!(schedule.rows[1].split_gaps.len(), usize::from(!independent));
        if !independent {
            let (pause, resume) = schedule.rows[1].split_gaps[0];
            assert_eq!(
                (pause.datetime(), resume.datetime()),
                (at(7, 14), at(7, 15))
            );
        }
        let b = &schedule.resources.assignments[&B][0];
        assert_eq!(b.start.datetime(), at(7, if independent { 14 } else { 13 }));
        assert_eq!(b.finish.datetime(), at(7, 17));
        assert_eq!(b.work, work("3h"));
        let xml = mspdi::export(session.plan()).unwrap();
        let check = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
        assert_eq!(
            check.schedule().rows[1].split_gaps,
            schedule.rows[1].split_gaps
        );
        assert_eq!(check.schedule().resources, schedule.resources);
    }
}

#[test]
fn project_xml_keeps_manual_and_leveling_splits_separate_when_clearing_leveling() {
    use jacaplan_core::{ConstraintKind, DateConstraint, TaskSplit};

    let mut session = session();
    add(&mut session, "Protected booking", "1h", &[]);
    add(&mut session, "Crew work", "6h", &[]);
    assign(&mut session, FIRST, crew(&[A]));
    assign(&mut session, SECOND, crew(&[A]));
    session
        .execute(Command::SetTaskRules {
            id: FIRST,
            constraint: Some(DateConstraint {
                kind: ConstraintKind::MustStart,
                at: at(5, 14),
            }),
            deadline: None,
        })
        .unwrap();
    let manual = TaskSplit {
        pause: at(5, 10),
        resume: at(5, 11),
    };
    let leveled = TaskSplit {
        pause: at(5, 14),
        resume: at(5, 15),
    };
    session
        .execute(Command::SetTaskSplits {
            id: SECOND,
            splits: vec![manual],
        })
        .unwrap();
    session
        .execute(Command::ApplyLeveling(LevelOptions {
            split: true,
            ..Default::default()
        }))
        .unwrap();
    let expected = session.schedule();
    assert_eq!(expected.rows[1].finish.datetime(), at(5, 17));
    assert_eq!(expected.rows[1].leveling_splits, [leveled]);
    let xml = mspdi::export(session.plan()).unwrap();
    let parsed = mspdi::parse(&xml).unwrap();
    assert_eq!(parsed.resources.tasks[&SECOND].planning.splits, [manual]);
    assert_eq!(
        parsed.resources.tasks[&SECOND].planning.leveling_splits,
        [leveled]
    );

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("imported-leveling-pauses.jplan");
    save_native(&path, &parsed).unwrap();
    let mut reopened = Session::new(open_native(&path).unwrap()).unwrap();
    assert_eq!(
        reopened.schedule().rows[1].split_gaps,
        expected.rows[1].split_gaps
    );
    reopened.execute(Command::LevelResources(false)).unwrap();
    assert!(!reopened.plan().has_leveling());
    assert_eq!(
        reopened.plan().resources.tasks[&SECOND].planning.splits,
        [manual]
    );
    assert_eq!(reopened.schedule().rows[1].finish.datetime(), at(5, 16));
    assert_eq!(reopened.schedule().rows[1].split_gaps.len(), 1);
    reopened.execute(Command::Undo).unwrap();
    assert_eq!(
        reopened.schedule().rows[1].split_gaps,
        expected.rows[1].split_gaps
    );

    let standard_only = xml
        .lines()
        .filter(|line| !line.starts_with("<?jacaplan-leveling-pauses"))
        .collect::<Vec<_>>()
        .join("\n");
    let without_source = Session::new(mspdi::parse(&standard_only).unwrap()).unwrap();
    assert!(!without_source.plan().has_leveling());
    assert_eq!(
        without_source.plan().resources.tasks[&SECOND]
            .planning
            .splits,
        [manual, leveled]
    );
    assert_eq!(
        without_source.schedule().rows[1].split_gaps,
        expected.rows[1].split_gaps
    );
}

#[test]
fn finish_date_leveling_respects_dated_capacity_and_reports_unresolved_overloads() {
    let mut session = session();
    add(&mut session, "Crew window", "1h", &[]);
    assign(&mut session, FIRST, crew(&[A]));
    let mut resource = session.plan().resources.pool[&A].clone();
    resource.planning.capacity.push(CapacityPeriod {
        from: date(7),
        through: date(7),
        units: 0,
    });
    session
        .execute(Command::SaveResource(resource.clone()))
        .unwrap();
    session
        .execute(Command::SetProjectAnchor {
            finish: Some(at(7, 17)),
        })
        .unwrap();
    for (split, independent) in [(false, false), (true, false), (true, true)] {
        session
            .execute(Command::ApplyLeveling(LevelOptions {
                split,
                independent,
                ..Default::default()
            }))
            .unwrap();
        assert_eq!(session.plan().finish_anchor, Some(at(7, 17)));
        assert_eq!(session.schedule().rows[0].start.datetime(), at(6, 16));
        assert_eq!(session.schedule().rows[0].finish.datetime(), at(6, 17));
        assert!(session.schedule().resources.overallocations.is_empty());
    }
    resource.planning.capacity.clear();
    resource.max_units = FULL_UNITS / 2;
    session.execute(Command::SaveResource(resource)).unwrap();
    for (split, independent) in [(false, false), (true, false), (true, true)] {
        session
            .execute(Command::ApplyLeveling(LevelOptions {
                split,
                independent,
                ..Default::default()
            }))
            .unwrap();
        assert_eq!(session.schedule().rows[0].start.datetime(), at(7, 16));
        assert!(!session.schedule().resources.overallocations.is_empty());
    }
}

#[test]
fn finish_date_leveling_keeps_a_finish_link_with_lag_satisfied() {
    use jacaplan_core::{Dependency, Link, LinkType};

    let mut session = session();
    add(&mut session, "Priority booking", "1h", &[]);
    add(&mut session, "Prepare work", "1h", &[]);
    session
        .execute(Command::AddLinked {
            after: None,
            name: "Flexible work".into(),
            duration: "1h".parse().unwrap(),
            predecessors: vec![Dependency {
                predecessor: SECOND,
                link: Link {
                    kind: LinkType::FinishFinish,
                    lag: 60,
                    ..Default::default()
                },
            }],
        })
        .unwrap();
    let mut booking = crew(&[A]);
    booking.planning.priority = 800;
    assign(&mut session, FIRST, booking);
    assign(&mut session, THIRD, crew(&[A]));
    session
        .execute(Command::SetProjectAnchor {
            finish: Some(at(7, 17)),
        })
        .unwrap();
    session
        .execute(Command::ApplyLeveling(LevelOptions::default()))
        .unwrap();
    let schedule = session.schedule();
    assert!(schedule.resources.overallocations.is_empty());
    assert_eq!(schedule.rows[1].finish.datetime(), at(7, 15));
    assert_eq!(schedule.rows[2].finish.datetime(), at(7, 16));
    assert!(!schedule.rows[2].dependency_conflict);
}

#[test]
fn rate_tables_overtime_and_accrual_are_costed_on_the_correct_dates() {
    let mut session = session();
    add(&mut session, "Machine repair", "12h", &[]);
    let mut resource = session.plan().resources.pool[&A].clone();
    resource.planning.rates.insert(
        RateTable::B,
        BTreeMap::from([
            (
                at(5, 0),
                Rates {
                    standard: 6_000,
                    overtime: 9_000,
                    per_use: 2_000,
                    ..Default::default()
                },
            ),
            (
                at(6, 0),
                Rates {
                    standard: 12_000,
                    overtime: 18_000,
                    per_use: 3_000,
                    ..Default::default()
                },
            ),
        ]),
    );
    session
        .execute(Command::SaveResource(resource.clone()))
        .unwrap();
    let mut settings = crew(&[A]);
    settings.planning.assignments.insert(
        A,
        AssignmentProgress {
            overtime: work("2h"),
            rate_table: RateTable::B,
            ..Default::default()
        },
    );
    assign(&mut session, FIRST, settings);
    let assignment = &session.schedule().resources.assignments[&A][0];
    assert_eq!(assignment.cost, 110_000);
    assert_eq!(assignment.finish.datetime(), at(6, 10));
    assert_eq!(assignment.work, work("12h"));
    assert_eq!(assignment.daily[&date(5)].cost, 50_000);
    assert_eq!(assignment.daily[&date(6)].cost, 60_000);
    resource.planning.accrual = Accrual::Finish;
    session
        .execute(Command::SaveResource(resource.clone()))
        .unwrap();
    let assignment = &session.schedule().resources.assignments[&A][0];
    assert_eq!(assignment.daily[&date(5)].cost, 0);
    assert_eq!(assignment.daily[&date(6)].cost, 110_000);
    resource.planning.accrual = Accrual::Start;
    session.execute(Command::SaveResource(resource)).unwrap();
    let assignment = &session.schedule().resources.assignments[&A][0];
    assert_eq!(assignment.daily[&date(5)].cost, 110_000);
    assert_eq!(assignment.daily[&date(6)].cost, 0);
    let xml = mspdi::export(session.plan()).unwrap();
    let opened = mspdi::parse(&xml).unwrap();
    assert_eq!(
        jacaplan_core::Schedule::calculate(&opened).unwrap(),
        *session.schedule()
    );
}

#[test]
fn actual_dates_may_predate_the_planned_project_start() {
    let mut session = session();
    add(&mut session, "Early work", "2h", &[]);
    let mut settings = crew(&[A]);
    let start = NaiveDate::from_ymd_opt(2026, 1, 2)
        .unwrap()
        .and_hms_opt(8, 0, 0)
        .unwrap();
    let finish = start + chrono::Duration::hours(2);
    settings.planning.actual_start = Some(start);
    settings.planning.actual_finish = Some(finish);
    assign(&mut session, FIRST, settings);
    assert_eq!(session.schedule().rows[0].start.datetime(), start);
    assert_eq!(session.schedule().rows[0].finish.datetime(), finish);
    assert_eq!(session.schedule().rows[0].actual_duration, work("2h"));
}

#[test]
fn gantt_boundaries_follow_the_project_anchor_and_protect_fixed_dates_and_actuals() {
    use jacaplan_core::{ConstraintKind::*, DateConstraint, TaskProgressEdit};

    for (anchor, finish, kind) in [
        (None, false, StartNoEarlier),
        (None, true, FinishNoEarlier),
        (Some(at(12, 17)), false, StartNoLater),
        (Some(at(12, 17)), true, FinishNoLater),
    ] {
        let mut session = session();
        add(&mut session, "Review", "1d", &[]);
        session
            .execute(Command::SetProjectAnchor { finish: anchor })
            .unwrap();
        let boundary = if finish { at(8, 17) } else { at(8, 8) };
        let date_edit = |at| Command::SetGanttDate {
            id: FIRST,
            finish,
            at,
        };
        session.execute(date_edit(Some(boundary))).unwrap();
        assert_eq!(
            session.plan().constraint(FIRST),
            Some(DateConstraint { kind, at: boundary })
        );
        assert!(!session.schedule().rows[0].manual_start);
        assert!(!session.schedule().rows[0].manual_finish);
        let fixed = DateConstraint {
            kind: MustStart,
            at: at(8, 8),
        };
        session
            .execute(Command::SetTaskRules {
                id: FIRST,
                constraint: Some(fixed),
                deadline: None,
            })
            .unwrap();
        assert!(session.execute(date_edit(Some(boundary))).is_err());
        session.execute(date_edit(None)).unwrap();
        assert_eq!(session.plan().constraint(FIRST), Some(fixed));
    }

    let mut session = session();
    add(&mut session, "In progress", "1d", &[]);
    session
        .execute(Command::SetTaskProgress {
            id: FIRST,
            edit: TaskProgressEdit::ActualStart(Some(at(5, 8))),
        })
        .unwrap();
    session
        .execute(Command::SetGanttDate {
            id: FIRST,
            finish: true,
            at: Some(at(7, 17)),
        })
        .unwrap();
    assert_eq!(
        session.schedule().rows[0].actual_start.unwrap().datetime(),
        at(5, 8)
    );
}

#[test]
fn manual_dates_drive_assignments_and_successors_and_can_be_cleared() {
    let mut session = session();
    add(&mut session, "Prepare", "4h", &[]);
    add(&mut session, "Install", "2h", &[FIRST]);
    assign(&mut session, FIRST, crew(&[A]));

    session
        .execute(Command::SetTaskDate {
            id: FIRST,
            finish: false,
            at: Some(at(6, 9)),
        })
        .unwrap();
    assert_eq!(session.schedule().rows[0].start.datetime(), at(6, 9));
    assert_eq!(session.schedule().rows[0].finish.datetime(), at(6, 14));
    assert_eq!(session.schedule().rows[1].start.datetime(), at(6, 14));

    session
        .execute(Command::SetTaskDate {
            id: FIRST,
            finish: true,
            at: Some(at(6, 16)),
        })
        .unwrap();
    assert_eq!(session.schedule().rows[0].finish.datetime(), at(6, 16));
    assert_eq!(session.schedule().rows[0].duration, work("6h"));
    assert_eq!(
        session.schedule().resources.assignments[&A][0].work,
        work("6h")
    );
    assert_eq!(session.schedule().rows[1].start.datetime(), at(6, 16));
    session.execute(Command::LevelResources(true)).unwrap();
    assert_eq!(session.schedule().rows[0].finish.datetime(), at(6, 16));

    let before = session.plan().clone();
    assert!(
        session
            .execute(Command::SetTaskDate {
                id: FIRST,
                finish: true,
                at: Some(at(6, 8))
            })
            .is_err()
    );
    assert_eq!(session.plan(), &before);

    session
        .execute(Command::SetTaskDate {
            id: FIRST,
            finish: true,
            at: None,
        })
        .unwrap();
    session
        .execute(Command::SetTaskDate {
            id: FIRST,
            finish: false,
            at: None,
        })
        .unwrap();
    assert_eq!(session.schedule().rows[0].start.datetime(), at(5, 8));
    assert_eq!(session.schedule().rows[0].finish.datetime(), at(5, 12));
    session
        .execute(Command::SetTaskDate {
            id: SECOND,
            finish: false,
            at: Some(at(5, 10)),
        })
        .unwrap();
    assert_eq!(session.schedule().rows[1].start.datetime(), at(5, 10));
    assert!(session.schedule().rows[1].dependency_conflict);
    assert!(
        session
            .plan()
            .explain_start(&session.schedule().rows[1])
            .contains("before this predecessor")
    );
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.schedule().rows[1].start.datetime(), at(5, 13));
}

#[test]
fn project_xml_date_pins_reopen_as_editable_inputs_with_a_standard_schedule() {
    use jacaplan_core::{ConstraintKind, TaskMode, TaskSplit};

    let mut session = session();
    add(&mut session, "Pinned start", "4h", &[]);
    add(&mut session, "Pinned finish", "2h", &[FIRST]);
    add(&mut session, "Pinned split", "5h", &[SECOND]);
    assign(&mut session, FIRST, crew(&[A]));
    assign(
        &mut session,
        THIRD,
        TaskResources {
            task_type: TaskType::FixedDuration,
            work: Some(work("6h")),
            ..crew(&[B])
        },
    );
    for (id, finish, point) in [
        (FIRST, false, at(6, 9)),
        (SECOND, true, at(7, 10)),
        (THIRD, false, at(8, 9)),
        (THIRD, true, at(8, 16)),
    ] {
        session
            .execute(Command::SetTaskDate {
                id,
                finish,
                at: Some(point),
            })
            .unwrap();
    }
    session
        .execute(Command::SetTaskSplits {
            id: THIRD,
            splits: vec![TaskSplit {
                pause: at(8, 11),
                resume: at(8, 14),
            }],
        })
        .unwrap();
    let original = session.schedule();
    assert_eq!(original.rows[1].duration, work("5h"));
    assert_eq!(original.rows[2].duration, work("4h"));
    assert_eq!(original.resources.assignments[&B][0].units, Some(15_000));

    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<SaveVersion>14</SaveVersion>"));
    assert!(xml.contains("<ConstraintType>2</ConstraintType>"));
    assert!(xml.contains("<ConstraintType>3</ConstraintType>"));
    assert!(xml.contains("<ManualStart>2026-01-08T09:00:00</ManualStart>"));
    assert!(xml.contains("<ManualFinish>2026-01-08T16:00:00</ManualFinish>"));
    let mut restored = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(restored.schedule(), original);
    for (index, id) in [FIRST, SECOND, THIRD].into_iter().enumerate() {
        assert_eq!(
            restored.plan().tasks[index].duration_input(),
            session.plan().tasks[index].duration_input()
        );
        assert_eq!(
            restored.plan().resources.tasks[&id],
            session.plan().resources.tasks[&id]
        );
    }
    restored
        .execute(Command::SetTaskDate {
            id: SECOND,
            finish: true,
            at: None,
        })
        .unwrap();
    assert_eq!(restored.schedule().rows[1].finish.datetime(), at(6, 16));
    restored.execute(Command::Undo).unwrap();
    assert_eq!(restored.schedule(), original);

    let standard = xml
        .lines()
        .filter(|line| !line.starts_with("<?jacaplan-task-date-pins"))
        .collect::<Vec<_>>()
        .join("\n");
    let standard = Session::new(mspdi::parse(&standard).unwrap()).unwrap();
    assert_eq!(
        standard.plan().constraint(FIRST).unwrap().kind,
        ConstraintKind::MustStart
    );
    assert_eq!(
        standard.plan().constraint(SECOND).unwrap().kind,
        ConstraintKind::MustFinish
    );
    assert_eq!(standard.schedule().rows[2].mode, TaskMode::Manual);
    for (plain, original) in standard.schedule().rows.iter().zip(&original.rows) {
        assert_eq!(
            (plain.start, plain.finish, plain.duration),
            (original.start, original.finish, original.duration)
        );
        assert_eq!(plain.split_gaps, original.split_gaps);
    }
    assert_eq!(
        standard.schedule().resources.assignments[&B][0].work,
        work("6h")
    );

    let changed = xml.replacen("<Units>1.5000</Units>", "<Units>1.6000</Units>", 1);
    assert_ne!(changed, xml);
    assert!(
        format!("{:#}", mspdi::parse(&changed).unwrap_err()).contains("assignment units differ")
    );
}

#[test]
fn project_xml_preserves_dormant_date_pins_and_independent_constraints() {
    use jacaplan_core::{ConstraintKind, DateConstraint, TaskMode, TaskSplit};

    let mut session = session();
    add(&mut session, "Dormant pin", "4h", &[]);
    add(&mut session, "Pinned with a constraint", "3h", &[]);
    session
        .execute(Command::SetTaskDate {
            id: FIRST,
            finish: false,
            at: Some(at(6, 9)),
        })
        .unwrap();
    session
        .execute(Command::SetTaskSplits {
            id: FIRST,
            splits: vec![TaskSplit {
                pause: at(6, 11),
                resume: at(6, 14),
            }],
        })
        .unwrap();
    session
        .execute(Command::SetTaskActive {
            id: FIRST,
            active: false,
        })
        .unwrap();
    let constraint = DateConstraint {
        kind: ConstraintKind::StartNoEarlier,
        at: at(5, 8),
    };
    session
        .execute(Command::SetTaskRules {
            id: SECOND,
            constraint: Some(constraint),
            deadline: Some(at(8, 17)),
        })
        .unwrap();
    session
        .execute(Command::SetTaskDate {
            id: SECOND,
            finish: false,
            at: Some(at(7, 8)),
        })
        .unwrap();

    let xml = mspdi::export(session.plan()).unwrap();
    let mut imported = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert!(!imported.schedule().rows[0].active);
    assert_eq!(imported.schedule().rows[1].mode, TaskMode::Automatic);
    assert_eq!(imported.plan().constraint(SECOND), Some(constraint));
    assert_eq!(imported.plan().deadline(SECOND), Some(at(8, 17)));
    imported
        .execute(Command::SetTaskActive {
            id: FIRST,
            active: true,
        })
        .unwrap();
    assert_eq!(imported.schedule().rows[0].start.datetime(), at(6, 9));
    assert_eq!(
        imported.schedule().rows[0].split_gaps[0].1.datetime(),
        at(6, 14)
    );
    imported
        .execute(Command::SetTaskDate {
            id: SECOND,
            finish: false,
            at: None,
        })
        .unwrap();
    assert_eq!(imported.schedule().rows[1].start.datetime(), at(5, 8));
}

#[test]
fn project_xml_keeps_a_split_and_finish_pin_on_a_started_task() {
    use jacaplan_core::{TaskProgressEdit, TaskSplit};

    let mut session = session();
    add(&mut session, "Started installation", "16h", &[]);
    session
        .execute(Command::SetTaskProgress {
            id: FIRST,
            edit: TaskProgressEdit::Percent(Some(50)),
        })
        .unwrap();
    session
        .execute(Command::SetTaskDate {
            id: FIRST,
            finish: true,
            at: Some(at(7, 14)),
        })
        .unwrap();
    session
        .execute(Command::SetTaskSplits {
            id: FIRST,
            splits: vec![TaskSplit {
                pause: at(6, 10),
                resume: at(6, 14),
            }],
        })
        .unwrap();
    assert_eq!(session.schedule().rows[0].actual_duration, work("8h"));
    let xml = mspdi::export(session.plan()).unwrap();
    let restored = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(restored.schedule(), session.schedule());
    assert_eq!(
        restored.plan().resources.tasks[&FIRST],
        session.plan().resources.tasks[&FIRST]
    );
}

#[test]
fn project_xml_round_trips_elapsed_date_pins_in_a_finish_anchored_plan() {
    use jacaplan_core::{DurationBasis, TaskMode};

    let mut session = session();
    session
        .execute(Command::SetProjectAnchor {
            finish: Some(at(9, 17)),
        })
        .unwrap();
    session
        .execute(Command::AddLinked {
            after: None,
            name: "Elapsed hold".into(),
            duration: "12eh".parse().unwrap(),
            predecessors: Vec::new(),
        })
        .unwrap();
    add(&mut session, "Release", "0h", &[FIRST]);
    session
        .execute(Command::SetTaskDate {
            id: FIRST,
            finish: false,
            at: Some(at(8, 20)),
        })
        .unwrap();
    session
        .execute(Command::SetTaskDate {
            id: FIRST,
            finish: true,
            at: Some(at(9, 10)),
        })
        .unwrap();
    session
        .execute(Command::SetTaskDate {
            id: SECOND,
            finish: true,
            at: Some(at(9, 15)),
        })
        .unwrap();
    let xml = mspdi::export(session.plan()).unwrap();
    let imported = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(imported.plan().finish_anchor, Some(at(9, 17)));
    assert_eq!(imported.schedule(), session.schedule());
    assert_eq!(imported.plan().tasks[0].duration, work("12h"));
    let elapsed = &imported.schedule().rows[0];
    assert_eq!(elapsed.duration_basis, DurationBasis::Elapsed);
    assert_eq!(elapsed.duration, work("14h"));
    assert_eq!(elapsed.mode, TaskMode::Automatic);
    assert_eq!(imported.schedule().rows[1].start.datetime(), at(9, 15));
    assert!(xml.contains("<HonorConstraints>1</HonorConstraints>"));
}

#[test]
fn pinned_milestone_xml_keeps_dated_actual_costs_without_work() {
    use jacaplan_core::AssignmentActualCosts;

    let mut session = session();
    session
        .execute(Command::SaveResource(Resource::new(
            ResourceId(0),
            "Permit fee",
            ResourceKind::Cost,
        )))
        .unwrap();
    let fee = ResourceId(3);
    add(&mut session, "Permit", "0h", &[]);
    edit_settings(&mut session, FIRST, |settings| {
        settings
            .assignments
            .insert(fee, AssignmentAmount::Cost(1_000));
    });
    session
        .execute(Command::SetTaskDate {
            id: FIRST,
            finish: false,
            at: Some(at(7, 8)),
        })
        .unwrap();
    session
        .execute(Command::SetManualActualCosts(true))
        .unwrap();
    session
        .execute(Command::SetAssignmentActualCosts {
            task: FIRST,
            resource: fee,
            costs: Some(AssignmentActualCosts {
                by_date: [(date(7), 500)].into(),
                ..Default::default()
            }),
        })
        .unwrap();
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<Type>6</Type>"));
    let imported = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(
        imported.schedule().resources.assignments[&fee][0].actual_cost,
        500
    );
    assert_eq!(
        imported.schedule().resources.assignments[&fee][0].daily[&date(7)].actual_cost,
        500
    );
    assert_eq!(imported.schedule(), session.schedule());
}

#[test]
fn manual_split_moves_work_and_survives_reopen() {
    use jacaplan_core::TaskSplit;

    let mut session = session();
    add(&mut session, "Workshop", "6h", &[]);
    add(&mut session, "Install", "2h", &[FIRST]);
    assign(&mut session, FIRST, crew(&[A]));
    let gap = TaskSplit {
        pause: at(5, 10),
        resume: at(5, 14),
    };
    session
        .execute(Command::SetTaskSplits {
            id: FIRST,
            splits: vec![gap],
        })
        .unwrap();

    let timing = &session.schedule().rows[0];
    assert_eq!(timing.start.datetime(), at(5, 8));
    assert_eq!(timing.finish.datetime(), at(6, 9));
    assert_eq!(timing.duration, work("6h"));
    assert_eq!(timing.work_segments[0].1.datetime(), gap.pause);
    assert_eq!(timing.work_segments[1].0.datetime(), gap.resume);
    assert_eq!(session.schedule().rows[1].start.datetime(), at(6, 9));
    let assignment = &session.schedule().resources.assignments[&A][0];
    assert_eq!(assignment.daily[&date(5)].work, work("5h"));
    assert_eq!(assignment.daily[&date(6)].work, work("1h"));

    let before = session.schedule().clone();
    let overlapping = TaskSplit {
        pause: at(5, 9),
        resume: at(5, 11),
    };
    assert!(
        session
            .execute(Command::SetTaskSplits {
                id: FIRST,
                splits: vec![gap, overlapping]
            })
            .is_err()
    );
    assert_eq!(session.schedule(), &before);

    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("split.jplan");
    save_native(&path, session.plan()).unwrap();
    assert!(std::fs::read_to_string(&path).unwrap().contains(&format!(
        r#""version": {}"#,
        jacaplan_formats::NATIVE_VERSION
    )));
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<WorkContour>8</WorkContour>"));
    assert!(xml.contains("<Value>PT0H0M0S</Value>"));
    assert_eq!(mspdi::parse(&xml).unwrap(), *session.plan());
    let tampered = xml
        .replacen("<Value>PT2H0M0S</Value>", "<Value>PT1H59M0S</Value>", 1)
        .replacen("<Value>PT3H0M0S</Value>", "<Value>PT3H1M0S</Value>", 1);
    assert!(
        mspdi::parse(&tampered)
            .unwrap_err()
            .to_string()
            .contains("timephased work or a split differs")
    );
    let reopened = Session::new(open_native(&path).unwrap()).unwrap();
    assert_eq!(reopened.schedule(), &before);

    session
        .execute(Command::SetTaskSplits {
            id: FIRST,
            splits: vec![],
        })
        .unwrap();
    assert_eq!(session.schedule().rows[0].finish.datetime(), at(5, 15));
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.schedule(), &before);
}

#[test]
fn unassigned_split_keeps_duration_and_pinned_finish_holds_its_date() {
    use jacaplan_core::TaskSplit;

    let mut session = session();
    add(&mut session, "Survey", "6h", &[]);
    session
        .execute(Command::SetTaskSplits {
            id: FIRST,
            splits: vec![TaskSplit {
                pause: at(5, 10),
                resume: at(5, 14),
            }],
        })
        .unwrap();
    let row = &session.schedule().rows[0];
    assert_eq!(row.duration, work("6h"));
    assert_eq!(row.finish.datetime(), at(6, 9));
    assert_eq!(row.work_segments[0].1.datetime(), at(5, 10));
    assert_eq!(row.work_segments[1].0.datetime(), at(5, 14));

    session
        .execute(Command::SetTaskDate {
            id: FIRST,
            finish: true,
            at: Some(at(5, 17)),
        })
        .unwrap();
    let row = &session.schedule().rows[0];
    assert_eq!(row.duration, work("5h"));
    assert_eq!(row.finish.datetime(), at(5, 17));
}

#[test]
fn automatic_bar_drags_set_a_revisable_lower_bound_and_follow_predecessors() {
    use jacaplan_core::{ConstraintKind::StartNoEarlier, DateConstraint, TaskMode};

    let mut session = session();
    add(&mut session, "Supply", "1d", &[]);
    add(&mut session, "Install", "2h", &[FIRST]);
    let deadline = Some(at(12, 17));
    session
        .execute(Command::SetTaskRules {
            id: SECOND,
            constraint: None,
            deadline,
        })
        .unwrap();
    let drag = |start| Command::MoveTaskBar { id: SECOND, start };
    let original = session.plan().clone();
    session.execute(drag(at(7, 10))).unwrap();
    assert_eq!(
        session.plan().constraint(SECOND),
        Some(DateConstraint {
            kind: StartNoEarlier,
            at: at(7, 10),
        })
    );
    assert_eq!(session.plan().deadline(SECOND), deadline);
    let row = &session.schedule().rows[1];
    assert_eq!(row.mode, TaskMode::Automatic);
    assert!(!row.manual_start && !row.manual_finish);
    assert_eq!(row.start.datetime(), at(7, 10));
    assert_eq!(row.finish.datetime(), at(7, 12));
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &original);
    session.execute(Command::Redo).unwrap();

    let supply = |days| Command::Edit {
        id: FIRST,
        name: "Supply".into(),
        duration: work(days),
        predecessors: vec![],
    };
    session.execute(supply("3d")).unwrap();
    assert_eq!(session.schedule().rows[1].start.datetime(), at(8, 8));
    assert!(!session.schedule().rows[1].dependency_conflict);
    session.execute(drag(at(6, 10))).unwrap();
    assert_eq!(session.plan().constraint(SECOND).unwrap().at, at(6, 10));
    assert_eq!(session.schedule().rows[1].start.datetime(), at(8, 8));
    session.execute(supply("1d")).unwrap();
    assert_eq!(session.schedule().rows[1].start.datetime(), at(6, 10));
    session
        .execute(Command::SetGanttDate {
            id: SECOND,
            finish: false,
            at: None,
        })
        .unwrap();
    assert_eq!(session.plan().constraint(SECOND), None);
    assert_eq!(session.schedule().rows[1].start.datetime(), at(6, 8));
}

#[test]
fn dragged_start_can_be_cleared_after_reopening_a_finish_anchored_plan() {
    let mut session = session();
    add(&mut session, "Review", "1d", &[]);
    session
        .execute(Command::SetProjectAnchor {
            finish: Some(at(12, 17)),
        })
        .unwrap();
    session
        .execute(Command::MoveTaskBar {
            id: FIRST,
            start: at(8, 10),
        })
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("review.jplan");
    save_native(&path, session.plan()).unwrap();
    let mut reopened = Session::new(open_native(&path).unwrap()).unwrap();
    let constraint = reopened.plan().constraint(FIRST).unwrap();
    assert_eq!(
        constraint.kind,
        jacaplan_core::ConstraintKind::StartNoEarlier
    );
    assert_eq!(constraint.at, at(8, 10));
    reopened
        .execute(Command::SetGanttDate {
            id: FIRST,
            finish: false,
            at: None,
        })
        .unwrap();
    assert_eq!(reopened.plan().constraint(FIRST), None);
}

#[test]
fn moving_automatic_milestones_releases_old_date_pins_and_protects_fixed_constraints() {
    use jacaplan_core::{ConstraintKind, DateConstraint};
    let mut session = session();
    add(&mut session, "Gate", "0d", &[]);
    session
        .execute(Command::SetTaskDate {
            id: FIRST,
            finish: false,
            at: Some(at(6, 10)),
        })
        .unwrap();
    let pinned = session.plan().clone();
    let drag = Command::MoveTaskBar {
        id: FIRST,
        start: at(7, 10),
    };
    session.execute(drag.clone()).unwrap();
    let row = &session.schedule().rows[0];
    assert!(!row.manual_start && !row.manual_finish);
    assert_eq!(row.start.datetime(), at(7, 10));
    assert_eq!(row.start, row.finish);
    assert_eq!(
        session.plan().constraint(FIRST).unwrap().kind,
        ConstraintKind::StartNoEarlier
    );
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &pinned);
    session.execute(Command::Undo).unwrap();

    let fixed = DateConstraint {
        kind: ConstraintKind::MustStart,
        at: at(6, 10),
    };
    session
        .execute(Command::SetTaskRules {
            id: FIRST,
            constraint: Some(fixed),
            deadline: None,
        })
        .unwrap();
    assert!(session.execute(drag).is_err());
    assert_eq!(session.plan().constraint(FIRST), Some(fixed));
}

#[test]
fn manual_bar_drag_moves_both_dates_without_creating_a_constraint() {
    use jacaplan_core::ManualSchedule;
    let mut session = session();
    add(&mut session, "Booking", "2h", &[]);
    session
        .execute(Command::SetManualSchedule {
            id: FIRST,
            schedule: Some(ManualSchedule::from_timing(&session.schedule().rows[0])),
        })
        .unwrap();
    session
        .execute(Command::MoveTaskBar {
            id: FIRST,
            start: at(7, 9),
        })
        .unwrap();
    let manual = session.plan().manual_schedule(FIRST).unwrap();
    assert_eq!(manual.date(false), Some(at(7, 9)));
    assert_eq!(manual.date(true), Some(at(7, 11)));
    assert_eq!(session.plan().constraint(FIRST), None);
}

#[test]
fn bar_moves_shift_splits_and_resizes_recalculate_assignment_work() {
    use jacaplan_core::TaskSplit;

    let mut session = session();
    add(&mut session, "Repair", "6h", &[]);
    add(&mut session, "Accept", "2h", &[FIRST]);
    let mut settings = crew(&[A]);
    settings.work = Some(work("6h"));
    assign(&mut session, FIRST, settings);
    session
        .execute(Command::SetTaskSplits {
            id: FIRST,
            splits: vec![TaskSplit {
                pause: at(5, 10),
                resume: at(5, 14),
            }],
        })
        .unwrap();
    session
        .execute(Command::MoveTaskBar {
            id: FIRST,
            start: at(6, 8),
        })
        .unwrap();
    assert_eq!(
        session.plan().resources.tasks[&FIRST].planning.splits[0].pause,
        at(6, 10)
    );
    assert_eq!(session.schedule().rows[0].finish.datetime(), at(7, 9));
    assert_eq!(
        session.schedule().resources.assignments[&A][0].work,
        work("6h")
    );

    session
        .execute(Command::ResizeTaskBar {
            id: FIRST,
            finish: true,
            at: at(6, 17),
        })
        .unwrap();
    assert_eq!(session.schedule().rows[0].finish.datetime(), at(6, 17));
    assert_eq!(
        session.schedule().resources.assignments[&A][0].work,
        work("5h")
    );
    assert_eq!(session.schedule().rows[1].start.datetime(), at(7, 8));

    session
        .execute(Command::ResizeTaskBar {
            id: FIRST,
            finish: false,
            at: at(6, 9),
        })
        .unwrap();
    assert_eq!(session.schedule().rows[0].start.datetime(), at(6, 9));
    assert_eq!(
        session.schedule().resources.assignments[&A][0].work,
        work("4h")
    );
    assert_eq!(
        session.plan().resources.tasks[&FIRST].assignments[&A],
        AssignmentAmount::WorkUnits(FULL_UNITS)
    );
    assert_eq!(session.plan().tasks[0].duration, work("4h"));
    session.execute(Command::Undo).unwrap();
    assert_eq!(
        session.schedule().resources.assignments[&A][0].work,
        work("5h")
    );
}

#[test]
fn moving_and_resizing_one_segment_preserves_its_neighbors() {
    use jacaplan_core::TaskSplit;

    let mut session = session();
    add(&mut session, "Bench work", "8h", &[]);
    add(&mut session, "Accept", "2h", &[FIRST]);
    assign(&mut session, FIRST, crew(&[A]));
    session
        .execute(Command::SetTaskSplits {
            id: FIRST,
            splits: vec![
                TaskSplit {
                    pause: at(5, 10),
                    resume: at(5, 14),
                },
                TaskSplit {
                    pause: at(5, 15),
                    resume: at(6, 10),
                },
            ],
        })
        .unwrap();
    let ranges = |session: &Session| {
        session.schedule().rows[0]
            .bar_segments()
            .map(|(from, to)| (from.datetime(), to.datetime()))
            .collect::<Vec<_>>()
    };
    let before = ranges(&session);
    assert_eq!(
        before,
        [
            (at(5, 8), at(5, 10)),
            (at(5, 14), at(5, 15)),
            (at(6, 10), at(6, 16))
        ]
    );

    session
        .execute(Command::MoveTaskSegment {
            id: FIRST,
            segment: 1,
            start: at(5, 11),
        })
        .unwrap();
    assert_eq!(
        ranges(&session),
        [before[0], (at(5, 11), at(5, 12)), before[2]]
    );
    assert_eq!(
        session.schedule().resources.assignments[&A][0].work,
        work("8h")
    );
    let moved = session.plan().clone();
    let overlap = session.execute(Command::MoveTaskSegment {
        id: FIRST,
        segment: 1,
        start: at(6, 10),
    });
    assert!(overlap.unwrap_err().to_string().contains("overlapping"));
    assert_eq!(session.plan(), &moved);

    session
        .execute(Command::MoveTaskSegment {
            id: FIRST,
            segment: 2,
            start: at(7, 8),
        })
        .unwrap();
    assert_eq!(
        ranges(&session),
        [before[0], (at(5, 11), at(5, 12)), (at(7, 8), at(7, 14))]
    );
    assert_eq!(session.schedule().rows[1].start.datetime(), at(7, 14));
    session.execute(Command::Undo).unwrap();
    assert_eq!(
        ranges(&session),
        [before[0], (at(5, 11), at(5, 12)), before[2]]
    );

    let half_hour = chrono::Duration::minutes(30);
    let resized_start = at(5, 10) + half_hour;
    let resized_finish = at(5, 13) + half_hour;
    for (finish, at, expected_work) in [
        (false, resized_start, work("8.5h")),
        (true, resized_finish, work("9h")),
    ] {
        session
            .execute(Command::ResizeTaskSegment {
                id: FIRST,
                segment: 1,
                finish,
                at,
            })
            .unwrap();
        assert_eq!(session.schedule().rows[0].duration, expected_work);
        assert_eq!(
            session.schedule().resources.assignments[&A][0].work,
            expected_work
        );
    }
    let resized = [before[0], (resized_start, resized_finish), before[2]];
    assert_eq!(ranges(&session), resized);
    let overlap = session.execute(Command::ResizeTaskSegment {
        id: FIRST,
        segment: 1,
        finish: true,
        at: at(6, 11),
    });
    assert!(overlap.unwrap_err().to_string().contains("overlapping"));
    let zero_work = session.execute(Command::ResizeTaskSegment {
        id: FIRST,
        segment: 1,
        finish: false,
        at: resized_finish,
    });
    assert!(zero_work.is_err());
    assert_eq!(ranges(&session), resized);

    session
        .execute(Command::ResizeTaskSegment {
            id: FIRST,
            segment: 2,
            finish: true,
            at: at(6, 17),
        })
        .unwrap();
    assert_eq!(
        ranges(&session),
        [resized[0], resized[1], (before[2].0, at(6, 17))]
    );
    assert_eq!(session.schedule().rows[1].start.datetime(), at(7, 8));
    session.execute(Command::Undo).unwrap();
    assert_eq!(ranges(&session), resized);
}

#[test]
fn typed_links_use_both_task_edges_and_count_lag_in_working_minutes() {
    let mut session = session();
    add(&mut session, "Prepare", "4h", &[]);
    for (text, start, finish) in [
        ("1FS+2h", at(5, 15), at(5, 17)),
        ("1SS+2h", at(5, 10), at(5, 12)),
        ("1FF+1h", at(5, 11), at(5, 14)),
        ("1SF+5h", at(5, 11), at(5, 14)),
        ("1FS-2h", at(5, 10), at(5, 12)),
    ] {
        let dependency: jacaplan_core::Dependency = text.parse().unwrap();
        assert_eq!(dependency.to_string(), text);
        session
            .execute(Command::AddLinked {
                after: None,
                name: text.into(),
                duration: work("2h").into(),
                predecessors: vec![dependency],
            })
            .unwrap();
        let timing = session.schedule().rows.last().unwrap();
        assert_eq!(timing.start.datetime(), start, "{text} start");
        assert_eq!(timing.finish.datetime(), finish, "{text} finish");
        assert!(session.plan().explain_start(timing).contains(text));
    }
    assert!(session.schedule().rows[0].critical());
    assert!(session.schedule().rows[1].critical());
    assert_eq!(session.schedule().rows[2].slack, Some(work("4h")));
    let before = session.plan().clone();
    let cycle = session.execute(Command::EditLinked {
        id: FIRST,
        name: "Prepare".into(),
        duration: None,
        dates: None,
        predecessors: vec!["2SF-1h".parse().unwrap()],
    });
    assert!(
        cycle
            .unwrap_err()
            .to_string()
            .contains("Circular dependencies")
    );
    assert_eq!(&before, session.plan());
    session.execute(Command::Remove(FIRST)).unwrap();
    assert!(session.plan().task_rules.is_empty());
}

#[test]
fn date_rules_protect_work_and_show_predecessor_and_deadline_conflicts() {
    use jacaplan_core::{ConstraintKind::*, DateConstraint};

    let mut session = session();
    add(&mut session, "Prepare", "6h", &[]);
    add(&mut session, "Test", "2h", &[FIRST]);
    for (kind, at, start, finish, date_conflict, link_conflict) in [
        (
            StartNoEarlier,
            at(6, 10),
            at(6, 10),
            at(6, 12),
            false,
            false,
        ),
        (
            FinishNoEarlier,
            at(6, 11),
            at(6, 9),
            at(6, 11),
            false,
            false,
        ),
        (StartNoLater, at(5, 14), at(5, 15), at(5, 17), true, false),
        (FinishNoLater, at(5, 16), at(5, 15), at(5, 17), true, false),
        (MustStart, at(5, 10), at(5, 10), at(5, 12), false, true),
        (MustFinish, at(5, 12), at(5, 10), at(5, 12), false, true),
    ] {
        session
            .execute(Command::SetTaskRules {
                id: SECOND,
                constraint: Some(DateConstraint { kind, at }),
                deadline: None,
            })
            .unwrap();
        let row = &session.schedule().rows[1];
        assert_eq!(row.start.datetime(), start, "{kind} start");
        assert_eq!(row.finish.datetime(), finish, "{kind} finish");
        assert_eq!(row.duration, work("2h"));
        assert_eq!(row.constraint_conflict, date_conflict, "{kind}");
        assert_eq!(row.dependency_conflict, link_conflict, "{kind}");
        if date_conflict {
            assert!(row.negative_slack);
        }
    }
    session
        .execute(Command::SetTaskRules {
            id: SECOND,
            constraint: None,
            deadline: Some(at(5, 16)),
        })
        .unwrap();
    let row = &session.schedule().rows[1];
    assert_eq!(row.finish.datetime(), at(5, 17));
    assert_eq!(row.slack, Some(work("1h")));
    assert!(row.deadline_missed && row.critical());
    assert!(session.schedule().rows[0].negative_slack);
    assert!(
        session
            .plan()
            .explain_start(row)
            .contains("misses the deadline")
    );
}

#[test]
fn an_impossible_deadline_propagates_working_slack_before_project_start() {
    let mut session = session();
    add(&mut session, "Prepare", "2d", &[]);
    add(&mut session, "Build", "2d", &[FIRST]);
    session
        .execute(Command::SetTaskRules {
            id: SECOND,
            constraint: None,
            deadline: Some(at(6, 12)),
        })
        .unwrap();
    let rows = &session.schedule().rows;
    assert_eq!(rows[1].finish.datetime(), at(8, 17));
    for row in rows {
        assert!(row.negative_slack);
        assert_eq!(row.slack, Some(work("20h")));
    }
}

#[test]
fn special_lag_and_critical_path_options_round_trip() {
    use jacaplan_core::{CriticalPathOptions, Plan, Schedule};

    let start = "2026-01-09".parse().unwrap();
    let mut session = Session::new(Plan::new("Working and elapsed time", start)).unwrap();
    let add = |name: &str, duration: &str, links: &[&str]| Command::AddLinked {
        after: None,
        name: name.into(),
        duration: duration.parse().unwrap(),
        predecessors: links.iter().map(|link| link.parse().unwrap()).collect(),
    };
    for command in [
        add("Two-day predecessor", "2d", &[]),
        add("Working lead", "1d", &["1FS-50%"]),
        add("Calendar lag", "0d", &["1FS+24eh"]),
        add("Independent task", "2d", &[]),
    ] {
        session.execute(command).unwrap();
    }
    let regular = session.schedule();
    assert_eq!(
        regular.rows[1].start.datetime().to_string(),
        "2026-01-12 08:00:00"
    );
    assert_eq!(
        regular.rows[2].start.datetime().to_string(),
        "2026-01-13 17:00:00"
    );
    assert_eq!(regular.rows[3].slack, Some(WorkDuration::DAY));
    assert!(!regular.rows[3].critical());

    let mut plan = session.plan().clone();
    plan.critical_path.slack_days = 1;
    assert!(Schedule::calculate(&plan).unwrap().rows[3].critical());
    plan.critical_path = CriticalPathOptions {
        slack_days: 0,
        multiple: true,
    };
    let schedule = Schedule::calculate(&plan).unwrap();
    assert_eq!(schedule.rows[3].slack, Some(WorkDuration::ZERO));
    assert!(schedule.rows[3].critical());
    assert_eq!(schedule.finish, regular.finish);

    let xml = mspdi::export(&plan).unwrap();
    assert!(xml.contains("<LagFormat>19</LagFormat>"));
    assert!(xml.contains("<LagFormat>4</LagFormat>"));
    let imported = mspdi::parse(&xml).unwrap();
    assert_eq!(imported.critical_path, plan.critical_path);
    assert_eq!(imported.task_rules, plan.task_rules);
    assert_eq!(Schedule::calculate(&imported).unwrap(), schedule);

    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("scheduling.jplan");
    save_native(&path, &plan).unwrap();
    assert_eq!(open_native(&path).unwrap(), plan);
}

#[test]
fn inactivating_a_summary_excludes_its_children_and_preserves_their_assignments() {
    let mut session = session();
    add(&mut session, "Phase", "1h", &[]);
    add(&mut session, "Work package", "2d", &[]);
    session.execute(Command::Indent(SECOND)).unwrap();
    add(&mut session, "Successor", "1d", &[SECOND]);
    assign(&mut session, SECOND, crew(&[A]));
    session.execute(Command::CaptureBaseline(date(5))).unwrap();
    let initial = session.schedule().clone();
    let original = session.plan().clone();
    let id = TaskId(1);
    session
        .execute(Command::SetTaskActive { id, active: false })
        .unwrap();
    assert!(!session.schedule().rows[0].scheduled);
    assert!(!session.schedule().rows[0].active);
    assert!(!session.schedule().rows[1].active);
    assert!(session.schedule().rows[2].start < initial.rows[2].start);
    assert!(!session.schedule().resources.assignments.contains_key(&A));
    assert_eq!(session.plan().baseline, original.baseline);

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("inactive.jplan");
    save_native(&path, session.plan()).unwrap();
    let loaded = open_native(&path).unwrap();
    assert!(loaded.explicitly_inactive(id));
    let xml = mspdi::export(&loaded).unwrap();
    assert!(xml.contains("<Active>0</Active>"));
    let imported = mspdi::parse(&xml).unwrap();
    assert!(imported.explicitly_inactive(id));
    assert_eq!(imported.resources.tasks, loaded.resources.tasks);
    assert_eq!(
        jacaplan_core::Schedule::calculate(&imported).unwrap(),
        *session.schedule()
    );
    assert_eq!(loaded.resources.tasks, original.resources.tasks);

    session.execute(Command::Undo).unwrap();
    assert_eq!(session.schedule(), &initial);
    assert_eq!(session.plan(), &original);
    session.execute(Command::Redo).unwrap();
    session
        .execute(Command::SetTaskActive { id, active: true })
        .unwrap();
    assert_eq!(session.schedule(), &initial);
}

#[test]
fn project_xml_preserves_status_date_and_unassigned_task_progress() {
    use jacaplan_core::{Schedule, TaskProgressEdit};

    let mut session = session();
    add(&mut session, "Finished task", "1d", &[]);
    add(&mut session, "Follow-up", "1d", &[FIRST]);
    session
        .execute(Command::SetTaskProgress {
            id: FIRST,
            edit: TaskProgressEdit::Percent(Some(100)),
        })
        .unwrap();
    session
        .execute(Command::SetStatus {
            date: Some(date(6)),
            reschedule: jacaplan_core::StatusReschedule::KeepSchedule,
        })
        .unwrap();
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<StatusDate>2026-01-06T00:00:00</StatusDate>"));
    assert!(xml.contains("<PercentComplete>100</PercentComplete>"));
    let imported = mspdi::parse(&xml).unwrap();
    assert_eq!(imported.resources.status_date, Some(date(6)));
    assert_eq!(
        imported.resources.tasks[&FIRST].planning,
        session.plan().resources.tasks[&FIRST].planning
    );
    assert_eq!(Schedule::calculate(&imported).unwrap(), *session.schedule());
    let with_default_assignment = xml.replace(
        "</Project>",
        r#"<Assignments><Assignment><UID>1</UID><TaskUID>1</TaskUID><ResourceUID>-65535</ResourceUID>
            <TimephasedData><Type>2</Type><UID>1</UID><Start>2026-01-05T08:00:00</Start><Finish>2026-01-05T17:00:00</Finish><Unit>2</Unit><Value>PT8H0M0S</Value></TimephasedData>
          </Assignment></Assignments></Project>"#,
    );
    assert_eq!(mspdi::parse(&with_default_assignment).unwrap(), imported);
    let mismatched = xml.replace(
        "<ActualDuration>PT8H0M0S</ActualDuration>",
        "<ActualDuration>PT3H0M0S</ActualDuration>",
    );
    assert!(
        mspdi::parse(&mismatched)
            .unwrap_err()
            .to_string()
            .contains("source ActualDuration differs")
    );
}

#[test]
fn project_xml_preserves_custom_project_shifts_and_dated_working_exceptions() {
    let mut session = session();
    add(&mut session, "Coverage task", "6h", &[]);
    assign(&mut session, FIRST, crew(&[A]));
    let mut calendar = WorkingCalendar {
        week: std::array::from_fn(|day| {
            Some(if day < 5 {
                vec![shift(6, 10)]
            } else {
                Vec::new()
            })
        }),
        exceptions: Vec::new(),
    };
    calendar.exceptions.push(CalendarException {
        name: "Late opening".into(),
        from: date(6),
        through: date(6),
        repeat: None,
        shifts: vec![shift(9, 11)],
    });
    session
        .execute(Command::SetCalendars {
            calendars: BTreeMap::from([("Early shift".into(), calendar.clone())]),
            active: Some("Early shift".into()),
        })
        .unwrap();
    let timing = &session.schedule().rows[0];
    assert_eq!(timing.start.datetime(), at(5, 6));
    assert_eq!(timing.finish.datetime(), at(6, 11));
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<FromTime>06:00:00</FromTime>"));
    assert!(xml.contains("<Name>Late opening</Name>"));
    let imported = mspdi::parse(&xml).unwrap();
    assert_eq!(imported.resources.calendars["Early shift"], calendar);
    assert_eq!(
        jacaplan_core::Schedule::calculate(&imported).unwrap(),
        *session.schedule()
    );
}

#[test]
fn manual_placeholders_keep_text_and_assignments_and_take_effect_when_dated() {
    use jacaplan_core::{ManualSchedule, Schedule, TaskMode};
    let mut session = session();
    add(&mut session, "Long predecessor", "4d", &[]);
    add(&mut session, "Manually scheduled work", "1d", &[FIRST]);
    add(&mut session, "Successor to the draft", "1d", &[SECOND]);
    assign(&mut session, SECOND, crew(&[A]));
    let initial = session.schedule().clone();

    let placeholder = ManualSchedule {
        start: "Waiting for approval".into(),
        finish: String::new(),
        duration: "1d".into(),
    };
    session
        .execute(Command::SetManualSchedule {
            id: SECOND,
            schedule: Some(placeholder.clone()),
        })
        .unwrap();
    assert_eq!(session.schedule().rows[1].mode, TaskMode::Placeholder);
    assert!(!session.schedule().rows[1].scheduled);
    assert!(!session.schedule().resources.assignments.contains_key(&A));
    assert_eq!(session.schedule().rows[2].start.datetime(), at(5, 8));

    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<SaveVersion>14</SaveVersion>"));
    assert!(xml.contains("<StartText>Waiting for approval</StartText>"));
    let imported = mspdi::parse(&xml).unwrap();
    assert_eq!(imported.manual_schedule(SECOND), Some(&placeholder));
    assert_eq!(
        imported.resources.tasks[&SECOND].assignments,
        crew(&[A]).assignments
    );
    assert_eq!(Schedule::calculate(&imported).unwrap(), *session.schedule());

    let path = tempfile::tempdir().unwrap();
    let file = path.path().join("draft.jplan");
    save_native(&file, session.plan()).unwrap();
    assert_eq!(open_native(&file).unwrap(), *session.plan());

    session
        .execute(Command::SetTaskDate {
            id: SECOND,
            finish: false,
            at: Some(at(6, 8)),
        })
        .unwrap();
    let dated = &session.schedule().rows[1];
    assert_eq!(dated.mode, TaskMode::Manual);
    assert_eq!(dated.start.datetime(), at(6, 8));
    assert_eq!(dated.finish.datetime(), at(6, 17));
    assert!(dated.dependency_conflict);
    assert_eq!(session.schedule().rows[2].start.datetime(), at(7, 8));
    assert_eq!(
        session.schedule().resources.assignments[&A][0].work,
        work("1d")
    );
    let roundtrip = mspdi::parse(&mspdi::export(session.plan()).unwrap()).unwrap();
    assert_eq!(
        Schedule::calculate(&roundtrip).unwrap(),
        *session.schedule()
    );

    session.execute(Command::Undo).unwrap();
    assert_eq!(session.schedule().rows[1].mode, TaskMode::Placeholder);
    session
        .execute(Command::SetManualSchedule {
            id: SECOND,
            schedule: None,
        })
        .unwrap();
    assert_eq!(session.schedule(), &initial);
}

#[test]
fn manual_dates_and_inferred_duration_ignore_calendar_and_resource_changes() {
    use jacaplan_core::{ManualSchedule, TaskMode};
    let mut session = session();
    add(&mut session, "Manual plan", "1d", &[]);
    let input = ManualSchedule {
        start: String::new(),
        finish: "2026-01-13 17:00".into(),
        duration: "2d".into(),
    };
    session
        .execute(Command::SetManualSchedule {
            id: FIRST,
            schedule: Some(input),
        })
        .unwrap();
    let original = &session.schedule().rows[0];
    assert_eq!(original.mode, TaskMode::Manual);
    assert_eq!(original.start.datetime(), at(12, 8));
    assert_eq!(original.finish.datetime(), at(13, 17));

    let mut calendar = session.plan().calendar.clone();
    calendar.holidays.insert(date(12), "Plant shutdown".into());
    calendar.holidays.insert(date(13), "Plant shutdown".into());
    session
        .execute(Command::Settings {
            name: session.plan().name.clone(),
            start: session.plan().start,
            calendar,
            critical_path: Default::default(),
        })
        .unwrap();
    assign(&mut session, FIRST, crew(&[A]));
    let actual = &session.schedule().rows[0];
    assert_eq!(actual.start.datetime(), at(12, 8));
    assert_eq!(actual.finish.datetime(), at(13, 17));
    assert_eq!(
        session.schedule().resources.assignments[&A][0].work,
        work("2d")
    );
}

#[test]
fn manual_summary_holds_its_dates_and_manual_split_edits_survive_reopen() {
    use jacaplan_core::{ManualSchedule, TaskMode, TaskSplit};
    let mut session = session();
    add(&mut session, "Summary", "1d", &[]);
    add(&mut session, "Child", "1d", &[]);
    session.execute(Command::Indent(SECOND)).unwrap();
    session
        .execute(Command::SetManualSchedule {
            id: FIRST,
            schedule: Some(ManualSchedule {
                start: String::new(),
                finish: "2026-01-02".into(),
                duration: "2d".into(),
            }),
        })
        .unwrap();
    assert_eq!(session.schedule().rows[0].mode, TaskMode::Manual);
    assert_eq!(session.schedule().rows[0].finish.datetime(), at(2, 17));
    assert_eq!(session.schedule().rows[1].start.datetime(), at(5, 8));
    let seed = ManualSchedule::from_timing(&session.schedule().rows[1]);
    session
        .execute(Command::SetManualSchedule {
            id: SECOND,
            schedule: Some(seed),
        })
        .unwrap();
    session
        .execute(Command::SetTaskSplits {
            id: SECOND,
            splits: vec![TaskSplit {
                pause: at(5, 10),
                resume: at(5, 11),
            }],
        })
        .unwrap();
    session
        .execute(Command::ResizeTaskSegment {
            id: SECOND,
            segment: 0,
            finish: true,
            at: date(5).and_hms_opt(10, 30, 0).unwrap(),
        })
        .unwrap();
    assert_eq!(session.schedule().rows[1].duration, work("7.5h"));
    assert_eq!(session.schedule().rows[1].finish.datetime(), at(5, 17));
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("manual-split.jplan");
    save_native(&path, session.plan()).unwrap();
    let reopened = open_native(&path).unwrap();
    assert_eq!(
        jacaplan_core::Schedule::calculate(&reopened).unwrap(),
        *session.schedule()
    );
}

#[test]
fn earned_value_uses_saved_costs_and_only_actuals_through_the_reporting_date() {
    use jacaplan_core::{EarnedValueMethod, EarnedValueOptions, EarnedValueReport};
    let mut session = session();
    let mut engineer = session.plan().resources.pool[&A].clone();
    engineer.standard_rate = 10_000;
    session.execute(Command::SaveResource(engineer)).unwrap();
    add(&mut session, "Installation", "1d", &[]);
    add(&mut session, "Fit-out", "16h", &[]);
    session.execute(Command::Indent(SECOND)).unwrap();
    assign(&mut session, SECOND, crew(&[A]));
    session
        .execute(Command::CaptureBaselineSlot {
            slot: 3,
            saved_on: date(5),
        })
        .unwrap();
    session
        .execute(Command::SetEarnedValueOptions(EarnedValueOptions {
            baseline_slot: 3,
            default_method: EarnedValueMethod::PhysicalPercentComplete,
        }))
        .unwrap();
    assert_eq!(
        session.plan().task_earned_value(SECOND),
        (EarnedValueMethod::PercentComplete, None)
    );
    add(&mut session, "Wrap-up", "1d", &[FIRST]);
    assert_eq!(
        session.plan().task_earned_value(THIRD),
        (EarnedValueMethod::PhysicalPercentComplete, None)
    );
    let mut engineer = session.plan().resources.pool[&A].clone();
    engineer.standard_rate = 12_000;
    session.execute(Command::SaveResource(engineer)).unwrap();
    edit_settings(&mut session, SECOND, |row| {
        row.planning.assignments.entry(A).or_default().actual = BTreeMap::from([
            (
                date(5),
                ActualWork {
                    regular: work("4h"),
                    ..ActualWork::default()
                },
            ),
            (
                date(6),
                ActualWork {
                    regular: work("4h"),
                    ..ActualWork::default()
                },
            ),
        ]);
    });
    let measure = |s: &Session, through, slot| {
        EarnedValueReport::calculate(s.plan(), s.schedule(), through, slot)
    };
    let duration_report = measure(&session, date(5), 3);
    assert_eq!(duration_report.tasks[1].progress_used, Some(25));
    assert_eq!(duration_report.project.earned, Some(40_000));
    let before = session.schedule().clone();
    session
        .execute(Command::SetTaskEarnedValue {
            id: SECOND,
            method: EarnedValueMethod::PhysicalPercentComplete,
            physical_percent_complete: Some(30),
        })
        .unwrap();
    assert_eq!(*session.schedule(), before);
    let report = measure(&session, date(5), 3);
    assert_eq!(report.tasks[1].progress_used, Some(30));
    assert_eq!(report.baselined_rows, 1);
    assert_eq!(report.tasks[0].values, report.tasks[1].values);
    assert_eq!(report.project, report.tasks[0].values);
    let value = report.project;
    assert_eq!(value.budget, Some(160_000));
    assert_eq!(value.planned, Some(80_000));
    assert_eq!(value.earned, Some(48_000));
    assert_eq!(value.actual, Some(48_000));
    assert_eq!(value.schedule_variance, Some(-32_000));
    assert_eq!(value.cost_variance, Some(0));
    assert_eq!(value.schedule_index, Some(0.6));
    assert_eq!(value.cost_index, Some(1.0));
    assert_eq!(value.to_complete_index, Some(1.0));
    assert_eq!(value.estimate_at_completion, Some(160_000));
    assert_eq!(value.estimate_to_complete, Some(112_000));
    assert_eq!(value.variance_at_completion, Some(0));
    assert_eq!(measure(&session, date(6), 3).project.actual, Some(96_000));
    assert_eq!(measure(&session, date(6), 0).project.budget, None);
    assert!(
        session
            .execute(Command::SetTaskEarnedValue {
                id: SECOND,
                method: EarnedValueMethod::PercentComplete,
                physical_percent_complete: Some(101),
            })
            .is_err()
    );
    assert_eq!(measure(&session, date(5), 3), report);
    session.execute(Command::Undo).unwrap();
    assert_eq!(measure(&session, date(5), 3), duration_report);
    session.execute(Command::Redo).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("earned-value.jplan");
    save_native(&path, session.plan()).unwrap();
    assert_eq!(&open_native(&path).unwrap(), session.plan());
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<BaselineForEarnedValue>3</BaselineForEarnedValue>"));
    assert!(xml.contains("<DefaultTaskEVMethod>1</DefaultTaskEVMethod>"));
    assert!(xml.contains("<PhysicalPercentComplete>30</PhysicalPercentComplete>"));
    let exchange = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(exchange.plan().earned_value, session.plan().earned_value);
    assert_eq!(measure(&exchange, date(5), 3), report);

    let mut different = session.plan().clone();
    different.resources.currency = "AUD".into();
    let different = Session::new(different).unwrap();
    let different_value = measure(&different, date(5), 3);
    assert_eq!(different_value.baseline_currency, report.baseline_currency);
    assert_eq!(different_value.actual_currency, "AUD");
    assert_eq!(different_value.project.schedule_variance, Some(-32_000));
    assert_eq!(different_value.project.cost_variance, None);
    assert_eq!(different_value.project.cost_index, None);
    assert_eq!(different_value.project.to_complete_index, None);
}

#[test]
fn earned_value_status_date_honors_start_and_finish_cost_accrual() {
    use jacaplan_core::{EarnedValueReport, TaskProgressEdit};
    let mut session = session();
    for (id, accrual) in [(A, Accrual::Start), (B, Accrual::Finish)] {
        let mut worker = session.plan().resources.pool[&id].clone();
        worker.standard_rate = 10_000;
        worker.planning.accrual = accrual;
        session.execute(Command::SaveResource(worker)).unwrap();
    }
    add(&mut session, "Commission", "16h", &[]);
    assign(&mut session, FIRST, crew(&[A, B]));
    session.execute(Command::CaptureBaseline(date(5))).unwrap();
    edit_settings(&mut session, FIRST, |settings| {
        for resource in [A, B] {
            settings
                .planning
                .assignments
                .entry(resource)
                .or_default()
                .actual = [date(5), date(6)]
                .into_iter()
                .map(|date| {
                    (
                        date,
                        ActualWork {
                            regular: work("8h"),
                            ..ActualWork::default()
                        },
                    )
                })
                .collect();
        }
    });
    session
        .execute(Command::SetTaskProgress {
            id: FIRST,
            edit: TaskProgressEdit::ActualStart(Some(at(5, 8))),
        })
        .unwrap();
    session
        .execute(Command::SetTaskProgress {
            id: FIRST,
            edit: TaskProgressEdit::ActualFinish(Some(at(6, 17))),
        })
        .unwrap();
    let report =
        |through| EarnedValueReport::calculate(session.plan(), session.schedule(), through, 0);
    assert_eq!(report(date(4)).project.actual, Some(0));
    let waiting = report(date(5)).project;
    assert_eq!(waiting.planned, Some(160_000));
    assert_eq!(waiting.actual, Some(160_000));
    assert_eq!(waiting.earned, Some(160_000));
    assert_eq!(
        report(date(6)).project.actual,
        Some(session.schedule().resources.actual_cost)
    );
}

#[test]
fn project_xml_keeps_task_and_project_usage_periods_and_respects_coarse_cutoffs() {
    use jacaplan_core::{BaselineAmount, EarnedValueMethod, EarnedValueReport};

    let mut session = session();
    add(&mut session, "Build", "10d", &[]);
    let timephased = |kind, uid, data: &str| {
        format!(
            "<TimephasedData><Type>{kind}</Type><UID>{uid}</UID><Start>2026-01-05T00:00:00</Start><Finish>2026-01-12T00:00:00</Finish><Unit>3</Unit><Value>{data}</Value></TimephasedData>"
        )
    };
    let xml = mspdi::export(session.plan()).unwrap().replacen(
        "<Tasks>",
        &format!("<Tasks><Task><UID>0</UID><ID>0</ID><OutlineLevel>0</OutlineLevel><Summary>1</Summary>{}</Task>",
            timephased(73, 0, "20000")),
        1,
    );
    let task_close = xml.rfind("</Task>").unwrap();
    let task_xml = format!(
        "<Baseline>{}<Number>10</Number><Start>2026-01-05T08:00:00</Start><Finish>2026-01-16T17:00:00</Finish><Duration>PT80H0M0S</Duration><Cost>20000</Cost></Baseline>{}",
        timephased(9, FIRST.0, "PT6H0M0S"),
        timephased(73, FIRST.0, "20000"),
    );
    let mut xml = xml;
    xml.insert_str(task_close, &task_xml);
    let plan = mspdi::parse(&xml).unwrap();
    let saved = plan.baseline_at(10).unwrap();
    assert_eq!(saved.usage.cost, 20000);
    assert_eq!(saved.usage.periods[0].amount, BaselineAmount::Cost(20000));
    let task = &saved.tasks[&FIRST].usage;
    assert_eq!(task.work, work("6h"));
    assert_eq!(task.cost, 20000);
    assert_eq!(task.totals_for(date(5), 7), (Some(work("6h")), Some(20000)));
    assert_eq!(task.totals_for(date(5), 1), (None, None));
    assert_eq!(task.periods[0].unit, Some(3));
    assert!(saved.assignments.is_empty());

    let mut session = Session::new(plan).unwrap();
    let planned = |day| {
        EarnedValueReport::calculate(session.plan(), session.schedule(), date(day), 10)
            .project
            .planned
    };
    assert_eq!(planned(4), Some(0));
    assert_eq!(planned(5), None);
    assert_eq!(planned(11), Some(20000));

    let exchanged = mspdi::export(session.plan()).unwrap();
    assert!(exchanged.contains("<Type>72</Type>"));
    assert_eq!(exchanged.matches("<Type>73</Type>").count(), 2);
    assert_eq!(
        mspdi::parse(&exchanged).unwrap().baseline_at(10),
        session.plan().baseline_at(10)
    );
    session
        .execute(Command::SetTaskEarnedValue {
            id: FIRST,
            method: EarnedValueMethod::PhysicalPercentComplete,
            physical_percent_complete: Some(25),
        })
        .unwrap();
    let report = EarnedValueReport::calculate(session.plan(), session.schedule(), date(11), 10);
    assert_eq!(report.project.planned, Some(20000));
    assert_eq!(report.project.earned, None);
}

#[test]
fn earned_value_matches_the_published_four_day_cost_curve() {
    use jacaplan_core::{EarnedValueMethod, EarnedValueReport};
    let mut session = session();
    add(&mut session, "Four-day task", "4d", &[]);
    let mut worker = session.plan().resources.pool[&A].clone();
    worker.planning.rates.insert(
        RateTable::B,
        BTreeMap::from([
            (
                at(5, 0),
                Rates {
                    standard: 125,
                    ..Rates::default()
                },
            ),
            (
                at(7, 0),
                Rates {
                    standard: 250,
                    ..Rates::default()
                },
            ),
        ]),
    );
    session
        .execute(Command::SaveResource(worker.clone()))
        .unwrap();
    let mut settings = crew(&[A]);
    settings
        .planning
        .assignments
        .entry(A)
        .or_default()
        .rate_table = RateTable::B;
    assign(&mut session, FIRST, settings);
    session.execute(Command::CaptureBaseline(date(5))).unwrap();

    let progress = |percent| Command::SetTaskEarnedValue {
        id: FIRST,
        method: EarnedValueMethod::PhysicalPercentComplete,
        physical_percent_complete: Some(percent),
    };
    let values = |session: &Session| {
        EarnedValueReport::calculate(session.plan(), session.schedule(), date(8), 0).project
    };
    for (percent, cents) in [(0, 0), (50, 2000), (75, 4000), (100, 6000)] {
        session.execute(progress(percent)).unwrap();
        let value = values(&session);
        assert_eq!(value.budget, Some(6000));
        assert_eq!(value.earned, Some(cents));
        assert!(!value.earned_is_estimate);
    }
    session.execute(progress(50)).unwrap();
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<?jacaplan-baseline-cost-curves "));
    let imported = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(values(&imported), values(&session));
    let unextended = xml
        .lines()
        .filter(|line| !line.starts_with("<?jacaplan-baseline-cost-curves "))
        .collect::<Vec<_>>()
        .join("\n");
    let unextended = Session::new(mspdi::parse(&unextended).unwrap()).unwrap();
    let fallback = values(&unextended);
    assert_eq!(fallback.earned, Some(2000));
    assert!(fallback.earned_is_estimate);

    worker
        .planning
        .rates
        .get_mut(&RateTable::B)
        .unwrap()
        .get_mut(&at(5, 0))
        .unwrap()
        .standard = 3000;
    session.execute(Command::SaveResource(worker)).unwrap();
    let original = session.plan();
    let mut changed_calendar = original.calendar.clone();
    changed_calendar
        .holidays
        .insert(date(6), "Site closure".into());
    session
        .execute(Command::Settings {
            name: original.name.clone(),
            start: original.start,
            calendar: changed_calendar,
            critical_path: original.critical_path,
        })
        .unwrap();
    let value = values(&session);
    assert_eq!(value.earned, Some(2000));
    assert!(!value.earned_is_estimate);
    assert_ne!(session.schedule().resources.total_cost, 6000);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("earned-cost-curve.jplan");
    save_native(&path, session.plan()).unwrap();
    let reopened = Session::new(open_native(&path).unwrap()).unwrap();
    assert_eq!(values(&reopened), values(&session));
}

#[test]
fn earned_cost_curves_account_for_split_work_rate_changes_and_point_charges() {
    use jacaplan_core::{EarnedValueMethod, EarnedValueReport, TaskSplit};
    let mut session = session();
    add(&mut session, "Split installation", "1d", &[]);
    let mut technician = session.plan().resources.pool[&A].clone();
    technician.standard_rate = 1000;
    technician.cost_per_use = 1000;
    technician.planning.rates.insert(
        RateTable::A,
        BTreeMap::from([(
            at(5, 15),
            Rates {
                standard: 3000,
                ..Rates::default()
            },
        )]),
    );
    session.execute(Command::SaveResource(technician)).unwrap();
    let expense_id = ResourceId(3);
    let mut expense = Resource::new(ResourceId(0), "Install fee", ResourceKind::Cost);
    expense.planning.accrual = Accrual::Finish;
    session.execute(Command::SaveResource(expense)).unwrap();
    let mut settings = crew(&[A]);
    settings
        .assignments
        .insert(expense_id, AssignmentAmount::Cost(5000));
    assign(&mut session, FIRST, settings);
    session
        .execute(Command::SetTaskSplits {
            id: FIRST,
            splits: vec![TaskSplit {
                pause: at(5, 10),
                resume: at(5, 14),
            }],
        })
        .unwrap();
    session.execute(Command::CaptureBaseline(date(5))).unwrap();
    assert!(
        session.plan().baseline_at(0).unwrap().tasks[&FIRST]
            .cost_curve
            .is_some()
    );

    for (percent, cents) in [
        (15, 2200),
        (25, 3000),
        (50, 7000),
        (75, 13000),
        (100, 24000),
    ] {
        session
            .execute(Command::SetTaskEarnedValue {
                id: FIRST,
                method: EarnedValueMethod::PhysicalPercentComplete,
                physical_percent_complete: Some(percent),
            })
            .unwrap();
        let result = EarnedValueReport::calculate(session.plan(), session.schedule(), date(6), 0);
        assert_eq!(result.project.budget, Some(24000));
        assert_eq!(result.project.earned, Some(cents));
        assert!(!result.project.earned_is_estimate);
    }
}

#[test]
fn finish_anchor_finds_later_placements_after_elapsed_percentage_lag_shrinks() {
    use jacaplan_core::{ConstraintKind, DateConstraint};
    let mut plan = session();
    add(&mut plan, "Predecessor", "2h", &[]);
    plan.execute(Command::SetTaskRules {
        id: FIRST,
        constraint: Some(DateConstraint {
            kind: ConstraintKind::StartNoEarlier,
            at: at(9, 16),
        }),
        deadline: None,
    })
    .unwrap();
    plan.execute(Command::AddLinked {
        after: None,
        name: "Successor".into(),
        duration: work("1h").into(),
        predecessors: vec!["1FS+50e%".parse().unwrap()],
    })
    .unwrap();
    plan.execute(Command::SetProjectAnchor {
        finish: Some(at(12, 12)),
    })
    .unwrap();
    let schedule = plan.schedule();
    assert_eq!(schedule.rows[0].start.datetime(), at(12, 8));
    assert_eq!(schedule.rows[0].finish.datetime(), at(12, 10));
    assert_eq!(schedule.rows[1].start.datetime(), at(12, 11));
    assert!(schedule.rows[0].critical());
    assert!(schedule.rows[1].critical_link_from(FIRST, &schedule.rows[0]));
    assert_eq!(
        mspdi::parse(&mspdi::export(plan.plan()).unwrap())
            .unwrap()
            .finish_anchor,
        Some(at(12, 12))
    );
}

#[test]
fn backward_working_percentage_lag_uses_the_candidate_resource_duration() {
    use jacaplan_core::{Calendar, ConstraintKind, DateConstraint};
    let mut plan = session();
    let mut monday = plan.plan().resources.pool[&B].clone();
    monday.calendar = Some(Calendar {
        working_week: [true, false, false, false, false, false, false],
        ..Calendar::default()
    });
    plan.execute(Command::SaveResource(monday)).unwrap();
    add(&mut plan, "Joint prep", "2h", &[]);
    assign(&mut plan, FIRST, crew(&[A, B]));
    plan.execute(Command::SetTaskRules {
        id: FIRST,
        constraint: Some(DateConstraint {
            kind: ConstraintKind::StartNoEarlier,
            at: at(6, 8),
        }),
        deadline: None,
    })
    .unwrap();
    plan.execute(Command::AddLinked {
        after: None,
        name: "Review".into(),
        duration: work("1h").into(),
        predecessors: vec!["1FS+50%".parse().unwrap()],
    })
    .unwrap();
    assert!(plan.schedule().rows[0].duration.minutes() > 1000);
    plan.execute(Command::SetProjectAnchor {
        finish: Some(at(12, 17)),
    })
    .unwrap();
    let schedule = plan.schedule();
    assert_eq!(schedule.rows[0].start.datetime(), at(12, 13));
    assert_eq!(schedule.rows[0].duration, work("2h"));
    assert_eq!(schedule.rows[0].finish.datetime(), at(12, 15));
    assert_eq!(schedule.rows[1].start.datetime(), at(12, 16));
    assert!(!schedule.rows[1].dependency_conflict);
    let xml = mspdi::export(plan.plan()).unwrap();
    let reopened = jacaplan_core::Schedule::calculate(&mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(&reopened, schedule);

    add(&mut plan, "Reserved equipment", "1h", &[]);
    assign(&mut plan, THIRD, crew(&[A]));
    plan.execute(Command::SetTaskRules {
        id: THIRD,
        constraint: Some(DateConstraint {
            kind: ConstraintKind::MustStart,
            at: at(12, 13),
        }),
        deadline: None,
    })
    .unwrap();
    plan.execute(Command::LevelResources(true)).unwrap();
    let schedule = plan.schedule();
    assert!(schedule.resources.overallocations.is_empty());
    assert_eq!(schedule.rows[0].start.datetime(), at(12, 10));
    assert_eq!(schedule.rows[0].finish.datetime(), at(12, 12));
    assert_eq!(schedule.rows[1].start.datetime(), at(12, 16));
    assert!(!schedule.rows[1].dependency_conflict);
}

#[test]
fn backward_elapsed_percentage_lead_can_extend_when_work_crosses_the_weekend() {
    use jacaplan_core::{ConstraintKind, DateConstraint};
    for dependency in ["1SS-50e%", "1SF-50e%"] {
        let mut plan = session();
        add(&mut plan, "Predecessor", "2h", &[]);
        plan.execute(Command::AddLinked {
            after: None,
            name: "Fixed successor".into(),
            duration: work("1h").into(),
            predecessors: vec![dependency.parse().unwrap()],
        })
        .unwrap();
        plan.execute(Command::SetTaskRules {
            id: SECOND,
            constraint: Some(DateConstraint {
                kind: ConstraintKind::MustStart,
                at: at(8, 16),
            }),
            deadline: None,
        })
        .unwrap();
        plan.execute(Command::SetProjectAnchor {
            finish: Some(at(12, 17)),
        })
        .unwrap();
        let rows = &plan.schedule().rows;
        assert_eq!(
            rows[0].start.datetime(),
            date(9).and_hms_opt(16, 59, 0).unwrap()
        );
        assert_eq!(
            rows[0].finish.datetime(),
            date(12).and_hms_opt(9, 59, 0).unwrap()
        );
        assert_eq!(rows[1].start.datetime(), at(8, 16));
        assert!(!rows[1].dependency_conflict);
    }
}

fn replace_assignment_work_periods(xml: &str, kind: &str, unit: u8, value: &str) -> String {
    let document = roxmltree::Document::parse(xml).unwrap();
    let periods: Vec<_> = document
        .descendants()
        .filter(|node| {
            node.tag_name().name() == "TimephasedData"
                && node
                    .parent()
                    .is_some_and(|parent| parent.tag_name().name() == "Assignment")
                && node
                    .children()
                    .any(|child| child.tag_name().name() == "Type" && child.text() == Some(kind))
        })
        .collect();
    let field = |node: roxmltree::Node<'_, '_>, name| {
        node.children()
            .find(|child| child.tag_name().name() == name)
            .unwrap()
            .text()
            .unwrap()
            .to_owned()
    };
    let first = *periods.first().unwrap();
    let last = *periods.last().unwrap();
    let uid = field(first, "UID");
    let start = field(first, "Start");
    let finish = field(last, "Finish");
    let mut result = xml.to_owned();
    for period in periods.into_iter().rev() {
        result.replace_range(period.range(), "");
    }
    result.insert_str(first.range().start, &format!(
        "<TimephasedData><Type>{kind}</Type><UID>{uid}</UID><Start>{start}</Start><Finish>{finish}</Finish><Unit>{unit}</Unit><Value>{value}</Value></TimephasedData>"
    ));
    result
}

#[test]
fn multi_day_assignment_actuals_use_work_calendar_and_reconcile_source_totals() {
    use jacaplan_core::{Schedule, TaskProgressEdit};
    for (repeated, unit) in [(false, 2), (true, 2), (false, 3)] {
        let mut session = Session::new(Plan::new("Installation", date(9))).unwrap();
        let mut worker = Resource::new(ResourceId(0), "Installer", ResourceKind::Work);
        worker.standard_rate = 6_000;
        worker.planning.overtime_rate = 9_000;
        worker.planning.rates.insert(
            RateTable::A,
            BTreeMap::from([(
                at(12, 0),
                Rates {
                    standard: 12_000,
                    overtime: 18_000,
                    ..Rates::default()
                },
            )]),
        );
        session.execute(Command::SaveResource(worker)).unwrap();
        add(&mut session, "Install", "12h", &[]);
        let mut settings = crew(&[A]);
        settings.planning.assignments.insert(
            A,
            AssignmentProgress {
                actual: BTreeMap::from([
                    (
                        date(9),
                        ActualWork {
                            regular: work("2h"),
                            overtime: work("30m"),
                        },
                    ),
                    (
                        date(12),
                        ActualWork {
                            regular: work(if repeated { "2h" } else { "4h" }),
                            overtime: work(if repeated { "30m" } else { "1h" }),
                        },
                    ),
                ]),
                actual_start: Some(at(9, 13)),
                actual_stop: Some(at(12, 17)),
                actual_finish: Some(at(12, 17)),
                remaining: Some(WorkDuration::ZERO),
                ..Default::default()
            },
        );
        settings.planning.actual_start = Some(at(9, 13));
        settings.planning.actual_finish = Some(at(12, 17));
        assign(&mut session, FIRST, settings);
        session
            .execute(Command::SetTaskProgress {
                id: FIRST,
                edit: TaskProgressEdit::ActualFinish(Some(at(12, 17))),
            })
            .unwrap();
        let original = mspdi::export(session.plan()).unwrap();
        let regular = if repeated { "PT2H0M0S" } else { "PT6H0M0S" };
        let overtime = if repeated { "PT0H30M0S" } else { "PT1H30M0S" };
        let grouped = replace_assignment_work_periods(&original, "2", unit, regular);
        let grouped = replace_assignment_work_periods(&grouped, "3", unit, overtime);

        let imported = mspdi::parse(&grouped).unwrap();
        let actual = &imported.resources.tasks[&FIRST].planning.assignments[&A].actual;
        assert_eq!(
            actual,
            &session.plan().resources.tasks[&FIRST].planning.assignments[&A].actual
        );
        assert_eq!(actual.len(), 2);
        let schedule = Schedule::calculate(&imported).unwrap();
        let posted = &schedule.resources.assignments[&A][0];
        assert_eq!(posted.actual_cost, if repeated { 49_500 } else { 82_500 });
        assert_eq!(posted.actual_start.unwrap().datetime(), at(9, 13));
        assert_eq!(posted.actual_finish.unwrap().datetime(), at(12, 17));
        assert_eq!(
            posted.actual_work,
            work(if repeated { "5h" } else { "450m" })
        );

        let exported = mspdi::export(&imported).unwrap();
        let reopened = mspdi::parse(&exported).unwrap();
        assert_eq!(
            reopened.resources.tasks[&FIRST].planning.assignments[&A].actual,
            *actual
        );
        // The import should reject a grouped amount that matches neither format.
        let bad = replace_assignment_work_periods(&grouped, "2", unit, "PT15H0M0S");
        let err = format!("{:#}", mspdi::parse(&bad).unwrap_err());
        assert!(
            err.contains("does not match its timephased work totals"),
            "{err}"
        );
        if repeated {
            let uncertain = replace_assignment_work_periods(&grouped, "2", 2, "PT1H0M0S");
            let uncertain = replace_assignment_work_periods(&uncertain, "3", 2, "PT1H0M0S");
            let (tasks, assignments) = uncertain.split_once("  <Assignments>").unwrap();
            let assignments = assignments
                .replacen(
                    "<ActualWork>PT5H0M0S</ActualWork>",
                    "<ActualWork>PT3H0M0S</ActualWork>",
                    1,
                )
                .replacen("<ActualOvertimeWork>PT1H0M0S</ActualOvertimeWork>", "", 1);
            let uncertain = format!("{tasks}  <Assignments>{assignments}");
            let err = format!("{:#}", mspdi::parse(&uncertain).unwrap_err());
            assert!(
                err.contains("allow more than one daily allocation"),
                "{err}"
            );
        }
        let folder = tempfile::tempdir().unwrap();
        let native = folder.path().join("grouped.jplan");
        save_native(&native, &imported).unwrap();
        assert_eq!(open_native(&native).unwrap(), imported);
    }
}

#[test]
fn repeated_weekly_actuals_are_distributed_within_each_covered_week() {
    let mut session = Session::new(Plan::new("Weatherproofing", date(9))).unwrap();
    let worker = Resource::new(ResourceId(0), "Installer", ResourceKind::Work);
    session.execute(Command::SaveResource(worker)).unwrap();
    add(&mut session, "Install", "52h", &[]);
    let start = at(9, 13);
    let finish = at(19, 17);
    let actual: BTreeMap<_, _> = [
        (9, 48),
        (12, 96),
        (13, 96),
        (14, 96),
        (15, 96),
        (16, 208),
        (19, 320),
    ]
    .into_iter()
    .map(|(day, minutes)| {
        (
            date(day),
            ActualWork {
                regular: WorkDuration::from_minutes(minutes),
                ..Default::default()
            },
        )
    })
    .collect();
    let mut settings = crew(&[A]);
    settings.planning.actual_start = Some(start);
    settings.planning.actual_finish = Some(finish);
    settings.planning.percent_complete = Some(100);
    settings.planning.assignments.insert(
        A,
        AssignmentProgress {
            actual: actual.clone(),
            actual_start: Some(start),
            actual_stop: Some(finish),
            actual_finish: Some(finish),
            remaining: Some(WorkDuration::ZERO),
            ..Default::default()
        },
    );
    assign(&mut session, FIRST, settings);
    let xml = mspdi::export(session.plan()).unwrap();
    let packed = replace_assignment_work_periods(&xml, "2", 3, "PT8H0M0S");
    let imported = mspdi::parse(&packed).unwrap();
    assert_eq!(
        imported.resources.tasks[&FIRST].planning.assignments[&A].actual,
        actual
    );
}
