use crate::{Plan, Schedule, Task};
use chrono::NaiveDateTime;
use std::collections::BTreeMap;

impl Plan {
    /// Each date has one marker, with its milestones listed in outline order.
    pub fn milestone_rollups<'a>(
        &'a self,
        schedule: &Schedule,
        summary: usize,
    ) -> BTreeMap<NaiveDateTime, Vec<&'a Task>> {
        let mut markers: BTreeMap<NaiveDateTime, Vec<&Task>> = BTreeMap::new();
        let Some(parent) = self.tasks.get(summary) else {
            return markers;
        };
        for (task, timing) in self.tasks[summary + 1..]
            .iter()
            .zip(&schedule.rows[summary + 1..])
        {
            if task.depth <= parent.depth {
                break;
            }
            if timing.active
                && timing.scheduled
                && timing.milestone
                && self
                    .task_rules
                    .get(&task.id)
                    .is_some_and(|rules| rules.rollup_milestone)
            {
                markers
                    .entry(timing.finish.datetime())
                    .or_default()
                    .push(task);
            }
        }
        markers
    }
}
