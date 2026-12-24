use chrono::NaiveDate;
use jacaplan_core::{
    Command, ConstraintKind, DateConstraint, Plan, Session,
    project_records::{
        AcceptanceCriterion, AcceptanceEvidence, AcceptanceOutcome, AcceptedException,
        ChangeStatus, CloseoutDisposition, DeliveryAcceptance, DeliveryPromise, ProjectClosure,
        ProjectRecord, ProjectRecordId, ProjectRecordKind, SupplierCommitment, closeout_items,
    },
};
use jacaplan_formats::{open_native, save_native};

#[test]
fn completed_experiments_need_evidence_and_follow_ups_keep_the_original_finding() {
    use chrono::{TimeZone, Utc};
    use jacaplan_core::{
        WorkDuration,
        backlog::{Details, Edit as BacklogEdit, Status},
        engineering::{
            Edit,
            gates::{
                Criterion, CriterionId, CriterionPhase, DecisionResult, EvidenceState,
                GateDecision, GateDefinition,
            },
            learning::{Conclusion, Finding, Question, ReadinessTarget, RiskAction, Threshold},
            outcomes::Outcome,
            verification::EvidenceLink,
        },
        project_records::RiskStatus,
    };

    let date = NaiveDate::from_ymd_opt(2026, 6, 8).unwrap();
    let mut session = Session::new(Plan::new("Prototype thermal margin", date)).unwrap();
    let milestone = session
        .execute(Command::Add {
            after: None,
            name: "Thermal review".into(),
            duration: WorkDuration::ZERO,
            predecessors: Vec::new(),
        })
        .unwrap()
        .unwrap();
    let baseline = session.schedule().rows[0].finish;
    session
        .execute(Command::Engineering(Edit::SaveOutcome {
            id: None,
            outcome: Outcome {
                title: "Establish prototype margin".into(),
                learning_objective: "Measure steady state".into(),
                completion_criteria: "Review the bench data".into(),
            },
        }))
        .unwrap();
    let outcome = *session.plan().engineering.outcomes().keys().next().unwrap();
    for title in [
        "Measure fixture temperature",
        "Check chamber airflow",
        "Repeat at the expected airflow",
        "Test the revised PCB",
    ] {
        session
            .execute(Command::Backlog(BacklogEdit::Add {
                details: Details {
                    title: title.into(),
                    status: Status::Done,
                    ..Default::default()
                },
                block: None,
            }))
            .unwrap();
    }
    let first = session.plan().backlog.items()[0].id;
    let second = session.plan().backlog.items()[1].id;
    let instrumented = session.plan().backlog.items()[2].id;
    let rework = session.plan().backlog.items()[3].id;
    session
        .execute(Command::SaveProjectRecord {
            id: None,
            record: Box::new(ProjectRecord {
                title: "Thermal margin uncertain".into(),
                owner: "Test lead".into(),
                details: String::new(),
                due: None,
                tasks: Default::default(),
                kind: ProjectRecordKind::Risk {
                    status: RiskStatus::Open,
                },
            }),
        })
        .unwrap();
    let risk = *session
        .plan()
        .project_records
        .entries
        .keys()
        .next()
        .unwrap();
    let definition = GateDefinition {
        title: "Encode test limits".into(),
        milestone,
        reviewer: "Reviewer".into(),
        stage: None,
        outcome: Some(outcome),
        release: None,
        criteria: [(
            CriterionId(1),
            Criterion {
                title: "Fixture inspected".into(),
                owner: "Test lead".into(),
                phase: CriterionPhase::Exit,
                mandatory: true,
                state: EvidenceState::Satisfied,
                evidence: vec![AcceptanceEvidence {
                    label: "Signed fixture checklist".into(),
                    location: "https://example.invalid/fixture".into(),
                }],
            },
        )]
        .into(),
    };
    session
        .execute(Command::Engineering(Edit::SaveGate {
            id: None,
            definition: definition.clone(),
        }))
        .unwrap();
    let gate = *session.plan().engineering.gates().keys().next().unwrap();
    let approve = Command::Engineering(Edit::RecordGateDecision {
        id: gate,
        decision: GateDecision {
            recorded: Utc.with_ymd_and_hms(2026, 6, 8, 17, 0, 0).unwrap(),
            decided_by: "Reviewer".into(),
            rationale: "Reviewed the full bench evidence".into(),
            reviewed: definition,
            result: DecisionResult::Proceed,
        },
    });
    let mut question = Question {
        outcome,
        question: "Does the housing stay below its design limit?".into(),
        owner: "Test lead".into(),
        criterion: "Steady temperature is below the limit at specified airflow".into(),
        experiments: [first, second].into(),
        gates: [gate].into(),
        builds: Default::default(),
        threshold: Threshold::SupportsHypothesis,
        risk: Some(risk),
        follows: None,
    };
    let save = |question| {
        Command::Engineering(Edit::SaveQuestion {
            id: None,
            question: Box::new(question),
        })
    };
    session.execute(save(question.clone())).unwrap();
    let first_question = *session
        .plan()
        .engineering
        .learning_questions()
        .keys()
        .next()
        .unwrap();
    let blockers = |session: &Session| {
        session
            .plan()
            .engineering
            .learning_blockers(ReadinessTarget::Gate(gate))
    };
    assert_eq!(blockers(&session)[0].conclusion, None);
    assert!(session.execute(approve.clone()).is_err());
    let result = |question, conclusion| {
        Command::Engineering(Edit::RecordFinding(Finding {
            question,
            date,
            conclusion,
            recorded_by: "Test lead".into(),
            summary: "Compare recorded temperatures to the design limit".into(),
            evidence: vec![EvidenceLink {
                label: "Bench measurements".into(),
                url: "https://example.invalid/measurements".into(),
                observation: None,
            }],
        }))
    };
    session
        .execute(result(first_question, Conclusion::Inconclusive))
        .unwrap();
    let (finding, finding_record) = session
        .plan()
        .engineering
        .latest_finding(first_question)
        .unwrap();
    let finding_record = finding_record.clone();
    assert!(session.execute(approve.clone()).is_err());
    question.follows = Some(finding);
    assert!(session.execute(save(question.clone())).is_err());
    question.experiments = [instrumented].into();
    session.execute(save(question.clone())).unwrap();
    let follow_up = *session
        .plan()
        .engineering
        .learning_questions()
        .keys()
        .next_back()
        .unwrap();
    assert_eq!(
        blockers(&session)
            .iter()
            .map(|entry| entry.id)
            .collect::<Vec<_>>(),
        vec![follow_up]
    );
    session
        .execute(result(follow_up, Conclusion::Disproved))
        .unwrap();
    assert_eq!(
        blockers(&session)[0].conclusion,
        Some(Conclusion::Disproved)
    );
    assert!(session.execute(approve.clone()).is_err());
    assert_eq!(
        session.plan().project_records.entries[&risk].kind.status(),
        "Open"
    );
    let (decisive, _) = session
        .plan()
        .engineering
        .latest_finding(follow_up)
        .unwrap();
    let decision = Command::Engineering(Edit::ApplyLearningRisk(RiskAction {
        finding: decisive,
        risk,
        status: RiskStatus::Monitoring,
        date,
        decided_by: "Reviewer".into(),
        rationale: "Track corrective work against the measured margin".into(),
    }));
    session.execute(decision.clone()).unwrap();
    session.execute(Command::Undo).unwrap();
    assert_eq!(
        session.plan().project_records.entries[&risk].kind.status(),
        "Open"
    );
    session.execute(Command::Redo).unwrap();
    question.follows = Some(decisive);
    question.experiments = [rework].into();
    session.execute(save(question)).unwrap();
    let rework_question = *session
        .plan()
        .engineering
        .learning_questions()
        .keys()
        .next_back()
        .unwrap();
    session
        .execute(result(rework_question, Conclusion::Supported))
        .unwrap();
    assert!(blockers(&session).is_empty());
    session.execute(approve).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("thermal-margin.jplan");
    save_native(&path, session.plan()).unwrap();
    let reopened = open_native(&path).unwrap();
    assert_eq!(
        reopened.engineering.learning_findings()[&finding],
        finding_record
    );
    assert_eq!(
        reopened.engineering.learning_questions()[&follow_up].follows,
        Some(finding)
    );
    assert_eq!(
        reopened.engineering.learning_questions()[&rework_question].follows,
        Some(decisive)
    );
    assert_eq!(
        reopened.backlog.item(first).unwrap().details.status,
        Status::Done
    );
    assert_eq!(
        reopened.backlog.item(second).unwrap().details.status,
        Status::Done
    );
    assert_eq!(
        reopened.project_records.entries[&risk].kind.status(),
        "Monitoring"
    );
    assert_eq!(session.schedule().rows[0].finish, baseline);
}

