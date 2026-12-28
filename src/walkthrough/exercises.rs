//! Check the live editor, including undo and redo. Examples use the same
//! commands as manual edits and never assume that task IDs equal row numbers.
use super::{App, Column};
use crate::{Command, Plan, locale, resource_graph, usage_range};
use jacaplan_core::{
    AssignmentAmount, FULL_UNITS, Resource, ResourceId, ResourceKind, TimelinePick, WorkDuration,
    backlog, procurement, report::ReportTemplate,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Exercise {
    FirstTask,
    SecondTask,
    EntryColumns,
    Link,
    Milestone,
    Connect,
    Baseline,
    Delay,
    SelectCard,
    Labels,
    Idea,
    Estimate,
    Started,
    MilestoneTimeline,
    TimelineTasks,
    Week,
    Durations,
    Worker,
    AssignFirst,
    WeeklyWork,
    WorkGraph,
    AssignSecond,
    Purchase,
    Price,
    Supply,
    Report,
    Preview,
    Explore(&'static [Exercise]),
}

use Exercise::*;

pub(super) fn worker(plan: &Plan) -> Option<ResourceId> {
    plan.resources
        .pool
        .values()
        .find(|r| r.kind == ResourceKind::Work && !r.budget)
        .map(|r| r.id)
}

/// The assignment editor treats commas, semicolons and brackets as syntax.
/// Use the editor's ID form for such names, duplicates and long labels.
pub(super) fn assignment_entry(plan: &Plan) -> String {
    let Some(id) = worker(plan) else {
        return String::new();
    };
    let name = &plan.resources.pool[&id].name;
    if name.chars().count() <= 30
        && !name.contains(['[', ']', '`', '\n', '\r'])
        && !name.starts_with('#')
        && let Some(first) = plan.tasks.first()
        && crate::gantt_fields::parse_resource_assignments(plan, first.id, name, None)
            .is_ok_and(|parsed| parsed.len() == 1 && parsed.contains_key(&id))
    {
        name.clone()
    } else {
        format!("#{id}")
    }
}

impl Exercise {
    // Only supply dependencies when explicitly requested. In particular, a
    // visit to another tab never seeds or replaces the user's practice data.
    fn requires(self) -> &'static [Self] {
        match self {
            SecondTask => &[FirstTask],
            EntryColumns | Link | Milestone => &[SecondTask],
            Connect => &[Link, Milestone],
            Delay => &[Baseline],
            Baseline | SelectCard | Labels | MilestoneTimeline | Week | Durations | Report => {
                &[Connect]
            }
            Estimate | Started => &[Idea],
            TimelineTasks => &[MilestoneTimeline],
            AssignFirst => &[Connect, Worker],
            WeeklyWork | WorkGraph | AssignSecond => &[AssignFirst],
            Price => &[Purchase],
            Supply => &[Purchase, Connect],
            Preview => &[Report],
            Explore(needs) => needs,
            _ => &[],
        }
    }

    pub(super) fn ready(self, app: &App) -> bool {
        self.requires().iter().all(|e| e.ready(app) && e.done(app))
    }

    pub(super) fn prepare(self, app: &mut App) {
        for &required in self.requires() {
            if !required.ready(app) {
                required.prepare(app);
            }
            if !required.done(app) {
                required.apply(app);
                if !required.done(app) {
                    break;
                }
            }
        }
    }

    pub(super) fn completed_fields(self, app: &App) -> u8 {
        let plan = app.session.plan();
        let Some(part) = plan.procurement.items().first() else {
            return 0;
        };
        let details = &part.details;
        let (first, second) = match self {
            Price => (details.quantity == 2, details.price_cents == 1200),
            Supply => (
                !details.lead_time.length.is_zero(),
                plan.tasks
                    .first()
                    .is_some_and(|t| details.required_by.contains(&t.id)),
            ),
            _ => return 0,
        };
        u8::from(first) + u8::from(second)
    }

    pub(super) fn done(self, app: &App) -> bool {
        let plan = app.session.plan();
        let tasks = &plan.tasks;
        let idea = plan.backlog.items().first();
        let part = plan.procurement.items().first();
        let assigned = |row: usize| {
            tasks.get(row).is_some_and(|task| {
                worker(plan).is_some_and(|id| {
                    plan.assignment_settings(task.id)
                        .assignments
                        .contains_key(&id)
                })
            })
        };
        match self {
            FirstTask => !tasks.is_empty(),
            SecondTask => tasks.len() >= 2,
            EntryColumns => crate::board::column_presets(plan)
                .get("Entry")
                .is_some_and(|entry| {
                    *entry == jacaplan_core::GanttColumns::from(&app.board_layout.view)
                }),
            Link => tasks
                .get(1)
                .is_some_and(|t| t.predecessors.contains(&tasks[0].id)),
            Milestone => tasks.get(2).is_some_and(|t| t.duration.is_zero()),
            Connect => {
                Milestone.done(app)
                    && Link.done(app)
                    && tasks[2].predecessors.contains(&tasks[1].id)
            }
            Baseline => plan.baselines().next().is_some(),
            Delay => tasks
                .first()
                .is_some_and(|t| t.duration > WorkDuration::DAY),
            SelectCard => tasks.get(1).is_some_and(|t| app.selected == Some(t.id)),
            Labels => app.network.dependency_labels(),
            Idea => idea.is_some(),
            Estimate => idea.is_some_and(|i| i.details.remaining.is_some_and(|d| !d.is_zero())),
            Started => idea.is_some_and(|i| i.details.status == backlog::Status::InProgress),
            MilestoneTimeline => tasks.get(2).is_some_and(|t| {
                plan.timeline
                    .iter()
                    .any(|bar| bar.entries.contains_key(&t.id))
            }),
            TimelineTasks => plan.timeline.iter().any(|bar| bar.entries.len() >= 2),
            Week => app.calendar_view.week,
            Durations => plan.calendar_style.show_duration,
            Worker => worker(plan).is_some(),
            AssignFirst => assigned(0),
            WeeklyWork => {
                app.usage_range.scale == usage_range::Scale::Weeks
                    && app.resource_view.metric == crate::resources::UsageMetric::Work
            }
            WorkGraph => {
                app.resource_view.graph.metric == resource_graph::Metric::Work
                    && app.resource_view.graph.period == jacaplan_core::ResourcePeriod::Day
            }
            AssignSecond => assigned(1),
            Purchase => part.is_some(),
            Price | Supply => self.completed_fields(app) == 2,
            Report => !plan.reports.is_empty(),
            Preview => app.report_designer.preview,
            Explore(_) => false,
        }
    }

    pub(super) fn feedback(self, app: &App, result: &str) -> String {
        if self == Delay
            && let Some(task) = app.session.plan().tasks.get(2)
            && let Some((_, baseline)) = app.session.plan().baselines().next()
            && let Some(before) = baseline.tasks.get(&task.id).and_then(|t| t.finish)
        {
            let after = app.session.schedule().rows[2].finish.date;
            let date = |d| locale::get().short_weekday_date(d);
            return format!(
                "The milestone moved from {} to {}. The thin bar still marks the baseline. Try `Undo` and `Redo` to compare.",
                date(before.date()),
                date(after)
            );
        }
        result.into()
    }

    pub(super) fn reveal(self, app: &mut App) {
        let (row, column) = match self {
            Milestone if app.session.plan().tasks.len() >= 3 => (2, Column::Duration),
            FirstTask | SecondTask | Milestone if !self.done(app) => {
                app.board_layout.select_editor(Column::Name, true);
                app.scroll_to = true;
                return;
            }
            AssignFirst => {
                // Task Usage initially expands only the selected task.
                if let Some(task) = app.session.plan().tasks.first() {
                    app.select(task.id, true);
                }
                return;
            }
            Estimate => {
                if let Some(item) = app.session.plan().backlog.items().first() {
                    app.backlog_view.reveal_remaining(item.id);
                }
                return;
            }
            SelectCard => {
                // Enter on the first card. Committing a Gantt duration can
                // leave the second row selected before the learner gets here.
                if let Some(task) = app.session.plan().tasks.first() {
                    app.select(task.id, false);
                    app.network.focus_selection();
                }
                return;
            }
            Link => (1, Column::Predecessors),
            Connect => (2, Column::Predecessors),
            Delay => (0, Column::Duration),
            _ => return,
        };
        if let Some(task) = app.session.plan().tasks.get(row) {
            app.select(task.id, true);
            let index = crate::board::grid_column(&app.board_layout.view, column);
            app.board_layout.view.columns[index] = true;
            app.board_layout.select_editor(column, false);
        }
    }

    pub(super) fn apply(self, app: &mut App) {
        if !self.ready(app) || self.done(app) || app.error.is_some() {
            return;
        }
        let plan = app.session.plan();
        let tasks = &plan.tasks;
        let command = match self {
            FirstTask | SecondTask | Milestone => {
                if self == Milestone && tasks.len() >= 3 {
                    edit_cell(app, 2, Column::Duration, "0d");
                    return;
                }
                let (name, duration) = match self {
                    FirstTask => ("Prepare kit", WorkDuration::DAY),
                    SecondTask => ("Check kit", WorkDuration::DAY),
                    _ => ("Kit ready", WorkDuration::ZERO),
                };
                Command::Add {
                    after: None,
                    name: name.into(),
                    duration,
                    predecessors: Vec::new(),
                }
            }
            EntryColumns => {
                if let Some(entry) = crate::board::column_presets(plan).get("Entry") {
                    crate::board::apply_column_preset(&mut app.board_layout.view, entry.clone());
                    app.board_layout.refresh_view();
                }
                return;
            }
            Link | Connect => {
                let row = if self == Link { 1 } else { 2 };
                let predecessor = tasks[row - 1].id.to_string();
                edit_cell(app, row, Column::Predecessors, &predecessor);
                return;
            }
            Baseline => {
                if app.command(Command::CaptureBaseline(chrono::Local::now().date_naive())) {
                    app.baseline_slot = 0;
                    app.tracking = true;
                }
                return;
            }
            Delay => {
                edit_cell(app, 0, Column::Duration, "2d");
                return;
            }
            SelectCard => {
                app.select(tasks[1].id, true);
                app.network.focus_selection();
                return;
            }
            Labels => {
                app.network.show_dependency_labels();
                return;
            }
            Idea => Command::Backlog(backlog::Edit::Add {
                details: backlog::Details {
                    title: "Write packing notes".into(),
                    ..Default::default()
                },
                block: None,
            }),
            Estimate | Started => {
                let item = &plan.backlog.items()[0];
                let mut details = item.details.clone();
                if self == Estimate {
                    details.remaining = Some(WorkDuration::from_minutes(120));
                } else {
                    details.status = backlog::Status::InProgress;
                }
                Command::Backlog(backlog::Edit::Update {
                    id: item.id,
                    details,
                })
            }
            MilestoneTimeline => {
                let ids = plan.timeline_pick(app.session.schedule(), TimelinePick::Milestones);
                app.fill_timeline(None, ids, "Milestones");
                return;
            }
            TimelineTasks => {
                let bar = plan
                    .timeline
                    .iter()
                    .position(|bar| bar.entries.contains_key(&tasks[2].id));
                app.fill_timeline(bar, vec![tasks[0].id, tasks[1].id], "");
                return;
            }
            Week => {
                app.calendar_view.week = true;
                return;
            }
            Durations => {
                let mut style = plan.calendar_style;
                style.show_duration = true;
                Command::SetCalendarStyle(style)
            }
            Worker => {
                Command::SaveResource(Resource::new(ResourceId(0), "Alex", ResourceKind::Work))
            }
            AssignFirst | AssignSecond => {
                let id = tasks[usize::from(self == AssignSecond)].id;
                let mut settings = plan.assignment_settings(id);
                settings.assignments.insert(
                    worker(plan).unwrap(),
                    AssignmentAmount::WorkUnits(FULL_UNITS),
                );
                Command::SetTaskResources { id, settings }
            }
            WeeklyWork => {
                app.resource_view.metric = crate::resources::UsageMetric::Work;
                app.usage_range.scale = usage_range::Scale::Weeks;
                return;
            }
            WorkGraph => {
                app.resource_view.graph.period = jacaplan_core::ResourcePeriod::Day;
                app.resource_view.graph.metric = resource_graph::Metric::Work;
                return;
            }
            Purchase => Command::Procurement(procurement::Edit::Add {
                after: None,
                details: procurement::Details {
                    name: "Packing box".into(),
                    part_number: String::new(),
                    supplier: String::new(),
                    quantity: 1,
                    price_cents: 0,
                    price_estimated: false,
                    planned_date: None,
                    ordered_date: None,
                    received_date: None,
                    lead_time: WorkDuration::ZERO.into(),
                    predecessors: Default::default(),
                    required_by: Default::default(),
                },
            }),
            Price | Supply => {
                let item = &plan.procurement.items()[0];
                let mut details = item.details.clone();
                if self == Price {
                    details.quantity = 2;
                    details.price_cents = 1200;
                } else {
                    details.lead_time = WorkDuration::DAY.into();
                    details.required_by.insert(tasks[0].id);
                }
                Command::Procurement(procurement::Edit::Update {
                    id: item.id,
                    details,
                })
            }
            Report => Command::SaveReport {
                index: None,
                report: ReportTemplate::Overview.create("Kit delivery".into()),
            },
            Preview => {
                app.report_designer.preview = true;
                app.report_designer.cancel_gesture();
                return;
            }
            Explore(_) => return,
        };
        app.command(command);
    }
}

fn edit_cell(app: &mut App, row: usize, column: Column, value: &str) {
    let id = app.session.plan().tasks[row].id;
    if app.start_edit(id, column) {
        app.edit.as_mut().unwrap().text = value.into();
        app.finish_edit();
    }
}
