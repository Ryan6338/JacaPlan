use super::{
    ExternalLink, ExternalLinkStatus, LinkedProject, ProjectPath, SharedOverallocation,
    SharedResourceUsage, TaskRef, Window, link_status, pool::PreparedPool, propagate,
    schedule_project,
};
use crate::{
    LevelOptions, LevelScope, ResourceId, TaskId, TaskMode, Timing, WorkDuration,
    planning::valid_date, resource_schedule::PooledLeveling,
};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PoolLeveling {
    pub within_slack: bool,
    pub split: bool,
    pub independent: bool,
    pub from: Option<NaiveDate>,
    pub through: Option<NaiveDate>,
}

impl PoolLeveling {
    pub fn valid(&self) -> bool {
        self.from.is_none_or(valid_date)
            && self.through.is_none_or(valid_date)
            && self
                .from
                .zip(self.through)
                .is_none_or(|(from, through)| from <= through)
    }

    fn overlap(&self, conflict: &SharedOverallocation) -> u128 {
        let start = self.from.map_or(conflict.start, |date| {
            conflict.start.max(date.and_time(NaiveTime::MIN))
        });
        let end = self
            .through
            .and_then(|date| date.succ_opt())
            .map_or(conflict.finish, |date| {
                conflict.finish.min(date.and_time(NaiveTime::MIN))
            });
        minutes(start, end)
    }
}

type Projects = BTreeMap<ProjectPath, LinkedProject>;
type Adjustments = BTreeMap<ProjectPath, BTreeMap<TaskId, PooledLeveling>>;

pub(super) struct Leveler<'a> {
    pub pool: &'a PreparedPool,
    pub indices: &'a BTreeMap<TaskRef, usize>,
    pub incoming: &'a BTreeMap<ProjectPath, Vec<ExternalLink>>,
    pub links: &'a [ExternalLink],
    pub priorities: &'a BTreeMap<ProjectPath, u16>,
}

