use chrono::NaiveDate;

use crate::{
    Command, Plan, Session,
    engineering::{Artefact, Edit},
    server_api::ProjectAccess,
    shared_workspace::{MergeError, merge_plans},
};

use super::*;

#[test]
fn released_prototype_remains_pinned_when_the_next_revision_changes() {
    // Original synthetic prototype manifest. Artefacts are metadata-only references.
    let mut session = session();
    let board_c = artefact(&mut session, "Design archive", "power-board", "Rev C");
    let enclosure = artefact(&mut session, "Mechanical archive", "enclosure", "Rev B");
    let firmware = artefact(&mut session, "Git", "controller", &"ab".repeat(20));
    let original = DraftManifest {
        title: "Prototype configuration".into(),
        owner: "Build lead".into(),
        revision: "EVT2".into(),
        entries: [
            (
                "Power board".into(),
                entry(ComponentKind::Pcb, board_c, RevisionAssurance::VersionLabel),
            ),
            (
                "Enclosure".into(),
                entry(
                    ComponentKind::Mechanical,
                    enclosure,
                    RevisionAssurance::VersionLabel,
                ),
            ),
            (
                "Firmware".into(),
                entry(
                    ComponentKind::Firmware,
                    firmware,
                    RevisionAssurance::ContentHash,
                ),
            ),
        ]
        .into(),
    };
    let evt2 = save(&mut session, original.clone());
    let review = approval(&session, evt2);
    session
        .execute(Command::Engineering(Edit::ReleaseConfiguration {
            id: evt2,
            approval: review,
        }))
        .unwrap();
    let released = session.plan().engineering.configurations()[&evt2].clone();
    let old_entries = session
        .plan()
        .engineering
        .configuration_entries(evt2)
        .unwrap();
    assert_eq!(
        old_entries["Power board"]
            .source
            .as_ref()
            .unwrap()
            .reference
            .revision
            .as_deref(),
        Some("Rev C")
    );
    assert!(
        old_entries["Firmware"]
            .source
            .as_ref()
            .unwrap()
            .has_explicit_revision()
    );

    let board_d = artefact(&mut session, "Design archive", "power-board", "Rev D");
    let mut board = session.plan().engineering.artefacts()[&board_c].clone();
    board.reference.url = "https://example.invalid/old-drawings/power-board".into();
    session
        .execute(Command::Engineering(Edit::SaveArtefact {
            id: Some(board_c),
            artefact: board,
        }))
        .unwrap();
    assert_eq!(
        session
            .plan()
            .engineering
            .configuration_entries(evt2)
            .unwrap(),
        old_entries
    );

    assert!(
        session
            .execute(Command::Engineering(Edit::SaveConfiguration {
                id: Some(evt2),
                manifest: original
            }))
            .is_err()
    );
    session
        .execute(Command::Engineering(Edit::ReviseConfiguration {
            id: evt2,
            revision: "EVT3".into(),
        }))
        .unwrap();
    let (evt3, draft) = session
        .plan()
        .engineering
        .configurations()
        .last_key_value()
        .unwrap();
    let evt3 = *evt3;
    assert_ne!(evt3, evt2);
    assert_eq!(draft.predecessor, Some(evt2));
    assert!(
        session
            .plan()
            .engineering
            .compare_configurations(evt2, evt3)
            .unwrap()
            .is_empty()
    );
    let mut draft = draft.manifest.clone();
    draft.entries.remove("Enclosure");
    draft.entries.insert(
        "Power board".into(),
        entry(ComponentKind::Pcb, board_d, RevisionAssurance::VersionLabel),
    );
    draft.entries.insert(
        "BOM".into(),
        DraftEntry {
            kind: ComponentKind::Bom,
            required: false,
            pin: None,
        },
    );
    session
        .execute(Command::Engineering(Edit::SaveConfiguration {
            id: Some(evt3),
            manifest: draft,
        }))
        .unwrap();
    let diff = session
        .plan()
        .engineering
        .compare_configurations(evt2, evt3)
        .unwrap();
    assert!(
        diff.iter()
            .any(|row| row.component == "Enclosure" && row.after.is_none())
    );
    assert!(
        diff.iter().any(|row| row.component == "Power board"
            && row.before.is_some()
            && row.after.is_some())
    );
    assert!(
        diff.iter()
            .any(|row| row.component == "BOM" && row.before.is_none())
    );
    assert!(!diff.iter().any(|row| row.component == "Firmware"));
    assert_eq!(session.plan().engineering.configurations()[&evt2], released);
}

