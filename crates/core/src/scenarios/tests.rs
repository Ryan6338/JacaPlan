use super::*;
use crate::{
    TaskProgressEdit, WorkDuration,
    project_records::{ProjectRecord, SupplierCommitment},
};

#[test]
fn supplier_scenario_is_deterministic_and_applies_as_one_undoable_change() {
    let (mut session, delivery, handoff, inspection) = prototype_plan();
    let live = session.plan().clone();
    let schedule = session.schedule().clone();
    let proposal = delayed_delivery(delivery);
    let compared = Scenario::preview(proposal.clone(), &session).unwrap();
    assert_eq!(
        Scenario::preview(proposal.clone(), &session).unwrap(),
        compared
    );
    assert!(compared.comparison.finish.after > compared.comparison.finish.before);
    assert!(compared.comparison.milestones.iter().any(|row| {
        row.task == handoff
            && row.timing.after.finish > row.timing.before.finish
            && row.timing.after.deadline_margin_minutes < row.timing.before.deadline_margin_minutes
    }));
    assert_eq!(session.plan(), &live);

    session
        .execute(Command::SaveScenario {
            index: None,
            proposal,
        })
        .unwrap();
    assert_eq!(session.plan().project_records, live.project_records);
    assert_eq!(session.schedule(), &schedule);
    let saved = session.plan().clone();
    let (candidate, _) = session.preview(Command::ApplyScenario(0)).unwrap();
    assert_ne!(candidate.project_records, live.project_records);
    assert_eq!(session.plan(), &saved);
    session.execute(Command::ApplyScenario(0)).unwrap();
    assert_eq!(session.plan(), &candidate);
    assert_eq!(session.plan().baseline, live.baseline);
    assert_eq!(
        session.plan().resources.tasks[&inspection],
        live.resources.tasks[&inspection]
    );
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &saved);
    assert_eq!(session.schedule(), &schedule);
}

#[test]
fn stale_scenario_retains_its_comparison_and_cannot_overwrite_a_live_edit() {
    let (mut session, delivery, _, _) = prototype_plan();
    let proposal = delayed_delivery(delivery);
    session
        .execute(Command::SaveScenario {
            index: None,
            proposal: proposal.clone(),
        })
        .unwrap();
    let original = session.plan().scenarios[0].clone();
    let additional = add_task(
        &mut session,
        "Prepare the next prototype",
        WorkDuration::DAY,
        vec![],
    );

    let saved = session.plan().clone();
    let revision = session.revision();
    let error = session.execute(Command::ApplyScenario(0)).unwrap_err();
    assert!(error.to_string().contains("Re-preview"));
    assert_eq!(session.revision(), revision);
    assert_eq!(session.plan(), &saved);
    assert_eq!(session.plan().scenarios[0], original);

    session
        .execute(Command::SaveScenario {
            index: Some(0),
            proposal,
        })
        .unwrap();
    assert!(session.plan().scenarios[0].is_current(&Revision::of(session.plan()).unwrap()));
    session.execute(Command::ApplyScenario(0)).unwrap();
    assert!(session.plan().index(additional).is_some());
}

#[test]
fn invalid_edit_never_leaves_half_a_recovery_preview_in_the_live_plan() {
    let (mut session, delivery, _, _) = prototype_plan();
    let mut proposal = delayed_delivery(delivery);
    proposal.edits.push(Edit::Duration {
        task: TaskId(u32::MAX),
        duration: "2d".parse().unwrap(),
    });
    let saved = session.plan().clone();
    assert!(
        session
            .execute(Command::SaveScenario {
                index: None,
                proposal
            })
            .is_err()
    );
    assert_eq!(session.plan(), &saved);
}

fn prototype_plan() -> (Session, TaskId, TaskId, TaskId) {
    // Original synthetic PCB procurement schedule for the recovery scenarios.
    let mut session = Session::new(Plan::new("PCB prototype", day(5))).unwrap();
    let inspection = add_task(
        &mut session,
        "Inspect reference board",
        WorkDuration::DAY,
        vec![],
    );
    let delivery = add_task(
        &mut session,
        "Receive prototype boards",
        WorkDuration::DAY,
        vec![],
    );
    let handoff = add_task(
        &mut session,
        "Release to build",
        WorkDuration::ZERO,
        vec![delivery],
    );
    session
        .execute(Command::SetTaskProgress {
            id: inspection,
            edit: TaskProgressEdit::FinishAndClearForecast(None),
        })
        .unwrap();
    session
        .execute(Command::SetTaskRules {
            id: handoff,
            constraint: None,
            deadline: day(8).and_hms_opt(17, 0, 0),
        })
        .unwrap();
    session.execute(Command::CaptureBaseline(day(5))).unwrap();
    session
        .execute(Command::SaveProjectRecord {
            id: None,
            record: Box::new(ProjectRecord {
                title: "Order prototype boards".into(),
                owner: "Build team".into(),
                due: None,
                details: String::new(),
                tasks: [delivery].into(),
                kind: ProjectRecordKind::Supplier(SupplierCommitment {
                    supplier: "Prototype fabrication shop".into(),
                    promises: vec![DeliveryPromise {
                        recorded: day(5),
                        promised: day(5),
                    }],
                    schedule_task: Some(delivery),
                    ..Default::default()
                }),
            }),
        })
        .unwrap();
    (session, delivery, handoff, inspection)
}

fn delayed_delivery(task: TaskId) -> Proposal {
    Proposal {
        name: "Wait for the next PCB batch".into(),
        assumptions: "Fabrication resumes after the next panel slot.".into(),
        edits: vec![Edit::SupplierPromise {
            record: ProjectRecordId(1),
            task,
            recorded: day(6),
            promised: day(9),
        }],
    }
}

fn day(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 1, day).unwrap()
}

fn add_task(
    session: &mut Session,
    name: &str,
    duration: WorkDuration,
    predecessors: Vec<TaskId>,
) -> TaskId {
    session
        .execute(Command::Add {
            after: None,
            name: name.into(),
            duration,
            predecessors,
        })
        .unwrap()
        .unwrap()
}
