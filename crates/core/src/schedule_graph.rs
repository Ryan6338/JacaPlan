use crate::{Link, Plan, PlanError, TaskId, TaskMode};
use std::{
    cmp::Reverse,
    collections::{BTreeSet, HashMap, HashSet},
};

#[derive(Clone, Copy)]
pub(crate) struct Edge {
    pub from: usize,
    pub to: usize,
    pub declared_target: usize,
    /// An edge without a link rolls a child's dates up to its parent.
    pub link: Option<Link>,
}

pub(crate) struct ScheduleGraph {
    pub incoming: Vec<Vec<Edge>>,
    pub outgoing: Vec<Vec<Edge>>,
    pub parents: Vec<Option<usize>>,
    ends: Vec<usize>,
    pub scheduled: Vec<bool>,
    pub linked: Vec<bool>,
    pub summary_finishes: Vec<Edge>,
}

impl ScheduleGraph {
    pub fn new(
        plan: &Plan,
        indices: &HashMap<TaskId, usize>,
        active: &[bool],
        modes: &[TaskMode],
    ) -> Result<Self, PlanError> {
        let count = plan.tasks.len();
        let parents: Vec<_> = plan.outline_parents().collect();
        let mut graph = Self {
            incoming: vec![Vec::new(); count],
            outgoing: vec![Vec::new(); count],
            parents,
            ends: (1..=count).collect(),
            scheduled: vec![false; count],
            linked: vec![false; count],
            summary_finishes: Vec::new(),
        };
        for row in (0..count).rev() {
            if let Some(parent) = graph.parents[row] {
                graph.ends[parent] = graph.ends[parent].max(graph.ends[row]);
            }
            if !active[row] || modes[row] == TaskMode::Placeholder {
                continue;
            }
            graph.scheduled[row] |= !plan.is_summary(row) || modes[row] == TaskMode::Manual;
            if graph.scheduled[row] {
                let mut parent = graph.parents[row];
                while let Some(to) = parent.filter(|&to| modes[to] == TaskMode::Placeholder) {
                    parent = graph.parents[to];
                }
                if let Some(to) = parent.filter(|&to| modes[to] == TaskMode::Automatic) {
                    graph.scheduled[to] = true;
                    graph.connect(Edge {
                        from: row,
                        to,
                        declared_target: to,
                        link: None,
                    });
                }
            }
        }

        for (to, task) in plan.tasks.iter().enumerate() {
            let mut seen = HashSet::new();
            for id in &task.predecessors {
                let &from = indices.get(id).ok_or(PlanError::MissingTask(*id))?;
                if !seen.insert(id) {
                    return Err(PlanError::Invalid(format!(
                        "{} has a duplicate predecessor #{}",
                        task.name, id
                    )));
                }
                graph.add_link(plan, modes, from, to, plan.link(task.id, *id))?;
            }
        }
        Ok(graph)
    }

    pub(crate) fn add_link(
        &mut self,
        plan: &Plan,
        modes: &[TaskMode],
        from: usize,
        to: usize,
        link: Link,
    ) -> Result<(), PlanError> {
        let task = &plan.tasks[to];
        let id = plan.tasks[from].id;
        if from == to {
            return Err(PlanError::Cycle(format!(
                "{} (#{id}) → {} (#{id})",
                task.name, task.name
            )));
        }
        if (from + 1..self.ends[from]).contains(&to) || (to + 1..self.ends[to]).contains(&from) {
            return Err(PlanError::Invalid(format!(
                "A summary cannot be linked to its own subtask ({} and {})",
                plan.tasks[from].name, task.name,
            )));
        }
        if !self.scheduled[from] || !self.scheduled[to] {
            return Ok(());
        }
        self.linked[from] = true;
        self.linked[to] = true;
        let edge = Edge {
            from,
            to,
            declared_target: to,
            link: Some(link),
        };
        self.connect(edge);
        if plan.is_summary(to) && modes[to] == TaskMode::Automatic {
            if link.kind.to_finish() {
                self.summary_finishes.push(edge);
            } else {
                let mut child = to + 1;
                while child < self.ends[to] {
                    if self.scheduled[child]
                        && (!plan.is_summary(child) || modes[child] == TaskMode::Manual)
                    {
                        self.connect(Edge { to: child, ..edge });
                    }
                    child = if modes[child] == TaskMode::Manual {
                        self.ends[child]
                    } else {
                        child + 1
                    };
                }
            }
        }
        Ok(())
    }

