use chrono::{NaiveDateTime, TimeZone, Utc};
use jacaplan_core::{
    Command, Plan, Session, TaskId, WorkDuration,
    engineering::{
        Edit, Endpoint, Relationship, RelationshipKind,
        builds::{BuildExecution, EvidenceReview, Prerequisite},
        gates::{CriterionId, DecisionResult, EvidenceState, GateDecision, ReviewState},
        readiness::{self, Destination, Domain, EvidenceStateSummary, State},
        verification::CoverageState,
    },
    facilities,
    project_records::{
        AcceptanceEvidence, ChangeDecision, ChangeStatus, ProjectRecord, ProjectRecordKind,
        change_impact::{Assessment, AssessmentState, ChangeImpact, Subject, preview_change},
    },
    scenarios::{self, Proposal, Scenario},
};
use jacaplan_formats::{open_native, reports, save_native};

#[path = "support/kestrel_hardware.rs"]
mod kestrel;

#[test]
fn kestrel_hardware_replays_delay_recovery_and_evidence_without_losing_history() {
    use kestrel::{BUILD, CHAMBER, ENCLOSURE, EXIT, SOAK, SUPPLY, day, engineering};

    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(kestrel::PROJECT_FILE);
    let original = open_native(&fixture).unwrap();
    assert_eq!(
        original,
        kestrel::fixture(),
        "regenerate the checked-in plan from the committed fixture generator"
    );
    let mut session = Session::new(original.clone()).unwrap();
    let enclosure = task(&original, ENCLOSURE);
    let vendor = task(&original, SUPPLY);
    let build_task = task(&original, BUILD);
    let soak = task(&original, SOAK);
    let exit = task(&original, EXIT);
    let bench = task(&original, "Characterize motor bench");
    let electrical = task(&original, "Review controller board");
    let setup = task(&original, "Configure chamber instruments");
    let chamber = *original
        .resources
        .pool
        .iter()
        .find(|(_, resource)| resource.name == CHAMBER)
        .unwrap()
        .0;
    let (&build, initial_build) = original.engineering.builds().iter().next().unwrap();
    let configuration = initial_build.planned.configuration;
    let pins = original
        .engineering
        .configuration_entries(configuration)
        .unwrap();
    let pin = |name: &str| pins[name].source.as_ref().unwrap().pin.artefact;
    let pcb = pin("Controller PCB");
    assert_eq!(
        original.engineering.artefacts()[&pcb]
            .reference
            .revision
            .as_deref(),
        Some("PCB-C")
    );
    assert_eq!(
        original.engineering.artefacts()[&pin("Enclosure CAD")]
            .reference
            .revision
            .as_deref(),
        Some("M-2")
    );
    assert_eq!(
        original.engineering.artefacts()[&pin("Controller firmware")]
            .reference
            .revision
            .as_deref(),
        Some("FW-7")
    );
    let report = readiness::calculate(&original, session.schedule(), Utc::now()).unwrap();
    let target = report
        .targets
        .iter()
        .find(|target| target.id == Destination::Build(build))
        .unwrap();
    assert_eq!(target.owner, "Build lead");
    assert_eq!(target.state, State::Blocked);
    assert!(
        target
            .facts
            .iter()
            .any(|fact| fact.domain == Domain::Supply && fact.reason.contains("3 accepted"))
    );
    assert!(
        target
            .facts
            .iter()
            .any(|fact| fact.domain == Domain::Verification
                && fact.evidence == EvidenceStateSummary::Unavailable)
    );
    let history = original.engineering.verification_runs().clone();
    let baseline = original.baseline.clone();
    let bench_actual = row(&session, bench).actual_finish;
    assert!(bench_actual.is_some());
    let stats = original
        .engineering
        .build_readiness(build, &original, session.schedule())
        .unwrap();
    assert_eq!(stats.max_material_supported, Some(3));

    let bad_link = Command::Engineering(Edit::AddRelationship(Relationship {
        from: Endpoint::Task(electrical),
        kind: RelationshipKind::Produces,
        to: Endpoint::Task(bench),
    }));
    assert!(session.execute(bad_link).is_err());
    assert_eq!(session.plan(), &original);
    let original_build = finish(&session, build_task);
    let material = finish(&session, vendor);
    let original_soak = row(&session, soak).start.datetime();
    assert_eq!(working_days(&original, material, original_build), 3);
    assert!(
        facilities::occupancy(&original, session.schedule(), chamber)
            .unwrap()
            .conflicts
            .is_empty()
    );

    let delay = Proposal {
        name: "Enclosure drawing released five working days late".into(),
        assumptions:
            "The supplier keeps the agreed fabrication duration and follows the standard calendar."
                .into(),
        edits: vec![scenarios::Edit::Duration {
            task: enclosure,
            duration: "7d".parse().unwrap(),
        }],
    };
    let preview = Scenario::preview(delay.clone(), &session).unwrap();
    assert_eq!(session.plan(), &original);
    let change = preview
        .comparison
        .milestones
        .iter()
        .find(|change| change.task == build_task)
        .unwrap();
    let delayed_build = change.timing.after.finish.unwrap();
    assert_eq!(working_days(&original, original_build, delayed_build), 2);
    session
        .execute(Command::SaveScenario {
            index: None,
            proposal: delay,
        })
        .unwrap();
    session.execute(Command::ApplyScenario(0)).unwrap();
    assert_eq!(finish(&session, build_task), delayed_build);
    assert_eq!(
        working_days(&original, material, finish(&session, vendor)),
        5
    );
    let delayed_soak = row(&session, soak).start.datetime();
    let conflict = facilities::occupancy(session.plan(), session.schedule(), chamber).unwrap();
    assert!(
        conflict
            .conflicts
            .iter()
            .any(|entry| entry.available == 0 && entry.tasks.contains(&soak))
    );
    let next = facilities::next_available(session.plan(), session.schedule(), chamber, soak)
        .unwrap()[0]
        .start;
    assert!(next.date() > day(23) && next > delayed_soak);
    let delayed = session.plan().clone();
    let Command::SetTaskRules {
        id,
        constraint,
        deadline,
    } = facilities::move_to_facility_slot(&session, chamber, soak).unwrap()
    else {
        panic!("expected a revision-checked slot proposal");
    };
    let recovery = Proposal {
        name: "Reserve the next continuous chamber slot".into(),
        assumptions:
            "Calibration closes the chamber on 22 and 23 June. Keep the 48-hour occupation intact."
                .into(),
        edits: vec![scenarios::Edit::TaskRules {
            task: id,
            constraint,
            deadline,
        }],
    };
    let recovery_preview = Scenario::preview(recovery.clone(), &session).unwrap();
    let delayed_exit = finish(&session, exit);
    assert!(recovery_preview.comparison.finish.after.unwrap() > delayed_exit);
    assert_eq!(session.plan(), &delayed);
    session
        .execute(Command::SaveScenario {
            index: None,
            proposal: recovery,
        })
        .unwrap();
    session
        .execute(Command::Add {
            after: None,
            name: "One unrelated planning edit".into(),
            duration: WorkDuration::DAY,
            predecessors: Vec::new(),
        })
        .unwrap();
    let stale = session.plan().clone();
    assert!(session.execute(Command::ApplyScenario(1)).is_err());
    assert_eq!(session.plan(), &stale);
    session.execute(Command::Undo).unwrap();
    session.execute(Command::ApplyScenario(1)).unwrap();
    assert_eq!(row(&session, soak).start.datetime(), next);
    let resolved = facilities::occupancy(session.plan(), session.schedule(), chamber).unwrap();
    assert!(resolved.conflicts.is_empty());
    let span = resolved
        .bookings
        .iter()
        .find(|booking| booking.task == soak)
        .unwrap()
        .span;
    assert_eq!((span.finish - span.start).num_hours(), 48);
    assert_eq!(
        session.schedule().resources.task_totals[&setup].0.minutes(),
        180
    );

    let (&gate, details) = session.plan().engineering.gates().iter().next().unwrap();
    let mut definition = details.definition.clone();
    let record_gate = |reviewed| {
        Command::Engineering(Edit::RecordGateDecision {
            id: gate,
            decision: GateDecision {
                recorded: Utc.with_ymd_and_hms(2026, 6, 26, 16, 0, 0).unwrap(),
                decided_by: "Design reviewer".into(),
                rationale: "Reviewed the acceptance checklist.".into(),
                reviewed,
                result: DecisionResult::Proceed,
            },
        })
    };
    assert!(session.execute(record_gate(definition.clone())).is_err());
    let mut planned = session.plan().engineering.builds()[&build].planned.clone();
    planned.minimum = 3;
    planned.prerequisites.insert(
        "Accepted assembly fit evidence".into(),
        Prerequisite::Evidence {
            task: Some(electrical),
            review: Some(EvidenceReview {
                recorded: day(18),
                checked_by: "Assembly reviewer".into(),
                note: "Approved fit for the three accepted housings.".into(),
                accepted: true,
            }),
        },
    );
    engineering(
        &mut session,
        Edit::SaveBuild {
            id: Some(build),
            planned: Box::new(planned.clone()),
        },
    );
    engineering(
        &mut session,
        Edit::RecordBuild {
            id: build,
            execution: BuildExecution {
                recorded: day(19),
                recorded_by: "Build lead".into(),
                configuration,
                quantity: 3,
                reason: "Build the accepted pilot quantity.".into(),
            },
        },
    );
    let criterion = definition.criteria.get_mut(&CriterionId(1)).unwrap();
    criterion.state = EvidenceState::Satisfied;
    criterion.evidence.push(AcceptanceEvidence {
        label: "Signed chamber review".into(),
        location: "https://example.invalid/kestrel/evt-review".into(),
    });
    engineering(
        &mut session,
        Edit::SaveGate {
            id: Some(gate),
            definition: definition.clone(),
        },
    );
    session.execute(record_gate(definition)).unwrap();
    assert_eq!(
        session.plan().engineering.gates()[&gate].review_state(),
        ReviewState::Proceed
    );

    let follow_up = kestrel::release_configuration(&mut session, "EVT-D", "PCB-D");
    assert_ne!(configuration, follow_up);
    let mut next_build = planned;
    next_build.title = "EVT-D follow-on".into();
    next_build.configuration = follow_up;
    next_build.materials.clear();
    engineering(
        &mut session,
        Edit::SaveBuild {
            id: None,
            planned: Box::new(next_build),
        },
    );
    let changed = Subject::Linked(Endpoint::Artefact(pcb));
    let electrical_subject = Subject::Linked(Endpoint::Task(electrical));
    session
        .execute(Command::SaveProjectRecord {
            id: None,
            record: Box::new(ProjectRecord {
                title: "Controller drawing PCB-D".into(),
                owner: "Board lead".into(),
                due: None,
                details: "Inspect the PCB-D design revision.".into(),
                tasks: [electrical].into(),
                kind: ProjectRecordKind::Change {
                    status: ChangeStatus::Approved,
                    decision: Some(ChangeDecision {
                        date: day(26),
                        decided_by: "Design reviewer".into(),
                        rationale: "Repeat the board review.".into(),
                    }),
                    impact: Some(Box::new(ChangeImpact {
                        origins: [changed].into(),
                        assessments: vec![Assessment {
                            subject: electrical_subject,
                            owner: "Board lead".into(),
                            state: AssessmentState::Confirmed,
                            rationale: "Allow a review day for the changed pattern.".into(),
                            external_action: None,
                        }],
                        edits: vec![scenarios::Edit::Duration {
                            task: electrical,
                            duration: "5d".parse().unwrap(),
                        }],
                        applied: None,
                    })),
                },
            }),
        })
        .unwrap();
    let change = *session
        .plan()
        .project_records
        .entries
        .keys()
        .next_back()
        .unwrap();
    let preview = preview_change(&session, change).unwrap();
    session
        .execute(Command::ApplyChangeImpact {
            preview: Box::new(preview),
            date: day(26),
        })
        .unwrap();
    let graph = &session.plan().engineering;
    let mut activity = graph.verification_activities().values();
    let continuity = activity.next().unwrap().scope;
    let stability = activity.next().unwrap().scope;
    assert_eq!(
        graph
            .verification_coverage_with_impacts(session.plan(), continuity)
            .state,
        CoverageState::ReviewRequired
    );
    assert_eq!(
        graph
            .verification_coverage_with_impacts(session.plan(), stability)
            .state,
        CoverageState::Passed
    );
    assert_eq!(graph.verification_runs(), &history);
    assert_eq!(graph.builds()[&build].actual.as_ref().unwrap().quantity, 3);
    assert_eq!(
        graph.builds()[&build]
            .actual
            .as_ref()
            .unwrap()
            .configuration,
        configuration
    );
    assert_eq!(session.plan().baseline, baseline);
    assert_eq!(row(&session, bench).actual_finish, bench_actual);

    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("kestrel-recovered.jplan");
    save_native(&path, session.plan()).unwrap();
    let reopened = Session::new(open_native(&path).unwrap()).unwrap();
    assert_eq!(reopened.plan(), session.plan());
    let final_report =
        readiness::calculate(reopened.plan(), reopened.schedule(), report.generated).unwrap();
    assert_eq!(
        final_report,
        readiness::calculate(session.plan(), session.schedule(), report.generated).unwrap()
    );
    let csv = reports::csv(
        reopened.plan(),
        reopened.schedule(),
        reports::CsvReport::EngineeringReadiness,
    );
    assert!(csv.contains(final_report.revision.as_str()));
    assert!(csv.contains("Verify controller continuity") && csv.contains("EVT-D"));
    let xml = jacaplan_formats::mspdi::export(reopened.plan())
        .unwrap_err()
        .to_string();
    assert!(xml.contains("cannot store"));
    println!(
        "Build {original_build} → {delayed_build} (five working days minus three days of material buffer)"
    );
    println!(
        "Soak start {original_soak} → {delayed_soak} → {next}; the recovered slot occupies the chamber for 48 hours"
    );
    println!(
        "Gate: rejected without evidence, then approved by {}. Saved and reopened source revision {}.",
        graph.gates()[&gate].definition.reviewer,
        final_report.revision.as_str()
    );
}

fn task(plan: &Plan, title: &str) -> TaskId {
    plan.tasks
        .iter()
        .find(|task| task.name == title)
        .unwrap()
        .id
}

fn row(session: &Session, task: TaskId) -> &jacaplan_core::Timing {
    &session.schedule().rows[session.plan().index(task).unwrap()]
}

fn finish(session: &Session, task: TaskId) -> NaiveDateTime {
    row(session, task).finish.datetime()
}

fn working_days(plan: &Plan, first: NaiveDateTime, last: NaiveDateTime) -> usize {
    std::iter::successors(first.date().succ_opt(), |date| date.succ_opt())
        .take_while(|date| *date <= last.date())
        .filter(|date| plan.project_is_working(*date))
        .count()
}
