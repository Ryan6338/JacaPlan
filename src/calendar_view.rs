use crate::{App, ScheduleView, dialogs::TaskDraft, menu, theme::Palette};
use chrono::{Datelike, Days, Local, Months, NaiveDate};
use eframe::egui::{
    self, Align2, FontId, Id, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind, Ui,
    WidgetInfo, WidgetType, pos2, vec2,
};
use jacaplan_core::{
    CALENDAR_DAY, CalendarStyle, CalendarWeek, Command, Dependency, GanttFilter, GanttView, Plan,
    ResourceId, Schedule, TaskId, calendar_weeks,
};
use jacaplan_formats::reports::CalendarPdf;
#[cfg(not(target_arch = "wasm32"))]
use jacaplan_formats::reports::save_calendar_pdf;
use std::{collections::BTreeSet, ops::RangeInclusive};

const DATE_HEIGHT: f32 = 27.0;
const BAR_HEIGHT: f32 = 24.0;
const OVERFLOW_HEIGHT: f32 = 20.0;

#[derive(Default)]
pub(super) struct CalendarView {
    focus: Option<NaiveDate>,
    date_input: String,
    date_error: bool,
    pub(super) week: bool,
    expand: bool,
    pub(super) link_mode: bool,
    agenda: Option<NaiveDate>,
    print: Option<PrintDraft>,
    resource: Option<ResourceId>,
    filter: GanttView,
}

impl CalendarView {
    pub(super) fn dragging_task(ctx: &egui::Context) -> Option<TaskId> {
        egui::DragAndDrop::payload::<Drag>(ctx).map(|drag| drag.task)
    }

    pub(super) fn has_dialog(&self) -> bool {
        self.agenda.is_some() || self.print.is_some()
    }

    fn set_focus(&mut self, date: NaiveDate) {
        self.focus = Some(date);
        self.date_input = date.to_string();
        self.date_error = false;
    }

    fn window(&self, focus: NaiveDate, style: CalendarStyle) -> Option<RangeInclusive<NaiveDate>> {
        let (first, last) = if self.week {
            let start = style.week_start(focus)?;
            (start, start.checked_add_days(Days::new(6))?)
        } else {
            let month = focus.with_day(1)?;
            let last = month.checked_add_months(Months::new(1))?.pred_opt()?;
            (
                style.week_start(month)?,
                style.week_start(last)?.checked_add_days(Days::new(6))?,
            )
        };
        Some(
            first.max(NaiveDate::from_ymd_opt(1, 1, 1).unwrap())
                ..=last.min(NaiveDate::from_ymd_opt(9999, 12, 31).unwrap()),
        )
    }
}

struct PrintDraft {
    from: String,
    through: String,
    weeks: u8,
    error: Option<String>,
}

impl PrintDraft {
    fn options(
        &self,
        resource: Option<ResourceId>,
        input: crate::locale::DateInput<'_>,
    ) -> Result<CalendarPdf, &'static str> {
        let from = input
            .date(&self.from)
            .ok_or("Enter a start date such as 25 Jan or 2026-01-25.")?;
        let through = input
            .date(&self.through)
            .ok_or("Enter a finish date such as 25 Jan or 2026-01-25.")?;
        if from > through
            || !(1..=9999).contains(&from.year())
            || !(1..=9999).contains(&through.year())
        {
            return Err("Choose an ordered range of valid dates.");
        }
        Ok(CalendarPdf {
            from,
            through,
            weeks_per_page: self.weeks,
            resource,
        })
    }
}

#[derive(Clone, Copy)]
struct Drag {
    task: TaskId,
    date: NaiveDate,
    link: bool,
}

enum Action {
    Add(NaiveDate, bool),
    Agenda(NaiveDate),
    CloseAgenda,
    Select(TaskId),
    Inspect(TaskId),
    Gantt(TaskId),
    Move(Drag, NaiveDate),
    Link(TaskId, TaskId),
}

impl App {
    pub(super) fn calendar_focus(&self) -> NaiveDate {
        self.calendar_view.focus.unwrap_or_else(|| {
            self.session
                .schedule()
                .start
                .map_or(self.session.plan().start, |point| point.date)
        })
    }

    pub(super) fn add_calendar_task(&mut self, date: NaiveDate, milestone: bool) {
        let start = date.and_hms_opt(8, 0, 0).unwrap();
        self.task_draft = Some(TaskDraft::on_calendar(start, milestone));
    }