impl Leveler<'_> {
    pub fn apply(
        &self,
        scopes: &BTreeMap<Option<ProjectPath>, PoolLeveling>,
        projects: &mut Projects,
        usage: &mut Vec<SharedResourceUsage>,
    ) {
        let mut adjustments = Adjustments::new();
        for (scope, options) in scopes {
            if scope.as_ref().is_some_and(|scope| {
                scopes.keys().any(|parent| {
                    parent
                        .as_ref()
                        .is_none_or(|parent| parent != scope && scope.under(parent))
                })
            }) {
                continue;
            }
            let baseline = projects.clone();
            while self.level_next(
                scope.as_ref(),
                options,
                &baseline,
                projects,
                usage,
                &mut adjustments,
            ) {}
        }
    }

    fn row<'a>(&self, projects: &'a Projects, task: &TaskRef) -> &'a Timing {
        &projects[&task.project].rows()[self.indices[task]]
    }

    fn candidates(
        &self,
        scope: Option<&ProjectPath>,
        options: &PoolLeveling,
        projects: &Projects,
        usage: &[SharedResourceUsage],
    ) -> Vec<(TaskRef, BTreeSet<ResourceId>)> {
        let mut candidates = BTreeMap::<TaskRef, BTreeSet<ResourceId>>::new();
        for resource in usage {
            for conflict in &resource.overallocations {
                if options.overlap(conflict) == 0 {
                    continue;
                }
                for task in &conflict.tasks {
                    if scope.is_none_or(|root| task.project.under(root))
                        && let Some(id) = self.pool.local_resource(
                            &resource.pool,
                            resource.resource,
                            &task.project,
                        )
                    {
                        candidates.entry(task.clone()).or_default().insert(id);
                    }
                }
            }
        }

        let mut eligible = Vec::new();
        for (task, resources) in candidates {
            let project_priority = self.priorities.get(&task.project).copied().unwrap_or(500);
            let project = &projects[&task.project];
            let row = self.row(projects, &task);
            if project_priority == 1000
                || row.mode != TaskMode::Automatic
                || row.actual_finish.is_some()
                || row.percent_complete == 100
                || row.constraint.is_some_and(|rule| rule.kind.fixed())
                || row.manual_start
                || row.manual_finish
            {
                continue;
            }
            if let Some(settings) = project.plan.resources.tasks.get(&task.task) {
                let priority = settings.planning.priority;
                if priority == 1000 {
                    continue;
                }
                let key = (
                    project_priority,
                    priority,
                    Reverse(row.slack.unwrap_or(WorkDuration::ZERO)),
                    Reverse(row.start),
                );
                eligible.push((key, task, resources));
            }
        }
        eligible.sort_by(|(ka, a, _), (kb, b, _)| ka.cmp(kb).then_with(|| b.cmp(a)));
        eligible
            .into_iter()
            .map(|(_, task, resources)| (task, resources))
            .collect()
    }

    fn level_next(
        &self,
        scope: Option<&ProjectPath>,
        options: &PoolLeveling,
        baseline: &Projects,
        projects: &mut Projects,
        usage: &mut Vec<SharedResourceUsage>,
        adjustments: &mut Adjustments,
    ) -> bool {
        let before = score(usage, options);
        for (task, resources) in self.candidates(scope, options, projects, usage) {
            let project = &projects[&task.project];
            let plan = &project.plan;
            let row = self.row(projects, &task);
            let prior = &baseline[&task.project];
            let reference = self.row(baseline, &task);
            let limit = if !options.within_slack {
                None
            } else if plan.finish_anchor.is_some() {
                prior.start()
            } else {
                prior.finish().map(|finish| {
                    reference
                        .deadline
                        .map_or(finish, |deadline| finish.min(deadline))
                })
            };
            let resources = if options.independent {
                resources
            } else {
                plan.resources.tasks[&task.task]
                    .work_resources()
                    .map(|(id, _)| id)
                    .collect()
            };
            let request = PooledLeveling {
                options: LevelOptions {
                    scope: LevelScope::Resources(resources.clone()),
                    within_slack: options.within_slack,
                    split: options.split,
                    independent: options.independent,
                    ..LevelOptions::default()
                },
                bookings: self.pool.bookings(projects, &task, &resources),
                limit,
            };
            let mut trial_adjustments = adjustments.clone();
            trial_adjustments
                .entry(task.project.clone())
                .or_default()
                .insert(task.task, request);
            let mut trial = projects.clone();
            if self
                .reschedule(&task.project, &mut trial, &trial_adjustments)
                .is_err()
            {
                continue;
            }
            let adjusted = self.row(&trial, &task);
            if adjusted == row
                && trial[&task.project].schedule.resources == project.schedule.resources
            {
                continue;
            }
            let after = self.pool.usage(&trial);
            let (total, in_range) = score(&after, options);
            if total < before.0
                && in_range < before.1
                && self.respects_schedules(options, baseline, projects, &trial)
            {
                *projects = trial;
                *usage = after;
                *adjustments = trial_adjustments;
                return true;
            }
        }
        false
    }

    fn reschedule(
        &self,
        project: &ProjectPath,
        projects: &mut Projects,
        adjustments: &Adjustments,
    ) -> Result<(), crate::PlanError> {
        let incoming = self
            .incoming
            .get(project)
            .into_iter()
            .flatten()
            .map(|link| (Window::of(self.row(projects, &link.predecessor)), link));
        let (schedule, anchors) = schedule_project(
            &projects[project].plan,
            incoming,
            self.indices,
            &adjustments[project],
        )?;
        let linked = projects.get_mut(project).expect("linked project");
        linked.schedule = schedule.into();
        linked.external_tasks = anchors;
        if !self.links.is_empty() {
            propagate(
                projects,
                self.indices,
                self.incoming,
                self.links.len(),
                adjustments,
            )?;
        }
        Ok(())
    }

    fn respects_schedules(
        &self,
        options: &PoolLeveling,
        baseline: &Projects,
        before: &Projects,
        trial: &Projects,
    ) -> bool {
        trial.iter().all(|(id, project)| {
            let current = &before[id];
            let original = &baseline[id];
            let fits = !options.within_slack
                || (project.start() >= original.start() && project.finish() <= original.finish());
            fits && project.rows().iter().zip(current.rows()).all(|(row, old)| {
                (!row.constraint_conflict || old.constraint_conflict)
                    && (!row.dependency_conflict || old.dependency_conflict)
                    && (!options.within_slack || !row.deadline_missed || old.deadline_missed)
            })
        }) && self
            .links
            .iter()
            .all(|link| self.deficit(trial, link) <= self.deficit(before, link))
    }

    fn deficit(&self, projects: &Projects, link: &ExternalLink) -> u128 {
        match link_status(
            link.link,
            self.row(projects, &link.predecessor),
            &projects[&link.successor.project].plan,
            self.row(projects, &link.successor),
        ) {
            Ok(ExternalLinkStatus::Conflict {
                required,
                scheduled,
            }) => minutes(scheduled, required),
            Err(_) => u128::MAX,
            Ok(_) => 0,
        }
    }
}

fn minutes(start: NaiveDateTime, finish: NaiveDateTime) -> u128 {
    (finish - start).num_minutes().max(0) as u128
}

fn score(usage: &[SharedResourceUsage], options: &PoolLeveling) -> (u128, u128) {
    usage
        .iter()
        .flat_map(|resource| &resource.overallocations)
        .fold((0, 0), |(total, in_range), conflict| {
            let excess = u128::from(conflict.units - u64::from(conflict.capacity));
            (
                total + excess * minutes(conflict.start, conflict.finish),
                in_range + excess * options.overlap(conflict),
            )
        })
}
