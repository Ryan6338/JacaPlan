mod planned_work;
mod resources;
mod team;

use crate::{
    AssignmentAmount, Baseline, Calendar, DateConstraint, Dependency, LevelOptions, LevelScope,
    Link, Plan, PlanError, Resource, ResourceId, Schedule, StatusReschedule, Task, TaskDates,
    TaskDuration, TaskId, TaskResources, TaskSplit, TaskType, Timing, WorkDuration,
    WorkingCalendar, timetable::Timetable,
};
use chrono::{NaiveDate, NaiveDateTime};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicU64, Ordering},
};

fn next_revision() -> u64 {
    static REVISION: AtomicU64 = AtomicU64::new(1);
    REVISION.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Debug)]
pub enum Command {
    Batch(Vec<Command>),
    InsertTaskRows {
        after: TaskId,
        count: usize,
        after_subtree: bool,
    },
    InsertLinked {
        anchor: TaskId,
        after: bool,
        name: String,
        duration: TaskDuration,
        predecessors: Vec<Dependency>,
    },
    Add {
        after: Option<TaskId>,
        name: String,
        duration: WorkDuration,
        predecessors: Vec<TaskId>,
    },
    AddLinked {
        after: Option<TaskId>,
        name: String,
        duration: TaskDuration,
        predecessors: Vec<Dependency>,
    },
    AddTimeBlock {
        after: Option<TaskId>,
        name: String,
        duration: TaskDuration,
        predecessors: Vec<Dependency>,
        start: Option<NaiveDateTime>,
    },
    Backlog(crate::backlog::Edit),
    Procurement(crate::procurement::Edit),
    AddRecurring {
        after: Option<TaskId>,
        name: String,
        recurrence: crate::Recurrence,
    },
    UpdateRecurring {
        id: TaskId,
        name: String,
        recurrence: crate::Recurrence,
    },
    Edit {
        id: TaskId,
        name: String,
        duration: WorkDuration,
        predecessors: Vec<TaskId>,
    },
    EditFields {
        id: TaskId,
        name: String,
        duration: Option<WorkDuration>,
        predecessors: Vec<TaskId>,
    },
    EditLinked {
        id: TaskId,
        name: String,
        duration: Option<TaskDuration>,
        predecessors: Vec<Dependency>,
        dates: Option<TaskDates>,
    },
    SetTaskRules {
        id: TaskId,
        constraint: Option<DateConstraint>,
        deadline: Option<NaiveDateTime>,
    },
    SetTaskMilestone {
        id: TaskId,
        marked: bool,
    },
    SetTaskLevelingProtection {
        id: TaskId,
        protect: bool,
    },
    SetMilestoneRollup {
        id: TaskId,
        show: bool,
    },
    SetTaskSuccessors {
        id: TaskId,
        successors: Vec<(TaskId, Link)>,
    },
    SetEarnedValueOptions(crate::EarnedValueOptions),
    SetTaskEarnedValue {
        id: TaskId,
        method: crate::EarnedValueMethod,
        physical_percent_complete: Option<u8>,
    },
    SetTaskPlacement {
        id: TaskId,
        placement: crate::SchedulePlacement,
    },
    SetTaskActive {
        id: TaskId,
        active: bool,
    },
    SetManualSchedule {
        id: TaskId,
        schedule: Option<crate::ManualSchedule>,
    },
    CaptureBaseline(NaiveDate),
    ClearBaseline,
    CaptureBaselineSlot {
        slot: u8,
        saved_on: NaiveDate,
    },
    ClearBaselineSlot(u8),
    CaptureTaskBaselines {
        slot: u8,
        saved_on: NaiveDate,
        tasks: BTreeSet<TaskId>,
        rollup: crate::BaselineRollup,
    },
    ClearTaskBaselines {
        slot: u8,
        tasks: BTreeSet<TaskId>,
    },
    SaveInterimPlan {
        slot: u8,
        source: crate::InterimSource,
        saved_on: NaiveDate,
        tasks: Option<BTreeSet<TaskId>>,
        rollup: crate::BaselineRollup,
    },
    ClearInterimPlan {
        slot: u8,
        tasks: Option<BTreeSet<TaskId>>,
    },
    SaveGanttView {
        name: String,
        view: Option<crate::GanttView>,
    },
    SetResourceSheetView(crate::SheetView),
    SetWbsScheme(crate::WbsScheme),
    SetWbsCode {
        id: TaskId,
        code: Option<String>,
    },
    RenumberWbs(Option<TaskId>),
    SetGanttColumnPresets(BTreeMap<String, crate::GanttColumns>),
    SaveReport {
        index: Option<usize>,
        report: crate::report::Report,
    },
    RemoveReport(usize),
    SetReportBudget(crate::report::ReportBudget),
    SetReportWeekStart(chrono::Weekday),
    SetWorkTimeUnits(crate::WorkTimeUnits),
    SetExternalLinks(crate::master::StandaloneLinks),
    SaveProjectRecord {
        id: Option<crate::project_records::ProjectRecordId>,
        record: Box<crate::project_records::ProjectRecord>,
    },
    RemoveProjectRecord(crate::project_records::ProjectRecordId),
    Engineering(crate::engineering::Edit),
    Github(crate::engineering::github::Edit),
    ScheduleRisk(crate::schedule_risk::Edit),
    BuildCosts(crate::build_costs::Edit),
    ScheduleDeliverable {
        item: crate::backlog::ItemId,
        target: crate::engineering::outcomes::Deliverable,
        revision: u64,
    },
    SaveScenario {
        index: Option<usize>,
        proposal: crate::scenarios::Proposal,
    },
    RemoveScenario(usize),
    ApplyScenario(usize),
    ApplyChangeImpact {
        preview: Box<crate::project_records::change_impact::Preview>,
        date: NaiveDate,
    },
    SaveAcceptanceCriteria(Vec<crate::project_records::AcceptanceCriterion>),
    SetProjectClosure(Option<crate::project_records::ProjectClosure>),
    SetTimeline(Vec<crate::TimelineBar>),
    SetCalendarStyle(crate::CalendarStyle),
    SetNetworkLayout(crate::NetworkLayout),
    SetLocalisation(crate::Localisation),
    /// Replace a task's comment. `None` or an empty comment deletes it.
    SetTaskComment {
        id: TaskId,
        comment: Option<crate::TaskComment>,
    },
    /// Replace the project's category list. Categories with ID 0 are new.
    SaveCategories(Vec<crate::Category>),
    /// Give each task exactly these categories.
    SetTaskCategories {
        tasks: Vec<TaskId>,
        categories: BTreeSet<crate::CategoryId>,
    },
    /// Set the bar style of each task. `None` restores the automatic style.
    SetTaskBarStyle {
        tasks: Vec<TaskId>,
        style: Option<crate::BarStyle>,
    },
    /// Add or remove one category on each task, keeping its others.
    ToggleTaskCategory {
        tasks: Vec<TaskId>,
        category: crate::CategoryId,
        on: bool,
    },
    SaveCustomField {
        field: crate::CustomFieldId,
        definition: Option<crate::FieldDefinition>,
    },
    SetCustomFieldValue {
        field: crate::CustomFieldId,
        row: u32,
        value: Option<crate::CustomValue>,
    },
    Indent(TaskId),
    Outdent(TaskId),
    Move {
        id: TaskId,
        down: bool,
    },
    ReorderTasks {
        tasks: Vec<TaskId>,
        anchor: TaskId,
        after: bool,
    },
    Remove(TaskId),
    Settings {
        name: String,
        start: NaiveDate,
        calendar: Calendar,
        critical_path: crate::CriticalPathOptions,
    },
    SetProjectAnchor {
        finish: Option<NaiveDateTime>,
    },
    MoveProject(crate::project_move::MoveProject),
    SaveResource(Resource),
    RemoveResource(ResourceId),
    SetTaskResources {
        id: TaskId,
        settings: TaskResources,
    },
    SetTaskPriority {
        id: TaskId,
        priority: u16,
    },
    SetTaskProgress {
        id: TaskId,
        edit: crate::TaskProgressEdit,
    },
    SetRemainingNotBefore {
        id: TaskId,
        date: Option<NaiveDate>,
    },
    SetTaskDate {
        id: TaskId,
        finish: bool,
        at: Option<NaiveDateTime>,
    },
    SetGanttDate {
        id: TaskId,
        finish: bool,
        at: Option<NaiveDateTime>,
    },
    MoveTaskBar {
        id: TaskId,
        start: NaiveDateTime,
    },
    MoveTeamAssignment {
        task: TaskId,
        from: Option<ResourceId>,
        to: Option<ResourceId>,
        start: Option<NaiveDateTime>,
        prevent_overallocations: bool,
    },
    ReplaceTeamResource {
        tasks: BTreeSet<TaskId>,
        from: ResourceId,
        to: ResourceId,
    },
    MoveTaskSegment {
        id: TaskId,
        segment: usize,
        start: NaiveDateTime,
    },
    ResizeTaskBar {
        id: TaskId,
        finish: bool,
        at: NaiveDateTime,
    },
    ResizeTaskSegment {
        id: TaskId,
        segment: usize,
        finish: bool,
        at: NaiveDateTime,
    },
    SetTaskSplits {
        id: TaskId,
        splits: Vec<TaskSplit>,
    },
    SetCurrency(String),
    SetManualActualCosts(bool),
    SetFixedCost {
        task: TaskId,
        cost: crate::FixedCost,
    },
    SetDefaultFixedCostAccrual(crate::Accrual),
    SetAssignmentPeriodWork {
        task: TaskId,
        resource: Option<ResourceId>,
        date: NaiveDate,
        days: u16,
        work: WorkDuration,
    },
    SetAssignmentHourWork {
        task: TaskId,
        resource: Option<ResourceId>,
        hour: NaiveDateTime,
        work: WorkDuration,
    },
    SetAssignmentHourActual {
        task: TaskId,
        resource: ResourceId,
        hour: NaiveDateTime,
        overtime: bool,
        work: WorkDuration,
    },
    SetAssignmentContour {
        task: TaskId,
        resource: ResourceId,
        contour: crate::WorkContour,
    },
    SetAssignmentActualCosts {
        task: TaskId,
        resource: ResourceId,
        costs: Option<crate::AssignmentActualCosts>,
    },
    PostTimesheet(Vec<crate::TimesheetPosting>),
    SetCompletedAssignmentActualCost {
        task: TaskId,
        resource: ResourceId,
        edit: crate::CompletedActualCostEdit,
    },
    LevelResources(bool),
    ApplyLeveling(LevelOptions),
    SetStatus {
        date: Option<NaiveDate>,
        reschedule: StatusReschedule,
    },
    SetCalendars {
        calendars: BTreeMap<String, WorkingCalendar>,
        active: Option<String>,
    },
    Undo,
    Redo,
}

#[derive(Clone)]
struct State {
    plan: Arc<Plan>,
    schedule: Arc<Schedule>,
}

enum ScheduleUpdate {
    Recalculate,
    Reports,
    Backlog,
    NetworkLayout,
    Unchanged,
    Scenarios,
}

pub struct Session {
    state: State,
    task_indices: OnceLock<BTreeMap<TaskId, usize>>,
    successors: OnceLock<HashMap<TaskId, Vec<(TaskId, Link)>>>,
    undo: Vec<State>,
    redo: Vec<State>,
    next_id: u32,
    next_resource_id: u32,
    next_engineering_id: u32,
    revision: u64,
}

/// An isolated sequence of edits that can be committed as one undo entry.
pub struct SessionDraft {
    original: State,
    session: Session,
}

impl SessionDraft {
    pub fn session(&self) -> &Session {
        &self.session
    }

    pub fn original(&self) -> (&Plan, &Schedule) {
        (&self.original.plan, &self.original.schedule)
    }

    pub fn execute(&mut self, command: Command) -> Result<Option<TaskId>, PlanError> {
        if matches!(command, Command::Undo | Command::Redo) {
            return Err(PlanError::Invalid(
                "History is unavailable inside an edit batch".into(),
            ));
        }
        self.session.apply_edit(command, None, false)
    }
}

