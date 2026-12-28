#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]
// Desktop-specific methods on the shared editor and view types have no callers on web.
#![cfg_attr(target_arch = "wasm32", allow(dead_code))]

mod about;
mod access_history;
mod accessibility;
mod backlog_view;
mod bar_format_dialog;
mod baseline_dialog;
mod baseline_usage;
mod board;
mod calendar_view;
mod categories_dialog;
mod colour_dialog;
mod comments;
#[cfg(not(target_arch = "wasm32"))]
mod crash_report;
mod custom_fields_dialog;
#[cfg(test)]
mod desktop_fixture;
mod dialogs;
mod earned_value_dialog;
#[cfg(not(target_arch = "wasm32"))]
mod external_links;
mod facility_dialog;
mod field_indicators;
mod gantt_fields;
#[cfg(not(target_arch = "wasm32"))]
mod gantt_print;
mod gantt_text;
mod gantt_usage_pane;
mod interim_dialog;
#[cfg(not(target_arch = "wasm32"))]
mod live_desktop;
#[cfg(not(target_arch = "wasm32"))]
mod local_data;
mod locale;
#[cfg(target_os = "macos")]
mod macos_quit;
mod markdown;
#[cfg(not(target_arch = "wasm32"))]
mod master_view;
mod menu;
mod mode_glyph;
mod move_project;
mod network;
#[cfg(not(target_arch = "wasm32"))]
mod plan_comparison;
mod planning;
mod popup;
mod procurement_view;
mod progress_update;
#[cfg(not(target_arch = "wasm32"))]
mod project_templates;
#[cfg(not(target_arch = "wasm32"))]
mod recovery;
mod recurrence_dialog;
mod replace_resource;
mod report_designer;
#[cfg(not(target_arch = "wasm32"))]
mod report_dialog;
mod resource_cells;
mod resource_graph;
mod resources;
mod schedule_risk_dialog;
#[cfg(not(target_arch = "wasm32"))]
mod server_client;
#[cfg(not(target_arch = "wasm32"))]
mod server_history;
#[cfg(not(target_arch = "wasm32"))]
mod server_login;
#[cfg(not(target_arch = "wasm32"))]
mod shared_projects;
mod sheet_view;
#[cfg(target_os = "linux")]
mod shutdown;
#[cfg(not(target_arch = "wasm32"))]
mod spreadsheet_exchange;
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos", test))]
mod system_print;
mod table;
mod table_keys;
mod task_usage;
mod team_planner;
mod theme;
mod timeline;
#[cfg(not(target_arch = "wasm32"))]
mod timesheet_dialog;
mod titlebar;
#[cfg(not(target_arch = "wasm32"))]
mod updates;
mod usage_range;
mod walkthrough;
#[cfg(target_os = "linux")]
mod wayland_focus;
mod wbs_dialog;
mod workspace;

#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_arch = "wasm32")]
use web::server_client;

#[cfg(target_arch = "wasm32")]
fn main() {
    // The host page starts eframe after the canvas is mounted.
}

use chrono::{Local, NaiveDate, NaiveDateTime};
use eframe::egui::{self, Context, Key, KeyboardShortcut, Modifiers, RichText};
use jacaplan::menu_layout;
#[cfg(not(target_arch = "wasm32"))]
use jacaplan_core::server_api::EditorSnapshot;
use jacaplan_core::server_api::{
    PresenceActivity, PresenceMode, PresenceTarget, PresenceTaskColumn, ProjectAccess,
};
use jacaplan_core::{
    Baseline, Command, Dependency, InterimDates, MAX_BASELINE_SLOT, ManualSchedule, Plan,
    PlanError, Schedule, Session, Task, TaskDuration, TaskId, Timing, WorkDuration, baseline_name,
    interim_name,
};
#[cfg(not(target_arch = "wasm32"))]
use jacaplan_formats::{NATIVE_EXTENSION, open_native_session_snapshot};
use jacaplan_formats::{NativeSnapshot, mspdi};
use jacaplan_mcp::desktop::View as ScheduleView;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use theme::Palette;
#[cfg(test)]
use theme::configure;
use workspace::{EditorConnection, Workspace};

const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const ADD_TASK: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Enter);
const TASK_INFORMATION: KeyboardShortcut = KeyboardShortcut::new(Modifiers::ALT, Key::Enter);
const UNDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);
const REDO: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z);

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    let mut arguments = std::env::args_os().skip(1).peekable();
    if arguments
        .peek()
        .is_some_and(|arg| arg == crash_report::WATCH_ARG)
    {
        arguments.next();
        return arguments
            .next()
            .as_deref()
            .map_or(Ok(()), crash_report::watch_session);
    }
    let gui_only = arguments
        .peek()
        .is_some_and(|arg| arg == "--mcp-gui-session");
    let live_session = if gui_only || arguments.peek().is_some_and(|arg| arg == "--mcp-session") {
        arguments.next();
        Some(PathBuf::from(arguments.next().ok_or_else(|| {
            eframe::Error::AppCreation(
                "A live MCP session requires an absolute session file path".into(),
            )
        })?))
    } else {
        None
    };
    let path = arguments.next().map(PathBuf::from);
    // Queue SIGTERM even during window creation, before opening a crash session.
    #[cfg(target_os = "linux")]
    let termination = async_signal::Signals::new([async_signal::Signal::Term])
        .map_err(|error| eframe::Error::AppCreation(error.into()))?;
    let offer_walkthrough = live_session.is_none()
        && local_data::directory().is_some_and(|dir| local_data::first_launch(&dir));
    let crash_dir = crash_report::directory();
    let crash_session = crash_dir
        .as_deref()
        .and_then(|dir| crash_report::CrashSession::start(dir).ok());
    if let Some(session) = &crash_session {
        session.install_panic_hook();
        let _ = session.spawn_reporter();
    }
    let options = jacaplan::windowing::native_options(titlebar::viewport().with_app_id("jacaplan"));
    #[cfg(target_os = "macos")]
    macos_quit::prepare_documents(path.is_none() && live_session.is_none());
    let result = eframe::run_native(
        "JacaPlan",
        options,
        Box::new(move |cc| {
            #[cfg(target_os = "macos")]
            macos_quit::install(&cc.egui_ctx).map_err(anyhow::Error::into_boxed_dyn_error)?;
            #[cfg(windows)]
            titlebar::install(cc);
            accessibility::install(&cc.egui_ctx);
            let theme_file = recovery::local_data_dir().map(|dir| dir.join("theme"));
            let saved_theme = theme_file
                .as_deref()
                .map(theme::choice::load)
                .unwrap_or_default();
            theme::apply(&cc.egui_ctx, saved_theme);
            let mut app = App::new();
            app.offer_walkthrough = offer_walkthrough;
            app.updates = updates::Updates::local();
            #[cfg(target_os = "linux")]
            {
                app.shutdown = shutdown::Shutdown::watch(termination, &cc.egui_ctx)?;
                app.popup_clipboard = jacaplan::popup_clipboard::install(cc);
                app.wayland_focus = wayland_focus::PopupFocus::new(cc);
            }
            app.theme_file = theme_file;
            if let Some(directory) = local_data::directory() {
                app.visits_dir = Some(directory.join("visits"));
                table::columns::load(&cc.egui_ctx, directory.join("table-columns.json"));
                let preferences =
                    board::GanttPreferences::load(directory.join("gantt-layout.json"));
                preferences.apply(&mut app.board_layout, app.session.plan());
                app.gantt_preferences = Some(preferences);
                app.procurement_view
                    .load_columns(directory.join("procurement-columns.json"));
            }
            #[cfg(target_os = "linux")]
            {
                app.desktop_theme = Some(theme::linux::watch(&cc.egui_ctx));
            }
            #[cfg(target_os = "macos")]
            let path = path.or_else(macos_quit::launch_document);
            if let Some(path) = path {
                app.open(path);
            }
            app.crash_report = crash_dir
                .as_deref()
                .and_then(crash_report::CrashReport::newest);
            app.recovery = recovery::Recovery::local();
            if shared_projects::ENABLED {
                app.shared_projects.enable_server_history();
            }
            app.offer_recovery(false);
            if let Some(path) = live_session {
                app.live_desktop = Some(
                    live_desktop::Bridge::start(&path, &cc.egui_ctx, gui_only)
                        .map_err(|error| error.into_boxed_dyn_error())?,
                );
            }
            Ok(Box::new(app))
        }),
    );
    if let Some(session) = crash_session {
        let _ = session.remove();
    }
    result
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Column {
    Name,
    Duration,
    Start,
    Finish,
    Predecessors,
    Progress,
    Resources,
    Field(jacaplan_core::GanttField),
    Custom(jacaplan_core::CustomFieldId),
}

struct EditCell {
    id: TaskId,
    column: Column,
    original: String,
    text: String,
    focus: Option<table::EditFocus>,
    inspect_until: Option<f64>,
    typed_replacement: bool,
}

impl EditCell {
    fn conflicts_with(&self, current: Option<&str>) -> bool {
        self.changed()
            && current.is_none_or(|current| current != self.original && current != self.text)
    }

    fn changed(&self) -> bool {
        self.text != self.original || self.typed_replacement
    }
}

struct NewTaskRow {
    gap: Option<table::TaskGap>,
    name: String,
    duration: String,
    predecessors: String,
    focus: Option<(Column, table::EditFocus)>,
}

impl NewTaskRow {
    fn text(&mut self, column: Column) -> &mut String {
        match column {
            Column::Name => &mut self.name,
            Column::Duration => &mut self.duration,
            Column::Predecessors => &mut self.predecessors,
            _ => unreachable!("new task input has only three fields"),
        }
    }

    fn dirty(&self) -> bool {
        [&self.name, &self.duration, &self.predecessors]
            .into_iter()
            .any(|text| !text.trim().is_empty())
    }

    fn command(&self, session: &Session) -> Result<Command, (Column, String)> {
        let units = session.plan().work_time_units;
        let name = self.name.trim();
        if name.is_empty() {
            return Err((Column::Name, "Enter a task name.".into()));
        }
        let duration = if self.duration.trim().is_empty() {
            WorkDuration::from_minutes(u64::from(units.minutes_per_day)).into()
        } else {
            parse_task_duration(&self.duration, units).map_err(|error| (Column::Duration, error))?
        };
        let (predecessors, purchase) =
            parse_gantt_predecessors(session, session.next_task_id(), &self.predecessors)
                .map_err(|error| (Column::Predecessors, error))?;
        let add = match self.gap {
            Some(gap) => Command::InsertLinked {
                anchor: gap.anchor,
                after: gap.after,
                name: name.into(),
                duration,
                predecessors,
            },
            None => Command::AddLinked {
                after: None,
                name: name.into(),
                duration,
                predecessors,
            },
        };
        Ok(match purchase {
            Some(link) => Command::Batch(vec![add, link]),
            None => add,
        })
    }
}

#[derive(Clone, Copy)]
enum Switch {
    New,
    Open,
    #[cfg(target_arch = "wasm32")]
    OpenBrowserPlan,
    OpenLinked,
    Import,
    ImportMpp,
    OpenPreparedPlan,
    Recover,
    Close,
}

struct ProjectImport {
    path: PathBuf,
    session: Session,
    omissions: std::collections::BTreeSet<String>,
}

struct ProjectExport {
    options: mspdi::ExportOptions,
    review: Result<mspdi::Review<String>, String>,
}

impl ProjectExport {
    fn new(plan: &Plan, options: mspdi::ExportOptions) -> Self {
        Self {
            options,
            review: mspdi::review_export_with_options(plan, options)
                .map_err(|error| format!("{error:#}")),
        }
    }

    fn procurement_options(&mut self, ui: &mut egui::Ui, plan: &Plan) {
        let history_only = plan.procurement.is_empty();
        if history_only
            && !plan
                .baselines()
                .any(|(_, saved)| saved.procurement.is_some())
        {
            return;
        }
        let label = if history_only {
            "Export procurement history"
        } else {
            "Export procurement items as tasks"
        };
        let mut options = self.options;
        if ui
            .checkbox(&mut options.procurement_as_tasks, label)
            .changed()
        {
            *self = Self::new(plan, options);
        }
        ui.label(if history_only {
            "All purchases have been removed. Exporting their history keeps saved costs in project baselines without adding tasks."
        } else if options.procurement_as_tasks {
            "Microsoft Project will receive linked purchase tasks with lead times, fixed costs and any saved baseline costs and dates."
        } else {
            "JacaPlan will recalculate task dates without purchase links and omit purchase costs from the exported baselines."
        });
    }
}

impl ProjectImport {
    fn new(path: PathBuf, review: mspdi::Review<Session>) -> Self {
        Self {
            path,
            session: review.value,
            omissions: review.omissions,
        }
    }
}

fn project_xml_omissions(
    ui: &mut egui::Ui,
    title: &str,
    omissions: &std::collections::BTreeSet<String>,
) {
    ui.separator();
    ui.label(title);
    egui::ScrollArea::vertical()
        .max_height(160.0)
        .show(ui, |ui| {
            for omission in omissions {
                ui.label(omission);
            }
        });
}

struct App {
    #[cfg(target_arch = "wasm32")]
    files: web::Files,
    help: Option<about::About>,
    walkthrough: Option<Box<walkthrough::Walkthrough>>,
    offer_walkthrough: bool,
    #[cfg(not(target_arch = "wasm32"))]
    updates: updates::Updates,
    #[cfg(not(target_arch = "wasm32"))]
    live_desktop: Option<live_desktop::Bridge>,
    window_title: String,
    #[cfg(not(target_arch = "wasm32"))]
    shared_projects: shared_projects::Window,
    workspace: Option<Workspace>,
    shared_export: Option<std::sync::mpsc::Receiver<Result<(), String>>>,
    session: Session,
    saved: Plan,
    saved_revision: Option<String>,
    path: Option<PathBuf>,
    selected: Option<TaskId>,
    edit: Option<EditCell>,
    new_task_row: Option<NewTaskRow>,
    error: Option<String>,
    finish_forecast: Option<dialogs::FinishForecastDraft>,
    #[cfg(not(target_arch = "wasm32"))]
    timesheet: Option<timesheet_dialog::TimesheetDraft>,
    schedule_risk: Option<schedule_risk_dialog::Panel>,
    status: Option<String>,
    settings: Option<dialogs::Settings>,
    custom_fields: Option<custom_fields_dialog::FieldDraft>,
    column_presets: Option<board::ColumnPresetDraft>,
    categories: Option<categories_dialog::CategoryDraft>,
    colour: Option<colour_dialog::ColourDraft>,
    bar_format: Option<bar_format_dialog::FormatDraft>,
    task_draft: Option<dialogs::TaskDraft>,
    task_information: Option<dialogs::TaskInformation>,
    comment: Option<comments::CommentDraft>,
    task_splits: Option<dialogs::SplitDraft>,
    recurring_task: Option<recurrence_dialog::RecurrenceDraft>,
    pending: Option<Switch>,
    #[cfg(not(target_arch = "wasm32"))]
    master: Option<master_view::MasterEditor>,
    #[cfg(not(target_arch = "wasm32"))]
    master_visible: bool,
    #[cfg(not(target_arch = "wasm32"))]
    shared_master: Option<master_view::hosted::HostedMaster>,
    shared_master_parent: Option<EditorConnection>,
    linked_source: Option<(PathBuf, Option<TaskId>)>,
    close_allowed: bool,
    app_quit_close: bool,
    deletion: Option<dialogs::TaskDeletion>,
    scroll_to: bool,
    timeline_offset: f32,
    scale: f32,
    board_layout: board::BoardLayout,
    gantt_preferences: Option<board::GanttPreferences>,
    tracking: bool,
    baseline_slot: u8,
    baseline_overlays: Option<BTreeSet<u8>>,
    baseline_comparison: Option<BTreeSet<u8>>,
    baseline_tasks: Option<baseline_dialog::BaselineDraft>,
    interim_overlay: Option<u8>,
    interim_dialog: Option<interim_dialog::InterimDraft>,
    #[cfg(not(target_arch = "wasm32"))]
    recovery: Option<recovery::Recovery>,
    #[cfg(not(target_arch = "wasm32"))]
    crash_report: Option<crash_report::CrashReport>,
    xml_import: Option<ProjectImport>,
    xml_export_review: Option<ProjectExport>,
    progress_update: Option<progress_update::ProgressUpdate>,
    move_project: Option<move_project::Draft>,
    sheet_date_prompt: Option<sheet_view::DatePrompt>,
    #[cfg(not(target_arch = "wasm32"))]
    gantt_print: Option<gantt_print::Draft>,
    #[cfg(target_os = "macos")]
    gantt_system_print: Option<system_print::macos::PrintDialog>,
    resource_replacement: Option<replace_resource::Draft>,
    #[cfg(not(target_arch = "wasm32"))]
    spreadsheet_exchange: Option<spreadsheet_exchange::SpreadsheetExchange>,
    prepared_plan: Option<Session>,
    wbs_dialog: Option<wbs_dialog::WbsDraft>,
    #[cfg(not(target_arch = "wasm32"))]
    template_dialog: Option<project_templates::TemplateDialog>,
    #[cfg(not(target_arch = "wasm32"))]
    plan_comparison: Option<plan_comparison::PlanComparison>,
    visits_dir: Option<PathBuf>,
    earlier_visits: Vec<access_history::Visit>,
    visit_summary: Option<access_history::VisitSummary>,
    #[cfg(not(target_arch = "wasm32"))]
    external_link_review: Option<external_links::Review>,
    theme_file: Option<PathBuf>,
    recovery_source: Option<PathBuf>,
    recovered: bool,
    view: ScheduleView,
    network: network::Network,
    backlog_view: backlog_view::BacklogView,
    procurement_view: procurement_view::ProcurementView,
    timeline_view: timeline::TimelineView,
    calendar_view: calendar_view::CalendarView,
    resource_view: resources::ResourceView,
    task_usage: task_usage::TaskUsage,
    usage_range: usage_range::UsageRange,
    gantt_usage: gantt_usage_pane::UsagePane,
    team_planner: team_planner::TeamPlanner,
    #[cfg(not(target_arch = "wasm32"))]
    report: Option<report_dialog::ReportDraft>,
    report_designer: report_designer::ReportDesigner,
    earned_value: Option<earned_value_dialog::EarnedValueDraft>,
    #[cfg(target_os = "linux")]
    desktop_theme: Option<std::sync::mpsc::Receiver<egui::Theme>>,
    #[cfg(target_os = "linux")]
    popup_clipboard: Option<jacaplan::popup_clipboard::PopupClipboard>,
    #[cfg(target_os = "linux")]
    wayland_focus: Option<wayland_focus::PopupFocus>,
    #[cfg(target_os = "linux")]
    shutdown: shutdown::Shutdown,
}

