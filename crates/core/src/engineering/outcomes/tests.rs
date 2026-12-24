use chrono::{NaiveDate, NaiveDateTime};

use crate::{
    Command, Plan, Schedule, TaskProgressEdit,
    backlog::{Details, Edit as BacklogEdit},
};

use super::*;

#[test]
fn carryover_keeps_release_links_and_counts_the_same_work_once() {
    let (mut session, release, outcome) = prototype();
    let first = add_block(&mut session, "Initial investigation", None);
    let next_start = session.schedule().rows[session.plan().index(first).unwrap()]
        .finish
        .date
        .succ_opt()
        .unwrap()
        .and_hms_opt(8, 0, 0)
        .unwrap();
    let second = add_block(&mut session, "Follow-up investigation", Some(next_start));
    let item = add_item(
        &mut session,
        Some(first),
        "Check enclosure fit",
        Some(WorkDuration::DAY),
    );
    let unplanned = add_item(&mut session, None, "Investigate cable routing", None);
    let before = session.schedule().clone();
    link(
        &mut session,
        Endpoint::Backlog(item),
        RelationshipKind::ContributesTo,
        Endpoint::Outcome(outcome),
    );
    link(
        &mut session,
        Endpoint::Backlog(item),
        RelationshipKind::RequiredFor,
        Endpoint::Release(release),
    );
    link(
        &mut session,
        Endpoint::Backlog(unplanned),
        RelationshipKind::ContributesTo,
        Endpoint::Outcome(outcome),
    );
    assert_eq!(session.schedule(), &before);

    session
        .execute(Command::Backlog(BacklogEdit::CarryOver {
            items: [item].into(),
            from: first,
            to: Some(second),
        }))
        .unwrap();
    let plan = session.plan();
    let result = plan
        .engineering
        .readiness(plan, Endpoint::Release(release))
        .unwrap();
    assert_eq!(
        result.work.iter().map(|work| work.item).collect::<Vec<_>>(),
        [item, unplanned]
    );
    let carried = &result.work[0];
    assert_eq!(carried.block, Some(second));
    assert_eq!(
        carried.carryovers,
        plan.backlog.item(item).unwrap().history.len()
    );
    assert!(carried.carryovers > 0);
    assert!(result.work[1].block.is_none() && result.work[1].remaining.is_none());
    assert_eq!(result.all_work_complete(), Some(false));
    assert_eq!(session.schedule(), &before);
    let target = plan
        .backlog
        .capacity(plan, session.schedule(), second)
        .unwrap();
    let original = plan
        .backlog
        .capacity(plan, session.schedule(), first)
        .unwrap();
    assert_eq!(
        target.total.demand_minutes,
        carried.remaining.unwrap().minutes()
    );
    assert!(original.total.demand_minutes < target.total.demand_minutes);

    for id in [item, unplanned] {
        let mut details = session.plan().backlog.item(id).unwrap().details.clone();
        details.status = Status::Done;
        details.remaining = Some(WorkDuration::ZERO);
        session
            .execute(Command::Backlog(BacklogEdit::Update { id, details }))
            .unwrap();
    }
    let ready = session
        .plan()
        .engineering
        .readiness(session.plan(), Endpoint::Release(release))
        .unwrap();
    assert_eq!(ready.all_work_complete(), Some(true));
    assert!(session.plan().project_records.closure.is_none());
}

#[test]
fn scheduling_anchor_is_previewable_and_never_copies_effort_or_actuals() {
    let (mut session, _, _) = prototype();
    let task = session
        .execute(Command::Add {
            after: None,
            name: "Inspect reference enclosure".into(),
            duration: WorkDuration::DAY,
            predecessors: Vec::new(),
        })
        .unwrap()
        .unwrap();
    session
        .execute(Command::SetTaskProgress {
            id: task,
            edit: TaskProgressEdit::FinishAndClearForecast(None),
        })
        .unwrap();
    let item = add_item(
        &mut session,
        None,
        "Prepare the physical handoff",
        Some(WorkDuration::DAY),
    );

    let original = session.plan().clone();
    let uncommitted = schedule_deliverable(
        &session,
        item,
        Deliverable::New {
            title: "Release prototype drawing".into(),
            duration: "0d".parse().unwrap(),
        },
    )
    .unwrap();
    let (candidate, schedule) = session.preview(uncommitted.clone()).unwrap();
    assert_eq!(session.plan(), &original);
    assert!(candidate.tasks.len() > original.tasks.len());
    assert_eq!(candidate.backlog, original.backlog);
    assert_eq!(candidate.resources.tasks, original.resources.tasks);
    assert_eq!(
        schedule.resources.actual_cost,
        session.schedule().resources.actual_cost
    );

    session.execute(uncommitted.clone()).unwrap();
    assert_eq!(session.plan(), &candidate);
    let rejected = session.execute(uncommitted).unwrap_err();
    assert!(
        rejected
            .to_string()
            .contains("Preview the scheduling anchor again")
    );
    assert_eq!(session.plan(), &candidate);
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &original);
    let link = schedule_deliverable(&session, item, Deliverable::Existing(task)).unwrap();
    session.execute(link).unwrap();
    assert_eq!(session.schedule(), &Schedule::calculate(&original).unwrap());
    assert_eq!(session.plan().backlog, original.backlog);
}

fn prototype() -> (Session, ReleaseId, OutcomeId) {
    // Original synthetic release and investigation for the prototype workflow regressions.
    let date = NaiveDate::from_ymd_opt(2026, 6, 8).unwrap();
    let mut session = Session::new(Plan::new("Enclosure prototype", date)).unwrap();
    session
        .execute(Command::Engineering(Edit::SaveRelease {
            id: None,
            release: ReleaseTarget {
                title: "EVT2".into(),
                phase: Some("Engineering validation".into()),
            },
        }))
        .unwrap();
    session
        .execute(Command::Engineering(Edit::SaveOutcome {
            id: None,
            outcome: Outcome {
                title: "Establish enclosure clearance".into(),
                learning_objective: "Identify the limiting tolerance".into(),
                completion_criteria: "Record a fit check on the representative assembly".into(),
            },
        }))
        .unwrap();
    let release = *session.plan().engineering.releases().keys().next().unwrap();
    let outcome = *session.plan().engineering.outcomes().keys().next().unwrap();
    link(
        &mut session,
        Endpoint::Outcome(outcome),
        RelationshipKind::RequiredFor,
        Endpoint::Release(release),
    );
    (session, release, outcome)
}

fn add_block(session: &mut Session, title: &str, start: Option<NaiveDateTime>) -> TaskId {
    session
        .execute(Command::AddTimeBlock {
            after: None,
            name: title.into(),
            duration: "2w".parse().unwrap(),
            predecessors: Vec::new(),
            start,
        })
        .unwrap()
        .unwrap()
}

fn add_item(
    session: &mut Session,
    block: Option<TaskId>,
    title: &str,
    remaining: Option<WorkDuration>,
) -> ItemId {
    session
        .execute(Command::Backlog(BacklogEdit::Add {
            block,
            details: Details {
                title: title.into(),
                remaining,
                ..Default::default()
            },
        }))
        .unwrap();
    session.plan().backlog.items().last().unwrap().id
}

fn link(session: &mut Session, from: Endpoint, kind: RelationshipKind, to: Endpoint) {
    session
        .execute(Command::Engineering(Edit::AddRelationship(Relationship {
            from,
            kind,
            to,
        })))
        .unwrap();
}
