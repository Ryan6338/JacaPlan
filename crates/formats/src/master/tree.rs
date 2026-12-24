use super::{
    DependencyView, Entry, LinkedMaster, LinkedSource, MasterFile, MasterView, Problem,
    ProjectLink, SourceEdit, is_master, is_plan,
};
use crate::open_native_snapshot;
use anyhow::{Context, Result, ensure};
use jacaplan_core::master::{
    PoolLeveling, PoolScope, ProjectPath, Subproject, calculate_with_leveling,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

struct PendingEntry {
    project: ProjectPath,
    path: PathBuf,
    link: ProjectLink,
    pool: Option<PoolScope>,
    read_only: bool,
    priority: u16,
}

struct Outline<'a, F> {
    view: MasterView,
    pending: Vec<PendingEntry>,
    visited: BTreeMap<PathBuf, Option<ProjectPath>>,
    pool_files: BTreeMap<PathBuf, PoolScope>,
    sources: BTreeMap<ProjectPath, Subproject>,
    leveling: BTreeMap<Option<ProjectPath>, PoolLeveling>,
    priorities: BTreeMap<ProjectPath, u16>,
    edits: &'a BTreeMap<PathBuf, SourceEdit<'a>>,
    can_open: F,
}

pub(super) fn load(
    path: &Path,
    file: &MasterFile,
    edits: &BTreeMap<PathBuf, SourceEdit<'_>>,
    read_only: bool,
    priority: u16,
    can_open: impl Fn(&Path) -> bool,
) -> MasterView {
    let view = MasterView::default();
    if let Err(error) = file.validate() {
        return MasterView {
            problems: vec![Problem::Scheduling {
                message: error.to_string(),
            }],
            ..view
        };
    }
    let root = path.canonicalize().unwrap_or_else(|_| path.to_owned());
    let mut outline = Outline {
        view,
        pending: Vec::new(),
        visited: BTreeMap::from([(root.clone(), None)]),
        pool_files: BTreeMap::new(),
        sources: BTreeMap::new(),
        leveling: BTreeMap::new(),
        priorities: BTreeMap::new(),
        edits,
        can_open,
    };
    outline.enter(&root, file, None, None, read_only, priority);
    while let Some(pending) = outline.pending.pop() {
        outline.view.entries.push(Entry {
            project: pending.project.clone(),
            path: pending.path.clone(),
            inherited_pool: pending.pool.clone(),
            read_only: pending.read_only,
            priority: pending.priority,
        });
        if let Err(error) = outline.open_entry(&pending) {
            outline.view.problems.push(Problem::ProjectFile {
                project: pending.project,
                path: pending.path,
                message: format!("{error:#}"),
            });
        }
    }
    outline.schedule()
}