/// Builds a grid batch against a working copy so several cells can update the same
/// task or assignment. The resulting command validates and schedules once on execution.
pub struct GridEdit<'a> {
    plan: Plan,
    timing: &'a Schedule,
    commands: Vec<Command>,
}

impl<'a> GridEdit<'a> {
    pub fn new(plan: &Plan, timing: &'a Schedule) -> Self {
        Self {
            plan: plan.clone(),
            timing,
            commands: Vec::new(),
        }
    }

    pub fn plan(&self) -> &Plan {
        &self.plan
    }

    pub fn push(&mut self, command: Command) -> Result<(), PlanError> {
        let task_id = self.plan.next_id;
        let resource_id = self.plan.resources.next_id;
        apply_grid_cell(
            &mut self.plan,
            command.clone(),
            task_id,
            resource_id,
            self.timing,
            !self.commands.is_empty(),
        )?;
        self.commands.push(command);
        Ok(())
    }

    pub fn finish(self) -> Command {
        Command::Batch(self.commands)
    }
}

impl Session {
    pub fn new(plan: Plan) -> Result<Self, PlanError> {
        let schedule = Arc::new(Schedule::calculate(&plan)?);
        let next_id = plan.next_id;
        let next_resource_id = plan.resources.next_id;
        let next_engineering_id = plan.engineering.next_id;
        Ok(Self {
            state: State {
                plan: Arc::new(plan),
                schedule,
            },
            task_indices: OnceLock::new(),
            successors: OnceLock::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            next_id,
            next_resource_id,
            next_engineering_id,
            revision: next_revision(),
        })
    }

    /// Take ownership when a conversion must adjust inputs after scheduling.
    pub fn into_plan(self) -> Plan {
        Arc::unwrap_or_clone(self.state.plan)
    }

    pub fn plan(&self) -> &Plan {
        &self.state.plan
    }
    pub fn schedule(&self) -> &Schedule {
        &self.state.schedule
    }

    /// Look up a task in the current outline. Repeated lookups share the index
    /// until an edit, draft commit or history change replaces the plan.
    pub fn task_index(&self, id: TaskId) -> Option<usize> {
        self.task_indices
            .get_or_init(|| self.plan().task_indices())
            .get(&id)
            .copied()
    }

    /// Declared successors in outline order, including the type and lag of each link.
    pub fn successors(&self, id: TaskId) -> &[(TaskId, Link)] {
        let index = self.successors.get_or_init(|| {
            let mut index = HashMap::<_, Vec<_>>::new();
            for task in &self.plan().tasks {
                for dependency in self.plan().dependencies(task) {
                    index
                        .entry(dependency.predecessor)
                        .or_default()
                        .push((task.id, dependency.link));
                }
            }
            index
        });
        index.get(&id).map(Vec::as_slice).unwrap_or_default()
    }

    fn replace_state(&mut self, state: State) -> State {
        self.task_indices.take();
        self.successors.take();
        std::mem::replace(&mut self.state, state)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Identifies the current state within this process, including after undo or redo.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn team_replacement_issue(
        &self,
        task: TaskId,
        from: ResourceId,
        to: ResourceId,
    ) -> Option<&'static str> {
        team::replacement_issue(self.plan(), self.schedule(), task, from, to)
    }

    pub fn draft(&self) -> SessionDraft {
        SessionDraft {
            original: self.state.clone(),
            session: Self {
                state: self.state.clone(),
                task_indices: OnceLock::new(),
                successors: OnceLock::new(),
                undo: Vec::new(),
                redo: Vec::new(),
                next_id: self.next_id,
                next_resource_id: self.next_resource_id,
                next_engineering_id: self.next_engineering_id,
                revision: self.revision,
            },
        }
    }

    /// Returns whether the plan changed, or `None` if this draft's source state is stale.
    pub fn commit_draft(&mut self, draft: SessionDraft) -> Option<bool> {
        let draft = draft.session;
        if self.revision != draft.revision {
            return None;
        }
        if self.state.plan == draft.state.plan {
            return Some(false);
        }
        self.next_id = draft.next_id;
        self.next_resource_id = draft.next_resource_id;
        self.next_engineering_id = draft.next_engineering_id;
        let previous = self.replace_state(draft.state);
        self.record_edit(previous);
        Some(true)
    }

    pub fn next_task_id(&self) -> TaskId {
        TaskId(self.next_id.max(self.plan().next_id))
    }

    pub fn next_resource_id(&self) -> ResourceId {
        ResourceId(self.next_resource_id.max(self.plan().resources.next_id))
    }

    pub fn preview(&self, command: Command) -> Result<(Plan, Schedule), PlanError> {
        let state = match command {
            Command::Undo => self.undo.last(),
            Command::Redo => self.redo.last(),
            _ => {
                let schedule_update = command.schedule_update();
                let (plan, _) = self.edited_plan(command, self.schedule())?;
                let schedule = self.edited_schedule(&plan, schedule_update)?;
                return Ok((plan, schedule.as_ref().clone()));
            }
        }
        .unwrap_or(&self.state);
        Ok((state.plan.as_ref().clone(), state.schedule.as_ref().clone()))
    }

    /// Returns the ID allocated by an Add command.
    pub fn execute(&mut self, command: Command) -> Result<Option<TaskId>, PlanError> {
        self.execute_with_schedule(command, None)
    }

    pub(crate) fn execute_with_schedule(
        &mut self,
        command: Command,
        timing: Option<&Schedule>,
    ) -> Result<Option<TaskId>, PlanError> {
        match command {
            Command::Undo => {
                if let Some(state) = self.undo.pop() {
                    let previous = self.replace_state(state);
                    self.redo.push(previous);
                    self.revision = next_revision();
                }
                return Ok(None);
            }
            Command::Redo => {
                if let Some(state) = self.redo.pop() {
                    let previous = self.replace_state(state);
                    self.undo.push(previous);
                    self.revision = next_revision();
                }
                return Ok(None);
            }
            _ => {}
        }

        self.apply_edit(command, timing, true)
    }

    fn apply_edit(
        &mut self,
        command: Command,
        timing: Option<&Schedule>,
        undoable: bool,
    ) -> Result<Option<TaskId>, PlanError> {
        let schedule_update = command.schedule_update();
        let (plan, added) = self.edited_plan(command, timing.unwrap_or_else(|| self.schedule()))?;
        if &plan != self.plan() {
            let schedule = self.edited_schedule(&plan, schedule_update)?;
            self.next_id = plan.next_id.max(self.next_id);
            self.next_resource_id = plan.resources.next_id.max(self.next_resource_id);
            self.next_engineering_id = plan.engineering.next_id.max(self.next_engineering_id);
            let previous = self.replace_state(State {
                plan: Arc::new(plan),
                schedule,
            });
            if undoable {
                self.record_edit(previous);
            }
        }
        Ok(added)
    }

    fn record_edit(&mut self, previous: State) {
        if self.undo.len() == 64 {
            self.undo.remove(0);
        }
        self.undo.push(previous);
        self.redo.clear();
        self.revision = next_revision();
    }

    fn edited_schedule(
        &self,
        plan: &Plan,
        update: ScheduleUpdate,
    ) -> Result<Arc<Schedule>, PlanError> {
        if plan == self.plan() {
            return Ok(self.state.schedule.clone());
        }
        match update {
            ScheduleUpdate::Recalculate => {
                return Ok(Arc::new(Schedule::calculate(plan)?));
            }
            ScheduleUpdate::Reports => crate::report::validate_plan(plan)?,
            ScheduleUpdate::NetworkLayout => {
                let tasks: BTreeSet<_> = plan.tasks.iter().map(|task| task.id).collect();
                plan.network_layout.validate(|id| tasks.contains(&id))?;
            }
            ScheduleUpdate::Backlog => plan
                .backlog
                .validate(plan, |task| plan.index(task).is_some())?,
            ScheduleUpdate::Unchanged => {}
            ScheduleUpdate::Scenarios => crate::scenarios::validate_saved(&plan.scenarios)?,
        }
        plan.engineering.validate(plan)?;
        Ok(self.state.schedule.clone())
    }

    fn edited_plan(
        &self,
        command: Command,
        timing: &Schedule,
    ) -> Result<(Plan, Option<TaskId>), PlanError> {
        let mut plan = self.plan().clone();
        if command.creates_engineering_identity() {
            plan.engineering.next_id = self.next_engineering_id.max(plan.engineering.next_id);
        }
        match command {
            Command::Github(edit) => {
                crate::engineering::github::edit(&mut plan, timing, self.revision(), edit)?;
                return Ok((plan, None));
            }
            Command::BuildCosts(crate::build_costs::Edit::Apply(preview)) => {
                return Ok((crate::build_costs::apply(self, *preview)?, None));
            }
            Command::ScheduleDeliverable {
                item,
                target,
                revision,
            } => {
                if revision != self.revision() {
                    return Err(PlanError::Invalid(
                        "The project changed. Preview the scheduling anchor again.".into(),
                    ));
                }
                let command = crate::engineering::outcomes::deliverable_edits(self, item, target)?;
                return self.edited_plan(command, timing);
            }
            Command::SaveScenario { index, proposal } => {
                let scenario = crate::scenarios::Scenario::preview(proposal, self)?;
                if let Some(index) = index {
                    *plan.scenarios.get_mut(index).ok_or_else(missing_scenario)? = scenario;
                } else {
                    plan.scenarios.push(scenario);
                }
                return Ok((plan, None));
            }
            Command::RemoveScenario(index) => {
                if index >= plan.scenarios.len() {
                    return Err(missing_scenario());
                }
                plan.scenarios.remove(index);
                return Ok((plan, None));
            }
            Command::ApplyScenario(index) => {
                let scenario = plan.scenarios.get(index).ok_or_else(missing_scenario)?;
                return Ok((scenario.apply(self)?, None));
            }
            Command::ApplyChangeImpact { preview, date } => {
                return Ok((
                    crate::project_records::change_impact::apply_change(self, *preview, date)?,
                    None,
                ));
            }
            _ => {}
        }
        let added = apply(
            &mut plan,
            command,
            self.next_id,
            self.next_resource_id,
            timing,
        )?;
        Ok((plan, added))
    }
}

impl Command {
    fn creates_engineering_identity(&self) -> bool {
        match self {
            Self::Batch(commands) => commands.iter().any(Self::creates_engineering_identity),
            Self::Engineering(edit) => edit.creates_identity(),
            _ => false,
        }
    }

    pub fn may_need_finish_confirmation(&self) -> bool {
        match self {
            Self::Batch(commands) => commands.iter().any(Self::may_need_finish_confirmation),
            Self::SetTaskProgress { edit, .. } => edit.requests_finish(),
            Self::SetTaskResources { settings, .. } => settings.planning.actual_finish.is_some(),
            _ => false,
        }
    }

    pub fn confirm_clear_forecast(&mut self, task: TaskId) {
        match self {
            Self::Batch(commands) => {
                for command in commands {
                    command.confirm_clear_forecast(task);
                }
            }
            Self::SetTaskProgress { id, edit } if *id == task && edit.requests_finish() => {
                let at = match *edit {
                    crate::TaskProgressEdit::ActualFinish(at) => at,
                    _ => None,
                };
                *edit = crate::TaskProgressEdit::FinishAndClearForecast(at);
            }
            Self::SetTaskResources { id, settings }
                if *id == task && settings.planning.actual_finish.is_some() =>
            {
                settings.planning.clear_remaining_forecast();
            }
            _ => {}
        }
    }

    fn grid_edit_uses_current_timing(&self) -> bool {
        matches!(
            self,
            Self::SetAssignmentPeriodWork { .. }
                | Self::SetAssignmentHourWork { .. }
                | Self::SetAssignmentHourActual { .. }
                | Self::SetAssignmentContour { .. }
                | Self::SetCompletedAssignmentActualCost { .. }
        )
    }

