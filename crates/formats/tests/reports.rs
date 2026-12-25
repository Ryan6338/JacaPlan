#[path = "reports/charts.rs"]
mod charts;
#[path = "reports/organizer.rs"]
mod organizer;

mod support;

use chrono::NaiveDate;
use jacaplan_core::{
    AssignmentAmount, Command, FULL_UNITS, GanttFilter, GanttView, Resource, ResourceId,
    ResourceKind, Session, TaskId, TaskResources, WorkDuration,
};
use jacaplan_formats::{open_native, parse_native, reports, save_native};
use reports::{CsvReport, GanttPdf};

use support::{SAMPLE, sample};

#[test]
fn pvt_handover_preserves_reviewed_evidence_and_reassesses_only_the_revised_instruction() {
    use jacaplan_core::{
        Plan,
        engineering::{
            Artefact, Edit, ExternalReference,
            configurations::{
                ArtefactPin, ComponentKind, DraftEntry, DraftManifest, ReleaseApproval,
                RevisionAssurance,
            },
            gates::DecisionResult,
            manufacturing::{Category, CheckState, Disposition, Edit as HandoverEdit, Template},
            requirements::{RequirementDefinition, RequirementStatus, VerificationMethod},
            verification::{Activity, EvidenceLink, Outcome, Run, Scope},
        },
        project_records::{
            AcceptanceCriterion, AcceptanceEvidence, AcceptanceOutcome, AcceptedException,
        },
    };

    let date = NaiveDate::from_ymd_opt(2026, 6, 10).unwrap();
    let recorded = date.and_hms_opt(14, 0, 0).unwrap().and_utc();
    let mut session = Session::new(Plan::new("Controller PVT", date)).unwrap();
    let milestone = session
        .execute(Command::Add {
            after: None,
            name: "Release to production".into(),
            duration: WorkDuration::ZERO,
            predecessors: Vec::new(),
        })
        .unwrap()
        .unwrap();
    let acceptance = vec![AcceptanceCriterion {
        title: "Customer acceptance".into(),
        tasks: [milestone].into(),
        evidence: vec![AcceptanceEvidence {
            label: "Handover minutes".into(),
            location: "Project records".into(),
        }],
        outcome: AcceptanceOutcome::Accepted,
    }];
    session
        .execute(Command::SaveAcceptanceCriteria(acceptance))
        .unwrap();
    let closeout = session.plan().project_records.clone();
    let schedule = session.schedule().clone();
    let add_artefact = |session: &mut Session, title: &str, revision: &str, slug: &str| {
        session
            .execute(Command::Engineering(Edit::SaveArtefact {
                id: None,
                artefact: Artefact {
                    title: title.into(),
                    archived: false,
                    reference: ExternalReference {
                        source: "Engineering vault".into(),
                        object: slug.into(),
                        revision: Some(revision.into()),
                        url: format!("https://example.invalid/{slug}"),
                        observation: None,
                    },
                },
            }))
            .unwrap();
        *session
            .plan()
            .engineering
            .artefacts()
            .keys()
            .next_back()
            .unwrap()
    };
    let bom = add_artefact(&mut session, "Controller BOM", "BOM-17", "bom/17");
    let instruction = add_artefact(
        &mut session,
        "Assembly work instruction",
        "WI-A",
        "work-instruction/a",
    );
    let procedure = add_artefact(
        &mut session,
        "Production electrical test",
        "TP-3",
        "test-procedure/3",
    );
    let manifest = DraftManifest {
        title: "Controller production assembly".into(),
        owner: "Configuration lead".into(),
        revision: "PVT-C".into(),
        entries: [(
            "Production BOM".into(),
            DraftEntry {
                kind: ComponentKind::Bom,
                required: true,
                pin: Some(ArtefactPin {
                    artefact: bom,
                    assurance: RevisionAssurance::VersionLabel,
                }),
            },
        )]
        .into(),
    };
    session
        .execute(Command::Engineering(Edit::SaveConfiguration {
            id: None,
            manifest: manifest.clone(),
        }))
        .unwrap();
    let graph = &session.plan().engineering;
    let configuration = *graph.configurations().keys().next_back().unwrap();
    let approval = ReleaseApproval {
        released: date,
        released_by: "Configuration lead".into(),
        reviewed: manifest,
        reviewed_entries: graph.configuration_entries(configuration).unwrap(),
        exceptions: Default::default(),
    };
    session
        .execute(Command::Engineering(Edit::ReleaseConfiguration {
            id: configuration,
            approval,
        }))
        .unwrap();
    session
        .execute(Command::Engineering(Edit::NewRequirement {
            key: "ELEC-FINAL".into(),
            definition: RequirementDefinition {
                revision: "3".into(),
                statement: "Electrical acceptance passes on the released assembly".into(),
                owner: "Quality lead".into(),
                rationale: "Verify the production electrical limits".into(),
                source: None,
                status: RequirementStatus::Active,
                verification: Some(VerificationMethod::Test),
            },
        }))
        .unwrap();
    let requirement = *session
        .plan()
        .engineering
        .requirement_revisions()
        .keys()
        .next_back()
        .unwrap();
    let scope = Scope {
        requirement,
        configuration,
        build: None,
    };
    session
        .execute(Command::Engineering(Edit::SaveVerification {
            id: None,
            activity: Activity {
                title: "Production electrical test".into(),
                owner: "Quality lead".into(),
                scope,
                method: VerificationMethod::Test,
                task: Some(milestone),
                procedure: None,
            },
        }))
        .unwrap();
    let activity = *session
        .plan()
        .engineering
        .verification_activities()
        .keys()
        .next_back()
        .unwrap();
    session
        .execute(Command::Engineering(Edit::RecordVerification(Run {
            activity,
            recorded: date,
            reviewer: "Quality lead".into(),
            outcome: Outcome::Passed,
            evidence: vec![EvidenceLink {
                label: "PVT electrical log".into(),
                url: "https://example.invalid/results/pvt-c".into(),
                observation: None,
            }],
            design: Default::default(),
        })))
        .unwrap();

    let command = |edit| Command::Engineering(Edit::Manufacturing(Box::new(edit)));
    session
        .execute(command(HandoverEdit::Create {
            template: Template::Production,
            title: "PVT release review".into(),
            reviewer: "Production lead".into(),
            milestone,
            configuration,
            build: None,
        }))
        .unwrap();
    assert_eq!(session.schedule().rows, schedule.rows);
    let gate = *session
        .plan()
        .engineering
        .handovers()
        .keys()
        .next_back()
        .unwrap();
    let index = |session: &Session| {
        session
            .plan()
            .engineering
            .manufacturing_index(session.plan(), gate)
            .unwrap()
    };
    let id = |category| {
        index(&session)
            .findings
            .into_iter()
            .find(|finding| finding.category == category)
            .unwrap()
            .id
    };
    let (config, dfm, fixture, procedure_id, instructions, supplier, verification) = (
        id(Category::Configuration),
        id(Category::DesignForManufacture),
        id(Category::Fixtures),
        id(Category::Procedure),
        id(Category::Instructions),
        id(Category::Supplier),
        id(Category::Verification),
    );
    let save = |criterion, title: &str, artefacts, requirement| {
        command(HandoverEdit::SaveCheck {
            gate,
            criterion: Some(criterion),
            title: title.into(),
            owner: "Manufacturing owner".into(),
            required: true,
            artefacts,
            requirement,
        })
    };
    let assess = |criterion, disposition, rationale: &str| {
        command(HandoverEdit::Assess {
            gate,
            criterion,
            disposition,
            recorded: date,
            reviewer: "Quality lead".into(),
            rationale: rationale.into(),
        })
    };
    for (criterion, title, artefact) in [
        (instructions, "Assembly instructions", instruction),
        (procedure_id, "Production test", procedure),
    ] {
        session
            .execute(save(criterion, title, [artefact].into(), None))
            .unwrap();
        session
            .execute(assess(
                criterion,
                Disposition::Accepted,
                "Reviewed the controlled revision.",
            ))
            .unwrap();
    }
    session
        .execute(save(
            verification,
            "Production verification",
            Default::default(),
            Some(requirement),
        ))
        .unwrap();
    session
        .execute(assess(
            verification,
            Disposition::Accepted,
            "Electrical acceptance passed on PVT-C.",
        ))
        .unwrap();
    session
        .execute(assess(
            config,
            Disposition::Accepted,
            "Confirmed the production BOM revision.",
        ))
        .unwrap();
    session
        .execute(assess(
            dfm,
            Disposition::NotApplicable,
            "Repeat production run with existing assembly process.",
        ))
        .unwrap();
    assert!(
        session
            .execute(assess(
                fixture,
                Disposition::Accepted,
                "Calibration report has not arrived."
            ))
            .is_err()
    );

    let decide = |result| {
        command(HandoverEdit::Decide {
            gate,
            recorded,
            reviewer: "Production lead".into(),
            rationale: "Review the controlled PVT pack.".into(),
            result,
        })
    };
    let exceptions = DecisionResult::ProceedWithExceptions {
        exceptions: [(
            supplier,
            AcceptedException {
                approved_by: "Supply lead".into(),
                description: "Existing stock covers PVT while the second source qualifies.".into(),
                tasks: [milestone].into(),
            },
        )]
        .into(),
    };
    assert!(session.execute(decide(exceptions.clone())).is_err());
    let fixture_proof = add_artefact(
        &mut session,
        "Fixture calibration",
        "CAL-24",
        "fixture/cal-24",
    );
    session
        .execute(save(
            fixture,
            "Fixture calibration",
            [fixture_proof].into(),
            None,
        ))
        .unwrap();
    session
        .execute(assess(
            fixture,
            Disposition::Accepted,
            "Calibration current for PVT fixture.",
        ))
        .unwrap();
    assert!(session.execute(decide(DecisionResult::Proceed)).is_err());
    session.execute(decide(exceptions)).unwrap();
    let approved = index(&session);
    assert!(!approved.requires_review);
    assert_eq!(approved.history.len(), 1);

    let revised = add_artefact(
        &mut session,
        "Assembly work instruction",
        "WI-B",
        "work-instruction/b",
    );
    session
        .execute(save(
            instructions,
            "Assembly instructions",
            [revised].into(),
            None,
        ))
        .unwrap();
    let changed = index(&session);
    assert!(changed.requires_review);
    assert_eq!(changed.history, approved.history);
    assert_eq!(
        changed
            .findings
            .iter()
            .filter(|finding| finding.state == CheckState::Reassess)
            .map(|finding| finding.id)
            .collect::<Vec<_>>(),
        vec![instructions]
    );
    assert!(
        changed
            .findings
            .iter()
            .filter(|finding| finding.id != instructions)
            .eq(approved
                .findings
                .iter()
                .filter(|finding| finding.id != instructions))
    );
    session.execute(Command::Undo).unwrap();
    assert_eq!(index(&session), approved);
    session.execute(Command::Redo).unwrap();
    assert_eq!(index(&session), changed);
    assert_eq!(session.plan().project_records, closeout);

    let csv = reports::csv(
        session.plan(),
        session.schedule(),
        CsvReport::ManufacturingHandover,
    );
    for value in [
        "PVT-C",
        "BOM-17",
        "Quality lead",
        "https://example.invalid/fixture/cal-24",
        "2026-06-10T14:00:00",
        "https://example.invalid/results/pvt-c",
        "Supply lead",
        "Accepted handover exception",
        "second source qualifies",
        "Reassessment required",
        "https://example.invalid/work-instruction/a",
        "https://example.invalid/work-instruction/b",
        "access unverified",
    ] {
        assert!(csv.contains(value), "handover export omitted {value}");
    }
    let dir = tempfile::tempdir().unwrap();
    let native = dir.path().join("controller-pvt.jplan");
    save_native(&native, session.plan()).unwrap();
    let reopened = Session::new(open_native(&native).unwrap()).unwrap();
    assert_eq!(index(&reopened), changed);
    assert_eq!(reopened.plan().project_records, closeout);
}

