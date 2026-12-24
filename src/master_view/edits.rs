use jacaplan_core::{Command, Plan, Session, TaskId, master::LinkedProject};
use jacaplan_formats::master::{LinkedSource, SourceEdit};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

struct Draft {
    saved: Plan,
    revision: String,
    session: Session,
}

impl Draft {
    fn dirty(&self) -> bool {
        self.session.plan() != &self.saved
    }

    fn overlay(&self) -> SourceEdit<'_> {
        SourceEdit {
            plan: self.session.plan(),
            revision: &self.revision,
        }
    }
}

#[derive(Default)]
pub(super) struct SourceEdits(BTreeMap<PathBuf, Draft>);

impl SourceEdits {
    pub fn dirty(&self) -> bool {
        self.0.values().any(Draft::dirty)
    }

    pub fn dirty_at(&self, path: &Path) -> bool {
        self.0.get(path).is_some_and(Draft::dirty)
    }

    pub fn overlays(&self) -> BTreeMap<PathBuf, SourceEdit<'_>> {
        self.0
            .iter()
            .filter(|(_, draft)| draft.dirty())
            .map(|(path, draft)| (path.clone(), draft.overlay()))
            .collect()
    }

    pub fn revert(&mut self, path: &Path) {
        self.0.remove(path);
    }

    pub fn saved(&mut self, revisions: &BTreeMap<PathBuf, String>) {
        for (path, revision) in revisions {
            if let Some(draft) = self.0.get_mut(path) {
                draft.saved = draft.session.plan().clone();
                draft.revision.clone_from(revision);
            }
        }
    }

    pub fn history(&self, source: &LinkedSource) -> (bool, bool) {
        self.0
            .get(&source.path)
            .filter(|draft| draft.dirty() || draft.revision == source.revision)
            .map_or((false, false), |draft| {
                (draft.session.can_undo(), draft.session.can_redo())
            })
    }

    pub fn move_history(&mut self, path: &Path, redo: bool) -> Result<(), String> {
        if let Some(draft) = self.0.get_mut(path) {
            draft
                .session
                .execute(if redo { Command::Redo } else { Command::Undo })
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    pub fn apply(
        &mut self,
        source: &LinkedSource,
        project: &LinkedProject,
        command: Command,
    ) -> Result<Option<TaskId>, String> {
        if self
            .0
            .get(&source.path)
            .is_none_or(|draft| !draft.dirty() && draft.revision != source.revision)
        {
            let plan = source.plan.clone();
            let session = Session::new(plan.clone()).map_err(|error| error.to_string())?;
            self.0.insert(
                source.path.clone(),
                Draft {
                    saved: plan,
                    revision: source.revision.clone(),
                    session,
                },
            );
        }
        let draft = self.0.get_mut(&source.path).expect("tracked source");
        project
            .edit_source(&mut draft.session, command)
            .map_err(|error| error.to_string())
    }
}