    fn schedule_update(&self) -> ScheduleUpdate {
        match self {
            Self::SaveReport { .. }
            | Self::RemoveReport(_)
            | Self::SetReportBudget(_)
            | Self::SetReportWeekStart(_) => ScheduleUpdate::Reports,
            Self::Backlog(_) => ScheduleUpdate::Backlog,
            Self::SetNetworkLayout(_) => ScheduleUpdate::NetworkLayout,
            Self::Engineering(_) | Self::Github(_) | Self::ScheduleRisk(_) => {
                ScheduleUpdate::Unchanged
            }
            Self::SaveScenario { .. } | Self::RemoveScenario(_) => ScheduleUpdate::Scenarios,
            _ => ScheduleUpdate::Recalculate,
        }
    }
}

fn missing_scenario() -> PlanError {
    PlanError::Invalid("This recovery scenario no longer exists.".into())
}

fn find(plan: &Plan, id: TaskId) -> Result<usize, PlanError> {
    plan.index(id).ok_or(PlanError::MissingTask(id))
}

fn previous_sibling(plan: &Plan, index: usize) -> Option<usize> {
    let depth = plan.tasks[index].depth;
    (0..index)
        .rev()
        .find(|&row| plan.tasks[row].depth <= depth)
        .filter(|&row| plan.tasks[row].depth == depth)
}

fn apply_task_defaults(plan: &mut Plan, id: TaskId) {
    if !plan.earned_value.default_method.is_default() {
        plan.task_rules.entry(id).or_default().earned_value_method =
            plan.earned_value.default_method;
    }
    if !plan.resources.default_fixed_cost_accrual.is_default() {
        plan.task_rules.entry(id).or_default().fixed_cost.accrual =
            plan.resources.default_fixed_cost_accrual;
    }
}

fn apply_grid_cell(
    plan: &mut Plan,
    command: Command,
    next_id: u32,
    next_resource_id: u32,
    original_timing: &Schedule,
    prior_edits: bool,
) -> Result<Option<TaskId>, PlanError> {
    // Period edits rewrite a work or cost profile using its scheduled values.
    // Refresh timing so later pasted periods preserve edits made earlier in the block.
    let current_timing = (prior_edits && command.grid_edit_uses_current_timing())
        .then(|| Schedule::calculate(plan))
        .transpose()?;
    apply(
        plan,
        command,
        next_id,
        next_resource_id,
        current_timing.as_ref().unwrap_or(original_timing),
    )
}