    pub(super) fn calendar_tools(&mut self, ui: &mut Ui) {
        let access = self.project_access();
        let tasks = access.tasks.read && access.tasks.edit;
        let settings = access.settings.read && access.settings.edit;
        ui.add_enabled_ui(tasks, |ui| self.add_task_tools(ui));
        if ui
            .add_enabled_ui(tasks, |ui| {
                menu::toggle(ui, "Link tasks", self.calendar_view.link_mode)
            })
            .inner
            .on_hover_text("Drag a predecessor onto its successor to create a finish-to-start link")
            .clicked()
        {
            self.calendar_view.link_mode = !self.calendar_view.link_mode;
        }
        let mut style = self.session.plan().calendar_style;
        menu::dropdown(ui, "Calendar format", 211.0, true, |ui| {
            ui.add_enabled_ui(settings, |ui| {
                menu::check(ui, &mut style.weekdays_only, "Monday through Friday")
            });
            ui.add_enabled_ui(settings, |ui| {
                menu::check(ui, &mut style.sunday_first, "Start weeks on Sunday")
            });
            menu::check(ui, &mut self.calendar_view.expand, "Show all task rows");
            menu::divider(ui);
            ui.add_enabled_ui(settings, |ui| {
                menu::check(ui, &mut style.show_tasks, "Tasks")
            });
            ui.add_enabled_ui(settings, |ui| {
                menu::check(ui, &mut style.show_summaries, "Summary tasks")
            });
            ui.add_enabled_ui(settings, |ui| {
                menu::check(ui, &mut style.show_milestones, "Milestones")
            });
            ui.add_enabled_ui(settings, |ui| {
                menu::check(ui, &mut style.show_splits, "Show split gaps")
            });
            ui.add_enabled_ui(settings, |ui| {
                menu::check(ui, &mut style.round_bars, "Round bars to full days")
            });
            menu::divider(ui);
            ui.add_enabled_ui(settings, |ui| {
                menu::check(ui, &mut style.show_resources, "Resource names")
            });
            ui.add_enabled_ui(settings, |ui| {
                menu::check(ui, &mut style.show_progress, "Percent complete")
            });
            ui.add_enabled_ui(settings, |ui| {
                menu::check(ui, &mut style.show_duration, "Duration")
            });
        });
        if style != self.session.plan().calendar_style {
            self.command(Command::SetCalendarStyle(style));
        }
        #[cfg(not(target_arch = "wasm32"))]
        if menu::command(ui, "Export calendar PDF…", access.can_read_schedule()).clicked()
            && let Some(window) = self.calendar_view.window(self.calendar_focus(), style)
        {
            self.calendar_view.print = Some(PrintDraft {
                from: window.start().to_string(),
                through: window.end().to_string(),
                weeks: if self.calendar_view.week { 1 } else { 6 },
                error: None,
            });
        }
    }

