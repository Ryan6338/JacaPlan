use chrono::NaiveDateTime;
use serde::{Deserialize, Serialize};

use crate::{Resource, TaskId, WorkDuration, WorkingCalendar, backlog::ItemId};

/// The workspace directory's resource ID lives in the Resource definition.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct TeamResource {
    pub resource: Resource,
    #[serde(default)]
    pub revision: u64,
    pub member: Option<i64>,
    pub active: bool,
    #[serde(default)]
    pub calendar: Option<WorkingCalendar>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TeamBooking {
    pub project: Option<String>,
    pub project_name: Option<String>,
    pub task: Option<TaskId>,
    pub task_name: Option<String>,
    pub start: NaiveDateTime,
    pub finish: NaiveDateTime,
    pub work: WorkDuration,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occupied: Option<WorkDuration>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TeamLoad {
    pub start: NaiveDateTime,
    pub finish: NaiveDateTime,
    pub units: u64,
    pub capacity: u32,
}

pub type TeamOverallocation = TeamLoad;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TeamCapacity {
    pub resource: TeamResource,
    pub bookings: Vec<TeamBooking>,
    #[serde(default)]
    pub load: Vec<TeamLoad>,
    pub overallocations: Vec<TeamOverallocation>,
    #[serde(default, skip_serializing_if = "crate::facilities::zero_count")]
    pub unresolved_reservations: u32,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "id")]
pub enum WorkTarget {
    Task(TaskId),
    Backlog(ItemId),
}