fn apply(
    plan: &mut Plan,
    command: Command,
    next_id: u32,
    next_resource_id: u32,
    schedule: &Schedule,
) -> Result<Option<TaskId>, PlanError> {
    match command {
        Command::AddRecurring {
            after,
            name,
            recurrence,
        } => {
            return crate::recurrence::add(plan, after, name, recurrence, next_id).map(Some);
        }
        Command::UpdateRecurring {
            id,
            name,
            recurrence,
        } => {
            crate::recurrence::update(plan, schedule, id, name, recurrence, next_id)?;
        }
        Command::Batch(commands) => {
            let mut added = None;
            let mut risk_profiles = Vec::new();
            let mut prior_edits = false;
            let original_tasks = plan.tasks.len();
            // A new task and its purchase requirements are saved together. Other grid
            // edits rely on the original row indices and cannot follow an insertion.
            let insert_with_purchase = matches!(
                commands.as_slice(),
                [
                    Command::InsertLinked { .. },
                    Command::Procurement(crate::procurement::Edit::Require { .. })
                ]
            );
            // Outline edits change row order. Keep them separate from cell edits
            // whose schedule indices refer to the original task order.
            let outlining = commands.iter().all(|cmd| matches!(cmd, Command::Indent(_)))
                || commands
                    .iter()
                    .all(|cmd| matches!(cmd, Command::Outdent(_)));
            let deleting = commands
                .iter()
                .all(|command| matches!(command, Command::Remove(_) | Command::RemoveResource(_)));
            for command in commands {
                use crate::schedule_risk::Edit as RiskEdit;
                if let Command::ScheduleRisk(
                    edit @ (RiskEdit::Profile { .. }
                    | RiskEdit::Purchase { .. }
                    | RiskEdit::PriceClass { .. }),
                ) = command
                {
                    risk_profiles.push(edit);
                    continue;
                }
                // Grid batches use the previous schedule unless a period edit needs fresh timing.
                let supported = match &command {
                    Command::InsertLinked { .. } => insert_with_purchase,
                    Command::Remove(_) | Command::RemoveResource(_) => deleting,
                    Command::Indent(_) | Command::Outdent(_) => outlining,
                    Command::EditLinked { id, .. }
                    | Command::EditFields { id, .. }
                    | Command::SetManualSchedule { id, .. }
                    | Command::SetTaskPlacement { id, .. } => {
                        plan.index(*id).is_some_and(|index| index < original_tasks)
                    }
                    Command::AddLinked { after: None, .. }
                    | Command::SetTaskDate { .. }
                    | Command::SetGanttDate { .. }
                    | Command::SetTaskRules { .. }
                    | Command::SetTaskLevelingProtection { .. }
                    | Command::SetMilestoneRollup { .. }
                    | Command::SetWbsCode { .. }
                    | Command::SetWbsScheme(_)
                    | Command::RenumberWbs(_)
                    | Command::SetTaskSuccessors { .. }
                    | Command::SetTaskResources { .. }
                    | Command::SetTaskPriority { .. }
                    | Command::SetAssignmentPeriodWork { .. }
                    | Command::SetAssignmentHourWork { .. }
                    | Command::SetAssignmentHourActual { .. }
                    | Command::SetAssignmentContour { .. }
                    | Command::SetAssignmentActualCosts { .. }
                    | Command::SetCompletedAssignmentActualCost { .. }
                    | Command::SetTaskActive { .. }
                    | Command::SetTaskEarnedValue { .. }
                    | Command::SetTaskProgress { .. }
                    | Command::SetRemainingNotBefore { .. }
                    | Command::SetFixedCost { .. }
                    | Command::SetCustomFieldValue { .. }
                    | Command::SaveCustomField { .. }
                    | Command::SaveGanttView { .. }
                    | Command::SetGanttColumnPresets(_)
                    | Command::SetCalendars { .. }
                    | Command::SetTaskCategories { .. }
                    | Command::ToggleTaskCategory { .. }
                    | Command::SetTaskBarStyle { .. }
                    | Command::SaveCategories(_)
                    | Command::SaveResource(_)
                    | Command::SetResourceSheetView(_)
                    | Command::SaveProjectRecord { .. }
                    | Command::Backlog(
                        crate::backlog::Edit::Indent(_) | crate::backlog::Edit::Outdent(_),
                    )
                    | Command::Procurement(_)
                    | Command::Engineering(_)
                    | Command::SetProjectAnchor { .. }
                    | Command::SetCurrency(_)
                    | Command::SetStatus { .. }
                    | Command::SetReportWeekStart(_)
                    | Command::SetWorkTimeUnits(_)
                    | Command::SetNetworkLayout(_)
                    | Command::SetLocalisation(_)
                    | Command::Settings { .. } => true,
                    _ => false,
                };
                if !supported {
                    return Err(PlanError::Invalid(
                        "This action cannot be included in a grid edit".into(),
                    ));
                }
                let task_id = next_id.max(plan.next_id);
                let resource_id = next_resource_id.max(plan.resources.next_id);
                added =
                    apply_grid_cell(plan, command, task_id, resource_id, schedule, prior_edits)?
                        .or(added);
                prior_edits = true;
            }
            if !risk_profiles.is_empty() {
                // Validate pasted risk bounds against the durations after the other cells are applied.
                let updated = prior_edits.then(|| Schedule::calculate(plan)).transpose()?;
                let timing = updated.as_ref().unwrap_or(schedule);
                for edit in risk_profiles {
                    crate::schedule_risk::edit(plan, timing, edit)?;
                }
            }
            return Ok(added);
        }
        Command::InsertLinked {
            anchor,
            after,
            name,
            duration,
            predecessors,
        } => {
            let index = find(plan, plan.recurring_parent(anchor).unwrap_or(anchor))?;
            let at = if after {
                plan.subtree_end(index)
            } else {
                index
            };
            let depth = plan.tasks[index].depth;
            let added = apply(
                plan,
                Command::AddLinked {
                    after: None,
                    name,
                    duration,
                    predecessors,
                },
                next_id,
                next_resource_id,
                schedule,
            )?;
            plan.tasks.last_mut().unwrap().depth = depth;
            plan.tasks[at..].rotate_right(1);
            return Ok(added);
        }
        Command::InsertTaskRows {
            after,
            count,
            after_subtree,
        } => {
            let series = plan.recurring_parent(after);
            let index = find(plan, series.unwrap_or(after))?;
            // A recurring series owns its occurrences and must stay together.
            let (position, depth) = if !after_subtree && series.is_none() && plan.is_summary(index)
            {
                (index + 1, plan.tasks[index].depth + 1)
            } else {
                (plan.subtree_end(index), plan.tasks[index].depth)
            };
            if count == 0 || count > crate::MAX_TASKS - plan.tasks.len() {
                return Err(PlanError::Invalid(
                    "The new rows exceed the task table.".into(),
                ));
            }
            plan.next_id = next_id
                .checked_add(u32::try_from(count).unwrap())
                .ok_or_else(|| PlanError::Invalid("Task IDs exhausted".into()))?;
            let rows = (next_id..plan.next_id).map(|id| Task {
                id: TaskId(id),
                name: "New task".into(),
                duration: WorkDuration::DAY,
                duration_basis: crate::DurationBasis::Working,
                depth,
                predecessors: Vec::new(),
            });
            plan.tasks.splice(position..position, rows);
            for id in next_id..plan.next_id {
                apply_task_defaults(plan, TaskId(id));
            }
            return Ok(Some(TaskId(next_id)));
        }
        Command::Add {
            after,
            name,
            duration,
            predecessors,
        } => {
            let (at, depth) = if let Some(id) = after {
                let index = find(plan, plan.recurring_parent(id).unwrap_or(id))?;
                (plan.subtree_end(index), plan.tasks[index].depth)
            } else {
                (plan.tasks.len(), 0)
            };
            let id = TaskId(next_id);
            plan.next_id = next_id
                .checked_add(1)
                .ok_or_else(|| PlanError::Invalid("Task IDs exhausted".into()))?;
            plan.tasks.insert(
                at,
                Task {
                    id,
                    name,
                    depth,
                    duration,
                    duration_basis: crate::DurationBasis::Working,
                    predecessors,
                },
            );
            apply_task_defaults(plan, id);
            return Ok(Some(id));
        }
        Command::AddLinked {
            after,
            name,
            duration,
            predecessors,
        } => {
            let ids = predecessors
                .iter()
                .map(|dependency| dependency.predecessor)
                .collect();
            let added = apply(
                plan,
                Command::Add {
                    after,
                    name,
                    duration: duration.length,
                    predecessors: ids,
                },
                next_id,
                next_resource_id,
                schedule,
            )?;
            let index = find(plan, TaskId(next_id))?;
            plan.tasks[index].duration_basis = duration.basis;
            if duration.estimated == Some(true) {
                plan.task_rules
                    .entry(TaskId(next_id))
                    .or_default()
                    .estimated = true;
            }
            replace_links(plan, TaskId(next_id), predecessors);
            return Ok(added);
        }
        Command::AddTimeBlock {
            after,
            name,
            duration,
            predecessors,
            start,
        } => {
            if duration.length.is_zero() {
                return Err(PlanError::Invalid(
                    "Enter a positive duration for the time block.".into(),
                ));
            }
            let added = apply(
                plan,
                Command::AddLinked {
                    after,
                    name,
                    duration,
                    predecessors,
                },
                next_id,
                next_resource_id,
                schedule,
            )?;
            let id = TaskId(next_id);
            if let Some(at) = start {
                plan.task_rules.entry(id).or_default().constraint = Some(DateConstraint {
                    kind: crate::ConstraintKind::StartNoEarlier,
                    at,
                });
            }
            plan.backlog.designate_new(id);
            return Ok(added);
        }
        Command::Backlog(edit) => crate::backlog::edit(plan, schedule, edit)?,
        Command::Procurement(edit) => {
            if let crate::procurement::Edit::Require { task, .. } = &edit {
                find(plan, *task)?;
            }
            if let crate::procurement::Edit::Remove(id) = &edit {
                plan.schedule_risk.purchases.remove(id);
                plan.schedule_risk.prices.remove(id);
            }
            plan.procurement.edit(edit)?;
        }
        Command::Edit {
            id,
            name,
            duration,
            predecessors,
        } => {
            let index = find(plan, id)?;
            let task = &plan.tasks[index];
            let duration = (task.duration != duration).then_some(TaskDuration {
                estimated: None,
                length: duration,
                basis: task.duration_basis,
            });
            edit_fields(plan, schedule, index, name, duration, predecessors);
        }
        Command::EditLinked {
            id,
            name,
            duration,
            predecessors,
            dates,
        } => {
            let index = find(plan, id)?;
            let ids = predecessors
                .iter()
                .map(|dependency| dependency.predecessor)
                .collect();
            edit_fields(plan, schedule, index, name, duration, ids);
            replace_links(plan, id, predecessors);
            if let Some(dates) = dates {
                set_task_rules(plan, id, dates.constraint, dates.deadline);
            }
        }
        Command::SetTaskMilestone { id, marked } => {
            let index = find(plan, id)?;
            if plan.is_summary(index) {
                return Err(PlanError::Invalid("Mark milestones on leaf tasks.".into()));
            }
            if marked || plan.task_rules.contains_key(&id) {
                let rules = plan.task_rules.entry(id).or_default();
                rules.milestone = marked;
                if *rules == crate::TaskRules::default() {
                    plan.task_rules.remove(&id);
                }
            }
        }
        Command::SetTaskLevelingProtection { id, protect } => {
            if plan.is_summary(find(plan, id)?) {
                return Err(PlanError::Invalid(
                    "Set leveling protection on a leaf task.".into(),
                ));
            }
            let rules = plan.task_rules.entry(id).or_default();
            rules.prevent_leveling_split = protect;
            if *rules == crate::TaskRules::default() {
                plan.task_rules.remove(&id);
            }
        }
        Command::SetMilestoneRollup { id, show } => {
            if plan.is_summary(find(plan, id)?) {
                return Err(PlanError::Invalid(
                    "Roll up milestones from the child task.".into(),
                ));
            }
            let rules = plan.task_rules.entry(id).or_default();
            rules.rollup_milestone = show;
            if *rules == crate::TaskRules::default() {
                plan.task_rules.remove(&id);
            }
        }
        Command::SetTaskRules {
            id,
            constraint,
            deadline,
        } => {
            find(plan, id)?;
            set_task_rules(plan, id, constraint, deadline);
        }
        Command::SetTaskSuccessors { id, successors } => {
            find(plan, id)?;
            let mut outgoing = BTreeMap::new();
            for (successor, link) in successors {
                find(plan, successor)?;
                if successor == id || outgoing.insert(successor, link).is_some() {
                    return Err(PlanError::Invalid(
                        "Remove the task itself and duplicate successors.".into(),
                    ));
                }
            }
            for index in 0..plan.tasks.len() {
                let task = &plan.tasks[index];
                let existing = task.predecessors.iter().position(|&from| from == id);
                let link = outgoing.get(&task.id).copied();
                if existing.is_none() && link.is_none() {
                    continue;
                }
                let target = task.id;
                let mut predecessors: Vec<_> = plan.dependencies(task).collect();
                match (existing, link) {
                    (Some(index), Some(link)) => predecessors[index].link = link,
                    (Some(index), None) => {
                        predecessors.remove(index);
                    }
                    (None, Some(link)) => predecessors.push(Dependency {
                        predecessor: id,
                        link,
                    }),
                    (None, None) => unreachable!(),
                }
                plan.tasks[index].predecessors = predecessors
                    .iter()
                    .map(|dependency| dependency.predecessor)
                    .collect();
                replace_links(plan, target, predecessors);
            }
        }
        Command::SetEarnedValueOptions(options) => plan.earned_value = options,
        Command::SetTaskEarnedValue {
            id,
            method,
            physical_percent_complete,
        } => {
            let index = find(plan, id)?;
            if plan.is_summary(index) {
                return Err(PlanError::Invalid(
                    "Enter physical progress and earned value methods on individual tasks".into(),
                ));
            }
            let rules = plan.task_rules.entry(id).or_default();
            rules.earned_value_method = method;
            rules.physical_percent_complete = physical_percent_complete;
            remove_empty_rules(plan, id);
        }
        Command::SetTaskPlacement { id, placement } => {
            find(plan, id)?;
            let rules = plan.task_rules.entry(id).or_default();
            rules.placement = placement;
            rules.constraint = None;
            remove_empty_rules(plan, id);
        }
        Command::SetManualSchedule {
            id,
            schedule: mut manual,
        } => {
            let index = find(plan, id)?;
            let rules = plan.task_rules.entry(id).or_default();
            if manual.is_none()
                && let Some(previous) = &rules.manual
                && let Some(duration) = previous.task_duration().or_else(|| {
                    schedule
                        .rows
                        .get(index)
                        .filter(|timing| timing.scheduled)
                        .map(Timing::duration_input)
                })
                && !plan.is_summary(index)
            {
                plan.tasks[index].duration = duration.length;
                plan.tasks[index].duration_basis = duration.basis;
            }
            let rules = plan.task_rules.entry(id).or_default();
            if let Some(input) = &mut manual {
                rules.leveling_delay_minutes = 0;
                let prior_duration = rules.manual.as_ref().map(|manual| manual.duration.as_str());
                if prior_duration != Some(input.duration.as_str()) {
                    if let Ok(duration) = TaskDuration::parse_task_entry(
                        &input.duration,
                        crate::WorkTimeUnits::default(),
                    ) {
                        if duration.estimated == Some(true) {
                            rules.estimated = true;
                            input.duration = input
                                .duration
                                .trim_end()
                                .trim_end_matches('?')
                                .trim_end()
                                .to_owned();
                        } else if prior_duration.is_some() {
                            rules.estimated = false;
                        }
                    } else if input.duration.starts_with(|ch: char| ch.is_ascii_digit())
                        && input.duration.contains('?')
                    {
                        return Err(PlanError::Invalid(
                            "Add a single ? after a valid duration to mark an estimate.".into(),
                        ));
                    }
                }
            }
            rules.manual = manual;
            remove_empty_rules(plan, id);
        }
        Command::CaptureBaseline(saved_on) => capture_baseline(plan, schedule, 0, saved_on)?,
        Command::CaptureBaselineSlot { slot, saved_on } => {
            capture_baseline(plan, schedule, slot, saved_on)?
        }
        Command::ClearBaseline => plan.set_baseline_at(0, None)?,
        Command::ClearBaselineSlot(slot) => plan.set_baseline_at(slot, None)?,
        Command::CaptureTaskBaselines {
            slot,
            saved_on,
            tasks,
            rollup,
        } => crate::baseline::capture_selected(plan, schedule, slot, saved_on, &tasks, rollup)?,
        Command::ClearTaskBaselines { slot, tasks } => {
            crate::baseline::clear_selected(plan, slot, &tasks)?
        }
        Command::SaveInterimPlan {
            slot,
            source,
            saved_on,
            tasks,
            rollup,
        } => crate::interim::save(
            plan,
            schedule,
            slot,
            source,
            saved_on,
            tasks.as_ref(),
            rollup,
        )?,
        Command::ClearInterimPlan { slot, tasks } => {
            crate::interim::clear(plan, slot, tasks.as_ref())?
        }
        Command::SetGanttColumnPresets(presets) => {
            if presets
                .keys()
                .any(|name| name.is_empty() || name.trim() != name)
            {
                return Err(PlanError::Invalid(
                    "Enter a name for each column preset.".into(),
                ));
            }
            plan.gantt_column_presets = Some(presets);
        }
        Command::SetResourceSheetView(view) => plan.resource_sheet_view = view,
        Command::SetWbsScheme(scheme) => {
            scheme.validate()?;
            plan.wbs_scheme = scheme;
        }
        Command::SetWbsCode { id, code } => {
            find(plan, id)?;
            if let Some(code) = &code {
                plan.wbs_scheme.validate_code(code)?;
            }
            plan.task_rules.entry(id).or_default().wbs_code = code;
            remove_empty_rules(plan, id);
        }
        Command::RenumberWbs(root) => {
            for (id, code) in plan.wbs_scheme.numbering(plan, root)? {
                plan.task_rules.entry(id).or_default().wbs_code = Some(code);
            }
        }
        Command::SaveGanttView { name, view } => {
            let name = name.trim();
            if name.is_empty() {
                return Err(PlanError::Invalid(
                    "Enter a name for the Gantt view.".into(),
                ));
            }
            if let Some(view) = view {
                plan.gantt_views.insert(name.to_owned(), view);
            } else {
                plan.gantt_views.remove(name);
            }
        }
        Command::SaveReport { index, mut report } => {
            report.name = report.name.trim().to_owned();
            if let Some(index) = index {
                *plan
                    .reports
                    .get_mut(index)
                    .ok_or_else(|| PlanError::Invalid("This report no longer exists.".into()))? =
                    report;
            } else {
                plan.reports.push(report);
            }
        }
        Command::RemoveReport(index) => {
            if index >= plan.reports.len() {
                return Err(PlanError::Invalid("This report no longer exists.".into()));
            }
            plan.reports.remove(index);
        }
        Command::SetReportBudget(budget) => plan.report_budget = budget,
        Command::SetReportWeekStart(day) => plan.report_week_start = day,
        Command::SetWorkTimeUnits(units) => plan.work_time_units = units,
        Command::SetExternalLinks(links) => plan.external_links = links,
        Command::SaveProjectRecord { id, record } => {
            plan.project_records.save(id, *record)?;
        }
        Command::RemoveProjectRecord(id) => {
            if matches!(plan.project_records.entries.get(&id).map(|record| &record.kind), Some(crate::project_records::ProjectRecordKind::Change { impact: Some(impact), .. }) if impact.applied.is_some())
            {
                return Err(PlanError::Invalid(
                    "An applied change retains its decision and impact snapshot.".into(),
                ));
            }
            if plan.project_records.entries.remove(&id).is_none() {
                return Err(PlanError::Invalid(
                    "The project record no longer exists.".into(),
                ));
            }
        }
        Command::Engineering(edit) => {
            if let crate::engineering::Edit::RecordGateDecision { id, decision } = &edit {
                decision.validate_linked_tasks(plan)?;
                use crate::engineering::{gates::DecisionResult, learning::ReadinessTarget};
                if matches!(
                    decision.result,
                    DecisionResult::Proceed | DecisionResult::ProceedWithExceptions { .. }
                ) && !plan
                    .engineering
                    .learning_blockers(ReadinessTarget::Gate(*id))
                    .is_empty()
                {
                    return Err(PlanError::Invalid(
                        "Resolve the blocking learning questions before approving this gate."
                            .into(),
                    ));
                }
            }
            crate::engineering::EngineeringGraph::edit(plan, edit)?;
        }
        Command::Github(_) => {
            return Err(PlanError::Invalid(
                "Apply GitHub edits through a project session.".into(),
            ));
        }
        Command::ScheduleRisk(edit) => crate::schedule_risk::edit(plan, schedule, edit)?,
        Command::BuildCosts(edit) => crate::build_costs::edit(plan, edit)?,
        Command::SaveAcceptanceCriteria(criteria) => {
            if plan.project_records.closure.is_some() {
                return Err(PlanError::Invalid(
                    "Reopen the project to edit its acceptance criteria.".into(),
                ));
            }
            plan.project_records.criteria = criteria;
        }
        Command::SetProjectClosure(closure) => {
            if let Some(closure) = &closure {
                closure.validate_dispositions(plan, schedule)?;
            }
            plan.project_records.closure = closure;
        }
        Command::SetCalendarStyle(style) => plan.calendar_style = style,
        Command::SetNetworkLayout(layout) => plan.network_layout = layout,
        Command::SetLocalisation(localisation) => plan.localisation = localisation,
        Command::SetTaskComment { id, comment } => {
            find(plan, id)?;
            match comment.filter(|comment| !comment.is_empty()) {
                Some(mut comment) => {
                    comment.text = comment.text.trim_end().to_owned();
                    plan.comments.insert(id, comment);
                }
                None => {
                    plan.comments.remove(&id);
                }
            }
        }
        Command::SaveCategories(list) => plan.categories.save_list(list)?,
        Command::SetTaskCategories { tasks, categories } => {
            for &task in &tasks {
                find(plan, task)?;
            }
            plan.categories.assign(&tasks, &categories)?;
        }
        Command::SetTaskBarStyle { tasks, style } => {
            for &task in &tasks {
                find(plan, task)?;
            }
            for task in tasks {
                match style.filter(|style| !style.is_default()) {
                    Some(style) => {
                        plan.task_styles.insert(task, style);
                    }
                    None => {
                        plan.task_styles.remove(&task);
                    }
                }
            }
        }
        Command::ToggleTaskCategory {
            tasks,
            category,
            on,
        } => {
            for &task in &tasks {
                find(plan, task)?;
            }
            plan.categories.toggle(&tasks, category, on)?;
        }
        Command::SetTimeline(mut bars) => {
            for bar in &mut bars {
                bar.name = bar.name.trim().to_owned();
            }
            plan.timeline = bars;
        }
        Command::SaveCustomField { field, definition } => {
            if let Some(mut definition) = definition {
                definition.name = definition.name.trim().to_owned();
                if let Some(formula) = &mut definition.formula {
                    formula.bind(plan, field).map_err(PlanError::Invalid)?;
                }
                plan.custom_fields.entry(field).or_default().definition = definition;
            } else {
                plan.custom_fields.remove(&field);
                for view in plan.gantt_views.values_mut() {
                    view.custom_columns.retain(|column| column.field != field);
                    view.column_order
                        .retain(|key| *key != crate::GanttColumnKey::Custom(field));
                }
                if let Some(presets) = &mut plan.gantt_column_presets {
                    for preset in presets.values_mut() {
                        preset.custom_columns.retain(|column| column.field != field);
                        preset
                            .column_order
                            .retain(|key| *key != crate::GanttColumnKey::Custom(field));
                    }
                }
            }
        }
        Command::SetCustomFieldValue { field, row, value } => {
            if plan.is_calculated_custom_value(field, row) {
                return Err(PlanError::Invalid(
                    "This field is calculated and cannot be edited directly.".into(),
                ));
            }
            let settings = plan.custom_fields.get_mut(&field).ok_or_else(|| {
                PlanError::Invalid(format!("Custom field #{field} does not exist."))
            })?;
            if let Some(value) = value {
                settings.values.insert(row, value);
            } else {
                settings.values.remove(&row);
            }
        }
        Command::EditFields {
            id,
            name,
            duration,
            predecessors,
        } => {
            let index = find(plan, id)?;
            let duration = duration.map(|length| TaskDuration {
                estimated: None,
                length,
                basis: plan.tasks[index].duration_basis,
            });
            edit_fields(plan, schedule, index, name, duration, predecessors);
        }
        Command::Indent(id) => {
            let index = find(plan, id)?;
            if previous_sibling(plan, index).is_none() {
                return Err(PlanError::Invalid(
                    "A task needs a previous sibling to indent under".into(),
                ));
            }
            let end = plan.subtree_end(index);
            for task in &mut plan.tasks[index..end] {
                task.depth += 1;
            }
        }
        Command::Outdent(id) => {
            let index = find(plan, id)?;
            let depth = plan.tasks[index].depth;
            let Some(parent) = (0..index).rev().find(|&row| plan.tasks[row].depth < depth) else {
                return Err(PlanError::Invalid(
                    "This task is already at the top outline level".into(),
                ));
            };
            let end = plan.subtree_end(index);
            let parent_end = plan.subtree_end(parent);
            for task in &mut plan.tasks[index..end] {
                task.depth -= 1;
            }
            plan.tasks[index..parent_end].rotate_left(end - index);
        }
        Command::Move { id, down } => {
            let index = find(plan, id)?;
            let end = plan.subtree_end(index);
            if down {
                if plan
                    .tasks
                    .get(end)
                    .is_some_and(|next| next.depth == plan.tasks[index].depth)
                {
                    let next_end = plan.subtree_end(end);
                    plan.tasks[index..next_end].rotate_left(end - index);
                }
            } else if let Some(previous) = previous_sibling(plan, index) {
                plan.tasks[previous..end].rotate_right(end - index);
            }
        }
        Command::ReorderTasks {
            tasks,
            anchor,
            after,
        } => {
            let placement = plan.task_placement(&tasks, anchor, after)
                .ok_or_else(|| PlanError::Invalid("Cannot move these tasks into their own branch or beyond the outline depth limit.".into()))?;
            placement.apply(&mut plan.tasks, |task, depth| task.depth = depth);
        }
        Command::Remove(id) => {
            let index = find(plan, id)?;
            if let Some(parent) = plan.recurring_parent(id)
                && parent != id
                && plan.recurring_tasks[&parent].occurrences.len() == 1
            {
                return Err(PlanError::Invalid(
                    "Delete the recurring summary to remove the entire series".into(),
                ));
            }
            let end = plan.subtree_end(index);
            let removed: BTreeSet<_> = plan.tasks.drain(index..end).map(|task| task.id).collect();
            cleanup_removed_tasks(plan, &removed);
        }
        Command::SetTaskActive { id, active } => {
            find(plan, id)?;
            let rules = plan.task_rules.entry(id).or_default();
            rules.inactive = !active;
            if *rules == crate::TaskRules::default() {
                plan.task_rules.remove(&id);
            }
        }
        Command::Settings {
            name,
            start,
            calendar,
            critical_path,
        } => {
            plan.name = name;
            plan.start = start;
            plan.calendar = calendar;
            plan.critical_path = critical_path;
        }
        Command::SetProjectAnchor { finish } => {
            if plan.finish_anchor.is_some() != finish.is_some() {
                if finish.is_none()
                    && let Some(start) = schedule.start
                {
                    plan.start = start.date;
                }
                plan.resources.leveled = false;
                clear_task_leveling(plan);
            }
            plan.finish_anchor = finish;
        }
        Command::MoveProject(options) => crate::project_move::apply(plan, schedule, options)?,
        Command::SaveResource(resource) => resources::save(plan, resource, next_resource_id)?,
        Command::RemoveResource(id) => resources::remove(plan, schedule, id)?,
        Command::SetTaskResources { id, settings } => {
            resources::set_task_resources(plan, schedule, id, settings)?
        }
        Command::SetTaskPriority { id, priority } => {
            let index = find(plan, id)?;
            if priority > 1000 {
                return Err(PlanError::Invalid(
                    "Enter a priority from 0 to 1000.".into(),
                ));
            }
            for row in index..plan.subtree_end(index) {
                if plan.is_summary(row) {
                    continue;
                }
                let task = plan.tasks[row].id;
                let settings = plan.resources.tasks.entry(task).or_default();
                settings.planning.priority = priority;
                if *settings == TaskResources::default() {
                    plan.resources.tasks.remove(&task);
                }
            }
        }
        Command::SetRemainingNotBefore { id, date } => {
            let index = find(plan, id)?;
            if plan.is_summary(index) {
                return Err(PlanError::Invalid(
                    "Reschedule the remaining work on individual tasks".into(),
                ));
            }
            plan.task_rules.entry(id).or_default().remaining_not_before = date;
            remove_empty_rules(plan, id);
        }
        Command::SetTaskProgress { id, edit } => {
            use crate::TaskProgressEdit::*;
            let index = find(plan, id)?;
            let timing = schedule.rows.get(index);
            if plan.is_summary(index)
                || !timing.is_some_and(|timing| timing.active && timing.scheduled)
            {
                return Err(PlanError::Invalid(
                    "Enter progress on an active leaf task.".into(),
                ));
            }
            let timing = timing.unwrap();
            let settings = plan.resources.tasks.entry(id).or_default();
            let planning = &mut settings.planning;
            let start = timing.actual_start.unwrap_or(timing.start).datetime();
            if edit.requests_finish() {
                planning.check_finish_forecast(id)?;
            }
            match edit {
                FinishAndClearForecast(at) => {
                    planning.clear_remaining_forecast();
                    planning.actual_start.get_or_insert(start);
                    planning.actual_finish = at
                        .or(planning.actual_finish)
                        .or(Some(timing.finish.datetime()));
                    planning.percent_complete = Some(100);
                }
                Percent(value) => {
                    if value.is_some_and(|value| value > 0) {
                        planning.actual_start.get_or_insert(start);
                    }
                    if value == Some(100) {
                        planning
                            .actual_finish
                            .get_or_insert(timing.finish.datetime());
                    } else if value.is_some() && planning.actual_finish.is_some() {
                        return Err(PlanError::Invalid(
                            "Clear Actual finish before reopening this task.".into(),
                        ));
                    }
                    planning.percent_complete = value;
                }
                ActualStart(at) => planning.actual_start = at,
                ActualFinish(at) => {
                    if at.is_some() {
                        planning.actual_start.get_or_insert(start);
                        planning.percent_complete = Some(100);
                    } else if planning.percent_complete == Some(100) {
                        planning.percent_complete = None;
                    }
                    planning.actual_finish = at;
                }
                RemainingDuration(duration) => planning.remaining_duration = duration,
            }
            if *settings == TaskResources::default() {
                plan.resources.tasks.remove(&id);
            }
        }
        Command::SetGanttDate { id, finish, at } => {
            let index = find(plan, id)?;
            let planning = plan.resources.tasks.get(&id).map(|task| &task.planning);
            let pinned = planning.is_some_and(|planning| {
                if finish {
                    planning.manual_finish.is_some()
                } else {
                    planning.manual_start.is_some()
                }
            });
            if plan.manual_schedule(id).is_some() || pinned {
                return apply(
                    plan,
                    Command::SetTaskDate { id, finish, at },
                    next_id,
                    next_resource_id,
                    schedule,
                );
            }
            if plan.is_summary(index) {
                return Err(PlanError::Invalid(
                    "Summary task dates come from their subtasks".into(),
                ));
            }
            use crate::ConstraintKind::{
                FinishNoEarlier, FinishNoLater, StartNoEarlier, StartNoLater,
            };
            let kind = match (plan.finish_anchor.is_some(), finish) {
                (false, false) => StartNoEarlier,
                (false, true) => FinishNoEarlier,
                (true, false) => StartNoLater,
                (true, true) => FinishNoLater,
            };
            let existing = plan.constraint(id);
            if let Some(at) = at {
                if planning.is_some_and(|planning| planning.actual_finish.is_some()) {
                    return Err(PlanError::Invalid(
                        "Edit the actual dates to change a completed task".into(),
                    ));
                }
                if existing.is_some_and(|rule| rule.kind != kind)
                    || planning.is_some_and(|planning| {
                        planning.manual_start.is_some() || planning.manual_finish.is_some()
                    })
                {
                    return Err(PlanError::Invalid(
                        "Edit the existing date constraint or clear the pinned date before setting another boundary".into(),
                    ));
                }
                set_task_rules(
                    plan,
                    id,
                    Some(DateConstraint { kind, at }),
                    plan.deadline(id),
                );
            } else if existing.is_some_and(|rule| {
                // A bar drag sets a lower bound even when scheduling from the finish.
                rule.kind == kind || (!finish && rule.kind == StartNoEarlier)
            }) {
                set_task_rules(plan, id, None, plan.deadline(id));
            }
        }
        Command::SetTaskDate { id, finish, at } => {
            let index = find(plan, id)?;
            if let Some(manual) = plan
                .task_rules
                .get_mut(&id)
                .and_then(|rules| rules.manual.as_mut())
            {
                if at.is_some_and(|at| !crate::rules::valid_minute(at)) {
                    return Err(PlanError::DateRange);
                }
                manual.set_date(finish, at);
                return Ok(None);
            }
            if plan.is_summary(index) {
                return Err(PlanError::Invalid(
                    "Summary task dates come from their subtasks".into(),
                ));
            }
            let settings = plan.resources.tasks.entry(id).or_default();
            if settings.planning.actual_finish.is_some() && at.is_some() {
                return Err(PlanError::Invalid(
                    "Edit the actual dates to change a completed task".into(),
                ));
            }
            if plan.tasks[index].duration.is_zero() {
                settings.planning.manual_start = at;
                settings.planning.manual_finish = at;
            } else if finish {
                settings.planning.manual_finish = at;
            } else {
                settings.planning.manual_start = at;
            }
            if *settings == TaskResources::default() {
                plan.resources.tasks.remove(&id);
            }
        }
        Command::MoveTeamAssignment {
            task,
            from,
            to,
            start,
            prevent_overallocations,
        } => {
            team::move_work(
                plan,
                schedule,
                task,
                from,
                to,
                start,
                prevent_overallocations,
            )?;
        }
        Command::ReplaceTeamResource { tasks, from, to } => {
            if tasks.is_empty() {
                return Err(PlanError::Invalid(
                    "Select unfinished work to reassign.".into(),
                ));
            }
            for &task in &tasks {
                if let Some(reason) = team::replacement_issue(plan, schedule, task, from, to) {
                    return Err(PlanError::Invalid(format!("Task #{task}: {reason}")));
                }
            }
            for task in tasks {
                team::move_work(plan, schedule, task, Some(from), Some(to), None, false)?;
            }
        }
        Command::MoveTaskBar { id, start } => {
            let index = find(plan, id)?;
            if plan.is_summary(index) {
                return Err(PlanError::Invalid(
                    "Summary bars follow their subtasks".into(),
                ));
            }
            let timing = &schedule.rows[index];
            if timing.actual_start.is_some() {
                return Err(PlanError::Invalid(
                    "A task with posted work keeps its actual start".into(),
                ));
            }
            let shift = start - timing.start.datetime();
            if shift.is_zero() {
                return Ok(None);
            }
            let shifted =
                |date: NaiveDateTime| date.checked_add_signed(shift).ok_or(PlanError::DateRange);
            if let Some(manual) = plan
                .task_rules
                .get_mut(&id)
                .and_then(|rules| rules.manual.as_mut())
            {
                manual.set_date(false, Some(start));
                manual.set_date(true, Some(shifted(timing.finish.datetime())?));
            } else {
                use crate::ConstraintKind::StartNoEarlier;
                if let Some(rule) = plan.constraint(id)
                    && rule.kind != StartNoEarlier
                {
                    return Err(PlanError::Invalid(format!(
                        "Clear the “{}” constraint in Task information before moving this task.",
                        rule.kind
                    )));
                }
                set_task_rules(
                    plan,
                    id,
                    Some(DateConstraint {
                        kind: StartNoEarlier,
                        at: start,
                    }),
                    plan.deadline(id),
                );
                // Pins from a previous move or resize would override the new lower bound.
                if let Some(settings) = plan.resources.tasks.get_mut(&id) {
                    settings.planning.manual_start = None;
                    settings.planning.manual_finish = None;
                    if *settings == TaskResources::default() {
                        plan.resources.tasks.remove(&id);
                    }
                }
            }
            if let Some(settings) = plan.resources.tasks.get_mut(&id) {
                for split in &mut settings.planning.splits {
                    split.pause = shifted(split.pause)?;
                    split.resume = shifted(split.resume)?;
                }
            }
        }
        Command::MoveTaskSegment { id, segment, start } => {
            move_task_segment(plan, schedule, id, segment, start)?;
        }
        Command::ResizeTaskSegment {
            id,
            segment,
            finish,
            at,
        } => {
            resize_task_segment(plan, schedule, id, segment, finish, at)?;
        }
        Command::ResizeTaskBar { id, finish, at } => {
            let index = find(plan, id)?;
            let timing = &schedule.rows[index];
            if plan.is_summary(index) || timing.duration.is_zero() {
                return Err(PlanError::Invalid(
                    "Only tasks with a duration can be resized".into(),
                ));
            }
            if timing.actual_finish.is_some() || !finish && timing.actual_start.is_some() {
                return Err(PlanError::Invalid(
                    "A bar resize cannot move actual dates".into(),
                ));
            }
            let (start, end) = if finish {
                (timing.start.datetime(), at)
            } else {
                (at, timing.finish.datetime())
            };
            if start == timing.start.datetime() && end == timing.finish.datetime() {
                return Ok(None);
            }
            if start >= end {
                return Err(PlanError::Invalid(
                    "The start handle must stay before the finish handle".into(),
                ));
            }
            if let Some(manual) = plan
                .task_rules
                .get_mut(&id)
                .and_then(|rules| rules.manual.as_mut())
            {
                manual.set_date(false, Some(start));
                manual.set_date(true, Some(end));
                if timing.duration_basis.is_working() {
                    manual.duration.clear();
                }
                let settings = plan.resources.tasks.entry(id).or_default();
                trim_splits(settings, start, end);
                update_resized_work(plan, index, timing, start, end)?;
                return Ok(None);
            }
            let settings = plan.resources.tasks.entry(id).or_default();
            if timing.actual_start.is_none() {
                settings.planning.manual_start = Some(start);
            }
            settings.planning.manual_finish = Some(end);
            trim_splits(settings, start, end);
            update_resized_work(plan, index, timing, start, end)?;
        }
        Command::SetTaskSplits { id, mut splits } => {
            let index = find(plan, id)?;
            let timing = &schedule.rows[index];
            if plan.is_summary(index) || timing.duration.is_zero() {
                return Err(PlanError::Invalid(
                    "Only tasks with a duration can be split".into(),
                ));
            }
            splits.sort_unstable();
            let settings = plan.resources.tasks.entry(id).or_default();
            let earliest = timing.remaining_start.map(|point| point.datetime());
            for split in splits
                .iter()
                .filter(|split| !settings.planning.splits.contains(split))
            {
                if !earliest.is_some_and(|start| {
                    split.pause > start && split.pause < timing.finish.datetime()
                }) {
                    return Err(PlanError::Invalid(
                        "Place the pause inside the task's remaining scheduled work".into(),
                    ));
                }
                if plan
                    .task_rules
                    .get(&id)
                    .is_some_and(|rules| rules.manual.is_some())
                    && split.resume >= timing.finish.datetime()
                    || settings
                        .planning
                        .manual_finish
                        .is_some_and(|finish| split.resume >= finish)
                {
                    return Err(PlanError::Invalid(
                        "Resume the task before its manual finish".into(),
                    ));
                }
            }
            settings.planning.splits = splits;
            if *settings == TaskResources::default() {
                plan.resources.tasks.remove(&id);
            }
        }
        Command::SetCurrency(currency) => plan.resources.currency = currency,
        Command::SetDefaultFixedCostAccrual(accrual) => {
            plan.resources.default_fixed_cost_accrual = accrual;
        }
        Command::SetFixedCost { task, cost } => {
            if task == TaskId(0) {
                plan.resources.project_fixed_cost = cost;
            } else {
                find(plan, task)?;
                plan.task_rules.entry(task).or_default().fixed_cost = cost;
                remove_empty_rules(plan, task);
            }
        }
        Command::SetManualActualCosts(enabled) => {
            if enabled && !plan.resources.manual_actual_costs {
                for row in schedule.resources.assignments.values().flatten() {
                    if row.actual_cost == 0 {
                        continue;
                    }
                    let details = plan
                        .resources
                        .tasks
                        .get_mut(&row.task)
                        .unwrap()
                        .planning
                        .assignments
                        .entry(row.resource)
                        .or_default();
                    if details.actual_costs.is_none() {
                        let by_date = row
                            .daily
                            .iter()
                            .filter(|(_, day)| day.actual_cost != 0)
                            .map(|(&date, day)| {
                                Ok((
                                    date,
                                    u64::try_from(day.actual_cost).map_err(|_| {
                                        PlanError::Invalid(
                                            "Actual cost is outside the supported range".into(),
                                        )
                                    })?,
                                ))
                            })
                            .collect::<Result<_, PlanError>>()?;
                        let overtime = u64::try_from(row.actual_overtime_cost).map_err(|_| {
                            PlanError::Invalid(
                                "Actual overtime cost is outside the supported range".into(),
                            )
                        })?;
                        details.actual_costs = Some(crate::AssignmentActualCosts {
                            by_date,
                            undated: row.undated_actual_cost,
                            overtime,
                        });
                    }
                }
            }
            plan.resources.manual_actual_costs = enabled;
        }
        Command::SetAssignmentPeriodWork {
            task,
            resource,
            date,
            days,
            work,
        } => {
            planned_work::edit(plan, schedule, task, resource, date, days, work)?;
        }
        Command::SetAssignmentHourWork {
            task,
            resource,
            hour,
            work,
        } => {
            let window = planned_work::hour_window(hour)?;
            planned_work::edit_between(plan, schedule, task, resource, window, work)?;
        }
        Command::SetAssignmentHourActual {
            task,
            resource,
            hour,
            overtime,
            work,
        } => {
            planned_work::post_hour(plan, task, resource, hour, overtime, work)?;
        }
        Command::SetAssignmentContour {
            task,
            resource,
            contour,
        } => {
            let settings = plan
                .resources
                .tasks
                .get_mut(&task)
                .filter(|settings| {
                    matches!(
                        settings.assignments.get(&resource),
                        Some(AssignmentAmount::WorkUnits(_))
                    )
                })
                .ok_or_else(|| PlanError::Invalid("Choose an existing work assignment.".into()))?;
            let progress = settings.planning.assignments.entry(resource).or_default();
            if contour == crate::WorkContour::Contoured {
                return Err(PlanError::Invalid(
                    "Enter planned work in a period to create an edited contour.".into(),
                ));
            }
            if progress.work_profile.take().is_some()
                && let Some(row) = schedule
                    .resources
                    .assignments
                    .get(&resource)
                    .and_then(|rows| rows.iter().find(|row| row.task == task))
            {
                progress.remaining = (!row.completed).then_some(row.remaining_work);
            }
            progress.contour = contour;
            if *progress == crate::AssignmentProgress::default() {
                settings.planning.assignments.remove(&resource);
            }
        }
        Command::PostTimesheet(postings) => crate::timesheet::post(plan, schedule, postings)?,
        Command::SetAssignmentActualCosts {
            task,
            resource,
            costs,
        } => {
            if !plan.resources.manual_actual_costs {
                return Err(PlanError::Invalid(
                    "Switch the project to manual actual costs before entering a cost".into(),
                ));
            }
            let settings = plan
                .resources
                .tasks
                .get_mut(&task)
                .filter(|settings| settings.assignments.contains_key(&resource))
                .ok_or_else(|| {
                    PlanError::Invalid(format!(
                        "Resource #{resource} is not assigned to task #{task}"
                    ))
                })?;
            let details = settings.planning.assignments.entry(resource).or_default();
            let previous = details
                .actual_costs
                .as_ref()
                .and_then(crate::AssignmentActualCosts::total)
                .unwrap_or(0);
            details.actual_costs = costs
                .map(|mut costs| {
                    costs.by_date.retain(|_, amount| *amount != 0);
                    costs
                })
                .filter(|costs| *costs != crate::AssignmentActualCosts::default());
            let next = details
                .actual_costs
                .as_ref()
                .and_then(crate::AssignmentActualCosts::total)
                .unwrap_or(0);
            if let Some(amount) = settings.assignments.get_mut(&resource) {
                crate::build_costs::reconcile_posted_cost(
                    &plan.build_costs,
                    crate::build_costs::Source::Assignment { task, resource },
                    previous,
                    next,
                    amount,
                );
            }
            if *details == crate::AssignmentProgress::default() {
                settings.planning.assignments.remove(&resource);
            }
        }
        Command::SetCompletedAssignmentActualCost {
            task,
            resource,
            edit,
        } => {
            use crate::{CompletedActualCost, CompletedActualCostEdit};
            let row = schedule
                .resources
                .assignments
                .get(&resource)
                .and_then(|rows| rows.iter().find(|row| row.task == task));
            let clearing = matches!(&edit, CompletedActualCostEdit::Replace(None));
            if !clearing
                && (plan.resources.manual_actual_costs || !row.is_some_and(|row| row.completed))
            {
                return Err(PlanError::Invalid(
                    "An actual cost override requires a completed assignment and automatic actual costs.".into(),
                ));
            }
            let settings = plan
                .resources
                .tasks
                .get_mut(&task)
                .filter(|settings| settings.assignments.contains_key(&resource))
                .ok_or_else(|| {
                    PlanError::Invalid(format!(
                        "Resource #{resource} is not assigned to task #{task}"
                    ))
                })?;
            let details = settings.planning.assignments.entry(resource).or_default();
            details.completed_actual_cost = match edit {
                CompletedActualCostEdit::Replace(mut value) => {
                    if let Some(CompletedActualCost::Timephased(costs)) = &mut value {
                        costs.by_date.retain(|_, cents| *cents != 0);
                    }
                    value
                }
                CompletedActualCostEdit::Day { date, cents } => {
                    let row = row.expect("completed assignment");
                    let amounts =
                        || PlanError::Invalid("Actual cost is outside the supported range".into());
                    let mut by_date = row
                        .daily
                        .iter()
                        .filter(|(_, day)| day.actual_cost != 0)
                        .map(|(&date, day)| {
                            Ok((date, day.actual_cost.try_into().map_err(|_| amounts())?))
                        })
                        .collect::<Result<std::collections::BTreeMap<_, u64>, PlanError>>()?;
                    if cents == 0 {
                        by_date.remove(&date);
                    } else {
                        by_date.insert(date, cents);
                    }
                    let mut costs = crate::AssignmentActualCosts {
                        by_date,
                        undated: row.undated_actual_cost,
                        overtime: 0,
                    };
                    let total = costs.total().ok_or_else(amounts)?;
                    costs.overtime = row.actual_overtime_cost.min(u128::from(total)) as u64;
                    Some(CompletedActualCost::Timephased(costs))
                }
            };
            if *details == crate::AssignmentProgress::default() {
                settings.planning.assignments.remove(&resource);
            }
        }

        Command::LevelResources(leveled) => {
            clear_task_leveling(plan);
            plan.resources.leveled = leveled;
        }
        Command::ApplyLeveling(options) => {
            clear_task_leveling(plan);
            plan.resources.leveling = options;
            plan.resources.leveled = true;
        }
        Command::SetStatus { date, reschedule } => {
            plan.resources.status_date = date;
            plan.resources.reschedule_remaining = reschedule != StatusReschedule::KeepSchedule;
            plan.resources.reschedule_after_status_date =
                reschedule == StatusReschedule::AfterStatusDate;
        }
        Command::SetCalendars { calendars, active } => {
            plan.resources.calendars = calendars;
            plan.resources.project_calendar = active;
        }
        Command::Undo | Command::Redo => {
            unreachable!("history commands are handled by the session")
        }
        Command::ScheduleDeliverable { .. } => {
            return Err(PlanError::Invalid(
                "Preview and apply the scheduling anchor directly.".into(),
            ));
        }
        Command::SaveScenario { .. } | Command::RemoveScenario(_) | Command::ApplyScenario(_) => {
            return Err(PlanError::Invalid(
                "Use the scenario command directly.".into(),
            ));
        }
        Command::ApplyChangeImpact { .. } => {
            return Err(PlanError::Invalid(
                "Preview and apply the change impact directly.".into(),
            ));
        }
    }
    Ok(None)
}

