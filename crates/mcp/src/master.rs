use crate::{Page, ProjectServer, fail};
use anyhow::{Result, ensure};
use jacaplan_core::{
    Dependency, TaskId,
    master::{ExternalLink, PoolLeveling, PoolScope, ProjectId, ProjectPath, TaskRef},
};
use jacaplan_formats::{
    NativeSaveConflict,
    master::{self, MasterFile, MasterView},
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct MasterQuery {
    pub master_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(untagged)]
enum ProjectSelector {
    Direct(u32),
    Nested(Vec<u32>),
}

impl TryFrom<ProjectSelector> for ProjectPath {
    type Error = anyhow::Error;

    fn try_from(value: ProjectSelector) -> Result<Self> {
        let path = match value {
            ProjectSelector::Direct(id) => ProjectId(id).into(),
            ProjectSelector::Nested(ids) => Self::Nested(ids.into_iter().map(ProjectId).collect()),
        };
        ensure!(
            path.valid(),
            "Use a subproject ID or a path of at least two IDs."
        );
        Ok(path)
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct MasterTaskQuery {
    master_id: String,
    /// The subproject ID or nested path from get_master.
    subproject: ProjectSelector,
    #[serde(default, flatten)]
    page: Page,
}

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct MasterResourceQuery {
    master_id: String,
    resource_id: u32,
    /// The owning master path from get_master. Omit it for the root pool.
    pool: Option<ProjectSelector>,
    #[serde(default, flatten)]
    page: Page,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct LinkEndpoint {
    subproject: ProjectSelector,
    task: u32,
}

impl TryFrom<LinkEndpoint> for TaskRef {
    type Error = anyhow::Error;

    fn try_from(endpoint: LinkEndpoint) -> Result<Self> {
        Ok(Self {
            project: endpoint.subproject.try_into()?,
            task: TaskId(endpoint.task),
        })
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct MasterLink {
    predecessor: LinkEndpoint,
    successor: LinkEndpoint,
    /// A dependency type with optional lead or lag. Examples: FS, SS+2h, FF-50%.
    dependency: Option<String>,
}

impl TryFrom<MasterLink> for ExternalLink {
    type Error = anyhow::Error;

    fn try_from(link: MasterLink) -> Result<Self> {
        let kind = link
            .dependency
            .filter(|text| !text.trim().is_empty())
            .map(|text| {
                format!("1{}", text.trim())
                    .parse::<Dependency>()
                    .map(|dependency| dependency.link)
                    .map_err(anyhow::Error::msg)
            })
            .transpose()?
            .unwrap_or_default();
        Ok(Self {
            predecessor: link.predecessor.try_into()?,
            successor: link.successor.try_into()?,
            link: kind,
        })
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct MasterLinkEdit {
    master_id: String,
    /// Revision returned by get_master.
    expected_revision: String,
    /// Linked file revisions from get_master.
    source_revisions: BTreeMap<String, String>,
    /// The replacement list of all external dependencies.
    links: Vec<MasterLink>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct MasterPoolEdit {
    master_id: String,
    /// Revision returned by get_master.
    expected_revision: String,
    /// Linked file revisions returned by get_master.
    source_revisions: BTreeMap<String, String>,
    leveling: PoolAction,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum PoolAction {
    Level {
        #[serde(default)]
        within_slack: bool,
        #[serde(default)]
        split: bool,
        #[serde(default)]
        independent: bool,
        /// First conflict date to consider, in YYYY-MM-DD format.
        from: Option<String>,
        /// Last conflict date to consider, in YYYY-MM-DD format.
        through: Option<String>,
    },
    Clear,
}

impl ProjectServer {
    fn master_path(&self, id: &str) -> Result<&Path> {
        let path = self.masters.get(id).ok_or_else(|| {
            fail(
                "unknown_master",
                "Choose a configured master ID from list_masters",
            )
        })?;
        ensure!(
            path.symlink_metadata()?.is_file() && path.canonicalize()? == *path,
            "The configured master path has changed."
        );
        Ok(path)
    }

    fn master_view(&self, path: &Path, file: &MasterFile) -> MasterView {
        MasterView::refresh_allowed(path, file, |source| {
            self.projects
                .values()
                .chain(self.masters.values())
                .any(|path| path == source)
        })
    }

    fn open_master(&self, id: &str) -> Result<(MasterFile, String, MasterView)> {
        let path = self.master_path(id)?;
        let (file, revision) = master::open(path)?;
        let view = self.master_view(path, &file);
        Ok((file, revision, view))
    }

    pub(crate) fn master_summary(&self, id: &str) -> Result<Value> {
        let (file, revision, view) = self.open_master(id)?;
        Ok(summary(id, &file, &revision, &view))
    }

    pub(crate) fn master_tasks(&self, query: MasterTaskQuery) -> Result<Value> {
        let (_, revision, view) = self.open_master(&query.master_id)?;
        let subproject: ProjectPath = query.subproject.try_into()?;
        let project = view
            .schedule
            .as_ref()
            .and_then(|schedule| schedule.projects.get(&subproject))
            .ok_or_else(|| {
                fail(
                    "unavailable_subproject",
                    "The subproject dates are unavailable. Check get_master for unresolved items.",
                )
            })?;
        let read_only = view
            .entries
            .iter()
            .find(|entry| entry.project == subproject)
            .is_some_and(|entry| entry.read_only);
        let rows = project
            .plan()
            .tasks
            .iter()
            .zip(project.rows())
            .skip(query.page.offset)
            .take(query.page.limit())
            .map(|(task, row)| {
                json!({
                    "id": task.id,
                    "name": task.name,
                    "depth": task.depth,
                    "active": row.active,
                    "scheduled": row.scheduled,
                    "start": row.scheduled.then(|| row.start.datetime()),
                    "finish": row.scheduled.then(|| row.finish.datetime()),
                    "duration_minutes": row.duration.minutes(),
                    "leveling_delay_minutes": row.leveling_offset_minutes,
                    "leveling_splits": row.leveling_splits,
                    "dependency_conflict": row.dependency_conflict,
                })
            })
            .collect::<Vec<_>>();
        Ok(json!({
            "master_id": query.master_id, "revision": revision, "subproject": subproject,
            "complete": view.is_complete(), "read_only": read_only, "tasks": rows, "total": project.rows().len(),
            "next_offset": query.page.next(project.rows().len()),
        }))
    }

    pub(crate) fn master_resource(&self, query: MasterResourceQuery) -> Result<Value> {
        let (_, revision, view) = self.open_master(&query.master_id)?;
        let pool = query
            .pool
            .map(ProjectPath::try_from)
            .transpose()?
            .map(PoolScope::Nested);
        let matches: Vec<_> = view
            .schedule
            .iter()
            .flat_map(|schedule| &schedule.shared_resources)
            .filter(|resource| resource.resource.0 == query.resource_id)
            .collect();
        let resource = match pool {
            Some(pool) => matches.into_iter().find(|resource| resource.pool == pool),
            None => matches
                .iter()
                .copied()
                .find(|resource| resource.pool == PoolScope::Root)
                .or_else(|| {
                    if matches.len() == 1 {
                        matches.first().copied()
                    } else {
                        None
                    }
                }),
        }
        .ok_or_else(|| {
            fail(
                "unavailable_pool_resource",
                "Choose a shared resource ID and its pool from get_master.",
            )
        })?;
        let bookings = resource.bookings.iter().skip(query.page.offset).take(query.page.limit()).map(|booking| {
            json!({
                "task": booking.task, "start": booking.start, "finish": booking.finish,
                "work_minutes": booking.work.minutes(), "cost_in_minor_units": booking.cost.to_string(),
            })
        }).collect::<Vec<_>>();
        let conflicts = resource
            .overallocations
            .iter()
            .skip(query.page.offset)
            .take(query.page.limit())
            .collect::<Vec<_>>();
        let count = resource.bookings.len().max(resource.overallocations.len());
        Ok(json!({
            "master_id": query.master_id, "revision": revision, "complete": view.is_complete(),
            "resource_id": resource.resource, "pool": resource.pool.owner(),
            "name": resource.name, "bookings": bookings,
            "overallocations": conflicts, "total_bookings": resource.bookings.len(),
            "total_overallocations": resource.overallocations.len(), "next_offset": query.page.next(count),
        }))
    }

    pub(crate) fn master_links(&self, edit: MasterLinkEdit, apply: bool) -> Result<Value> {
        self.edit_master(
            &edit.master_id,
            &edit.expected_revision,
            &edit.source_revisions,
            apply,
            |file| {
                file.links = edit
                    .links
                    .into_iter()
                    .map(TryInto::try_into)
                    .collect::<Result<_>>()?;
                Ok(())
            },
        )
    }

    pub(crate) fn master_leveling(&self, edit: MasterPoolEdit, apply: bool) -> Result<Value> {
        let leveling = match edit.leveling {
            PoolAction::Clear => None,
            PoolAction::Level {
                within_slack,
                split,
                independent,
                from,
                through,
            } => {
                let date = |value: Option<String>| -> Result<_> {
                    value
                        .map(|text| Ok(text.parse::<chrono::NaiveDate>()?))
                        .transpose()
                };
                let options = PoolLeveling {
                    within_slack,
                    split,
                    independent,
                    from: date(from)?,
                    through: date(through)?,
                };
                ensure!(
                    options.valid(),
                    "Enter a valid leveling date range with the start on or before the end."
                );
                Some(options)
            }
        };
        self.edit_master(
            &edit.master_id,
            &edit.expected_revision,
            &edit.source_revisions,
            apply,
            |file| {
                file.pool_leveling = leveling;
                Ok(())
            },
        )
    }

    fn edit_master(
        &self,
        id: &str,
        expected_revision: &str,
        expected_sources: &BTreeMap<String, String>,
        apply: bool,
        edit: impl FnOnce(&mut MasterFile) -> Result<()>,
    ) -> Result<Value> {
        let path = self.master_path(id)?;
        let (mut file, revision) = master::open(path)?;
        if revision != expected_revision {
            return Err(NativeSaveConflict::Changed.into());
        }
        edit(&mut file)?;
        let view = self.master_view(path, &file);
        if &source_revisions(&view) != expected_sources {
            return Err(fail(
                "stale_revision",
                "A linked file changed. Refresh the master before applying edits.",
            ));
        }
        let revision = if apply {
            if !view.is_complete() {
                anyhow::bail!(
                    "The master has unresolved items: {}",
                    view.problems
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(" · ")
                );
            }
            master::save(path, &file, Some(&revision))?
        } else {
            revision
        };
        Ok(summary(id, &file, &revision, &view))
    }
}

fn source_revisions(view: &MasterView) -> BTreeMap<String, String> {
    let mut revisions = view
        .projects
        .iter()
        .map(|(id, source)| (id.to_string(), source.revision.clone()))
        .collect::<BTreeMap<_, _>>();
    revisions.extend(
        view.masters
            .iter()
            .map(|(id, master)| (format!("master:{id}"), master.revision.clone())),
    );
    revisions.extend(view.pools.iter().map(|(scope, pool)| {
        (
            scope
                .owner()
                .map_or_else(|| "pool".into(), |id| format!("pool:{id}")),
            pool.revision.clone(),
        )
    }));
    revisions
}

fn summary(id: &str, file: &MasterFile, revision: &str, view: &MasterView) -> Value {
    let subprojects = view.entries.iter().map(|entry| {
        let source = view.projects.get(&entry.project);
        let nested = view.masters.get(&entry.project);
        let span = view.schedule.as_ref().map(|schedule| schedule.span(&entry.project));
        json!({
            "id": entry.project,
            "kind": if master::is_master(&entry.path) { "master" } else { "project" },
            "available": source.is_some() || nested.is_some(),
            "read_only": entry.read_only,
            "leveling_priority": entry.priority,
            "name": source.map(|source| &source.plan.name).or_else(|| nested.map(|nested| &nested.name)),
            "start": span.and_then(|span| span.start),
            "finish": span.and_then(|span| span.finish),
            "task_count": source.map(|source| source.plan.tasks.len())
                .or_else(|| nested.and_then(|_| span.map(|span| span.tasks))),
        })
    }).collect::<Vec<_>>();
    let links = view
        .links
        .iter()
        .map(|entry| json!({"link": entry.link, "owner": entry.owner, "schedule": entry.status}))
        .collect::<Vec<_>>();
    let resources = view.schedule.iter().flat_map(|schedule| &schedule.shared_resources).map(|resource| {
        json!({"id": resource.resource, "pool": resource.pool.owner(), "name": resource.name, "bookings": resource.bookings.len(), "overallocations": resource.overallocations.len()})
    }).collect::<Vec<_>>();
    json!({
        "master_id": id, "name": file.name, "revision": revision, "source_revisions": source_revisions(view),
        "complete": view.is_complete(), "subprojects": subprojects, "links": links, "shared_resources": resources,
        "pool_leveling": file.pool_leveling,
        "problems": view.problems.iter().map(ToString::to_string).collect::<Vec<_>>(),
    })
}
