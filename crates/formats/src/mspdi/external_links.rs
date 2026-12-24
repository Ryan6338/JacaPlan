use super::{
    Element, child, children, duration_minutes, element, flag, name, planning, value, xml_text,
};
use anyhow::{Context, Result, ensure};
use jacaplan_core::master::{
    ExternalLink, ExternalWindow, ProjectId, ProjectPath, StandaloneLink, TaskRef,
};
use jacaplan_core::{Plan, TaskId, WorkDuration};
use std::collections::{BTreeMap, BTreeSet};

struct Snapshot {
    source: String,
    name: String,
    window: ExternalWindow,
}

#[derive(Default)]
pub(super) struct Imported {
    snapshots: BTreeMap<TaskId, Snapshot>,
    projects: BTreeMap<String, ProjectPath>,
    referenced: BTreeSet<TaskId>,
}

impl Imported {
    pub(super) fn read(root: Element<'_, '_>) -> Result<Self> {
        let mut external = Self::default();
        let Some(tasks) = child(root, "Tasks") else {
            return Ok(external);
        };
        for task in children(tasks, "Task")
            .filter(|&node| flag(node, "ExternalTask") && !flag(node, "IsNull"))
        {
            let id = value(task, "UID")
                .context("External task has no UID")?
                .parse::<u32>()?;
            let snapshot = (|| {
                ensure!(
                    id > 0 && id < i32::MAX as u32 && !flag(task, "Summary"),
                    "invalid external task UID or summary"
                );
                let source =
                    value(task, "ExternalTaskProject").context("missing ExternalTaskProject")?;
                let start = planning::date(task, "Start")?.context("missing cached Start")?;
                let finish = planning::date(task, "Finish")?.context("missing cached Finish")?;
                let minutes = value(task, "Duration")
                    .and_then(duration_minutes)
                    .context("missing or invalid cached Duration")?;
                ensure!(
                    finish >= start && minutes <= (finish - start).num_minutes() as u64,
                    "invalid cached schedule window"
                );
                Ok(Snapshot {
                    source: source.into(),
                    name: name(task, "Name").unwrap_or("External task").into(),
                    window: ExternalWindow {
                        start,
                        finish,
                        duration: WorkDuration::from_minutes(minutes),
                    },
                })
            })()
            .with_context(|| format!("External task #{id}"))?;
            ensure!(
                external.snapshots.insert(TaskId(id), snapshot).is_none(),
                "Duplicate external task #{id}"
            );
        }
        Ok(external)
    }

    pub(super) fn predecessor(
        &mut self,
        node: Element<'_, '_>,
        successor: TaskId,
    ) -> Result<StandaloneLink> {
        let id = TaskId(
            value(node, "PredecessorUID")
                .context("missing PredecessorUID")?
                .parse()?,
        );
        let source = value(node, "CrossProjectName").context("missing CrossProjectName")?;
        let snapshot = self
            .snapshots
            .get(&id)
            .filter(|row| row.source == source)
            .with_context(|| format!("no cached dates for predecessor #{id} from {source}"))?;
        let link = planning::read_link(node)?;
        let next_project = ProjectPath::from(ProjectId(self.projects.len() as u32 + 2));
        let project = self
            .projects
            .entry(snapshot.source.clone())
            .or_insert(next_project)
            .clone();
        self.referenced.insert(id);
        Ok(StandaloneLink {
            link: ExternalLink {
                predecessor: TaskRef { project, task: id },
                successor: TaskRef {
                    project: ProjectId(1).into(),
                    task: successor,
                },
                link,
            },
            source_name: snapshot.source.clone(),
            task_name: snapshot.name.clone(),
            window: snapshot.window,
        })
    }

    pub(super) fn check(self, plan: &Plan, issues: &mut BTreeSet<String>) {
        for id in self.snapshots.keys() {
            if plan.index(*id).is_some() || !self.referenced.contains(id) {
                issues.insert(format!(
                    "External task #{id}: duplicate UID or unreferenced external snapshot"
                ));
            }
        }
    }
}

pub(super) fn exportable<'a>(
    plan: &'a Plan,
    issues: &mut BTreeSet<String>,
) -> BTreeMap<TaskId, &'a StandaloneLink> {
    let mut sources: BTreeMap<TaskId, &StandaloneLink> = BTreeMap::new();
    for row in &plan.external_links.entries {
        let id = row.link.predecessor.task;
        let successor = row.link.successor.task;
        if !plan.external_links.master.as_os_str().is_empty() {
            issues.insert(format!("Task #{successor}, predecessor #{id}: cached external predecessors from a JacaPlan master have no Project file identity"));
            continue;
        }
        if id.0 == 0
            || id.0 >= i32::MAX as u32
            || plan.index(id).is_some()
            || plan.index(successor).is_none()
            || row.source_name.trim().is_empty()
            || !xml_text(&row.source_name)
            || !xml_text(&row.task_name)
            || !planning::in_range(row.window.start)
            || !planning::in_range(row.window.finish)
            || row.window.finish < row.window.start
            || row.window.duration.minutes()
                > (row.window.finish - row.window.start).num_minutes() as u64
            || sources.get(&id).is_some_and(|other| {
                other.link.predecessor != row.link.predecessor
                    || other.source_name != row.source_name
                    || other.task_name != row.task_name
                    || other.window != row.window
            })
        {
            issues.insert(format!("Task #{successor}, predecessor #{id}: unresolved external project identity or schedule window"));
        } else {
            sources.insert(id, row);
        }
    }
    sources
}

pub(super) fn write_tasks(
    xml: &mut String,
    start_index: usize,
    sources: BTreeMap<TaskId, &StandaloneLink>,
) {
    for (index, (task, source)) in (start_index..).zip(sources) {
        xml.push_str("    <Task>\n");
        element(xml, 6, "UID", task);
        element(xml, 6, "ID", index);
        element(xml, 6, "Name", &source.task_name);
        element(xml, 6, "OutlineLevel", 1);
        element(
            xml,
            6,
            "Start",
            source.window.start.format("%Y-%m-%dT%H:%M:%S"),
        );
        element(
            xml,
            6,
            "Finish",
            source.window.finish.format("%Y-%m-%dT%H:%M:%S"),
        );
        element(
            xml,
            6,
            "Duration",
            super::resources::xml_duration(source.window.duration),
        );
        element(xml, 6, "ExternalTask", 1);
        element(xml, 6, "ExternalTaskProject", &source.source_name);
        xml.push_str("    </Task>\n");
    }
}