fn move_task_segment(
    plan: &mut Plan,
    schedule: &Schedule,
    id: TaskId,
    segment: usize,
    new_start: NaiveDateTime,
) -> Result<(), PlanError> {
    let timing = &schedule.rows[find(plan, id)?];
    let mut segments = split_segments(timing, segment)?;
    let (start, finish) = segments[segment];
    if start == new_start {
        return Ok(());
    }
    if !crate::planning::valid_date(new_start.date()) {
        return Err(PlanError::DateRange);
    }
    if timing.actual_finish.is_some()
        || timing.actual_start.is_some()
            && timing
                .remaining_start
                .is_none_or(|point| start < point.datetime() || new_start < point.datetime())
    {
        return Err(PlanError::Invalid(
            "Only segments of remaining work can be moved".into(),
        ));
    }
    let (new_start, new_finish, length) = {
        let effective = calendar_for_edit(plan, id)?;
        let calendar = Timetable::including(&effective, new_start.date().min(start.date()));
        let settings = effective.resources.tasks.get(&id);
        let length =
            calendar.work_between(calendar.minute(start), calendar.minute(finish), settings)?;
        let (begin, end) = calendar.advance(calendar.minute(new_start), length, settings)?;
        (
            calendar.point(begin)?.datetime(),
            calendar.point(end)?.datetime(),
            length,
        )
    };
    if start == new_start && finish == new_finish {
        return Ok(());
    }
    if length == 0 || new_start >= new_finish {
        return Err(PlanError::Invalid(
            "The segment must contain working time".into(),
        ));
    }
    set_segment_dates(&mut segments, segment, (new_start, new_finish))?;
    pin_segments(plan, id, &segments);
    let settings = plan.resources.tasks.entry(id).or_default();
    // Keep each assignment's remaining effort when moving a segment onto a different shift.
    for (&resource, amount) in &settings.assignments {
        if matches!(amount, AssignmentAmount::WorkUnits(_))
            && let Some(row) = schedule
                .resources
                .assignments
                .get(&resource)
                .and_then(|rows| rows.iter().find(|row| row.task == id))
        {
            settings
                .planning
                .assignments
                .entry(resource)
                .or_default()
                .remaining = Some(row.remaining_work);
        }
    }
    Ok(())
}

