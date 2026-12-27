//! An isolated, three-row Gantt exercise using the planner's cell commands and chart.
use super::*;
use crate::{NewTaskRow, task_cell_command};
use egui::{Align, Context, Layout, RichText};
use jacaplan_core::{Session, SessionDraft};

#[cfg(test)]
mod tests;

struct Step {
    title: &'static str,
    instruction: &'static str,
    tip: &'static str,
    result: &'static str,
    row: usize,
    column: Column,
    example: &'static str,
}

const STEPS: &[Step] = &[
    Step {
        title: "Add a task",
        instruction: "Type Check kit in the outlined cell and press Enter, or give the task your own name.",
        tip: "Each row is a task. In your plan, press Insert or click New task name to add one.",
        result: "Both tasks start together. The bars line up because neither task depends on the other.",
        row: 1,
        column: Column::Name,
        example: "Check kit",
    },
    Step {
        title: "Make one task wait for another",
        instruction: "Task 2 needs the prepared kit. Enter 1 in Predecessors to link it to Prepare kit.",
        tip: "Use the number in the ID column. Press F4 on a selected task to edit its predecessors.",
        result: "The arrow shows a finish-to-start link. Task 2 now starts the next working day.",
        row: 1,
        column: Column::Predecessors,
        example: "1",
    },
    Step {
        title: "Mark a milestone",
        instruction: "The new row already has a name. Change the duration of Kit ready to 0d and press Enter.",
        tip: "A new task takes one working day by default. Press F3 to edit a selected task’s duration.",
        result: "The diamond marks an instant. Kit ready is still at the project start because it has no predecessor.",
        row: 2,
        column: Column::Duration,
        example: "0d",
    },
    Step {
        title: "Connect the milestone",
        instruction: "Enter 2 in the Predecessors cell for Kit ready so the kit is ready when task 2 finishes.",
        tip: "Compare the Finish dates of task 2 and the milestone before you apply the link.",
        result: "The diamond moved to the end of task 2. The two Finish dates now match.",
        row: 2,
        column: Column::Predecessors,
        example: "2",
    },
    Step {
        title: "See how a delay changes the finish",
        instruction: "Change Prepare kit from 1d to 2d. Watch the other two rows when you press Enter.",
        tip: "You can also try 3d or 4d. The links carry the delay through the schedule.",
        result: "Both links carried the delay forward.",
        row: 0,
        column: Column::Duration,
        example: "2d",
    },
];

pub(crate) struct Walkthrough {
    // Keep the state before each exercise so retrying an insertion reuses the same ID.
    states: Vec<SessionDraft>,
    step: usize,
    text: String,
    focus: bool,
    error: Option<String>,
}

fn add_task(session: &Session, name: &str, duration: &str) -> Result<Command, String> {
    NewTaskRow {
        gap: None,
        name: name.into(),
        duration: duration.into(),
        predecessors: String::new(),
        focus: None,
    }
    .command(session)
    .map_err(|(_, error)| error)
}

impl Walkthrough {
    pub(crate) fn new() -> Self {
        let monday = NaiveDate::from_ymd_opt(2026, 1, 12).unwrap();
        let mut practice = Session::new(Plan::new("Practice", monday)).unwrap().draft();
        let prepare = add_task(practice.session(), "Prepare kit", "1d").unwrap();
        practice.execute(prepare).unwrap();
        Self {
            states: vec![practice],
            step: 0,
            text: String::new(),
            focus: true,
            error: None,
        }
    }

    fn go_to(&mut self, step: usize) {
        self.states.truncate(step + 1);
        self.step = step;
        self.text = match STEPS[step].column {
            Column::Duration => "1d".into(),
            _ => String::new(),
        };
        self.focus = true;
        self.error = None;
    }

    fn complete(&self) -> bool {
        self.states.len() == self.step + 2
    }