#[test]
fn connector_change_traces_a_cycle_and_applies_only_a_current_approved_preview() {
    use jacaplan_core::{
        TaskProgressEdit, WorkDuration,
        engineering::{
            Artefact, Edit, Endpoint, ExternalReference, Relationship, RelationshipKind,
            builds::BuildPlan,
            configurations::{
                ArtefactPin, ComponentKind, DraftEntry, DraftManifest, ReleaseApproval,
                RevisionAssurance,
            },
            requirements::{RequirementDefinition, RequirementStatus, VerificationMethod},
            verification::{Activity, CoverageState, EvidenceLink, Outcome, Run, Scope},
        },
        project_records::{
            ChangeDecision,
            change_impact::{Assessment, AssessmentState, ChangeImpact, Subject, preview_change},
        },
        scenarios,
    };

    // Original synthetic connector change, with independent production activities.
    let day = |d| NaiveDate::from_ymd_opt(2026, 6, d).unwrap();
    let mut session = Session::new(Plan::new("EVT2 connector pilot", day(8))).unwrap();
    let mut tasks = Vec::new();
    let mut design = Vec::new();
    for title in ["Connector", "Harness", "Enclosure"] {
        let task = session
            .execute(Command::Add {
                after: None,
                name: format!("Rework {title}"),
                duration: "3d".parse().unwrap(),
                predecessors: vec![],
            })
            .unwrap()
            .unwrap();
        tasks.push(task);
        session
            .execute(Command::Engineering(Edit::SaveArtefact {
                id: None,
                artefact: Artefact {
                    title: title.into(),
                    archived: false,
                    reference: ExternalReference {
                        source: "Design archive".into(),
                        object: title.into(),
                        url: format!("https://example.invalid/{title}"),
                        revision: Some("C".into()),
                        observation: None,
                    },
                },
            }))
            .unwrap();
        let artefact = *session
            .plan()
            .engineering
            .artefacts()
            .keys()
            .next_back()
            .unwrap();
        design.push(Endpoint::Artefact(artefact));
        session
            .execute(Command::Engineering(Edit::AddRelationship(Relationship {
                from: Endpoint::Task(task),
                kind: RelationshipKind::Produces,
                to: Endpoint::Artefact(artefact),
            })))
            .unwrap();
    }
    let [connector, harness, enclosure] = design[..] else {
        panic!("expected three design sources")
    };
    let Endpoint::Artefact(pin) = connector else {
        panic!("expected connector artefact")
    };
    for (from, to) in [
        (harness, connector),
        (enclosure, harness),
        (connector, enclosure),
    ] {
        session
            .execute(Command::Engineering(Edit::AddRelationship(Relationship {
                from,
                kind: RelationshipKind::DependsOn,
                to,
            })))
            .unwrap();
    }
    let milestone = session
        .execute(Command::Add {
            after: None,
            name: "DVT".into(),
            duration: WorkDuration::ZERO,
            predecessors: vec![tasks[0]],
        })
        .unwrap()
        .unwrap();
    let completed = session
        .execute(Command::Add {
            after: None,
            name: "Earlier trial".into(),
            duration: WorkDuration::DAY,
            predecessors: Vec::new(),
        })
        .unwrap()
        .unwrap();
    session
        .execute(Command::SetTaskProgress {
            id: completed,
            edit: TaskProgressEdit::Percent(Some(100)),
        })
        .unwrap();
    session.execute(Command::CaptureBaseline(day(8))).unwrap();
    session
        .execute(Command::SaveProjectRecord {
            id: None,
            record: Box::new(ProjectRecord {
                title: "Connector tooling".into(),
                owner: "Buyer".into(),
                due: None,
                details: String::new(),
                tasks: Default::default(),
                kind: ProjectRecordKind::Supplier(SupplierCommitment {
                    supplier: "Connector shop".into(),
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
        .next_back()
        .unwrap();
    session
        .execute(Command::Engineering(Edit::AddRelationship(Relationship {
            from: connector,
            kind: RelationshipKind::SuppliedBy,
            to: Endpoint::Record(supplier),
        })))
        .unwrap();
    let manifest = DraftManifest {
        title: "EVT2 configuration".into(),
        owner: "Build lead".into(),
        revision: "C".into(),
        entries: [(
            "Connector".into(),
            DraftEntry {
                kind: ComponentKind::Other,
                required: true,
                pin: Some(ArtefactPin {
                    artefact: pin,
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
    let configuration = *graph.configurations().keys().next().unwrap();
    let release = ReleaseApproval {
        released: day(8),
        released_by: "Build lead".into(),
        reviewed: manifest,
        reviewed_entries: graph.configuration_entries(configuration).unwrap(),
        exceptions: Default::default(),
    };
    session
        .execute(Command::Engineering(Edit::ReleaseConfiguration {
            id: configuration,
            approval: release,
        }))
        .unwrap();
    session
        .execute(Command::Engineering(Edit::SaveBuild {
            id: None,
            planned: Box::new(BuildPlan {
                title: "EVT2 trial".into(),
                owner: "Build lead".into(),
                objective: "Connector fit".into(),
                milestone,
                configuration,
                quantity: 20,
                minimum: 10,
                prerequisites: Default::default(),
                materials: Default::default(),
            }),
        }))
        .unwrap();
    let build = *session.plan().engineering.builds().keys().next().unwrap();
    let mut evidence = Vec::new();
    for (key, title) in [("R-117", "Connector EMC"), ("R-118", "Label readability")] {
        session
            .execute(Command::Engineering(Edit::NewRequirement {
                key: key.into(),
                definition: RequirementDefinition {
                    revision: "1".into(),
                    statement: title.into(),
                    owner: "Quality lead".into(),
                    rationale: String::new(),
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
        if key == "R-117" {
            session
                .execute(Command::Engineering(Edit::AddRelationship(Relationship {
                    from: Endpoint::Requirement(requirement),
                    kind: RelationshipKind::AllocatedTo,
                    to: connector,
                })))
                .unwrap();
        }
        session
            .execute(Command::Engineering(Edit::SaveVerification {
                id: None,
                activity: Activity {
                    title: title.into(),
                    owner: "Quality lead".into(),
                    scope,
                    method: VerificationMethod::Test,
                    task: None,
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
                recorded: day(8),
                reviewer: "Quality lead".into(),
                outcome: Outcome::Passed,
                design: Default::default(),
                evidence: vec![EvidenceLink {
                    label: title.into(),
                    url: "https://example.invalid/quality/result".into(),
                    observation: None,
                }],
            })))
            .unwrap();
        evidence.push((
            scope,
            *session
                .plan()
                .engineering
                .verification_runs()
                .keys()
                .next_back()
                .unwrap(),
        ));
    }
    let [(affected_scope, affected_result), (independent_scope, _)] = evidence[..] else {
        panic!("expected two results")
    };
    let impact = ChangeImpact {
        origins: [Subject::Linked(connector)].into(),
        assessments: vec![
            Assessment {
                subject: Subject::Linked(Endpoint::Task(tasks[0])),
                owner: "Board lead".into(),
                state: AssessmentState::Confirmed,
                rationale: "Allow two more days for rework".into(),
                external_action: None,
            },
            Assessment {
                subject: Subject::Linked(Endpoint::Record(supplier)),
                owner: "Buyer".into(),
                state: AssessmentState::ReviewRequired,
                rationale: "Tooling lead time is unknown".into(),
                external_action: Some("Confirm revised tooling quote".into()),
            },
            Assessment {
                subject: Subject::Evidence(affected_result),
                owner: "Quality lead".into(),
                state: AssessmentState::ReviewRequired,
                rationale: "Connector change may affect EMC".into(),
                external_action: None,
            },
        ],
        edits: vec![scenarios::Edit::Duration {
            task: tasks[0],
            duration: "5d".parse().unwrap(),
        }],
        applied: None,
    };
    let report = impact.report(session.plan());
    assert!(!report.truncated);
    assert_eq!(
        report
            .candidates
            .iter()
            .filter(|candidate| candidate.subject == Subject::Linked(connector))
            .count(),
        1
    );
    for endpoint in [
        Endpoint::Task(tasks[1]),
        Endpoint::Task(tasks[2]),
        Endpoint::Record(supplier),
        Endpoint::Build(build),
    ] {
        let candidate = report
            .candidates
            .iter()
            .find(|candidate| candidate.subject == Subject::Linked(endpoint))
            .unwrap();
        assert_eq!(candidate.path[0].from, Subject::Linked(connector));
    }
    let write = |id, status, decision| Command::SaveProjectRecord {
        id,
        record: Box::new(ProjectRecord {
            title: "ECO-117 connector update".into(),
            owner: "Design lead".into(),
            details: String::new(),
            due: None,
            tasks: [tasks[0]].into(),
            kind: ProjectRecordKind::Change {
                status,
                decision,
                impact: Some(Box::new(impact.clone())),
            },
        }),
    };
    session
        .execute(write(None, ChangeStatus::Proposed, None))
        .unwrap();
    let id = *session
        .plan()
        .project_records
        .entries
        .keys()
        .next_back()
        .unwrap();
    let decision = ChangeDecision {
        date: day(9),
        decided_by: "Design lead".into(),
        rationale: "Connector fit review".into(),
    };
    let before_approval = session.schedule().clone();
    session
        .execute(write(
            Some(id),
            ChangeStatus::Approved,
            Some(decision.clone()),
        ))
        .unwrap();
    assert_eq!(session.schedule(), &before_approval);
    let stale = preview_change(&session, id).unwrap();
    assert_eq!(session.schedule(), &before_approval);
    assert!(
        stale
            .scenario
            .comparison
            .milestones
            .iter()
            .any(|row| row.task == milestone && row.timing.after.finish > row.timing.before.finish)
    );
    session
        .execute(Command::Add {
            after: None,
            name: "New unrelated task".into(),
            duration: WorkDuration::DAY,
            predecessors: Vec::new(),
        })
        .unwrap();
    let before = session.plan().clone();
    assert!(
        session
            .execute(Command::ApplyChangeImpact {
                preview: Box::new(stale),
                date: day(10)
            })
            .unwrap_err()
            .to_string()
            .contains("Preview")
    );
    assert_eq!(session.plan(), &before);
    let valid = preview_change(&session, id).unwrap();
    session
        .execute(Command::ApplyChangeImpact {
            preview: Box::new(valid),
            date: day(10),
        })
        .unwrap();
    assert_eq!(session.plan().baseline, before.baseline);
    assert_eq!(
        session.plan().resources.tasks.get(&completed),
        before.resources.tasks.get(&completed)
    );
    assert_eq!(
        session.plan().engineering.configurations(),
        before.engineering.configurations()
    );
    let ProjectRecordKind::Change {
        status,
        decision: now,
        impact: Some(applied),
    } = &session.plan().project_records.entries[&id].kind
    else {
        panic!("expected applied change")
    };
    assert_eq!(
        (*status, now.as_ref()),
        (ChangeStatus::Implemented, Some(&decision))
    );
    assert_eq!(applied.applied.as_ref().unwrap().report, report);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("applied-change-117.jplan");
    save_native(&path, session.plan()).unwrap();
    let reloaded = open_native(&path).unwrap();
    assert_eq!(reloaded.project_records, session.plan().project_records);
    assert_eq!(
        reloaded
            .engineering
            .verification_coverage_with_impacts(&reloaded, affected_scope)
            .state,
        CoverageState::ReviewRequired
    );
    assert_eq!(
        reloaded
            .engineering
            .verification_coverage_with_impacts(&reloaded, independent_scope)
            .state,
        CoverageState::Passed
    );
    assert_eq!(
        reloaded.engineering.verification_runs()[&affected_result].outcome,
        Outcome::Passed
    );
    use jacaplan_core::{
        server_api::ProjectAccess,
        shared_workspace::{MergeError, merge_plans},
    };
    assert!(merge_plans(ProjectAccess::OWNER, &before, &reloaded, &before).is_ok());
    let mut forged = reloaded.clone();
    forged.tasks.clone_from(&before.tasks);
    assert_eq!(
        merge_plans(ProjectAccess::OWNER, &before, &forged, &before).unwrap_err(),
        MergeError::Invalid
    );
    let mut stale_current = before.clone();
    stale_current.name.push_str(" alternate");
    assert_eq!(
        merge_plans(ProjectAccess::OWNER, &before, &reloaded, &stale_current).unwrap_err(),
        MergeError::Conflict
    );
    assert!(
        jacaplan_formats::mspdi::export(&reloaded)
            .unwrap_err()
            .to_string()
            .contains("engineering change impact")
    );
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &before);
}

#[test]
fn verification_results_distinguish_regulator_revisions_and_retained_history() {
    use jacaplan_core::{
        WorkDuration,
        engineering::{
            Artefact, Edit, Endpoint, ExternalReference, Relationship, RelationshipKind,
            configurations::{
                ArtefactPin, ComponentKind, DraftEntry, DraftManifest, ReleaseApproval,
                RevisionAssurance,
            },
            requirements::{RequirementDefinition, RequirementStatus, VerificationMethod},
            verification::{
                Activity, ApplicabilityDecision, ApplicabilityReview, CoverageState, EvidenceLink,
                Outcome, Run, Scope,
            },
        },
    };

    // Original synthetic regulator evidence. Report URLs are intentionally unresolved.
    let day = |d| NaiveDate::from_ymd_opt(2026, 6, d).unwrap();
    let mut session = Session::new(Plan::new("Thermal verification", day(8))).unwrap();
    let milestone = session
        .execute(Command::Add {
            after: None,
            name: "DVT".into(),
            duration: WorkDuration::ZERO,
            predecessors: vec![],
        })
        .unwrap()
        .unwrap();
    let mut released = Vec::new();
    for revision in ["C", "D"] {
        session
            .execute(Command::Engineering(Edit::SaveArtefact {
                id: None,
                artefact: Artefact {
                    title: "Controller board".into(),
                    archived: false,
                    reference: ExternalReference {
                        source: "Design archive".into(),
                        object: "controller".into(),
                        revision: Some(revision.into()),
                        url: format!("https://example.invalid/board/{revision}"),
                        observation: None,
                    },
                },
            }))
            .unwrap();
        let artefact = *session
            .plan()
            .engineering
            .artefacts()
            .keys()
            .next_back()
            .unwrap();
        let manifest = DraftManifest {
            title: "Controller prototype".into(),
            owner: "Build lead".into(),
            revision: revision.into(),
            entries: [(
                "Controller".into(),
                DraftEntry {
                    kind: ComponentKind::Pcb,
                    required: true,
                    pin: Some(ArtefactPin {
                        artefact,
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
        let id = *graph.configurations().keys().next_back().unwrap();
        let approval = ReleaseApproval {
            released: day(9),
            released_by: "Build lead".into(),
            reviewed: manifest,
            reviewed_entries: graph.configuration_entries(id).unwrap(),
            exceptions: Default::default(),
        };
        session
            .execute(Command::Engineering(Edit::ReleaseConfiguration {
                id,
                approval,
            }))
            .unwrap();
        released.push((id, artefact));
    }
    let [(rev_c, board_c), (rev_d, board_d)] = released[..] else {
        panic!("expected two released configurations")
    };
    let mut definition = RequirementDefinition {
        revision: "v1".into(),
        statement: "Regulator meets the thermal limits".into(),
        owner: "Thermal lead".into(),
        rationale: String::new(),
        source: None,
        status: RequirementStatus::Active,
        verification: Some(VerificationMethod::Test),
    };
    let add = |key: &str, definition| {
        Command::Engineering(Edit::NewRequirement {
            key: key.into(),
            definition,
        })
    };
    session.execute(add("R-142", definition.clone())).unwrap();
    let earlier = *session
        .plan()
        .engineering
        .requirement_revisions()
        .keys()
        .next()
        .unwrap();
    session.execute(add("R-161", definition.clone())).unwrap();
    let unrelated = *session
        .plan()
        .engineering
        .requirement_revisions()
        .keys()
        .next_back()
        .unwrap();
    let link = |requirement, kind, to| Relationship {
        from: Endpoint::Requirement(requirement),
        kind,
        to,
    };
    let old_design = link(
        earlier,
        RelationshipKind::AllocatedTo,
        Endpoint::Artefact(board_c),
    );
    session
        .execute(Command::Engineering(Edit::AddRelationship(old_design)))
        .unwrap();
    for require in [earlier, unrelated] {
        session
            .execute(Command::Engineering(Edit::AddRelationship(link(
                require,
                RelationshipKind::Targets,
                Endpoint::Task(milestone),
            ))))
            .unwrap();
    }
    let scope = |requirement, configuration| Scope {
        requirement,
        configuration,
        build: None,
    };
    let plan_activity = |scope| {
        Command::Engineering(Edit::SaveVerification {
            id: None,
            activity: Activity {
                title: "Bench test".into(),
                owner: "Thermal lead".into(),
                scope,
                method: VerificationMethod::Test,
                task: None,
                procedure: Some(board_c),
            },
        })
    };
    let result = |activity, recorded, outcome| {
        Command::Engineering(Edit::RecordVerification(Run {
            activity,
            recorded,
            reviewer: "Quality lead".into(),
            outcome,
            evidence: vec![EvidenceLink {
                label: "Bench report".into(),
                url: "https://example.invalid/thermal/report".into(),
                observation: None,
            }],
            design: Default::default(),
        }))
    };
    let original_scope = scope(earlier, rev_c);
    let unrelated_scope = scope(unrelated, rev_d);
    for target in [original_scope, unrelated_scope] {
        session.execute(plan_activity(target)).unwrap();
        let activity = *session
            .plan()
            .engineering
            .verification_activities()
            .keys()
            .next_back()
            .unwrap();
        session
            .execute(result(activity, day(10), Outcome::Passed))
            .unwrap();
    }
    let prior_pass = *session
        .plan()
        .engineering
        .verification_runs()
        .keys()
        .next()
        .unwrap();
    definition.revision = "v2".into();
    session
        .execute(Command::Engineering(Edit::ReviseRequirement {
            previous: earlier,
            definition,
        }))
        .unwrap();
    let later = *session
        .plan()
        .engineering
        .requirement_revisions()
        .keys()
        .next_back()
        .unwrap();
    session
        .execute(Command::Engineering(Edit::RemoveRelationship(link(
            later,
            RelationshipKind::AllocatedTo,
            Endpoint::Artefact(board_c),
        ))))
        .unwrap();
    session
        .execute(Command::Engineering(Edit::AddRelationship(link(
            later,
            RelationshipKind::AllocatedTo,
            Endpoint::Artefact(board_d),
        ))))
        .unwrap();
    let new_scope = scope(later, rev_d);
    let coverage =
        |session: &Session, target| session.plan().engineering.verification_coverage(target);
    let changed = coverage(&session, new_scope);
    assert_eq!(changed.state, CoverageState::ReviewRequired);
    assert!(changed.changed_design.contains(&board_c) && changed.changed_design.contains(&board_d));
    assert_eq!(
        coverage(&session, original_scope).state,
        CoverageState::Passed
    );
    assert_eq!(
        coverage(&session, unrelated_scope).state,
        CoverageState::Passed
    );

    let review = |recorded, decision| {
        Command::Engineering(Edit::RecordApplicability(ApplicabilityReview {
            previous: prior_pass,
            target: new_scope,
            recorded,
            reviewer: "Thermal lead".into(),
            rationale: "Review the existing thermal margin".into(),
            decision,
            design: Default::default(),
        }))
    };
    session
        .execute(review(day(11), ApplicabilityDecision::Applies))
        .unwrap();
    assert_eq!(coverage(&session, new_scope).state, CoverageState::Passed);
    let retest = session
        .execute(Command::Add {
            after: Some(milestone),
            name: "Retest regulator".into(),
            duration: WorkDuration::DAY,
            predecessors: vec![],
        })
        .unwrap()
        .unwrap();
    session
        .execute(review(
            day(12),
            ApplicabilityDecision::Retest { task: retest },
        ))
        .unwrap();
    assert_eq!(
        coverage(&session, new_scope).state,
        CoverageState::AwaitingExecution
    );
    session.execute(plan_activity(new_scope)).unwrap();
    let activity = *session
        .plan()
        .engineering
        .verification_activities()
        .keys()
        .next_back()
        .unwrap();
    session
        .execute(result(activity, day(13), Outcome::Failed))
        .unwrap();
    assert_eq!(coverage(&session, new_scope).state, CoverageState::Failed);
    session
        .execute(result(activity, day(14), Outcome::Passed))
        .unwrap();
    session.execute(Command::Undo).unwrap();
    assert_eq!(coverage(&session, new_scope).state, CoverageState::Failed);
    session.execute(Command::Redo).unwrap();

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("revision-verification.jplan");
    save_native(&path, session.plan()).unwrap();
    let plan = open_native(&path).unwrap();
    assert_eq!(
        plan.engineering.verification_coverage(new_scope).state,
        CoverageState::Passed
    );
    assert_eq!(
        plan.engineering
            .verification_for_target(Endpoint::Task(milestone), rev_d, None)
            .len(),
        2
    );
    assert!(
        plan.engineering
            .verification_runs()
            .values()
            .any(|run| run.activity == activity && run.outcome == Outcome::Failed)
    );
    assert!(
        plan.engineering.verification_runs()[&prior_pass].evidence[0]
            .observation
            .is_none()
    );
    assert!(
        jacaplan_formats::mspdi::export(&plan)
            .unwrap_err()
            .to_string()
            .contains("verification results")
    );
}

#[test]
fn requirement_coverage_keeps_the_links_of_prior_revisions() {
    use jacaplan_core::{
        WorkDuration,
        engineering::{
            Artefact, Edit, Endpoint, ExternalReference, Relationship, RelationshipKind,
            requirements::{
                RequirementDefinition, RequirementReference, RequirementStatus, VerificationMethod,
            },
        },
    };

    let day = NaiveDate::from_ymd_opt(2026, 6, 8).unwrap();
    let mut session = Session::new(Plan::new("Thermal pilot", day)).unwrap();
    let milestone = session
        .execute(Command::Add {
            after: None,
            name: "DVT".into(),
            duration: WorkDuration::ZERO,
            predecessors: vec![],
        })
        .unwrap()
        .unwrap();
    let task = session
        .execute(Command::Add {
            after: Some(milestone),
            name: "Thermal test".into(),
            duration: WorkDuration::DAY,
            predecessors: vec![],
        })
        .unwrap()
        .unwrap();
    session
        .execute(Command::SaveAcceptanceCriteria(vec![AcceptanceCriterion {
            title: "Hand over the trial report".into(),
            tasks: [task].into(),
            evidence: vec![],
            outcome: AcceptanceOutcome::Pending,
        }]))
        .unwrap();
    session
        .execute(Command::Engineering(Edit::SaveArtefact {
            id: None,
            artefact: Artefact {
                title: "Power board".into(),
                archived: false,
                reference: ExternalReference {
                    source: "Design archive".into(),
                    object: "power-board".into(),
                    url: "https://example.invalid/power-board-rC".into(),
                    revision: Some("C".into()),
                    observation: None,
                },
            },
        }))
        .unwrap();
    let artefact = *session
        .plan()
        .engineering
        .artefacts()
        .keys()
        .next()
        .unwrap();
    let mut definition = RequirementDefinition {
        revision: "v1".into(),
        statement: "Maintain thermal limits".into(),
        owner: String::new(),
        rationale: "Thermal margin".into(),
        source: Some(RequirementReference {
            provider: "Requirements archive".into(),
            object: "thermal-limit".into(),
            link: None,
        }),
        status: RequirementStatus::Active,
        verification: None,
    };
    let add = |key: &str, definition| {
        Command::Engineering(Edit::NewRequirement {
            key: key.into(),
            definition,
        })
    };
    session.execute(add("R-142", definition.clone())).unwrap();
    assert!(session.execute(add(" r-142 ", definition.clone())).is_err());
    session.execute(add("R-143", definition.clone())).unwrap();
    let first = *session
        .plan()
        .engineering
        .requirement_revisions()
        .keys()
        .next()
        .unwrap();
    let target = Endpoint::Task(milestone);
    let edge = |from, kind, to| Relationship {
        from: Endpoint::Requirement(from),
        kind,
        to,
    };
    let design = edge(
        first,
        RelationshipKind::AllocatedTo,
        Endpoint::Artefact(artefact),
    );
    session
        .execute(Command::Engineering(Edit::AddRelationship(design)))
        .unwrap();
    session
        .execute(Command::Engineering(Edit::AddRelationship(edge(
            first,
            RelationshipKind::Targets,
            target,
        ))))
        .unwrap();
    assert!(
        session
            .execute(Command::Engineering(Edit::AddRelationship(edge(
                first,
                RelationshipKind::Targets,
                Endpoint::Task(task)
            ))))
            .is_err()
    );
    let rows = session
        .plan()
        .engineering
        .requirement_coverage(Some(target));
    assert_eq!(rows.len(), 1);
    assert!(rows[0].missing_owner && rows[0].unresolved_source && rows[0].method.is_none());
    assert_eq!(rows[0].design, [Endpoint::Artefact(artefact)]);
    assert!(
        session
            .plan()
            .engineering
            .trace(Endpoint::Artefact(artefact), 10)
            .relationships
            .contains(&design)
    );

    definition.revision = "v2".into();
    definition.owner = "Thermal lead".into();
    definition.verification = Some(VerificationMethod::Test);
    session
        .execute(Command::Engineering(Edit::ReviseRequirement {
            previous: first,
            definition,
        }))
        .unwrap();
    let second = *session
        .plan()
        .engineering
        .requirement_revisions()
        .keys()
        .next_back()
        .unwrap();
    assert!(
        session
            .execute(Command::Engineering(Edit::RemoveRelationship(design)))
            .is_err()
    );
    session
        .execute(Command::Engineering(Edit::AddRelationship(edge(
            second,
            RelationshipKind::VerificationPlannedBy,
            Endpoint::Task(task),
        ))))
        .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("requirement-coverage.jplan");
    save_native(&path, session.plan()).unwrap();
    let reloaded = open_native(&path).unwrap();
    let rows = reloaded.engineering.requirement_coverage(Some(target));
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].id, first);
    assert!(rows[0].missing_owner && rows[0].verification_tasks.is_empty());
    assert_eq!(rows[1].method, Some(VerificationMethod::Test));
    assert_eq!(rows[1].verification_tasks, [Endpoint::Task(task)]);
    assert_eq!(reloaded.project_records.criteria.len(), 1);
    assert!(
        jacaplan_formats::mspdi::export(&reloaded)
            .unwrap_err()
            .to_string()
            .contains("requirement revisions")
    );
}

#[test]
fn prototype_build_keeps_partial_actuals_and_carries_the_original_issue() {
    use jacaplan_core::{
        WorkDuration,
        engineering::{
            Edit,
            builds::{
                BuildExecution, BuildPlan, EvidenceReview, MaterialDemand, Prerequisite,
                ReadinessState,
            },
            configurations::{ComponentKind, DraftEntry, DraftManifest, ReleaseApproval},
        },
        project_records::supplier_flow::{MaterialEvent, MaterialEventKind, SupplierFlow},
    };

    // Original synthetic prototype build, with independent PCB and enclosure lots.
    let day = |d| NaiveDate::from_ymd_opt(2026, 6, d).unwrap();
    let mut session = Session::new(Plan::new("Prototype pilot", day(8))).unwrap();
    let fixture = session
        .execute(Command::Add {
            after: None,
            name: "Fixture preparation".into(),
            duration: WorkDuration::DAY,
            predecessors: vec![],
        })
        .unwrap()
        .unwrap();
    let milestone = session
        .execute(Command::Add {
            after: Some(fixture),
            name: "EVT2 build".into(),
            duration: WorkDuration::ZERO,
            predecessors: vec![fixture],
        })
        .unwrap()
        .unwrap();
    let before_dates = session
        .schedule()
        .rows
        .iter()
        .map(|row| row.finish)
        .collect::<Vec<_>>();
    let manifest = DraftManifest {
        title: "Pilot configuration".into(),
        owner: "Build lead".into(),
        revision: "EVT2".into(),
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
    let configuration = *graph.configurations().keys().next().unwrap();
    let approval = ReleaseApproval {
        released: day(8),
        released_by: "Build lead".into(),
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
    let mut materials = std::collections::BTreeMap::new();
    for (title, accepted) in [("PCB sets", 12), ("Enclosure sets", 10)] {
        let flow = SupplierFlow {
            required: 20,
            ordered: 20,
            ordered_on: Some(day(8)),
            forecast_delivery: Some(day(18)),
            events: vec![
                MaterialEvent {
                    date: day(10),
                    lot: "Pilot lot".into(),
                    result: MaterialEventKind::Receipt {
                        quantity: accepted + 1,
                    },
                },
                MaterialEvent {
                    date: day(11),
                    lot: "Pilot lot".into(),
                    result: MaterialEventKind::Inspection {
                        accepted,
                        rejected: 1,
                        inspector: "Quality reviewer".into(),
                    },
                },
            ],
            ..Default::default()
        };
        session
            .execute(Command::SaveProjectRecord {
                id: None,
                record: Box::new(ProjectRecord {
                    title: title.into(),
                    owner: "Build lead".into(),
                    details: String::new(),
                    due: None,
                    tasks: Default::default(),
                    kind: ProjectRecordKind::Supplier(SupplierCommitment {
                        supplier: "Pilot fabricator".into(),
                        flow: Some(Box::new(flow)),
                        ..Default::default()
                    }),
                }),
            })
            .unwrap();
        let id = *session
            .plan()
            .project_records
            .entries
            .keys()
            .next_back()
            .unwrap();
        materials.insert(
            id,
            MaterialDemand {
                per_unit: 1,
                spares: 0,
                yield_percent: 100,
                reserved: accepted,
            },
        );
    }
    let mut plan = BuildPlan {
        title: "EVT2".into(),
        owner: "Build lead".into(),
        objective: "Verify assembly fit".into(),
        milestone,
        configuration,
        quantity: 20,
        minimum: 10,
        materials,
        prerequisites: [(
            "Fixture fit review".into(),
            Prerequisite::Evidence {
                task: Some(fixture),
                review: None,
            },
        )]
        .into(),
    };
    let save = |id, planned| {
        Command::Engineering(Edit::SaveBuild {
            id,
            planned: Box::new(planned),
        })
    };
    session.execute(save(None, plan.clone())).unwrap();
    let id = *session.plan().engineering.builds().keys().next().unwrap();
    let readiness = |session: &Session| {
        session
            .plan()
            .engineering
            .build_readiness(id, session.plan(), session.schedule())
            .unwrap()
    };
    assert_eq!(readiness(&session).now, ReadinessState::Unknown);
    assert!(readiness(&session).forecast_by.is_some());
    assert_eq!(readiness(&session).max_buildable, None);
    assert_eq!(readiness(&session).max_material_supported, Some(10));
    let result = |accepted| Prerequisite::Evidence {
        task: Some(fixture),
        review: Some(EvidenceReview {
            recorded: day(12),
            checked_by: "Assembly lead".into(),
            note: "Trial fit evidence".into(),
            accepted,
        }),
    };
    plan.prerequisites
        .insert("Fixture fit review".into(), result(false));
    session.execute(save(Some(id), plan.clone())).unwrap();
    assert_eq!(readiness(&session).now, ReadinessState::Blocked);
    plan.prerequisites
        .insert("Fixture fit review".into(), result(true));
    session.execute(save(Some(id), plan.clone())).unwrap();
    assert_eq!(readiness(&session).now, ReadinessState::Ready);
    assert_eq!(readiness(&session).max_buildable, Some(10));
    let mut next = plan.clone();
    next.title = "EVT3".into();
    let before = session.plan().clone();
    assert!(session.execute(save(None, next.clone())).is_err());
    assert_eq!(session.plan(), &before);
    for demand in next.materials.values_mut() {
        demand.reserved = 0;
    }
    session.execute(save(None, next)).unwrap();
    let next = *session
        .plan()
        .engineering
        .builds()
        .keys()
        .next_back()
        .unwrap();
    let execution = Command::Engineering(Edit::RecordBuild {
        id,
        execution: BuildExecution {
            recorded: day(12),
            recorded_by: "Build lead".into(),
            configuration,
            quantity: 10,
            reason: "Only ten accepted enclosure sets".into(),
        },
    });
    let before = session.plan().clone();
    session.execute(execution.clone()).unwrap();
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &before);
    session.execute(execution).unwrap();
    session
        .execute(Command::Engineering(Edit::ReportBuildIssue {
            build: id,
            reported: day(12),
            title: "Enclosure edge needs review".into(),
        }))
        .unwrap();
    let issue_id = *session
        .plan()
        .engineering
        .build_issues()
        .keys()
        .next()
        .unwrap();
    session
        .execute(Command::Engineering(Edit::CarryBuildIssue {
            id: issue_id,
            build: next,
        }))
        .unwrap();
    assert_eq!(
        session
            .schedule()
            .rows
            .iter()
            .map(|row| row.finish)
            .collect::<Vec<_>>(),
        before_dates
    );

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("prototype-pilot.jplan");
    save_native(&path, session.plan()).unwrap();
    let reloaded = open_native(&path).unwrap();
    let build = &reloaded.engineering.builds()[&id];
    assert_eq!(
        (
            build.planned.quantity,
            build.actual.as_ref().unwrap().quantity
        ),
        (20, 10)
    );
    assert_eq!(build.actual.as_ref().unwrap().configuration, configuration);
    let issue = &reloaded.engineering.build_issues()[&issue_id];
    assert_eq!((issue.build, issue.configuration), (id, configuration));
    assert!(issue.carried_to.contains(&next));
    assert!(
        jacaplan_formats::mspdi::export(&reloaded)
            .unwrap_err()
            .to_string()
            .contains("prototype builds")
    );
}

#[test]
fn partial_supplier_lot_reopens_with_inspection_history_and_undo() {
    use jacaplan_core::project_records::supplier_flow::{
        MaterialEvent, MaterialEventKind, SupplierFlow,
    };

    // The synthetic board delivery and inspection data are original to this test.
    let day = |d| NaiveDate::from_ymd_opt(2026, 6, d).unwrap();
    let mut session = Session::new(Plan::new("Board pilot", day(8))).unwrap();
    let mut flow = SupplierFlow {
        required: 20,
        ordered: 20,
        ordered_on: Some(day(8)),
        ..Default::default()
    };
    assert_eq!(flow.status(), "Ordered");
    assert_eq!(flow.availability().unwrap().accepted, 0);
    let save = |id, flow| Command::SaveProjectRecord {
        id,
        record: Box::new(ProjectRecord {
            title: "Control boards".into(),
            owner: "Build planner".into(),
            due: None,
            details: String::new(),
            tasks: Default::default(),
            kind: ProjectRecordKind::Supplier(SupplierCommitment {
                supplier: "Board fabrication".into(),
                flow: Some(Box::new(flow)),
                ..Default::default()
            }),
        }),
    };
    session.execute(save(None, flow.clone())).unwrap();
    let before = session.plan().clone();
    let id = *before.project_records.entries.keys().next().unwrap();
    flow.events.push(MaterialEvent {
        date: day(10),
        lot: "PCB-1".into(),
        result: MaterialEventKind::Receipt { quantity: 8 },
    });
    let inspection = |accepted, rejected| MaterialEvent {
        date: day(11),
        lot: "PCB-1".into(),
        result: MaterialEventKind::Inspection {
            accepted,
            rejected,
            inspector: "Test lead".into(),
        },
    };
    let mut invalid = flow.clone();
    invalid.events.push(inspection(8, 1));
    assert!(session.execute(save(Some(id), invalid)).is_err());
    assert_eq!(session.plan(), &before);
    flow.events.push(inspection(6, 1));
    session.execute(save(Some(id), flow.clone())).unwrap();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("partial-supplier-lot.jplan");
    save_native(&path, session.plan()).unwrap();
    let reloaded = open_native(&path).unwrap();
    let ProjectRecordKind::Supplier(delivery) = &reloaded.project_records.entries[&id].kind else {
        panic!("expected supplier")
    };
    assert_eq!(delivery.flow.as_deref(), Some(&flow));
    let quantity = delivery.flow.as_ref().unwrap().availability().unwrap();
    assert_eq!(
        (
            quantity.received,
            quantity.accepted,
            quantity.rejected,
            quantity.awaiting_inspection
        ),
        (8, 6, 1, 1)
    );
    assert!(
        jacaplan_formats::mspdi::export(&reloaded)
            .unwrap_err()
            .to_string()
            .contains("supplier lifecycle")
    );
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &before);
}

#[test]
fn released_prototype_configuration_preserves_pcb_mechanical_and_firmware_pins_on_reopen() {
    use jacaplan_core::engineering::{
        Artefact, Edit, ExternalReference,
        configurations::{
            ArtefactPin, ComponentKind, DraftEntry, DraftManifest, ReleaseApproval,
            RevisionAssurance,
        },
    };

    let mut session = Session::new(Plan::new(
        "Prototype build",
        NaiveDate::from_ymd_opt(2026, 6, 8).unwrap(),
    ))
    .unwrap();
    let digest = "ab".repeat(20);
    let mut entries = std::collections::BTreeMap::new();
    for (component, kind, source, revision, assurance) in [
        (
            "Power board",
            ComponentKind::Pcb,
            "Design archive",
            "Rev C",
            RevisionAssurance::VersionLabel,
        ),
        (
            "Enclosure",
            ComponentKind::Mechanical,
            "Mechanical archive",
            "Rev B",
            RevisionAssurance::VersionLabel,
        ),
        (
            "Controller",
            ComponentKind::Firmware,
            "Git",
            digest.as_str(),
            RevisionAssurance::ContentHash,
        ),
    ] {
        session
            .execute(Command::Engineering(Edit::SaveArtefact {
                id: None,
                artefact: Artefact {
                    title: component.into(),
                    archived: false,
                    reference: ExternalReference {
                        source: source.into(),
                        object: component.into(),
                        url: "https://example.invalid/archive".into(),
                        revision: Some(revision.into()),
                        observation: None,
                    },
                },
            }))
            .unwrap();
        let artefact = *session
            .plan()
            .engineering
            .artefacts()
            .keys()
            .next_back()
            .unwrap();
        entries.insert(
            component.into(),
            DraftEntry {
                kind,
                required: true,
                pin: Some(ArtefactPin {
                    artefact,
                    assurance,
                }),
            },
        );
    }
    let manifest = DraftManifest {
        title: "Prototype configuration".into(),
        owner: "Build lead".into(),
        revision: "EVT2".into(),
        entries,
    };
    session
        .execute(Command::Engineering(Edit::SaveConfiguration {
            id: None,
            manifest: manifest.clone(),
        }))
        .unwrap();
    let id = *session
        .plan()
        .engineering
        .configurations()
        .keys()
        .next()
        .unwrap();
    let approval = ReleaseApproval {
        released: session.plan().start,
        released_by: "Build lead".into(),
        reviewed: manifest,
        reviewed_entries: session
            .plan()
            .engineering
            .configuration_entries(id)
            .unwrap(),
        exceptions: Default::default(),
    };
    session
        .execute(Command::Engineering(Edit::ReleaseConfiguration {
            id,
            approval,
        }))
        .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("evt2-configuration.jplan");
    save_native(&path, session.plan()).unwrap();
    let reopened = open_native(&path).unwrap();
    assert_eq!(reopened.engineering, session.plan().engineering);
    assert_eq!(
        reopened.engineering.configuration_entries(id).unwrap()["Controller"]
            .source
            .as_ref()
            .unwrap()
            .reference
            .revision
            .as_deref(),
        Some(digest.as_str())
    );
    assert!(
        jacaplan_formats::mspdi::export(&reopened)
            .unwrap_err()
            .to_string()
            .contains("cannot store prototype configurations")
    );
}

#[test]
fn stage_gate_history_round_trips_alongside_project_closeout_criteria() {
    use chrono::{TimeZone, Utc};
    use jacaplan_core::{
        WorkDuration,
        engineering::{
            Edit,
            gates::{
                Criterion, CriterionId, CriterionPhase, DecisionResult, EvidenceState, FollowUp,
                GateDecision, GateDefinition, ReviewState,
            },
        },
    };

    let start = NaiveDate::from_ymd_opt(2026, 6, 8).unwrap();
    let mut session = Session::new(Plan::new("Review the prototype", start)).unwrap();
    session
        .execute(Command::SaveAcceptanceCriteria(vec![AcceptanceCriterion {
            title: "Final project handoff".into(),
            tasks: Default::default(),
            evidence: Vec::new(),
            outcome: AcceptanceOutcome::Pending,
        }]))
        .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("prototype-reviews.jplan");
    save_native(&path, session.plan()).unwrap();
    let initial_plan = open_native(&path).unwrap();
    assert!(initial_plan.engineering.gates().is_empty());
    let mut session = Session::new(initial_plan).unwrap();
    for title in ["Schematic freeze", "PCB release", "EVT exit"] {
        let milestone = session
            .execute(Command::Add {
                after: None,
                name: title.into(),
                duration: WorkDuration::ZERO,
                predecessors: Vec::new(),
            })
            .unwrap()
            .unwrap();
        let definition = GateDefinition {
            title: title.into(),
            milestone,
            reviewer: "Hardware lead".into(),
            stage: None,
            outcome: None,
            release: None,
            criteria: [(
                CriterionId(1),
                Criterion {
                    title: "Review prototype evidence".into(),
                    owner: "Test lead".into(),
                    phase: CriterionPhase::Exit,
                    mandatory: true,
                    state: EvidenceState::Unknown,
                    evidence: Vec::new(),
                },
            )]
            .into(),
        };
        session
            .execute(Command::Engineering(Edit::SaveGate {
                id: None,
                definition,
            }))
            .unwrap();
    }
    let (id, gate) = session
        .plan()
        .engineering
        .gates()
        .iter()
        .find(|(_, gate)| gate.definition.title == "PCB release")
        .unwrap();
    let hold = GateDecision {
        recorded: Utc.with_ymd_and_hms(2026, 6, 8, 9, 0, 0).unwrap(),
        decided_by: "Hardware lead".into(),
        rationale: "The enclosure report is missing".into(),
        reviewed: gate.definition.clone(),
        result: DecisionResult::Hold {
            follow_up: FollowUp {
                description: "Request the enclosure report".into(),
                tasks: Default::default(),
            },
        },
    };
    session
        .execute(Command::Engineering(Edit::RecordGateDecision {
            id: *id,
            decision: hold,
        }))
        .unwrap();
    save_native(&path, session.plan()).unwrap();
    let reopened = open_native(&path).unwrap();
    assert_eq!(reopened, *session.plan());
    assert_eq!(
        reopened.project_records.criteria[0].title,
        "Final project handoff"
    );
    assert_eq!(
        reopened
            .engineering
            .gates()
            .values()
            .filter(|gate| gate.review_state() == ReviewState::Hold)
            .count(),
        1
    );
    assert!(
        jacaplan_formats::mspdi::export(&reopened)
            .unwrap_err()
            .to_string()
            .contains("cannot store stage gates")
    );
}

#[test]
fn outcome_and_release_links_survive_a_native_reopen() {
    use jacaplan_core::{
        backlog::{Details, Edit as BacklogEdit},
        engineering::{
            Edit, Endpoint, Relationship, RelationshipKind,
            outcomes::{Outcome, ReleaseTarget},
        },
    };

    let mut session = Session::new(Plan::new(
        "Prototype release",
        NaiveDate::from_ymd_opt(2026, 6, 8).unwrap(),
    ))
    .unwrap();
    session
        .execute(Command::Backlog(BacklogEdit::Add {
            details: Details {
                title: "Investigate enclosure clearance".into(),
                ..Default::default()
            },
            block: None,
        }))
        .unwrap();
    let item = session.plan().backlog.items()[0].id;
    session
        .execute(Command::Engineering(Edit::SaveOutcome {
            id: None,
            outcome: Outcome {
                title: "Establish fit".into(),
                learning_objective: "Find the contact point".into(),
                completion_criteria: "Record the trial assembly measurements".into(),
            },
        }))
        .unwrap();
    session
        .execute(Command::Engineering(Edit::SaveRelease {
            id: None,
            release: ReleaseTarget {
                title: "EVT2".into(),
                phase: Some("Engineering validation".into()),
            },
        }))
        .unwrap();
    let outcome = *session.plan().engineering.outcomes().keys().next().unwrap();
    let release = *session.plan().engineering.releases().keys().next().unwrap();
    for relationship in [
        Relationship {
            from: Endpoint::Backlog(item),
            kind: RelationshipKind::ContributesTo,
            to: Endpoint::Outcome(outcome),
        },
        Relationship {
            from: Endpoint::Outcome(outcome),
            kind: RelationshipKind::RequiredFor,
            to: Endpoint::Release(release),
        },
    ] {
        session
            .execute(Command::Engineering(Edit::AddRelationship(relationship)))
            .unwrap();
    }

    let directory = tempfile::tempdir().unwrap();
    let filename = directory.path().join("prototype-release.jplan");
    save_native(&filename, session.plan()).unwrap();
    let reopened = open_native(&filename).unwrap();
    assert_eq!(reopened, *session.plan());
    let readiness = reopened
        .engineering
        .readiness(&reopened, Endpoint::Release(release))
        .unwrap();
    assert_eq!(readiness.work[0].item, item);
    assert!(readiness.work[0].block.is_none());
    assert!(reopened.tasks.is_empty());
}

#[test]
fn engineering_relationships_round_trip_natively_and_block_lossy_xml_export() {
    use jacaplan_core::engineering::{
        Artefact, ArtefactId, Edit, Endpoint, ExternalReference, Relationship, RelationshipKind,
    };

    let initial_plan =
        jacaplan_formats::parse_native(include_bytes!("../../../examples/parallel-tracks.jplan"))
            .unwrap();
    assert!(initial_plan.engineering.is_default());
    let task = initial_plan.tasks.first().unwrap().id;
    let mut session = Session::new(initial_plan).unwrap();
    let date = session.plan().start;
    session.execute(Command::CaptureBaseline(date)).unwrap();
    let baseline = session.plan().baseline.clone();
    session
        .execute(Command::Engineering(Edit::SaveArtefact {
            id: None,
            artefact: Artefact {
                title: "Prototype control board".into(),
                reference: ExternalReference {
                    source: "Design archive".into(),
                    object: "control-board".into(),
                    url: "https://example.invalid/archive/control-board".into(),
                    revision: Some("C".into()),
                    observation: None,
                },
                archived: false,
            },
        }))
        .unwrap();
    let edge = Relationship {
        from: Endpoint::Task(task),
        kind: RelationshipKind::Produces,
        to: Endpoint::Artefact(ArtefactId(1)),
    };
    session
        .execute(Command::Engineering(Edit::AddRelationship(edge)))
        .unwrap();

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("prototype.jplan");
    save_native(&path, session.plan()).unwrap();
    let reopened = open_native(&path).unwrap();
    assert_eq!(reopened, *session.plan());
    assert_eq!(reopened.baseline, baseline);
    let error = jacaplan_formats::mspdi::export(&reopened).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Save the plan as a native .jplan file")
    );

    let engineering = reopened.engineering.clone();
    let mut session = Session::new(reopened).unwrap();
    session
        .execute(Command::SaveScenario {
            index: None,
            proposal: jacaplan_core::scenarios::Proposal {
                name: "Inspect the build with leveling".into(),
                assumptions: String::new(),
                edits: vec![jacaplan_core::scenarios::Edit::Level {
                    options: Default::default(),
                }],
            },
        })
        .unwrap();
    save_native(&path, session.plan()).unwrap();
    let reopened = open_native(&path).unwrap();
    assert_eq!(reopened.engineering, engineering);
    assert_eq!(reopened.scenarios, session.plan().scenarios);
}

#[test]
fn saved_scenario_comparison_remains_inspectable_after_a_native_reopen() {
    use jacaplan_core::{
        LevelOptions, WorkDuration,
        scenarios::{Edit, Proposal, Revision},
    };

    let initial_plan =
        jacaplan_formats::parse_native(include_bytes!("../../../examples/parallel-tracks.jplan"))
            .unwrap();
    assert!(initial_plan.scenarios.is_empty());
    let mut session = Session::new(initial_plan).unwrap();
    let task = session
        .plan()
        .tasks
        .iter()
        .enumerate()
        .find(|(index, task)| !session.plan().is_summary(*index) && !task.duration.is_zero())
        .unwrap()
        .1
        .id;
    let baseline = session.plan().baseline.clone();
    for (name, edit) in [
        (
            "Level within slack",
            Edit::Level {
                options: LevelOptions {
                    within_slack: true,
                    ..Default::default()
                },
            },
        ),
        (
            "Level without slack limit",
            Edit::Level {
                options: LevelOptions::default(),
            },
        ),
        (
            "Expedite the enclosure",
            Edit::Duration {
                task,
                duration: "1d".parse().unwrap(),
            },
        ),
    ] {
        session
            .execute(Command::SaveScenario {
                index: None,
                proposal: Proposal {
                    name: name.into(),
                    assumptions: "Original synthetic prototype alternatives".into(),
                    edits: vec![edit],
                },
            })
            .unwrap();
    }
    session
        .execute(Command::Add {
            after: None,
            name: "Review a new build milestone".into(),
            duration: WorkDuration::ZERO,
            predecessors: vec![],
        })
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("prototype-recovery.jplan");
    save_native(&path, session.plan()).unwrap();
    let reopened = open_native(&path).unwrap();
    let revision = Revision::of(&reopened).unwrap();
    assert_eq!(reopened.scenarios, session.plan().scenarios);
    assert!(
        reopened
            .scenarios
            .iter()
            .all(|scenario| !scenario.is_current(&revision))
    );
    assert_eq!(reopened.baseline, baseline);
    assert!(
        jacaplan_formats::mspdi::export(&reopened)
            .unwrap_err()
            .to_string()
            .contains("recovery scenarios")
    );
}

#[test]
fn supplier_and_closeout_history_round_trip_without_rewriting_the_schedule() {
    let date = |day| NaiveDate::from_ymd_opt(2026, 1, day).unwrap();
    let mut session = Session::new(Plan::new("Kestrel", date(5))).unwrap();
    let gate = session
        .execute(Command::Add {
            after: None,
            name: "Pilot accepted".into(),
            duration: "0d".parse().unwrap(),
            predecessors: Vec::new(),
        })
        .unwrap()
        .unwrap();
    let deadline = date(6).and_hms_opt(17, 0, 0);
    session
        .execute(Command::SetTaskRules {
            id: gate,
            constraint: Some(DateConstraint {
                kind: ConstraintKind::StartNoEarlier,
                at: date(7).and_hms_opt(8, 0, 0).unwrap(),
            }),
            deadline,
        })
        .unwrap();
    session.execute(Command::CaptureBaseline(date(5))).unwrap();
    let before = session.plan().clone();

    let record = |kind| {
        Box::new(ProjectRecord {
            title: "Resolve the drive module delivery".into(),
            owner: "Integration lead".into(),
            due: Some(date(8)),
            details: String::new(),
            tasks: [gate].into(),
            kind,
        })
    };
    assert!(
        session
            .execute(Command::SaveProjectRecord {
                id: None,
                record: record(ProjectRecordKind::Change {
                    impact: None,
                    status: ChangeStatus::Approved,
                    decision: None
                }),
            })
            .is_err()
    );
    let supplier = |received, accepted: bool| {
        ProjectRecordKind::Supplier(SupplierCommitment {
            schedule_task: None,
            flow: None,
            supplier: "Motion team".into(),
            reference: "DM-100".into(),
            promises: vec![
                DeliveryPromise {
                    recorded: date(5),
                    promised: date(7),
                },
                DeliveryPromise {
                    recorded: date(6),
                    promised: date(8),
                },
            ],
            received,
            acceptance: accepted.then(|| DeliveryAcceptance {
                date: date(8),
                accepted_by: "Integration lead".into(),
            }),
        })
    };
    session
        .execute(Command::SaveProjectRecord {
            id: None,
            record: record(supplier(None, false)),
        })
        .unwrap();
    let id = ProjectRecordId(1);
    assert_eq!(
        session.plan().project_records.entries[&id].kind.status(),
        "Promised"
    );
    assert!(
        session
            .execute(Command::SaveProjectRecord {
                id: Some(id),
                record: record(supplier(None, true))
            })
            .is_err()
    );
    session
        .execute(Command::SaveProjectRecord {
            id: Some(id),
            record: record(supplier(Some(date(8)), false)),
        })
        .unwrap();
    assert_eq!(
        session.plan().project_records.entries[&id].kind.status(),
        "Received"
    );
    session
        .execute(Command::SaveProjectRecord {
            id: Some(id),
            record: record(supplier(Some(date(8)), true)),
        })
        .unwrap();

    let closure = ProjectClosure {
        closed_on: date(9),
        approvers: vec!["Pilot owner".into(), "Verification lead".into()],
        exceptions: vec![AcceptedException {
            description: "Original deadline missed".into(),
            approved_by: "Pilot owner".into(),
            tasks: [gate].into(),
        }],
        dispositions: closeout_items(session.plan(), session.schedule())
            .into_iter()
            .map(|(category, items)| {
                (
                    category,
                    CloseoutDisposition {
                        owner: "Pilot owner".into(),
                        rationale: "Complete the archived schedule in the handover.".into(),
                        items,
                    },
                )
            })
            .collect(),
    };
    let mut criterion = AcceptanceCriterion {
        title: "Stop and fault checks".into(),
        tasks: [gate].into(),
        evidence: vec![AcceptanceEvidence {
            label: "Check log".into(),
            location: "evidence/checks.pdf".into(),
        }],
        outcome: AcceptanceOutcome::Pending,
    };
    session
        .execute(Command::SaveAcceptanceCriteria(vec![criterion.clone()]))
        .unwrap();
    let close = Command::SetProjectClosure(Some(closure.clone()));
    assert!(session.execute(close.clone()).is_err());
    assert!(session.plan().project_records.closure.is_none());
    criterion.outcome = AcceptanceOutcome::Accepted;
    session
        .execute(Command::SaveAcceptanceCriteria(vec![criterion]))
        .unwrap();
    assert!(
        session
            .preview(Command::SetProjectClosure(Some(ProjectClosure {
                dispositions: Default::default(),
                ..closure.clone()
            })))
            .is_err()
    );
    let (preview, timing) = session.preview(close.clone()).unwrap();
    assert_eq!(preview.project_records.closure.as_ref(), Some(&closure));
    assert_eq!(timing.finish, session.schedule().finish);
    assert!(timing.rows[0].deadline_missed);
    session.execute(close).unwrap();
    let mut unchanged = session.plan().clone();
    unchanged.project_records = Default::default();
    assert_eq!(unchanged, before);

    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("closed.jplan");
    save_native(&file, session.plan()).unwrap();
    let loaded = open_native(&file).unwrap();
    assert_eq!(loaded, *session.plan());
    assert_eq!(
        loaded.project_records.entries[&id].kind.status(),
        "Accepted"
    );
    assert_eq!(loaded.deadline(gate), deadline);
    session.execute(Command::Undo).unwrap();
    assert!(session.plan().project_records.closure.is_none());
}