fn resize_task_segment(
    plan: &mut Plan,
    schedule: &Schedule,
    id: TaskId,
    segment: usize,
    finish: bool,
    at: NaiveDateTime,
) -> Result<(), PlanError> {
    let index = find(plan, id)?;
    let timing = &schedule.rows[index];
    let mut segments = split_segments(timing, segment)?;
    let (from, to) = segments[segment];
    let (new_start, new_finish) = if finish { (from, at) } else { (at, to) };
    if (from, to) == (new_start, new_finish) {
        return Ok(());
    }
    if !crate::planning::valid_date(at.date()) {
        return Err(PlanError::DateRange);
    }
    let points = timing.bar_segments().nth(segment).unwrap();
    let posted_work_limit = timing
        .actual_start
        .and(timing.remaining_start)
        .map(|point| point.datetime());
    if !timing.can_resize_bar_edge(points, finish)
        || posted_work_limit.is_some_and(|limit| at < limit)
    {
        return Err(PlanError::Invalid(
            "A segment resize cannot move actual work".into(),
        ));
    }
    set_segment_dates(&mut segments, segment, (new_start, new_finish))?;
    let working_start = new_start.max(posted_work_limit.unwrap_or(new_start));
    {
        let effective = calendar_for_edit(plan, id)?;
        let calendar = Timetable::including(&effective, new_start.date());
        if working_start >= new_finish
            || calendar.work_between(
                calendar.minute(working_start),
                calendar.minute(new_finish),
                effective.resources.tasks.get(&id),
            )? == 0
        {
            return Err(PlanError::Invalid(
                "The resized segment must contain remaining working time".into(),
            ));
        }
    }
    pin_segments(plan, id, &segments);
    update_resized_work(
        plan,
        index,
        timing,
        segments[0].0,
        segments.last().unwrap().1,
    )
}

