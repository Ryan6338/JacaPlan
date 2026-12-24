use crate::{Plan, Schedule, TaskId};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

macro_rules! choices {
    ($name:ident { $($value:ident => $label:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
        #[serde(rename_all = "snake_case")]
        pub enum $name { $($value),+ }
        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$value),+];
            pub fn label(self) -> &'static str { match self { $(Self::$value => $label),+ } }
        }
    };
}

choices!(ProjectReportSource {
    BacklogCapacity => "Backlog capacity by owner",
});

choices!(ProjectReportColumn {
    Title => "Title", Owner => "Owner", Date => "Date",
    LinkedTasks => "Linked tasks", Demand => "Demand",
    Reserved => "Reserved", Shortfall => "Shortfall",
});

impl ProjectReportSource {
    pub fn columns(self) -> &'static [ProjectReportColumn] {
        use ProjectReportColumn::*;
        &[Title, Owner, Demand, Reserved, Shortfall, LinkedTasks, Date]
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProjectReportTable {
    pub source: ProjectReportSource,
    pub columns: Vec<ProjectReportColumn>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of: Option<NaiveDate>,
    #[serde(default)]
    pub open_only: bool,
    #[serde(default)]
    pub skip: u32,
}

#[derive(Default)]
pub struct ProjectReportRow {
    title: String,
    owner: String,
    date: Option<NaiveDate>,
    pub linked_tasks: Vec<TaskId>,
    balance: crate::backlog::Balance,
    open: bool,
}

impl ProjectReportRow {
    pub fn text(&self, column: ProjectReportColumn) -> String {
        use ProjectReportColumn::*;
        let effort = |minutes| {
            let hours = minutes / 60;
            let remainder = minutes % 60;
            if remainder == 0 {
                format!("{hours}h")
            } else {
                format!("{hours}h {remainder}m")
            }
        };
        match column {
            Title => self.title.clone(),
            Owner => self.owner.clone(),
            Date => self.date.map_or_else(String::new, |date| date.to_string()),
            LinkedTasks => self
                .linked_tasks
                .iter()
                .map(|id| format!("#{id}"))
                .collect::<Vec<_>>()
                .join(", "),
            Demand => effort(self.balance.demand_minutes),
            Reserved => effort(self.balance.reserved_remaining_minutes),
            Shortfall => effort(self.balance.shortfall()),
        }
    }
}

impl ProjectReportTable {
    pub fn new(source: ProjectReportSource) -> Self {
        Self {
            source,
            columns: source.columns().to_vec(),
            as_of: None,
            open_only: false,
            skip: 0,
        }
    }

    pub(super) fn valid(&self) -> bool {
        !self.columns.is_empty()
            && self.columns.iter().enumerate().all(|(index, field)| {
                self.source.columns().contains(field) && !self.columns[..index].contains(field)
            })
            && self.as_of.is_none_or(crate::planning::valid_date)
    }

    pub fn rows(&self, plan: &Plan, schedule: &Schedule) -> Vec<ProjectReportRow> {
        let visible = |date| self.as_of.is_none_or(|as_of| date <= as_of);
        let mut rows = Vec::new();
        for &block in plan.backlog.blocks() {
            let Some(index) = plan.index(block) else {
                continue;
            };
            let date = schedule.rows[index]
                .scheduled
                .then_some(schedule.rows[index].start.date);
            if date.is_some_and(|date| !visible(date)) {
                continue;
            }
            let Some(capacity) = plan.backlog.capacity(plan, schedule, block) else {
                continue;
            };
            let mut add = |owner: String, balance: crate::backlog::Balance, open: bool| {
                rows.push(ProjectReportRow {
                    title: plan.tasks[index].name.clone(),
                    owner,
                    date,
                    linked_tasks: vec![block],
                    balance,
                    open,
                });
            };
            for (owner, balance) in capacity.resources {
                add(
                    plan.resources.pool[&owner].name.clone(),
                    balance,
                    balance.shortfall() > 0,
                );
            }
            if capacity.unassigned > 0 {
                add(
                    "Unassigned".into(),
                    crate::backlog::Balance {
                        demand_minutes: capacity.unassigned_minutes,
                        ..Default::default()
                    },
                    true,
                );
            }
        }
        rows.retain(|row| !self.open_only || row.open);
        rows
    }

    pub fn linked_tasks(&self, plan: &Plan, schedule: &Schedule) -> BTreeSet<TaskId> {
        self.rows(plan, schedule)
            .into_iter()
            .flat_map(|row| row.linked_tasks)
            .collect()
    }
}