fn task_name(plan: &Plan, id: TaskId) -> String {
    plan.index(id).map_or_else(
        || format!("Task #{id}"),
        |index| plan.tasks[index].name.clone(),
    )
}

fn untitled_plan() -> Plan {
    Plan::new("Untitled plan", Local::now().date_naive())
}

impl App {
    fn new() -> Self {
        let session = Session::new(untitled_plan()).expect("blank plan is valid");
        Self::from_session(session)
    }

    fn from_session(session: Session) -> Self {
        Self {
            #[cfg(target_arch = "wasm32")]
            files: Default::default(),
            help: None,
            walkthrough: None,
            offer_walkthrough: false,
            #[cfg(not(target_arch = "wasm32"))]
            updates: updates::Updates::default(),
            #[cfg(not(target_arch = "wasm32"))]
            live_desktop: None,
            window_title: String::new(),
            #[cfg(not(target_arch = "wasm32"))]
            shared_projects: shared_projects::Window::default(),
            workspace: None,
            shared_export: None,
            saved: session.plan().clone(),
            session,
            saved_revision: None,
            path: None,
            selected: None,
            edit: None,
            new_task_row: None,
            error: None,
            finish_forecast: None,
            #[cfg(not(target_arch = "wasm32"))]
            timesheet: None,
            schedule_risk: None,
            status: None,
            settings: None,
            custom_fields: None,
            column_presets: None,
            categories: None,
            colour: None,
            bar_format: None,
            task_draft: None,
            task_information: None,
            comment: None,
            task_splits: None,
            recurring_task: None,
            pending: None,
            #[cfg(not(target_arch = "wasm32"))]
            master: None,
            #[cfg(not(target_arch = "wasm32"))]
            master_visible: false,
            #[cfg(not(target_arch = "wasm32"))]
            shared_master: None,
            shared_master_parent: None,
            linked_source: None,
            close_allowed: false,
            app_quit_close: false,
            deletion: None,
            scroll_to: false,
            timeline_offset: 0.0,
            scale: 38.0,
            board_layout: board::BoardLayout::default(),
            gantt_preferences: None,
            tracking: false,
            baseline_slot: 0,
            baseline_overlays: None,
            baseline_comparison: None,
            baseline_tasks: None,
            interim_overlay: None,
            interim_dialog: None,
            #[cfg(not(target_arch = "wasm32"))]
            recovery: None,
            #[cfg(not(target_arch = "wasm32"))]
            crash_report: None,
            xml_import: None,
            xml_export_review: None,
            progress_update: None,
            move_project: None,
            sheet_date_prompt: None,
            #[cfg(not(target_arch = "wasm32"))]
            gantt_print: None,
            #[cfg(target_os = "macos")]
            gantt_system_print: None,
            resource_replacement: None,
            #[cfg(not(target_arch = "wasm32"))]
            spreadsheet_exchange: None,
            prepared_plan: None,
            wbs_dialog: None,
            #[cfg(not(target_arch = "wasm32"))]
            template_dialog: None,
            #[cfg(not(target_arch = "wasm32"))]
            plan_comparison: None,
            visits_dir: None,
            earlier_visits: Vec::new(),
            visit_summary: None,
            #[cfg(not(target_arch = "wasm32"))]
            external_link_review: None,
            theme_file: None,
            recovery_source: None,
            recovered: false,
            view: ScheduleView::Gantt,
            network: network::Network::default(),
            backlog_view: backlog_view::BacklogView::default(),
            procurement_view: Default::default(),
            timeline_view: timeline::TimelineView::default(),
            calendar_view: calendar_view::CalendarView::default(),
            resource_view: resources::ResourceView::default(),
            task_usage: task_usage::TaskUsage::default(),
            usage_range: usage_range::UsageRange::default(),
            gantt_usage: gantt_usage_pane::UsagePane::default(),
            team_planner: team_planner::TeamPlanner::default(),
            #[cfg(not(target_arch = "wasm32"))]
            report: None,
            report_designer: report_designer::ReportDesigner::default(),
            earned_value: None,
            #[cfg(target_os = "linux")]
            desktop_theme: None,
            #[cfg(target_os = "linux")]
            popup_clipboard: None,
            #[cfg(target_os = "linux")]
            wayland_focus: None,
            #[cfg(target_os = "linux")]
            shutdown: shutdown::Shutdown::default(),
        }
    }

    fn dirty(&self) -> bool {
        self.recovered
            || self.session.plan() != &self.saved
            || self.resource_view.table.dirty()
            || self.procurement_view.dirty()
            || self.backlog_view.dirty()
            || self.new_task_row.as_ref().is_some_and(NewTaskRow::dirty)
            || self
                .task_information
                .as_ref()
                .is_some_and(dialogs::TaskInformation::dirty)
            || self.edit.as_ref().is_some_and(EditCell::changed)
    }

    fn command(&mut self, command: Command) -> bool {
        if let Some(workspace) = &self.workspace {
            if matches!(command, Command::Github(_)) && !workspace.supports_github_refresh() {
                self.status =
                    Some("This project server does not save external work observations.".into());
                return false;
            }
            if workspace::requires_schedule_risk(&command) && !workspace.supports_schedule_risk() {
                self.status = Some(
                    "This project server does not save schedule risk inputs and results.".into(),
                );
                return false;
            }
            if workspace::requires_procurement(&command) && !workspace.supports_procurement() {
                self.status = Some("This project server does not save procurement items.".into());
                return false;
            }
            if matches!(command, Command::BuildCosts(_)) && !workspace.supports_build_costs() {
                self.status =
                    Some("This project server does not save prototype cost decisions.".into());
                return false;
            }
            if matches!(
                command,
                Command::Engineering(jacaplan_core::engineering::Edit::Manufacturing(_))
            ) && !workspace.supports_manufacturing_handover()
            {
                self.status =
                    Some("This project server does not save manufacturing handover.".into());
                return false;
            }
        }
        if !self.supports_project_details() && workspace::requires_shared_project_details(&command)
        {
            self.status = Some("This project server does not save these project details.".into());
            return false;
        }
        if self
            .workspace
            .as_ref()
            .is_some_and(|workspace| !workspace::can_execute(workspace.access(), &command))
        {
            self.status =
                Some("This edit is unavailable with your current shared project access.".into());
            return false;
        }
        if self.finish_forecast.is_some() {
            return false;
        }
        let history = matches!(command, Command::Undo | Command::Redo);
        // Outdenting moves a block past any unselected siblings. Keep both
        // corners attached to their tasks, including on undo and redo.
        let anchor = if self.view == ScheduleView::Gantt
            && (history
                || matches!(&command, Command::Outdent(_))
                || matches!(&command, Command::Batch(edits) if matches!(edits.first(), Some(Command::Outdent(_)))))
        {
            self.gantt_anchor_task()
        } else {
            None
        };
        let retry = command
            .may_need_finish_confirmation()
            .then(|| command.clone());
        match self.session.execute(command) {
            Ok(added) => {
                self.refresh_after_command(history, added);
                if let Some(id) = anchor {
                    self.restore_gantt_anchor(id);
                }
                true
            }
            Err(PlanError::FinishWithRemainingForecast {
                task,
                duration,
                assignments,
            }) if let Some(command) = retry => {
                self.finish_forecast = Some(dialogs::FinishForecastDraft::new(
                    command,
                    task,
                    duration,
                    assignments,
                ));
                false
            }
            Err(error) => {
                self.error = Some(error.to_string());
                false
            }
        }
    }

    fn refresh_after_command(&mut self, history: bool, added: Option<TaskId>) {
        if history {
            self.report_designer.reset_selection();
        }
        self.status = None;
        self.network.invalidate();
        self.prune_gantt_columns();
        if let Some(id) = added {
            self.select(id, true);
        }
        if self
            .selected
            .is_some_and(|id| self.session.plan().index(id).is_none())
        {
            self.selected = self.session.plan().tasks.first().map(|task| task.id);
        }
    }

    fn prune_gantt_columns(&mut self) {
        let columns = &mut self.board_layout.view.custom_columns;
        let count = columns.len();
        columns.retain(|column| {
            self.session
                .plan()
                .custom_fields
                .contains_key(&column.field)
        });
        if count != columns.len() {
            self.board_layout.refresh_view();
        }
    }

    fn select(&mut self, id: TaskId, scroll: bool) {
        if self.selected != Some(id) {
            self.network.clear_card_selection();
        }
        self.selected = Some(id);
        self.board_layout.select_task();
        self.scroll_to = scroll;
    }

    fn open_task_information(&mut self, id: TaskId, ctx: &Context) {
        if let Some(information) = self
            .task_information
            .as_mut()
            .filter(|information| information.id == id || information.dirty())
        {
            information.focus_window();
            ctx.request_repaint();
            return;
        }
        let Some(index) = self.session.plan().index(id) else {
            return;
        };
        if self.finish_edit() {
            self.select(id, false);
            let plan = self.session.plan();
            self.task_information = Some(dialogs::TaskInformation::new(
                plan,
                &plan.tasks[index],
                &self.session.schedule().rows[index],
                plan.is_summary(index),
                ctx.memory(|memory| memory.focused()),
            ));
            ctx.request_repaint();
        }
    }

    fn cell_text(&self, id: TaskId, column: Column) -> String {
        let plan = self.session.plan();
        let index = plan.index(id).expect("existing cell");
        let schedule = self.session.schedule();
        match column {
            Column::Custom(field) => schedule
                .custom_value(plan, field, id.0)
                .map_or_else(String::new, ToString::to_string),
            Column::Field(field) => {
                gantt_fields::text(&self.session, index, field, true, self.baseline_slot)
            }
            Column::Predecessors => gantt_predecessor_text(&self.session, &plan.tasks[index]),
            _ => task_cell_text(plan, &plan.tasks[index], &schedule.rows[index], column),
        }
    }

    fn gantt_cell_editable(&self, index: usize, column: Column) -> bool {
        task_cell_editable(self.session.plan(), index, column)
            && workspace::can_edit_column(self.project_access(), column)
            && (!gantt_fields::risk_input(column)
                || (self.supports_schedule_risk()
                    && jacaplan_core::schedule_risk::task_profile_eligible(
                        &self.session.schedule().rows[index],
                    )))
    }

    fn start_edit(&mut self, id: TaskId, column: Column) -> bool {
        let plan = self.session.plan();
        let Some(index) = plan.index(id) else {
            return false;
        };
        if !self.gantt_cell_editable(index, column) {
            return false;
        }
        if (self.edit.is_some() || self.new_task_row.is_some()) && !self.finish_edit() {
            return false;
        }
        self.selected = Some(id);
        self.scroll_to = true;
        let view = &mut self.board_layout.view;
        match column {
            Column::Custom(field) => {
                if !view
                    .custom_columns
                    .iter()
                    .any(|column| column.field == field)
                {
                    view.custom_columns
                        .push(jacaplan_core::CustomColumn::new(field));
                }
            }
            Column::Field(field) => {
                if !view.task_columns.iter().any(|column| column.field == field) {
                    view.task_columns.push(gantt_fields::column(field));
                }
            }
            _ => view.columns[board::grid_column(view, column)] = true,
        }
        self.board_layout.select_editor(column, false);
        let original = self.cell_text(id, column);
        self.edit = Some(EditCell {
            id,
            column,
            text: original.clone(),
            original,
            focus: Some(table::EditFocus::SelectAll),
            inspect_until: None,
            typed_replacement: false,
        });
        true
    }

    fn start_new_task_row(&mut self, column: Column) {
        if self.view_editable(ScheduleView::Gantt)
            && self.new_task_row.is_none()
            && self.finish_edit()
        {
            self.board_layout.select_editor(column, true);
            self.new_task_row = Some(NewTaskRow {
                gap: None,
                name: String::new(),
                duration: String::new(),
                predecessors: String::new(),
                focus: Some((column, table::EditFocus::SelectAll)),
            });
            self.scroll_to = true;
        }
    }

    fn finish_new_task_row(&mut self) -> bool {
        let Some(mut draft) = self.new_task_row.take() else {
            return true;
        };
        if !draft.dirty() {
            return true;
        }
        let command = match draft.command(&self.session) {
            Ok(command) => command,
            Err((column, error)) => {
                draft.focus = Some((column, table::EditFocus::SelectAll));
                self.new_task_row = Some(draft);
                self.error = Some(error);
                return false;
            }
        };
        if self.command(command) {
            return true;
        }
        draft.focus = Some((Column::Predecessors, table::EditFocus::SelectAll));
        self.new_task_row = Some(draft);
        false
    }

    fn shared_cell_available(&self, editor: &EditCell) -> bool {
        let plan = self.session.plan();
        plan.index(editor.id).is_some_and(|row| {
            !matches!(editor.column, Column::Custom(id) if !plan.custom_fields.contains_key(&id))
                && self.gantt_cell_editable(row, editor.column)
        })
    }

    fn current_shared_cell(&self, editor: &EditCell) -> Option<String> {
        self.shared_cell_available(editor)
            .then(|| self.cell_text(editor.id, editor.column))
    }

    fn refresh_shared_cell(&mut self) {
        let Some(mut editor) = self.edit.take() else {
            return;
        };
        if editor.text == editor.original {
            let Some(current) = self.current_shared_cell(&editor) else {
                return;
            };
            editor.original = current.clone();
            editor.text = current;
        }
        self.edit = Some(editor);
    }

    fn finish_edit(&mut self) -> bool {
        if !self.finish_backlog_cell()
            || !self.finish_purchase_cell()
            || !self.finish_table_edit()
            || !self.finish_new_task_row()
        {
            return false;
        }
        let Some(editor) = self.edit.take() else {
            return true;
        };
        if self.workspace.is_some() {
            if !editor.changed() {
                return true;
            }
            if editor.conflicts_with(self.current_shared_cell(&editor).as_deref()) {
                self.edit = Some(editor);
                return false;
            }
        }
        let Some(index) = self.session.plan().index(editor.id) else {
            return true;
        };
        let plan = self.session.plan();
        let schedule = self.session.schedule();
        let current = self.cell_text(editor.id, editor.column);
        let command = match editor.column {
            Column::Start | Column::Finish
                if editor.typed_replacement
                    && plan.manual_schedule(editor.id).is_none()
                    && editor.text.trim() == current =>
            {
                let finish = editor.column == Column::Finish;
                let timing = &schedule.rows[index];
                let time = if finish {
                    timing.finish.time
                } else {
                    timing.start.time
                };
                locale::DateInput::near(plan, &schedule.rows, index)
                    .gantt(&editor.text, time)
                    .map(|at| {
                        Some(Command::SetGanttDate {
                            id: editor.id,
                            finish,
                            at,
                        })
                    })
            }
            Column::Resources | Column::Field(_) if editor.text.trim() == current => Ok(None),
            Column::Resources | Column::Field(_) => {
                let mut changes = gantt_fields::TaskEdits::new(plan, schedule, index);
                let result = match editor.column {
                    Column::Resources => changes.resources(editor.text.trim()),
                    Column::Field(field) => changes.edit(field, editor.text.trim()),
                    _ => unreachable!(),
                };
                result.map(|()| Some(Command::Batch(changes.finish())))
            }
            Column::Predecessors if editor.text.trim() == current => Ok(None),
            Column::Predecessors => {
                let task = &plan.tasks[index];
                parse_gantt_predecessors(&self.session, task.id, &editor.text).map(
                    |(predecessors, purchase)| {
                        if plan.dependencies(task).eq(predecessors.iter().copied()) {
                            return purchase;
                        }
                        let edit = Command::EditLinked {
                            id: task.id,
                            name: task.name.clone(),
                            duration: None,
                            predecessors,
                            dates: None,
                        };
                        Some(match purchase {
                            Some(link) => Command::Batch(vec![edit, link]),
                            None => edit,
                        })
                    },
                )
            }
            _ => task_cell_command(
                plan,
                &schedule.rows,
                index,
                editor.column,
                &editor.text,
                &current,
            ),
        };
        let saved = match command {
            Ok(Some(command)) => self.command(command),
            Ok(None) => true,
            Err(error) => {
                self.error = Some(error);
                false
            }
        };
        if !saved {
            self.edit = Some(EditCell {
                focus: Some(table::EditFocus::SelectAll),
                ..editor
            });
        }
        saved
    }

