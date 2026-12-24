use super::*;
use crate::{
    Command, Session, WorkDuration,
    project_records::{ChangeStatus, ProjectRecord, SupplierCommitment},
    server_api::ProjectAccess,
    shared_workspace::{MergeError, merge_plans, visible_plan},
};
use chrono::NaiveDate;

#[test]
fn engineering_trace_connects_the_release_supplier_and_change_without_rescheduling() {
    let (mut session, task, supplier, change) = board_plan();
    let schedule = session.schedule().clone();
    add_artefact(&mut session, board_reference("C"));
    add_artefact(&mut session, board_reference("B"));
    let current = Endpoint::Artefact(ArtefactId(1));
    let previous = Endpoint::Artefact(ArtefactId(2));
    let edges = [
        relationship(Endpoint::Task(task), RelationshipKind::Produces, current),
        relationship(
            current,
            RelationshipKind::SuppliedBy,
            Endpoint::Record(supplier),
        ),
        relationship(
            current,
            RelationshipKind::AffectedBy,
            Endpoint::Record(change),
        ),
        relationship(current, RelationshipKind::DependsOn, previous),
        relationship(previous, RelationshipKind::DependsOn, current),
    ];
    for edge in edges {
        session
            .execute(Command::Engineering(Edit::AddRelationship(edge)))
            .unwrap();
    }
    let from_supplier = session
        .plan()
        .engineering
        .trace(Endpoint::Record(supplier), edges.len());
    let from_task = session
        .plan()
        .engineering
        .trace(Endpoint::Task(task), edges.len());
    for trace in [from_supplier, from_task] {
        assert!(!trace.truncated);
        assert_eq!(
            trace.relationships.into_iter().collect::<BTreeSet<_>>(),
            edges.into()
        );
    }
    let partial = session.plan().engineering.trace(current, 2);
    assert_eq!(partial.relationships.len(), 2);
    assert!(partial.truncated);
    assert_eq!(&schedule, session.schedule());

    let archived = Command::Engineering(Edit::SetArchived {
        id: ArtefactId(1),
        archived: true,
    });
    let (preview, preview_schedule) = session.preview(archived.clone()).unwrap();
    assert!(preview.engineering.artefacts()[&ArtefactId(1)].archived);
    assert!(!session.plan().engineering.artefacts()[&ArtefactId(1)].archived);
    assert_eq!(schedule, preview_schedule);
    session.execute(archived).unwrap();
    session.execute(Command::Undo).unwrap();
    assert!(!session.plan().engineering.artefacts()[&ArtefactId(1)].archived);
    session.execute(Command::Redo).unwrap();
    assert!(session.plan().engineering.artefacts()[&ArtefactId(1)].archived);
    assert_eq!(session.plan().engineering.relationships(), &edges.into());
}

#[test]
fn history_check_allows_new_artefacts_and_identifies_a_rewritten_reference() {
    let (mut session, _, _, _) = board_plan();
    let previous = session.plan().engineering.clone();
    add_artefact(&mut session, board_reference("C"));
    let saved = &session.plan().engineering;
    assert_eq!(saved.check_history(&previous), Ok(()));
    let mut rewritten = saved.clone();
    rewritten
        .artefacts
        .insert(ArtefactId(1), board_reference("D"));
    assert_eq!(
        rewritten.check_history(saved),
        Err(HistoryViolation::ArtefactIdentity)
    );
}

#[test]
fn invalid_targets_and_identity_changes_leave_the_plan_and_revision_intact() {
    let (mut session, task, _, change) = board_plan();
    add_artefact(&mut session, board_reference("C"));
    let current = Endpoint::Artefact(ArtefactId(1));
    let edge = relationship(Endpoint::Task(task), RelationshipKind::Produces, current);
    session
        .execute(Command::Engineering(Edit::AddRelationship(edge)))
        .unwrap();

    let saved = session.plan().clone();
    let revision = session.revision();
    let missing = relationship(
        Endpoint::Task(TaskId(999)),
        RelationshipKind::Produces,
        current,
    );
    let wrong_kind = relationship(
        current,
        RelationshipKind::SuppliedBy,
        Endpoint::Record(change),
    );
    for (command, message) in [
        (
            Command::Engineering(Edit::AddRelationship(missing)),
            "task #999 is missing",
        ),
        (
            Command::Engineering(Edit::AddRelationship(wrong_kind)),
            "cannot connect",
        ),
        (Command::Remove(task), "Remove the relationship"),
        (
            Command::Engineering(Edit::SaveArtefact {
                id: Some(ArtefactId(1)),
                artefact: board_reference("D"),
            }),
            "separate engineering artefact",
        ),
    ] {
        let error = session.execute(command).unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
        assert_eq!(session.plan(), &saved);
        assert_eq!(session.revision(), revision);
    }

    session
        .execute(Command::Engineering(Edit::RemoveRelationship(edge)))
        .unwrap();
    session.execute(Command::Remove(task)).unwrap();
    assert!(session.plan().index(task).is_none());
}

