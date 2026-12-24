//! A master keeps paths and external relationships while each subproject owns its editable plan.
mod save_batch;
pub mod standalone;
mod tree;

pub use save_batch::{MasterSave, save_with_sources};

use crate::{is_native_path as is_plan, read_file, revision, write_versioned};
use anyhow::{Context, Result, ensure};
use jacaplan_core::{
    Plan, ResourceId, TaskId,
    master::{
        ExternalLink, ExternalLinkStatus, MasterSchedule, PoolLeveling, PoolScope, PoolSharing,
        ProjectId, ProjectPath, TaskRef,
    },
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

const VERSION: u32 = 1;
pub const EXTENSION: &str = "jmaster";

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectLink {
    pub id: ProjectId,
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "PoolSharing::is_default")]
    pub sharing: PoolSharing,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<u16>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MasterFile {
    version: u32,
    pub name: String,
    next_project: u32,
    pub projects: Vec<ProjectLink>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool_leveling: Option<PoolLeveling>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<ExternalLink>,
}

impl MasterFile {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            version: VERSION,
            name: name.into(),
            next_project: 1,
            projects: Vec::new(),
            pool: None,
            pool_leveling: None,
            links: Vec::new(),
        }
    }

    pub fn add_project(&mut self, path: PathBuf) -> Result<ProjectId> {
        ensure!(
            is_plan(&path) || is_master(&path),
            "Choose a .jplan project or a .jmaster master."
        );
        ensure!(
            !self.projects.iter().any(|project| project.path == path),
            "This project is already linked."
        );
        let id = ProjectId(self.next_project);
        self.next_project = self
            .next_project
            .checked_add(1)
            .context("No project IDs remain.")?;
        self.projects.push(ProjectLink {
            id,
            path,
            sharing: PoolSharing::default(),
            read_only: false,
            priority: None,
        });
        Ok(id)
    }

    pub fn remove_project(&mut self, id: ProjectId) {
        self.projects.retain(|project| project.id != id);
        let removed = ProjectPath::from(id);
        self.links.retain(|link| {
            !link.predecessor.project.under(&removed) && !link.successor.project.under(&removed)
        });
    }

    pub fn location(&self, master: &Path, path: &Path) -> PathBuf {
        master.parent().unwrap_or_else(|| Path::new(".")).join(path)
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.version == VERSION,
            "Unsupported master file version {}",
            self.version
        );
        ensure!(!self.name.trim().is_empty(), "Enter a master project name.");
        ensure!(self.next_project > 0, "Invalid next project ID");
        let mut ids = BTreeSet::new();
        let mut paths = BTreeSet::new();
        for project in &self.projects {
            ensure!(
                project.id.0 != 0 && project.id.0 < self.next_project && ids.insert(project.id),
                "Invalid or duplicate project ID #{}",
                project.id
            );
            ensure!(
                (is_plan(&project.path) || is_master(&project.path)) && paths.insert(&project.path),
                "Invalid or duplicate linked project path {}",
                project.path.display()
            );
            ensure!(
                !is_master(&project.path) || project.sharing.is_default(),
                "Configure resource sharing on the projects within the linked master #{}.",
                project.id
            );
            ensure!(
                project.priority.is_none_or(|priority| priority <= 1000),
                "Use a leveling priority from 0 to 1000 for project #{}.",
                project.id
            );
        }
        if let Some(pool) = &self.pool {
            ensure!(is_plan(pool), "Choose a .jplan resource pool.");
        }
        ensure!(
            self.pool_leveling.as_ref().is_none_or(PoolLeveling::valid),
            "Use a valid shared leveling date range with the start on or before the end."
        );
        let mut endpoints = BTreeSet::new();
        for link in &self.links {
            let (from, to) = (&link.predecessor, &link.successor);
            ensure!(
                from.project != to.project
                    && from.project.valid()
                    && to.project.valid()
                    && ids.contains(&from.project.ids()[0])
                    && ids.contains(&to.project.ids()[0])
                    && from.task != TaskId(0)
                    && to.task != TaskId(0)
                    && endpoints.insert((from, to)),
                "Invalid or duplicate external link from {from} to {to}."
            );
        }
        Ok(())
    }
}

pub fn is_master(path: &Path) -> bool {
    has_extension(path, EXTENSION)
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(extension))
}

pub fn open(path: &Path) -> Result<(MasterFile, String)> {
    let bytes = read_file(path)?;
    let master: MasterFile =
        serde_json::from_slice(&bytes).with_context(|| format!("Opening {}", path.display()))?;
    master.validate()?;
    Ok((master, revision(&bytes)))
}

pub fn save(path: &Path, master: &MasterFile, expected: Option<&str>) -> Result<String> {
    ensure!(is_master(path), "Use .{EXTENSION} for a master project.");
    write_versioned(path, &encode(master)?, expected)
}

fn encode(master: &MasterFile) -> Result<Vec<u8>> {
    master.validate()?;
    let mut bytes = serde_json::to_vec_pretty(master)?;
    bytes.push(b'\n');
    Ok(bytes)
}