    fn add(&mut self, milestone: bool) {
        if self.view == ScheduleView::Calendar {
            self.add_calendar_task(self.calendar_focus(), milestone);
            return;
        }
        if self.view == ScheduleView::Network {
            self.task_draft = Some(dialogs::TaskDraft::new(self.selected, milestone));
            return;
        }
        if self.finish_edit()
            && self.command(Command::Add {
                after: self.selected,
                name: if milestone {
                    "New milestone".into()
                } else {
                    "New task".into()
                },
                duration: if milestone {
                    WorkDuration::ZERO
                } else {
                    WorkDuration::from_minutes(u64::from(
                        self.session.plan().work_time_units.minutes_per_day,
                    ))
                },
                predecessors: Vec::new(),
            })
            && let Some(id) = self.selected
        {
            self.start_edit(id, Column::Name);
        }
    }

    fn load(&mut self, plan: Plan, source: Option<(PathBuf, String)>) {
        match Session::new(plan) {
            Ok(session) => self.load_session(session, source),
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn load_session(&mut self, session: Session, source: Option<(PathBuf, String)>) {
        if let Some(previous) = self.workspace.take() {
            previous.leave();
        }
        self.shared_master_parent = None;
        self.selected = session.plan().tasks.first().map(|task| task.id);
        self.session = session;
        self.clear_document_drafts();
        self.saved = self.session.plan().clone();
        (self.path, self.saved_revision) = match source {
            Some((path, revision)) => (Some(path), Some(revision)),
            None => (None, None),
        };
        self.recovered = false;
        self.recovery_source = None;
        self.status = None;
        self.timeline_offset = 0.0;
        self.board_layout.reset_view();
        if let Some(preferences) = &self.gantt_preferences {
            preferences.apply(&mut self.board_layout, self.session.plan());
        }
        self.tracking = self.saved.baselines().next().is_some();
        self.baseline_slot = self.saved.baselines().next().map_or(0, |(slot, _)| slot);
        self.baseline_overlays = None;
        self.interim_overlay = None;
        self.scroll_to = true;
        self.network = network::Network::default();
        self.calendar_view = calendar_view::CalendarView::default();
        self.task_usage = task_usage::TaskUsage::default();
        self.usage_range = usage_range::UsageRange::default();
        self.gantt_usage = gantt_usage_pane::UsagePane::default();
        self.team_planner = team_planner::TeamPlanner::default();
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn open(&mut self, path: PathBuf) {
        if jacaplan_formats::master::is_master(&path) {
            self.open_master_file(path);
            return;
        }
        let is_xml = path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("xml"));
        if is_xml {
            self.review_xml_import(path);
            return;
        }
        match open_native_session_snapshot(&path) {
            Ok((session, revision)) => {
                self.load_session(session, Some((path, revision)));
                if let (Some(dir), Some(path)) = (&self.visits_dir, &self.path) {
                    let key = std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
                    self.earlier_visits = access_history::record(
                        dir,
                        key.as_os_str().as_encoded_bytes(),
                        &self.session,
                    );
                }
            }
            Err(error) => self.error = Some(format!("{error:#}")),
        }
    }

    fn switch(&mut self, action: Switch, ctx: &Context, frame: Option<&eframe::Frame>) {
        #[cfg(target_arch = "wasm32")]
        if matches!(action, Switch::Open) {
            self.pick_browser_plan();
            return;
        }
        if let Some(information) = self
            .task_information
            .as_mut()
            .filter(|information| information.dirty())
        {
            information.focus_window();
            self.status =
                Some("Save or cancel the task changes before leaving the project.".into());
            return;
        }
        if self.dirty() {
            self.pending = Some(action);
        } else {
            self.switch_now(action, ctx, frame);
        }
    }

    fn request_app_quit(&mut self, ctx: &Context) {
        if self.close_allowed || self.app_quit_close {
            return;
        }
        // Let an existing decision or editor finish before opening another.
        if self.plan_modal_open() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            return;
        }
        if let Some(information) = self.task_information.as_mut() {
            if information.dirty() {
                information.confirm_quit();
                return;
            }
            self.task_information = None;
        }
        self.app_quit_close = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn switch_now(&mut self, action: Switch, ctx: &Context, frame: Option<&eframe::Frame>) {
        match action {
            Switch::New => self.load(untitled_plan(), None),
            Switch::OpenPreparedPlan => {
                if let Some(session) = self.prepared_plan.take() {
                    self.load_session(session, None);
                    self.status = Some("Opened a new project copy.".into());
                }
            }
            Switch::Recover => self.offer_recovery(true),
            Switch::Open | Switch::Import | Switch::ImportMpp => {
                let dialog = file_dialog(frame);
                let dialog = match action {
                    Switch::Open => dialog.set_title("Open JacaPlan plan").add_filter(
                        "JacaPlan files",
                        &[NATIVE_EXTENSION, jacaplan_formats::master::EXTENSION],
                    ),
                    Switch::ImportMpp => dialog.set_title("Import MPP").add_filter("MPP", &["mpp"]),
                    _ => dialog
                        .set_title("Import Schedule XML")
                        .add_filter("Schedule XML", &["xml"]),
                };
                if let Some(path) = dialog.pick_file() {
                    if matches!(action, Switch::Import) {
                        self.review_xml_import(path);
                    } else if matches!(action, Switch::ImportMpp) {
                        self.xml_import = None;
                        match jacaplan_formats::mpxj_import::review_session_file(&path)
                            .map(|review| ProjectImport::new(path, review))
                        {
                            Ok(review) => self.xml_import = Some(review),
                            Err(error) => self.error = Some(format!("{error:#}")),
                        }
                    } else {
                        self.open(path);
                    }
                }
            }
            Switch::OpenLinked => {
                if let Some((path, task)) = self.linked_source.take() {
                    self.open(path.clone());
                    if let Some(id) = task
                        && self.path.as_ref() == Some(&path)
                        && self.error.is_none()
                    {
                        self.open_task_information(id, ctx);
                    }
                }
            }
            Switch::Close => {
                self.close_allowed = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }

    fn save(&mut self, save_as: bool, frame: Option<&eframe::Frame>) -> bool {
        if let Some(information) = self
            .task_information
            .as_mut()
            .filter(|information| information.dirty())
        {
            information.focus_window();
            self.status = Some("Save or cancel the task changes before saving the project.".into());
            return false;
        }
        if !self.finish_edit() {
            return false;
        }
        if let Some(workspace) = &mut self.workspace {
            if save_as {
                self.status = Some("Use File → Export → Shared project to save a copy.".into());
                return false;
            }
            workspace.error = None;
            return self.session.plan() == &self.saved;
        }
        self.save_local(save_as, frame)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn save_local(&mut self, save_as: bool, frame: Option<&eframe::Frame>) -> bool {
        let path = if save_as { None } else { self.path.clone() }.or_else(|| {
            file_dialog(frame)
                .set_title("Save JacaPlan plan")
                .add_filter("JacaPlan plan", &[NATIVE_EXTENSION])
                .set_file_name(format!("Plan.{NATIVE_EXTENSION}"))
                .save_file()
                .map(|path| with_extension(path, NATIVE_EXTENSION))
        });
        let Some(path) = path else { return false };
        self.save_project_to(path)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn save_project_to(&mut self, path: PathBuf) -> bool {
        let opened = self.path.as_deref().zip(self.saved_revision.as_deref());
        match NativeSnapshot::from_session(&self.session)
            .and_then(|snapshot| snapshot.save_from(&path, opened))
        {
            Ok(revision) => {
                self.saved = self.session.plan().clone();
                self.saved_revision = Some(revision);
                self.recovered = false;
                self.recovery_source = None;
                self.status = None;
                if self.path.as_ref() != Some(&path) {
                    self.earlier_visits.clear();
                }
                self.path = Some(path);
                true
            }
            Err(error) => {
                self.error = Some(format!("{error:#}"));
                false
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn export_shared_project(&mut self, ctx: &Context, frame: Option<&eframe::Frame>) {
        let Some(workspace) = &self.workspace else {
            return;
        };
        let connection = workspace.connection();
        let Some(path) = file_dialog(frame)
            .add_filter("JSON", &["json"])
            .set_file_name("jacaplan-export.json")
            .save_file()
        else {
            return;
        };
        self.shared_export = Some(workspace::start_request(ctx, move || {
            let data = connection
                .server
                .download(&format!("/projects/{}/export", connection.project))?;
            jacaplan_formats::save_shared_export(&path, &data)
                .map_err(|error| format!("Could not write the export file. {error}"))
        }));
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn export(&mut self, frame: Option<&eframe::Frame>) {
        if !self.finish_edit() {
            return;
        }
        if self.workspace.is_some() && !self.project_access().can_export_plan() {
            self.status = Some("Your project permissions do not allow export.".into());
            return;
        }
        let plan = self.session.plan();
        let export = ProjectExport::new(plan, Default::default());
        match &export.review {
            // Keep the opt-out available even if the default conversion fails.
            _ if !plan.procurement.is_empty()
                || plan
                    .baselines()
                    .any(|(_, saved)| saved.procurement.is_some()) =>
            {
                self.xml_export_review = Some(export)
            }
            Ok(review) if review.omissions.is_empty() => {
                self.save_project_xml(frame, &review.value)
            }
            Ok(_) => self.xml_export_review = Some(export),
            Err(error) => self.error = Some(error.clone()),
        }
    }

    fn check_export(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(source) = &self.path {
            jacaplan_formats::check_export(source, path)?;
        }
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn save_project_xml(&mut self, frame: Option<&eframe::Frame>, xml: &str) {
        let Some(path) = file_dialog(frame)
            .set_title("Export Schedule XML")
            .add_filter("Schedule XML", &["xml"])
            .set_file_name("Plan.xml")
            .save_file()
            .map(|path| with_extension(path, "xml"))
        else {
            return;
        };
        self.write_project_xml(&path, xml);
    }

    fn write_project_xml(&mut self, path: &Path, xml: &str) {
        match mspdi::write_reviewed_export(path, xml, self.path.as_deref()) {
            Ok(()) => self.status = Some(format!("Exported {}", path.display())),
            Err(error) => self.error = Some(format!("{error:#}")),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn xml_export_dialog(&mut self, ctx: &Context, frame: Option<&eframe::Frame>) {
        let Some(export) = &mut self.xml_export_review else {
            return;
        };
        let plan = self.session.plan();
        let response =
            egui::Modal::new(egui::Id::new("review-project-xml-export")).show(ctx, |ui| {
                ui.set_max_width(480.0);
                ui.heading("Review Schedule XML export");
                export.procurement_options(ui, plan);
                match &export.review {
                    Ok(review) => project_xml_omissions(
                        ui,
                        "Fields omitted from the exported copy",
                        &review.omissions,
                    ),
                    Err(error) => {
                        egui::ScrollArea::vertical()
                            .max_height(160.0)
                            .show(ui, |ui| {
                                ui.colored_label(ui.visuals().error_fg_color, error);
                            });
                    }
                }
                ui.horizontal(|ui| {
                    (
                        ui.add_enabled(export.review.is_ok(), egui::Button::new("Continue export"))
                            .clicked(),
                        ui.button("Cancel").clicked(),
                    )
                })
                .inner
            });
        let (apply, cancel) = response.inner;
        if apply {
            let Some(ProjectExport {
                review: Ok(review), ..
            }) = self.xml_export_review.take()
            else {
                return;
            };
            self.save_project_xml(frame, &review.value);
        } else if cancel || response.should_close() {
            self.xml_export_review = None;
        }
    }

    fn review_xml_import(&mut self, path: PathBuf) {
        self.xml_import = None;
        match mspdi::review_session_file(&path).map(|review| ProjectImport::new(path, review)) {
            Ok(review) => self.xml_import = Some(review),
            Err(error) => self.error = Some(format!("{error:#}")),
        }
    }

    fn xml_import_dialog(&mut self, ctx: &Context) {
        let Some(ProjectImport {
            path,
            session,
            omissions,
        }) = &self.xml_import
        else {
            return;
        };
        let response = egui::Modal::new(egui::Id::new("review-project-xml")).show(ctx, |ui| {
            ui.heading("Review Schedule XML import");
            ui.label(path.display().to_string());
            let plan = session.plan();
            ui.label(format!(
                "{} · {} tasks · {} resources",
                plan.name,
                plan.tasks.len(),
                plan.resources.pool.len()
            ));
            ui.label("The imported plan opens as a new JacaPlan copy.");
            if !omissions.is_empty() {
                project_xml_omissions(ui, "Fields omitted from the imported copy", omissions);
            }
            ui.horizontal(|ui| {
                let apply = ui.button("Open imported plan").clicked();
                let cancel = ui.button("Cancel").clicked();
                (apply, cancel)
            })
            .inner
        });
        let (apply, cancel) = response.inner;
        if apply {
            let ProjectImport { session, .. } = self.xml_import.take().unwrap();
            self.load_session(session, None);
            self.status =
                Some("Project imported. Save a JacaPlan copy to continue editing.".into());
        } else if cancel || response.should_close() {
            self.xml_import = None;
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn updates_open(&self) -> bool {
        self.updates.is_open()
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn shared_projects_open(&self) -> bool {
        self.shared_projects.is_open()
    }

    fn modal_open(&self) -> bool {
        self.updates_open() || self.task_information.is_some() || self.plan_modal_open()
    }

    fn plan_modal_open(&self) -> bool {
        self.report_designer.has_dialog() || self.non_report_modal_open()
    }

    fn non_report_modal_open(&self) -> bool {
        #[cfg(target_os = "macos")]
        if self.network.print_dialog.is_some() {
            return true;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.timesheet.is_some() {
            return true;
        }
        self.backlog_view.has_dialog()
            || self.timeline_view.has_dialog()
            || self.task_splits.is_some()
            || self.recurring_task.is_some()
            || self.deletion.is_some()
            || self.earned_value.is_some()
            || self.finish_forecast.is_some()
            || self.settings.is_some()
            || self.resource_view.dialog.is_some()
            || self.other_modal_open()
    }

    fn other_modal_open(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if self.gantt_print.is_some()
            || self.external_link_review.is_some()
            || self.report.is_some()
            || self.plan_comparison.is_some()
            || self.spreadsheet_exchange.is_some()
            || self.template_dialog.is_some()
            || self
                .recovery
                .as_ref()
                .is_some_and(recovery::Recovery::showing)
        {
            return true;
        }
        self.help.is_some()
            || self.error.is_some()
            || self.procurement_view.editing()
            || self.xml_import.is_some()
            || self.xml_export_review.is_some()
            || self.move_project.is_some()
            || self.sheet_date_prompt.is_some()
            || self.resource_replacement.is_some()
            || self.progress_update.is_some()
            || self.wbs_dialog.is_some()
            || self.visit_summary.is_some()
            || self.comment.is_some()
            || self.categories.is_some()
            || self.colour.is_some()
            || self.bar_format.is_some()
            || self.pending.is_some()
            || self.custom_fields.is_some()
            || self.column_presets.is_some()
            || self.task_draft.is_some()
            || self.schedule_risk.is_some()
            || self.baseline_tasks.is_some()
            || self.baseline_comparison.is_some()
            || self.interim_dialog.is_some()
            || self
                .resource_view
                .dialog
                .as_ref()
                .is_some_and(resources::ResourceDialog::blocks_shared_refresh)
            || self.calendar_view.has_dialog()
            || self.network.dialog_open()
    }

    fn keyboard(&mut self, ctx: &Context, frame: Option<&eframe::Frame>, practice: bool) {
        if self.updates_open()
            || self.plan_modal_open()
            || ctx.embed_viewports() && self.task_information.is_some()
        {
            return;
        }
        if self.view == ScheduleView::Gantt
            && ctx.input(|input| input.key_pressed(Key::Escape))
            && self.board_layout.cancel_chart_gesture()
        {
            ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
            return;
        }
        if self.view == ScheduleView::Network
            && !egui::Popup::is_any_open(ctx)
            && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.network.deselect_all(ctx);
            self.selected = None;
            return;
        }
        if self.view == ScheduleView::Calendar
            && self.calendar_view.link_mode
            && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.calendar_view.link_mode = false;
            return;
        }
        if self.view == ScheduleView::TeamPlanner
            && ctx.input(|input| input.key_pressed(Key::Escape))
            && self.team_planner.cancel_drag()
        {
            ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
            return;
        }
        if self.view == ScheduleView::Reports
            && ctx.input(|input| input.key_pressed(Key::Escape))
            && self.report_designer.cancel_gesture()
        {
            ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape));
            return;
        }
        if self.view == ScheduleView::Backlog && self.backlog_outline_key(ctx) {
            return;
        }
        if self.backlog_view.inline_active()
            && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.backlog_view.cancel_inline(ctx);
            return;
        }
        if self.procurement_view.inline_active()
            && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.procurement_view.cancel_inline(ctx);
            return;
        }
        if self.resource_view.table.active()
            && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.resource_view.table.cancel();
            return;
        }
        if (self.new_task_row.is_some() || self.edit.is_some())
            && ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
        {
            if self
                .new_task_row
                .take()
                .is_some_and(|draft| draft.gap.is_some())
            {
                self.board_layout.select_task();
            }
            self.edit = None;
            return;
        }
        let consume = |key, modifiers| ctx.input_mut(|input| input.consume_key(modifiers, key));
        let shortcut =
            |command: &KeyboardShortcut| ctx.input_mut(|input| input.consume_shortcut(command));
        if practice {
            // Keep file shortcuts out of the disposable editor.
            for key in [Key::S, Key::O, Key::N] {
                consume(key, Modifiers::COMMAND);
            }
            consume(Key::S, Modifiers::COMMAND | Modifiers::SHIFT);
        } else if consume(Key::S, Modifiers::COMMAND | Modifiers::SHIFT) {
            self.save(true, frame);
        } else if shortcut(&SAVE) {
            self.save(false, frame);
        } else if consume(Key::O, Modifiers::COMMAND) {
            self.switch(Switch::Open, ctx, frame);
        } else if consume(Key::N, Modifiers::COMMAND) {
            self.switch(Switch::New, ctx, frame);
        }
        if self.view == ScheduleView::Gantt
            && let Some(draft) = &self.new_task_row
            && draft.gap.is_none()
            && !draft.dirty()
            && let Some(text) = table_keys::take_grid_paste(ctx)
        {
            let column = draft
                .focus
                .map_or(self.board_layout.column(), |(column, _)| {
                    board::grid_column(&self.board_layout.view, column)
                });
            self.new_task_row = None;
            self.paste_gantt((self.gantt_rows().len(), column), &text);
            return;
        }
        if self.view == ScheduleView::Procurement && self.paste_new_purchases(ctx) {
            return;
        }
        if self.view == ScheduleView::Resources
            && self.resource_view.page == resources::ResourcePage::Sheet
            && let Some(column) = self.resource_view.table.empty_new_resource_column()
            && let Some(text) = table_keys::take_grid_paste(ctx)
        {
            self.resource_view.table.cancel();
            let rows = self.resource_view.visible_resources(&self.session);
            self.paste_resource_rows(&rows, (rows.len(), column), &text);
            return;
        }
        if self.edit.is_some()
            || self.new_task_row.is_some()
            || self.resource_view.table.active()
            || self.procurement_view.inline_active()
            || self.backlog_view.inline_active()
            || self.pending.is_some()
            || self.error.is_some()
        {
            return;
        }
        if self.view == ScheduleView::Gantt
            && ctx.memory(|memory| memory.has_focus(egui::Id::new("gantt-search")))
        {
            return;
        }
        if shortcut(&REDO) || consume(Key::Y, Modifiers::COMMAND) {
            self.command(Command::Redo);
            return;
        } else if shortcut(&UNDO) {
            self.command(Command::Undo);
            return;
        }
        if self.view == ScheduleView::Gantt && self.gantt_usage.focused {
            self.task_usage_keyboard(ctx);
            return;
        }
        if self.view == ScheduleView::Procurement {
            self.procurement_keyboard(ctx);
            return;
        }
        if self.view == ScheduleView::Backlog {
            self.backlog_keyboard(ctx);
            return;
        }
        if self.view == ScheduleView::Reports {
            return;
        }
        if self.view == ScheduleView::Resources {
            if !egui::Popup::is_any_open(ctx) && consume(Key::Delete, Modifiers::NONE) {
                self.delete_selected_resources();
            } else if consume(Key::Insert, Modifiers::NONE) {
                self.start_resource_row();
            } else {
                self.resource_grid_keyboard(ctx);
            }
            return;
        }
        if self.view == ScheduleView::TaskUsage {
            self.task_usage_keyboard(ctx);
            return;
        }
        if consume(Key::Insert, Modifiers::NONE) {
            if self.view == ScheduleView::Gantt {
                self.start_new_task_row(Column::Name);
            } else {
                self.add(false);
            }
            return;
        }
        if self.view == ScheduleView::Gantt
            && consume(Key::Enter, Modifiers::COMMAND | Modifiers::SHIFT)
        {
            self.insert_gantt_rows();
            return;
        }
        if shortcut(&ADD_TASK) {
            self.add(false);
            return;
        }
        if let Some(id) = self.selected
            && shortcut(&TASK_INFORMATION)
        {
            self.open_task_information(id, ctx);
            return;
        }
        if matches!(self.view, ScheduleView::Network | ScheduleView::TeamPlanner) {
            return;
        }
        if let Some(id) = self.selected {
            for (key, column) in [
                (Key::F2, Column::Name),
                (Key::F3, Column::Duration),
                (Key::F4, Column::Predecessors),
            ] {
                if (self.view != ScheduleView::Gantt || key != Key::F2)
                    && consume(key, Modifiers::NONE)
                {
                    self.start_edit(id, column);
                    return;
                }
            }
            if !egui::Popup::is_any_open(ctx) && consume(Key::Delete, Modifiers::NONE) {
                if self.view == ScheduleView::Gantt {
                    self.confirm_task_deletions(self.gantt_row_selection());
                } else {
                    self.confirm_task_deletion(id);
                }
            } else if consume(Key::ArrowRight, Modifiers::ALT) {
                self.command(self.task_outline_command(id, false));
            } else if consume(Key::ArrowLeft, Modifiers::ALT) {
                self.command(self.task_outline_command(id, true));
            } else if consume(Key::ArrowUp, Modifiers::ALT) {
                self.command(Command::Move { id, down: false });
            } else if consume(Key::ArrowDown, Modifiers::ALT) {
                self.command(Command::Move { id, down: true });
            }
        }
        if self.view == ScheduleView::Gantt && self.edit.is_none() && self.deletion.is_none() {
            self.gantt_keyboard(ctx);
        }
    }

    fn set_theme(&mut self, ctx: &Context, choice: theme::ThemeChoice) {
        theme::apply(ctx, choice);
        if let Some(path) = &self.theme_file
            && let Err(error) = theme::choice::save(path, choice)
        {
            self.error = Some(format!("The theme changed but could not be saved: {error}"));
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn toolbar(&mut self, ctx: &Context, frame: Option<&eframe::Frame>) {
        let title = self.window_caption(false);
        titlebar::show(ctx, &title, &self.updates.clone(), |ui| {
            menu::toolbar::dropdown(ui, "File", 248.0, |ui| {
                for (label, action, key) in [
                    ("New plan", Switch::New, Key::N),
                    ("Open plan…", Switch::Open, Key::O),
                ] {
                    let shortcut = Some(menu::shortcut(ctx, Modifiers::COMMAND, key));
                    if menu::item_with(ui, label, true, shortcut, false).clicked() {
                        ui.close();
                        self.switch(action, ctx, frame);
                    }
                }
                if shared_projects::ENABLED && menu::item(ui, "Shared projects…").clicked() {
                    ui.close();
                    self.shared_projects.open();
                }
                let links_readable = self
                    .workspace
                    .as_ref()
                    .is_none_or(|workspace| workspace.access().links.read);
                if menu::item_with(ui, "Master project…", links_readable, None, false).clicked() {
                    ui.close();
                    if let Some(workspace) = &self.workspace {
                        self.show_shared_links(ctx, workspace.connection());
                    } else {
                        self.open_master_view();
                    }
                }
                if let Some(parent) = self.shared_master_parent.clone()
                    && menu::item_with(ui, "Back to shared master", !self.dirty(), None, false)
                        .clicked()
                {
                    ui.close();
                    self.show_shared_links(ctx, parent);
                }
                if self.recovery.is_some() && menu::item(ui, "Recover unsaved plan…").clicked() {
                    ui.close();
                    self.switch(Switch::Recover, ctx, frame);
                }
                menu::divider(ui);
                let can_save = self.dirty() || (self.workspace.is_none() && self.path.is_none());
                for (label, save_as, modifiers) in [
                    ("Save", false, Modifiers::COMMAND),
                    ("Save as…", true, Modifiers::COMMAND | Modifiers::SHIFT),
                ] {
                    if menu::item_with(
                        ui,
                        label,
                        if save_as {
                            self.workspace.is_none()
                        } else {
                            can_save
                        },
                        Some(menu::shortcut(ctx, modifiers, Key::S)),
                        false,
                    )
                    .clicked()
                    {
                        ui.close();
                        self.save(save_as, frame);
                    }
                }
                menu::divider(ui);
                self.file_exchange_menus(ui, ctx, frame);
                if menu::item(ui, "New from template…").clicked() && self.finish_edit() {
                    ui.close();
                    if let Some(path) = file_dialog(frame)
                        .add_filter(
                            "JacaPlan template",
                            &[jacaplan_formats::template::EXTENSION],
                        )
                        .pick_file()
                    {
                        match jacaplan_formats::template::open(&path) {
                            Ok(plan) => {
                                self.template_dialog =
                                    Some(project_templates::TemplateDialog::copy(
                                        plan,
                                        false,
                                        Local::now().date_naive(),
                                    ))
                            }
                            Err(error) => self.error = Some(format!("{error:#}")),
                        }
                    }
                }
                if menu::item_with(
                    ui,
                    "Copy project settings…",
                    crate::workspace::can_edit_analysis(self.project_access()),
                    None,
                    false,
                )
                .clicked()
                    && self.finish_edit()
                {
                    ui.close();
                    if let Some(path) = file_dialog(frame)
                        .add_filter(
                            "JacaPlan project or template",
                            &[NATIVE_EXTENSION, jacaplan_formats::template::EXTENSION],
                        )
                        .pick_file()
                    {
                        match jacaplan_formats::template::open(&path) {
                            Ok(plan) => {
                                self.template_dialog =
                                    Some(project_templates::TemplateDialog::organize(plan))
                            }
                            Err(error) => self.error = Some(format!("{error:#}")),
                        }
                    }
                }
                if menu::item(ui, "Compare saved projects…").clicked() {
                    ui.close();
                    self.plan_comparison = Some(Default::default());
                }
                if menu::item_with(
                    ui,
                    "Changes since my last visits…",
                    !self.earlier_visits.is_empty(),
                    None,
                    false,
                )
                .clicked()
                {
                    ui.close();
                    self.visit_summary = Some(access_history::VisitSummary::new(
                        &self.earlier_visits,
                        &self.session,
                    ));
                }
                if menu::item_with(
                    ui,
                    "External predecessors…",
                    self.path.is_some() && self.workspace.is_none(),
                    None,
                    false,
                )
                .clicked()
                    && self.finish_edit()
                    && let Some(path) = &self.path
                {
                    ui.close();
                    self.external_link_review = Some(external_links::Review::new(
                        path,
                        &self.session.plan().external_links,
                    ));
                }
            });
            menu::toolbar::hamburger(ui, |ui| self.project_controls(ui, ctx));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let dirty = self.dirty();
                let status = if let Some(workspace) = &self.workspace {
                    if workspace.saving() {
                        "Saving shared project"
                    } else if dirty {
                        "Shared edits pending"
                    } else {
                        "Shared project"
                    }
                } else if dirty {
                    "Unsaved changes"
                } else if self.path.is_some() {
                    "Saved locally"
                } else {
                    "Local plan"
                };
                menu::status(ui, status, dirty, self.path.is_some());
                ui.available_rect_before_wrap()
            })
            .inner
        });
    }

    fn project_controls(&mut self, ui: &mut egui::Ui, ctx: &Context) {
        if menu::toolbar::command(
            ui,
            "Configure Project",
            self.project_access().settings.read,
            true,
        )
        .clicked()
            && self.finish_edit()
        {
            self.settings = Some(dialogs::Settings::new(
                self.session.plan(),
                self.session.schedule(),
            ));
        }
        menu::submenu(ui, "Theme", |ui| {
            let current = theme::choice::current();
            for choice in theme::ThemeChoice::ALL {
                if ui.radio(current == choice, choice.label()).clicked() {
                    ui.close();
                    self.set_theme(ctx, choice);
                }
            }
        });
        if menu::toolbar::command(ui, "Task categories", self.can_edit_task_details(), true)
            .on_hover_text("Set up the project's task categories")
            .on_disabled_hover_text(
                "Task categories require task editing access and server support.",
            )
            .clicked()
        {
            self.open_categories();
        }
        #[cfg(not(target_arch = "wasm32"))]
        menu::divider(ui);
        #[cfg(not(target_arch = "wasm32"))]
        if menu::item(ui, "Check for updates…").clicked() {
            ui.close();
            self.updates.check_now(ctx);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn file_exchange_menus(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &Context,
        frame: Option<&eframe::Frame>,
    ) {
        use spreadsheet_exchange::Direction;
        let access = self.project_access();
        menu::submenu(ui, "Import", |ui| {
            if menu::item(ui, "Schedule XML…").clicked() {
                ui.close();
                self.switch(Switch::Import, ctx, frame);
            }
            if menu::item(ui, "MPP (read-only)…").clicked() {
                ui.close();
                self.switch(Switch::ImportMpp, ctx, frame);
            }
            if menu::item(ui, "Spreadsheet").clicked() && self.finish_edit() {
                ui.close();
                self.open_spreadsheet(Direction::Import, frame);
            }
            let can_import = access.tasks.read && access.resources.read && access.resources.edit;
            if menu::item_with(ui, "Timesheet…", can_import, None, false).clicked()
                && self.finish_edit()
            {
                ui.close();
                self.open_timesheet(frame);
            }
        });
        menu::submenu(ui, "Export", |ui| {
            if self.workspace.is_some()
                && menu::item_with(
                    ui,
                    "Shared project…",
                    access.can_export_plan() && self.shared_export.is_none(),
                    None,
                    false,
                )
                .clicked()
            {
                ui.close();
                self.export_shared_project(ctx, frame);
            }
            if menu::item_with(ui, "Spreadsheet", access.can_export_plan(), None, false).clicked()
                && self.finish_edit()
            {
                ui.close();
                self.open_spreadsheet(Direction::Export, frame);
            }
            if menu::item_with(
                ui,
                "Timephased workbook…",
                access.can_export_plan(),
                None,
                false,
            )
            .clicked()
                && self.finish_edit()
            {
                ui.close();
                if let Some(path) = file_dialog(frame)
                    .add_filter("Workbook (.xlsx)", &["xlsx"])
                    .set_file_name("Timephased usage.xlsx")
                    .save_file()
                    .map(|path| with_extension(path, "xlsx"))
                {
                    match self.check_export(&path).and_then(|_| {
                        jacaplan_formats::usage_workbook::save(
                            &path,
                            self.session.plan(),
                            self.session.schedule(),
                        )
                    }) {
                        Ok(()) => self.status = Some(format!("Exported {}", path.display())),
                        Err(error) => self.error = Some(format!("{error:#}")),
                    }
                }
            }
            if menu::item_with(
                ui,
                "Print Gantt view…",
                access.can_export_plan(),
                None,
                false,
            )
            .clicked()
                && self.finish_edit()
            {
                ui.close();
                self.open_gantt_print();
            }
            if menu::item_with(
                ui,
                "Schedule XML…",
                self.project_access().can_export_plan(),
                None,
                false,
            )
            .clicked()
            {
                ui.close();
                self.export(frame);
            }
            if menu::item_with(
                ui,
                "Report…",
                self.project_access().can_export_plan(),
                None,
                false,
            )
            .clicked()
                && self.finish_edit()
            {
                ui.close();
                let mut slots: Vec<_> = self.displayed_baselines().map(|(slot, _)| slot).collect();
                let include_baselines = !slots.is_empty();
                if !include_baselines {
                    slots.push(self.baseline_slot);
                }
                self.report = Some(report_dialog::ReportDraft::new(
                    self.session.plan(),
                    self.session.schedule(),
                    include_baselines,
                    slots,
                    self.displayed_interim().map(|(slot, _)| slot),
                ));
            }
            if menu::item_with(
                ui,
                "Project template…",
                access.can_export_plan(),
                None,
                false,
            )
            .clicked()
                && self.finish_edit()
            {
                ui.close();
                self.template_dialog = Some(project_templates::TemplateDialog::copy(
                    self.session.plan().clone(),
                    true,
                    Local::now().date_naive(),
                ));
            }
        });
    }

    fn add_task_tools(&mut self, ui: &mut egui::Ui) {
        if menu::primary(ui, "+ Task")
            .on_hover_text(ui.ctx().format_shortcut(&ADD_TASK))
            .clicked()
        {
            self.add(false);
        }
        if menu::command(ui, "+ Milestone", true).clicked() {
            self.add(true);
        }
    }

    fn task_tools(&mut self, ui: &mut egui::Ui) {
        let access = self.project_access();
        if menu::command(
            ui,
            "Undo",
            self.session.can_undo() && workspace::can_execute(access, &Command::Undo),
        )
        .on_hover_text(ui.ctx().format_shortcut(&UNDO))
        .clicked()
            && self.finish_edit()
        {
            self.command(Command::Undo);
        }
        if menu::command(
            ui,
            "Redo",
            self.session.can_redo() && workspace::can_execute(access, &Command::Redo),
        )
        .on_hover_text(ui.ctx().format_shortcut(&REDO))
        .clicked()
            && self.finish_edit()
        {
            self.command(Command::Redo);
        }
    }

    fn baseline_tools(&mut self, ui: &mut egui::Ui) {
        let writable = workspace::can_edit_analysis(self.project_access());
        menu::dropdown(ui, "Baseline", 226.0, true, |ui| {
            let previous = self.baseline_slot;
            let palette = Palette::ui(ui);
            egui::Grid::new("baseline-slots")
                .num_columns(2)
                .show(ui, |ui| {
                    for slot in 0..=MAX_BASELINE_SLOT {
                        let saved = self.session.plan().baseline_at(slot);
                        let label = RichText::new(baseline_name(slot));
                        let label = if saved.is_some() {
                            label.color(palette.accent)
                        } else {
                            label
                        };
                        let description = match saved {
                            Some(saved) => saved.saved_on.map_or_else(
                                || "Saved".into(),
                                |day| format!("Saved {}", locale::get().date(day)),
                            ),
                            None => "Empty slot".into(),
                        };
                        let choice = egui::Button::selectable(self.baseline_slot == slot, label);
                        if ui
                            .add_sized([102.0, 22.0], choice)
                            .on_hover_text(description)
                            .clicked()
                        {
                            self.baseline_slot = slot;
                        }
                        if slot % 2 == 1 {
                            ui.end_row();
                        }
                    }
                });
            menu::divider(ui);
            let baseline = self.session.plan().baseline_at(self.baseline_slot);
            let exists = baseline.is_some();
            let has_saved_tasks = baseline.is_some_and(|saved| !saved.tasks.is_empty());
            if self.baseline_slot != previous && exists {
                self.tracking = true;
            }
            if let Some(day) = baseline.and_then(|baseline| baseline.saved_on) {
                ui.label(
                    RichText::new(format!("Saved {}", locale::get().date(day)))
                        .size(12.0)
                        .weak(),
                );
            }
            if let Some(saved) = baseline {
                ui.label(format!(
                    "Project budget {}",
                    resources::money(saved.usage.cost, &saved.currency)
                ));
            }
            let can_compare = self.session.plan().baselines().nth(1).is_some();
            if self.session.plan().baselines().next().is_some() {
                if menu::check(ui, &mut self.tracking, "Tracking Gantt").changed() {
                    self.scroll_to = true;
                }
                if menu::item_with(ui, "Compare baselines…", can_compare, None, false).clicked()
                    && self.finish_edit()
                {
                    self.open_baseline_comparison();
                    ui.close();
                }
                if self.baseline_overlays.is_some()
                    && menu::item(ui, "Track selected baseline only").clicked()
                {
                    self.baseline_overlays = None;
                    self.scroll_to = true;
                    ui.close();
                }
                menu::divider(ui);
            }
            if !self.session.plan().procurement.is_empty() {
                ui.weak("A project baseline includes tasks, resources and procurement.");
            }
            let set = if exists {
                "Replace baseline"
            } else {
                "Set baseline"
            };
            if menu::item_with(
                ui,
                set,
                writable
                    && (!self.session.plan().tasks.is_empty()
                        || !self.session.plan().procurement.is_empty()),
                None,
                false,
            )
            .clicked()
                && self.finish_edit()
                && self.command(Command::CaptureBaselineSlot {
                    slot: self.baseline_slot,
                    saved_on: Local::now().date_naive(),
                })
            {
                self.tracking = true;
                self.status = Some(format!("{} saved", baseline_name(self.baseline_slot)));
                ui.close();
            }
            if menu::item_with(
                ui,
                "Set for selected tasks…",
                writable && !self.session.plan().tasks.is_empty(),
                None,
                false,
            )
            .clicked()
                && self.finish_edit()
            {
                self.open_baseline_tasks(baseline_dialog::BaselineAction::Capture);
                ui.close();
            }
            if exists
                && menu::item_with(ui, "Clear baseline", writable, None, true).clicked()
                && self.finish_edit()
                && self.command(Command::ClearBaselineSlot(self.baseline_slot))
            {
                ui.close();
            }
            if has_saved_tasks
                && menu::item_with(ui, "Clear for selected tasks…", writable, None, true).clicked()
                && self.finish_edit()
            {
                self.open_baseline_tasks(baseline_dialog::BaselineAction::Clear);
                ui.close();
            }
            menu::divider(ui);
            if menu::item_with(
                ui,
                "Interim plans…",
                !self.session.plan().tasks.is_empty()
                    || !self.session.plan().interim_plans.is_empty(),
                None,
                false,
            )
            .clicked()
                && self.finish_edit()
            {
                self.open_interim_plans();
                ui.close();
            }
            if self.displayed_interim().is_some() && menu::item(ui, "Hide interim dates").clicked()
            {
                self.interim_overlay = None;
                self.scroll_to = true;
                ui.close();
            }
        });
    }

    fn task_schedule_details(
        &self,
        ui: &mut egui::Ui,
        plan: &Plan,
        schedule: &Schedule,
        index: usize,
    ) {
        let task = &plan.tasks[index];
        let timing = &schedule.rows[index];
        if self.view == ScheduleView::Gantt
            && let Some((slot, baseline)) = self.focused_baseline()
        {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("{} variance", baseline_name(slot))).strong());
                ui.label(baseline_variance(plan, schedule, baseline, timing));
            });
        }
        if self.view == ScheduleView::Gantt
            && let Some((slot, interim)) = self.displayed_interim()
        {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("{} variance", interim_name(slot))).strong());
                ui.label(interim_variance(
                    plan,
                    timing,
                    interim.tasks.get(&task.id).copied(),
                ));
            });
        }
        if let Some(&(work, cost)) = schedule.resources.task_totals.get(&task.id) {
            let names = plan
                .resources
                .tasks
                .get(&task.id)
                .map(|settings| {
                    settings
                        .assignments
                        .keys()
                        .map(|id| plan.resources.pool[id].name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_default();
            let totals = format!(
                "{work} assigned work  ·  {}",
                resources::money(cost, &plan.resources.currency)
            );
            let detail = if names.is_empty() {
                totals
            } else {
                format!("{names}  ·  {totals}")
            };
            ui.add(egui::Label::new(RichText::new(detail).weak()).truncate());
        }
    }

    fn schedule_tools(&mut self, ui: &mut egui::Ui) {
        let has_time_blocks = matches!(self.view, ScheduleView::Gantt | ScheduleView::Network);
        let has_view_commands = !matches!(
            self.view,
            ScheduleView::Reports | ScheduleView::Backlog | ScheduleView::Procurement
        );
        let divider_span = ui.available_rect_before_wrap().x_range();
        // Paint the divider behind the selected underline where the two meet.
        let divider = ui.painter().add(egui::Shape::Noop);
        let tabs = ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            self.planning_tabs(ui);
        });
        ui.painter().set(
            divider,
            egui::Shape::hline(
                divider_span,
                tabs.response.rect.bottom() - 0.5,
                egui::Stroke::new(1.0_f32, Palette::ui(ui).line),
            ),
        );
        if has_view_commands {
            let view = self.view;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let block = has_time_blocks
                    && self
                        .selected
                        .is_some_and(|task| self.session.plan().backlog.blocks().contains(&task));
                menu_layout::toolbar_group(ui, ("schedule-actions", view as u8, block), |ui| {
                    self.view_commands(ui);
                    if has_time_blocks {
                        self.time_block_tools(ui);
                    }
                });
                match self.view {
                    ScheduleView::Resources => {
                        menu_layout::toolbar_group(ui, "resource-actions", |ui| {
                            self.resource_tools(ui)
                        });
                    }
                    ScheduleView::TeamPlanner => {
                        menu_layout::toolbar_group(ui, "team-actions", |ui| self.team_tools(ui));
                    }
                    ScheduleView::Gantt if self.view_readable(self.view) => {
                        let expanded = !self.board_layout.collapsed.is_empty();
                        menu_layout::toolbar_group(ui, ("gantt-view", expanded), |ui| {
                            self.gantt_view_tools(ui)
                        });
                    }
                    _ => {}
                }
            });
        }
    }

    fn planning_tabs(&mut self, ui: &mut egui::Ui) {
        for (view, label) in [
            (
                ScheduleView::Gantt,
                match self.displayed_baselines().take(2).count() {
                    0 => "Gantt",
                    1 => "Tracking Gantt",
                    _ => "Multiple Baselines Gantt",
                },
            ),
            (ScheduleView::Network, "Network"),
            (ScheduleView::Backlog, "Backlog"),
            (ScheduleView::Timeline, "Timeline"),
            (ScheduleView::Calendar, "Calendar"),
            (ScheduleView::Resources, "Resources"),
            (ScheduleView::Procurement, "Procurement"),
            (ScheduleView::Reports, "Reports"),
        ] {
            let active = self.view == view
                || (view == ScheduleView::Resources
                    && matches!(
                        self.view,
                        ScheduleView::TaskUsage | ScheduleView::TeamPlanner
                    ));
            if menu::tab(ui, label, active, self.view_readable(view)).clicked() && !active {
                self.show_schedule_view(view);
            }
        }
    }

    fn show_schedule_view(&mut self, view: ScheduleView) -> bool {
        if self.view == view {
            return true;
        }
        if !self.finish_edit() {
            return false;
        }
        self.view = view;
        self.network.cancel_drag();
        self.network.clear_card_selection();
        self.team_planner.cancel_drag();
        self.team_planner.clear_click_history();
        self.report_designer.cancel_gesture();
        self.resource_view.table.reset_selection();
        match view {
            ScheduleView::Gantt => self.scroll_to = true,
            ScheduleView::Network => self.network.focus_selection(),
            _ => {}
        }
        true
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn window_caption(&self, native: bool) -> String {
        let local_master = self.master.as_ref().filter(|_| self.master_visible);
        let name = self
            .shared_master
            .as_ref()
            .and_then(|master| master.project_name())
            .or_else(|| local_master.map(|master| master.project_name()))
            .unwrap_or(&self.session.plan().name)
            .trim();
        let mut title = if name.is_empty() {
            String::from("JacaPlan")
        } else if native {
            format!("JacaPlan - {name}")
        } else {
            name.to_owned()
        };
        if self.live_desktop.is_some() {
            title.push_str(" (MCP enabled)");
        }
        title
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn update_window_title(&mut self, ctx: &Context) {
        let title = if let Some(tour) = &self.walkthrough {
            tour.editor.window_caption(true)
        } else {
            self.window_caption(true)
        };
        if self.window_title != title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window_title = title;
        }
    }

    fn view_commands(&mut self, ui: &mut egui::Ui) {
        let editable = self.view_editable(self.view);
        match self.view {
            ScheduleView::Gantt => {
                self.task_tools(ui);
                self.gantt_analysis_tools(ui);
            }
            ScheduleView::Resources | ScheduleView::TaskUsage | ScheduleView::TeamPlanner => {
                self.resource_view_tools(ui);
            }
            ScheduleView::Reports | ScheduleView::Backlog | ScheduleView::Procurement => {}
            ScheduleView::Timeline => self.timeline_tools(ui),
            ScheduleView::Calendar => self.calendar_tools(ui),
            ScheduleView::Network => {
                self.network.sync_saved(&self.session.plan().network_layout);
                match self.network.tools(
                    ui,
                    self.session.plan(),
                    self.selected,
                    self.workspace.is_none(),
                    editable,
                ) {
                    Some(network::ToolAction::SaveLayout(layout)) => {
                        if self.command(Command::SetNetworkLayout(*layout)) {
                            self.network.sync_saved(&self.session.plan().network_layout);
                            self.status = Some(
                                "Network layout updated. Save the project to keep it on disk."
                                    .into(),
                            );
                        }
                    }
                    Some(network::ToolAction::Create {
                        position,
                        milestone,
                    }) => {
                        self.task_draft =
                            Some(dialogs::TaskDraft::on_network(Some(position), milestone));
                    }
                    Some(network::ToolAction::ImportTemplates) => {
                        #[cfg(not(target_arch = "wasm32"))]
                        if let Some(path) = file_dialog(None)
                            .add_filter("Project files", &[NATIVE_EXTENSION, "xml"])
                            .pick_file()
                        {
                            self.import_network_templates(&path);
                        }
                    }
                    None => {}
                }
                #[cfg(not(target_arch = "wasm32"))]
                self.network_pdf_tools(ui);
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn import_network_templates(&mut self, path: &Path) {
        let source = if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("xml"))
        {
            mspdi::open(path)
        } else {
            jacaplan_formats::open_native(path)
        };
        match source.and_then(|source| {
            Ok(self
                .network
                .import_templates(&source, self.session.plan())?)
        }) {
            Ok((count, missing)) => {
                let mut message = match count {
                    0 => "The source has no new Network card templates.".to_owned(),
                    1 => "Imported one Network card template.".to_owned(),
                    count => format!("Imported {count} Network card templates."),
                };
                if missing > 0 {
                    message.push_str(&format!(" {missing} custom field placements had no matching task field in this project."));
                }
                self.status = Some(message);
            }
            Err(error) => self.error = Some(format!("{error:#}")),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn network_pdf_tools(&mut self, ui: &mut egui::Ui) {
        use jacaplan_formats::reports::save_network_pdf;
        use network::PrintAction;

        if !self.project_access().can_read_schedule() {
            #[cfg(target_os = "macos")]
            self.network.print_dialog.take();
            return;
        }
        #[cfg(target_os = "macos")]
        if let Some(dialog) = &mut self.network.print_dialog {
            use system_print::macos::PrintOutcome;
            match dialog.show(ui.ctx()) {
                PrintOutcome::Pending => {}
                PrintOutcome::Cancelled => {
                    self.network.print_dialog = None;
                }
                PrintOutcome::Submitted => {
                    self.status = Some("Network diagram sent to the print service".into());
                    self.network.print_dialog = None;
                }
            }
            return;
        }
        let Some(action) = self.network.print_tools(ui) else {
            return;
        };
        let plan = self.session.plan();
        let layout = self.network.current_layout(plan);
        let path_task = self.selected.filter(|_| !layout.task_path.is_empty());
        match action {
            PrintAction::Export(mut options) => {
                options.path_task = path_task;
                let Some(path) = file_dialog(None)
                    .add_filter("PDF", &["pdf"])
                    .set_file_name("Network diagram.pdf")
                    .save_file()
                    .map(|path| with_extension(path, "pdf"))
                else {
                    return;
                };
                match self.check_export(&path).and_then(|_| {
                    save_network_pdf(&path, plan, self.session.schedule(), &layout, options)
                }) {
                    Ok(()) => self.status = Some(format!("Exported {}", path.display())),
                    Err(error) => self.error = Some(format!("{error:#}")),
                }
            }
            #[cfg(target_os = "macos")]
            PrintAction::Print(mut options) => {
                use jacaplan_formats::reports::network_print_document;
                use system_print::macos::PrintDialog;

                options.path_task = path_task;
                let job = network_print_document(plan, self.session.schedule(), &layout, options);
                match job.and_then(|document| {
                    PrintDialog::open(
                        document,
                        format!("{} · Network diagram", plan.name),
                        options.paper,
                    )
                }) {
                    Ok(dialog) => self.network.print_dialog = Some(dialog),
                    Err(error) => {
                        self.error = Some(format!("Could not print the Network diagram. {error:#}"))
                    }
                }
            }
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            PrintAction::Print(mut options) => {
                use jacaplan_core::report::{ReportOrientation, ReportPageSetup, ReportPaper};
                use jacaplan_formats::reports::{NetworkPaper, network_pdf};
                options.path_task = path_task;

                let (paper, orientation) = match options.paper {
                    NetworkPaper::A4Landscape => (ReportPaper::A4, ReportOrientation::Landscape),
                    NetworkPaper::A4Portrait => (ReportPaper::A4, ReportOrientation::Portrait),
                    NetworkPaper::LetterLandscape => {
                        (ReportPaper::Letter, ReportOrientation::Landscape)
                    }
                    NetworkPaper::LetterPortrait => {
                        (ReportPaper::Letter, ReportOrientation::Portrait)
                    }
                };
                let setup = ReportPageSetup {
                    paper,
                    orientation,
                    ..Default::default()
                };
                let result =
                    network_pdf(plan, self.session.schedule(), &layout, options).and_then(|pdf| {
                        system_print::print_pdf(
                            &pdf,
                            &format!("{} · Network diagram", plan.name),
                            setup,
                        )
                    });
                match result {
                    Ok(true) => {
                        self.status = Some("Network diagram sent to the print service".into())
                    }
                    Ok(false) => {}
                    Err(error) => {
                        self.error = Some(format!("Could not print the Network diagram. {error:#}"))
                    }
                }
            }
        }
    }

    fn gantt_analysis_tools(&mut self, ui: &mut egui::Ui) {
        let access = self.project_access();
        menu::wrap_dropdown(ui, "Baseline");
        ui.add_enabled_ui(access.can_read_schedule(), |ui| self.baseline_tools(ui));
        let can_open_earned_value = access.can_read_reports();
        let can_set_status_date = access.resources.read && access.resources.edit;
        let can_open_schedule_risk = access.can_read_schedule_risk();
        let can_move_project = access.settings.edit && access.tasks.edit && access.resources.edit;
        let can_replace_resource = access.tasks.edit && access.resources.edit;
        menu::wrap_dropdown(ui, "Tracking");
        ui.add_enabled_ui(
            can_open_earned_value
                || can_set_status_date
                || can_open_schedule_risk
                || can_move_project
                || can_replace_resource,
            |ui| {
                menu::dropdown(ui, "Tracking", 168.0, false, |ui| {
                    if menu::item_with(
                        ui,
                        "Update project progress…",
                        can_set_status_date && access.tasks.read,
                        None,
                        false,
                    )
                    .clicked()
                        && self.finish_edit()
                    {
                        ui.close();
                        self.progress_update = Some(progress_update::ProgressUpdate::new(
                            &self.session,
                            self.baseline_selection(),
                            Local::now().date_naive(),
                        ));
                    }
                    if menu::item_with(ui, "Status date…", can_set_status_date, None, false)
                        .clicked()
                        && self.finish_edit()
                    {
                        ui.close();
                        self.resource_view.dialog = Some(resources::ResourceDialog::Status(
                            planning::StatusDraft::new(self.session.plan()),
                        ));
                    }
                    if menu::item_with(ui, "Move project…", can_move_project, None, false).clicked()
                        && self.finish_edit()
                    {
                        ui.close();
                        self.move_project = Some(move_project::Draft::new(&self.session));
                    }
                    if menu::item_with(
                        ui,
                        "Replace resource on selected tasks…",
                        can_replace_resource && self.selected.is_some(),
                        None,
                        false,
                    )
                    .clicked()
                        && self.finish_edit()
                    {
                        ui.close();
                        self.resource_replacement =
                            Some(replace_resource::Draft::new(self.baseline_selection()));
                    }
                    if menu::item_with(ui, "Earned value…", can_open_earned_value, None, false)
                        .clicked()
                        && self.finish_edit()
                    {
                        ui.close();
                        self.open_earned_value();
                    }
                    if !cfg!(target_arch = "wasm32")
                        && menu::item_with(ui, "Schedule risk", can_open_schedule_risk, None, false)
                            .clicked()
                        && self.finish_edit()
                    {
                        ui.close();
                        self.schedule_risk = Some(Default::default());
                    }
                });
            },
        );
    }
}

impl App {
    fn supports_project_details(&self) -> bool {
        self.workspace
            .as_ref()
            .is_none_or(Workspace::supports_project_details)
    }

    fn supports_schedule_risk(&self) -> bool {
        self.workspace
            .as_ref()
            .is_none_or(Workspace::supports_schedule_risk)
    }

    fn can_edit_task_details(&self) -> bool {
        let tasks = self.project_access().tasks;
        tasks.read && tasks.edit && self.supports_project_details()
    }

    fn project_access(&self) -> ProjectAccess {
        self.workspace
            .as_ref()
            .map_or(ProjectAccess::OWNER, Workspace::access)
    }

    fn view_readable(&self, view: ScheduleView) -> bool {
        let access = self.project_access();
        match view {
            ScheduleView::Gantt | ScheduleView::Backlog => access.tasks.read,
            ScheduleView::Procurement => access.can_read_schedule(),
            ScheduleView::Network
            | ScheduleView::Calendar
            | ScheduleView::TeamPlanner
            | ScheduleView::TaskUsage => access.can_read_schedule(),
            ScheduleView::Timeline => access.timelines.read,
            ScheduleView::Resources => access.resources.read,
            ScheduleView::Reports => access.can_read_reports(),
        }
    }

    fn view_editable(&self, view: ScheduleView) -> bool {
        let access = self.project_access();
        let right = match view {
            ScheduleView::Backlog => {
                return access.tasks.read
                    && access.tasks.edit
                    && access.resources.read
                    && access.resources.edit;
            }
            ScheduleView::Gantt | ScheduleView::Network | ScheduleView::Calendar => access.tasks,
            ScheduleView::Procurement => {
                return access.can_read_schedule()
                    && access.tasks.edit
                    && self
                        .workspace
                        .as_ref()
                        .is_none_or(Workspace::supports_procurement);
            }
            ScheduleView::Timeline if access.tasks.read => access.timelines,
            ScheduleView::Timeline => Default::default(),
            ScheduleView::Resources | ScheduleView::TaskUsage => access.resources,
            ScheduleView::TeamPlanner if access.tasks.edit => access.resources,
            ScheduleView::TeamPlanner => Default::default(),
            ScheduleView::Reports => access.reports,
        };
        right.read && right.edit
    }

    fn dragging_task(&self, ctx: &Context) -> Option<TaskId> {
        match self.view {
            ScheduleView::Gantt => self.board_layout.dragging_task(),
            ScheduleView::Calendar => calendar_view::CalendarView::dragging_task(ctx),
            ScheduleView::TeamPlanner => self.team_planner.dragging_task(),
            _ => None,
        }
    }

    fn workspace_activity(&self, ctx: &Context) -> PresenceActivity {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(master) = &self.shared_master {
            return master.plan_activity();
        }
        let access = self.project_access();
        if self.new_task_row.is_some() {
            return PresenceActivity {
                mode: if access.tasks.read && access.tasks.edit {
                    PresenceMode::Editing
                } else {
                    PresenceMode::Viewing
                },
                target: None,
            };
        }
        if self.view == ScheduleView::Resources && self.resource_view.table.creating_resource() {
            return PresenceActivity {
                mode: if access.resources.read && access.resources.edit {
                    PresenceMode::Editing
                } else {
                    PresenceMode::Viewing
                },
                target: None,
            };
        }
        if let Some(activity) = self.task_dialog_activity(access) {
            return activity;
        }
        let dragging = self.dragging_task(ctx);
        let inline = self
            .edit
            .as_ref()
            .filter(|editor| self.shared_cell_available(editor));
        let timeline_dialog = self.timeline_view.has_dialog();
        let assignment_task = self
            .resource_view
            .dialog
            .as_ref()
            .and_then(resources::ResourceDialog::assignment_task);
        let focused_assignment = self
            .resource_view
            .dialog
            .as_ref()
            .and_then(resources::ResourceDialog::focused_assignment);
        let editing_resource = self
            .resource_view
            .dialog
            .as_ref()
            .and_then(resources::ResourceDialog::editing_resource);
        let resource_field = self
            .resource_view
            .dialog
            .as_ref()
            .and_then(resources::ResourceDialog::focused_resource_field);
        let current_resource =
            editing_resource.filter(|id| self.session.plan().resources.pool.contains_key(id));
        let task_information = self
            .task_information
            .as_ref()
            .filter(|information| self.session.plan().index(information.id).is_some());
        let target = match self.view {
            _ if timeline_dialog => self.timeline_view.presence_target(self.session.plan()),
            _ if assignment_task.is_some() => assignment_task
                .filter(|&task| self.session.plan().index(task).is_some())
                .map(|task| {
                    focused_assignment
                        .filter(|resource| {
                            self.session.plan().resources.pool.contains_key(resource)
                        })
                        .map(|resource| PresenceTarget::Assignment {
                            task,
                            resource,
                            field: jacaplan_core::server_api::PresenceAssignmentField::Amount,
                        })
                        .filter(|target| target.can_edit(access))
                        .unwrap_or(PresenceTarget::Task {
                            task,
                            column: Some(PresenceTaskColumn::Resources),
                        })
                }),
            _ if editing_resource.is_some() => {
                current_resource.map(|resource| PresenceTarget::Resource {
                    resource,
                    field: resource_field,
                })
            }
            ScheduleView::Gantt if inline.is_some() => inline.map(|editor| PresenceTarget::Task {
                task: editor.id,
                column: Some(workspace::presence_column(editor.column)),
            }),
            ScheduleView::Gantt if self.gantt_usage.focused => {
                self.resource_view.table.presence_target()
            }
            ScheduleView::Resources => self.resource_view.table.presence_target().or_else(|| {
                self.resource_view
                    .selected
                    .map(|resource| PresenceTarget::Resource {
                        resource,
                        field: None,
                    })
            }),
            ScheduleView::TaskUsage => self.resource_view.table.presence_target().or_else(|| {
                self.selected
                    .map(|task| PresenceTarget::Task { task, column: None })
            }),
            ScheduleView::TeamPlanner => self.team_planner.presence_target(self.selected),
            ScheduleView::Timeline => self.timeline_view.presence_target(self.session.plan()),
            ScheduleView::Reports => self.report_designer.presence_target(self.session.plan()),
            ScheduleView::Backlog => self.backlog_view.presence_target(self.session.plan()),
            ScheduleView::Procurement => None,
            view => dragging.or(self.selected).map(|task| PresenceTarget::Task {
                task,
                column: (view == ScheduleView::Gantt && dragging.is_none())
                    .then(|| self.board_layout.presence_column())
                    .flatten(),
            }),
        };
        let edit_tasks = access.tasks.read && access.tasks.edit;
        let target = if self.task_information.is_some() {
            task_information.map(|information| {
                if let Some(column) = information.focused_column()
                    .filter(|column| column.can_view(access) && (!edit_tasks || column.can_edit(access)))
                {
                    return PresenceTarget::Task { task: information.id, column: Some(column) };
                }
                target.filter(|target| {
                    matches!(target, PresenceTarget::Booking { task, .. } if *task == information.id)
                        && (!edit_tasks || target.can_edit(access))
                }).unwrap_or(PresenceTarget::Task { task: information.id, column: None })
            })
        } else {
            target
        };
        let editing_view = match self.view {
            ScheduleView::Resources | ScheduleView::TaskUsage => self.resource_view.table.editing(),
            ScheduleView::Gantt if self.gantt_usage.focused => self.resource_view.table.editing(),
            ScheduleView::Reports => {
                self.report_designer.editing() && self.view_editable(self.view)
            }
            ScheduleView::Backlog => {
                self.backlog_view.editing() && edit_tasks && access.resources.edit
            }
            _ => false,
        };
        let editing = inline.is_some()
            || dragging.is_some() && self.view_editable(self.view)
            || task_information.is_some() && edit_tasks
            || assignment_task.is_some_and(|task| self.session.plan().index(task).is_some())
                && access.tasks.read
                && access.resources.read
                && access.resources.edit
            || current_resource.is_some() && access.resources.read && access.resources.edit
            || (timeline_dialog || timeline::TimelineView::dragging(ctx))
                && self.view_editable(ScheduleView::Timeline)
            || editing_view;
        PresenceActivity {
            mode: if editing {
                PresenceMode::Editing
            } else {
                PresenceMode::Viewing
            },
            target: target.filter(|target| {
                !target.uses_project_position() || self.session.plan() == &self.saved
            }),
        }
    }

    fn task_dialog_activity(&self, access: ProjectAccess) -> Option<PresenceActivity> {
        let edit_tasks = access.tasks.read && access.tasks.edit;
        let (task, column, editing) = if let Some(forecast) = &self.finish_forecast {
            (
                Some(forecast.task),
                Some(PresenceTaskColumn::Field(
                    jacaplan_core::GanttField::ActualFinish,
                )),
                workspace::can_execute(access, &forecast.command),
            )
        } else if let Some(splits) = &self.task_splits {
            (Some(splits.id), None, edit_tasks)
        } else if let Some(recurrence) = &self.recurring_task {
            (recurrence.existing, None, edit_tasks)
        } else if let Some(deletion) = &self.deletion {
            (deletion.first_selected(), None, edit_tasks)
        } else {
            return None;
        };
        let target = task
            .filter(|&id| self.session.plan().index(id).is_some())
            .map(|task| PresenceTarget::Task { task, column })
            .filter(|target| target.can_view(access));
        let editing =
            editing && (task.is_none() || target.is_some_and(|target| target.can_edit(access)));
        Some(PresenceActivity {
            mode: if editing {
                PresenceMode::Editing
            } else {
                PresenceMode::Viewing
            },
            target,
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn open_workspace(
        &mut self,
        ctx: &Context,
        connection: EditorConnection,
        snapshot: EditorSnapshot,
    ) -> bool {
        if self.dirty() {
            self.shared_projects
                .editor_error("Save your current work before opening a shared project.".into());
            return false;
        }
        let visit_key = self.shared_projects.visit_key(&connection, snapshot.access);
        let workspace = match Workspace::open(connection, &snapshot) {
            Ok(workspace) => workspace,
            Err(error) => {
                self.shared_projects.editor_error(error);
                return false;
            }
        };
        self.load(snapshot.plan, None);
        if self.error.is_some() {
            return false;
        }
        self.workspace = Some(workspace);
        if let (Some(dir), Some(key)) = (&self.visits_dir, visit_key) {
            self.earlier_visits = access_history::record(dir, &key, &self.session);
        }
        self.view = [
            ScheduleView::Gantt,
            ScheduleView::Resources,
            ScheduleView::Timeline,
            ScheduleView::Reports,
        ]
        .into_iter()
        .find(|view| self.view_readable(*view))
        .unwrap_or(ScheduleView::Gantt);
        ctx.request_repaint();
        true
    }

    fn sync_workspace(&mut self, ctx: &Context) {
        if self.workspace.is_none() {
            return;
        }
        let activity = self.workspace_activity(ctx);
        let other_editor_open = self.other_modal_open()
            || self.procurement_view.inline_active()
            || self.dragging_task(ctx).is_some()
            || timeline::TimelineView::dragging(ctx)
            || self.report_designer.blocks_shared_refresh();
        let allow_refresh = self.session.plan() == &self.saved && !other_editor_open;
        let Some(workspace) = &mut self.workspace else {
            return;
        };
        let previous_access = workspace.access();
        if let Some(applied) = workspace.tick(ctx, activity, allow_refresh) {
            if let Some(draft) = &mut self.new_task_row {
                draft.focus = draft.focus.or_else(|| {
                    board::focused_new_task_input(ctx)
                        .map(|column| (column, table::EditFocus::SelectAll))
                });
            }
            self.apply_workspace_snapshot(applied, previous_access);
        } else if self.session.plan() != &self.saved {
            workspace.retry_added_rows(ctx, &self.saved, self.session.plan());
            if !workspace.saving() && workspace.error.is_none() {
                workspace.save(ctx, &self.saved, self.session.plan());
            }
        }
    }

    fn apply_workspace_snapshot(
        &mut self,
        applied: workspace::AppliedSnapshot,
        previous_access: ProjectAccess,
    ) {
        let permissions_changed = applied.snapshot.access != previous_access;
        use workspace::ReloadMode;
        let reload = self
            .workspace
            .as_mut()
            .and_then(workspace::Workspace::take_reload_mode)
            .filter(|_| !permissions_changed);
        let keep_compatible = reload == Some(ReloadMode::KeepCompatible);
        let retry_additions = reload == Some(ReloadMode::RetryAdditions);
        let snapshot = applied.snapshot;
        let mut recovered_selection = None;
        let mut recovered_cell = None;
        let mut recovered_tasks = std::collections::BTreeMap::new();
        let mut recovered_resources = std::collections::BTreeMap::new();
        let mut recovered_backlog = std::collections::BTreeMap::new();
        let plan = if keep_compatible || retry_additions {
            use jacaplan_core::shared_workspace::{recover_added_rows, recover_compatible_changes};
            let recovery = if retry_additions {
                recover_added_rows(
                    snapshot.access,
                    &self.saved,
                    self.session.plan(),
                    &snapshot.plan,
                )
            } else {
                recover_compatible_changes(
                    snapshot.access,
                    &self.saved,
                    self.session.plan(),
                    &snapshot.plan,
                )
                .map(Some)
            };
            match recovery {
                Ok(Some(recovered)) => {
                    recovered_selection = self
                        .selected
                        .and_then(|id| recovered.task_ids.get(&id).copied());
                    recovered_cell = self
                        .edit
                        .as_ref()
                        .and_then(|cell| recovered.task_ids.get(&cell.id).copied());
                    recovered_tasks = recovered.task_ids;
                    recovered_resources = recovered.resource_ids;
                    recovered_backlog = recovered.backlog_ids;
                    recovered.plan
                }
                Ok(None) => {
                    if let Some(workspace) = &mut self.workspace {
                        workspace.error = Some(crate::server_client::SAVE_CONFLICT.into());
                    }
                    return;
                }
                Err(error) => {
                    if let Some(workspace) = &mut self.workspace {
                        workspace.error = Some(crate::server_client::SAVE_CONFLICT.into());
                        workspace.connection_error = Some(error.to_string());
                    }
                    return;
                }
            }
        } else if let Some(submitted) = applied.submitted
            && self.session.plan() != &submitted
            && !permissions_changed
        {
            match jacaplan_core::shared_workspace::merge_plans(
                snapshot.access,
                &submitted,
                self.session.plan(),
                &snapshot.plan,
            ) {
                Ok(plan) => plan,
                Err(error) => {
                    self.saved = submitted;
                    if let Some(workspace) = &mut self.workspace {
                        workspace.error = Some(match error {
                            jacaplan_core::shared_workspace::MergeError::Conflict => {
                                crate::server_client::SAVE_CONFLICT.into()
                            }
                            error => error.to_string(),
                        });
                    }
                    return;
                }
            }
        } else {
            snapshot.plan.clone()
        };
        if permissions_changed || self.session.plan() != &plan {
            match Session::new(plan.clone()) {
                Ok(session) => {
                    self.timeline_view
                        .refresh_selection(self.session.plan(), &plan);
                    self.report_designer
                        .refresh_shared(self.session.plan(), &plan);
                    if let Some(information) = &mut self.task_information {
                        information.invalidate_preview();
                    }
                    if !permissions_changed && let Some(report) = &mut self.earned_value {
                        report.refresh(session.plan(), session.schedule());
                    }
                    if !permissions_changed && let Some(forecast) = &mut self.finish_forecast {
                        forecast.refresh(self.session.plan(), &session);
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    if !permissions_changed && let Some(timesheet) = &mut self.timesheet {
                        timesheet.refresh(&session);
                    }
                    if !permissions_changed
                        && !snapshot.access.settings.edit
                        && !(snapshot.access.reports.edit && snapshot.access.can_read_reports())
                        && self.settings.is_some()
                    {
                        self.settings =
                            Some(dialogs::Settings::new(session.plan(), session.schedule()));
                    }
                    if !permissions_changed
                        && self.new_task_row.is_some()
                        && self.session.plan().tasks.len() != session.plan().tasks.len()
                    {
                        self.scroll_to = true;
                    }
                    let resource_rows_changed = self.session.plan().resources.pool.len()
                        != session.plan().resources.pool.len();
                    self.session = session;
                    if let (Some(task), Some(cell)) = (recovered_cell, &mut self.edit) {
                        cell.id = task;
                    }
                    if let Some(task) = recovered_selection {
                        self.select(task, true);
                    }
                    self.network.invalidate();
                    self.prune_gantt_columns();
                    self.resource_view.selected = self
                        .resource_view
                        .selected
                        .map(|id| recovered_resources.get(&id).copied().unwrap_or(id))
                        .filter(|id| self.session.plan().resources.pool.contains_key(id));
                    if !permissions_changed {
                        if let Some(gap) = self
                            .new_task_row
                            .as_mut()
                            .and_then(|draft| draft.gap.as_mut())
                            && let Some(id) = recovered_tasks.get(&gap.anchor)
                        {
                            gap.anchor = *id;
                        }
                        self.resource_view
                            .table
                            .remap_resources(&recovered_resources);
                        self.resource_view
                            .table
                            .prepare_shared_refresh(resource_rows_changed);
                        self.backlog_view.remap_ids(
                            &recovered_backlog,
                            &recovered_tasks,
                            &recovered_resources,
                        );
                    }
                    if self.selected.is_some_and(|task| plan.index(task).is_none()) {
                        self.selected = plan.tasks.first().map(|task| task.id);
                    }
                }
                Err(error) => {
                    if (keep_compatible || retry_additions)
                        && let Some(workspace) = &mut self.workspace
                    {
                        workspace.error = Some(crate::server_client::SAVE_CONFLICT.into());
                    }
                    self.status = Some(error.to_string());
                    return;
                }
            }
        }
        if permissions_changed {
            self.clear_document_drafts();
            self.board_layout.cancel_chart_gesture();
            self.team_planner.cancel_drag();
        } else {
            self.refresh_shared_cell();
        }
        self.saved = snapshot.plan;
        if keep_compatible {
            let message = if self.session.plan() == &self.saved {
                "The latest shared version is loaded."
            } else {
                "Shared values kept for conflicts. Compatible edits will sync."
            };
            self.status = Some(message.into());
        }
        if !self.view_readable(self.view) {
            self.view = [
                ScheduleView::Gantt,
                ScheduleView::Resources,
                ScheduleView::Timeline,
                ScheduleView::Reports,
            ]
            .into_iter()
            .find(|view| self.view_readable(*view))
            .unwrap_or(ScheduleView::Gantt);
        }
    }

    fn clear_document_drafts(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.gantt_print = None;
            self.external_link_review = None;
            self.report = None;
            self.plan_comparison = None;
            self.spreadsheet_exchange = None;
            self.template_dialog = None;
            self.timesheet = None;
        }
        self.comment = None;
        self.categories = None;
        self.colour = None;
        self.bar_format = None;
        self.edit = None;
        self.new_task_row = None;
        self.task_information = None;
        self.resource_view = Default::default();
        self.timeline_view = Default::default();
        self.report_designer = Default::default();
        self.backlog_view = Default::default();
        self.procurement_view.reset_document();
        self.settings = None;
        self.schedule_risk = None;
        self.task_draft = None;
        self.task_splits = None;
        self.recurring_task = None;
        self.progress_update = None;
        self.move_project = None;
        self.sheet_date_prompt = None;
        self.resource_replacement = None;
        self.xml_export_review = None;
        self.prepared_plan = None;
        self.wbs_dialog = None;
        // A document switch or a permission change invalidates old comparisons.
        self.earlier_visits.clear();
        self.visit_summary = None;
        self.custom_fields = None;
        self.column_presets = None;
        self.baseline_tasks = None;
        self.baseline_comparison = None;
        self.interim_dialog = None;
        self.earned_value = None;
        self.finish_forecast = None;
        self.deletion = None;
    }

    fn collaboration_status(&mut self, ui: &mut egui::Ui) {
        let Some(workspace) = &mut self.workspace else {
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.strong("Shared project");
            for collaborator in &workspace.participants {
                let activity = match collaborator.activity.mode {
                    PresenceMode::Viewing => "viewing",
                    PresenceMode::Editing => "editing",
                };
                let target = match collaborator
                    .activity
                    .target
                    .filter(|target| target.can_view(workspace.access()))
                {
                    Some(PresenceTarget::Task { task, column }) => {
                        let label = self
                            .session
                            .plan()
                            .index(task)
                            .map(|index| self.session.plan().tasks[index].name.as_str())
                            .unwrap_or("Task");
                        column.map_or_else(
                            || label.to_owned(),
                            |column| {
                                format!(
                                    "{label} · {}",
                                    presence_column_name(self.session.plan(), column)
                                )
                            },
                        )
                    }
                    Some(PresenceTarget::Booking { task, resource }) => {
                        presence_booking_label(self.session.plan(), task, resource)
                    }
                    Some(PresenceTarget::Assignment {
                        task,
                        resource,
                        field,
                    }) => {
                        format!(
                            "{} · {}",
                            presence_booking_label(self.session.plan(), task, Some(resource)),
                            presence_assignment_label(field),
                        )
                    }
                    Some(PresenceTarget::TaskUsage { task, field }) => {
                        use jacaplan_core::server_api::PresenceUsageField;
                        let plan = self.session.plan();
                        let task = plan
                            .index(task)
                            .map_or("Task", |row| plan.tasks[row].name.as_str());
                        let column = presence_column_name(plan, field.task_column());
                        if let PresenceUsageField::PlannedWork(date, days) = field {
                            format!("{task} · {column} · {}", presence_work_period(date, days))
                        } else {
                            format!("{task} · {column}")
                        }
                    }
                    Some(PresenceTarget::Backlog { item }) => {
                        self.session.plan().backlog.item(item).map_or_else(
                            || String::from("Backlog item"),
                            |item| item.details.title.clone(),
                        )
                    }
                    Some(PresenceTarget::Resource { resource, field }) => {
                        let plan = self.session.plan();
                        let name = plan
                            .resources
                            .pool
                            .get(&resource)
                            .map_or("Resource", |resource| resource.name.as_str());
                        field.map_or_else(
                            || name.to_owned(),
                            |field| format!("{name} · {}", presence_resource_label(plan, field)),
                        )
                    }
                    Some(PresenceTarget::Timeline { index, task }) => {
                        presence_timeline_label(self.session.plan(), index, task)
                    }
                    Some(PresenceTarget::Report { index, page, item }) => {
                        presence_report_label(self.session.plan(), index, page, item)
                    }
                    None => String::new(),
                };
                let label = if target.is_empty() {
                    format!("{} is {activity}", collaborator.display_name)
                } else {
                    format!("{} is {activity} · {target}", collaborator.display_name)
                };
                ui.label(label);
            }
            if let Some(error) = &workspace.error {
                ui.label(error);
                if error == crate::server_client::SAVE_CONFLICT {
                    ui.label("Use shared values for conflicts and retry the remaining edits.");
                    if ui.button("Keep compatible edits").clicked() {
                        workspace.reload(ui.ctx(), workspace::ReloadMode::KeepCompatible);
                    }
                    if ui.button("Discard unsaved edit and reload").clicked() {
                        workspace.reload(ui.ctx(), workspace::ReloadMode::Replace);
                    }
                }
            }
            if let Some(error) = &workspace.connection_error {
                ui.label(error);
            }
            if workspace.waiting_to_retry_save() {
                ui.label("Your edits will sync when the connection returns.");
            }
        });
        self.shared_cell_conflict(ui);
        if self.resource_view.table.show_shared_conflict(ui) {
            self.finish_table_edit();
        }
    }

    fn shared_cell_conflict(&mut self, ui: &mut egui::Ui) {
        let Some(editor) = &self.edit else { return };
        let current = self.current_shared_cell(editor);
        if !editor.conflicts_with(current.as_deref()) {
            return;
        }
        match workspace::draft_conflict_controls(ui, &editor.text, current.as_deref()) {
            Some(workspace::DraftChoice::Discard) => self.edit = None,
            Some(workspace::DraftChoice::Keep) => {
                if let Some(current) = current
                    && let Some(editor) = &mut self.edit
                {
                    editor.original = current;
                    self.finish_edit();
                }
            }
            None => {}
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn draw(&mut self, ctx: &Context, frame: Option<&eframe::Frame>) {
        self.draw_editor(ctx, frame);
        if self.walkthrough.is_some() {
            return;
        }
        let requested = about::show(ctx, &mut self.help);
        if (!requested && !self.offer_walkthrough)
            || self.modal_open()
            || self.crash_report.is_some()
            || ctx.input(|i| i.viewport().close_requested())
        {
            return;
        }
        if requested || walkthrough::invite(ctx, &mut self.offer_walkthrough) {
            self.offer_walkthrough = false;
            self.walkthrough = Some(Box::new(walkthrough::Walkthrough::new(ctx)));
            ctx.request_repaint();
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn draw_editor(&mut self, ctx: &Context, frame: Option<&eframe::Frame>) {
        #[cfg(target_os = "macos")]
        if macos_quit::take_request() {
            self.request_app_quit(ctx);
        }
        #[cfg(target_os = "linux")]
        if self.handle_termination(ctx) {
            return;
        }
        self.updates.tick(ctx);
        let close_requested = ctx.input(|input| input.viewport().close_requested());
        let installing_update = close_requested && self.updates.keep_open_during_install(ctx);
        if let Some(report) = &mut self.crash_report {
            titlebar::show(ctx, "JacaPlan", &self.updates, |ui| {
                ui.available_rect_before_wrap()
            });
            if let Some(choice) = report.show(ctx) {
                let report = self.crash_report.take().unwrap();
                if choice == crash_report::Choice::Discard
                    && let Err(error) = report.discard()
                {
                    self.error = Some(format!("Could not discard the crash log. {error}"));
                }
                ctx.request_repaint();
            }
            self.show_updates(ctx);
            self.update_window_title(ctx);
            return;
        }
        self.sync_workspace(ctx);
        if let Some(result) = workspace::poll(&mut self.shared_export) {
            match result {
                Ok(()) => self.status = Some("Shared project exported.".into()),
                Err(error) => self.error = Some(error),
            }
        }
        // Closing the main window always goes through the original document's
        // save/close guards. Only the practice editor sees tutorial input.
        if close_requested {
            self.walkthrough = None;
        }
        if let Some(tour) = &mut self.walkthrough {
            if tour.show(ctx, frame) {
                self.walkthrough = None;
                locale::set(self.session.plan());
                ctx.request_repaint();
            }
            self.update_window_title(ctx);
            self.sync_recovery(ctx);
            return;
        }
        locale::set(self.session.plan());
        if self.draw_shared_links(ctx) || self.show_master(ctx, frame) {
            self.show_updates(ctx);
            self.update_window_title(ctx);
            if let Some(workspace) = &self.workspace {
                workspace.request_presence_repaint(ctx, self.workspace_activity(ctx));
            }
            self.sync_recovery(ctx);
            return;
        }
        if close_requested && !installing_update && !self.close_allowed && self.dirty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.switch(Switch::Close, ctx, frame);
        }
        self.draw_planner(ctx, frame, None);
        let shared_projects::EditorUpdates {
            signed_out,
            deleted_project,
            editor,
        } = self.shared_projects.show(ctx);
        let open_project_deleted = deleted_project.is_some_and(|deleted| {
            self.workspace.as_ref().is_some_and(|workspace| {
                let open = workspace.connection();
                open.project == deleted.project && open.server.address() == deleted.server.address()
            })
        });
        if (signed_out || open_project_deleted)
            && let Some(workspace) = self.workspace.take()
        {
            if signed_out && !open_project_deleted {
                workspace.leave();
            }
            self.load(Plan::new("Untitled plan", Local::now().date_naive()), None);
        }
        if let Some((connection, snapshot)) = editor {
            self.open_workspace(ctx, connection, snapshot);
        }
        self.update_window_title(ctx);
        if let Some(workspace) = &self.workspace {
            workspace.request_presence_repaint(ctx, self.workspace_activity(ctx));
        }
        self.sync_recovery(ctx);
    }

    fn draw_planner(
        &mut self,
        ctx: &Context,
        frame: Option<&eframe::Frame>,
        guide: Option<&mut walkthrough::Guide>,
    ) {
        let practice = guide.is_some();
        if let Some(guide) = guide
            && guide.show(self, ctx)
        {
            return;
        }
        self.planner_keyboard(ctx, frame, practice);
        if practice {
            // Popups and modal backdrops use the whole screen by default,
            // including the guide. Give them the same bounds as the planner
            // while keeping the original pointer coordinate system.
            let planner = ctx.available_rect();
            let screen = ctx.input_mut(|i| std::mem::replace(&mut i.screen_rect, planner));
            self.draw_plan_body(ctx, frame);
            ctx.input_mut(|i| i.screen_rect = screen);
        } else {
            self.toolbar(ctx, frame);
            self.draw_plan_body(ctx, frame);
        }
    }

    fn planner_keyboard(&mut self, ctx: &Context, frame: Option<&eframe::Frame>, practice: bool) {
        if !self.offer_walkthrough && !self.shared_projects_open() && self.help.is_none() {
            self.refresh_gantt_usage_focus(ctx);
            self.keyboard(ctx, frame, practice);
        }
    }

    fn draw_plan_body(&mut self, ctx: &Context, frame: Option<&eframe::Frame>) {
        let palette = Palette::current(ctx);
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(palette.surface)
                    .inner_margin(egui::Margin {
                        left: 20,
                        right: 20,
                        top: 4,
                        bottom: 14,
                    }),
            )
            .show(ctx, |ui| {
                self.collaboration_status(ui);
                self.schedule_tools(ui);
                if let Some(status) = &self.status {
                    ui.weak(status);
                }
                ui.add_space(5.0);
                if !self.view_readable(self.view) {
                    ui.weak("Your permissions do not allow viewing this area.");
                    return;
                }
                match self.view {
                    ScheduleView::Gantt => self.gantt_with_usage(ui),
                    ScheduleView::Timeline => self.show_timeline(ui),
                    ScheduleView::Calendar => self.show_calendar(ui),
                    ScheduleView::Reports => self.show_report_designer(ui, frame),
                    ScheduleView::Backlog => self.show_backlog(ui),
                    ScheduleView::Procurement => self.show_procurement(ui),
                    ScheduleView::Resources
                        if self.resource_view.page == resources::ResourcePage::Graph =>
                    {
                        self.resource_graph(ui)
                    }
                    ScheduleView::Resources => self.resource_sheet(ui),
                    ScheduleView::TaskUsage => self.task_usage(ui),
                    ScheduleView::TeamPlanner => self.team_planner(ui),
                    ScheduleView::Network => {
                        let access = self.project_access();
                        let highlights = workspace::TaskHighlights::new(self.workspace.as_ref());
                        match self.network.show(
                            ui,
                            self.session.plan(),
                            self.session.schedule(),
                            &mut self.selected,
                            access,
                            &highlights,
                        ) {
                            Some(network::Action::Inspect(id)) => {
                                self.open_task_information(id, ctx)
                            }
                            Some(network::Action::Block(action)) => self.run_block_action(action),
                            Some(network::Action::Delete(tasks)) => {
                                self.confirm_task_deletions(tasks)
                            }
                            Some(network::Action::AddTimeBlock(after)) => {
                                self.add_time_block_after(after)
                            }
                            Some(network::Action::Create {
                                position,
                                milestone,
                            }) => {
                                self.task_draft =
                                    Some(dialogs::TaskDraft::on_network(position, milestone));
                            }
                            Some(network::Action::Dependency(command)) => {
                                if self.command(*command) {
                                    self.network.finish_dependency_edit();
                                }
                            }
                            None => {}
                        }
                    }
                }
            });
        #[cfg(not(target_arch = "wasm32"))]
        self.xml_import_dialog(ctx);
        #[cfg(not(target_arch = "wasm32"))]
        self.xml_export_dialog(ctx, frame);
        self.show_progress_update(ctx);
        self.show_move_project(ctx);
        self.show_sheet_date_prompt(ctx);
        #[cfg(not(target_arch = "wasm32"))]
        self.show_gantt_print(ctx, frame);
        self.show_resource_replacement(ctx);
        #[cfg(not(target_arch = "wasm32"))]
        self.show_spreadsheet_exchange(ctx, frame);
        self.show_wbs_dialog(ctx);
        #[cfg(not(target_arch = "wasm32"))]
        self.show_project_templates(ctx, frame);
        #[cfg(not(target_arch = "wasm32"))]
        self.show_plan_comparison(ctx, frame);
        self.show_visit_summary(ctx);
        #[cfg(not(target_arch = "wasm32"))]
        self.show_external_links(ctx, frame);
        self.dialogs(ctx, frame);
        #[cfg(not(target_arch = "wasm32"))]
        self.show_updates(ctx);
        self.show_task_information(ctx);
        self.timeline_dialog(ctx);
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &Context, input: &mut egui::RawInput) {
        if let Some(bridge) = &mut self.live_desktop {
            bridge.receive(ctx, input);
        }
        self.route_popup_input(ctx, input);
        titlebar::resize_input(ctx, input);
    }

    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        #[cfg(target_os = "linux")]
        if let Some(updates) = &self.desktop_theme {
            theme::linux::apply(ctx, updates);
        }
        if let Some(bridge) = &mut self.live_desktop {
            bridge.controls(ctx);
        }
        let request = self
            .live_desktop
            .as_mut()
            .and_then(live_desktop::Bridge::take);
        let reply = request.and_then(|request| self.process_live_request(ctx, request));
        self.draw(ctx, Some(frame));
        titlebar::resize_cursor(ctx);
        if let Some(message) = table::columns::take_error(ctx) {
            self.status = Some(message);
        }
        if let Some(preferences) = &mut self.gantt_preferences
            && let Err(error) = preferences.update(&self.board_layout, self.session.plan())
        {
            self.status = Some(format!("Could not save Gantt layout preferences. {error}"));
        }
        if let Some(bridge) = &mut self.live_desktop {
            bridge.after_draw(ctx);
        }
        if let Some(reply) = reply {
            self.reply_live_state(reply);
        }
    }
}

fn presence_booking_label(
    plan: &Plan,
    task: TaskId,
    resource: Option<jacaplan_core::ResourceId>,
) -> String {
    let task = plan
        .index(task)
        .map_or("Task", |row| plan.tasks[row].name.as_str());
    let resource = resource.map_or("Unassigned", |id| {
        plan.resources
            .pool
            .get(&id)
            .map_or("Resource", |resource| resource.name.as_str())
    });
    format!("{task} · {resource}")
}

fn presence_timeline_label(plan: &Plan, index: u32, task: Option<TaskId>) -> String {
    let Some(timeline) = plan.timeline.get(index as usize) else {
        return "Timeline".into();
    };
    if let Some(task) = task.filter(|id| timeline.entries.contains_key(id))
        && let Some(row) = plan.index(task)
    {
        return format!("{} · {}", timeline.name, plan.tasks[row].name);
    }
    timeline.name.clone()
}

fn presence_report_label(plan: &Plan, index: u32, page: Option<u32>, item: Option<u32>) -> String {
    let Some(report) = plan.reports.get(index as usize) else {
        return "Report".into();
    };
    let Some(page_index) = page.filter(|&index| (index as usize) < report.pages.len()) else {
        return report.name.clone();
    };
    let label = format!("{} · Page {}", report.name, page_index as usize + 1);
    if let Some(item_index) = item
        && let Some(block) = report.pages[page_index as usize]
            .blocks
            .get(item_index as usize)
    {
        if block.title.trim().is_empty() {
            return format!("{label} · Section {}", item_index as usize + 1);
        }
        return format!("{label} · {}", block.title);
    }
    label
}

fn presence_assignment_label(field: jacaplan_core::server_api::PresenceAssignmentField) -> String {
    use jacaplan_core::server_api::PresenceAssignmentField as Field;
    let (label, date) = match field {
        Field::Amount => ("Assignment amount", None),
        Field::RateTable => ("Rate table", None),
        Field::Contour => ("Work contour", None),
        Field::PlannedWork(date, days) => {
            return format!("Planned work · {}", presence_work_period(date, days));
        }
        Field::Remaining => ("Remaining work", None),
        Field::Overtime => ("Overtime work", None),
        Field::Actual(date, false) => ("Actual work", Some(date)),
        Field::Actual(date, true) => ("Actual overtime work", Some(date)),
        Field::ActualCost(date) => ("Actual cost", date),
        Field::ActualOvertimeCost => ("Actual overtime cost", None),
        Field::CompletedActualCost(date) => ("Completed actual cost", date),
        Field::PlannedHour(hour) => ("Hourly planned work", Some(hour.date())),
        Field::ActualHour(hour, false) => ("Hourly actual work", Some(hour.date())),
        Field::ActualHour(hour, true) => ("Hourly actual overtime", Some(hour.date())),
    };
    date.map_or_else(
        || label.to_owned(),
        |date| format!("{label} · {}", date.format("%d %b %Y")),
    )
}

fn presence_resource_label(
    plan: &Plan,
    field: jacaplan_core::server_api::PresenceResourceField,
) -> &str {
    use jacaplan_core::server_api::PresenceResourceField as Field;
    match field {
        Field::Name => "Name",
        Field::Kind => "Type",
        Field::Group => "Group",
        Field::MaterialLabel => "Material unit",
        Field::MaxUnits => "Max units",
        Field::StandardRate => "Standard rate",
        Field::OvertimeRate => "Overtime rate",
        Field::CostPerUse => "Cost per use",
        Field::Accrual => "Accrual",
        Field::BaseCalendar => "Base calendar",
        Field::Custom(field) => plan
            .custom_fields
            .get(&field)
            .map_or("Custom field", |field| field.definition.name.as_str()),
    }
}

fn presence_work_period(date: NaiveDate, days: u16) -> String {
    let label = date.format("%d %b %Y");
    if days > 1 {
        format!("{label} · {days} days")
    } else {
        label.to_string()
    }
}

fn presence_column_name(plan: &Plan, column: PresenceTaskColumn) -> &str {
    match column {
        PresenceTaskColumn::Name => "Name",
        PresenceTaskColumn::Duration => "Duration",
        PresenceTaskColumn::Start => "Start",
        PresenceTaskColumn::Finish => "Finish",
        PresenceTaskColumn::Predecessors => "Predecessors",
        PresenceTaskColumn::Progress => "Progress",
        PresenceTaskColumn::Resources => "Resources",
        PresenceTaskColumn::Field(field) => gantt_fields::label(field),
        PresenceTaskColumn::Custom(field) => plan
            .custom_fields
            .get(&field)
            .map_or("Custom field", |field| field.definition.name.as_str()),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn file_dialog(frame: Option<&eframe::Frame>) -> rfd::FileDialog {
    let dialog = rfd::FileDialog::new();
    match frame {
        Some(frame) => dialog.set_parent(frame),
        None => dialog,
    }
}

fn with_extension(path: PathBuf, extension: &str) -> PathBuf {
    if Path::new(&path).extension().is_none() {
        path.with_extension(extension)
    } else {
        path
    }
}

/// Read a typed date and time in the project's format or ISO 8601.
fn parse_task_datetime(input: &str) -> Result<NaiveDateTime, String> {
    let locale = locale::get();
    locale
        .parse_date_time_near(input, locale::project_reference())
        .ok_or_else(|| format!("Use {}.", locale.date_time_pattern()))
}

fn task_cell_editable(plan: &Plan, index: usize, column: Column) -> bool {
    let id = plan.tasks[index].id;
    match column {
        Column::Custom(field) => !plan.is_calculated_custom_value(field, id.0),
        Column::Resources => gantt_fields::has_resource_editor(plan, index),
        Column::Field(field) => gantt_fields::editable(plan, index, field),
        Column::Name | Column::Predecessors => true,
        _ => {
            !plan.is_summary(index)
                || plan
                    .manual_schedule(id)
                    .is_some_and(|manual| manual_cell_text(manual, column).is_some())
        }
    }
}

fn task_cell_text(plan: &Plan, task: &Task, timing: &Timing, column: Column) -> String {
    if let Some(manual) = plan.manual_schedule(task.id)
        && let Some(value) = manual_cell_text(manual, column)
    {
        if column == Column::Duration
            && timing.estimated
            && manual.task_duration().is_some()
            && !value.trim_end().ends_with('?')
        {
            return format!("{value}?");
        }
        return value.to_owned();
    }
    match column {
        Column::Name => task.name.clone(),
        Column::Duration => task_grid_duration(task, timing)
            .display_with_units(plan.work_time_units)
            .to_string(),
        Column::Start | Column::Finish if !timing.scheduled => String::new(),
        Column::Start | Column::Finish => {
            let point = if column == Column::Start {
                timing.start
            } else {
                timing.finish
            };
            locale::get().input_date_time(point.datetime())
        }
        Column::Predecessors => predecessor_text(plan, task),
        Column::Progress => format!("{}%", timing.percent_complete),
        Column::Resources => gantt_fields::resource_text(plan, task.id, true),
        Column::Custom(_) | Column::Field(_) => {
            unreachable!("this column requires the full schedule")
        }
    }
}

fn task_grid_duration(task: &Task, timing: &Timing) -> TaskDuration {
    if timing.scheduled {
        timing.duration_input()
    } else {
        task.duration_input()
    }
}

fn task_cell_command(
    plan: &Plan,
    rows: &[Timing],
    row: usize,
    column: Column,
    text: &str,
    current: &str,
) -> Result<Option<Command>, String> {
    let task = &plan.tasks[row];
    let timing = &rows[row];
    let dates = locale::DateInput::near(plan, rows, row);
    let id = task.id;
    let trimmed = text.trim();
    if let Some(mut manual) = plan.manual_schedule(id).cloned()
        && edit_manual_cell(&mut manual, column, trimmed, plan.work_time_units, dates)
    {
        return Ok(Some(Command::SetManualSchedule {
            id,
            schedule: Some(manual),
        }));
    }
    let unchanged = match column {
        Column::Custom(_) => text == current,
        _ => trimmed == current,
    };
    if unchanged {
        return Ok(None);
    }
    let command = match column {
        Column::Custom(field) => Command::SetCustomFieldValue {
            field,
            row: id.0,
            value: dates.custom_value(field, text)?,
        },
        Column::Resources | Column::Field(_) => {
            return Err("Edit this field from the Gantt table.".into());
        }
        Column::Progress => Command::SetTaskProgress {
            id,
            edit: jacaplan_core::TaskProgressEdit::Percent(parse_progress(trimmed)?),
        },
        Column::Start | Column::Finish => {
            let finish = column == Column::Finish;
            let point = if finish { timing.finish } else { timing.start };
            Command::SetGanttDate {
                id,
                finish,
                at: dates.gantt(trimmed, point.time)?,
            }
        }
        Column::Name | Column::Duration | Column::Predecessors => {
            let name = if column == Column::Name {
                trimmed.to_owned()
            } else {
                task.name.clone()
            };
            let duration = if column == Column::Duration {
                let input = parse_task_duration(trimmed, plan.work_time_units)?;
                let original = task_grid_duration(task, timing);
                (input.length != original.length
                    || input.basis != original.basis
                    || input.estimated != Some(timing.estimated))
                .then_some(input)
            } else {
                None
            };
            let predecessors = if column == Column::Predecessors {
                parse_predecessors(trimmed, plan.work_time_units)?
            } else {
                plan.dependencies(task).collect()
            };
            Command::EditLinked {
                id,
                name,
                duration,
                predecessors,
                dates: None,
            }
        }
    };
    Ok(Some(command))
}

fn parse_duration(text: &str, units: jacaplan_core::WorkTimeUnits) -> Result<WorkDuration, String> {
    units.parse_work(text).map_err(|error| error.to_string())
}

fn parse_task_duration(
    text: &str,
    units: jacaplan_core::WorkTimeUnits,
) -> Result<TaskDuration, String> {
    TaskDuration::parse_task_entry(text, units)
        .map_err(|error| format!("{error} Add a single ? to mark an estimate."))
}

fn manual_cell_text(manual: &ManualSchedule, column: Column) -> Option<&str> {
    match column {
        Column::Start => Some(&manual.start),
        Column::Finish => Some(&manual.finish),
        Column::Duration => Some(&manual.duration),
        _ => None,
    }
}

fn manual_duration_input(value: &str, units: jacaplan_core::WorkTimeUnits) -> String {
    if units.is_default() {
        return value.to_owned();
    }
    match TaskDuration::parse_task_entry(value, units) {
        Ok(duration) if duration.basis.is_working() => {
            let suffix = if duration.estimated == Some(true) {
                "?"
            } else {
                ""
            };
            format!("{}m{suffix}", duration.length.minutes())
        }
        _ => value.to_owned(),
    }
}

fn edit_manual_cell(
    manual: &mut ManualSchedule,
    column: Column,
    value: &str,
    units: jacaplan_core::WorkTimeUnits,
    dates: locale::DateInput<'_>,
) -> bool {
    match column {
        Column::Start => manual.start = dates.manual_text(value),
        Column::Finish => manual.finish = dates.manual_text(value),
        Column::Duration => {
            if manual.duration != value {
                manual.duration = manual_duration_input(value, units);
                if manual.task_duration().is_some() && manual.date(false).is_some() {
                    manual.finish.clear();
                }
            }
        }
        _ => return false,
    }
    true
}

fn parse_progress(text: &str) -> Result<Option<u8>, String> {
    if text.trim().is_empty() || text.eq_ignore_ascii_case("auto") {
        return Ok(None);
    }
    text.trim_end_matches('%').trim().parse::<u8>().ok().filter(|&value| value <= 100)
        .map(Some).ok_or_else(|| "Enter a whole percentage from 0 to 100, or clear the cell to derive progress from actuals.".into())
}

fn parse_predecessors(
    text: &str,
    units: jacaplan_core::WorkTimeUnits,
) -> Result<Vec<Dependency>, String> {
    text.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|part| !part.is_empty())
        .map(|part| Dependency::parse_with_units(part.trim_start_matches('#'), units))
        .collect()
}

fn gantt_predecessor_text(session: &Session, task: &Task) -> String {
    let mut text = predecessor_text(session.plan(), task);
    let bom = procurement_view::bom_label(session.schedule().procurement.required_numbers(task.id));
    if !bom.is_empty() {
        if !text.is_empty() {
            text.push_str("; ");
        }
        text.push_str(&bom);
    }
    text
}

/// Resolve outline numbers once at entry. Only stable item IDs are stored.
fn parse_gantt_predecessors(
    session: &Session,
    task: TaskId,
    text: &str,
) -> Result<(Vec<Dependency>, Option<Command>), String> {
    let plan = session.plan();
    let text = text.trim();
    let mut items = BTreeSet::new();
    let tasks = if let Some((prefix, rest)) = text.split_once('[') {
        let syntax = "Enter BOM[1.1, 3] or combine task IDs and items as 3, 5; BOM[1.1, 3].";
        let (tasks, marker) = prefix.split_once(';').unwrap_or(("", prefix));
        if !marker.trim().eq_ignore_ascii_case("BOM")
            || (prefix.contains(';') && tasks.trim().is_empty())
        {
            return Err(syntax.into());
        }
        let numbers = rest.strip_suffix(']').ok_or(syntax)?;
        let lookup: std::collections::HashMap<_, _> = session
            .schedule()
            .procurement
            .bom_numbers
            .iter()
            .zip(plan.procurement.items())
            .map(|(number, item)| (number.as_str(), item.id))
            .collect();
        for number in numbers.split(',').map(str::trim) {
            if number.is_empty() {
                return Err(syntax.into());
            }
            let id = lookup.get(number).ok_or_else(|| {
                format!("BOM item {number} does not exist. Check the BOM column in Procurement.")
            })?;
            items.insert(*id);
        }
        tasks
    } else {
        text
    };
    let predecessors = parse_predecessors(tasks, plan.work_time_units)?;
    let purchase = (items != plan.procurement.required_for(task)).then_some(Command::Procurement(
        jacaplan_core::procurement::Edit::Require { task, items },
    ));
    Ok((predecessors, purchase))
}

fn predecessor_text(plan: &Plan, task: &Task) -> String {
    plan.dependencies(task)
        .map(|link| link.display_with_units(plan.work_time_units).to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

fn baseline_variance(
    plan: &Plan,
    schedule: &Schedule,
    baseline: &Baseline,
    timing: &Timing,
) -> String {
    if !timing.scheduled {
        return "This task has no current schedule to compare".into();
    }
    let Some(row) = baseline.tasks.get(&timing.task) else {
        return "This task has no saved baseline".into();
    };
    let (work, cost) = schedule
        .resources
        .task_totals
        .get(&timing.task)
        .copied()
        .unwrap_or_default();
    let work_change = |current: WorkDuration, base: WorkDuration| {
        let sign = variance_sign(current.cmp(&base));
        format!(
            "{sign}{}",
            WorkDuration::from_minutes(current.minutes().abs_diff(base.minutes()))
                .display_with_units(plan.work_time_units)
        )
    };
    let currency = &plan.resources.currency;
    let cost = if *currency == baseline.currency {
        format!(
            "{}{}",
            variance_sign(cost.cmp(&row.usage.cost)),
            resources::money(cost.abs_diff(row.usage.cost), currency)
        )
    } else {
        format!(
            "{} vs {}",
            resources::money(cost, currency),
            resources::money(row.usage.cost, &baseline.currency)
        )
    };
    format!(
        "Start {}   ·   Finish {}   ·   Duration {}   ·   Work {}   ·   Cost {cost}",
        date_variance(Some(timing.start.datetime()), row.start),
        date_variance(Some(timing.finish.datetime()), row.finish),
        duration_variance(timing.duration, row.duration),
        work_change(work, row.usage.work)
    )
}

fn duration_variance(current: WorkDuration, saved: WorkDuration) -> String {
    format!(
        "{}{}m",
        variance_sign(current.cmp(&saved)),
        current.minutes().abs_diff(saved.minutes())
    )
}

fn interim_variance(plan: &Plan, timing: &Timing, saved: Option<InterimDates>) -> String {
    let Some(saved) = saved else {
        return "This task has no saved interim dates".into();
    };
    let current = |finish: bool| {
        if timing.scheduled {
            Some(if finish { timing.finish } else { timing.start }.datetime())
        } else {
            plan.manual_schedule(timing.task)
                .filter(|_| timing.active)
                .and_then(|manual| manual.date(finish))
        }
    };
    let date = |saved: Option<NaiveDateTime>, finish| {
        saved.map_or_else(
            || "—".into(),
            |value| {
                format!(
                    "{} ({})",
                    locale::get().date_time(value),
                    date_variance(current(finish), saved)
                )
            },
        )
    };
    format!(
        "Start {}   ·   Finish {}",
        date(saved.start, false),
        date(saved.finish, true)
    )
}

fn date_variance(current: Option<NaiveDateTime>, saved: Option<NaiveDateTime>) -> String {
    let Some((current, saved)) = current.zip(saved) else {
        return "—".into();
    };
    let minutes = (current - saved).num_minutes();
    let absolute = minutes.unsigned_abs();
    let sign = variance_sign(minutes.cmp(&0));
    let (days, hours, mins) = (absolute / 1440, absolute % 1440 / 60, absolute % 60);
    if days > 0 {
        format!("{sign}{days}d {hours:02}h {mins:02}m")
    } else if hours > 0 && mins == 0 {
        format!("{sign}{hours}h")
    } else {
        format!("{sign}{absolute}m")
    }
}

fn variance_sign(order: std::cmp::Ordering) -> &'static str {
    match order {
        std::cmp::Ordering::Less => "−",
        std::cmp::Ordering::Equal => "",
        std::cmp::Ordering::Greater => "+",
    }
}

#[cfg(test)]
mod tests;