#[test]
fn attributed_build_estimates_preserve_budget_and_reconcile_later_invoices() {
    use jacaplan_core::{
        AssignmentActualCosts, FixedCost,
        build_costs::{self, Commitment, CommitmentState, Edit, Estimate, Proposal, Source},
        project_records::{ChangeDecision, ChangeStatus, ProjectRecord, ProjectRecordKind},
        report::ReportBudget,
    };

    let plan = parse_native(include_bytes!("fixtures/kestrel-hardware.jplan")).unwrap();
    let mut session = Session::new(plan).unwrap();
    let task = session
        .plan()
        .tasks
        .iter()
        .find(|task| task.name == "Review controller board")
        .unwrap()
        .id;
    let date = NaiveDate::from_ymd_opt(2026, 6, 8).unwrap();
    session.execute(Command::SetCurrency("AUD".into())).unwrap();
    session
        .execute(Command::SetManualActualCosts(true))
        .unwrap();
    session
        .execute(Command::SaveResource(Resource::new(
            ResourceId(0),
            "Prototype buying allowance",
            ResourceKind::Cost,
        )))
        .unwrap();
    let resource = *session.plan().resources.pool.keys().next_back().unwrap();
    session
        .execute(Command::SetTaskResources {
            id: task,
            settings: TaskResources {
                assignments: [(resource, AssignmentAmount::Cost(40_000))].into(),
                ..Default::default()
            },
        })
        .unwrap();
    session
        .execute(Command::SetFixedCost {
            task,
            cost: FixedCost {
                cents: 12_000,
                ..Default::default()
            },
        })
        .unwrap();
    let budget = ReportBudget {
        cost: Some(120_000),
        ..Default::default()
    };
    session
        .execute(Command::SetReportBudget(budget.clone()))
        .unwrap();
    session.execute(Command::CaptureBaseline(date)).unwrap();
    let baseline = session.plan().baseline.clone();
    let build = *session.plan().engineering.builds().keys().next().unwrap();
    let source = Source::Assignment { task, resource };
    let record = ProjectRecord {
        title: "Expedite EVT housings".into(),
        owner: "Cost reviewer".into(),
        due: None,
        details: "Compare the prototype tooling and expedite options.".into(),
        tasks: [task].into(),
        kind: ProjectRecordKind::Change {
            status: ChangeStatus::Proposed,
            decision: None,
            impact: None,
        },
    };
    session
        .execute(Command::SaveProjectRecord {
            id: None,
            record: Box::new(record.clone()),
        })
        .unwrap();
    let change = *session
        .plan()
        .project_records
        .entries
        .keys()
        .next_back()
        .unwrap();
    let associate = |state| {
        Command::BuildCosts(Edit::Attribute {
            source,
            build,
            change: Some(change),
            commitment: Some(Commitment {
                reference: "EVT quotation".into(),
                cents: 70_000,
                currency: "AUD".into(),
                state,
            }),
        })
    };
    session.execute(associate(CommitmentState::Open)).unwrap();
    let proposal = Proposal {
        source,
        change,
        estimate: Estimate {
            currency: "AUD".into(),
            quantity: 20,
            spares: 2,
            yield_percent: 100,
            unit_cents: 2500,
            tooling_cents: 12_500,
            expedite_cents: 2500,
            rework_cents: 0,
            assumption: "Full yield with two explicit spares".into(),
        },
    };
    let before = session.plan().clone();
    let unapproved = build_costs::preview(&session, proposal.clone(), date).unwrap();
    assert_eq!(unapproved.components.required_units, 22);
    assert_eq!(unapproved.components.recurring, 55_000);
    assert_eq!(unapproved.components.total, 70_000);
    assert_eq!(unapproved.project_before.forecast, 52_000);
    assert_eq!(unapproved.project_after.forecast, 82_000);
    assert!(
        session
            .execute(Command::BuildCosts(Edit::Apply(Box::new(unapproved))))
            .is_err()
    );
    assert_eq!(session.plan(), &before);

    session
        .execute(Command::SaveProjectRecord {
            id: Some(change),
            record: Box::new(ProjectRecord {
                kind: ProjectRecordKind::Change {
                    status: ChangeStatus::Approved,
                    decision: Some(ChangeDecision {
                        date,
                        decided_by: "Cost reviewer".into(),
                        rationale: "Accept tooling, spares and expedite.".into(),
                    }),
                    impact: None,
                },
                ..record
            }),
        })
        .unwrap();
    let approved = build_costs::preview(&session, proposal.clone(), date).unwrap();
    let approved_base = session.plan().clone();
    session
        .execute(Command::BuildCosts(Edit::Apply(Box::new(approved))))
        .unwrap();
    assert!(
        jacaplan_core::shared_workspace::merge_plans(
            jacaplan_core::server_api::ProjectAccess::OWNER,
            &approved_base,
            session.plan(),
            &approved_base
        )
        .is_ok()
    );
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &approved_base);
    session.execute(Command::Redo).unwrap();
    assert_eq!(session.plan().baseline, baseline);
    assert_eq!(session.plan().report_budget, budget);

    session
        .execute(Command::SetAssignmentActualCosts {
            task,
            resource,
            costs: Some(AssignmentActualCosts {
                by_date: [(date, 20_000)].into(),
                ..Default::default()
            }),
        })
        .unwrap();
    let read = |session: &Session| build_costs::report(session.plan(), session.schedule()).unwrap();
    let cost = read(&session);
    assert_eq!(cost.project.actual, 20_000);
    assert_eq!(cost.project.forecast, 82_000);
    assert_eq!(cost.project.open_commitment, 50_000);
    assert_eq!(cost.builds[&build].forecast, 70_000);
    assert_eq!(cost.changes[&change], cost.builds[&build]);
    assert_eq!(cost.unallocated.forecast, 12_000);
    assert_eq!(cost.decisions[0].approval.decided_by, "Cost reviewer");

    let mut alternate = proposal.clone();
    alternate.estimate.quantity = 21;
    let compared = build_costs::preview(&session, alternate, date).unwrap();
    assert_eq!(
        compared.project_before.actual,
        compared.project_after.actual
    );
    assert_eq!(compared.project_after.forecast, 84_500);
    session
        .execute(associate(CommitmentState::Cancelled))
        .unwrap();
    assert!(
        session
            .execute(Command::BuildCosts(Edit::Apply(Box::new(compared))))
            .is_err()
    );
    assert_eq!(read(&session).project.open_commitment, 0);
    assert_eq!(read(&session).project.actual, 20_000);
    let mut foreign = proposal;
    foreign.estimate.currency = "EUR".into();
    assert!(build_costs::preview(&session, foreign, date).is_err());

    let temporary = tempfile::tempdir().unwrap();
    let native = temporary.path().join("prototype-costs.jplan");
    save_native(&native, session.plan()).unwrap();
    let reopened = Session::new(open_native(&native).unwrap()).unwrap();
    assert_eq!(reopened.plan(), session.plan());
    assert_eq!(read(&reopened), read(&session));
    let csv = reports::csv(reopened.plan(), reopened.schedule(), CsvReport::BuildCosts);
    assert!(csv.contains("1200.00") && csv.contains("Unallocated") && csv.contains("Cancelled"));
}

