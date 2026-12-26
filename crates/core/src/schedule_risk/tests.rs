use chrono::NaiveDate;

use super::*;
use crate::{Command, Dependency, DurationBasis, Link, Session, TaskDuration};

#[test]
fn accepting_a_new_external_window_invalidates_the_saved_forecast() {
    use crate::master::{ExternalLink, ExternalWindow, ProjectId, StandaloneLink, TaskRef};

    let mut session = project();
    let successor = add_elapsed(&mut session, "Validate delivery", 60, None);
    let start = session.plan().start.and_hms_opt(8, 0, 0).unwrap();
    let mut links = session.plan().external_links.clone();
    links.entries.push(StandaloneLink {
        link: ExternalLink {
            predecessor: TaskRef {
                project: ProjectId(1).into(),
                task: TaskId(1),
            },
            successor: TaskRef {
                project: ProjectId(2).into(),
                task: successor,
            },
            link: Link::default(),
        },
        source_name: "Supplier".into(),
        task_name: "Deliver equipment".into(),
        window: ExternalWindow {
            start,
            finish: start,
            duration: minutes(0),
        },
    });
    session
        .execute(Command::SetExternalLinks(links.clone()))
        .unwrap();
    let simulation = simulate(session.plan(), options(64), |_| true).unwrap();
    session
        .execute(Command::ScheduleRisk(Edit::Save(Box::new(SavedRun {
            recorded: chrono::DateTime::UNIX_EPOCH,
            simulation: simulation.clone(),
        }))))
        .unwrap();
    assert!(
        session
            .plan()
            .schedule_risk
            .current(session.plan())
            .is_some()
    );

    links.entries[0].task_name = "Deliver camera".into();
    session
        .execute(Command::SetExternalLinks(links.clone()))
        .unwrap();
    assert!(simulation.is_current(session.plan()));

    let later = start + chrono::Duration::days(2);
    links.entries[0].window.start = later;
    links.entries[0].window.finish = later;
    session.execute(Command::SetExternalLinks(links)).unwrap();
    assert!(
        session
            .plan()
            .schedule_risk
            .current(session.plan())
            .is_none()
    );
    let refreshed = simulate(session.plan(), options(64), |_| true).unwrap();
    assert!(refreshed.finish.percentiles.p90 > simulation.finish.percentiles.p90);
    assert!(refreshed.is_current(session.plan()));
}

#[test]
fn deterministic_schedule_uses_exact_finish_and_distinguishes_slack() {
    let mut session = project();
    let long = add_elapsed(&mut session, "Build unit", 360, None);
    let short = add_elapsed(&mut session, "Prepare notes", 30, None);
    let milestone = add_elapsed(&mut session, "Review unit", 0, Some(long));
    let run = simulate(session.plan(), options(64), |_| true).unwrap();
    let finish = session.schedule().finish.unwrap().datetime();
    assert_eq!(
        run.finish.percentiles,
        Percentiles {
            p50: finish,
            p80: finish,
            p90: finish
        }
    );
    assert_eq!(run.milestones[&milestone].percentiles.p90, finish);
    assert_eq!(
        run.task_finishes[&milestone],
        run.milestones[&milestone].percentiles
    );
    assert_eq!(run.task_finishes[&long], run.finish.percentiles);
    assert_eq!(
        run.task_finishes[&short].p90,
        session.schedule().rows[session.plan().index(short).unwrap()]
            .finish
            .datetime()
    );
    assert_eq!(run.criticality[&long].percent(), Some(100));
    assert_eq!(run.criticality[&short].percent(), Some(0));
    assert!(run.drivers.is_empty());
}

#[test]
fn simulation_relevels_unlinked_tasks_sharing_one_person_when_enabled() {
    use crate::{
        AssignmentAmount, FULL_UNITS, LevelOptions, Resource, ResourceId, ResourceKind,
        TaskResources,
    };
    let mut session = project();
    session
        .execute(Command::SaveResource(Resource::new(
            ResourceId(0),
            "Technician",
            ResourceKind::Work,
        )))
        .unwrap();
    let mut add = |name: &str, duration, priority| {
        let id = session
            .execute(Command::Add {
                after: None,
                name: name.into(),
                duration: minutes(duration),
                predecessors: vec![],
            })
            .unwrap()
            .unwrap();
        let mut settings = TaskResources::default();
        settings
            .assignments
            .insert(ResourceId(1), AssignmentAmount::WorkUnits(FULL_UNITS));
        settings.planning.priority = priority;
        session
            .execute(Command::SetTaskResources { id, settings })
            .unwrap();
        id
    };
    let first = add("Setup", 120, 750);
    let second = add("Inspection", 60, 500);
    session
        .execute(Command::ScheduleRisk(Edit::Profile {
            task: first,
            profile: Some(Profile::default()),
        }))
        .unwrap();
    let parallel = simulate(session.plan(), options(100), |_| true).unwrap();
    let fixed = parallel.task_finishes[&second];
    assert_eq!(fixed.p50, fixed.p90);
    assert!(fixed.p90 < parallel.task_finishes[&first].p50);
    assert!(!session.schedule().resources.overallocations.is_empty());

    session
        .execute(Command::ApplyLeveling(LevelOptions::default()))
        .unwrap();
    let leveled = simulate(session.plan(), options(100), |_| true).unwrap();
    assert!(session.schedule().resources.overallocations.is_empty());
    let setup = leveled.task_finishes[&first];
    let inspection = leveled.task_finishes[&second];
    assert_eq!(setup, parallel.task_finishes[&first]);
    assert!(inspection.p90 > inspection.p50);
    for (before, after) in [
        (setup.p50, inspection.p50),
        (setup.p80, inspection.p80),
        (setup.p90, inspection.p90),
    ] {
        assert_eq!(after - before, chrono::Duration::hours(1));
    }
    assert_eq!(inspection, leveled.finish.percentiles);
    session.execute(Command::LevelResources(false)).unwrap();
    assert_eq!(
        simulate(session.plan(), options(100), |_| true)
            .unwrap()
            .task_finishes,
        parallel.task_finishes
    );
}