    fn apply(&mut self) -> Result<(), String> {
        let step = &STEPS[self.step];
        let value = self.text.trim();
        let before = self.states[self.step].session();
        let command = match step.column {
            Column::Name => add_task(before, value, "")?,
            Column::Duration if step.row == before.plan().tasks.len() => {
                if !value.eq_ignore_ascii_case(step.example) {
                    return Err("Enter 0d for a milestone with no duration.".into());
                }
                add_task(before, "Kit ready", value)?
            }
            _ => {
                if step.column == Column::Predecessors && value != step.example {
                    return Err(format!("Use the task ID {} for this link.", step.example));
                }
                if step.column == Column::Duration
                    && !matches!(value.to_ascii_lowercase().as_str(), "2d" | "3d" | "4d")
                {
                    return Err(
                        "Try 2d, 3d or 4d to keep the delay within the practice week.".into(),
                    );
                }
                task_cell_command(
                    before.plan(),
                    &before.schedule().rows,
                    step.row,
                    step.column,
                    value,
                    "",
                )?
                .ok_or("Enter a new value.")?
            }
        };
        let mut next = before.draft();
        next.execute(command).map_err(|error| error.to_string())?;
        self.states.push(next);
        Ok(())
    }

    pub(crate) fn show(&mut self, ctx: &Context) -> bool {
        let frame = egui::Frame::popup(&ctx.style())
            .fill(Palette::current(ctx).panel)
            .inner_margin(egui::Margin::symmetric(20, 16))
            .corner_radius(12);
        egui::Modal::new(Id::new("gantt-walkthrough"))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width((ctx.screen_rect().width() - 80.0).clamp(300.0, 820.0));
                ui.spacing_mut().interact_size.y = 30.0;
                ui.spacing_mut().item_spacing.y = 10.0;
                self.header(ui);
                egui::ScrollArea::vertical()
                    .max_height((ctx.screen_rect().height() - 204.0).max(100.0))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        let step = &STEPS[self.step];
                        ui.label(table::bold(RichText::new(step.title).size(21.0)));
                        ui.label(step.instruction);
                        egui::ScrollArea::horizontal().show(ui, |ui| self.table(ui));
                        self.feedback(ui);
                    });
                ui.separator();
                self.controls(ui);
            })
            .should_close()
    }

    fn header(&self, ui: &mut Ui) {
        let palette = Palette::ui(ui);
        ui.horizontal(|ui| {
            ui.label(table::bold(
                RichText::new("Gantt walkthrough").color(palette.accent),
            ));
            ui.weak(format!("Step {} of {}", self.step + 1, STEPS.len()));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button("Close")
                    .on_hover_text("Exit walkthrough (Esc)")
                    .clicked()
                {
                    ui.close();
                }
                if ui.available_width() > 110.0 {
                    ui.weak("Practice plan");
                }
            });
        });
        let (track, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
        let pitch = (track.width() + 5.0) / STEPS.len() as f32;
        for index in 0..STEPS.len() {
            let fill = if index <= self.step {
                palette.accent
            } else {
                palette.line
            };
            let start = track.min + vec2(index as f32 * pitch, 0.0);
            ui.painter()
                .rect_filled(Rect::from_min_size(start, vec2(pitch - 5.0, 4.0)), 2, fill);
        }
    }

    fn feedback(&self, ui: &mut Ui) {
        let step = &STEPS[self.step];
        let palette = Palette::ui(ui);
        if let Some(error) = &self.error {
            ui.colored_label(palette.critical_text, error);
        } else if self.complete() {
            let mut result = step.result.to_owned();
            if self.step == STEPS.len() - 1 {
                let finish = |state: &SessionDraft| {
                    crate::locale::get()
                        .short_weekday_date(state.session().schedule().rows[2].finish.date)
                };
                result = format!(
                    "Kit ready moved from {} to {}. {result}",
                    finish(&self.states[self.step]),
                    finish(&self.states[self.step + 1])
                );
            }
            ui.colored_label(palette.accent, result);
        } else {
            ui.weak(step.tip);
        }
    }

    fn table(&mut self, ui: &mut Ui) {
        let palette = Palette::ui(ui);
        let step = &STEPS[self.step];
        let complete = self.complete();
        let practice = self.states.last().unwrap().session();
        let plan = practice.plan();
        let schedule = practice.schedule();
        let view = GanttView::default();
        let column = grid_column(&view, step.column);
        let (rect, _) = ui.allocate_exact_size(
            vec2(ui.available_width().max(560.0), HEADER + 3.0 * ROW),
            Sense::hover(),
        );
        let header = rect.with_max_y(rect.top() + HEADER);
        let body = rect.with_min_y(header.bottom());
        let widths = [
            36.0,
            (rect.width() * 0.21).max(116.0),
            76.0,
            60.0,
            60.0,
            104.0,
        ];
        let grid = Grid::new(rect.left(), widths.iter().sum(), &widths, 0.0);
        let timeline = Timeline {
            left: grid.edge(),
            right: rect.right(),
            start: plan.start,
            scale: (rect.right() - grid.edge()) / 5.0,
            offset: 0.0,
            working_axis: None,
        };
        let rows = [0, 1, 2];
        let layout = RowLayout {
            origin: body.top(),
            height: ROW,
            positions: &rows,
        };
        let painter = ui.painter().with_clip_rect(rect);
        paint_header(&painter, header, &grid, &timeline, plan, &view);
        for row in rows {
            let line = layout.rect(body, row);
            table::paint_row(&painter, line, palette, row, row == step.row, true);
            for (index, label) in COLUMN_LABELS.iter().take(grid.column_count()).enumerate() {
                let cell = grid.cell(line, index);
                let active = row == step.row && index == column;
                let label = format!("Practice row {} · {label}", row + 1);
                if active && !complete {
                    let id = ui.id().with(("practice-input", self.step));
                    let focus = (ui.is_enabled() && std::mem::take(&mut self.focus))
                        .then_some(table::EditFocus::SelectAll);
                    let hint = match step.column {
                        Column::Name => "New task name",
                        Column::Predecessors => "IDs",
                        _ => "1d",
                    };
                    let input = text_editor(
                        ui,
                        cell,
                        id,
                        &mut self.text,
                        focus,
                        hint,
                        FontId::proportional(13.0),
                    );
                    ui.ctx()
                        .accesskit_node_builder(input.id, |node| node.set_label(label));
                    if input.changed() {
                        self.error = None;
                    }
                    continue;
                }
                let value = if row < plan.tasks.len() {
                    gantt_cell_label(&view, practice, row, index, None, 0)
                } else if row == step.row {
                    match index {
                        0 => "+".into(),
                        1 => "Kit ready".into(),
                        2 => "1d".into(),
                        _ => continue,
                    }
                } else {
                    continue;
                };
                let response =
                    table::cell_response(ui, cell, ui.id().with((row, index)), Sense::hover());
                response.widget_info(|| WidgetInfo::labeled(egui::WidgetType::Label, true, &label));
                table::cell_access(&response, &label, &value, active);
                paint_label(
                    &painter,
                    cell,
                    &value,
                    13.0,
                    palette.ink,
                    !matches!(index, 1 | 5),
                    9.0,
                );
            }
        }
        let chart = painter.with_clip_rect(timeline.clip(body));
        paint_timescale(&chart, body, &timeline, plan, false);
        let indices = plan
            .tasks
            .iter()
            .enumerate()
            .map(|(i, task)| (task.id, i))
            .collect();
        paint_links(
            &chart,
            &timeline,
            plan,
            schedule,
            (&rows[..plan.tasks.len()], &indices),
            layout,
            &[],
        );
        for (row, timing) in schedule.rows.iter().enumerate() {
            paint_bar(
                &chart,
                &timeline,
                timing,
                false,
                layout.bar_y(row),
                None,
                &BarStyle::default(),
                None,
            );
        }
        let border = Stroke::new(1.0_f32, palette.line);
        for &edge in &grid.columns {
            painter.vline(edge, rect.y_range(), border);
        }
        painter.rect_stroke(rect, 0, border, StrokeKind::Inside);
        table::paint_selection(
            &painter,
            grid.cell(layout.rect(body, step.row), column),
            palette,
            false,
        );
    }

    fn controls(&mut self, ui: &mut Ui) {
        let last = self.step + 1 == STEPS.len();
        let complete = self.complete();
        let mut submit = false;
        ui.horizontal(|ui| {
            if ui
                .add_enabled(self.step > 0, egui::Button::new("Back"))
                .clicked()
            {
                self.go_to(self.step - 1);
                return;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if complete {
                    let next = menu::primary(ui, if last { "Finish" } else { "Next" });
                    if std::mem::take(&mut self.focus) {
                        next.request_focus();
                    }
                    if next.clicked() {
                        if last {
                            ui.close();
                        } else {
                            self.go_to(self.step + 1);
                        }
                    } else if ui.button("Try again").clicked() {
                        self.go_to(self.step);
                    }
                } else {
                    submit = menu::primary(ui, "Apply").clicked()
                        || ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
                    if ui.button("Show me").clicked() {
                        self.text = STEPS[self.step].example.into();
                        submit = true;
                    }
                }
            });
        });
        if submit {
            self.error = self.apply().err();
            self.focus = true;
        }
    }
}