type SegmentDates = (NaiveDateTime, NaiveDateTime);

fn split_segments(timing: &Timing, segment: usize) -> Result<Vec<SegmentDates>, PlanError> {
    let segments: Vec<_> = timing
        .bar_segments()
        .map(|(from, to)| (from.datetime(), to.datetime()))
        .collect();
    if segments.len() < 2 || segment >= segments.len() {
        return Err(PlanError::Invalid(
            "This split segment no longer exists".into(),
        ));
    }
    Ok(segments)
}

fn set_segment_dates(
    segments: &mut [SegmentDates],
    segment: usize,
    (start, finish): SegmentDates,
) -> Result<(), PlanError> {
    if (segment > 0 && start < segments[segment - 1].1)
        || segments
            .get(segment + 1)
            .is_some_and(|&(next, _)| finish > next)
    {
        return Err(PlanError::Invalid(
            "Drop the segment without overlapping its neighbors".into(),
        ));
    }
    segments[segment] = (start, finish);
    Ok(())
}

fn trim_splits(settings: &mut TaskResources, start: NaiveDateTime, end: NaiveDateTime) {
    settings.planning.splits.retain_mut(|split| {
        split.pause = split.pause.max(start);
        split.resume = split.resume.min(end);
        split.pause < split.resume
    });
}

fn pin_segments(plan: &mut Plan, id: TaskId, segments: &[SegmentDates]) {
    let start = segments[0].0;
    let finish = segments.last().unwrap().1;
    let settings = plan.resources.tasks.entry(id).or_default();
    if let Some(manual) = plan
        .task_rules
        .get_mut(&id)
        .and_then(|rules| rules.manual.as_mut())
    {
        manual.set_date(false, Some(start));
        manual.set_date(true, Some(finish));
    } else {
        settings.planning.manual_start = Some(start);
        settings.planning.manual_finish = Some(finish);
    }
    settings.planning.splits = segments
        .windows(2)
        .filter_map(|pair| {
            let (pause, resume) = (pair[0].1, pair[1].0);
            (pause < resume).then_some(TaskSplit { pause, resume })
        })
        .collect();
}

fn update_resized_work(
    plan: &mut Plan,
    index: usize,
    timing: &Timing,
    start: NaiveDateTime,
    finish: NaiveDateTime,
) -> Result<(), PlanError> {
    let id = plan.tasks[index].id;
    let unfinished_start = if timing.actual_start.is_some() {
        timing
            .remaining_start
            .map_or(start, |point| point.datetime())
    } else {
        start
    };
    let remaining = resized_working_minutes(plan, id, unfinished_start, finish)?;
    plan.tasks[index].duration =
        WorkDuration::from_minutes(timing.actual_duration.minutes() + remaining);
    if let Some(manual) = plan
        .task_rules
        .get_mut(&id)
        .and_then(|rules| rules.manual.as_mut())
    {
        manual.duration = TaskDuration {
            estimated: None,
            length: plan.tasks[index].duration,
            basis: timing.duration_basis,
        }
        .to_string();
    }

    // A resize holds assignment units and calendars, and recalculates forecast work.
    let settings = plan.resources.tasks.get_mut(&id).unwrap();
    settings.work = None;
    for assignment in settings.planning.assignments.values_mut() {
        assignment.remaining = None;
    }
    if timing.actual_start.is_some() || settings.planning.remaining_duration.is_some() {
        settings.planning.remaining_duration = Some(WorkDuration::from_minutes(remaining));
    }
    Ok(())
}

fn resized_working_minutes(
    plan: &Plan,
    id: TaskId,
    start: NaiveDateTime,
    finish: NaiveDateTime,
) -> Result<u64, PlanError> {
    let effective = calendar_for_edit(plan, id)?;
    let settings = &effective.resources.tasks[&id];
    let calendar = Timetable::including(&effective, start.date());
    let from = calendar.minute(start);
    let end = calendar.minute(finish);
    let mut minutes = calendar.work_between(from, end, Some(settings))?;
    for split in &settings.planning.splits {
        let before = calendar.minute(split.pause).max(from);
        let after = calendar.minute(split.resume).min(end);
        if before < after {
            minutes -= calendar.work_between(before, after, Some(settings))?;
        }
    }
    if minutes == 0 {
        return Err(PlanError::Invalid(
            "The resized bar must contain remaining working time".into(),
        ));
    }
    Ok(minutes)
}

