//! Versioned messages exchanged by JacaPlan and a project server.

use std::collections::BTreeMap;

use crate::{
    Calendar, Command, CriticalPathOptions, CustomFieldId, Dependency, GanttField, Link, Plan,
    Resource, ResourceId, ResourceKind, Task, TaskDates, TaskDuration, TaskId, TimelineBar,
    master::{PoolLeveling, PoolSharing},
    report::Report,
};
use chrono::{NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};

pub const API_PREFIX: &str = "/v1";

mod team;
pub use team::*;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct AreaAccess {
    pub read: bool,
    pub edit: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProjectAccess {
    pub tasks: AreaAccess,
    pub resources: AreaAccess,
    pub timelines: AreaAccess,
    pub settings: AreaAccess,
    pub reports: AreaAccess,
    pub links: AreaAccess,
    pub manage_access: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectArea {
    Tasks,
    Resources,
    Timelines,
    Settings,
    Reports,
    Links,
}

impl ProjectAccess {
    pub const OWNER: Self = Self {
        tasks: AreaAccess {
            read: true,
            edit: true,
        },
        resources: AreaAccess {
            read: true,
            edit: true,
        },
        timelines: AreaAccess {
            read: true,
            edit: true,
        },
        settings: AreaAccess {
            read: true,
            edit: true,
        },
        reports: AreaAccess {
            read: true,
            edit: true,
        },
        links: AreaAccess {
            read: true,
            edit: true,
        },
        manage_access: true,
    };

    pub fn area(self, area: ProjectArea) -> AreaAccess {
        match area {
            ProjectArea::Tasks => self.tasks,
            ProjectArea::Resources => self.resources,
            ProjectArea::Timelines => self.timelines,
            ProjectArea::Settings => self.settings,
            ProjectArea::Reports => self.reports,
            ProjectArea::Links => self.links,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProjectSummary {
    pub id: String,
    pub name: String,
    pub access: ProjectAccess,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub can_delete: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CreateProject {
    pub name: String,
    pub start: NaiveDate,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteProject {
    pub name: String,
}

/// Area responses contain only data from their own area. Cross-area views
/// combine separately authorized data and must never serialize a local Plan.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProjectAreaSnapshot<T> {
    pub revision: u64,
    pub data: T,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SharedTask {
    pub task: Task,
    pub dependencies: Vec<Dependency>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SharedSettings {
    pub name: String,
    pub start: NaiveDate,
    pub calendar: Calendar,
    pub critical_path: CriticalPathOptions,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ScheduledTask {
    pub task: TaskId,
    pub start: Option<NaiveDateTime>,
    pub finish: Option<NaiveDateTime>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct LinkedProject {
    pub id: String,
    pub name: String,
    pub shared_resources: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectLinkEdit {
    pub expected_revision: u64,
    /// None removes the link, Some sets whether the target pool is shared.
    pub share_resources: Option<bool>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProjectExport {
    pub plan: Plan,
    pub links: Vec<LinkedProject>,
    pub schedule: Vec<ScheduledTask>,
}

pub type TaskSnapshot = ProjectAreaSnapshot<Vec<SharedTask>>;
pub type ResourceSnapshot = ProjectAreaSnapshot<Vec<Resource>>;
pub type TimelineSnapshot = ProjectAreaSnapshot<Vec<TimelineBar>>;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectEdit {
    pub expected_revision: u64,
    pub change: ProjectChange,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SavedRevision {
    pub revision: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProjectChange {
    AddTask {
        after: Option<TaskId>,
        name: String,
        duration: TaskDuration,
        predecessors: Vec<Dependency>,
    },
    EditTask {
        id: TaskId,
        name: String,
        duration: Option<TaskDuration>,
        predecessors: Vec<Dependency>,
        dates: Option<TaskDates>,
    },
    SaveResource {
        resource: Box<Resource>,
    },
    RemoveResource {
        id: ResourceId,
    },
    SaveSettings {
        settings: SharedSettings,
    },
    SaveReport {
        index: Option<usize>,
        report: Box<Report>,
    },
    SetTimelines {
        timelines: Vec<TimelineBar>,
    },
}

impl ProjectChange {
    pub fn area(&self) -> ProjectArea {
        match self {
            Self::AddTask { .. } | Self::EditTask { .. } => ProjectArea::Tasks,
            Self::SaveResource { .. } | Self::RemoveResource { .. } => ProjectArea::Resources,
            Self::SaveSettings { .. } => ProjectArea::Settings,
            Self::SaveReport { .. } => ProjectArea::Reports,
            Self::SetTimelines { .. } => ProjectArea::Timelines,
        }
    }

    pub fn into_command(self) -> Command {
        match self {
            Self::AddTask {
                after,
                name,
                duration,
                predecessors,
            } => Command::AddLinked {
                after,
                name,
                duration,
                predecessors,
            },
            Self::EditTask {
                id,
                name,
                duration,
                predecessors,
                dates,
            } => Command::EditLinked {
                id,
                name,
                duration,
                predecessors,
                dates,
            },
            Self::SaveResource { resource } => Command::SaveResource(*resource),
            Self::RemoveResource { id } => Command::RemoveResource(id),
            Self::SaveSettings { settings } => Command::Settings {
                name: settings.name,
                start: settings.start,
                calendar: settings.calendar,
                critical_path: settings.critical_path,
            },
            Self::SaveReport { index, report } => Command::SaveReport {
                index,
                report: *report,
            },
            Self::SetTimelines { timelines } => Command::SetTimeline(timelines),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SetProjectAccess {
    pub account: String,
    pub access: Option<ProjectAccess>,
}
/// Public settings used to begin the installed-app authorization flow.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct SignInConfig {
    #[serde(default)]
    pub server_users: bool,
    #[serde(default)]
    pub shared_project_details: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub engineering_relationships: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub engineering_outcomes: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub engineering_stage_gates: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub engineering_configurations: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub supplier_flow: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub procurement: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub prototype_builds: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub requirements_traceability: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub verification_evidence: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub engineering_change_impact: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub recovery_scenarios: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub facility_capacity: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub engineering_learning: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub github_refresh: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub schedule_risk: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub build_costs: bool,
    #[serde(default)]
    pub manufacturing_handover: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub evidence_handoffs: bool,
    pub client_id: String,
    #[serde(default)]
    pub tenant_id: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub revision_presence: bool,
}

pub const ENTRA_LOGIN: &str = "https://login.microsoftonline.com";
pub const ENTRA_SIGN_IN_SCOPES: &str = "openid profile";
pub const ENTRA_SERVER_USER_SCOPES: &str = "openid profile https://graph.microsoft.com/User.Read";

pub fn is_entra_id(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

pub fn sign_in_redirect(port: u16) -> String {
    format!("http://localhost:{port}/callback")
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SignInExchange {
    pub code: String,
    pub verifier: String,
    pub nonce: String,
    pub port: u16,
}

#[derive(Deserialize, Serialize)]
pub struct SignInToken {
    pub session_token: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Account {
    pub id: String,
    #[serde(default)]
    pub profile: AccountProfile,
    #[serde(default)]
    pub role: ServerRole,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerRole {
    Admin,
    #[default]
    User,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ServerUser {
    pub id: i64,
    pub email: Option<String>,
    pub name: Option<String>,
    pub role: ServerRole,
    pub pending: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AddServerUser {
    pub email: String,
    pub role: ServerRole,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SetServerUserRole {
    pub role: ServerRole,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct AccountProfile {
    pub name: Option<String>,
    pub sign_in: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ProjectPerson {
    pub account: Account,
    pub access: Option<ProjectAccess>,
    pub owner: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FindProjectPerson {
    pub sign_in: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PersonLookup {
    Found(ProjectPerson),
    NoMatch,
    Ambiguous,
}

/// A collaborator's current activity, without any plan text or cell value.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PresenceMode {
    Viewing,
    Editing,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PresenceTaskColumn {
    Name,
    Duration,
    Start,
    Finish,
    Predecessors,
    Progress,
    Resources,
    Field(GanttField),
    Custom(CustomFieldId),
}

impl PresenceTaskColumn {
    pub fn can_view(self, access: ProjectAccess) -> bool {
        access.tasks.read
            && match self {
                Self::Progress | Self::Resources => access.resources.read,
                Self::Field(field) if field.is_risk_field() => access.can_read_schedule_risk(),
                Self::Start | Self::Finish | Self::Field(_) | Self::Custom(_) => {
                    access.can_read_schedule()
                }
                _ => true,
            }
    }

    pub fn can_edit(self, access: ProjectAccess) -> bool {
        use GanttField as Field;
        let edit = match self {
            Self::Progress | Self::Resources => access.resources.edit,
            Self::Field(Field::RiskClass | Field::RiskRange) => access.can_edit_schedule_risk(),
            Self::Field(field) if field.is_risk_result() => false,
            Self::Field(field) if field.is_schedule_analysis() => false,
            Self::Custom(_) => access.settings.edit && access.can_read_reports(),
            Self::Field(
                Field::Priority
                | Field::Calendar
                | Field::IgnoreResourceCalendar
                | Field::TaskType
                | Field::EffortDriven
                | Field::Work
                | Field::RemainingWork
                | Field::ActualStart
                | Field::ActualFinish
                | Field::RemainingDuration,
            ) => access.resources.edit,
            Self::Field(Field::FixedCost | Field::FixedCostAccrual) => {
                access.tasks.edit && access.resources.edit
            }
            _ => access.tasks.edit,
        };
        edit && self.can_view(access)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PresenceResourceField {
    Name,
    Kind,
    Group,
    MaterialLabel,
    MaxUnits,
    StandardRate,
    OvertimeRate,
    CostPerUse,
    Accrual,
    BaseCalendar,
    Custom(CustomFieldId),
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PresenceAssignmentField {
    Amount,
    RateTable,
    Contour,
    PlannedWork(NaiveDate, u16),
    PlannedHour(NaiveDateTime),
    Remaining,
    Overtime,
    Actual(NaiveDate, bool),
    ActualHour(NaiveDateTime, bool),
    ActualCost(Option<NaiveDate>),
    ActualOvertimeCost,
    CompletedActualCost(Option<NaiveDate>),
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PresenceUsageField {
    PlannedWork(NaiveDate, u16),
    ActualStart,
    ActualFinish,
    RemainingDuration,
    Progress,
    PhysicalProgress,
    EarnedValueMethod,
    FixedCost,
    FixedCostAccrual,
}

impl PresenceUsageField {
    pub fn task_column(self) -> PresenceTaskColumn {
        use GanttField as Field;
        let field = match self {
            Self::Progress => return PresenceTaskColumn::Progress,
            Self::PlannedWork(..) => Field::Work,
            Self::ActualStart => Field::ActualStart,
            Self::ActualFinish => Field::ActualFinish,
            Self::RemainingDuration => Field::RemainingDuration,
            Self::PhysicalProgress => Field::PhysicalProgress,
            Self::EarnedValueMethod => Field::EarnedValueMethod,
            Self::FixedCost => Field::FixedCost,
            Self::FixedCostAccrual => Field::FixedCostAccrual,
        };
        PresenceTaskColumn::Field(field)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum PresenceTarget {
    Task {
        task: TaskId,
        column: Option<PresenceTaskColumn>,
    },
    Booking {
        task: TaskId,
        resource: Option<ResourceId>,
    },
    Assignment {
        task: TaskId,
        resource: ResourceId,
        field: PresenceAssignmentField,
    },
    TaskUsage {
        task: TaskId,
        field: PresenceUsageField,
    },
    Resource {
        resource: ResourceId,
        field: Option<PresenceResourceField>,
    },
    Timeline {
        index: u32,
        task: Option<TaskId>,
    },
    Backlog {
        item: crate::backlog::ItemId,
    },
    Report {
        index: u32,
        page: Option<u32>,
        item: Option<u32>,
    },
}

impl PresenceTarget {
    pub fn uses_project_position(self) -> bool {
        matches!(self, Self::Timeline { .. } | Self::Report { .. })
    }

    pub fn task(self) -> Option<TaskId> {
        match self {
            Self::Task { task, .. }
            | Self::Booking { task, .. }
            | Self::Assignment { task, .. }
            | Self::TaskUsage { task, .. } => Some(task),
            _ => None,
        }
    }

    pub fn basic(self) -> Self {
        match self {
            Self::Booking { task, .. } => Self::Task { task, column: None },
            Self::Assignment { task, .. } => Self::Task {
                task,
                column: Some(PresenceTaskColumn::Resources),
            },
            Self::TaskUsage { task, field } => Self::Task {
                task,
                column: Some(field.task_column()),
            },
            _ => self.without_controls(),
        }
    }

    fn without_controls(self) -> Self {
        match self {
            Self::Resource {
                resource,
                field:
                    Some(
                        PresenceResourceField::Kind
                        | PresenceResourceField::Accrual
                        | PresenceResourceField::BaseCalendar,
                    ),
            } => Self::Resource {
                resource,
                field: None,
            },
            Self::Assignment {
                task,
                resource,
                field: PresenceAssignmentField::RateTable,
            } => Self::Booking {
                task,
                resource: Some(resource),
            },
            _ => self,
        }
    }

    pub fn can_view(self, access: ProjectAccess) -> bool {
        match self {
            Self::Task { column, .. } => {
                column.map_or(access.tasks.read, |column| column.can_view(access))
            }
            Self::Booking { .. } | Self::Assignment { .. } | Self::TaskUsage { .. } => {
                access.can_read_schedule()
            }
            Self::Backlog { .. } => access.tasks.read,
            Self::Resource { field, .. } => {
                access.resources.read
                    && (!matches!(field, Some(PresenceResourceField::Custom(_)))
                        || access.can_read_schedule())
            }
            Self::Timeline { task, .. } => {
                access.timelines.read && (task.is_none() || access.tasks.read)
            }
            Self::Report { .. } => {
                access.reports.read
                    && access.tasks.read
                    && access.resources.read
                    && access.settings.read
            }
        }
    }

    pub fn can_edit(self, access: ProjectAccess) -> bool {
        let edit = match self {
            Self::Task { column, .. } => {
                column.map_or(access.tasks.edit, |column| column.can_edit(access))
            }
            Self::Booking { .. } => access.tasks.edit && access.resources.edit,
            Self::Assignment { .. } => access.resources.edit,
            Self::TaskUsage { field, .. } => field.task_column().can_edit(access),
            Self::Resource {
                field: Some(PresenceResourceField::Custom(_)),
                ..
            } => access.settings.edit && access.can_read_reports(),
            Self::Resource { .. } => access.resources.edit,
            Self::Backlog { .. } => {
                access.tasks.edit && access.resources.read && access.resources.edit
            }
            Self::Timeline { .. } => access.timelines.edit && access.tasks.read,
            Self::Report { .. } => access.reports.edit,
        };
        edit && self.can_view(access)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PresenceUpdate {
    pub session: String,
    pub activity: Option<PresenceActivity>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PresenceAtRevision {
    pub session: String,
    pub revision: u64,
    pub activity: Option<PresenceActivity>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PresenceActivity {
    pub mode: PresenceMode,
    pub target: Option<PresenceTarget>,
}

impl PresenceActivity {
    pub fn without_project_position(self) -> Self {
        Self {
            target: self.target.filter(|target| !target.uses_project_position()),
            ..self
        }
    }

    pub fn basic(self) -> Self {
        Self {
            target: self.target.map(PresenceTarget::basic),
            ..self
        }
    }

    pub fn without_controls(self) -> Self {
        Self {
            target: self.target.map(PresenceTarget::without_controls),
            ..self
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CollaboratorPresence {
    pub session: String,
    pub display_name: String,
    pub activity: PresenceActivity,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct EditorSnapshot {
    pub revision: u64,
    pub access: ProjectAccess,
    pub plan: Plan,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PresenceResponse {
    pub revision: u64,
    pub access: ProjectAccess,
    pub participants: Vec<CollaboratorPresence>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EditorEdit {
    pub base: Plan,
    pub edited: Plan,
}

/// A resource in a pool selected by this project or a master that links it.
#[derive(Clone, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PoolResourceKey {
    pub master: String,
    pub provider: String,
    pub resource: ResourceId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PoolResourceOption {
    pub key: PoolResourceKey,
    pub pool_name: String,
    pub name: String,
    pub kind: ResourceKind,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub facility: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PoolAssignmentEdit {
    pub edit: EditorEdit,
    pub task: TaskId,
    pub resources: Vec<PoolResourceKey>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SharedMaster {
    pub project: ProjectSummary,
    pub revision: u64,
    pub sources: Vec<SharedMasterSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_editor: Option<EditorSnapshot>,
    #[serde(default)]
    pub dependencies: Vec<SharedMasterDependency>,
    #[serde(default)]
    pub pool: Option<SharedMasterPool>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SharedMasterSource {
    pub project: String,
    pub shared_resources: bool,
    pub editor: EditorSnapshot,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SharedMasterEdits {
    pub sources: Vec<SharedMasterSourceEdit>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SharedMasterSourceEdit {
    pub project: String,
    pub edit: EditorEdit,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SharedMasterTask {
    pub project: String,
    pub task: TaskId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SharedMasterDependency {
    pub predecessor: SharedMasterTask,
    pub successor: SharedMasterTask,
    pub link: Link,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SharedMasterDependencyEdit {
    pub expected_revision: u64,
    pub predecessor: SharedMasterTask,
    pub successor: SharedMasterTask,
    pub link: Option<Link>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SharedMasterPool {
    pub project: String,
    pub leveling: Option<PoolLeveling>,
    pub sources: BTreeMap<String, SharedPoolSource>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SharedPoolSource {
    pub sharing: PoolSharing,
    pub priority: u16,
}

impl Default for SharedPoolSource {
    fn default() -> Self {
        Self {
            sharing: PoolSharing::default(),
            priority: 500,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SharedPoolEdit {
    pub expected_revision: u64,
    pub change: SharedPoolChange,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum SharedPoolChange {
    Choose {
        project: Option<String>,
    },
    Configure {
        project: String,
        source: SharedPoolSource,
    },
    Level {
        options: Option<PoolLeveling>,
    },
}
