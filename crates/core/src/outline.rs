use crate::{MAX_DEPTH, Plan, TaskId};
use std::collections::BTreeSet;

/// A drop is a gap in the original outline. The lower half of a summary
/// targets the gap before its first child, even if the summary is folded.
pub(crate) struct Placement {
    insertion: usize,
    moved_depths: Vec<Option<usize>>,
}

impl Placement {
    pub(crate) fn new<T, K: Copy + Ord>(
        rows: &[T],
        selection: &[K],
        anchor: usize,
        after: bool,
        describe: impl Fn(&T) -> (K, usize),
    ) -> Option<Self> {
        let (_, depth) = describe(rows.get(anchor)?);
        let child = after
            && rows
                .get(anchor + 1)
                .is_some_and(|row| describe(row).1 > depth);
        let target = depth + usize::from(child);
        let mut pending: BTreeSet<_> = selection.iter().copied().collect();
        if pending.is_empty() {
            return None;
        }
        let mut insertion = 0;
        let mut moved_depths = Vec::with_capacity(rows.len());
        let mut root = None;
        for (i, row) in rows.iter().enumerate() {
            let (id, level) = describe(row);
            // A selected descendant travels with its root exactly once.
            let selected = pending.remove(&id);
            if root.is_none_or(|start| level <= start) {
                root = selected.then_some(level);
            }
            if let Some(start) = root {
                let new_level = target + (level - start);
                if i == anchor || new_level > MAX_DEPTH {
                    return None;
                }
                moved_depths.push(Some(new_level));
            } else {
                if i < anchor + usize::from(after) {
                    insertion += 1;
                }
                moved_depths.push(None);
            }
        }
        pending.is_empty().then_some(Self {
            insertion,
            moved_depths,
        })
    }

    pub(crate) fn apply<T>(self, rows: &mut Vec<T>, set_depth: impl Fn(&mut T, usize)) {
        let mut block = Vec::new();
        let mut kept = Vec::with_capacity(rows.len());
        for (mut row, depth) in rows.drain(..).zip(self.moved_depths) {
            if let Some(depth) = depth {
                set_depth(&mut row, depth);
                block.push(row);
            } else {
                kept.push(row);
            }
        }
        kept.splice(self.insertion..self.insertion, block);
        *rows = kept;
    }
}

impl Plan {
    pub(crate) fn task_placement(
        &self,
        tasks: &[TaskId],
        anchor: TaskId,
        after: bool,
    ) -> Option<Placement> {
        Placement::new(&self.tasks, tasks, self.index(anchor)?, after, |task| {
            (task.id, task.depth)
        })
    }

    pub fn can_reorder_tasks(&self, tasks: &[TaskId], anchor: TaskId, after: bool) -> bool {
        self.task_placement(tasks, anchor, after).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grouped_drop_preserves_descendants_and_rejects_excessive_depth() {
        let mut rows = vec![(1, 0), (2, 1), (3, 0), (4, 1), (5, 2), (6, 0), (7, 0)];
        let placement = Placement::new(&rows, &[6, 3, 4], 0, true, |&row| row).unwrap();
        placement.apply(&mut rows, |row, depth| row.1 = depth);
        assert_eq!(
            rows,
            [(1, 0), (3, 1), (4, 2), (5, 3), (6, 1), (2, 1), (7, 0)]
        );
        let mut deep: Vec<_> = (0..=MAX_DEPTH).map(|depth| (depth, depth)).collect();
        deep.extend([(100, 0), (101, 1)]);
        assert!(Placement::new(&deep, &[100], MAX_DEPTH, true, |&row| row).is_none());
        assert!(Placement::new(&deep, &[100], 101, false, |&row| row).is_none());
    }
}