#[test]
fn elapsed_triangular_percentiles_agree_with_the_analytic_distribution() {
    let mut session = project();
    let task = add_elapsed(&mut session, "Unattended soak", 180, None);
    let profile = |distribution| {
        Command::ScheduleRisk(Edit::Profile {
            task,
            profile: Some(Profile {
                class: Class::Low,
                range: Some(Range {
                    optimistic: minutes(60),
                    pessimistic: minutes(300),
                }),
                distribution,
            }),
        })
    };
    session.execute(profile(Distribution::Triangular)).unwrap();
    let original = session.plan().clone();
    let start = session.schedule().rows[0].start.datetime();
    let options = options(2_000);
    let sample = simulate(session.plan(), options, |_| true).unwrap();
    assert_eq!(sample, simulate(session.plan(), options, |_| true).unwrap());
    assert_eq!(session.plan(), &original);
    let values = sample.finish.percentiles;
    assert_eq!(sample.task_finishes[&task], values);
    for (actual, expected) in [(values.p50, 180), (values.p80, 224), (values.p90, 246)] {
        assert!((actual.signed_duration_since(start).num_minutes() - expected).abs() < 10);
    }
    session.execute(profile(Distribution::Pert)).unwrap();
    let pert = simulate(session.plan(), options, |_| true).unwrap();
    assert!(pert.finish.percentiles.p90 < values.p90);
    assert!(pert.finish.percentiles.p90 > pert.finish.percentiles.p50);
}

#[test]
fn risk_class_labels_reflect_the_project_ranges_and_round_trip() {
    let mut ranges = ClassRanges::default();
    for (class, label) in Class::ALL.into_iter().zip([
        "Low (-10%/+20%)",
        "Medium (-15%/+50%)",
        "High (-20%/+100%)",
        "Very high (-25%/+200%)",
    ]) {
        assert_eq!(ranges.label(class), label);
        assert_eq!(ranges.parse_class(label), Some(class));
        assert_eq!(ranges.parse_class(class.label()), Some(class));
    }
    ranges.low = Multipliers {
        optimistic_percent: 95,
        pessimistic_percent: 110,
    };
    assert_eq!(ranges.label(Class::Low), "Low (-5%/+10%)");
    assert_eq!(ranges.parse_class("low (-5%/+10%)"), Some(Class::Low));
    assert_eq!(ranges.parse_class("Low (invalid)"), None);
}

#[test]
fn risk_profiles_require_a_class_and_reject_obsolete_events() {
    let incomplete =
        r#"{"class":null,"range":{"optimistic":60,"pessimistic":300},"distribution":"pert"}"#;
    assert!(serde_json::from_str::<Profile>(incomplete).is_err());
    assert!(serde_json::from_str::<ScheduleRisk>(r#"{"events":{}}"#).is_err());
    let profile = Profile::default();
    assert_eq!(
        serde_json::from_value::<Profile>(serde_json::to_value(profile).unwrap()).unwrap(),
        profile
    );
}

fn project() -> Session {
    Session::new(Plan::new(
        "Hardware test",
        NaiveDate::from_ymd_opt(2026, 6, 8).unwrap(),
    ))
    .unwrap()
}

fn minutes(amount: u64) -> WorkDuration {
    WorkDuration::from_minutes(amount)
}

fn options(iterations: u32) -> Options {
    Options {
        iterations,
        seed: 42,
    }
}

fn add_elapsed(
    session: &mut Session,
    name: &str,
    duration: u64,
    predecessor: Option<TaskId>,
) -> TaskId {
    session
        .execute(Command::AddLinked {
            after: predecessor,
            name: name.into(),
            duration: TaskDuration {
                estimated: None,
                length: minutes(duration),
                basis: DurationBasis::Elapsed,
            },
            predecessors: predecessor
                .into_iter()
                .map(|predecessor| Dependency {
                    predecessor,
                    link: Link::default(),
                })
                .collect(),
        })
        .unwrap()
        .unwrap()
}