pub fn relative_path(master: &Path, selected: &Path) -> PathBuf {
    master
        .parent()
        .and_then(|directory| selected.strip_prefix(directory).ok())
        .unwrap_or(selected)
        .to_path_buf()
}

pub struct LinkedSource {
    pub path: PathBuf,
    pub plan: Plan,
    /// Revision of the source on disk, including when the view is showing an edit.
    pub revision: String,
}

#[derive(Clone, Copy)]
pub struct SourceEdit<'a> {
    pub plan: &'a Plan,
    pub revision: &'a str,
}

pub struct LinkedMaster {
    pub path: PathBuf,
    pub name: String,
    pub revision: String,
}

pub struct Entry {
    pub project: ProjectPath,
    pub path: PathBuf,
    pub inherited_pool: Option<PoolScope>,
    pub read_only: bool,
    pub priority: u16,
}

pub struct DependencyView {
    /// The master that declares the link. None identifies the master being viewed.
    pub owner: Option<ProjectPath>,
    pub link: ExternalLink,
    pub status: Option<ExternalLinkStatus>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum Problem {
    ProjectFile {
        project: ProjectPath,
        path: PathBuf,
        message: String,
    },
    PoolFile {
        owner: Option<ProjectPath>,
        path: PathBuf,
        message: String,
    },
    LinkEndpoint {
        task: TaskRef,
    },
    ResourceBinding {
        project: ProjectPath,
        local: ResourceId,
        pool: ResourceId,
    },
    SourceChanged {
        project: ProjectPath,
    },
    SourceReadOnly {
        project: ProjectPath,
    },
    Scheduling {
        message: String,
    },
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ProjectFile {
                project, message, ..
            } => write!(f, "Project #{project}: {message}"),
            Self::PoolFile { owner, message, .. } => {
                if let Some(owner) = owner {
                    write!(f, "Resource pool in master #{owner}: {message}")
                } else {
                    write!(f, "Resource pool: {message}")
                }
            }
            Self::LinkEndpoint { task } => {
                write!(f, "External link references unavailable {task}.")
            }
            Self::ResourceBinding {
                project,
                local,
                pool,
            } => {
                write!(
                    f,
                    "Project #{project} resource #{local} cannot use pool resource #{pool}."
                )
            }
            Self::SourceChanged { project } => {
                write!(
                    f,
                    "Project #{project} changed on disk while it has unsaved master edits."
                )
            }
            Self::SourceReadOnly { project } => {
                write!(
                    f,
                    "Project #{project} is read-only and has unsaved master edits."
                )
            }
            Self::Scheduling { message } => f.write_str(message),
        }
    }
}

#[derive(Default)]
pub struct MasterView {
    /// Depth-first outline, including links whose files are currently missing.
    pub entries: Vec<Entry>,
    pub projects: BTreeMap<ProjectPath, LinkedSource>,
    pub masters: BTreeMap<ProjectPath, LinkedMaster>,
    pub pools: BTreeMap<PoolScope, LinkedSource>,
    pub links: Vec<DependencyView>,
    pub schedule: Option<MasterSchedule>,
    pub problems: Vec<Problem>,
}

impl MasterView {
    /// Protect the entire linked document, including nested masters and pools.
    pub fn check_export(&self, root: Option<&Path>, destination: &Path) -> Result<()> {
        for path in root
            .into_iter()
            .chain(self.entries.iter().map(|entry| entry.path.as_path()))
            .chain(self.pools.values().map(|pool| pool.path.as_path()))
        {
            crate::check_export(path, destination)?;
        }
        Ok(())
    }

    pub fn refresh(path: &Path, master: &MasterFile) -> Self {
        Self::refresh_allowed(path, master, |_| true)
    }

    /// The predicate receives canonical source paths before any linked file is read.
    pub fn refresh_allowed(
        path: &Path,
        master: &MasterFile,
        can_open: impl Fn(&Path) -> bool,
    ) -> Self {
        tree::load(path, master, &BTreeMap::new(), false, 500, can_open)
    }

    /// Build a desktop schedule from pending source edits, retaining the current disk revisions.
    pub fn refresh_with_edits(
        path: &Path,
        master: &MasterFile,
        edits: &BTreeMap<PathBuf, SourceEdit<'_>>,
        read_only: bool,
    ) -> Self {
        Self::refresh_in_branch(path, master, edits, read_only, 500)
    }

    /// Build a view of a nested master using the priority of its link in the parent.
    pub fn refresh_in_branch(
        path: &Path,
        master: &MasterFile,
        edits: &BTreeMap<PathBuf, SourceEdit<'_>>,
        read_only: bool,
        priority: u16,
    ) -> Self {
        tree::load(path, master, edits, read_only, priority, |_| true)
    }

    pub fn is_complete(&self) -> bool {
        self.schedule.is_some() && self.problems.is_empty()
    }
}
