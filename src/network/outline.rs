use jacaplan_core::TaskId;
use std::collections::BTreeSet;

#[derive(Clone)]
pub(super) struct SummaryDisplay {
    pub visible: bool,
    pub project: bool,
    pub grouped: bool,
    pub collapsed: BTreeSet<TaskId>,
}

impl Default for SummaryDisplay {
    fn default() -> Self {
        Self {
            visible: true,
            project: false,
            grouped: false,
            collapsed: BTreeSet::new(),
        }
    }
}

impl SummaryDisplay {
    pub fn toggle(&mut self, task: TaskId) {
        if !self.collapsed.remove(&task) {
            self.collapsed.insert(task);
        }
    }
}
