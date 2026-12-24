//! Calculates a hosted master from the plans visible to the member.

use std::collections::BTreeMap;

use crate::{
    master::{
        self, ExternalLink, ExternalLinkStatus, LinkedProject, PoolScope, ProjectId, ProjectPath,
        SharedResourceUsage, Subproject, TaskRef,
    },
    server_api::{SharedMaster, SharedMasterTask},
};

pub struct SharedMasterSchedule {
    pub projects: BTreeMap<String, LinkedProject>,
    pub status: Vec<Option<ExternalLinkStatus>>,
    pub shared_resources: Vec<SharedResourceUsage>,
    pub project_ids: BTreeMap<ProjectPath, String>,
}

impl SharedMasterSchedule {
    pub fn calculate(master: &SharedMaster) -> Result<Self, String> {
        let mut names = BTreeMap::new();
        let mut endpoints = BTreeMap::new();
        let mut sources = BTreeMap::new();
        let mut priorities = BTreeMap::new();
        let provider = master.pool.as_ref().and_then(|pool| {
            master.sources.iter().find(|source| {
                source.project == pool.project
                    && source.shared_resources
                    && source.editor.access.resources.read
            })
        });
        let pools = provider.map_or_else(BTreeMap::new, |provider| {
            BTreeMap::from([(PoolScope::Root, &provider.editor.plan)])
        });
        let own_project = master.own_editor.as_ref().filter(|editor| {
            editor.access.can_read_schedule()
                && master.pool.as_ref().is_some_and(|pool| {
                    pool.sources
                        .get(&master.project.id)
                        .is_some_and(|source| !source.sharing.bindings.is_empty())
                })
        });
        let plans = master
            .sources
            .iter()
            .map(|source| (&source.project, &source.editor))
            .chain(own_project.map(|editor| (&master.project.id, editor)));
        for (project, editor) in plans.filter(|(_, editor)| editor.access.tasks.read) {
            let id = u32::try_from(sources.len() + 1)
                .map_err(|_| "The master contains too many linked projects.")?;
            let path = ProjectPath::from(ProjectId(id));
            if project != &master.project.id && editor.access.can_read_schedule() {
                endpoints.insert(project, path.clone());
            }
            let shared = provider
                .zip(master.pool.as_ref())
                .and_then(|(provider, pool)| {
                    let shared = pool.sources.get(project)?;
                    let plan = &editor.plan;
                    if !editor.access.can_read_schedule()
                        || plan.resources.currency != provider.editor.plan.resources.currency
                    {
                        return None;
                    }
                    let mut sharing = shared.sharing.clone();
                    sharing.bindings.retain(|local, shared| {
                        plan.resources
                            .pool
                            .get(local)
                            .zip(provider.editor.plan.resources.pool.get(shared))
                            .is_some_and(|(local, shared)| local.kind == shared.kind)
                    });
                    priorities.insert(path.clone(), shared.priority);
                    Some(sharing)
                });
            names.insert(path.clone(), project.clone());
            sources.insert(
                path,
                Subproject {
                    plan: editor.plan.clone(),
                    pool: shared.as_ref().map(|_| PoolScope::Root),
                    sharing: shared.unwrap_or_default(),
                },
            );
        }
        let resolve = |task: &SharedMasterTask| {
            Some(TaskRef {
                project: endpoints.get(&task.project)?.clone(),
                task: task.task,
            })
        };
        let mut status = vec![None; master.dependencies.len()];
        let mut rows = Vec::new();
        let links: Vec<_> = master
            .dependencies
            .iter()
            .enumerate()
            .filter_map(|(row, dependency)| {
                let predecessor = resolve(&dependency.predecessor)?;
                let successor = resolve(&dependency.successor)?;
                if sources[&predecessor.project]
                    .plan
                    .index(predecessor.task)
                    .is_none()
                    || sources[&successor.project]
                        .plan
                        .index(successor.task)
                        .is_none()
                {
                    status[row] = Some(ExternalLinkStatus::Inactive);
                    return None;
                }
                rows.push(row);
                Some(ExternalLink {
                    predecessor,
                    successor,
                    link: dependency.link,
                })
            })
            .collect();
        let leveling = master
            .pool
            .as_ref()
            .and_then(|pool| pool.leveling.clone())
            .filter(|_| !pools.is_empty())
            .map_or_else(BTreeMap::new, |leveling| BTreeMap::from([(None, leveling)]));
        let result =
            master::calculate_with_leveling(sources, &links, &pools, &leveling, &priorities)
                .map_err(|error| error.to_string())?;
        for (row, (_, state)) in rows.into_iter().zip(result.links) {
            status[row] = Some(state);
        }
        let projects = result
            .projects
            .into_iter()
            .filter_map(|(path, project)| Some((names.get(&path)?.clone(), project)))
            .collect();
        Ok(Self {
            projects,
            status,
            shared_resources: result.shared_resources,
            project_ids: names,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Command, Plan, Session, WorkDuration,
        server_api::{
            EditorSnapshot, ProjectAccess, ProjectSummary, SharedMasterDependency,
            SharedMasterSource,
        },
    };

    #[test]
    fn hosted_dependency_moves_the_successor_only_when_both_schedules_are_readable() {
        let (design, predecessor) = source("123456789012", 4);
        let (build, successor) = source("123456789013", 1);
        let build_id = build.project.clone();
        let mut master = SharedMaster {
            project: ProjectSummary {
                id: "1".into(),
                name: "Program".into(),
                access: ProjectAccess::OWNER,
                can_delete: false,
            },
            revision: 1,
            sources: vec![design, build],
            own_editor: None,
            dependencies: vec![],
            pool: None,
        };
        let initial = SharedMasterSchedule::calculate(&master).unwrap().projects[&build_id].start();
        master.dependencies.push(SharedMasterDependency {
            predecessor,
            successor,
            link: Default::default(),
        });

        let linked = SharedMasterSchedule::calculate(&master).unwrap();
        assert!(linked.projects[&build_id].start() > initial);
        assert!(matches!(
            linked.status[0],
            Some(ExternalLinkStatus::Satisfied { .. })
        ));

        master.sources[0].editor.access.settings.read = false;
        let limited = SharedMasterSchedule::calculate(&master).unwrap();
        assert_eq!(limited.projects[&build_id].start(), initial);
        assert_eq!(limited.status[0], None);

        master.sources[0].editor.access = ProjectAccess::OWNER;
        master.sources[0].editor.plan = Plan::new("Removed task", Default::default());
        let missing = SharedMasterSchedule::calculate(&master).unwrap();
        assert_eq!(missing.projects[&build_id].start(), initial);
        assert_eq!(missing.status[0], Some(ExternalLinkStatus::Inactive));
    }

    #[test]
    fn hosted_pool_rolls_up_visible_bookings_and_levels_conflicts() {
        use crate::server_api::{SharedMasterPool, SharedPoolSource};
        use crate::{AssignmentAmount, Resource, ResourceId, ResourceKind, TaskResources};

        let (mut provider, _) = source("7", 1);
        let (mut installation, install_task) = source("8", 1);
        let (mut commissioning, commission_task) = source("9", 1);
        let crew = ResourceId(1);
        provider.shared_resources = true;
        for plan in [
            &mut provider.editor.plan,
            &mut installation.editor.plan,
            &mut commissioning.editor.plan,
        ] {
            plan.resources
                .pool
                .insert(crew, Resource::new(crew, "Crew", ResourceKind::Work));
            plan.resources.next_id = 2;
        }
        for (source, task) in [
            (&mut installation, install_task),
            (&mut commissioning, commission_task),
        ] {
            let mut resources = TaskResources::default();
            resources
                .assignments
                .insert(crew, AssignmentAmount::WorkUnits(10_000));
            source
                .editor
                .plan
                .resources
                .tasks
                .insert(task.task, resources);
        }

        let mut using_crew = SharedPoolSource::default();
        using_crew.sharing.bindings.insert(crew, crew);
        let mut master = SharedMaster {
            project: ProjectSummary {
                id: "1".into(),
                name: "Master".into(),
                access: ProjectAccess::OWNER,
                can_delete: false,
            },
            revision: 1,
            sources: vec![provider, installation, commissioning],
            own_editor: None,
            dependencies: vec![],
            pool: Some(SharedMasterPool {
                project: "7".into(),
                leveling: None,
                sources: BTreeMap::from([
                    ("8".into(), using_crew.clone()),
                    ("9".into(), using_crew),
                ]),
            }),
        };
        let calculated = SharedMasterSchedule::calculate(&master).unwrap();
        let resource = &calculated.shared_resources[0];
        assert_eq!(resource.bookings.len(), 2);
        assert!(!resource.overallocations.is_empty());

        master.pool.as_mut().unwrap().leveling = Some(Default::default());
        let leveled = SharedMasterSchedule::calculate(&master).unwrap();
        assert!(leveled.shared_resources[0].overallocations.is_empty());

        master.sources[2].editor.access.tasks.read = false;
        let restricted = SharedMasterSchedule::calculate(&master).unwrap();
        assert_eq!(restricted.shared_resources[0].bookings.len(), 1);
    }

    fn source(id: &str, days: u64) -> (SharedMasterSource, SharedMasterTask) {
        let mut session = Session::new(Plan::new(id, Default::default())).unwrap();
        let duration = WorkDuration::DAY.minutes() * days;
        let task = session
            .execute(Command::AddLinked {
                name: format!("Task {id}"),
                duration: WorkDuration::from_minutes(duration).into(),
                predecessors: Vec::new(),
                after: None,
            })
            .unwrap()
            .unwrap();
        (
            SharedMasterSource {
                project: id.into(),
                shared_resources: false,
                editor: EditorSnapshot {
                    revision: 1,
                    access: ProjectAccess::OWNER,
                    plan: session.plan().clone(),
                },
            },
            SharedMasterTask {
                project: id.into(),
                task,
            },
        )
    }
}