    pub fn connect(&mut self, edge: Edge) {
        self.incoming[edge.to].push(edge);
        self.outgoing[edge.from].push(edge);
    }

    /// Selectable finish drivers exclude children that already drive the external predecessor.
    pub fn finish_candidates(&self, edge: Edge) -> Vec<usize> {
        let mut ancestors = HashSet::new();
        let mut pending = vec![edge.from];
        while let Some(row) = pending.pop() {
            if ancestors.insert(row) {
                pending.extend(self.incoming[row].iter().map(|edge| edge.from));
            }
        }
        let mut pending = vec![edge.to];
        let mut candidates = Vec::new();
        while let Some(row) = pending.pop() {
            let mut children = self.incoming[row]
                .iter()
                .filter(|edge| edge.link.is_none())
                .peekable();
            if children.peek().is_some() {
                pending.extend(children.map(|edge| edge.from));
            } else if !ancestors.contains(&row) {
                candidates.push(row);
            }
        }
        candidates
    }

    pub fn order(&self, plan: &Plan, priorities: &[u16]) -> Result<Vec<usize>, PlanError> {
        let (order, degrees) = self.priority_order(plan, priorities, false);
        if let Some(mut row) = degrees.iter().position(|&degree| degree > 0) {
            // Following the remaining incoming edges isolates a cycle from its dependents.
            let mut positions = HashMap::new();
            let mut path = Vec::new();
            while !positions.contains_key(&row) {
                positions.insert(row, path.len());
                path.push(row);
                row = self.incoming[row]
                    .iter()
                    .find(|edge| degrees[edge.from] > 0)
                    .unwrap()
                    .from;
            }
            let names = path[positions[&row]..]
                .iter()
                .rev()
                .chain(std::iter::once(path.last().unwrap()))
                .map(|&row| format!("{} (#{})", plan.tasks[row].name, plan.tasks[row].id))
                .collect::<Vec<_>>();
            return Err(PlanError::Cycle(names.join(" → ")));
        }
        Ok(order)
    }

    pub fn backward_order(&self, plan: &Plan, priorities: &[u16]) -> Vec<usize> {
        self.priority_order(plan, priorities, true).0
    }

    fn priority_order(
        &self,
        plan: &Plan,
        priorities: &[u16],
        backward: bool,
    ) -> (Vec<usize>, Vec<usize>) {
        let (before, after) = if backward {
            (&self.outgoing, &self.incoming)
        } else {
            (&self.incoming, &self.outgoing)
        };
        let mut degrees = before.iter().map(Vec::len).collect::<Vec<_>>();
        let key = |row: usize| {
            let id = if plan.resources.leveled
                && plan.resources.leveling.order == crate::LevelOrder::Id
            {
                plan.tasks[row].id.0
            } else {
                0
            };
            (Reverse(priorities[row]), id, row)
        };
        let mut ready = self
            .scheduled
            .iter()
            .enumerate()
            .filter(|&(row, &scheduled)| scheduled && degrees[row] == 0)
            .map(|(row, _)| key(row))
            .collect::<BTreeSet<_>>();
        let mut order = Vec::with_capacity(self.scheduled.len());
        while let Some((_, _, row)) = ready.pop_first() {
            order.push(row);
            for edge in &after[row] {
                let next = if backward { edge.from } else { edge.to };
                degrees[next] -= 1;
                if degrees[next] == 0 {
                    ready.insert(key(next));
                }
            }
        }
        (order, degrees)
    }
}