fn calendar_for_edit(plan: &Plan, id: TaskId) -> Result<std::borrow::Cow<'_, Plan>, PlanError> {
    if plan.manual_schedule(id).is_none() && plan.tasks[find(plan, id)?].duration_basis.is_working()
    {
        return Ok(std::borrow::Cow::Borrowed(plan));
    }
    Ok(crate::manual::project_inputs(plan)?.plan)
}

fn edit_fields(
    plan: &mut Plan,
    schedule: &Schedule,
    index: usize,
    name: String,
    duration: Option<TaskDuration>,
    predecessors: Vec<TaskId>,
) {
    let summary = plan.is_summary(index);
    if summary {
        crate::recurrence::rename_children(plan, index, &name);
    }
    let task = &mut plan.tasks[index];
    task.name = name;
    task.predecessors = predecessors;
    if let Some(rules) = plan.task_rules.get_mut(&task.id) {
        rules.links.retain(|id, _| task.predecessors.contains(id));
        if *rules == crate::TaskRules::default() {
            plan.task_rules.remove(&task.id);
        }
    }
    if summary {
        return;
    }
    let Some(input) = duration else { return };
    if let Some(estimated) = input.estimated
        && (estimated || plan.task_rules.contains_key(&task.id))
    {
        plan.task_rules.entry(task.id).or_default().estimated = estimated;
    }
    if let Some(manual) = plan
        .task_rules
        .get_mut(&task.id)
        .and_then(|rules| rules.manual.as_mut())
    {
        manual.duration = TaskDuration {
            estimated: None,
            ..input
        }
        .to_string();
        if manual.date(false).is_some() {
            manual.finish.clear();
        }
        return;
    }
    let duration = input.length;
    if let Some(settings) = plan.resources.tasks.get_mut(&task.id) {
        settings.planning.manual_finish = None;
        if settings.task_type == TaskType::FixedWork && !duration.is_zero() {
            let prior_work = schedule
                .resources
                .task_totals
                .get(&task.id)
                .map(|total| total.0);
            settings.work = prior_work.filter(|work| !work.is_zero());
            let prior_duration = schedule.rows[index].duration.minutes();
            for amount in settings.assignments.values_mut() {
                if let AssignmentAmount::WorkUnits(units) = amount {
                    let adjusted = (u128::from(*units) * u128::from(prior_duration))
                        .div_ceil(u128::from(duration.minutes()));
                    *units = adjusted.clamp(1, u128::from(u32::MAX)) as u32;
                }
            }
        } else {
            settings.work = None;
        }
    }
    task.duration = duration;
    task.duration_basis = input.basis;
}

fn replace_links(plan: &mut Plan, id: TaskId, predecessors: Vec<Dependency>) {
    plan.task_rules.entry(id).or_default().links = predecessors
        .into_iter()
        .filter(|dependency| dependency.link != Link::default())
        .map(|dependency| (dependency.predecessor, dependency.link))
        .collect();
    remove_empty_rules(plan, id);
}

fn remove_empty_rules(plan: &mut Plan, id: TaskId) {
    if plan.task_rules.get(&id) == Some(&crate::TaskRules::default()) {
        plan.task_rules.remove(&id);
    }
}

fn capture_baseline(
    plan: &mut Plan,
    schedule: &Schedule,
    slot: u8,
    saved_on: NaiveDate,
) -> Result<(), PlanError> {
    if !crate::planning::valid_date(saved_on) {
        return Err(PlanError::DateRange);
    }
    plan.set_baseline_at(slot, Some(Baseline::capture(plan, schedule, saved_on)?))
}

pub(crate) fn cleanup_removed_tasks(plan: &mut Plan, removed: &BTreeSet<TaskId>) {
    if removed.is_empty() {
        return;
    }
    plan.remove_custom_values(crate::FieldScope::Task, |row| {
        removed.contains(&TaskId(row))
    });
    plan.resources.tasks.retain(|id, _| !removed.contains(id));
    plan.external_links
        .entries
        .retain(|entry| !removed.contains(&entry.link.successor.task));
    plan.schedule_risk
        .profiles
        .retain(|id, _| !removed.contains(id));
    plan.project_records.remove_task_links(removed);
    plan.backlog.remove_tasks(removed);
    plan.procurement.remove_tasks(removed);
    plan.comments.retain(|id, _| !removed.contains(id));
    plan.categories.remove_tasks(removed);
    plan.task_styles.retain(|id, _| !removed.contains(id));
    plan.network_layout
        .positions
        .retain(|id, _| !removed.contains(id));
    plan.network_layout
        .routes
        .retain(|route| !removed.contains(&route.source) && !removed.contains(&route.target));
    plan.network_layout
        .collapsed_summaries
        .retain(|id| !removed.contains(id));
    plan.network_layout
        .card_templates
        .overrides
        .retain(|id, _| !removed.contains(id));
    for bar in &mut plan.timeline {
        bar.entries.retain(|id, _| !removed.contains(id));
    }
    plan.task_rules.retain(|id, rules| {
        rules
            .links
            .retain(|predecessor, _| !removed.contains(predecessor));
        !removed.contains(id) && *rules != crate::TaskRules::default()
    });
    if let LevelScope::Tasks(tasks) = &mut plan.resources.leveling.scope {
        tasks.retain(|task| !removed.contains(task));
        if tasks.is_empty() {
            plan.resources.leveling.scope = LevelScope::All;
            plan.resources.leveled = false;
        }
    }
    for task in &mut plan.tasks {
        task.predecessors.retain(|link| !removed.contains(link));
    }
    plan.recurring_tasks.retain(|id, series| {
        if removed.contains(id) {
            return false;
        }
        series.occurrences.retain(|&date, task| {
            if removed.contains(task) {
                series.skipped.insert(date);
                false
            } else {
                true
            }
        });
        true
    });
}

fn clear_task_leveling(plan: &mut Plan) {
    plan.task_rules.retain(|_, rules| {
        if rules.leveling_delay_minutes == 0 {
            return true;
        }
        rules.leveling_delay_minutes = 0;
        *rules != crate::TaskRules::default()
    });
    for settings in plan.resources.tasks.values_mut() {
        settings.planning.leveling_splits.clear();
        settings.planning.assignments.retain(|_, assignment| {
            if assignment.leveling_delay_minutes == 0 && assignment.leveling_splits.is_empty() {
                return true;
            }
            assignment.leveling_delay_minutes = 0;
            assignment.leveling_splits.clear();
            *assignment != crate::AssignmentProgress::default()
        });
    }
}

fn set_task_rules(
    plan: &mut Plan,
    id: TaskId,
    constraint: Option<DateConstraint>,
    deadline: Option<NaiveDateTime>,
) {
    let rules = plan.task_rules.entry(id).or_default();
    rules.constraint = constraint;
    if constraint.is_some() {
        rules.placement = crate::SchedulePlacement::ProjectDefault;
    }
    rules.deadline = deadline;
    remove_empty_rules(plan, id);
}

#[cfg(test)]
mod draft_tests {
    use super::*;

    fn task(name: &str, predecessor: Option<TaskId>) -> Command {
        Command::Add {
            after: None,
            name: name.into(),
            duration: WorkDuration::DAY,
            predecessors: predecessor.into_iter().collect(),
        }
    }

    #[test]
    fn draft_reuses_the_live_schedule_and_commits_a_single_history_entry() {
        let start = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
        let mut session = Session::new(Plan::new("Draft", start)).unwrap();
        let prior = session
            .execute(task("Desktop task", None))
            .unwrap()
            .unwrap();
        let mut draft = session.draft();
        assert!(Arc::ptr_eq(
            &session.state.schedule,
            &draft.session.state.schedule
        ));
        let first = draft
            .execute(task("First new task", Some(prior)))
            .unwrap()
            .unwrap();
        let second = draft
            .execute(task("Second new task", Some(first)))
            .unwrap()
            .unwrap();
        assert_eq!(session.plan().tasks.len(), 1);
        let schedule = draft.session.state.schedule.clone();
        assert_eq!(session.commit_draft(draft), Some(true));
        assert_eq!(session.plan().tasks[2].predecessors, [first]);
        assert!(Arc::ptr_eq(&session.state.schedule, &schedule));
        session.execute(Command::Undo).unwrap();
        assert_eq!(session.plan().tasks.len(), 1);
        assert!(session.can_undo());
        assert!(session.next_task_id().0 > second.0);
        session.execute(Command::Redo).unwrap();
        assert_eq!(session.plan().tasks.len(), 3);
    }

    #[test]
    fn task_index_follows_reordering_draft_commit_and_history() {
        let start = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
        let mut session = Session::new(Plan::new("Index", start)).unwrap();
        let first = session.execute(task("First", None)).unwrap().unwrap();
        let second = session.execute(task("Second", None)).unwrap().unwrap();
        assert_eq!(session.task_index(first), Some(0));
        let mut draft = session.draft();
        assert_eq!(draft.session().task_index(first), Some(0));
        draft
            .execute(Command::Move {
                id: second,
                down: false,
            })
            .unwrap();
        assert_eq!(draft.session().task_index(first), Some(1));
        assert_eq!(session.task_index(first), Some(0));
        assert_eq!(session.commit_draft(draft), Some(true));
        assert_eq!(session.task_index(first), Some(1));
        session.execute(Command::Undo).unwrap();
        assert_eq!(session.task_index(first), Some(0));
        session.execute(Command::Redo).unwrap();
        assert_eq!(session.task_index(first), Some(1));
        assert_eq!(session.task_index(TaskId(999)), None);
    }

    #[test]
    fn successor_lookup_follows_outline_order_and_session_history() {
        let start = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
        let mut session = Session::new(Plan::new("Links", start)).unwrap();
        let source = session.execute(task("Source", None)).unwrap().unwrap();
        let last = session
            .execute(task("Last", Some(source)))
            .unwrap()
            .unwrap();
        let first = session.execute(task("First", None)).unwrap().unwrap();
        session
            .execute(Command::Move {
                id: first,
                down: false,
            })
            .unwrap();
        let original = [(last, Link::default())];
        assert_eq!(session.successors(source), original);

        let link = "1SS+2h".parse::<Dependency>().unwrap().link;
        let changed = [(first, link), (last, Link::default())];
        let mut draft = session.draft();
        assert_eq!(draft.session().successors(source), original);
        draft
            .execute(Command::SetTaskSuccessors {
                id: source,
                successors: vec![(last, Link::default()), (first, link)],
            })
            .unwrap();
        assert_eq!(draft.session().successors(source), changed);
        assert_eq!(session.successors(source), original);
        assert_eq!(session.commit_draft(draft), Some(true));
        assert_eq!(session.successors(source), changed);
        session.execute(Command::Undo).unwrap();
        assert_eq!(session.successors(source), original);
        session.execute(Command::Redo).unwrap();
        assert_eq!(session.successors(source), changed);
        session.execute(Command::Remove(first)).unwrap();
        assert_eq!(session.successors(source), original);
    }

    #[test]
    fn old_drafts_stay_stale_after_undo_and_when_reopening_the_same_plan() {
        let start = NaiveDate::from_ymd_opt(2026, 1, 5).unwrap();
        let plan = Plan::new("Draft", start);
        let mut session = Session::new(plan.clone()).unwrap();
        let mut draft = session.draft();
        draft.execute(task("Proposed", None)).unwrap();
        session.execute(task("Desktop edit", None)).unwrap();
        session.execute(Command::Undo).unwrap();
        assert_eq!(session.plan(), &plan);
        assert_eq!(session.commit_draft(draft), None);
        assert_eq!(session.commit_draft(session.draft()), Some(false));
        let mut reopened = Session::new(plan).unwrap();
        assert_eq!(reopened.commit_draft(session.draft()), None);
    }
}
