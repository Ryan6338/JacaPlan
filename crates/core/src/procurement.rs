//! Bill of materials. Purchase links are derived on each schedule calculation.
//! They never replace the user's task predecessors or date constraints.
use crate::{
    Dependency, LagKind, Link, MAX_DEPTH, MAX_TASKS, MINUTES_PER_DAY, PlanError, SchedulePoint,
    TaskDuration, TaskId, TaskMode, Timing, planning::valid_date, schedule_graph::ScheduleGraph,
    timetable::Timetable, work::MAX_WORK_DAYS,
};
use chrono::{NaiveDate, NaiveTime};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, btree_map::Entry};

mod costs;
pub use costs::{Budget, Costs, SavedPurchase};

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct ItemId(pub u32);

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Status {
    ToOrder,
    Ordered,
    Received,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::ToOrder => "Missing order date",
            Self::Ordered => "Ordered",
            Self::Received => "Received",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Details {
    pub name: String,
    pub part_number: String,
    pub supplier: String,
    pub quantity: u32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub price_cents: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub price_estimated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub planned_date: Option<NaiveDate>,
    pub ordered_date: Option<NaiveDate>,
    pub received_date: Option<NaiveDate>,
    pub lead_time: TaskDuration,
    pub predecessors: BTreeSet<TaskId>,
    pub required_by: BTreeSet<TaskId>,
}

fn is_zero(value: &u64) -> bool {
    *value == 0
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Item {
    pub id: ItemId,
    pub depth: usize,
    pub details: Details,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Book {
    last_id: u32,
    items: Vec<Item>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outline {
    Indent,
    Outdent,
    Up,
    Down,
}

#[derive(Clone, Debug)]
pub enum Edit {
    InsertBefore {
        anchor: ItemId,
        details: Details,
    },
    Add {
        after: Option<ItemId>,
        details: Details,
    },
    AddFirstComponent {
        parent: ItemId,
        details: Details,
    },
    AddComponent {
        parent: ItemId,
        details: Details,
    },
    Reorder {
        items: Vec<ItemId>,
        anchor: ItemId,
        after: bool,
    },
    Update {
        id: ItemId,
        details: Details,
    },
    Outline(ItemId, Outline),
    Remove(ItemId),
    Require {
        task: TaskId,
        items: BTreeSet<ItemId>,
    },
}

fn invalid(message: &str) -> PlanError {
    PlanError::Invalid(message.into())
}

impl Book {
    // Never recycle IDs referenced by a saved baseline after the last row is deleted.
    pub(crate) fn is_pristine(&self) -> bool {
        self.last_id == 0 && self.items.is_empty()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub(crate) fn sample_lead(&mut self, index: usize, minutes: u64) {
        self.items[index].details.lead_time.length = crate::WorkDuration::from_minutes(minutes);
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn required_for(&self, task: TaskId) -> BTreeSet<ItemId> {
        self.items
            .iter()
            .filter(|item| item.details.required_by.contains(&task))
            .map(|item| item.id)
            .collect()
    }

    pub fn index(&self, id: ItemId) -> Option<usize> {
        self.items.iter().position(|item| item.id == id)
    }

    fn find(&self, id: ItemId) -> Result<usize, PlanError> {
        self.index(id)
            .ok_or_else(|| invalid("This procurement item no longer exists."))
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

    fn previous(&self, row: usize) -> Option<usize> {
        let depth = self.items[row].depth;
        (0..row)
            .rev()
            .find(|&i| self.items[i].depth <= depth)
            .filter(|&i| self.items[i].depth == depth)
    }

    pub fn can_outline(&self, row: usize, action: Outline) -> bool {
        let depth = self.items[row].depth;
        match action {
            Outline::Indent => {
                self.previous(row).is_some()
                    && self.items[row..self.end(row)]
                        .iter()
                        .all(|item| item.depth < MAX_DEPTH)
            }
            Outline::Outdent => depth > 0,
            Outline::Up => self.previous(row).is_some(),
            Outline::Down => self
                .items
                .get(self.end(row))
                .is_some_and(|item| item.depth == depth),
        }
    }

    fn outline(&mut self, row: usize, action: Outline) -> Result<(), PlanError> {
        if !self.can_outline(row, action) {
            return Err(invalid("That move is outside the bill of materials."));
        }
        let end = self.end(row);
        match action {
            Outline::Indent => {
                for item in &mut self.items[row..end] {
                    item.depth += 1;
                }
            }
            Outline::Outdent => {
                // Leave later siblings with their original parent.
                let depth = self.items[row].depth;
                let after = (end..self.items.len())
                    .find(|&i| self.items[i].depth < depth)
                    .unwrap_or(self.items.len());
                for item in &mut self.items[row..end] {
                    item.depth -= 1;
                }
                self.items[row..after].rotate_left(end - row);
            }
            Outline::Up => {
                let start = self.previous(row).unwrap();
                self.items[start..end].rotate_right(end - row);
            }
            Outline::Down => {
                let after = self.end(end);
                self.items[row..after].rotate_left(end - row);
            }
        }
        Ok(())
    }

    fn placement(
        &self,
        ids: &[ItemId],
        anchor: ItemId,
        after: bool,
    ) -> Option<crate::outline::Placement> {
        crate::outline::Placement::new(&self.items, ids, self.index(anchor)?, after, |item| {
            (item.id, item.depth)
        })
    }

    pub fn can_reorder(&self, ids: &[ItemId], anchor: ItemId, after: bool) -> bool {
        self.placement(ids, anchor, after).is_some()
    }

    /// Stable ID for the next appended item in a grid batch.
    pub fn next_item_id(&self) -> Option<ItemId> {
        self.last_id.checked_add(1).map(ItemId)
    }

    fn add_at(&mut self, position: usize, depth: usize, details: Details) -> Result<(), PlanError> {
        if depth > MAX_DEPTH {
            return Err(invalid("The maximum outline depth has been reached."));
        }
        self.last_id = self
            .next_item_id()
            .ok_or_else(|| invalid("Procurement item IDs exhausted."))?
            .0;
        self.items.insert(
            position,
            Item {
                id: ItemId(self.last_id),
                depth,
                details,
            },
        );
        Ok(())
    }

    pub(crate) fn remove_tasks(&mut self, removed: &BTreeSet<TaskId>) {
        for item in &mut self.items {
            item.details
                .predecessors
                .retain(|task| !removed.contains(task));
            item.details
                .required_by
                .retain(|task| !removed.contains(task));
        }
    }

    pub(crate) fn edit(&mut self, edit: Edit) -> Result<(), PlanError> {
        match edit {
            Edit::InsertBefore { anchor, details } => {
                let row = self.find(anchor)?;
                self.add_at(row, self.items[row].depth, details)?;
            }
            Edit::Add { after, details } => {
                let (position, depth) = if let Some(id) = after {
                    let row = self.find(id)?;
                    (self.end(row), self.items[row].depth)
                } else {
                    (self.items.len(), 0)
                };
                self.add_at(position, depth, details)?;
            }
            Edit::AddFirstComponent { parent, details } => {
                let row = self.find(parent)?;
                self.add_at(row + 1, self.items[row].depth + 1, details)?;
            }
            Edit::AddComponent { parent, details } => {
                let row = self.find(parent)?;
                self.add_at(self.end(row), self.items[row].depth + 1, details)?;
            }
            Edit::Reorder {
                items,
                anchor,
                after,
            } => {
                let placement = self.placement(&items, anchor, after)
                    .ok_or_else(|| invalid("Cannot move these items into their own branch or beyond the outline depth limit."))?;
                placement.apply(&mut self.items, |item, depth| item.depth = depth);
            }
            Edit::Update { id, details } => {
                let row = self.find(id)?;
                self.items[row].details = details;
            }
            Edit::Outline(id, action) => self.outline(self.find(id)?, action)?,
            Edit::Remove(id) => {
                let row = self.find(id)?;
                let end = self.end(row);
                for item in &mut self.items[row + 1..end] {
                    item.depth -= 1;
                }
                self.items.remove(row);
            }
            Edit::Require { task, mut items } => {
                for item in &mut self.items {
                    if items.remove(&item.id) {
                        item.details.required_by.insert(task);
                    } else {
                        item.details.required_by.remove(&task);
                    }
                }
                if !items.is_empty() {
                    return Err(invalid("A required procurement item no longer exists."));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn validate(&self, indices: &HashMap<TaskId, usize>) -> Result<(), PlanError> {
        if self.items.len() > MAX_TASKS {
            return Err(invalid("Too many procurement items."));
        }
        let mut ids = BTreeSet::new();
        let mut max_depth = 0;
        for item in &self.items {
            if item.id.0 == 0 || item.id.0 > self.last_id || !ids.insert(item.id) {
                return Err(invalid("Invalid or duplicate procurement item ID."));
            }
            if item.depth > max_depth || item.depth > MAX_DEPTH {
                return Err(invalid("Invalid procurement outline level."));
            }
            max_depth = item.depth + 1;
            let d = &item.details;
            if d.name.trim().is_empty() || d.quantity == 0 {
                return Err(invalid("Enter an item name and a positive quantity."));
            }
            if d.price_cents > crate::MAX_MONEY {
                return Err(invalid("The item price is outside the supported range."));
            }
            if d.lead_time.length.minutes() > MAX_WORK_DAYS * MINUTES_PER_DAY {
                return Err(invalid("This lead time exceeds the supported range."));
            }
            if [d.planned_date, d.ordered_date, d.received_date]
                .into_iter()
                .flatten()
                .any(|day| !valid_date(day))
            {
                return Err(invalid("Purchase date is outside the supported range."));
            }
            if d.ordered_date
                .zip(d.received_date)
                .is_some_and(|(order, receipt)| receipt < order)
            {
                return Err(invalid("Received date cannot be before ordered date."));
            }
            for id in d.predecessors.iter().chain(&d.required_by) {
                if !indices.contains_key(id) {
                    return Err(PlanError::MissingTask(*id));
                }
            }
            if !d.predecessors.is_disjoint(&d.required_by) {
                return Err(invalid(
                    "A task cannot both release and require the same item.",
                ));
            }
        }
        Ok(())
    }
}

/// Assembly dates and costs include all descendants, even when collapsed.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Forecast {
    /// Outline numbers in book order, independent of collapsed rows.
    pub bom_numbers: Vec<String>,
    required_rows: BTreeMap<TaskId, Vec<usize>>,
    /// Sum of top-level line totals, with component quantities already included.
    pub total_price: Price,
    pub total_costs: Costs,
    pub costs: BTreeMap<ItemId, Costs>,
    pub daily: BTreeMap<NaiveDate, Costs>,
    pub cost_dates: BTreeMap<ItemId, NaiveDate>,
    pub estimated_availability: BTreeSet<ItemId>,
    pub available: BTreeMap<ItemId, SchedulePoint>,
    pub summaries: BTreeMap<ItemId, Summary>,
    pub links: BTreeMap<TaskId, Vec<Dependency>>,
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct AvailabilityLimit {
    pub at: u64,
    pub item: ItemId,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Summary {
    pub price: Price,
    pub status: Status,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Price {
    #[serde(with = "crate::rules::decimal")]
    pub cents: u128,
    /// True when at least one contributing unit price is an estimate.
    pub estimated: bool,
}

impl Details {
    pub fn actual_lead_days(&self) -> Option<i64> {
        Some((self.received_date? - self.ordered_date?).num_days())
    }

    pub fn status(&self) -> Status {
        match (self.ordered_date, self.received_date) {
            (_, Some(_)) => Status::Received,
            (Some(_), None) => Status::Ordered,
            (None, None) => Status::ToOrder,
        }
    }

    fn arrival(&self, calendar: &Timetable<'_>, start: u64) -> Result<u64, PlanError> {
        let minutes = self.lead_time.length.minutes();
        if self.lead_time.basis.is_working() {
            calendar.shift(start, minutes as i64)
        } else {
            Ok(start + minutes)
        }
    }
}

impl Forecast {
    /// Only explicit requirements belong in a task's BOM list. An assembly
    /// appears once even though its components also constrain the task.
    pub fn required_numbers(&self, task: TaskId) -> impl Iterator<Item = &str> {
        self.required_rows
            .get(&task)
            .into_iter()
            .flatten()
            .map(|&row| self.bom_numbers[row].as_str())
    }

    pub fn status(&self, item: &Item) -> Status {
        self.summaries
            .get(&item.id)
            .map_or(item.details.status(), |s| s.status)
    }

    pub fn price(&self, item: &Item) -> Price {
        self.summaries.get(&item.id).map_or(
            Price {
                cents: u128::from(item.details.price_cents),
                estimated: item.details.price_estimated,
            },
            |s| s.price,
        )
    }

    pub fn total(&self, item: &Item) -> Price {
        let price = self.price(item);
        // Checked while building the forecast.
        Price {
            cents: price.cents * u128::from(item.details.quantity),
            ..price
        }
    }

    pub fn dependencies(&self, task: TaskId) -> impl Iterator<Item = Dependency> + '_ {
        self.links.get(&task).into_iter().flatten().copied()
    }

    pub(crate) fn prepare(
        calendar: &Timetable<'_>,
        indices: &HashMap<TaskId, usize>,
        graph: &mut ScheduleGraph,
        modes: &[TaskMode],
    ) -> Result<(Self, Vec<Option<AvailabilityLimit>>), PlanError> {
        let plan = calendar.plan;
        let mut forecast = Self::default();
        let mut limits = vec![None; plan.tasks.len()];
        if plan.procurement.is_empty() {
            return Ok((forecast, limits));
        }
        let mut outline = Vec::<usize>::new();
        let mut ancestors: Vec<&Item> = Vec::new();
        // The strongest parallel lag of each kind wins. A working lag and
        // an elapsed lag must stay separate because their order can change.
        let mut lags = BTreeMap::<(TaskId, TaskId, bool), u64>::new();
        let mut generated = 0usize;
        for (row, item) in plan.procurement.items().iter().enumerate() {
            outline.resize(item.depth + 1, 0);
            outline[item.depth] += 1;
            forecast.bom_numbers.push(
                outline
                    .iter()
                    .map(usize::to_string)
                    .collect::<Vec<_>>()
                    .join("."),
            );
            for &task in &item.details.required_by {
                forecast.required_rows.entry(task).or_default().push(row);
            }
            ancestors.truncate(item.depth);
            ancestors.push(item);
            // An assembly is a summary, not an extra purchase. Apply its
            // release and requirement links to the underlying purchases.
            if plan.procurement.is_summary(row) {
                continue;
            }
            let d = &item.details;
            let from: BTreeSet<_> = ancestors
                .iter()
                .flat_map(|a| &a.details.predecessors)
                .copied()
                .filter(|id| graph.scheduled[indices[id]])
                .collect();
            let fixed = match (d.received_date, d.ordered_date.or(d.planned_date)) {
                (Some(date), _) => Some(calendar.minute(date.and_time(NaiveTime::MIN))),
                (_, Some(date)) => {
                    Some(d.arrival(calendar, calendar.minute(date.and_time(NaiveTime::MIN)))?)
                }
                _ if from.is_empty() => Some(d.arrival(calendar, calendar.project_start())?),
                _ => None,
            };
            if let Some(at) = fixed {
                forecast.available.insert(item.id, calendar.point(at)?);
            }
            for &task in ancestors.iter().flat_map(|row| &row.details.required_by) {
                let to = indices[&task];
                if let Some(at) = fixed {
                    limits[to] = limits[to].max(Some(AvailabilityLimit { at, item: item.id }));
                } else {
                    generated += from.len();
                    if generated > 100_000 {
                        return Err(invalid(
                            "Too many procurement dependencies. Split the linked assemblies.",
                        ));
                    }
                    for &source in &from {
                        let lag = lags
                            .entry((task, source, d.lead_time.basis.is_working()))
                            .or_default();
                        *lag = (*lag).max(d.lead_time.length.minutes());
                    }
                }
            }
        }
        for ((task, predecessor, working), lag) in lags {
            let link = Link {
                lag: lag as i64,
                lag_kind: if working {
                    LagKind::Working
                } else {
                    LagKind::Elapsed
                },
                ..Link::default()
            };
            graph.add_link(plan, modes, indices[&predecessor], indices[&task], link)?;
            forecast
                .links
                .entry(task)
                .or_default()
                .push(Dependency { predecessor, link });
        }
        for (row, parent) in graph.parents.iter().enumerate() {
            if let Some(parent) = *parent
                && modes[parent] == TaskMode::Automatic
            {
                limits[row] = limits[row].max(limits[parent]);
            }
        }
        Ok((forecast, limits))
    }

    pub(crate) fn finish(
        &mut self,
        calendar: &Timetable<'_>,
        indices: &HashMap<TaskId, usize>,
        rows: &[Timing],
    ) -> Result<(), PlanError> {
        let book = &calendar.plan.procurement;
        let mut releases = [None; MAX_DEPTH + 1];
        for (row, item) in book.items().iter().enumerate() {
            let d = &item.details;
            releases[item.depth] = d
                .predecessors
                .iter()
                .map(|id| &rows[indices[id]])
                .filter(|row| row.scheduled)
                .map(|row| row.finish)
                .max()
                .max(
                    item.depth
                        .checked_sub(1)
                        .and_then(|parent| releases[parent]),
                );
            if book.is_summary(row) {
                continue;
            }
            let date = d
                .received_date
                .or(d.ordered_date)
                .or(d.planned_date)
                .or_else(|| releases[item.depth].map(|at| at.date))
                .unwrap_or(calendar.plan.start);
            self.cost_dates.insert(item.id, date);
            if let Entry::Vacant(entry) = self.available.entry(item.id) {
                let finish = releases[item.depth]
                    .ok_or_else(|| invalid("Missing procurement start date."))?;
                let at = d.arrival(calendar, calendar.minute(finish.datetime()))?;
                entry.insert(calendar.point(at)?);
            }
        }

        // Fold immediate children once, including their quantities at each level.
        let mut totals = [Costs::default(); MAX_DEPTH + 2];
        let mut uncertain = [false; MAX_DEPTH + 2];
        let mut progress = [Status::Received; MAX_DEPTH + 2];
        let mut dates = [None; MAX_DEPTH + 2];
        for (row, item) in book.items().iter().enumerate().rev() {
            let level = item.depth;
            let (unit, estimated) = if book.is_summary(row) {
                let unit = std::mem::take(&mut totals[level + 1]);
                self.summaries.insert(
                    item.id,
                    Summary {
                        price: unit.forecast(),
                        status: std::mem::replace(&mut progress[level + 1], Status::Received),
                    },
                );
                if let Some(date) = dates[level + 1].take() {
                    self.available.insert(item.id, date);
                }
                (unit, std::mem::take(&mut uncertain[level + 1]))
            } else {
                let d = &item.details;
                (
                    Costs::leaf(d.status(), self.price(item)),
                    d.received_date.is_none()
                        && (d.ordered_date.is_none() || d.lead_time.estimated == Some(true)),
                )
            };
            if estimated {
                self.estimated_availability.insert(item.id);
                uncertain[level] = true;
            }
            let mut line = Costs::default();
            line.add(unit, item.details.quantity)?;
            self.costs.insert(item.id, line);
            totals[level].add(line, 1)?;
            progress[level] = progress[level].min(self.status(item));
            dates[level] = dates[level].max(self.available.get(&item.id).copied());
        }
        self.total_costs = totals[0];
        self.total_price = self.total_costs.forecast();
        self.distribute(book)
    }
}
