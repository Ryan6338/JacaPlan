use super::*;

/// Calculated from leaf work only. Totals are never stored on the parent.
#[derive(Clone, Debug, Default)]
pub struct Summary {
    pub count: usize,
    pub done: usize,
    pub blocked: usize,
    pub unestimated: usize,
    pub remaining_minutes: u64,
    pub completed_minutes: u64,
    pub blocks: BTreeSet<TaskId>,
    pub unplanned: bool,
    started: bool,
}

impl Summary {
    pub fn status(&self) -> Status {
        if self.count == 0 {
            Status::Ready
        } else if self.done == self.count {
            Status::Done
        } else if self.blocked == self.count - self.done {
            Status::Blocked
        } else if self.started {
            Status::InProgress
        } else {
            Status::Ready
        }
    }

    pub fn single_block(&self) -> Option<TaskId> {
        if !self.unplanned && self.blocks.len() == 1 {
            self.blocks.first().copied()
        } else {
            None
        }
    }

    fn add(&mut self, item: &Item) {
        let details = &item.details;
        self.count += 1;
        self.started |= matches!(details.status, Status::InProgress | Status::Done)
            || !details.completed.is_zero()
            || item.history.iter().any(|h| !h.completed.is_zero());
        self.blocked += usize::from(details.status == Status::Blocked);
        if details.status == Status::Done {
            self.done += 1;
        } else if let Some(remaining) = details.remaining {
            self.remaining_minutes = self.remaining_minutes.saturating_add(remaining.minutes());
        } else {
            self.unestimated += 1;
        }
        if let Some(block) = item.block {
            self.blocks.insert(block);
        } else {
            self.unplanned = true;
        }
    }
}

impl Item {
    pub fn completed_in(&self, includes: impl Fn(Option<TaskId>) -> bool) -> u64 {
        let current = if includes(self.block) {
            self.details.completed.minutes()
        } else {
            0
        };
        self.history
            .iter()
            .filter(|entry| includes(Some(entry.from.task)))
            .fold(current, |sum, entry| {
                sum.saturating_add(entry.completed.minutes())
            })
    }
}

impl Backlog {
    pub fn row(&self, id: ItemId) -> Option<usize> {
        self.items.iter().position(|item| item.id == id)
    }

    pub fn summary(&self, id: ItemId) -> Option<Summary> {
        let row = self.row(id)?;
        if !self.is_summary(row) {
            return None;
        }
        self.summaries(|_, _| true)[row].take()
    }

    pub fn is_summary(&self, row: usize) -> bool {
        self.items
            .get(row + 1)
            .is_some_and(|next| next.depth > self.items[row].depth)
    }

    pub fn end(&self, row: usize) -> usize {
        let depth = self.items[row].depth;
        (row + 1..self.items.len())
            .find(|&i| self.items[i].depth <= depth)
            .unwrap_or(self.items.len())
    }

    pub fn parent(&self, row: usize) -> Option<usize> {
        let depth = self.items[row].depth;
        (0..row).rev().find(|&i| self.items[i].depth < depth)
    }

