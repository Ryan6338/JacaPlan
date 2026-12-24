use chrono::NaiveDate;
use jacaplan_core::{
    AssignmentAmount, Calendar, CapacityPeriod, Command, Dependency, FULL_UNITS, Link, Plan,
    Resource, ResourceId, ResourceKind, Session, Shift, TaskDuration, TaskId, TaskProgressEdit,
    TaskResources, WorkingCalendar,
    backlog::{Details, Edit as BacklogEdit},
    engineering::{
        Artefact, Edit, Endpoint, ExternalReference, Relationship, RelationshipKind,
        builds::{BuildPlan, MaterialDemand, Prerequisite},
        configurations::{
            ArtefactPin, ComponentKind, ConfigurationId, DraftEntry, DraftManifest,
            ReleaseApproval, RevisionAssurance,
        },
        gates::{Criterion, CriterionId, CriterionPhase, EvidenceState, GateDefinition},
        outcomes::{Outcome, ReleaseTarget},
        requirements::{
            RequirementDefinition, RequirementRevisionId, RequirementStatus, VerificationMethod,
        },
        verification::{
            Activity, EvidenceLink, LinkObservation, Outcome as VerificationOutcome, Run, Scope,
        },
    },
    facilities::{CapacityClass, Reservation},
    project_records::{
        ProjectRecord, ProjectRecordKind, SupplierCommitment,
        supplier_flow::{MaterialEvent, MaterialEventKind, SupplierFlow, SupplierStage},
    },
};

pub const PROJECT_FILE: &str = "tests/fixtures/kestrel-hardware.jplan";
pub const ENCLOSURE: &str = "Release enclosure drawing";
pub const SUPPLY: &str = "Machine and deliver enclosure";
pub const BUILD: &str = "EVT build commitment";
pub const SOAK: &str = "48-hour enclosure soak";
pub const EXIT: &str = "EVT design review";
pub const CHAMBER: &str = "Environmental chamber";