    fn calendar_controls(&mut self, ui: &mut Ui, today: NaiveDate) {
        let focus = self.calendar_focus();
        let plan = self.session.plan();
        let project_start = self
            .session
            .schedule()
            .start
            .map_or(plan.start, |point| point.date);
        let selected = self
            .selected
            .and_then(|task| plan.index(task))
            .map(|index| &self.session.schedule().rows[index])
            .filter(|timing| timing.scheduled)
            .map(|timing| timing.start.date);
        let input = self.selected.and_then(|id| plan.index(id)).map_or_else(
            || crate::locale::DateInput::project(plan),
            |row| crate::locale::DateInput::near(plan, &self.session.schedule().rows, row),
        );
        let view = &mut self.calendar_view;
        if view.date_input.is_empty() {
            view.date_input = focus.to_string();
        }
        ui.horizontal_wrapped(|ui| {
            let (previous, next) = if view.week {
                (
                    focus.checked_sub_days(Days::new(7)),
                    focus.checked_add_days(Days::new(7)),
                )
            } else {
                (
                    focus.checked_sub_months(Months::new(1)),
                    focus.checked_add_months(Months::new(1)),
                )
            };
            if menu::command(ui, "‹ Previous", previous.is_some()).clicked()
                && let Some(date) = previous
            {
                view.set_focus(date);
            }
            if menu::command(ui, "Next ›", next.is_some()).clicked()
                && let Some(date) = next
            {
                view.set_focus(date);
            }
            if menu::command(ui, "Today", true).clicked() {
                view.set_focus(today);
            }
            if menu::command(ui, "Project start", true).clicked() {
                view.set_focus(project_start);
            }
            if menu::command(ui, "Selected task", selected.is_some()).clicked()
                && let Some(date) = selected
            {
                view.set_focus(date);
            }
            let edit = ui.add(
                egui::TextEdit::singleline(&mut view.date_input)
                    .id(Id::new("calendar-go-to-date"))
                    .desired_width(115.0)
                    .vertical_align(egui::Align::Center)
                    .hint_text(plan.localisation.date_hint()),
            );
            if menu::command(ui, "Go to date", true).clicked()
                || (edit.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter)))
            {
                if let Some(date) = input.date(&view.date_input)
                    && (1..=9999).contains(&date.year())
                {
                    view.set_focus(date);
                } else {
                    view.date_error = true;
                }
            }
            if view.date_error {
                ui.colored_label(
                    Palette::ui(ui).critical_text,
                    format!(
                        "Use 25 Jan, {} or YYYY-MM-DD.",
                        plan.localisation.short_date_example()
                    ),
                );
            }
            if menu::toggle(ui, "Month", !view.week).clicked() {
                view.week = false;
            }
            if menu::toggle(ui, "Week", view.week).clicked() {
                view.week = true;
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut view.filter.search)
                    .desired_width(160.0)
                    .hint_text("Find tasks"),
            );
            let filters = [
                (GanttFilter::All, "All tasks"),
                (GanttFilter::Critical, "Critical"),
                (GanttFilter::Overdue, "Overdue"),
                (GanttFilter::Unassigned, "Unassigned"),
            ];
            menu::combo("calendar-filter")
                .selected_text(
                    filters
                        .iter()
                        .find(|(filter, _)| *filter == view.filter.filter)
                        .unwrap()
                        .1,
                )
                .show_ui(ui, |ui| {
                    for (filter, label) in filters {
                        ui.selectable_value(&mut view.filter.filter, filter, label);
                    }
                });
            if view
                .resource
                .is_some_and(|id| !plan.resources.pool.contains_key(&id))
            {
                view.resource = None;
            }
            let label = view
                .resource
                .map_or("All resources", |id| plan.resources.pool[&id].name.as_str());
            menu::combo("calendar-resource")
                .selected_text(label)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut view.resource, None, "All resources");
                    for (&id, resource) in &plan.resources.pool {
                        ui.selectable_value(
                            &mut view.resource,
                            Some(id),
                            format!("{} · #{}", resource.name, id),
                        );
                    }
                });
        });
    }

    pub(super) fn show_calendar(&mut self, ui: &mut Ui) {
        let today = Local::now().date_naive();
        let editable = self.view_editable(crate::ScheduleView::Calendar);
        if !editable {
            self.calendar_view.link_mode = false;
        }
        self.calendar_controls(ui, today);
        let focus = self.calendar_focus();
        let plan = self.session.plan();
        let schedule = self.session.schedule();
        let view = &self.calendar_view;
        let style = plan.calendar_style;
        let Some(range) = view.window(focus, style) else {
            return;
        };
        let included: BTreeSet<_> = view
            .filter
            .rows(plan, schedule, &BTreeSet::new(), today)
            .into_iter()
            .filter(|&index| {
                view.resource.is_none_or(|resource| {
                    plan.resources
                        .tasks
                        .get(&plan.tasks[index].id)
                        .is_some_and(|settings| settings.assignments.contains_key(&resource))
                })
            })
            .collect();
        let weeks = match calendar_weeks(plan, schedule, range.clone(), style, |index| {
            included.contains(&index)
        }) {
            Ok(weeks) => weeks,
            Err(error) => {
                ui.colored_label(Palette::ui(ui).critical_text, error.to_string());
                return;
            }
        };
        let columns = weeks[0].days.len();
        let title = if view.week {
            format!(
                "{} – {}",
                crate::locale::get().date(*range.start()),
                crate::locale::get().date(*range.end())
            )
        } else {
            focus.format("%B %Y").to_string()
        };
        ui.label(RichText::new(title).size(19.0).strong());
        let layout = Layout {
            plan,
            schedule,
            style,
            focus,
            today,
            resource: view.resource,
            selection: self.selected,
            month: !view.week,
            expand: view.expand || view.week,
            link: view.link_mode,
            editable,
            highlights: crate::workspace::TaskHighlights::new(self.workspace.as_ref()),
        };
        let mut action = None;
        let width = (ui.available_width() - 12.0).max(1.0);
        let header = ui.allocate_exact_size(vec2(width, 25.0), Sense::hover()).0;
        for (column, date) in weeks[0].days.iter().enumerate() {
            let x = header.left() + (column as f32 + 0.5) * width / columns as f32;
            ui.painter().text(
                pos2(x, header.center().y),
                Align2::CENTER_CENTER,
                date.format("%a").to_string(),
                FontId::proportional(12.0),
                Palette::ui(ui).muted,
            );
        }
        egui::ScrollArea::vertical()
            .id_salt("calendar-week-scroll")
            .show(ui, |ui| {
                for week in &weeks {
                    layout.week(ui, week, width, &mut action);
                }
            });
        if let Some(date) = self.calendar_view.agenda {
            let agenda = layout.agenda(ui.ctx(), date, &weeks);
            if let Some(action) = agenda {
                self.calendar_view.agenda = None;
                self.calendar_action(action, ui.ctx());
                return;
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.calendar_view.print.is_some() {
            let visible = included.iter().map(|&index| plan.tasks[index].id).collect();
            self.print_calendar(ui.ctx(), &visible);
        }
        if let Some(action) = action {
            self.calendar_action(action, ui.ctx());
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn print_calendar(&mut self, ctx: &egui::Context, tasks: &BTreeSet<TaskId>) {
        let Some(mut draft) = self.calendar_view.print.take() else {
            return;
        };
        let mut options = None;
        let modal = egui::Modal::new(Id::new("calendar-print")).show(ctx, |ui| {
            ui.set_min_width(345.0);
            ui.heading("Export calendar PDF");
            egui::Grid::new("calendar-print-options").show(ui, |ui| {
                ui.label("Start date");
                ui.add(egui::TextEdit::singleline(&mut draft.from).hint_text("YYYY-MM-DD"));
                ui.end_row();
                ui.label("Finish date");
                ui.add(egui::TextEdit::singleline(&mut draft.through).hint_text("YYYY-MM-DD"));
                ui.end_row();
                ui.label("Weeks per page");
                ui.add(egui::DragValue::new(&mut draft.weeks).range(1..=8));
                ui.end_row();
            });
            if let Some(error) = &draft.error {
                ui.colored_label(Palette::ui(ui).critical_text, error);
            }
            ui.separator();
            ui.horizontal(|ui| {
                if menu::primary(ui, "Export PDF…").clicked() {
                    match draft.options(
                        self.calendar_view.resource,
                        crate::locale::DateInput::project(self.session.plan()),
                    ) {
                        Ok(value) => options = Some(value),
                        Err(error) => draft.error = Some(error.into()),
                    }
                }
                if menu::command(ui, "Cancel", true).clicked() {
                    ui.close();
                }
            });
        });
        if let Some(options) = options
            && let Some(path) = crate::file_dialog(None)
                .add_filter("PDF", &["pdf"])
                .save_file()
        {
            let path = crate::with_extension(path, "pdf");
            match self.check_export(&path).and_then(|_| {
                save_calendar_pdf(
                    &path,
                    self.session.plan(),
                    self.session.schedule(),
                    options,
                    Some(tasks),
                )
            }) {
                Ok(()) => {
                    self.status = Some(format!("Exported {}", path.display()));
                    return;
                }
                Err(error) => draft.error = Some(format!("{error:#}")),
            }
        }
        if !modal.should_close() {
            self.calendar_view.print = Some(draft);
        }
    }

    fn calendar_action(&mut self, action: Action, ctx: &egui::Context) {
        match action {
            Action::Add(date, milestone) => {
                self.calendar_view.set_focus(date);
                self.add_calendar_task(date, milestone);
            }
            Action::Agenda(date) => self.calendar_view.agenda = Some(date),
            Action::CloseAgenda => self.calendar_view.agenda = None,
            Action::Select(task) => self.select(task, false),
            Action::Inspect(task) => self.open_task_information(task, ctx),
            Action::Gantt(task) => {
                self.view = ScheduleView::Gantt;
                self.select(task, true);
            }
            Action::Move(drag, date) => {
                let Some(index) = self.session.plan().index(drag.task) else {
                    return;
                };
                let timing = &self.session.schedule().rows[index];
                let Some(start) = timing.start.datetime().checked_add_signed(date - drag.date)
                else {
                    return;
                };
                if start != timing.start.datetime()
                    && self.command(Command::MoveTaskBar {
                        id: drag.task,
                        start,
                    })
                {
                    self.calendar_view.set_focus(date);
                    self.select(drag.task, false);
                }
            }
            Action::Link(from, to) => {
                let plan = self.session.plan();
                let Some(index) = plan.index(to) else { return };
                let task = &plan.tasks[index];
                if from == to || task.predecessors.contains(&from) {
                    return;
                }
                let mut predecessors = plan.dependencies(task).collect::<Vec<_>>();
                predecessors.push(Dependency {
                    predecessor: from,
                    link: Default::default(),
                });
                if self.command(Command::EditLinked {
                    id: to,
                    name: task.name.clone(),
                    duration: None,
                    predecessors,
                    dates: None,
                }) {
                    self.select(to, false);
                }
            }
        }
    }
}

struct Layout<'a> {
    plan: &'a Plan,
    schedule: &'a Schedule,
    style: CalendarStyle,
    focus: NaiveDate,
    today: NaiveDate,
    resource: Option<ResourceId>,
    selection: Option<TaskId>,
    month: bool,
    expand: bool,
    link: bool,
    editable: bool,
    highlights: crate::workspace::TaskHighlights<'a>,
}

impl Layout<'_> {
    fn week(&self, ui: &mut Ui, week: &CalendarWeek, width: f32, action: &mut Option<Action>) {
        let visible = if self.expand { week.lanes.max(2) } else { 2 };
        let height = DATE_HEIGHT + BAR_HEIGHT * visible as f32 + OVERFLOW_HEIGHT;
        let (area, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        if !area.intersects(ui.clip_rect()) {
            return;
        }
        let palette = Palette::ui(ui);
        let painter = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
        let day_width = width / week.days.len() as f32;
        let cell = |column| {
            Rect::from_min_size(
                area.min + vec2(column as f32 * day_width, 0.0),
                vec2(day_width, height),
            )
        };
        let day_at = |pos: Pos2| {
            if !area.contains(pos) {
                return None;
            }
            let column = ((pos.x - area.left()) / day_width) as usize;
            week.days.get(column.min(week.days.len() - 1)).copied()
        };
        let pointer = ui
            .input(|input| input.pointer.interact_pos())
            .filter(|pos| ui.clip_rect().contains(*pos));
        let drag = self
            .editable
            .then(|| egui::DragAndDrop::payload::<Drag>(ui.ctx()))
            .flatten();
        let released = ui.input(|input| input.pointer.any_released());
        let destination = pointer.and_then(day_at);
        for (column, &date) in week.days.iter().enumerate() {
            let rect = cell(column);
            let in_month = !self.month || date.month() == self.focus.month();
            let working = self
                .resource
                .and_then(|id| self.plan.resource_shifts(id, date))
                .map_or_else(
                    || self.plan.project_is_working(date),
                    |shifts| !shifts.is_empty(),
                );
            let background = if date == self.today {
                palette.cell_selection
            } else if self.plan.calendar.holidays.contains_key(&date) {
                palette.holiday
            } else if !working {
                palette.nonworking
            } else if in_month {
                palette.panel
            } else {
                palette.stripe
            };
            painter.rect_filled(rect, 0, background);
            painter.rect_stroke(
                rect,
                0,
                Stroke::new(0.65_f32, palette.line),
                StrokeKind::Inside,
            );
            if drag.as_ref().is_some_and(|drag| !drag.link) && destination == Some(date) {
                painter.rect_stroke(
                    rect.shrink(1.0),
                    4,
                    Stroke::new(2.0_f32, palette.accent),
                    StrokeKind::Inside,
                );
            }
            let date_id = ui.make_persistent_id(("calendar-day", date));
            let day = ui.interact(rect, date_id, Sense::click());
            day.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, date.to_string()));
            if day.clicked() {
                *action = Some(Action::Agenda(date));
            }
            menu::context(&day, |ui| {
                if menu::item_with(ui, "Add task on this date…", self.editable, None, false)
                    .clicked()
                {
                    *action = Some(Action::Add(date, false));
                    ui.close();
                }
                if menu::item_with(
                    ui,
                    "Add milestone on this date…",
                    self.editable,
                    None,
                    false,
                )
                .clicked()
                {
                    *action = Some(Action::Add(date, true));
                    ui.close();
                }
                if menu::item(ui, "Show day’s tasks").clicked() {
                    *action = Some(Action::Agenda(date));
                    ui.close();
                }
            });
            let date_color = if date == self.today {
                palette.accent
            } else if in_month {
                palette.ink
            } else {
                palette.muted
            };
            painter.text(
                rect.left_top() + vec2(8.0, 7.0),
                Align2::LEFT_TOP,
                date.day().to_string(),
                FontId::proportional(13.0),
                date_color,
            );
            let hidden = week
                .bars
                .iter()
                .filter(|bar| bar.lane >= visible && bar.on_day(column))
                .count();
            if hidden > 0 {
                let footer =
                    Rect::from_min_max(rect.left_bottom() + vec2(0.0, -OVERFLOW_HEIGHT), rect.max);
                let overflow = ui.interact(footer, date_id.with("overflow"), Sense::click());
                painter.text(
                    footer.left_center() + vec2(8.0, 0.0),
                    Align2::LEFT_CENTER,
                    format!("+{hidden} more"),
                    FontId::proportional(11.0),
                    palette.accent,
                );
                if overflow.clicked() {
                    *action = Some(Action::Agenda(date));
                }
            }
        }

        for bar in week.bars.iter().filter(|bar| bar.lane < visible) {
            let task = &self.plan.tasks[bar.task_index];
            let timing = &self.schedule.rows[bar.task_index];
            let summary = self.plan.is_summary(bar.task_index);
            let label = self.style.label(self.plan, timing, bar.task_index);
            let fill = if summary {
                palette.muted
            } else if timing.critical() {
                palette.critical
            } else {
                palette.task_bar
            };
            let y = area.top() + DATE_HEIGHT + BAR_HEIGHT * bar.lane as f32;
            let x =
                |minute: u16| area.left() + f32::from(minute) / f32::from(CALENDAR_DAY) * day_width;
            for span in &bar.spans {
                let left = x(span.from) + 3.0;
                let right = (x(span.until) - 3.0).max(left + 4.0);
                let rect = Rect::from_min_max(pos2(left, y), pos2(right, y + BAR_HEIGHT - 4.0));
                let id = ui.make_persistent_id(("calendar-task", week.days[0], task.id, span.from));
                let movable = self.editable && !summary && timing.actual_start.is_none();
                let hit = ui.interact(
                    rect,
                    id,
                    if movable || self.link {
                        Sense::click_and_drag()
                    } else {
                        Sense::click()
                    },
                );
                let dragging = drag.as_ref().filter(|drag| {
                    drag.link
                        && drag.task != task.id
                        && pointer.is_some_and(|pos| rect.contains(pos))
                });
                let focused =
                    self.selection == Some(task.id) || hit.hovered() || dragging.is_some();
                painter.rect(
                    rect,
                    5,
                    if focused {
                        palette.cell_selection
                    } else {
                        fill.gamma_multiply(0.16)
                    },
                    Stroke::new(
                        if focused { 1.2_f32 } else { 0.65_f32 },
                        if focused {
                            palette.accent
                        } else {
                            fill.gamma_multiply(0.5)
                        },
                    ),
                    StrokeKind::Inside,
                );
                let inset = if bar.milestone {
                    let center = rect.left_center() + vec2(9.0, 0.0);
                    painter.add(Shape::convex_polygon(
                        [
                            center + vec2(0.0, -4.0),
                            center + vec2(4.0, 0.0),
                            center + vec2(0.0, 4.0),
                            center + vec2(-4.0, 0.0),
                        ]
                        .to_vec(),
                        fill,
                        Stroke::NONE,
                    ));
                    17.0
                } else {
                    painter.rect_filled(
                        Rect::from_min_size(
                            rect.min + vec2(1.0, 3.0),
                            vec2(2.0, rect.height() - 6.0),
                        ),
                        1,
                        fill,
                    );
                    7.0
                };
                if rect.width() > inset + 9.0 {
                    let mut job = egui::text::LayoutJob::simple_singleline(
                        label.clone(),
                        FontId::proportional(11.5),
                        palette.ink,
                    );
                    job.wrap.max_width = rect.width() - inset - 5.0;
                    job.wrap.max_rows = 1;
                    job.wrap.break_anywhere = true;
                    let galley = ui.fonts(|fonts| fonts.layout_job(job));
                    painter.galley(
                        rect.left_center() + vec2(inset, -galley.size().y * 0.5),
                        galley,
                        palette.ink,
                    );
                }
                hit.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &task.name));
                if (movable || self.link)
                    && let Some(date) = ui
                        .input(|input| input.pointer.press_origin())
                        .and_then(day_at)
                {
                    hit.dnd_set_drag_payload(Drag {
                        task: task.id,
                        date,
                        link: self.link,
                    });
                }
                if hit.dragged() || (hit.hovered() && (movable || self.link)) {
                    ui.ctx().set_cursor_icon(if hit.dragged() {
                        egui::CursorIcon::Grabbing
                    } else {
                        egui::CursorIcon::Grab
                    });
                }
                if hit.double_clicked() {
                    *action = Some(Action::Inspect(task.id));
                } else if hit.clicked() {
                    *action = Some(Action::Select(task.id));
                }
                if let Some(drag) = dragging
                    && released
                {
                    *action = Some(Action::Link(drag.task, task.id));
                    egui::DragAndDrop::clear_payload(ui.ctx());
                }
                hit.clone().on_hover_text(format!(
                    "{}\n{} – {}",
                    label,
                    crate::locale::get().short_date_time(timing.start.datetime()),
                    crate::locale::get().short_date_time(timing.finish.datetime()),
                ));
                self.highlights.paint(&painter, &hit, task.id);
                menu::context(&hit, |ui| {
                    if menu::item(ui, "Task information").clicked() {
                        *action = Some(Action::Inspect(task.id));
                        ui.close();
                    }
                    if menu::item(ui, "Show in Gantt").clicked() {
                        *action = Some(Action::Gantt(task.id));
                        ui.close();
                    }
                });
            }
        }
        if let (Some(date), Some(drag)) = (destination, drag.as_ref())
            && released
            && !drag.link
        {
            *action = Some(Action::Move(**drag, date));
            egui::DragAndDrop::clear_payload(ui.ctx());
        }
    }

    fn agenda(
        &self,
        ctx: &egui::Context,
        date: NaiveDate,
        weeks: &[CalendarWeek],
    ) -> Option<Action> {
        let mut action = None;
        let modal = egui::Modal::new(Id::new("calendar-day-agenda")).show(ctx, |ui| {
            ui.set_min_width(365.0);
            ui.heading(crate::locale::get().long_date(date));
            let task_rows = weeks.iter().find_map(|week| {
                let col = week.days.iter().position(|&day| day == date)?;
                Some(week.bars.iter().filter(move |bar| bar.on_day(col)))
            });
            egui::ScrollArea::vertical()
                .max_height(305.0)
                .show(ui, |ui| {
                    let mut any = false;
                    for bar in task_rows.into_iter().flatten() {
                        any = true;
                        let task = &self.plan.tasks[bar.task_index];
                        let timing = &self.schedule.rows[bar.task_index];
                        ui.horizontal(|ui| {
                            if menu::command(ui, &task.name, true).clicked() {
                                action = Some(Action::Inspect(task.id));
                            }
                            ui.label(
                                RichText::new(format!(
                                    "{} · {}%",
                                    timing
                                        .duration_input()
                                        .display_with_units(self.plan.work_time_units),
                                    timing.percent_complete
                                ))
                                .weak(),
                            );
                        });
                    }
                    if !any {
                        ui.label("No scheduled tasks match this date.");
                    }
                });
            ui.separator();
            ui.horizontal(|ui| {
                if ui
                    .add_enabled_ui(self.editable, |ui| menu::primary(ui, "+ Task"))
                    .inner
                    .clicked()
                {
                    action = Some(Action::Add(date, false));
                }
                if menu::command(ui, "+ Milestone", self.editable).clicked() {
                    action = Some(Action::Add(date, true));
                }
                if menu::command(ui, "Close", true).clicked() {
                    ui.close();
                }
            });
        });
        if action.is_none() && modal.should_close() {
            return Some(Action::CloseAgenda);
        }
        action
    }
}
