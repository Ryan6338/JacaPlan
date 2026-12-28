//! Live hints. Resolve controls after drawing the real editor,
//! so menus, dialogs, inline editors, undo and alternate input methods all count.
use super::{
    App, Column,
    Exercise::*,
    Guide, Page, STEPS, Step, instruction,
    script::{self, Action, Target},
};
use crate::{resource_cells::Cell, theme::Palette, usage_range::Scale};
use eframe::egui::{self, Align2, Context, FontId, Id, Rect, vec2};
use jacaplan_core::{
    NetworkArrangement,
    report::{ReportContent, ReportTimeData},
};

#[derive(Default)]
pub(super) struct Progress {
    // For transient actions such as pressing Project start when the
    // calendar already shows the first day, or revealing task links.
    stage: usize,
    last_typing: Option<f64>,
    details_opened: Option<f64>,
}

#[derive(Debug)]
struct Hint {
    rect: Rect,
    phrase: usize,
    key: Option<&'static str>,
}

impl Hint {
    fn at(rect: Rect, phrase: usize) -> Self {
        Self {
            rect,
            phrase,
            key: None,
        }
    }

    fn key(mut self, key: &'static str) -> Self {
        self.key = Some(key);
        self
    }

    fn entry(rect: Rect, typing_phrase: usize, ready: bool) -> Self {
        if ready {
            Self::at(rect, typing_phrase + 1).key("Enter")
        } else {
            Self::at(rect, typing_phrase)
        }
    }

    fn paint(&self, ctx: &Context) -> Rect {
        let palette = Palette::current(ctx);
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Tooltip,
            Id::new("walkthrough-control"),
        ));
        let rect = self.rect.intersect(ctx.screen_rect());
        if !rect.is_positive() {
            return rect;
        }
        let outline = rect.expand(2.0);
        painter.rect_filled(outline, 4, palette.accent.gamma_multiply(0.08));
        super::spotlight::ring(&painter, outline, 1.0);
        if let Some(key) = self.key {
            let font = FontId::proportional(13.0);
            let text = painter.layout_no_wrap(key.into(), font, palette.on_primary);
            let size = text.size() + vec2(14.0, 7.0);
            let offset = size.x * 0.5 + 12.0;
            let mut center = rect.right_center() + vec2(offset, 0.);
            if center.x + size.x * 0.5 > painter.clip_rect().right() {
                center = rect.left_center() - vec2(offset, 0.);
            }
            let tag = Rect::from_center_size(center, size);
            painter.rect_filled(tag, 5, palette.primary);
            painter.galley(
                Align2::CENTER_CENTER.anchor_size(center, text.size()).min,
                text,
                palette.on_primary,
            );
            return rect.union(tag);
        }
        rect
    }
}

impl Guide {
    /// Some lessons end with a view change instead of a saved edit. Only
    /// count those once the learner has reached the intended view.
    pub(super) fn completed(&self, app: &App, ctx: &Context) -> bool {
        let step = &STEPS[self.step];
        let stage = self.turn.progress.stage;
        match step.exercise {
            Explore([]) => false,
            Explore(_) => match step.page {
                Page::Network => {
                    stage >= 2
                        && app.network.arrangement() == NetworkArrangement::Dependencies
                        && !egui::Popup::is_any_open(ctx)
                }
                Page::Sheet => stage >= 1 && app.resource_view.dialog.is_none(),
                Page::TaskUsage => {
                    stage >= 2
                        && app.usage_range.scale == Scale::Days
                        && app.task_usage.metric_label() == "Scheduled work"
                }
                Page::Team => {
                    app.team_planner.days == 7 && app.team_planner.prevent_overallocations
                }
                Page::Reports => {
                    let (report, page) = app.report_designer.current_page();
                    page > 0
                        && app
                            .session
                            .plan()
                            .reports
                            .get(report)
                            .and_then(|r| r.pages.get(page))
                            .is_some_and(|p| {
                                p.blocks.iter().any(|b| {
                                    matches!(
                                        &b.content, ReportContent::TimeChart { chart }
                                            if chart.data == ReportTimeData::ResourceCapacity
                                    )
                                })
                            })
                }
                _ => false,
            },
            Labels | Durations => step.exercise.done(app) && !egui::Popup::is_any_open(ctx),
            _ => step.exercise.done(app),
        }
    }

