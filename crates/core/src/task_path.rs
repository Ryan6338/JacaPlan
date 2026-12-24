use crate::{Plan, Schedule, TaskId, TaskMode};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct TaskPathOptions {
    pub predecessors: bool,
    pub driving_predecessors: bool,
    pub successors: bool,
    pub driven_successors: bool,
}

impl TaskPathOptions {
    pub const ALL: Self = Self {
        predecessors: true,
        driving_predecessors: true,
        successors: true,
        driven_successors: true,
    };

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct PathLink {
    pub predecessor: TaskId,
    pub successor: TaskId,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct TaskPath {
    pub tasks: BTreeSet<TaskId>,
    pub links: BTreeSet<PathLink>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
pub struct TaskPaths {
    pub predecessors: TaskPath,
    pub driving_predecessors: TaskPath,
    pub successors: TaskPath,
    pub driven_successors: TaskPath,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Driver {
    pub link: PathLink,
    pub target: TaskId,
    pub source_finish: bool,
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum Port {
    Task(TaskId),
    Start(TaskId),
    Finish(TaskId),
}

impl Port {
    fn task(self) -> TaskId {
        match self {
            Self::Task(id) | Self::Start(id) | Self::Finish(id) => id,
        }
    }
}

type Neighbor = (Port, Option<PathLink>);

#[derive(Default)]
struct Routes {
    incoming: HashMap<Port, Vec<Neighbor>>,
    outgoing: HashMap<Port, Vec<Neighbor>>,
}

impl Routes {
    fn connect(&mut self, from: Port, to: Port, link: Option<PathLink>) {
        self.incoming.entry(to).or_default().push((from, link));
        self.outgoing.entry(from).or_default().push((to, link));
    }

    fn walk(&self, task: TaskId, backwards: bool) -> TaskPath {
        let routes = if backwards {
            &self.incoming
        } else {
            &self.outgoing
        };
        let mut pending = vec![
            (Port::Task(task), false),
            (Port::Start(task), false),
            (Port::Finish(task), false),
        ];
        let mut visited = HashSet::new();
        let mut path = TaskPath::default();
        while let Some((port, linked)) = pending.pop() {
            if !visited.insert((port, linked)) {
                continue;
            }
            if linked {
                path.tasks.insert(port.task());
            }
            for &(other, link) in routes.get(&port).into_iter().flatten() {
                if let Some(link) = link {
                    path.links.insert(link);
                    path.tasks
                        .extend([port.task(), link.predecessor, link.successor]);
                }
                pending.push((other, linked || link.is_some()));
            }
        }
        path.tasks.remove(&task);
        path
    }
}

impl Schedule {
    /// Trace declared task links and links that bind the scheduled task dates.
    pub fn task_paths(&self, plan: &Plan, task: TaskId, options: TaskPathOptions) -> TaskPaths {
        let mut paths = TaskPaths::default();
        if options.predecessors || options.successors {
            let mut routes = Routes::default();
            for successor in &plan.tasks {
                for predecessor in successor.predecessors.iter().copied().chain(
                    self.procurement
                        .dependencies(successor.id)
                        .map(|d| d.predecessor),
                ) {
                    let link = PathLink {
                        predecessor,
                        successor: successor.id,
                    };
                    routes.connect(
                        Port::Task(predecessor),
                        Port::Task(successor.id),
                        Some(link),
                    );
                }
            }
            if options.predecessors {
                paths.predecessors = routes.walk(task, true);
            }
            if options.successors {
                paths.successors = routes.walk(task, false);
            }
        }
        if options.driving_predecessors || options.driven_successors {
            let routes = self.driving_routes(plan, &self.drivers);
            if options.driving_predecessors {
                paths.driving_predecessors = routes.walk(task, true);
            }
            if options.driven_successors {
                paths.driven_successors = routes.walk(task, false);
            }
        }
        paths
    }

    fn driving_routes(&self, plan: &Plan, drivers: &[Driver]) -> Routes {
        let mut routes = Routes::default();
        let mut rolled_up = HashSet::new();
        let mut nesting: Vec<(TaskId, usize)> = Vec::new();
        for (index, (task, timing)) in plan.tasks.iter().zip(&self.rows).enumerate() {
            nesting.truncate(task.depth);
            let auto_summary = plan.is_summary(index) && timing.mode == TaskMode::Automatic;
            if auto_summary {
                rolled_up.insert(task.id);
            }
            if timing.scheduled
                && timing.active
                && let Some(&(parent, parent_index)) = nesting
                    .iter()
                    .rev()
                    .find(|(_, parent)| self.rows[*parent].mode != TaskMode::Placeholder)
            {
                let summary = &self.rows[parent_index];
                if summary.active && summary.scheduled && rolled_up.contains(&parent) {
                    if timing.start == summary.start {
                        let from = if auto_summary {
                            Port::Start(task.id)
                        } else {
                            Port::Task(task.id)
                        };
                        routes.connect(from, Port::Start(parent), None);
                    }
                    if timing.finish == summary.finish {
                        let from = if auto_summary {
                            Port::Finish(task.id)
                        } else {
                            Port::Task(task.id)
                        };
                        routes.connect(from, Port::Finish(parent), None);
                    }
                }
            }
            nesting.push((task.id, index));
        }
        for driver in drivers {
            let predecessor = driver.link.predecessor;
            let source = if !rolled_up.contains(&predecessor) {
                Port::Task(predecessor)
            } else if driver.source_finish {
                Port::Finish(predecessor)
            } else {
                Port::Start(predecessor)
            };
            routes.connect(source, Port::Task(driver.target), Some(driver.link));
        }
        routes
    }

    /// Trace only the dates that control the current project finish. A manual
    /// date can drive successors, but incoming links cannot move that date.
    pub(crate) fn finish_drivers(
        &self,
        plan: &Plan,
        local_rows: usize,
        drivers: &[Driver],
    ) -> HashSet<TaskId> {
        let routes = self.driving_routes(plan, drivers);
        let mut pending = Vec::new();
        for (index, row) in self.rows.iter().take(local_rows).enumerate() {
            if row.scheduled && Some(row.finish) == self.finish {
                pending.push(
                    if plan.is_summary(index) && row.mode == TaskMode::Automatic {
                        Port::Finish(row.task)
                    } else {
                        Port::Task(row.task)
                    },
                );
            }
        }
        let mut visited = HashSet::new();
        while let Some(port) = pending.pop() {
            if !visited.insert(port) {
                continue;
            }
            if let Some(incoming) = routes.incoming.get(&port) {
                // A summary starts at its earliest child. Moving just one of
                // several tied starts leaves the other children in place.
                if matches!(port, Port::Start(_)) && incoming.len() > 1 {
                    continue;
                }
                pending.extend(incoming.iter().map(|&(from, _)| from));
            }
        }
        visited.into_iter().map(Port::task).collect()
    }
}