    pub fn leaves(&self) -> impl Iterator<Item = &Item> {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(row, item)| (!self.is_summary(row)).then_some(item))
    }

    /// The predicate is applied separately to the current block and to historic effort.
    pub fn summaries(
        &self,
        include: impl Fn(&Item, Option<TaskId>) -> bool,
    ) -> Vec<Option<Summary>> {
        let mut sums = vec![None; self.items.len()];
        let mut ancestors: Vec<usize> = Vec::new();
        for (row, item) in self.items.iter().enumerate() {
            ancestors.truncate(item.depth);
            if self.is_summary(row) {
                sums[row] = Some(Summary::default());
                ancestors.push(row);
                continue;
            }
            let included = include(item, item.block);
            let completed = item.completed_in(|block| include(item, block));
            for &ancestor in &ancestors {
                let sum = sums[ancestor].as_mut().unwrap();
                sum.completed_minutes = sum.completed_minutes.saturating_add(completed);
                if included {
                    sum.add(item);
                }
            }
        }
        sums
    }

    /// Expand parent selections once, even if both a parent and a child were checked.
    pub fn selected_leaves(&self, ids: &BTreeSet<ItemId>) -> BTreeSet<ItemId> {
        let mut until = 0;
        let mut selected = BTreeSet::new();
        for (row, item) in self.items.iter().enumerate() {
            if row >= until && ids.contains(&item.id) {
                until = self.end(row);
            }
            if row < until && !self.is_summary(row) {
                selected.insert(item.id);
            }
        }
        selected
    }

    pub fn sibling(&self, row: usize, down: bool) -> Option<usize> {
        let depth = self.items[row].depth;
        let next = if down {
            self.end(row)
        } else {
            (0..row).rev().find(|&i| self.items[i].depth <= depth)?
        };
        self.items
            .get(next)
            .filter(|item| item.depth == depth)
            .map(|_| next)
    }

    pub(super) fn allocate(&mut self) -> Result<ItemId, PlanError> {
        let id = ItemId(self.next_id);
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| invalid("Backlog item IDs exhausted."))?;
        Ok(id)
    }

    /// Move an existing item's own work to a child when it first becomes a summary.
    fn promote(&mut self, row: usize) -> Result<(), PlanError> {
        ensure(
            self.items[row].depth < crate::MAX_DEPTH,
            "Maximum backlog depth reached.",
        )?;
        if self.is_summary(row) {
            return Ok(());
        }
        let item = &mut self.items[row];
        let summary = Details {
            title: item.details.title.clone(),
            owner: item.details.owner,
            ..Details::default()
        };
        let work = std::mem::replace(&mut item.details, summary);
        let block = item.block.take();
        if work.status != Status::Ready
            || work.remaining.is_some()
            || !work.completed.is_zero()
            || !item.history.is_empty()
        {
            let history = std::mem::take(&mut item.history);
            let depth = item.depth + 1;
            let id = self.allocate()?;
            self.items.insert(
                row + 1,
                Item {
                    id,
                    depth,
                    block,
                    history,
                    details: work,
                },
            );
        }
        Ok(())
    }

    pub(super) fn add_child(
        &mut self,
        parent: ItemId,
        mut details: Details,
        block: Option<TaskId>,
    ) -> Result<(), PlanError> {
        let row = self.index(parent)?;
        self.promote(row)?;
        let at = self.end(row);
        let id = self.allocate()?;
        details.title = details.title.trim().into();
        self.items.insert(
            at,
            Item {
                id,
                depth: self.items[row].depth + 1,
                details,
                block,
                history: vec![],
            },
        );
        Ok(())
    }

    pub(super) fn change_depth(&mut self, id: ItemId, outdent: bool) -> Result<(), PlanError> {
        let row = self.index(id)?;
        if outdent {
            let parent = self
                .parent(row)
                .ok_or_else(|| invalid("This is already a top-level item."))?;
            let end = self.end(row);
            let after = self.end(parent);
            for item in &mut self.items[row..end] {
                item.depth -= 1;
            }
            self.items[row..after].rotate_left(end - row);
        } else {
            let previous = self
                .sibling(row, false)
                .ok_or_else(|| invalid("Indent below a preceding item at the same level."))?;
            self.promote(previous)?;
            let row = self.index(id)?;
            let end = self.end(row);
            for item in &mut self.items[row..end] {
                item.depth += 1;
            }
        }
        Ok(())
    }

    pub(super) fn reorder(
        &mut self,
        ids: &[ItemId],
        anchor: ItemId,
        after: bool,
    ) -> Result<(), PlanError> {
        let target = self.index(anchor)?;
        let gap = if after { self.end(target) } else { target };
        let depth = self.items[target].depth;
        let mut selected: BTreeSet<_> = ids.iter().copied().collect();
        let mut moved = Vec::new();
        let mut kept = Vec::new();
        let mut root = None;
        let mut at = 0;
        for (row, mut item) in std::mem::take(&mut self.items).into_iter().enumerate() {
            let included = selected.remove(&item.id);
            if root.is_none_or(|level| item.depth <= level) {
                root = included.then_some(item.depth);
            }
            if let Some(level) = root {
                ensure(
                    row != target,
                    "A backlog item cannot be moved into its own branch.",
                )?;
                item.depth = depth + (item.depth - level);
                moved.push(item);
            } else {
                at += usize::from(row < gap);
                kept.push(item);
            }
        }
        ensure(selected.is_empty(), "The backlog item no longer exists.")?;
        kept.splice(at..at, moved);
        self.items = kept;
        Ok(())
    }
}