    pub(super) fn show_instructions(&mut self, app: &mut App, ctx: &Context) {
        let step = &STEPS[self.step];
        if self.hidden
            || self.exit
            || app.error.is_some()
            || app.help.is_some()
            || (app.modal_open()
                && !(match step.exercise {
                    Supply => app.procurement_view.draft_lead_time().is_some(),
                    Report => app.report_designer.has_dialog(),
                    Explore(_) if step.page == Page::Sheet => app
                        .resource_view
                        .dialog
                        .as_ref()
                        .and_then(|dialog| dialog.editing_resource())
                        .is_some_and(|id| super::exercises::worker(app.session.plan()) == Some(id)),
                    _ => false,
                }))
        {
            self.turn.advance_at = None;
            return;
        }
        let painter = instruction::painter(ctx);
        let current = Page::current(app);
        if let Some(page) = self.turn.next_tab {
            if current != page {
                let label = page.tab_label(current);
                let anchor = Target::Text(label.into())
                    .rect(ctx)
                    .map(|rect| Hint::at(rect, 0).paint(ctx));
                instruction::show(
                    &painter,
                    app,
                    &STEPS[self.step + 1],
                    anchor,
                    None,
                    instruction::Mode::Tab(label),
                );
            }
            return;
        }
        if step.page != current {
            return;
        }
        let ready = step.exercise.ready(app);
        let done = ready && self.completed(app, ctx);
        let mut phrase = None;
        // Some results point to another control after the exercise is done.
        let highlight_result = matches!(
            (step.page, step.exercise),
            (Page::TaskUsage, Explore(_)) | (Page::Reports, Preview)
        );
        if self.demonstrated && ready && (!done || highlight_result) {
            let previous = self.turn.progress.stage;
            let hint = self.turn.progress.hint(app, step, ctx);
            if self.turn.progress.stage > previous {
                self.turn.clicks = 0;
                self.turn.suggest_replay = false;
                ctx.request_repaint();
            }
            if let Some(hint) = hint {
                self.turn.anchor = Some(step.instruction_anchor(ctx, hint.paint(ctx)));
                phrase = Some(hint.phrase);
            }
        }
        let mode = if done {
            instruction::Mode::Complete
        } else if self.show_answer {
            instruction::Mode::Answer
        } else {
            instruction::Mode::Practice
        };
        let card = instruction::show(&painter, app, step, self.turn.anchor, phrase, mode);
        self.turn.continue_visible = done;
        if done
            && crate::menu::primary(&mut instruction::controls(&painter, card), "Continue")
                .clicked()
        {
            self.next(app);
            ctx.request_repaint();
            return;
        }
        if !ready || done {
            self.turn.preview = None;
        } else if let Some(preview) = &mut self.turn.preview {
            preview.show(ctx, step, self.turn.anchor, card);
        }
        self.advance_when_done(app, ctx, done);
    }

    pub(super) fn can_advance(app: &App, ctx: &Context) -> bool {
        !app.modal_open()
            && !egui::Popup::is_any_open(ctx)
            && app.edit.is_none()
            && app.new_task_row.is_none()
            && !app.resource_view.table.active()
            && !app.backlog_view.inline_active()
            && !app.procurement_view.inline_active()
            && ctx.input(|i| i.focused && !i.pointer.any_down())
    }

    fn advance_when_done(&mut self, app: &mut App, ctx: &Context, done: bool) {
        // Recheck the live editor every frame. Undo cancels the countdown,
        // and changing lessons must never commit another edit in progress.
        self.turn.reviewing &= done;
        if !done || self.turn.reviewing || !Self::can_advance(app, ctx) {
            self.turn.advance_at = None;
            return;
        }
        let now = ctx.input(|i| i.time);
        let deadline = *self.turn.advance_at.get_or_insert(now + 4.0);
        if now >= deadline {
            self.next(app);
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after_secs((deadline - now).min(1.0) as f32);
        }
    }
}

impl Progress {
    // A valid prefix (e.g. "1" while typing "1d") shouldn't move the
    // highlight away mid-entry. Accept other valid values after a pause.
    fn typing(&mut self, ctx: &Context) -> bool {
        let elapsed = ctx.input(|i| {
            if i.events
                .iter()
                .any(|e| matches!(e, egui::Event::Text(_) | egui::Event::Paste(_)))
            {
                self.last_typing = Some(i.time);
            }
            self.last_typing.map(|t| i.time - t)
        });
        if let Some(elapsed) = elapsed
            && elapsed < 0.5
        {
            ctx.request_repaint_after_secs((0.5 - elapsed) as f32);
            return true;
        }
        false
    }

