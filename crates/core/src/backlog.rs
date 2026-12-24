mod outline;
pub use outline::Summary;

use crate::{
    AssignmentTiming, Plan, PlanError, ResourceId, ResourceKind, Schedule, TaskId, Timing,
    WorkDuration,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct ItemId(pub u32);

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    #[default]
    Ready,
    InProgress,
    Blocked,
    Done,
}

impl Status {
    pub const ALL: &[Self] = &[Self::Ready, Self::InProgress, Self::Blocked, Self::Done];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "Ready",
            Self::InProgress => "In progress",
            Self::Blocked => "Blocked",
            Self::Done => "Done",
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Details {
    pub title: String,
    pub status: Status,
    pub owner: Option<ResourceId>,
    pub remaining: Option<WorkDuration>,
    /// Work attributed to this item while in its current block. The schedule posts actuals separately.
    pub completed: WorkDuration,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BlockReference {
    pub task: TaskId,
    pub title: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Carryover {
    pub from: BlockReference,
    pub to: Option<BlockReference>,
    pub completed: WorkDuration,
    pub remaining: Option<WorkDuration>,
    /// Actuals on the source task at carryover, for the item's owner or the whole block if unassigned.
    pub source_actual: WorkDuration,
    pub source_owner: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Item {
    pub id: ItemId,
    #[serde(default, skip_serializing_if = "is_root")]
    pub depth: usize,
    pub details: Details,
    pub block: Option<TaskId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<Carryover>,
}

fn is_root(depth: &usize) -> bool {
    *depth == 0
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Backlog {
    blocks: BTreeSet<TaskId>,
    /// Items are stored in global priority order.
    items: Vec<Item>,
    next_id: u32,
}

impl Default for Backlog {
    fn default() -> Self {
        Self {
            blocks: BTreeSet::new(),
            items: Vec::new(),
            next_id: 1,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Edit {
    Designate(TaskId),
    ConvertToTask(TaskId),
    AddSubtask {
        parent: ItemId,
        details: Details,
        block: Option<TaskId>,
    },
    Indent(ItemId),
    Outdent(ItemId),
    AssignOwnerToSubtasks(ItemId),
    Add {
        details: Details,
        block: Option<TaskId>,
    },
    Insert {
        anchor: ItemId,
        after: bool,
        details: Details,
        block: Option<TaskId>,
    },
    Update {
        id: ItemId,
        details: Details,
    },
    Reorder {
        id: ItemId,
        anchor: ItemId,
        after: bool,
    },
    ReorderItems {
        items: Vec<ItemId>,
        anchor: ItemId,
        after: bool,
    },
    Assign {
        items: BTreeSet<ItemId>,
        block: Option<TaskId>,
    },
    CarryOver {
        items: BTreeSet<ItemId>,
        from: TaskId,
        to: Option<TaskId>,
    },
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Balance {
    pub demand_minutes: u64,
    pub reserved_remaining_minutes: u64,
    pub actual_minutes: u64,
}

impl Balance {
    pub fn shortfall(self) -> u64 {
        self.demand_minutes
            .saturating_sub(self.reserved_remaining_minutes)
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Capacity {
    pub total: Balance,
    pub resources: BTreeMap<ResourceId, Balance>,
    pub unassigned: usize,
    pub unassigned_minutes: u64,
    pub unestimated: usize,
}

impl Backlog {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    pub fn blocks(&self) -> &BTreeSet<TaskId> {
        &self.blocks
    }

    pub(crate) fn hide_resource_details(&mut self) {
        for item in &mut self.items {
            item.details.owner = None;
            for entry in &mut item.history {
                entry.source_owner = None;
                entry.source_actual = WorkDuration::ZERO;
            }
        }
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn item(&self, id: ItemId) -> Option<&Item> {
        self.items.iter().find(|item| item.id == id)
    }

    pub fn capacity(&self, plan: &Plan, schedule: &Schedule, block: TaskId) -> Option<Capacity> {
        if !self.blocks.contains(&block) {
            return None;
        }
        let mut capacity = Capacity::default();
        for (owner, booking) in bookings(plan, schedule, block) {
            let remaining = booking.remaining_work.minutes();
            let actual = booking.actual_work.minutes();
            capacity.total.reserved_remaining_minutes += remaining;
            capacity.total.actual_minutes += actual;
            capacity.resources.insert(
                owner,
                Balance {
                    reserved_remaining_minutes: remaining,
                    actual_minutes: actual,
                    ..Default::default()
                },
            );
        }
        for item in self
            .leaves()
            .filter(|item| item.block == Some(block) && item.details.status != Status::Done)
        {
            let details = &item.details;
            let remaining = details.remaining.unwrap_or_default().minutes();
            capacity.total.demand_minutes += remaining;
            if details.remaining.is_none() {
                capacity.unestimated += 1;
            }
            if let Some(owner) = details.owner {
                capacity.resources.entry(owner).or_default().demand_minutes += remaining;
            } else {
                capacity.unassigned += 1;
                capacity.unassigned_minutes += remaining;
            }
        }
        Some(capacity)
    }

    pub(crate) fn designate_new(&mut self, task: TaskId) {
        self.blocks.insert(task);
    }

    pub(crate) fn remove_tasks(&mut self, removed: &BTreeSet<TaskId>) {
        self.blocks.retain(|id| !removed.contains(id));
        for item in &mut self.items {
            if item.block.is_some_and(|id| removed.contains(&id)) {
                item.block = None;
            }
        }
    }

    pub(crate) fn clear_invalid_owners(&mut self, resource: &crate::Resource) {
        if resource.kind != ResourceKind::Work || resource.budget {
            self.remove_owner(resource.id);
        }
    }

    pub(crate) fn remove_owner(&mut self, removed: ResourceId) {
        for item in &mut self.items {
            if item.details.owner == Some(removed) {
                item.details.owner = None;
            }
        }
    }

    pub(crate) fn validate(
        &self,
        plan: &Plan,
        task_exists: impl Fn(TaskId) -> bool,
    ) -> Result<(), PlanError> {
        ensure(self.next_id > 0, "Invalid backlog item ID counter.")?;
        ensure(
            self.blocks.iter().all(|&task| task_exists(task)),
            "A time block refers to a missing task.",
        )?;
        let mut ids = BTreeSet::new();
        let mut max_depth = 0;
        for (row, item) in self.items.iter().enumerate() {
            ensure(
                item.depth <= max_depth && item.depth <= crate::MAX_DEPTH,
                "Invalid backlog outline depth.",
            )?;
            max_depth = item.depth + 1;
            if self.is_summary(row) {
                ensure(
                    item.details.status == Status::Ready
                        && item.details.remaining.is_none()
                        && item.details.completed.is_zero()
                        && item.block.is_none()
                        && item.history.is_empty(),
                    "A parent’s status, effort and time blocks are calculated from its subtasks.",
                )?;
            }
            ensure(
                item.id.0 > 0 && item.id.0 < self.next_id && ids.insert(item.id),
                "Invalid backlog item ID.",
            )?;
            ensure(
                item.block.is_none_or(|block| self.blocks.contains(&block)),
                "A backlog item refers to a missing time block.",
            )?;
            ensure(
                !item.details.title.trim().is_empty(),
                "Enter a backlog item title.",
            )?;
            ensure(
                item.details
                    .owner
                    .is_none_or(|owner| owner_eligible(plan, owner)),
                "Select a work resource as the backlog owner.",
            )?;
            let limit = crate::work::MAX_WORK_DAYS * crate::MINUTES_PER_DAY;
            ensure(
                item.details.completed.minutes() <= limit
                    && item
                        .details
                        .remaining
                        .is_none_or(|remaining| remaining.minutes() <= limit),
                "Backlog effort exceeds the supported work range.",
            )?;
        }
        Ok(())
    }

    fn index(&self, id: ItemId) -> Result<usize, PlanError> {
        self.items
            .iter()
            .position(|item| item.id == id)
            .ok_or_else(|| invalid("The backlog item no longer exists."))
    }
}

pub fn owner_eligible(plan: &Plan, owner: ResourceId) -> bool {
    plan.resources
        .pool
        .get(&owner)
        .is_some_and(|resource| resource.kind == ResourceKind::Work && !resource.budget)
}

pub fn block_eligible(plan: &Plan, schedule: &Schedule, task: TaskId) -> bool {
    plan.index(task).is_some_and(|index| {
        !plan.is_summary(index)
            && schedule
                .rows
                .get(index)
                .is_some_and(|row| row.active && row.scheduled && !row.duration.is_zero())
    })
}

pub fn carryover_target(plan: &Plan, schedule: &Schedule, from: TaskId, to: TaskId) -> bool {
    from != to
        && plan.backlog.blocks.contains(&to)
        && block_eligible(plan, schedule, to)
        && timing(plan, schedule, from)
            .filter(|row| row.scheduled)
            .is_none_or(|from| timing(plan, schedule, to).is_some_and(|to| to.start >= from.finish))
}

fn timing<'a>(plan: &Plan, schedule: &'a Schedule, task: TaskId) -> Option<&'a Timing> {
    schedule.rows.get(plan.index(task)?)
}

pub(crate) fn edit(plan: &mut Plan, schedule: &Schedule, edit: Edit) -> Result<(), PlanError> {
    match edit {
        Edit::Designate(task) => {
            ensure(
                block_eligible(plan, schedule, task),
                "Choose a scheduled detail task with a positive duration.",
            )?;
            plan.backlog.blocks.insert(task);
        }
        Edit::ConvertToTask(task) => {
            ensure(plan.backlog.blocks.contains(&task), "Choose a time block.")?;
            let items: Vec<_> = plan
                .backlog
                .items
                .iter()
                .enumerate()
                .filter(|(_, item)| item.block == Some(task))
                .map(|(index, item)| {
                    let history = (!item.details.completed.is_zero())
                        .then(|| snapshot(plan, schedule, task, None, &item.details));
                    (index, history)
                })
                .collect();
            plan.backlog.blocks.remove(&task);
            for (index, history) in items {
                let item = &mut plan.backlog.items[index];
                item.block = None;
                if let Some(history) = history {
                    item.history.push(history);
                    item.details.completed = WorkDuration::ZERO;
                }
            }
        }
        Edit::AddSubtask {
            parent,
            details,
            block,
        } => {
            check_target(plan, schedule, block)?;
            plan.backlog.add_child(parent, details, block)?;
        }
        Edit::Indent(id) => plan.backlog.change_depth(id, false)?,
        Edit::Outdent(id) => plan.backlog.change_depth(id, true)?,
        Edit::AssignOwnerToSubtasks(parent) => {
            let book = &mut plan.backlog;
            let row = book.index(parent)?;
            let owner = book.items[row].details.owner;
            let end = book.end(row);
            for child in &mut book.items[row + 1..end] {
                child.details.owner = owner;
            }
        }
        Edit::Add { details, block } => insert(plan, schedule, None, details, block)?,
        Edit::Insert {
            anchor,
            after,
            details,
            block,
        } => insert(plan, schedule, Some((anchor, after)), details, block)?,
        Edit::Update { id, mut details } => {
            details.title = details.title.trim().to_owned();
            let index = plan.backlog.index(id)?;
            plan.backlog.items[index].details = details;
        }
        Edit::Reorder { id, anchor, after } => {
            plan.backlog.reorder(&[id], anchor, after)?;
        }
        Edit::ReorderItems {
            items,
            anchor,
            after,
        } => {
            plan.backlog.reorder(&items, anchor, after)?;
        }
        Edit::Assign { items, block } => {
            check_target(plan, schedule, block)?;
            transfer(plan, schedule, &items, block, None)?;
        }
        Edit::CarryOver { items, from, to } => {
            ensure(
                plan.backlog.blocks.contains(&from),
                "Choose a source time block.",
            )?;
            ensure(
                to.is_none_or(|to| carryover_target(plan, schedule, from, to)),
                "Choose a later time block or Unplanned.",
            )?;
            transfer(plan, schedule, &items, to, Some(from))?;
        }
    }
    Ok(())
}

fn insert(
    plan: &mut Plan,
    schedule: &Schedule,
    position: Option<(ItemId, bool)>,
    mut details: Details,
    block: Option<TaskId>,
) -> Result<(), PlanError> {
    check_target(plan, schedule, block)?;
    let book = &mut plan.backlog;
    let (at, depth) = match position {
        Some((anchor, after)) => {
            let row = book.index(anchor)?;
            (
                if after { book.end(row) } else { row },
                book.items[row].depth,
            )
        }
        None => (book.items.len(), 0),
    };
    details.title = details.title.trim().to_owned();
    let id = book.allocate()?;
    book.items.insert(
        at,
        Item {
            id,
            depth,
            details,
            block,
            history: Vec::new(),
        },
    );
    Ok(())
}

fn bookings<'a>(
    plan: &'a Plan,
    schedule: &'a Schedule,
    block: TaskId,
) -> impl Iterator<Item = (ResourceId, &'a AssignmentTiming)> {
    plan.resources
        .tasks
        .get(&block)
        .into_iter()
        .flat_map(|settings| settings.work_resources())
        .filter_map(move |(resource, _)| {
            let row = schedule
                .resources
                .assignments
                .get(&resource)?
                .iter()
                .find(|row| row.task == block)?;
            Some((resource, row))
        })
}

fn check_target(plan: &Plan, schedule: &Schedule, target: Option<TaskId>) -> Result<(), PlanError> {
    ensure(
        target.is_none_or(|id| {
            plan.backlog.blocks.contains(&id) && block_eligible(plan, schedule, id)
        }),
        "Choose a scheduled time block or Unplanned.",
    )
}

fn transfer(
    plan: &mut Plan,
    schedule: &Schedule,
    items: &BTreeSet<ItemId>,
    destination: Option<TaskId>,
    carry_from: Option<TaskId>,
) -> Result<(), PlanError> {
    let mut targets = BTreeSet::new();
    for &id in items {
        let row = plan.backlog.index(id)?;
        if plan.backlog.is_summary(row) {
            for i in row + 1..plan.backlog.end(row) {
                let child = &plan.backlog.items[i];
                if !plan.backlog.is_summary(i)
                    && child.details.status != Status::Done
                    && carry_from.is_none_or(|block| child.block == Some(block))
                {
                    targets.insert(child.id);
                }
            }
        } else {
            targets.insert(id);
        }
    }
    let changes = targets
        .iter()
        .map(|&id| {
            let index = plan.backlog.index(id)?;
            let item = &plan.backlog.items[index];
            ensure(
                carry_from.is_none_or(|from| item.block == Some(from)),
                "Carryover items must belong to the source block.",
            )?;
            ensure(
                item.block == destination || item.details.status != Status::Done,
                "Completed items stay in their original block.",
            )?;
            let history = item
                .block
                .filter(|&block| Some(block) != destination)
                .filter(|_| carry_from.is_some() || !item.details.completed.is_zero())
                .map(|from| snapshot(plan, schedule, from, destination, &item.details));
            Ok((index, history))
        })
        .collect::<Result<Vec<_>, PlanError>>()?;
    for (index, history) in changes {
        let item = &mut plan.backlog.items[index];
        if let Some(history) = history {
            item.history.push(history);
            item.details.completed = WorkDuration::ZERO;
        }
        item.block = destination;
    }
    Ok(())
}

fn snapshot(
    plan: &Plan,
    schedule: &Schedule,
    from: TaskId,
    to: Option<TaskId>,
    details: &Details,
) -> Carryover {
    let reference = |task| BlockReference {
        task,
        title: plan.tasks[plan.index(task).expect("validated time block")]
            .name
            .clone(),
    };
    let actual = bookings(plan, schedule, from)
        .filter(|&(resource, _)| details.owner.is_none_or(|owner| owner == resource))
        .map(|(_, booking)| booking.actual_work.minutes())
        .sum();
    Carryover {
        from: reference(from),
        to: to.map(reference),
        completed: details.completed,
        remaining: details.remaining,
        source_actual: WorkDuration::from_minutes(actual),
        source_owner: details
            .owner
            .and_then(|owner| plan.resources.pool.get(&owner))
            .map(|resource| resource.name.clone()),
    }
}

fn ensure(condition: bool, message: &str) -> Result<(), PlanError> {
    if condition {
        Ok(())
    } else {
        Err(invalid(message))
    }
}

fn invalid(message: &str) -> PlanError {
    PlanError::Invalid(message.into())
}