#[test]
fn a_moving_git_label_requires_an_exception_and_undo_preserves_the_release_in_shared_history() {
    let mut session = session();
    let main = artefact(&mut session, "GitHub", "controller", "main");
    let mut draft = DraftManifest {
        title: "Firmware configuration".into(),
        owner: "Build lead".into(),
        revision: "Pilot".into(),
        entries: [(
            "Controller".into(),
            entry(
                ComponentKind::Firmware,
                main,
                RevisionAssurance::ContentHash,
            ),
        )]
        .into(),
    };
    assert!(
        session
            .execute(Command::Engineering(Edit::SaveConfiguration {
                id: None,
                manifest: draft.clone()
            }))
            .is_err()
    );
    draft.entries.insert(
        "Controller".into(),
        entry(
            ComponentKind::Firmware,
            main,
            RevisionAssurance::VersionLabel,
        ),
    );
    let id = save(&mut session, draft);
    let mut review = approval(&session, id);
    assert!(review.reviewed_entries["Controller"].missing_required_revision());
    let before = session.plan().clone();
    assert!(
        session
            .execute(Command::Engineering(Edit::ReleaseConfiguration {
                id,
                approval: review.clone()
            }))
            .is_err()
    );
    assert_eq!(session.plan(), &before);
    review.exceptions.insert(
        "Controller".into(),
        AcceptedException {
            approved_by: "Build lead".into(),
            description: "Use a labeled build for the offline bench test only.".into(),
            tasks: BTreeSet::new(),
        },
    );
    session
        .execute(Command::Engineering(Edit::ReleaseConfiguration {
            id,
            approval: review,
        }))
        .unwrap();
    let released = session.plan().clone();
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &before);
    assert_eq!(
        merge_plans(ProjectAccess::OWNER, &released, session.plan(), &released),
        Err(MergeError::Invalid)
    );
    session.execute(Command::Redo).unwrap();
    assert_eq!(session.plan(), &released);
}

fn session() -> Session {
    Session::new(Plan::new(
        "Prototype build",
        NaiveDate::from_ymd_opt(2026, 6, 8).unwrap(),
    ))
    .unwrap()
}

fn artefact(session: &mut Session, source: &str, object: &str, revision: &str) -> ArtefactId {
    session
        .execute(Command::Engineering(Edit::SaveArtefact {
            id: None,
            artefact: Artefact {
                title: format!("{object} {revision}"),
                archived: false,
                reference: ExternalReference {
                    source: source.into(),
                    object: object.into(),
                    revision: Some(revision.into()),
                    url: format!("https://example.invalid/archive/{object}"),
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
}

fn entry(kind: ComponentKind, artefact: ArtefactId, assurance: RevisionAssurance) -> DraftEntry {
    DraftEntry {
        kind,
        required: true,
        pin: Some(ArtefactPin {
            artefact,
            assurance,
        }),
    }
}

fn save(session: &mut Session, manifest: DraftManifest) -> ConfigurationId {
    session
        .execute(Command::Engineering(Edit::SaveConfiguration {
            id: None,
            manifest,
        }))
        .unwrap();
    *session
        .plan()
        .engineering
        .configurations()
        .keys()
        .next_back()
        .unwrap()
}

fn approval(session: &Session, id: ConfigurationId) -> ReleaseApproval {
    let graph = &session.plan().engineering;
    ReleaseApproval {
        released: session.plan().start,
        released_by: "Build lead".into(),
        reviewed: graph.configurations()[&id].manifest.clone(),
        reviewed_entries: graph.configuration_entries(id).unwrap(),
        exceptions: BTreeMap::new(),
    }
}