    fn hint(&mut self, app: &mut App, step: &Step, ctx: &Context) -> Option<Hint> {
        let plan = app.session.plan();
        let tasks = &plan.tasks;
        let actions = script::script(app, step);
        let targets: Vec<_> = actions
            .iter()
            .filter_map(|action| match action {
                Action::Point(t)
                | Action::Click(t, _)
                | Action::ClickSubmenuItem(t)
                | Action::Drag(t, _) => Some(t),
                _ => None,
            })
            .collect();
        let target = |index: usize| targets.get(index)?.rect(ctx);
        let text = |s: &str| Target::Text(s.into()).rect(ctx);
        let first = || target(0);
        let widget = |id| Target::Widget(id).rect(ctx);
        let focused = |id| ctx.memory(|m| m.has_focus(id));
        let clicked = |r: Rect| {
            ctx.input(|i| {
                i.pointer.any_click() && i.pointer.interact_pos().is_some_and(|p| r.contains(p))
            })
        };
        // Each hint carries the matching bracketed phrase from the lesson.
        // Resolve both together so a closed menu or a corrected field sends
        // the two highlights back to the same action.
        let menu = |index| {
            if let Some(item) = target(index + 1) {
                Some(Hint::at(item, index + 1))
            } else {
                Some(Hint::at(target(index)?, index))
            }
        };
        let expected = actions.iter().find_map(|action| match action {
            Action::Type(example) => Some(example.as_str()),
            _ => None,
        });
        let typing = self.typing(ctx);
        let name_entry = |rect, value: &str, phrase| {
            let value = value.trim();
            let ready = !value.is_empty()
                && (Some(value) == expected || (!typing && step.exercise != AssignFirst));
            Hint::entry(rect, phrase, ready)
        };
        let entry = |id| {
            if let Some(input) = Target::Widget(id).control(ctx) {
                Some(name_entry(
                    input.rect,
                    input.value.as_deref().unwrap_or(""),
                    1,
                ))
            } else {
                Some(Hint::at(first()?, 0))
            }
        };
        let gantt_edit = |row: usize, column| {
            let task = tasks[row].id;
            let correcting = step.exercise == Milestone;
            let id = crate::board::gantt_editor_id(task, column);
            if let Some(rect) = widget(id) {
                let value = app.edit.as_ref()?.text.trim();
                let ready = match column {
                    Column::Predecessors => crate::parse_predecessors(value, plan.work_time_units)
                        .is_ok_and(|links| {
                            links
                                .iter()
                                .any(|link| link.predecessor == tasks[row - 1].id)
                        }),
                    _ => crate::parse_task_duration(value, plan.work_time_units).is_ok_and(|d| {
                        if correcting {
                            d.length.is_zero()
                        } else {
                            d.length > jacaplan_core::WorkDuration::DAY
                        }
                    }),
                };
                let confirm = ready && (Some(value) == expected || !typing);
                let phrase = if correcting { 3 } else { 2 };
                return Some(Hint::entry(rect, phrase, confirm));
            }
            let phrase = if correcting { 5 } else { 0 };
            let index = crate::board::grid_column(&app.board_layout.view, column);
            let selected = app.selected == Some(task)
                && app.board_layout.has_selected_cell()
                && app.board_layout.column() == index;
            let rect = first()?;
            Some(if selected {
                Hint::at(rect, phrase + 1)
            } else {
                Hint::at(rect, phrase)
            })
        };
        let hint = match step.exercise {
            Milestone if tasks.len() >= 3 => return gantt_edit(2, Column::Duration),
            FirstTask | SecondTask | Milestone => {
                let name = Id::new(("new-gantt-task", 1usize));
                let duration = Id::new(("new-gantt-task", 2usize));
                if let Some(row) = &app.new_task_row {
                    if step.exercise == Milestone {
                        let value = row.name.trim();
                        if value.is_empty() {
                            return Some(Hint::at(widget(name)?, 1));
                        }
                        if focused(duration) {
                            let value = row.duration.trim();
                            let zero = crate::parse_task_duration(value, plan.work_time_units)
                                .is_ok_and(|d| d.length.is_zero());
                            let confirm = zero && (value == "0d" || !typing);
                            return Some(Hint::entry(widget(duration)?, 3, confirm));
                        }
                        if Some(value) == expected || !focused(name) || !typing {
                            return Some(Hint::at(widget(duration)?, 2));
                        }
                        return Some(Hint::at(widget(name)?, 1));
                    }
                    return Some(name_entry(widget(name)?, &row.name, 1));
                }
                Hint::at(
                    widget(Id::new(("blank-gantt-task", 1usize))).or_else(first)?,
                    0,
                )
            }
            EntryColumns => {
                if let Some(entry) = target(2) {
                    Hint::at(entry, 2)
                } else {
                    return menu(0);
                }
            }
            Link => return gantt_edit(1, Column::Predecessors),
            Connect => return gantt_edit(2, Column::Predecessors),
            Delay => return gantt_edit(0, Column::Duration),
            Labels | Durations if step.exercise.done(app) => Hint::at(target(2)?, 2),
            Baseline | Labels | Started | MilestoneTimeline | TimelineTasks | Durations => {
                return menu(0);
            }
            Idea => return entry(app.backlog_view.entry_editor_id()),
            Purchase => return entry(app.procurement_view.entry_editor_id()),
            Worker | AssignFirst => {
                let table = &app.resource_view.table;
                let cell = if step.exercise == Worker {
                    Cell::NewResource
                } else {
                    Cell::AssignResource(tasks[0].id)
                };
                let Some(rect) = table.cell_rect(cell) else {
                    let rect = if step.exercise == AssignFirst {
                        Target::Label(format!("Expand task #{}", tasks[0].id)).rect(ctx)?
                    } else {
                        first()?
                    };
                    return Some(Hint::at(rect, 0));
                };
                let phrase = usize::from(step.exercise == AssignFirst);
                if let Some(value) = table.editing_value(cell) {
                    return Some(name_entry(rect, value, phrase + 1));
                }
                Hint::at(rect, phrase)
            }
            Week | WeeklyWork | AssignSecond => {
                if self.stage == 0 {
                    let button = first()?;
                    if !clicked(button) {
                        return Some(Hint::at(button, 0));
                    }
                    self.stage = 1;
                }
                if step.exercise == AssignSecond {
                    let source = target(1)?;
                    if app.team_planner.dragging_task() == Some(tasks[1].id) {
                        let Action::Drag(_, destination) = actions.last()? else {
                            return None;
                        };
                        let row = destination.rect(ctx)?;
                        let center = egui::pos2(source.center().x, row.center().y);
                        return Some(
                            Hint::at(Rect::from_center_size(center, source.size()), 2).key("Drop"),
                        );
                    }
                    return Some(Hint::at(source, 1).key("Drag"));
                }
                if step.exercise == WeeklyWork
                    && app.resource_view.metric != crate::resources::UsageMetric::Work
                {
                    Hint::at(first()?, 0)
                } else {
                    Hint::at(target(1)?, 1)
                }
            }
            WorkGraph => {
                let graph = &app.resource_view.graph;
                if graph.metric == crate::resource_graph::Metric::Work {
                    Hint::at(target(2)?, 2)
                } else if let Some(item) = target(1) {
                    Hint::at(item, 1)
                } else {
                    Hint::at(text(graph.metric.label())?, 0)
                }
            }
            Price | Estimate => {
                let price = step.exercise == Price
                    && plan.procurement.items().first()?.details.quantity == 2;
                if step.exercise == Estimate
                    && self.stage == 0
                    && first().is_none()
                    && !app.backlog_view.inline_active()
                {
                    // The window may have shrunk since the demonstration began.
                    app.backlog_view
                        .reveal_remaining(plan.backlog.items().first()?.id);
                    self.stage = 1;
                    return None;
                }
                let rect = target(usize::from(price))?;
                let phrase = if price { 3 } else { 0 };
                if (step.exercise == Price || app.backlog_view.inline_active())
                    && let Some(input) = ctx
                        .memory(|m| m.focused())
                        .and_then(|id| Target::Widget(id).control(ctx))
                        .filter(|input| rect.contains(input.rect.center()))
                {
                    let value = input.value.as_deref().unwrap_or("").trim();
                    let ready = if step.exercise == Estimate {
                        crate::parse_duration(value, plan.work_time_units)
                            .is_ok_and(|d| !d.is_zero())
                            && (value == "2h" || !typing)
                    } else if price {
                        crate::procurement_view::parse_price(value, &plan.resources.currency)
                            .is_ok_and(|(cents, _)| cents == 1200)
                    } else {
                        value.parse::<u32>() == Ok(2)
                    };
                    return Some(Hint::entry(rect, phrase + 1, ready));
                }
                Hint::at(rect, phrase)
            }
            Supply => {
                let Some(lead) = app.procurement_view.draft_lead_time() else {
                    self.stage = 0;
                    return if let Some(item) = target(1) {
                        Some(Hint::at(item, 1))
                    } else {
                        Some(Hint::at(first()?, 0).key("Right-click"))
                    };
                };
                let valid = crate::parse_task_duration(lead, plan.work_time_units)
                    .is_ok_and(|d| !d.length.is_zero());
                if !valid || (lead.trim() != "1d" && typing) {
                    self.stage = 0;
                    let rect = target(2)?;
                    let editing = ctx
                        .memory(|m| m.focused())
                        .and_then(widget)
                        .is_some_and(|r| rect.contains(r.center()));
                    Hint::at(rect, if editing { 3 } else { 2 })
                } else {
                    let required = targets.get(3)?.control(ctx);
                    if self.stage == 0 {
                        self.stage = 1;
                        if required.is_none() {
                            app.procurement_view.reveal_task_links();
                        }
                    }
                    let required = required?;
                    if required.checked {
                        Hint::at(target(4)?, 5)
                    } else {
                        Hint::at(required.rect, 4)
                    }
                }
            }
            Report => {
                if let Some(name) = Target::Field("Report name").control(ctx) {
                    let value = name.value.as_deref().unwrap_or("").trim();
                    if value.is_empty()
                        || value == "Project overview"
                        || (Some(value) != expected && typing)
                    {
                        Hint::at(name.rect, 1)
                    } else {
                        Hint::at(target(1)?, 2)
                    }
                } else {
                    Hint::at(first()?, 0)
                }
            }
            Preview => Hint::at(target(usize::from(app.report_designer.preview))?, 0),
            SelectCard => Hint::at(first()?, 0),
            Explore(_) => match step.page {
                Page::Network => {
                    if app.network.arrangement() == NetworkArrangement::StartDay {
                        self.stage = 1;
                    } else if self.stage == 1
                        && app.network.arrangement() == NetworkArrangement::Dependencies
                    {
                        self.stage = 2;
                    } else if self.stage == 2
                        && app.network.arrangement() != NetworkArrangement::Dependencies
                    {
                        self.stage = 1;
                    }
                    let Some(option) = target(1) else {
                        return Some(Hint::at(first()?, 0));
                    };
                    match self.stage {
                        0 => Hint::at(option, 1),
                        1 => Hint::at(target(2)?, 2),
                        _ => Hint::at(target(3)?, 3),
                    }
                }
                Page::Sheet => {
                    if app.resource_view.dialog.is_some() {
                        self.stage = 1;
                        if let Some(units) = target(2) {
                            // Give the learner time to find the capacity field
                            // before pointing them at the way out of the dialog.
                            let now = ctx.input(|i| i.time);
                            if now - *self.details_opened.get_or_insert(now) < 1.5 {
                                ctx.request_repaint_after_secs(1.5);
                                return Some(Hint::at(units, 2));
                            }
                        }
                        Hint::at(target(3)?, 3)
                    } else if let Some(item) = target(1) {
                        Hint::at(item, 1)
                    } else if self.stage == 0 {
                        Hint::at(first()?, 0).key("Right-click")
                    } else {
                        return None;
                    }
                }
                Page::TaskUsage => {
                    let metric = app.task_usage.metric_label();
                    if app.usage_range.scale != Scale::Days {
                        self.stage = 0;
                    }
                    if metric != "Scheduled work" {
                        Hint::at(text("Scheduled work").or_else(|| text(metric))?, 0)
                    } else if self.stage < 2 {
                        let button = target(self.stage)?;
                        let phrase = self.stage + 1;
                        if clicked(button) {
                            self.stage += 1;
                        }
                        Hint::at(button, phrase)
                    } else {
                        if let Some(actual) = target(2) {
                            Hint::at(actual, 3).paint(ctx);
                        }
                        Hint::at(target(3)?, 3)
                    }
                }
                Page::Team => {
                    let team = &app.team_planner;
                    if team.days != 7 {
                        if let Some(item) = target(1) {
                            Hint::at(item, 1)
                        } else {
                            Hint::at(text(&format!("{} days", team.days))?, 0)
                        }
                    } else if !team.prevent_overallocations {
                        Hint::at(target(2)?, 2)
                    } else {
                        return None;
                    }
                }
                Page::Reports => {
                    let (_, page) = app.report_designer.current_page();
                    if page == 0 {
                        Hint::at(first()?, 0)
                    } else {
                        menu(1)?
                    }
                }
                _ => return None,
            },
        };
        Some(hint)
    }
}
