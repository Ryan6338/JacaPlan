use chrono::{NaiveDate, TimeZone};

use crate::{
    Command, Plan, Session, TaskProgressEdit, WorkDuration,
    engineering::Edit,
    server_api::ProjectAccess,
    shared_workspace::{MergeError, merge_plans},
};

use super::*;

#[test]
fn pcb_release_stays_held_until_an_attributed_exception_and_reopens_for_changed_evidence() {
    let (mut session, id, milestone) = pcb_release();
    session
        .execute(Command::SetTaskProgress {
            id: milestone,
            edit: TaskProgressEdit::FinishAndClearForecast(None),
        })
        .unwrap();
    let finished_schedule = session.schedule().clone();
    let project_closeout = session.plan().project_records.clone();
    assert_eq!(
        gate(&session, id).review_state(),
        ReviewState::AwaitingCriteria
    );
    let blocker = gate(&session, id).blockers().next().unwrap().1;
    assert_eq!(blocker.owner, "EMC lead");
    assert_eq!(blocker.state, EvidenceState::Unknown);

    let before = session.plan().clone();
    let premature = decision(gate(&session, id), DecisionResult::Proceed, 0);
    assert!(
        session
            .execute(Command::Engineering(Edit::RecordGateDecision {
                id,
                decision: premature
            }))
            .is_err()
    );
    assert_eq!(session.plan(), &before);

    let hold = decision(
        gate(&session, id),
        DecisionResult::Hold {
            follow_up: FollowUp {
                description: "Obtain review evidence for the production enclosure".into(),
                tasks: BTreeSet::new(),
            },
        },
        0,
    );
    session
        .execute(Command::Engineering(Edit::RecordGateDecision {
            id,
            decision: hold.clone(),
        }))
        .unwrap();
    assert_eq!(gate(&session, id).review_state(), ReviewState::Hold);

    let exception = AcceptedException {
        approved_by: "Hardware lead".into(),
        description:
            "Release one prototype panel for the bench build pending the enclosure review.".into(),
        tasks: BTreeSet::new(),
    };
    let release = decision(
        gate(&session, id),
        DecisionResult::ProceedWithExceptions {
            exceptions: [(CriterionId(1), exception)].into(),
        },
        1,
    );
    session
        .execute(Command::Engineering(Edit::RecordGateDecision {
            id,
            decision: release.clone(),
        }))
        .unwrap();
    assert_eq!(
        gate(&session, id).review_state(),
        ReviewState::ProceedWithExceptions
    );
    assert!(gate(&session, id).blockers().next().is_none());

    let mut definition = gate(&session, id).definition.clone();
    let criterion = definition.criteria.get_mut(&CriterionId(1)).unwrap();
    criterion.state = EvidenceState::Satisfied;
    criterion.evidence.push(AcceptanceEvidence {
        label: "Prototype EMC review".into(),
        location: "evidence/emc-review.pdf".into(),
    });
    session
        .execute(Command::Engineering(Edit::SaveGate {
            id: Some(id),
            definition,
        }))
        .unwrap();
    assert_eq!(
        gate(&session, id).review_state(),
        ReviewState::ReviewRequired
    );
    assert_eq!(gate(&session, id).decisions, [hold, release.clone()]);
    assert!(
        session
            .execute(Command::Engineering(Edit::RecordGateDecision {
                id,
                decision: release
            }))
            .is_err()
    );
    assert_eq!(session.schedule(), &finished_schedule);
    assert_eq!(session.plan().project_records, project_closeout);

    let proceed = decision(gate(&session, id), DecisionResult::Proceed, 2);
    session
        .execute(Command::Engineering(Edit::RecordGateDecision {
            id,
            decision: proceed,
        }))
        .unwrap();
    assert_eq!(gate(&session, id).review_state(), ReviewState::Proceed);
    session.execute(Command::Undo).unwrap();
    assert_eq!(
        gate(&session, id).review_state(),
        ReviewState::ReviewRequired
    );
    session.execute(Command::Redo).unwrap();
    assert_eq!(gate(&session, id).review_state(), ReviewState::Proceed);
}

#[test]
fn shared_save_cannot_rewrite_a_recorded_hold() {
    let (mut session, id, _) = pcb_release();
    let hold = decision(
        gate(&session, id),
        DecisionResult::Hold {
            follow_up: FollowUp {
                description: "Request a review from the EMC lead".into(),
                tasks: BTreeSet::new(),
            },
        },
        0,
    );
    session
        .execute(Command::Engineering(Edit::RecordGateDecision {
            id,
            decision: hold,
        }))
        .unwrap();
    let recorded = session.plan().clone();
    session.execute(Command::Undo).unwrap();
    assert_eq!(
        merge_plans(ProjectAccess::OWNER, &recorded, session.plan(), &recorded),
        Err(MergeError::Invalid)
    );
}

fn pcb_release() -> (Session, GateId, TaskId) {
    // Original synthetic enclosure release fixture for the stage-gate regressions.
    let date = NaiveDate::from_ymd_opt(2026, 6, 8).unwrap();
    let mut session = Session::new(Plan::new("Prototype PCB", date)).unwrap();
    let milestone = session
        .execute(Command::Add {
            after: None,
            name: "Release PCB to fabrication".into(),
            duration: WorkDuration::ZERO,
            predecessors: Vec::new(),
        })
        .unwrap()
        .unwrap();
    session
        .execute(Command::Engineering(Edit::SaveGate {
            id: None,
            definition: GateDefinition {
                title: "PCB release review".into(),
                milestone,
                reviewer: "Hardware lead".into(),
                stage: Some("Prototype release".into()),
                outcome: None,
                release: None,
                criteria: [(
                    CriterionId(1),
                    Criterion {
                        title: "Review EMC enclosure evidence".into(),
                        owner: "EMC lead".into(),
                        phase: CriterionPhase::Exit,
                        mandatory: true,
                        state: EvidenceState::Unknown,
                        evidence: Vec::new(),
                    },
                )]
                .into(),
            },
        }))
        .unwrap();
    let id = *session.plan().engineering.gates().keys().next().unwrap();
    (session, id, milestone)
}

fn gate(session: &Session, id: GateId) -> &StageGate {
    &session.plan().engineering.gates()[&id]
}

fn decision(gate: &StageGate, result: DecisionResult, minute: u32) -> GateDecision {
    GateDecision {
        recorded: Utc.with_ymd_and_hms(2026, 6, 8, 9, minute, 0).unwrap(),
        decided_by: "Hardware lead".into(),
        rationale: "Prototype fabrication review".into(),
        result,
        reviewed: gate.definition.clone(),
    }
}