#[test]
fn restricted_views_preserve_hidden_metadata_on_save_and_refuse_graph_writes() {
    let (mut session, task, _, _) = board_plan();
    add_artefact(&mut session, board_reference("C"));
    let edge = relationship(
        Endpoint::Task(task),
        RelationshipKind::Produces,
        Endpoint::Artefact(ArtefactId(1)),
    );
    session
        .execute(Command::Engineering(Edit::AddRelationship(edge)))
        .unwrap();

    let full = session.plan();
    let mut access = ProjectAccess::OWNER;
    access.links.read = false;
    let visible = visible_plan(full, access);
    assert!(visible.engineering.is_default());
    let mut edited = visible.clone();
    edited.name = "Bench build".into();
    let merged = merge_plans(access, &visible, &edited, full).unwrap();
    assert_eq!(merged.name, edited.name);
    assert_eq!(merged.engineering, full.engineering);

    let mut denied = Session::new(full.clone()).unwrap();
    denied
        .execute(Command::Engineering(Edit::RemoveRelationship(edge)))
        .unwrap();
    assert_eq!(
        merge_plans(access, full, denied.plan(), full),
        Err(MergeError::Forbidden)
    );

    access.links.read = true;
    access.tasks.read = false;
    assert!(visible_plan(full, access).engineering.is_default());
    access.tasks.read = true;
    access.settings.read = false;
    assert!(visible_plan(full, access).engineering.is_default());
}

#[test]
fn simultaneous_task_additions_cannot_redirect_a_relationship() {
    let (mut session, _, _, _) = board_plan();
    add_artefact(&mut session, board_reference("C"));
    let base = session.plan().clone();
    let local_id = add_task(&mut session, "Publish the fabrication drawings");
    let relationship = relationship(
        Endpoint::Task(local_id),
        RelationshipKind::Produces,
        Endpoint::Artefact(ArtefactId(1)),
    );
    session
        .execute(Command::Engineering(Edit::AddRelationship(relationship)))
        .unwrap();
    let mut remote = Session::new(base.clone()).unwrap();
    assert_eq!(
        add_task(&mut remote, "Inspect incoming connectors"),
        local_id
    );

    assert_eq!(
        merge_plans(ProjectAccess::OWNER, &base, session.plan(), remote.plan()),
        Err(MergeError::Conflict),
    );
    assert_eq!(
        crate::shared_workspace::merge_compatible_changes(
            ProjectAccess::OWNER,
            &base,
            session.plan(),
            remote.plan()
        ),
        Err(MergeError::Conflict),
    );
}

#[test]
fn shared_save_cannot_retarget_a_pinned_artefact() {
    let (mut session, _, _, _) = board_plan();
    add_artefact(&mut session, board_reference("C"));
    let base = session.plan();
    let mut patch = serde_json::to_value(base).unwrap();
    patch["engineering"]["artefacts"]["1"]["reference"]["revision"] = "D".into();
    let edited = serde_json::from_value(patch).unwrap();
    assert_eq!(
        merge_plans(ProjectAccess::OWNER, base, &edited, base),
        Err(MergeError::Invalid)
    );
}

fn board_plan() -> (Session, TaskId, ProjectRecordId, ProjectRecordId) {
    // Original synthetic PCB scenario for JacaPlan's engineering relationship tests.
    let start = NaiveDate::from_ymd_opt(2026, 4, 13).unwrap();
    let mut session = Session::new(Plan::new("Prototype board", start)).unwrap();
    let task = session
        .execute(Command::Add {
            after: None,
            name: "Release PCB fabrication files".into(),
            duration: WorkDuration::DAY,
            predecessors: vec![],
        })
        .unwrap()
        .unwrap();
    session
        .execute(Command::Add {
            after: Some(task),
            name: "Fabricate prototype".into(),
            duration: WorkDuration::DAY,
            predecessors: vec![task],
        })
        .unwrap();

    for (title, kind) in [
        (
            "Prototype panel order",
            ProjectRecordKind::Supplier(SupplierCommitment {
                supplier: "Prototype fabrication shop".into(),
                ..Default::default()
            }),
        ),
        (
            "Review connector clearance",
            ProjectRecordKind::Change {
                status: ChangeStatus::Proposed,
                decision: None,
                impact: None,
            },
        ),
    ] {
        session
            .execute(Command::SaveProjectRecord {
                id: None,
                record: Box::new(ProjectRecord {
                    title: title.into(),
                    owner: "Prototype team".into(),
                    due: None,
                    details: String::new(),
                    tasks: BTreeSet::new(),
                    kind,
                }),
            })
            .unwrap();
    }
    (session, task, ProjectRecordId(1), ProjectRecordId(2))
}

fn board_reference(revision: &str) -> Artefact {
    Artefact {
        title: format!("Power Board Rev {revision}"),
        reference: ExternalReference {
            source: "Design archive".into(),
            object: "power-board".into(),
            url: "https://example.invalid/archive/power-board".into(),
            revision: Some(revision.into()),
            observation: None,
        },
        archived: false,
    }
}

fn add_artefact(session: &mut Session, artefact: Artefact) {
    session
        .execute(Command::Engineering(Edit::SaveArtefact {
            id: None,
            artefact,
        }))
        .unwrap();
}

fn add_task(session: &mut Session, name: &str) -> TaskId {
    session
        .execute(Command::Add {
            after: None,
            name: name.into(),
            duration: WorkDuration::DAY,
            predecessors: vec![],
        })
        .unwrap()
        .unwrap()
}

fn relationship(from: Endpoint, kind: RelationshipKind, to: Endpoint) -> Relationship {
    Relationship { from, kind, to }
}