#[test]
fn readiness_reports_share_supplier_and_verification_facts_for_the_intended_configuration() {
    use jacaplan_core::{
        Plan, TaskProgressEdit,
        engineering::{
            Edit, Endpoint, Relationship, RelationshipKind,
            builds::{BuildPlan, MaterialDemand},
            configurations::{ComponentKind, DraftEntry, DraftManifest, ReleaseApproval},
            readiness::{self, Domain, EvidenceStateSummary, State},
            requirements::{RequirementDefinition, RequirementStatus, VerificationMethod},
            verification::{Activity, EvidenceLink, Outcome, Run, Scope},
        },
        project_records::{
            ProjectRecord, ProjectRecordKind, SupplierCommitment, supplier_flow::SupplierFlow,
        },
    };

    let day = |day| NaiveDate::from_ymd_opt(2026, 6, day).unwrap();
    let mut session = Session::new(Plan::new("Prototype readiness review", day(8))).unwrap();
    let test = session
        .execute(Command::Add {
            after: None,
            name: "Board thermal test".into(),
            duration: WorkDuration::DAY,
            predecessors: Vec::new(),
        })
        .unwrap()
        .unwrap();
    let milestone = session
        .execute(Command::Add {
            after: Some(test),
            name: "EVT build commitment".into(),
            duration: WorkDuration::ZERO,
            predecessors: vec![test],
        })
        .unwrap()
        .unwrap();
    session
        .execute(Command::SetTaskProgress {
            id: test,
            edit: TaskProgressEdit::Percent(Some(100)),
        })
        .unwrap();
    let mut configurations = Vec::new();
    for revision in ["EVT-C", "EVT-D"] {
        let manifest = DraftManifest {
            title: "Controller assembly".into(),
            owner: "Configuration lead".into(),
            revision: revision.into(),
            entries: [(
                "Optional trim".into(),
                DraftEntry {
                    kind: ComponentKind::Other,
                    required: false,
                    pin: None,
                },
            )]
            .into(),
        };
        session
            .execute(Command::Engineering(Edit::SaveConfiguration {
                id: None,
                manifest: manifest.clone(),
            }))
            .unwrap();
        let graph = &session.plan().engineering;
        let configuration = *graph.configurations().keys().next_back().unwrap();
        let approval = ReleaseApproval {
            released: day(8),
            released_by: "Configuration lead".into(),
            reviewed: manifest,
            reviewed_entries: graph.configuration_entries(configuration).unwrap(),
            exceptions: Default::default(),
        };
        session
            .execute(Command::Engineering(Edit::ReleaseConfiguration {
                id: configuration,
                approval,
            }))
            .unwrap();
        configurations.push(configuration);
    }
    session
        .execute(Command::SaveProjectRecord {
            id: None,
            record: Box::new(ProjectRecord {
                title: "Controller housings".into(),
                owner: "Supply lead".into(),
                details: String::new(),
                due: Some(day(9)),
                tasks: [test].into(),
                kind: ProjectRecordKind::Supplier(SupplierCommitment {
                    supplier: "Fixture fabricator".into(),
                    flow: Some(Box::new(SupplierFlow {
                        required: 4,
                        ordered: 4,
                        ordered_on: Some(day(8)),
                        forecast_delivery: Some(day(15)),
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
    let mut planned = BuildPlan {
        title: "EVT controller build".into(),
        owner: "Build lead".into(),
        objective: "Confirm fit and thermal margin".into(),
        milestone,
        configuration: configurations[0],
        quantity: 4,
        minimum: 2,
        prerequisites: Default::default(),
        materials: [(
            supplier,
            MaterialDemand {
                per_unit: 1,
                spares: 0,
                yield_percent: 100,
                reserved: 0,
            },
        )]
        .into(),
    };
    session
        .execute(Command::Engineering(Edit::SaveBuild {
            id: None,
            planned: Box::new(planned.clone()),
        }))
        .unwrap();
    let build = *session.plan().engineering.builds().keys().next().unwrap();
    session
        .execute(Command::Engineering(Edit::NewRequirement {
            key: "THERMAL".into(),
            definition: RequirementDefinition {
                revision: "1".into(),
                statement: "Review thermal margin".into(),
                owner: "Quality reviewer".into(),
                rationale: "Check the installed configuration".into(),
                source: None,
                status: RequirementStatus::Active,
                verification: Some(VerificationMethod::Test),
            },
        }))
        .unwrap();
    let requirement = *session
        .plan()
        .engineering
        .requirement_revisions()
        .keys()
        .next()
        .unwrap();
    session
        .execute(Command::Engineering(Edit::AddRelationship(Relationship {
            from: Endpoint::Requirement(requirement),
            kind: RelationshipKind::Targets,
            to: Endpoint::Task(milestone),
        })))
        .unwrap();
    let scope = Scope {
        requirement,
        configuration: configurations[0],
        build: None,
    };
    session
        .execute(Command::Engineering(Edit::SaveVerification {
            id: None,
            activity: Activity {
                title: "Review chamber data".into(),
                owner: "Quality reviewer".into(),
                scope,
                method: VerificationMethod::Test,
                task: Some(test),
                procedure: None,
            },
        }))
        .unwrap();
    let report = |session: &Session| {
        readiness::calculate(session.plan(), session.schedule(), chrono::Utc::now()).unwrap()
    };
    let current = report(&session);
    let target = &current.targets[0];
    assert!(
        target.facts.iter().any(|fact| fact.domain == Domain::Supply
            && fact.forecast.is_some_and(|date| date >= day(15)))
    );
    assert!(
        target.facts.iter().any(
            |fact| fact.domain == Domain::Verification && fact.state == State::AwaitingEvidence
        )
    );
    assert_eq!(
        session.schedule().rows[session.plan().index(test).unwrap()].percent_complete,
        100
    );
    let activity = *session
        .plan()
        .engineering
        .verification_activities()
        .keys()
        .next()
        .unwrap();
    session
        .execute(Command::Engineering(Edit::RecordVerification(Run {
            activity,
            recorded: day(9),
            reviewer: "Quality reviewer".into(),
            outcome: Outcome::Passed,
            evidence: vec![EvidenceLink {
                label: "Thermal proof".into(),
                url: "https://example.invalid/thermal/evt-c".into(),
                observation: None,
            }],
            design: Default::default(),
        })))
        .unwrap();
    let current = report(&session);
    assert!(
        current.targets[0]
            .facts
            .iter()
            .any(|fact| fact.domain == Domain::Verification
                && fact.state == State::Ready
                && fact.evidence == EvidenceStateSummary::Unconfirmed)
    );

    planned.configuration = configurations[1];
    session
        .execute(Command::Engineering(Edit::SaveBuild {
            id: Some(build),
            planned: Box::new(planned),
        }))
        .unwrap();
    let before = session.plan().clone();
    let current = report(&session);
    let target = &current.targets[0];
    assert_eq!(target.configuration.as_ref().unwrap().revision, "EVT-D");
    let coverage = target
        .facts
        .iter()
        .find(|fact| fact.domain == Domain::Verification)
        .unwrap();
    assert_eq!(coverage.state, State::AwaitingReview);
    assert_eq!(coverage.evidence, EvidenceStateSummary::Stale);
    assert!(coverage.links.iter().any(|link| link.contains("evt-c")));
    let csv = reports::csv(
        session.plan(),
        session.schedule(),
        CsvReport::EngineeringReadiness,
    );
    for expected in [
        current.revision.as_str(),
        "EVT-D",
        "Review thermal margin",
        "Awaiting review",
    ] {
        assert!(csv.contains(expected), "{csv}");
    }
    let restricted = jacaplan_core::server_api::ProjectAccess {
        links: Default::default(),
        ..jacaplan_core::server_api::ProjectAccess::OWNER
    };
    assert!(
        readiness::for_access(
            session.plan(),
            Some(session.schedule()),
            restricted,
            chrono::Utc::now()
        )
        .is_none()
    );
    assert_eq!(session.plan(), &before);
}

#[test]
fn field_kit_risk_reports_use_only_a_current_saved_simulation() {
    use jacaplan_core::{
        report::{ReportContent, ReportTemplate, ScheduleRiskSection},
        schedule_risk::{self, Class, Distribution, Edit, Options, Profile, SavedRun},
    };

    let mut session = sample();
    assert!(session.plan().schedule_risk.is_default());
    let id = session
        .schedule()
        .rows
        .iter()
        .enumerate()
        .find(|(index, row)| {
            !session.plan().is_summary(*index)
                && row.scheduled
                && row.active
                && row.mode == jacaplan_core::TaskMode::Automatic
                && !row.remaining_duration.is_zero()
                && row.actual_finish.is_none()
                && !row.manual_finish
        })
        .unwrap()
        .1
        .task;
    session
        .execute(Command::ScheduleRisk(Edit::Profile {
            task: id,
            profile: Some(Profile {
                class: Class::High,
                range: None,
                distribution: Distribution::Triangular,
            }),
        }))
        .unwrap();
    let original_finish = session.schedule().finish;
    assert!(
        schedule_risk::simulate(session.plan(), Options::default(), |iteration| iteration
            < 3)
        .is_err()
    );
    let started = std::time::Instant::now();
    let simulation = schedule_risk::simulate(session.plan(), Options::default(), |_| true).unwrap();
    eprintln!(
        "Field Kit Launch: {} samples took {:?}",
        simulation.options.iterations,
        started.elapsed()
    );
    assert_eq!(session.schedule().finish, original_finish);
    session
        .execute(Command::ScheduleRisk(Edit::Save(Box::new(SavedRun {
            simulation,
            recorded: chrono::Utc::now(),
        }))))
        .unwrap();
    session.execute(Command::Undo).unwrap();
    assert!(session.plan().schedule_risk.saved.is_none());
    session.execute(Command::Redo).unwrap();
    let mut report = ReportTemplate::Chart.create("Schedule risk review".into());
    let block = report.pages[0].blocks[0].clone();
    report.pages = ScheduleRiskSection::ALL
        .iter()
        .map(|&section| jacaplan_core::report::ReportPage {
            blocks: vec![jacaplan_core::report::ReportBlock {
                title: section.label().into(),
                content: ReportContent::ScheduleRisk { section },
                ..block.clone()
            }],
        })
        .collect();
    session
        .execute(Command::SaveReport {
            index: None,
            report,
        })
        .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("field-kit-risk.jplan");
    save_native(&path, session.plan()).unwrap();
    let mut reopened = Session::new(open_native(&path).unwrap()).unwrap();
    let forecast = &reopened.plan().reports.last().unwrap().pages[0].blocks[0];
    let data = reports::design::ReportData::new(reopened.plan(), reopened.schedule());
    assert!(
        dashboard_text(&data, forecast)
            .iter()
            .any(|line| line.contains("P80"))
    );
    reports::save_designed_report_pdf(
        &directory.path().join("schedule-risk.pdf"),
        reopened.plan(),
        reopened.schedule(),
        reopened.plan().reports.last().unwrap(),
    )
    .unwrap();
    reopened
        .execute(Command::Add {
            after: None,
            name: "Independent inspection".into(),
            duration: WorkDuration::DAY,
            predecessors: Vec::new(),
        })
        .unwrap();
    assert!(
        reopened
            .plan()
            .schedule_risk
            .current(reopened.plan())
            .is_none()
    );
    let data = reports::design::ReportData::new(reopened.plan(), reopened.schedule());
    let stale = dashboard_text(
        &data,
        &reopened.plan().reports.last().unwrap().pages[0].blocks[0],
    );
    assert!(stale.iter().any(|line| line.contains("stale")));
    assert!(!stale.iter().any(|line| line.contains("P80")));
}

fn dashboard_task(session: &mut Session, name: &str, day: u32, duration: &str) -> TaskId {
    use jacaplan_core::{ConstraintKind, DateConstraint};

    let id = session
        .execute(Command::Add {
            after: None,
            name: name.into(),
            duration: duration.parse().unwrap(),
            predecessors: vec![],
        })
        .unwrap()
        .unwrap();
    session
        .execute(Command::SetTaskRules {
            id,
            constraint: Some(DateConstraint {
                kind: ConstraintKind::StartNoEarlier,
                at: NaiveDate::from_ymd_opt(2026, 1, day)
                    .unwrap()
                    .and_hms_opt(8, 0, 0)
                    .unwrap(),
            }),
            deadline: None,
        })
        .unwrap();
    id
}

fn dashboard_text(
    data: &reports::design::ReportData<'_>,
    block: &jacaplan_core::report::ReportBlock,
) -> Vec<String> {
    data.block(block)
        .0
        .into_iter()
        .filter_map(|mark| match mark {
            reports::design::Mark::Text { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

#[test]
fn upcoming_dashboard_uses_postings_due_dates_and_the_project_reporting_week() {
    use chrono::Weekday;
    use jacaplan_core::{ActualWork, AssignmentProgress, Plan, report::ReportTemplate};

    let date = |day| NaiveDate::from_ymd_opt(2026, 1, day).unwrap();
    let mut session = Session::new(Plan::new("Weekly briefing", date(9))).unwrap();
    session
        .execute(Command::SetReportWeekStart(Weekday::Wed))
        .unwrap();
    let build = dashboard_task(&mut session, "Cross-week build", 9, "9d");
    let later = dashboard_task(&mut session, "Future posting", 20, "1d");
    dashboard_task(&mut session, "Open earlier", 15, "1d");
    dashboard_task(&mut session, "Due today", 19, "1d");
    dashboard_task(&mut session, "Behind but still has time", 14, "10d");
    dashboard_task(&mut session, "Starts next Wednesday", 21, "1d");
    session
        .execute(Command::SaveResource(Resource::new(
            ResourceId(0),
            "Engineer",
            ResourceKind::Work,
        )))
        .unwrap();
    for (task, dates) in [
        (build, vec![(12, "4h"), (15, "3h"), (19, "2h"), (20, "4h")]),
        (later, vec![(20, "1h")]),
    ] {
        let id = ResourceId(1);
        let mut settings = TaskResources {
            assignments: [(id, AssignmentAmount::WorkUnits(FULL_UNITS))].into(),
            ..Default::default()
        };
        settings.planning.assignments.insert(
            id,
            AssignmentProgress {
                actual: dates
                    .into_iter()
                    .map(|(day, hours)| {
                        (
                            date(day),
                            ActualWork {
                                regular: hours.parse().unwrap(),
                                ..Default::default()
                            },
                        )
                    })
                    .collect(),
                ..Default::default()
            },
        );
        session
            .execute(Command::SetTaskResources { id: task, settings })
            .unwrap();
    }

    let data = reports::design::ReportData::at(session.plan(), session.schedule(), date(19));
    let report = ReportTemplate::Upcoming.create("Weekly briefing".into());
    let blocks = &report.pages[0].blocks;
    let actual = dashboard_text(&data, &blocks[0]);
    assert!(
        actual.contains(&"Cross-week build".into()) && actual.contains(&"5.0 h".into()),
        "{actual:?}"
    );
    assert!(!actual.contains(&"Future posting".into()), "{actual:?}");
    let due = dashboard_text(&data, &blocks[1]);
    assert!(
        due.contains(&"Open earlier".into()) && due.contains(&"Due today".into()),
        "{due:?}"
    );
    assert!(
        !due.contains(&"Behind but still has time".into()),
        "{due:?}"
    );
    let next = dashboard_text(&data, &blocks[2]);
    assert!(
        next.contains(&"Starts next Wednesday".into()) && !next.contains(&"Future posting".into()),
        "{next:?}"
    );

    let usage = session
        .schedule()
        .resources
        .resource_usage_with_week_start(
            session.plan(),
            &[ResourceId(1)].into(),
            date(12)..=date(25),
            jacaplan_core::ResourcePeriod::Week,
            Weekday::Wed,
        )
        .unwrap();
    assert_eq!(
        usage
            .iter()
            .map(|period| (period.from, period.through))
            .collect::<Vec<_>>(),
        [
            (date(12), date(13)),
            (date(14), date(20)),
            (date(21), date(25))
        ]
    );

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("reporting-week.jplan");
    save_native(&path, session.plan()).unwrap();
    assert_eq!(open_native(&path).unwrap().report_week_start, Weekday::Wed);
    let mut commission = Plan::new("Commissioning", date(9));
    commission.report_week_start = Weekday::Wed;
    let xml = jacaplan_formats::mspdi::export(&commission).unwrap();
    assert!(xml.contains("<WeekStartDay>3</WeekStartDay>"));
    assert_eq!(
        jacaplan_formats::mspdi::parse(&xml)
            .unwrap()
            .report_week_start,
        Weekday::Wed
    );
}

#[test]
fn dashboard_defaults_show_project_progress_and_milestone_due_states() {
    use jacaplan_core::{Accrual, FixedCost, Plan, TaskProgressEdit, report::ReportTemplate};

    let date = |day| NaiveDate::from_ymd_opt(2026, 1, day).unwrap();
    let mut session = Session::new(Plan::new("Deliverables", date(5))).unwrap();
    let done = dashboard_task(&mut session, "Short task", 5, "1d");
    let open = dashboard_task(&mut session, "Long task", 5, "3d");
    for (task, percent) in [(done, 100), (open, 50)] {
        session
            .execute(Command::SetTaskProgress {
                id: task,
                edit: TaskProgressEdit::Percent(Some(percent)),
            })
            .unwrap();
    }
    session
        .execute(Command::SetFixedCost {
            task: done,
            cost: FixedCost {
                cents: 12_345,
                accrual: Accrual::Start,
            },
        })
        .unwrap();
    dashboard_task(&mut session, "Missed sign-off", 5, "0d");
    dashboard_task(&mut session, "Review due today", 7, "0d");
    dashboard_task(&mut session, "Upcoming release", 12, "0d");
    let delivered = dashboard_task(&mut session, "Delivered milestone", 6, "0d");
    session
        .execute(Command::SetTaskProgress {
            id: delivered,
            edit: TaskProgressEdit::Percent(Some(100)),
        })
        .unwrap();

    let data = reports::design::ReportData::at(session.plan(), session.schedule(), date(7));
    let overview = ReportTemplate::Overview.create("Overview".into());
    assert_eq!(
        dashboard_text(&data, &overview.pages[0].blocks[1]),
        ["Project complete", "62%"]
    );
    let milestones = ReportTemplate::Milestones.create("Milestones".into());
    let text = dashboard_text(&data, &milestones.pages[0].blocks[3]);
    for (label, status) in [
        ("Missed sign-off", "Late"),
        ("Review due today", "Due"),
        ("Upcoming release", "Upcoming"),
        ("Delivered milestone", "Complete"),
    ] {
        let entry = text.iter().position(|cell| cell == label).unwrap();
        assert_eq!(&text[entry + 3], status);
    }
    let cost = ReportTemplate::Cost.create("Cost".into());
    let cost_text = dashboard_text(&data, &cost.pages[0].blocks[4]);
    assert!(cost_text.contains(&"% complete".into()) && cost_text.contains(&"USD 123.45".into()));
}

#[test]
fn resource_dashboards_show_the_relevant_resource_types_and_work_progress() {
    use jacaplan_core::{
        ActualWork, AssignmentProgress, Plan, TaskProgressEdit, report::ReportTemplate,
    };

    let date = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
    let mut session = Session::new(Plan::new("Crew allocations", date)).unwrap();
    let id = dashboard_task(&mut session, "Commission equipment", 5, "2d");
    for (name, kind) in [
        ("Assigned foreman", ResourceKind::Work),
        ("Idle labour", ResourceKind::Work),
        ("Hardware", ResourceKind::Material),
        ("Permit fee", ResourceKind::Cost),
    ] {
        let mut resource = Resource::new(ResourceId(0), name, kind);
        resource.standard_rate = if kind == ResourceKind::Cost { 0 } else { 1000 };
        session.execute(Command::SaveResource(resource)).unwrap();
    }
    let mut settings = TaskResources {
        assignments: [
            (ResourceId(1), AssignmentAmount::WorkUnits(FULL_UNITS)),
            (ResourceId(3), AssignmentAmount::MaterialQuantity(2_000)),
            (ResourceId(4), AssignmentAmount::Cost(50_000)),
        ]
        .into(),
        ..Default::default()
    };
    settings.planning.assignments.insert(
        ResourceId(1),
        AssignmentProgress {
            actual: [(
                date,
                ActualWork {
                    regular: "8h".parse().unwrap(),
                    ..Default::default()
                },
            )]
            .into(),
            ..Default::default()
        },
    );
    session
        .execute(Command::SetTaskResources { id, settings })
        .unwrap();
    session
        .execute(Command::SetTaskProgress {
            id,
            edit: TaskProgressEdit::Percent(Some(50)),
        })
        .unwrap();
    let data = reports::design::ReportData::at(session.plan(), session.schedule(), date);
    let work = ReportTemplate::Resources.create("People".into());
    let work = dashboard_text(&data, &work.pages[0].blocks[4]);
    assert!(
        work.contains(&"Assigned foreman".into()) && work.contains(&"50%".into()),
        "{work:?}"
    );
    for name in ["Idle labour", "Hardware", "Permit fee"] {
        assert!(!work.contains(&name.into()), "{work:?}");
    }
    let cost = ReportTemplate::ResourceCost.create("Resource costs".into());
    for block in &cost.pages[0].blocks {
        let cost = dashboard_text(&data, block);
        assert!(
            cost.contains(&"Assigned foreman".into()) && cost.contains(&"Hardware".into()),
            "{cost:?}"
        );
        assert!(!cost.contains(&"Permit fee".into()), "{cost:?}");
    }
}

#[test]
fn named_gantt_presets_survive_native_save_and_reopen() {
    let mut session = sample();
    let mut view = GanttView {
        search: "Bench".into(),
        filter: GanttFilter::Unassigned,
        widths: Some([80; jacaplan_core::GANTT_COLUMNS]),
        ..GanttView::default()
    };
    view.columns[0] = false;
    view.columns[7] = true;
    session
        .execute(Command::SaveGanttView {
            name: "Review".into(),
            view: Some(view.clone()),
        })
        .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("views.jplan");
    save_native(&path, session.plan()).unwrap();
    let opened = open_native(&path).unwrap();
    assert_eq!(opened.gantt_views["Review"], view);
    assert_eq!(
        view.rows(
            &opened,
            session.schedule(),
            &Default::default(),
            opened.start
        ),
        [0, 1]
    );
    session.execute(Command::Undo).unwrap();
    assert!(session.plan().gantt_views.is_empty());
}

#[test]
fn reports_export_schedule_milestones_and_dated_resource_work() {
    let mut session = sample();
    session
        .execute(Command::SaveResource(Resource::new(
            ResourceId(0),
            "Bench, \"crew\"",
            ResourceKind::Work,
        )))
        .unwrap();
    let mut setup = TaskResources::default();
    setup
        .assignments
        .insert(ResourceId(1), AssignmentAmount::WorkUnits(FULL_UNITS));
    session
        .execute(Command::SetTaskResources {
            id: TaskId(2),
            settings: setup,
        })
        .unwrap();
    session
        .execute(Command::Add {
            after: None,
            name: "=External".into(),
            duration: WorkDuration::DAY,
            predecessors: vec![],
        })
        .unwrap();
    let plan = session.plan();
    let schedule = session.schedule();
    let tasks = reports::csv(plan, schedule, CsvReport::Tasks);
    assert!(tasks.contains(",'=External,Task,"));
    assert!(tasks.contains("\"Bench, \"\"crew\"\"\""));
    let milestones = reports::csv(plan, schedule, CsvReport::Milestones);
    assert_eq!(milestones.lines().count(), 2);
    assert!(milestones.contains("Release to field"));
    let usage = reports::csv(plan, schedule, CsvReport::ResourceUsage);
    assert!(usage.contains("2026-01-09,480,0,480,0,"));

    let options = GanttPdf {
        from: plan.start,
        through: NaiveDate::from_ymd_opt(2026, 2, 17).unwrap(),
        baseline: false,
    };
    let pdf = reports::gantt_pdf(plan, schedule, options).unwrap();
    assert!(pdf.starts_with(b"%PDF-"));
    assert!(pdf.windows(8).any(|bytes| bytes == b"/Count 2"));
    assert!(
        reports::gantt_pdf(
            plan,
            schedule,
            GanttPdf {
                from: options.through,
                through: options.from,
                ..options
            }
        )
        .is_err()
    );

    session
        .execute(Command::CaptureBaselineSlot {
            slot: 4,
            saved_on: options.from,
        })
        .unwrap();
    let options = GanttPdf {
        baseline: true,
        ..options
    };
    assert_eq!(
        reports::gantt_pdf(session.plan(), session.schedule(), options).unwrap(),
        pdf
    );
    assert_ne!(
        reports::gantt_pdf_for_baseline(session.plan(), session.schedule(), options, 4).unwrap(),
        pdf
    );
}

#[test]
fn gantt_pdf_paginates_multiple_baselines_and_accepts_slots_in_any_order() {
    use jacaplan_core::MAX_BASELINE_SLOT;

    let mut session = sample();
    let from = session.plan().start;
    for index in 1..=9 {
        session
            .execute(Command::Add {
                after: None,
                name: format!("Review {index}"),
                duration: WorkDuration::DAY,
                predecessors: vec![],
            })
            .unwrap();
    }
    let slots: Vec<_> = (0..=MAX_BASELINE_SLOT).collect();
    for &slot in &slots {
        session
            .execute(Command::CaptureBaselineSlot {
                slot,
                saved_on: from,
            })
            .unwrap();
    }
    let options = GanttPdf {
        from,
        through: session.schedule().finish.unwrap().date,
        baseline: true,
    };
    let render = |slots: &[u8]| {
        reports::gantt_pdf_for_baselines(session.plan(), session.schedule(), options, slots)
    };
    let primary = render(&[0]).unwrap();
    assert!(primary.windows(8).any(|bytes| bytes == b"/Count 1"));
    let multiple = render(&slots).unwrap();
    assert!(multiple.windows(8).any(|bytes| bytes == b"/Count 3"));
    let mut rearranged: Vec<_> = slots.iter().rev().copied().collect();
    rearranged.push(0);
    assert_eq!(multiple, render(&rearranged).unwrap());
    assert_eq!(primary, render(&[0, 0]).unwrap());
    assert!(render(&[MAX_BASELINE_SLOT + 1]).is_err());
}

#[test]
fn gantt_pdf_plots_interim_dates_outside_the_current_schedule() {
    use jacaplan_core::{BaselineRollup, InterimSource};

    let mut session = sample();
    let from = session.plan().start;
    session
        .execute(Command::SaveInterimPlan {
            slot: 10,
            source: InterimSource::Current,
            saved_on: from,
            tasks: None,
            rollup: BaselineRollup::default(),
        })
        .unwrap();
    let mut plan = session.plan().clone();
    plan.start = from.checked_add_days(chrono::Days::new(30)).unwrap();
    plan.interim_plans
        .get_mut(&10)
        .unwrap()
        .tasks
        .get_mut(&TaskId(2))
        .unwrap()
        .finish = None;
    let session = Session::new(plan).unwrap();
    let pdf = |interim| {
        reports::gantt_pdf_for_comparisons(
            session.plan(),
            session.schedule(),
            GanttPdf {
                from,
                through: from,
                baseline: false,
            },
            &[],
            interim,
        )
    };
    let blank = pdf(None).unwrap();
    let printed = pdf(Some(10)).unwrap();
    for marker in [b"0.41 0.37 0.15 rg", b"0.41 0.37 0.15 RG"] {
        assert!(!blank.windows(marker.len()).any(|bytes| bytes == marker));
        assert!(printed.windows(marker.len()).any(|bytes| bytes == marker));
    }
    assert!(pdf(Some(0)).is_err());
}

#[test]
fn designed_report_uses_live_data_and_exports_all_custom_pages() {
    use jacaplan_core::{
        TaskProgressEdit,
        report::{
            ReportAccent, ReportBlock, ReportBounds, ReportContent, ReportPage, ReportTemplate,
        },
    };
    use reports::design::{Mark, ReportData};

    let mut session = sample();
    assert!(session.plan().reports.is_empty());
    for &template in ReportTemplate::ALL {
        let report = template.create(template.label().into());
        session
            .execute(Command::SaveReport {
                index: None,
                report,
            })
            .unwrap();
    }
    let index = session
        .plan()
        .reports
        .iter()
        .position(|report| report.name == ReportTemplate::Overview.label())
        .unwrap();
    let mut report = session.plan().reports[index].clone();
    report.name = "Review pack".into();
    let completed_metric = jacaplan_core::report::ReportMetric::Completed;
    report.pages[0].blocks[1].title = completed_metric.label().into();
    report.pages[0].blocks[1].content = ReportContent::Metric {
        metric: completed_metric,
        baseline: 0,
    };
    report.pages.push(ReportPage {
        blocks: vec![ReportBlock {
            title: "Delivery notes".into(),
            bounds: ReportBounds::new(2, 1, 12, 7),
            accent: ReportAccent::Violet,
            content: ReportContent::Text {
                body: "Confirm field team availability.".into(),
            },
            appearance: Default::default(),
        }],
    });
    session
        .execute(Command::SaveReport {
            index: Some(index),
            report: report.clone(),
        })
        .unwrap();

    let completed = |session: &Session| {
        ReportData::new(session.plan(), session.schedule())
            .block(&report.pages[0].blocks[1])
            .0
            .into_iter()
            .filter_map(|mark| match mark {
                Mark::Text { text, .. } => Some(text),
                _ => None,
            })
            .next_back()
            .unwrap()
    };
    assert_eq!(completed(&session), "0");
    session
        .execute(Command::SetTaskProgress {
            id: TaskId(2),
            edit: TaskProgressEdit::Percent(Some(100)),
        })
        .unwrap();
    assert_eq!(completed(&session), "1");
    assert_eq!(session.plan().reports[index], report);

    let temp = tempfile::tempdir().unwrap();
    let native = temp.path().join("reports.jplan");
    save_native(&native, session.plan()).unwrap();
    assert_eq!(open_native(&native).unwrap(), *session.plan());
    let pdf = temp.path().join("review.pdf");
    reports::save_designed_report_pdf(&pdf, session.plan(), session.schedule(), &report).unwrap();
    let bytes = std::fs::read(pdf).unwrap();
    assert!(bytes.starts_with(b"%PDF-"));
    assert!(bytes.windows(8).any(|bytes| bytes == b"/Count 2"));

    let mut invalid = report.clone();
    invalid.pages[0].blocks[0].bounds.x = 24;
    assert!(
        session
            .execute(Command::SaveReport {
                index: Some(index),
                report: invalid
            })
            .is_err()
    );
    assert_eq!(session.plan().reports[index], report);
}

#[test]
fn report_query_uses_outline_numeric_custom_sort_and_saved_baseline() {
    use jacaplan_core::{
        CustomValue, FieldDefinition, FieldKind, FieldScope,
        report::{
            ReportContent, ReportField, ReportOrder, ReportOutline, ReportSource, ReportTemplate,
        },
    };
    use reports::design::{Mark, ReportData};

    let mut session = sample();
    let custom = session
        .plan()
        .available_custom_field(FieldScope::Task, FieldKind::Number)
        .unwrap();
    session
        .execute(Command::SaveCustomField {
            field: custom,
            definition: Some(FieldDefinition {
                name: "Rating".into(),
                ..Default::default()
            }),
        })
        .unwrap();
    for (id, value) in [(1, "10"), (4, "2"), (7, "100"), (2, "50")] {
        session
            .execute(Command::SetCustomFieldValue {
                field: custom,
                row: id,
                value: Some(CustomValue::Number(value.into())),
            })
            .unwrap();
    }
    let start = session.plan().start;
    session
        .execute(Command::CaptureBaselineSlot {
            slot: 4,
            saved_on: start,
        })
        .unwrap();

    let mut report = ReportTemplate::Table.create("Phase review".into());
    let ReportContent::Table { fields, query, .. } = &mut report.pages[0].blocks[0].content else {
        panic!("table template");
    };
    *fields = vec![ReportField::Name, ReportField::Custom(custom)];
    query.outline = ReportOutline::ThroughLevel(1);
    query.baseline = 4;
    query.sort = Some(ReportOrder {
        field: ReportField::Custom(custom),
        descending: true,
    });
    let rendered = |session: &Session, report: &jacaplan_core::report::Report| {
        ReportData::at(session.plan(), session.schedule(), start)
            .block(&report.pages[0].blocks[0])
            .0
            .into_iter()
            .filter_map(|mark| match mark {
                Mark::Text { text, .. } => Some(text),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        rendered(&session, &report),
        [
            "Tasks",
            "Name",
            "Rating",
            "Release to field",
            "100",
            "Hardware",
            "10",
            "Field readiness",
            "2",
        ]
    );
    let mut content = ReportContent::table(ReportSource::SlippingTasks);
    let ReportContent::Table { fields, query, .. } = &mut content else {
        panic!("table content");
    };
    query.baseline = 4;
    *fields = vec![
        ReportField::Name,
        ReportField::BaselineFinish,
        ReportField::Finish,
    ];
    report.pages[0].blocks[0].content = content;
    let mut plan = session.plan().clone();
    plan.start = plan.start + chrono::Days::new(7);
    let mut session = Session::new(plan).unwrap();
    assert!(
        rendered(&session, &report)
            .windows(3)
            .any(|row| { row == ["Task A · Bench setup", "2026-01-09", "2026-01-16"] })
    );
    session
        .execute(Command::SaveReport {
            index: None,
            report,
        })
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("phase.jplan");
    save_native(&path, session.plan()).unwrap();
    assert_eq!(open_native(&path).unwrap(), *session.plan());
}

#[test]
fn report_table_reads_independent_baseline_slots_and_preserves_them_in_layouts() {
    use jacaplan_core::{
        Plan, TaskProgressEdit,
        report::{ReportContent, ReportField, ReportSource, ReportTemplate},
    };
    use jacaplan_formats::report_layout::{ReportLayout, open_layout, save_layout};
    use reports::design::ReportData;

    let date = |day| NaiveDate::from_ymd_opt(2026, 1, day).unwrap();
    let mut session = Session::new(Plan::new("Pilot acceptance", date(5))).unwrap();
    let gate = dashboard_task(&mut session, "Pilot accepted", 5, "0d");
    session.execute(Command::CaptureBaseline(date(5))).unwrap();
    session
        .execute(Command::SetTaskDate {
            id: gate,
            finish: false,
            at: date(7).and_hms_opt(8, 0, 0),
        })
        .unwrap();
    session
        .execute(Command::CaptureBaselineSlot {
            slot: 1,
            saved_on: date(7),
        })
        .unwrap();
    session
        .execute(Command::SetTaskProgress {
            id: gate,
            edit: TaskProgressEdit::ActualStart(date(9).and_hms_opt(8, 0, 0)),
        })
        .unwrap();
    session
        .execute(Command::SetTaskProgress {
            id: gate,
            edit: TaskProgressEdit::ActualFinish(date(9).and_hms_opt(8, 0, 0)),
        })
        .unwrap();

    let mut report = ReportTemplate::Table.create("Gate dates".into());
    let mut table = ReportContent::table(ReportSource::Milestones);
    let ReportContent::Table { fields, query, .. } = &mut table else {
        unreachable!()
    };
    query.baseline = 5;
    *fields = vec![
        ReportField::Name,
        ReportField::BaselineStartAt(0),
        ReportField::BaselineFinishAt(1),
        ReportField::ActualFinish,
        ReportField::BaselineFinishAt(9),
    ];
    report.pages[0].blocks[0].content = table;
    session
        .execute(Command::SaveReport {
            index: None,
            report: report.clone(),
        })
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let native = dir.path().join("gate-dates.jplan");
    save_native(&native, session.plan()).unwrap();
    let reopened = Session::new(open_native(&native).unwrap()).unwrap();
    assert_eq!(reopened.plan().reports, [report.clone()]);
    let layout = dir.path().join("gate-dates.pcreport");
    save_layout(&layout, &ReportLayout::from_plan(&report, session.plan())).unwrap();
    let (copy, missing) = open_layout(&layout).unwrap().instantiate(reopened.plan());
    assert_eq!(missing, 0);
    assert_eq!(copy.pages, report.pages);
    assert_eq!(copy.setup, report.setup);

    let data = ReportData::new(reopened.plan(), reopened.schedule());
    let rendered = dashboard_text(&data, &copy.pages[0].blocks[0]);
    assert!(
        rendered.contains(&"Baseline 9 finish".into()),
        "{rendered:?}"
    );
    assert!(
        rendered
            .windows(4)
            .any(|row| { row == ["Pilot accepted", "2026-01-05", "2026-01-07", "2026-01-09"] }),
        "{rendered:?}"
    );
    assert_eq!(
        rendered
            .iter()
            .filter(|text| text.starts_with("2026-"))
            .count(),
        3
    );
}

#[test]
fn late_task_report_uses_plan_status_date_and_ignores_calendar_gaps() {
    use jacaplan_core::{TaskProgressEdit, report::ReportTemplate};
    use reports::design::{Mark, ReportData};

    let mut plan = parse_native(SAMPLE).unwrap();
    plan.resources.status_date = NaiveDate::from_ymd_opt(2026, 1, 12);
    let mut session = Session::new(plan).unwrap();
    let report = ReportTemplate::Late.create("Late task review".into());
    let names = |session: &Session| {
        ReportData::at(
            session.plan(),
            session.schedule(),
            NaiveDate::from_ymd_opt(2027, 1, 1).unwrap(),
        )
        .block(&report.pages[0].blocks[0])
        .0
        .into_iter()
        .filter_map(|mark| match mark {
            Mark::Text { text, .. } => Some(text),
            _ => None,
        })
        .collect::<Vec<_>>()
    };
    let before = names(&session);
    assert!(before.iter().any(|name| name == "Task A · Bench setup"));
    assert!(!before.iter().any(|name| name == "Task B · Validate kit"));
    session
        .execute(Command::SetTaskProgress {
            id: TaskId(2),
            edit: TaskProgressEdit::Percent(Some(100)),
        })
        .unwrap();
    assert!(
        !names(&session)
            .iter()
            .any(|name| name == "Task A · Bench setup")
    );
}

#[test]
fn formatted_report_text_uses_embedded_faces_and_keeps_unicode_ranges() {
    use jacaplan_core::report::{
        ReportAccent, ReportBlock, ReportBounds, ReportContent, ReportTemplate, ReportTextSpan,
        ReportTextStyle,
    };
    use reports::design::{Mark, ReportData, ReportTextFace};

    let mut session = sample();
    let mut report = ReportTemplate::Blank.create("Notes review".into());
    let mut block = ReportBlock {
        title: "Project notes".into(),
        bounds: ReportBounds::new(0, 0, 16, 6),
        accent: ReportAccent::Blue,
        content: ReportContent::Text {
            body: "État À: blocked\nNext step".into(),
        },
        appearance: Default::default(),
    };
    block.appearance.text_spans = vec![
        ReportTextSpan {
            start: 0,
            end: 6,
            style: ReportTextStyle {
                bold: true,
                underline: true,
                size: Some(20),
                color: Some([164, 49, 37]),
                ..Default::default()
            },
        },
        ReportTextSpan {
            start: 8,
            end: 15,
            style: ReportTextStyle {
                italic: true,
                ..Default::default()
            },
        },
        ReportTextSpan {
            start: 16,
            end: 20,
            style: ReportTextStyle {
                bold: true,
                italic: true,
                strikethrough: true,
                ..Default::default()
            },
        },
    ];
    let data = ReportData::new(session.plan(), session.schedule());
    let drawing = data.block(&block);
    let find = |label: &str| {
        drawing
            .0
            .iter()
            .find_map(|mark| match mark {
                Mark::Text {
                    x,
                    top,
                    size,
                    face,
                    text,
                    color,
                    ..
                } if label == text => Some((*x, *top + *size, *face, *color)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("Missing text {label}"))
    };
    let emphasis = find("État À");
    let detail = find("blocked");
    assert!(emphasis.0 < detail.0);
    assert_eq!(emphasis.1, detail.1);
    assert_eq!(
        (emphasis.2, emphasis.3),
        (ReportTextFace::Bold, [164, 49, 37])
    );
    assert_eq!(detail.2, ReportTextFace::Italic);
    assert_eq!(find("Next").2, ReportTextFace::BoldItalic);
    assert!(find("Next").1 > emphasis.1);
    assert_eq!(
        drawing
            .0
            .iter()
            .filter(|mark| matches!(mark, Mark::Line { .. }))
            .count(),
        2
    );

    report.pages[0].blocks.push(block);
    session
        .execute(Command::SaveReport {
            index: None,
            report: report.clone(),
        })
        .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("notes.jplan");
    save_native(&path, session.plan()).unwrap();
    assert_eq!(open_native(&path).unwrap().reports, [report.clone()]);
    let layout = jacaplan_formats::report_layout::ReportLayout::from_plan(&report, session.plan());
    assert_eq!(
        layout.instantiate(&parse_native(SAMPLE).unwrap()),
        (report.clone(), 0)
    );

    let pdf = reports::designed_report_pdf(session.plan(), session.schedule(), &report).unwrap();
    for face in [
        b"/Ubuntu-Bold".as_slice(),
        b"/Ubuntu-LightItalic",
        b"/Ubuntu-BoldItalic",
    ] {
        assert!(pdf.windows(face.len()).any(|bytes| bytes == face));
    }
    report.pages[0].blocks[0].appearance.text_spans[0].end = 25;
    assert!(reports::designed_report_pdf(session.plan(), session.schedule(), &report).is_err());
}

#[test]
fn report_table_format_changes_geometry_and_survives_save_and_reopen() {
    use jacaplan_core::report::{ReportContent, ReportField, ReportTableHeader, ReportTemplate};
    use reports::design::{Mark, ReportData};

    let mut session = sample();
    let mut report = ReportTemplate::Table.create("Task review".into());
    let block = &mut report.pages[0].blocks[0];
    let ReportContent::Table { fields, .. } = &mut block.content else {
        panic!("table");
    };
    *fields = vec![ReportField::Name, ReportField::Id];
    let data = ReportData::new(session.plan(), session.schedule());
    let unstyled = data.block(block);
    let format = &mut block.appearance.table;
    format.header = ReportTableHeader::Accent;
    format.row_height = 28;
    format.font_size = Some(12);
    format.banded_rows = true;
    format.banded_columns = true;
    format.horizontal_borders = false;
    format.vertical_borders = true;
    format.outline = true;
    format.align_numbers = true;
    format.set_column_width(ReportField::Id, 200);
    let styled = data.block(block);

    let position = |drawing: &reports::design::Drawing, label: &str| {
        drawing
            .0
            .iter()
            .find_map(|mark| {
                if let Mark::Text { x, top, text, .. } = mark
                    && text == label
                {
                    Some((*x, *top))
                } else {
                    None
                }
            })
            .unwrap_or_else(|| panic!("Expected to render {label}"))
    };
    let (_, first_top) = position(&styled, "Task A · Bench setup");
    let (_, second_top) = position(&styled, "Task B · Validate kit");
    assert_eq!(second_top - first_top, 28.0);
    assert!(position(&styled, "2").0 > position(&unstyled, "2").0);
    assert!(styled.0.iter().any(|mark| matches!(
        mark, Mark::Text { text, size, color: [255, 255, 255], .. } if text == "Name" && *size == 12.0
    )));
    let divider = styled
        .0
        .iter()
        .find_map(|mark| match mark {
            Mark::Line { from, to, .. } if from[0] == to[0] => Some(from[0]),
            _ => None,
        })
        .unwrap();
    assert!(divider < position(&unstyled, "ID").0 - 20.0);
    assert_eq!(
        styled
            .0
            .iter()
            .filter(|mark| matches!(
                mark, Mark::Line { from, to, .. } if from[1] == to[1]
            ))
            .count(),
        2
    );
    assert!(styled.0.iter().any(|mark| matches!(
        mark, Mark::Fill(rect, [241, 245, 250]) if rect.height == 28.0
    )));
    assert!(styled.0.iter().any(|mark| matches!(
        mark, Mark::Fill(rect, _) if rect.x == divider && rect.height == 28.0
    )));

    let mut hidden = report.clone();
    hidden.pages[0].blocks[0].appearance.table.header = ReportTableHeader::Hidden;
    assert!(!dashboard_text(&data, &hidden.pages[0].blocks[0]).contains(&"ID".into()));
    session
        .execute(Command::SaveReport {
            index: None,
            report: report.clone(),
        })
        .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("table.jplan");
    save_native(&path, session.plan()).unwrap();
    assert_eq!(open_native(&path).unwrap().reports, [report.clone()]);

    report.pages[0].blocks[0]
        .appearance
        .table
        .set_column_width(ReportField::Cost, 150);
    assert!(
        session
            .execute(Command::SaveReport {
                index: Some(0),
                report
            })
            .is_err()
    );
    assert_eq!(
        session.plan().reports[0].pages[0].blocks[0]
            .appearance
            .table
            .column_widths
            .len(),
        1
    );
}

#[test]
fn report_page_setup_and_pictures_are_shared_by_pdf_and_image_output() {
    use jacaplan_core::report::{
        ReportAccent, ReportBlock, ReportBounds, ReportContent, ReportOrientation, ReportPaper,
        ReportPictureFit, ReportPictureFormat, ReportShape, ReportTemplate,
    };
    use reports::design::{Mark, ReportData, open_report_picture, report_page_image};

    let session = sample();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("logo.png");
    image::RgbImage::from_fn(64, 32, |x, y| {
        image::Rgb(match (x < 32, y < 16) {
            (true, true) => [216, 35, 30],
            (false, true) => [25, 204, 30],
            (true, false) => [38, 51, 220],
            (false, false) => [223, 191, 25],
        })
    })
    .save(&path)
    .unwrap();
    let picture = open_report_picture(&path).unwrap();
    assert_eq!((picture.width, picture.height), (64, 32));
    let mut report = ReportTemplate::Blank.create("Portrait proof".into());
    report.setup.paper = ReportPaper::Letter;
    report.setup.orientation = ReportOrientation::Portrait;
    report.setup.heading = false;
    report.setup.page_numbers = false;
    report.pages[0].blocks.extend([
        ReportBlock {
            title: "Picture".into(),
            bounds: ReportBounds::new(2, 2, 14, 8),
            accent: ReportAccent::Teal,
            appearance: Default::default(),
            content: ReportContent::Picture { picture },
        },
        ReportBlock {
            title: "Arrow".into(),
            bounds: ReportBounds::new(2, 11, 14, 5),
            accent: ReportAccent::Violet,
            appearance: Default::default(),
            content: ReportContent::Shape {
                shape: ReportShape::Arrow,
                filled: true,
                stroke: 3,
            },
        },
    ]);
    let pdf = reports::designed_report_pdf(session.plan(), session.schedule(), &report).unwrap();
    for token in [
        b"/MediaBox [0 0 612 792]".as_slice(),
        b"/Subtype /Image",
        b"/Filter /DCTDecode",
        b"/Picture0 Do",
    ] {
        assert!(
            pdf.windows(token.len()).any(|candidate| candidate == token),
            "{token:?}"
        );
    }
    let image = report_page_image(session.plan(), session.schedule(), &report, 0).unwrap();
    assert_eq!(image.size, [1224, 1584]);
    assert!(
        image
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .any(|px| px[0] > 185 && px[1] < 55 && px[2] < 55)
    );
    assert!(image.rgba.as_chunks::<4>().0.contains(&[103, 70, 164, 255]));
    assert!(image.rgba[..4] == [255; 4]);

    report.pages[0].blocks[0].appearance.picture = ReportPictureFormat {
        fit: ReportPictureFit::Stretch,
        left: 50,
        bottom: 50,
        ..ReportPictureFormat::default()
    };
    let drawing = ReportData::new(session.plan(), session.schedule()).page(&report, 0);
    let (rect, source) = drawing
        .0
        .iter()
        .find_map(|mark| match mark {
            Mark::Picture { rect, source, .. } => Some((*rect, *source)),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        (source.x, source.y, source.width, source.height),
        (0.5, 0.0, 0.5, 0.5)
    );
    let cropped_pdf =
        reports::designed_report_pdf(session.plan(), session.schedule(), &report).unwrap();
    assert!(
        cropped_pdf
            .windows(b"re\nW\nn".len())
            .any(|bytes| bytes == b"re\nW\nn")
    );
    let cropped = report_page_image(session.plan(), session.schedule(), &report, 0).unwrap();
    let x = (rect.x + rect.width * 0.1) as usize * 2;
    let y = (rect.y + rect.height * 0.9) as usize * 2;
    let [r, g, b, _] = cropped.rgba.as_chunks::<4>().0[y * cropped.size[0] + x];
    assert!(g > 170 && r < 65 && b < 65, "cropped color was {r} {g} {b}");
    report.pages[0].blocks[0].appearance.picture.right = 50;
    assert!(reports::designed_report_pdf(session.plan(), session.schedule(), &report).is_err());
}

#[test]
fn report_rules_filter_typed_values_before_grouping_and_sorting() {
    use jacaplan_core::report::{
        ReportComparison, ReportContent, ReportField, ReportMatch, ReportOrder, ReportRule,
        ReportTemplate,
    };
    use reports::design::{Mark, ReportData};

    let session = sample();
    let start = session.plan().start;
    let mut report = ReportTemplate::Table.create("Filtered activities".into());
    let ReportContent::Table { fields, query, .. } = &mut report.pages[0].blocks[0].content else {
        panic!("table");
    };
    *fields = vec![ReportField::Name, ReportField::Start];
    query.group = Some(ReportField::Start);
    query.sort = Some(ReportOrder {
        field: ReportField::Name,
        descending: true,
    });
    query.filter.rules = vec![
        ReportRule {
            field: ReportField::Start,
            comparison: ReportComparison::Less,
            value: "2026-01-13".into(),
        },
        ReportRule {
            field: ReportField::Name,
            comparison: ReportComparison::Contains,
            value: "bench".into(),
        },
    ];
    let render = |report: &jacaplan_core::report::Report| {
        ReportData::at(session.plan(), session.schedule(), start)
            .block(&report.pages[0].blocks[0])
            .0
            .into_iter()
            .filter_map(|mark| match mark {
                Mark::Text { text, .. } => Some(text),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        render(&report),
        [
            "Tasks",
            "Name",
            "Start",
            "2026-01-09",
            "Task A · Bench setup",
            "2026-01-09"
        ]
    );
    let ReportContent::Table { query, .. } = &mut report.pages[0].blocks[0].content else {
        panic!("table");
    };
    query.filter.mode = ReportMatch::Any;
    assert_eq!(
        render(&report),
        [
            "Tasks",
            "Name",
            "Start",
            "2026-01-09",
            "Task A · Bench setup",
            "2026-01-09",
            "Draft field guide",
            "2026-01-09",
        ]
    );
}

#[test]
fn dated_resource_budgets_round_trip_and_survive_in_saved_baselines() {
    use jacaplan_core::report::{BudgetAssignment, ReportBudget};
    use std::collections::BTreeMap;

    let mut session = sample();
    for (name, kind) in [
        ("Contractors", ResourceKind::Cost),
        ("Staffing", ResourceKind::Work),
        ("Kits", ResourceKind::Material),
    ] {
        let mut resource = Resource::new(ResourceId(0), name, kind);
        resource.budget = true;
        if kind == ResourceKind::Material {
            resource.material_label = "boxes".into();
        }
        session.execute(Command::SaveResource(resource)).unwrap();
    }
    let rejected = session.execute(Command::SetTaskResources {
        id: TaskId(2),
        settings: TaskResources {
            assignments: [(ResourceId(1), AssignmentAmount::Cost(123))].into(),
            ..TaskResources::default()
        },
    });
    assert!(
        rejected
            .unwrap_err()
            .to_string()
            .contains("project summary")
    );
    let start = NaiveDate::from_ymd_opt(2026, 1, 9).unwrap();
    let feb = NaiveDate::from_ymd_opt(2026, 2, 7).unwrap();
    let assignment = |kind, total, dated| BudgetAssignment {
        kind,
        total,
        dated: BTreeMap::from(dated),
    };
    let budget = ReportBudget {
        assignments: [
            (
                ResourceId(1),
                assignment(
                    ResourceKind::Cost,
                    100_000,
                    [(start, 25_000), (feb, 60_000)],
                ),
            ),
            (
                ResourceId(2),
                assignment(ResourceKind::Work, 1200, [(start, 480), (feb, 720)]),
            ),
            (
                ResourceId(3),
                assignment(
                    ResourceKind::Material,
                    13_125,
                    [(start, 12_125), (feb, 1000)],
                ),
            ),
        ]
        .into(),
        ..ReportBudget::default()
    };
    session
        .execute(Command::SetReportBudget(budget.clone()))
        .unwrap();
    session
        .execute(Command::CaptureBaselineSlot {
            slot: 3,
            saved_on: start,
        })
        .unwrap();
    let mut revised = budget.clone();
    revised
        .assignments
        .get_mut(&ResourceId(1))
        .unwrap()
        .dated
        .insert(start, 30_000);
    session
        .execute(Command::SetReportBudget(revised.clone()))
        .unwrap();
    assert_eq!(session.schedule().resources.total_cost, 0);
    assert_eq!(
        session
            .plan()
            .baseline_at(3)
            .unwrap()
            .report_budget
            .as_ref(),
        Some(&budget)
    );
    assert_eq!(
        session.plan().resources.pool[&ResourceId(2)].capacity_on(start),
        0
    );

    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("budget.jplan");
    save_native(&path, session.plan()).unwrap();
    let reopened = open_native(&path).unwrap();
    assert_eq!(reopened.report_budget, revised);
    assert_eq!(
        reopened.baseline_at(3).unwrap().report_budget.as_ref(),
        Some(&budget)
    );
    let xml = jacaplan_formats::mspdi::export(session.plan()).unwrap();
    let reopened = jacaplan_formats::mspdi::parse(&xml).unwrap();
    assert_eq!(reopened.report_budget, revised);
    assert_eq!(
        reopened.baseline_at(3).unwrap().report_budget.as_ref(),
        Some(&budget)
    );
    assert!(
        reopened
            .resources
            .pool
            .values()
            .all(|resource| resource.budget)
    );
    let standard = xml
        .lines()
        .filter(|line| !line.starts_with("<?jacaplan-report-budget "))
        .collect::<Vec<_>>()
        .join("\n");
    let reopened = jacaplan_formats::mspdi::parse(&standard).unwrap();
    for (&id, expected) in &revised.assignments {
        let actual = &reopened.report_budget.assignments[&id];
        assert_eq!((actual.kind, actual.total), (expected.kind, expected.total));
        assert!(actual.dated.is_empty());
    }

    session
        .execute(Command::RemoveResource(ResourceId(1)))
        .unwrap();
    assert!(
        !session
            .plan()
            .report_budget
            .assignments
            .contains_key(&ResourceId(1))
    );
    let saved = session
        .plan()
        .baseline_at(3)
        .unwrap()
        .report_budget
        .as_ref();
    assert_eq!(saved, Some(&budget));
}

#[test]
fn procurement_metrics_and_baselines_round_trip_and_xml_discloses_omissions() {
    use jacaplan_core::{
        Plan,
        procurement::{Details, Edit, ItemId},
        report::{ReportContent, ReportMetric, ReportTemplate},
    };
    let date = |day| NaiveDate::from_ymd_opt(2026, 1, day).unwrap();
    let mut s = Session::new(Plan::new("Purchases", date(5))).unwrap();
    dashboard_task(&mut s, "Assemble", 5, "2d");
    let mut d = Details {
        name: "Motor".into(),
        quantity: 1,
        price_cents: 5000,
        price_estimated: false,
        supplier: String::new(),
        part_number: String::new(),
        planned_date: Some(date(6)),
        ordered_date: None,
        received_date: None,
        lead_time: "1d".parse().unwrap(),
        predecessors: Default::default(),
        required_by: Default::default(),
    };
    for name in ["Motor", "Cable"] {
        d.name = name.into();
        s.execute(Command::Procurement(Edit::Add {
            after: None,
            details: d.clone(),
        }))
        .unwrap();
    }
    s.execute(Command::CaptureBaseline(date(5))).unwrap();
    d.ordered_date = Some(date(7));
    d.price_cents = 7500;
    s.execute(Command::Procurement(Edit::Update {
        id: ItemId(2),
        details: d.clone(),
    }))
    .unwrap();
    d.name = "Motor".into();
    d.price_cents = 2500;
    d.received_date = Some(date(8));
    s.execute(Command::Procurement(Edit::Update {
        id: ItemId(1),
        details: d,
    }))
    .unwrap();
    let report = ReportTemplate::Procurement.create("Purchasing".into());
    s.execute(Command::SaveReport {
        index: None,
        report: report.clone(),
    })
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("budget.jplan");
    save_native(&file, s.plan()).unwrap();
    let plan = open_native(&file).unwrap();
    assert_eq!(&plan, s.plan());
    let data = reports::design::ReportData::at(&plan, s.schedule(), date(10));
    let value = |metric| {
        let mut block = report.pages[0].blocks[0].clone();
        block.content = ReportContent::Metric {
            metric,
            baseline: 0,
        };
        dashboard_text(&data, &block).last().unwrap().clone()
    };
    assert_eq!(value(ReportMetric::Cost), "USD 100.00");
    assert_eq!(value(ReportMetric::ActualCost), "USD 25.00");
    assert_eq!(value(ReportMetric::RemainingCost), "USD 75.00");
    assert_eq!(value(ReportMetric::ProcurementCommitted), "USD 75.00");
    assert_eq!(value(ReportMetric::ProcurementScheduled), "USD 0.00");
    assert_eq!(value(ReportMetric::ProjectBudget), "USD 100.00");
    assert_eq!(value(ReportMetric::ProjectVariance), "USD 0.00");
    assert_eq!(value(ReportMetric::ProcurementBaseline), "USD 100.00");
    assert_eq!(value(ReportMetric::ProcurementVariance), "USD 0.00");
    assert_eq!(value(ReportMetric::Purchased), "100%");
    assert_eq!(value(ReportMetric::Received), "25%");
    assert!(
        reports::designed_report_pdf(&plan, s.schedule(), &report)
            .unwrap()
            .starts_with(b"%PDF")
    );
    let reviewed = jacaplan_formats::mspdi::review_export_with_options(
        &plan,
        jacaplan_formats::mspdi::ExportOptions {
            procurement_as_tasks: false,
        },
    )
    .unwrap();
    assert!(
        reviewed
            .omissions
            .iter()
            .any(|s| s.contains("Procurement baselines"))
    );
    assert!(
        jacaplan_formats::mspdi::parse(&reviewed.value)
            .unwrap()
            .baseline_at(0)
            .unwrap()
            .procurement
            .is_none()
    );
}