impl<F: Fn(&Path) -> bool> Outline<'_, F> {
    fn enter(
        &mut self,
        path: &Path,
        file: &MasterFile,
        owner: Option<ProjectPath>,
        inherited_pool: Option<PoolScope>,
        read_only: bool,
        priority: u16,
    ) {
        if let Some(leveling) = &file.pool_leveling {
            self.leveling.insert(owner.clone(), leveling.clone());
        }
        let pool = match &file.pool {
            Some(link) => {
                let path = file.location(path, link);
                let scope = owner.clone().map_or(PoolScope::Root, PoolScope::Nested);
                match self.open_pool(&path, scope) {
                    Ok(pool) => Some(pool),
                    Err(error) => {
                        self.view.problems.push(Problem::PoolFile {
                            owner: owner.clone(),
                            path,
                            message: format!("{error:#}"),
                        });
                        None
                    }
                }
            }
            None => inherited_pool,
        };
        self.pending
            .extend(file.projects.iter().rev().map(|link| PendingEntry {
                project: ProjectPath::from(link.id).within(owner.as_ref()),
                path: file.location(path, &link.path),
                link: link.clone(),
                pool: pool.clone(),
                read_only: read_only || link.read_only,
                priority: if priority == 1000 {
                    priority
                } else {
                    link.priority.unwrap_or(priority)
                },
            }));
        self.view.links.extend(file.links.iter().map(|link| {
            let mut link = link.clone();
            link.predecessor.project = link.predecessor.project.within(owner.as_ref());
            link.successor.project = link.successor.project.within(owner.as_ref());
            DependencyView {
                owner: owner.clone(),
                link,
                status: None,
            }
        }));
    }

    fn checked_path(&self, path: &Path, check: fn(&Path) -> bool) -> Result<PathBuf> {
        let canonical = path
            .canonicalize()
            .with_context(|| format!("Finding {}", path.display()))?;
        ensure!(
            check(&canonical) && (self.can_open)(&canonical),
            "Access to {} is unavailable.",
            path.display()
        );
        Ok(canonical)
    }

    fn open_pool(&mut self, path: &Path, scope: PoolScope) -> Result<PoolScope> {
        let canonical = self.checked_path(path, is_plan)?;
        if let Some(existing) = self.pool_files.get(&canonical) {
            return Ok(existing.clone());
        }
        let (plan, revision) = open_native_snapshot(&canonical)?;
        self.pool_files.insert(canonical.clone(), scope.clone());
        self.view.pools.insert(
            scope.clone(),
            LinkedSource {
                path: canonical,
                plan,
                revision,
            },
        );
        Ok(scope)
    }

    fn open_entry(&mut self, entry: &PendingEntry) -> Result<()> {
        let nested = is_master(&entry.path);
        let check = if nested { is_master } else { is_plan };
        let canonical = self.checked_path(&entry.path, check)?;
        if let Some(previous) = self.visited.get(&canonical) {
            if nested
                && previous
                    .as_ref()
                    .is_none_or(|parent| entry.project.under(parent))
            {
                anyhow::bail!(
                    "A master cannot link back to an ancestor. {}",
                    canonical.display()
                );
            }
            anyhow::bail!(
                "This file is already linked in the outline. {}",
                canonical.display()
            );
        }
        if nested {
            let (file, revision) = super::open(&canonical)?;
            self.visited
                .insert(canonical.clone(), Some(entry.project.clone()));
            self.view.masters.insert(
                entry.project.clone(),
                LinkedMaster {
                    path: canonical.clone(),
                    name: file.name.clone(),
                    revision,
                },
            );
            self.enter(
                &canonical,
                &file,
                Some(entry.project.clone()),
                entry.pool.clone(),
                entry.read_only,
                entry.priority,
            );
        } else {
            let (mut plan, revision) = open_native_snapshot(&canonical)?;
            if let Some(edit) = self.edits.get(&canonical) {
                if edit.revision != revision {
                    self.view.problems.push(Problem::SourceChanged {
                        project: entry.project.clone(),
                    });
                }
                if entry.read_only {
                    self.view.problems.push(Problem::SourceReadOnly {
                        project: entry.project.clone(),
                    });
                }
                plan = edit.plan.clone();
            }
            let mut sharing = entry.link.sharing.clone();
            sharing.bindings.retain(|&local, &mut pool| {
                let ready = plan.resources.pool.contains_key(&local)
                    && entry
                        .pool
                        .as_ref()
                        .and_then(|scope| self.view.pools.get(scope))
                        .is_some_and(|source| source.plan.resources.pool.contains_key(&pool));
                if !ready {
                    self.view.problems.push(Problem::ResourceBinding {
                        project: entry.project.clone(),
                        local,
                        pool,
                    });
                }
                ready
            });
            self.sources.insert(
                entry.project.clone(),
                Subproject {
                    plan: plan.clone(),
                    sharing,
                    pool: entry.pool.clone(),
                },
            );
            self.priorities.insert(
                entry.project.clone(),
                if entry.read_only {
                    1000
                } else {
                    entry.priority
                },
            );
            self.visited
                .insert(canonical.clone(), Some(entry.project.clone()));
            self.view.projects.insert(
                entry.project.clone(),
                LinkedSource {
                    path: canonical,
                    plan,
                    revision,
                },
            );
        }
        Ok(())
    }

    fn schedule(mut self) -> MasterView {
        let mut link_rows = Vec::new();
        let mut active = Vec::new();
        let mut endpoints = BTreeSet::new();
        for (row, entry) in self.view.links.iter().enumerate() {
            let mut ready = true;
            for task in [&entry.link.predecessor, &entry.link.successor] {
                if self
                    .view
                    .projects
                    .get(&task.project)
                    .is_none_or(|source| source.plan.index(task.task).is_none())
                {
                    self.view
                        .problems
                        .push(Problem::LinkEndpoint { task: task.clone() });
                    ready = false;
                }
            }
            if ready {
                if endpoints.insert((&entry.link.predecessor, &entry.link.successor)) {
                    link_rows.push(row);
                    active.push(entry.link.clone());
                } else {
                    self.view.problems.push(Problem::Scheduling {
                        message: format!(
                            "The outline declares the link from {} to {} more than once.",
                            entry.link.predecessor, entry.link.successor
                        ),
                    });
                }
            }
        }
        let pools = self
            .view
            .pools
            .iter()
            .map(|(scope, source)| (scope.clone(), &source.plan))
            .collect();
        match calculate_with_leveling(
            self.sources,
            &active,
            &pools,
            &self.leveling,
            &self.priorities,
        ) {
            Ok(schedule) => {
                for (row, (_, status)) in link_rows.into_iter().zip(&schedule.links) {
                    self.view.links[row].status = Some(*status);
                }
                self.view.schedule = Some(schedule);
            }
            Err(error) => self.view.problems.push(Problem::Scheduling {
                message: error.to_string(),
            }),
        }
        self.view
    }
}