pub fn fixture() -> Plan {
    // Original synthetic follow-on to the Kestrel planning replay. No repository, provider or laboratory is contacted.
    let mut plan = Plan::new("Kestrel hardware follow-on", day(8));
    plan.calendar = Calendar::default();
    let mut session = Session::new(plan).unwrap();
    let bench = task(&mut session, "Characterize motor bench", "3h", &[]);
    session
        .execute(Command::SetTaskProgress {
            id: bench,
            edit: TaskProgressEdit::Percent(Some(100)),
        })
        .unwrap();
    let electrical = task(&mut session, "Review controller board", "4d", &[bench]);
    let mechanical = task(&mut session, ENCLOSURE, "2d", &[]);
    let vendor = task(&mut session, SUPPLY, "2d", &[mechanical]);
    let firmware = task(&mut session, "Qualify firmware revision", "7d", &[]);
    let commit = task(&mut session, BUILD, "0d", &[electrical, vendor, firmware]);
    let assemble = task(&mut session, "Assemble EVT units", "1d", &[commit]);
    let setup = task(
        &mut session,
        "Configure chamber instruments",
        "3h",
        &[assemble],
    );
    let soak = task(&mut session, SOAK, "2ed", &[setup]);
    let exit = task(&mut session, EXIT, "0d", &[soak]);

    let mut chamber = Resource::new(ResourceId(0), CHAMBER, ResourceKind::Work);
    chamber.planning.capacity_class = CapacityClass::Facility;
    chamber.planning.calendar = WorkingCalendar {
        week: std::array::from_fn(|_| {
            Some(vec![Shift {
                start: 0,
                finish: 1440,
            }])
        }),
        exceptions: Vec::new(),
    };
    chamber.planning.capacity = vec![CapacityPeriod {
        from: day(22),
        through: day(23),
        units: 0,
    }];
    session.execute(Command::SaveResource(chamber)).unwrap();
    let chamber = *session.plan().resources.pool.keys().next().unwrap();
    let mut settings = TaskResources::default();
    settings.planning.facility_reservations.insert(
        chamber,
        Reservation {
            units: 1,
            length: "48h".parse().unwrap(),
            contiguous: true,
        },
    );
    session
        .execute(Command::SetTaskResources { id: soak, settings })
        .unwrap();
    session
        .execute(Command::SaveResource(Resource::new(
            ResourceId(0),
            "Chamber technician",
            ResourceKind::Work,
        )))
        .unwrap();
    let technician = *session.plan().resources.pool.keys().next_back().unwrap();
    session
        .execute(Command::SetTaskResources {
            id: setup,
            settings: TaskResources {
                assignments: [(technician, AssignmentAmount::WorkUnits(FULL_UNITS))].into(),
                ..Default::default()
            },
        })
        .unwrap();

    session
        .execute(Command::Backlog(BacklogEdit::Add {
            details: Details {
                title: "Review stability data".into(),
                ..Default::default()
            },
            block: None,
        }))
        .unwrap();
    let backlog = session.plan().backlog.items()[0].id;
    engineering(
        &mut session,
        Edit::SaveOutcome {
            id: None,
            outcome: Outcome {
                title: "Demonstrate stable enclosure".into(),
                learning_objective: "Measure controller stability under soak".into(),
                completion_criteria: "Approve the scoped chamber report".into(),
            },
        },
    );
    let outcome = *session.plan().engineering.outcomes().keys().next().unwrap();
    engineering(
        &mut session,
        Edit::SaveRelease {
            id: None,
            release: ReleaseTarget {
                title: "EVT handoff".into(),
                phase: Some("Prototype".into()),
            },
        },
    );
    let release = *session.plan().engineering.releases().keys().next().unwrap();
    for relationship in [
        Relationship {
            from: Endpoint::Backlog(backlog),
            kind: RelationshipKind::ContributesTo,
            to: Endpoint::Outcome(outcome),
        },
        Relationship {
            from: Endpoint::Outcome(outcome),
            kind: RelationshipKind::RequiredFor,
            to: Endpoint::Release(release),
        },
    ] {
        engineering(&mut session, Edit::AddRelationship(relationship));
    }
    engineering(
        &mut session,
        Edit::SaveGate {
            id: None,
            definition: GateDefinition {
                title: EXIT.into(),
                milestone: exit,
                reviewer: "Design reviewer".into(),
                stage: Some("EVT".into()),
                outcome: Some(outcome),
                release: Some(release),
                criteria: [(
                    CriterionId(1),
                    Criterion {
                        title: "Qualified chamber results".into(),
                        owner: "Test lead".into(),
                        phase: CriterionPhase::Exit,
                        mandatory: true,
                        state: EvidenceState::Unknown,
                        evidence: Vec::new(),
                    },
                )]
                .into(),
            },
        },
    );

    let configuration = release_configuration(&mut session, "EVT-C", "PCB-C");
    session
        .execute(Command::SaveProjectRecord {
            id: None,
            record: Box::new(ProjectRecord {
                title: "Prototype enclosures".into(),
                owner: "Supply lead".into(),
                details:
                    "Standard supplier working calendar. The tracked lot is only partly accepted."
                        .into(),
                due: Some(day(11)),
                tasks: [mechanical, vendor].into(),
                kind: ProjectRecordKind::Supplier(SupplierCommitment {
                    supplier: "Synthetic enclosure supplier".into(),
                    reference: "EVT enclosure lot".into(),
                    flow: Some(Box::new(SupplierFlow {
                        required: 8,
                        ordered: 8,
                        ordered_on: Some(day(8)),
                        forecast_delivery: Some(day(11)),
                        anchors: [
                            (SupplierStage::Release, mechanical),
                            (SupplierStage::Fabrication, vendor),
                        ]
                        .into(),
                        events: vec![
                            MaterialEvent {
                                date: day(11),
                                lot: "EVT lot A".into(),
                                result: MaterialEventKind::Receipt { quantity: 4 },
                            },
                            MaterialEvent {
                                date: day(12),
                                lot: "EVT lot A".into(),
                                result: MaterialEventKind::Inspection {
                                    accepted: 3,
                                    rejected: 1,
                                    inspector: "Incoming inspection".into(),
                                },
                            },
                        ],
                        ..Default::default()
                    })),
                    ..Default::default()
                }),
            }),
        })
        .unwrap();
    let supplier = *session
        .plan()
        .project_records
        .entries
        .keys()
        .next()
        .unwrap();
    engineering(
        &mut session,
        Edit::SaveBuild {
            id: None,
            planned: Box::new(BuildPlan {
                title: "EVT controller build".into(),
                owner: "Build lead".into(),
                objective: "Confirm enclosure fit and controller stability".into(),
                milestone: commit,
                configuration,
                quantity: 8,
                minimum: 4,
                materials: [(
                    supplier,
                    MaterialDemand {
                        per_unit: 1,
                        spares: 0,
                        yield_percent: 100,
                        reserved: 3,
                    },
                )]
                .into(),
                prerequisites: [(
                    "Accepted assembly fit evidence".into(),
                    Prerequisite::Evidence {
                        task: Some(electrical),
                        review: None,
                    },
                )]
                .into(),
            }),
        },
    );
    let pcb = requirement(&mut session, "PCB", "Verify controller continuity", commit);
    let thermal = requirement(
        &mut session,
        "THERMAL",
        "Verify enclosure stability during soak",
        commit,
    );
    let _fit = requirement(&mut session, "FIT", "Verify assembly fit", commit);
    for (requirement, object) in [(pcb, "pcb"), (thermal, "cad")] {
        let artefact = *session
            .plan()
            .engineering
            .artefacts()
            .iter()
            .find(|(_, artefact)| artefact.reference.object == object)
            .unwrap()
            .0;
        engineering(
            &mut session,
            Edit::AddRelationship(Relationship {
                from: Endpoint::Requirement(requirement),
                kind: RelationshipKind::AllocatedTo,
                to: Endpoint::Artefact(artefact),
            }),
        );
    }
    for (requirement, assigned, title) in [
        (pcb, electrical, "Continuity inspection"),
        (thermal, soak, "Chamber stability test"),
    ] {
        engineering(
            &mut session,
            Edit::SaveVerification {
                id: None,
                activity: Activity {
                    title: title.into(),
                    owner: "Test lead".into(),
                    scope: Scope {
                        requirement,
                        configuration,
                        build: None,
                    },
                    method: VerificationMethod::Test,
                    task: Some(assigned),
                    procedure: None,
                },
            },
        );
    }
    let continuity = *session
        .plan()
        .engineering
        .verification_activities()
        .keys()
        .next()
        .unwrap();
    engineering(
        &mut session,
        Edit::RecordVerification(Run {
            activity: continuity,
            recorded: day(12),
            reviewer: "Test lead".into(),
            outcome: VerificationOutcome::Passed,
            evidence: vec![EvidenceLink {
                label: "Archived continuity sheet".into(),
                url: "https://example.invalid/kestrel/continuity".into(),
                observation: Some(LinkObservation {
                    checked: day(12),
                    available: false,
                }),
            }],
            design: Default::default(),
        }),
    );
    let chamber_trial = *session
        .plan()
        .engineering
        .verification_activities()
        .keys()
        .next_back()
        .unwrap();
    engineering(
        &mut session,
        Edit::RecordVerification(Run {
            activity: chamber_trial,
            recorded: day(12),
            reviewer: "Test lead".into(),
            outcome: VerificationOutcome::Passed,
            evidence: vec![EvidenceLink {
                label: "Archived chamber trial".into(),
                url: "https://example.invalid/kestrel/chamber-trial".into(),
                observation: Some(LinkObservation {
                    checked: day(12),
                    available: true,
                }),
            }],
            design: Default::default(),
        }),
    );
    session.execute(Command::CaptureBaseline(day(8))).unwrap();
    session.plan().clone()
}

pub fn release_configuration(session: &mut Session, revision: &str, pcb: &str) -> ConfigurationId {
    let mut entries = std::collections::BTreeMap::new();
    for (title, object, revision, kind) in [
        ("Controller PCB", "pcb", pcb, ComponentKind::Pcb),
        ("Enclosure CAD", "cad", "M-2", ComponentKind::Mechanical),
        (
            "Controller firmware",
            "firmware",
            "FW-7",
            ComponentKind::Firmware,
        ),
    ] {
        let url = format!("https://example.invalid/kestrel/{object}/{revision}");
        let id = session
            .plan()
            .engineering
            .artefacts()
            .iter()
            .find_map(|(&id, artefact)| (artefact.reference.url == url).then_some(id));
        let artefact = id.unwrap_or_else(|| {
            engineering(
                session,
                Edit::SaveArtefact {
                    id: None,
                    artefact: Artefact {
                        title: title.into(),
                        archived: false,
                        reference: ExternalReference {
                            source: "Synthetic design archive".into(),
                            object: object.into(),
                            url,
                            revision: Some(revision.into()),
                            observation: None,
                        },
                    },
                },
            );
            *session
                .plan()
                .engineering
                .artefacts()
                .keys()
                .next_back()
                .unwrap()
        });
        entries.insert(
            title.into(),
            DraftEntry {
                kind,
                required: true,
                pin: Some(ArtefactPin {
                    artefact,
                    assurance: RevisionAssurance::VersionLabel,
                }),
            },
        );
    }
    let manifest = DraftManifest {
        title: "Kestrel EVT assembly".into(),
        owner: "Configuration lead".into(),
        revision: revision.into(),
        entries,
    };
    engineering(
        session,
        Edit::SaveConfiguration {
            id: None,
            manifest: manifest.clone(),
        },
    );
    let graph = &session.plan().engineering;
    let id = *graph.configurations().keys().next_back().unwrap();
    let reviewed_entries = graph.configuration_entries(id).unwrap();
    engineering(
        session,
        Edit::ReleaseConfiguration {
            id,
            approval: ReleaseApproval {
                released: day(8),
                released_by: "Design reviewer".into(),
                reviewed: manifest,
                reviewed_entries,
                exceptions: Default::default(),
            },
        },
    );
    id
}

fn requirement(
    session: &mut Session,
    key: &str,
    statement: &str,
    target: TaskId,
) -> RequirementRevisionId {
    engineering(
        session,
        Edit::NewRequirement {
            key: key.into(),
            definition: RequirementDefinition {
                revision: "1".into(),
                statement: statement.into(),
                owner: "Test lead".into(),
                rationale: "Prototype readiness evidence".into(),
                source: None,
                status: RequirementStatus::Active,
                verification: Some(VerificationMethod::Test),
            },
        },
    );
    let id = *session
        .plan()
        .engineering
        .requirement_revisions()
        .keys()
        .next_back()
        .unwrap();
    engineering(
        session,
        Edit::AddRelationship(Relationship {
            from: Endpoint::Requirement(id),
            kind: RelationshipKind::Targets,
            to: Endpoint::Task(target),
        }),
    );
    id
}

pub fn task(session: &mut Session, name: &str, duration: &str, prerequisites: &[TaskId]) -> TaskId {
    session
        .execute(Command::AddLinked {
            after: session.plan().tasks.last().map(|task| task.id),
            name: name.into(),
            duration: duration.parse::<TaskDuration>().unwrap(),
            predecessors: prerequisites
                .iter()
                .map(|&predecessor| Dependency {
                    predecessor,
                    link: Link::default(),
                })
                .collect(),
        })
        .unwrap()
        .unwrap()
}

pub fn engineering(session: &mut Session, edit: Edit) {
    session.execute(Command::Engineering(edit)).unwrap();
}

pub fn day(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 6, day).unwrap()
}
