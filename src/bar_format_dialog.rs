use crate::{
    App,
    categories_dialog::color32,
    colour_dialog::{SWATCHES, swatch},
    theme::Palette,
};
use eframe::egui::{
    self, Align2, Color32, FontId, Id, Painter, Rect, RichText, Sense, Stroke, StrokeKind, Ui,
    pos2, vec2,
};
use jacaplan_core::{
    BarHeight, BarLabel, BarPattern, BarStyle, CategoryId, Command, Plan, Rgb, TaskId,
};
use std::collections::BTreeMap;

/// What the format dialog is editing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum FormatScope {
    Task,
    Category(CategoryId),
}

pub(super) struct FormatDraft {
    pub(super) task: TaskId,
    pub(super) scope: FormatScope,
    task_style: BarStyle,
    categories: BTreeMap<CategoryId, BarStyle>,
}

impl FormatDraft {
    pub(super) fn new(plan: &Plan, task: TaskId) -> Self {
        Self {
            task,
            scope: FormatScope::Task,
            task_style: plan.task_bar_style(task),
            categories: plan
                .categories
                .of(task)
                .map(|category| (category.id, category.bar))
                .collect(),
        }
    }

    fn style_mut(&mut self) -> &mut BarStyle {
        match self.scope {
            FormatScope::Task => &mut self.task_style,
            FormatScope::Category(id) => self.categories.entry(id).or_default(),
        }
    }

    /// The style the task would be drawn with if the draft were applied.
    fn effective(&self, plan: &Plan) -> BarStyle {
        plan.categories
            .of(self.task)
            .fold(self.task_style, |style, category| {
                style.then(
                    self.categories
                        .get(&category.id)
                        .copied()
                        .unwrap_or(category.bar),
                )
            })
    }

    /// Scopes whose style differs from the plan, in display order.
    fn changes(&self, plan: &Plan) -> Vec<FormatScope> {
        let mut changes = Vec::new();
        if self.task_style != plan.task_bar_style(self.task) {
            changes.push(FormatScope::Task);
        }
        for category in plan.categories.of(self.task) {
            if self.categories.get(&category.id) != Some(&category.bar) {
                changes.push(FormatScope::Category(category.id));
            }
        }
        changes
    }

    /// One undoable batch for every changed scope.
    pub(super) fn command(&self, plan: &Plan) -> Option<Command> {
        let changes = self.changes(plan);
        let mut commands = Vec::new();
        if changes.contains(&FormatScope::Task) {
            commands.push(Command::SetTaskBarStyle {
                tasks: vec![self.task],
                style: Some(self.task_style),
            });
        }
        if changes
            .iter()
            .any(|scope| matches!(scope, FormatScope::Category(_)))
        {
            let list = plan
                .categories
                .list
                .iter()
                .map(|category| {
                    let mut category = category.clone();
                    if let Some(style) = self.categories.get(&category.id) {
                        category.bar = *style;
                    }
                    category
                })
                .collect();
            commands.push(Command::SaveCategories(list));
        }
        (!commands.is_empty()).then_some(Command::Batch(commands))
    }
}

fn scope_name(plan: &Plan, scope: FormatScope) -> String {
    match scope {
        FormatScope::Task => "this task".into(),
        FormatScope::Category(id) => {
            let name = plan.categories.get(id).map_or("?", |c| c.name.as_str());
            let count = plan.categories.members(id).count();
            format!(
                "category “{name}” ({count} {})",
                if count == 1 { "task" } else { "tasks" }
            )
        }
    }
}

/// Where an unset setting comes from, for the task scope.
fn inherited<T: Copy>(
    plan: &Plan,
    draft: &FormatDraft,
    get: impl Fn(&BarStyle) -> Option<T>,
) -> Option<(T, String)> {
    plan.categories.of(draft.task).find_map(|category| {
        let style = draft
            .categories
            .get(&category.id)
            .copied()
            .unwrap_or(category.bar);
        get(&style).map(|value| (value, category.name.clone()))
    })
}

fn choice<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: &str,
    value: &mut Option<T>,
    options: &[T],
    name: impl Fn(T) -> &'static str,
    automatic: &str,
) {
    crate::menu::combo(id)
        .width(170.0)
        .selected_text(value.map_or(automatic.to_owned(), |value| name(value).to_owned()))
        .show_ui(ui, |ui| {
            ui.selectable_value(value, None, automatic);
            for &option in options {
                ui.selectable_value(value, Some(option), name(option));
            }
        });
}

/// A sample bar drawn with a style, for the dialog preview.
pub(super) fn paint_sample(
    painter: &Painter,
    rect: Rect,
    style: &BarStyle,
    automatic: Color32,
    label: &str,
) {
    let palette = Palette::current(painter.ctx());
    let color = style.fill.map_or(automatic, color32);
    let half = style.height.unwrap_or_default().half();
    let y = rect.center().y;
    let block = Rect::from_min_max(
        pos2(rect.left() + 14.0, y - half),
        pos2(rect.left() + rect.width() * 0.55, y + half),
    );
    match style.pattern.unwrap_or_default() {
        BarPattern::Solid => {
            painter.rect_filled(block, 2, color);
        }
        BarPattern::Hatched => {
            painter.rect_filled(block, 2, color.gamma_multiply(0.25));
            let clipped = painter.with_clip_rect(block);
            let mut x = block.left() - block.height();
            while x < block.right() {
                clipped.line_segment(
                    [
                        pos2(x, block.bottom()),
                        pos2(x + block.height(), block.top()),
                    ],
                    Stroke::new(1.5_f32, color),
                );
                x += 6.0;
            }
            painter.rect_stroke(block, 2, Stroke::new(1.0_f32, color), StrokeKind::Inside);
        }
        BarPattern::Outline => {
            painter.rect_stroke(block, 2, Stroke::new(2.0_f32, color), StrokeKind::Inside);
        }
    }
    if !label.is_empty() {
        painter.text(
            pos2(block.right() + 7.0, y),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(11.0),
            palette.muted,
        );
    }
}

impl App {
    pub(super) fn open_bar_format(&mut self, task: TaskId) {
        if self.finish_edit() && self.session.plan().index(task).is_some() {
            self.select(task, false);
            self.bar_format = Some(FormatDraft::new(self.session.plan(), task));
        }
    }

    pub(super) fn show_bar_format(&mut self, ctx: &egui::Context, mut draft: FormatDraft) {
        let plan = self.session.plan();
        let schedule = self.session.schedule();
        let Some(index) = plan.index(draft.task) else {
            return;
        };
        let task = &plan.tasks[index];
        let timing = &schedule.rows[index];
        let task_categories: Vec<_> = plan.categories.of(draft.task).collect();
        if let FormatScope::Category(id) = draft.scope
            && !task_categories.iter().any(|category| category.id == id)
        {
            draft.scope = FormatScope::Task;
        }
        let mut manage = false;
        let modal = egui::Modal::new(Id::new("bar-format")).show(ctx, |ui| {
            ui.set_width(500.0);
            let palette = Palette::ui(ui);
            ui.heading("Format bar");
            ui.label(RichText::new(format!("#{}  ·  {}", task.id, task.name)).weak());
            ui.add_space(6.0);
            ui.label(RichText::new("Apply this format to").strong());
            ui.horizontal_wrapped(|ui| {
                if ui
                    .selectable_label(draft.scope == FormatScope::Task, "This task only")
                    .clicked()
                {
                    draft.scope = FormatScope::Task;
                }
                for category in &task_categories {
                    let count = plan.categories.members(category.id).count();
                    let label = format!("All tasks in “{}” ({count})", category.name);
                    if ui
                        .selectable_label(draft.scope == FormatScope::Category(category.id), label)
                        .clicked()
                    {
                        draft.scope = FormatScope::Category(category.id);
                    }
                }
            });
            if task_categories.is_empty() {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(
                            "Add this task to a category to format all its tasks together.",
                        )
                        .size(12.0)
                        .weak(),
                    );
                    if ui.small_button("Categories…").clicked() {
                        manage = true;
                    }
                });
            }
            let (banner, detail) = match draft.scope {
                FormatScope::Task => (
                    "Editing this task only".to_owned(),
                    if task_categories.is_empty() {
                        "Settings left on Automatic use the standard bar.".to_owned()
                    } else {
                        "Settings left on Automatic follow this task's categories.".to_owned()
                    },
                ),
                FormatScope::Category(id) => {
                    let count = plan.categories.members(id).count();
                    let name = plan.categories.get(id).map_or("", |c| c.name.as_str());
                    (
                        format!(
                            "Editing category “{name}” · changes {count} {}",
                            if count == 1 { "task" } else { "tasks" }
                        ),
                        "A task's own format still wins over its category.".to_owned(),
                    )
                }
            };
            egui::Frame::new()
                .fill(palette.selected)
                .corner_radius(6)
                .inner_margin(egui::Margin::symmetric(10, 7))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(banner).strong().color(palette.accent));
                    ui.label(RichText::new(detail).size(12.0));
                });
            ui.add_space(6.0);
            let task_scope = draft.scope == FormatScope::Task;
            let fill_from = task_scope
                .then(|| inherited(plan, &draft, |style| style.fill))
                .flatten();
            let height_from = task_scope
                .then(|| inherited(plan, &draft, |style| style.height))
                .flatten();
            let pattern_from = task_scope
                .then(|| inherited(plan, &draft, |style| style.pattern))
                .flatten();
            let label_from = task_scope
                .then(|| inherited(plan, &draft, |style| style.label))
                .flatten();
            let automatic = |from: Option<(&'static str, String)>| {
                from.map_or_else(
                    || "Automatic".to_owned(),
                    |(value, name)| format!("From {name}: {value}"),
                )
            };
            let style = draft.style_mut();
            egui::Grid::new("bar-format-fields")
                .num_columns(2)
                .spacing([14.0, 8.0])
                .show(ui, |ui| {
                    ui.label("Colour");
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            if ui.radio(style.fill.is_none(), "Automatic").clicked() {
                                style.fill = None;
                            }
                            if let Some((color, name)) = &fill_from {
                                ui.label(RichText::new(format!("from {name}")).size(12.0).weak());
                                let (mark, _) =
                                    ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                                ui.painter().rect_filled(mark, 2, color32(*color));
                            }
                        });
                        ui.horizontal_wrapped(|ui| {
                            for (name, color) in SWATCHES {
                                if swatch(ui, name, color, style.fill == Some(color)) {
                                    style.fill = Some(color);
                                }
                            }
                            let mut custom = style.fill.unwrap_or(SWATCHES[0].1).0;
                            if egui::color_picker::color_edit_button_srgb(ui, &mut custom).changed()
                            {
                                style.fill = Some(Rgb(custom));
                            }
                        });
                    });
                    ui.end_row();
                    ui.label("Height");
                    choice(
                        ui,
                        "bar-format-height",
                        &mut style.height,
                        &BarHeight::ALL,
                        BarHeight::label,
                        &automatic(height_from.map(|(value, name)| (value.label(), name))),
                    );
                    ui.end_row();
                    ui.label("Pattern");
                    choice(
                        ui,
                        "bar-format-pattern",
                        &mut style.pattern,
                        &BarPattern::ALL,
                        BarPattern::label,
                        &automatic(pattern_from.map(|(value, name)| (value.label(), name))),
                    );
                    ui.end_row();
                    ui.label("Text beside bar");
                    choice(
                        ui,
                        "bar-format-label",
                        &mut style.label,
                        &BarLabel::ALL,
                        BarLabel::label,
                        &automatic(label_from.map(|(value, name)| (value.label(), name))),
                    );
                    ui.end_row();
                });
            if !style.is_default() && ui.button("Reset to Automatic").clicked() {
                *style = BarStyle::default();
            }
            ui.add_space(6.0);
            ui.label(RichText::new("Preview").strong());
            let effective = match draft.scope {
                FormatScope::Task => draft.effective(plan),
                FormatScope::Category(_) => *draft.style_mut(),
            };
            let automatic_color = if timing.critical() {
                palette.critical
            } else {
                palette.task_bar
            };
            let label = effective
                .label
                .map(|label| crate::board::bar_label_text(plan, schedule, index, label))
                .unwrap_or_default();
            let (preview, _) =
                ui.allocate_exact_size(vec2(ui.available_width(), 38.0), Sense::hover());
            ui.painter().rect_filled(preview, 4, palette.panel);
            ui.painter().rect_stroke(
                preview,
                4,
                Stroke::new(1.0_f32, palette.line),
                StrokeKind::Inside,
            );
            paint_sample(
                &ui.painter().with_clip_rect(preview),
                preview,
                &effective,
                automatic_color,
                &label,
            );
            let changes = draft.changes(plan);
            ui.add_space(4.0);
            ui.label(
                RichText::new(if changes.is_empty() {
                    "No changes yet.".to_owned()
                } else {
                    format!(
                        "Changes to apply: {}.",
                        changes
                            .iter()
                            .map(|&scope| scope_name(plan, scope))
                            .collect::<Vec<_>>()
                            .join(" and ")
                    )
                })
                .size(12.0)
                .weak(),
            );
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                (
                    ui.add_enabled_ui(!changes.is_empty(), |ui| {
                        crate::dialogs::primary(ui, "Apply format")
                    })
                    .inner,
                    ui.button("Cancel").clicked(),
                )
            })
            .inner
        });
        let (apply, cancel) = modal.inner;
        if manage {
            self.open_categories();
            return;
        }
        if cancel || modal.should_close() {
            return;
        }
        if apply {
            if let Some(command) = draft.command(self.session.plan())
                && self.command(command)
            {
                self.status = Some("Bar format updated".into());
            }
            return;
        }
        self.bar_format = Some(draft);
    }
}

#[cfg(test)]
mod tests {
    use super::FormatScope;
    use crate::{App, configure, tests::frame};
    use eframe::egui::{self, Context, PointerButton, Pos2, Shape};
    use jacaplan_core::{BarHeight, BarPattern, Category, Command, TaskId};
    use std::collections::BTreeSet;

    fn all_text(output: &egui::FullOutput) -> Vec<String> {
        output
            .shapes
            .iter()
            .filter_map(|item| match &item.shape {
                Shape::Text(text) => Some(text.galley.job.text.clone()),
                _ => None,
            })
            .collect()
    }

    fn click(app: &mut App, ctx: &Context, text: &str, button: PointerButton) {
        // Popups paint last, so the last match is the topmost one.
        click_nth(app, ctx, text, button, usize::MAX);
    }

    fn click_nth(app: &mut App, ctx: &Context, text: &str, button: PointerButton, nth: usize) {
        let output = frame(app, ctx, vec![]);
        let matches: Vec<Pos2> = output
            .shapes
            .iter()
            .filter_map(|item| match &item.shape {
                Shape::Text(shape) if shape.galley.job.text == text => {
                    Some(shape.pos + shape.galley.size() * 0.5)
                }
                _ => None,
            })
            .collect();
        let pos = *matches
            .get(nth.min(matches.len().saturating_sub(1)))
            .unwrap_or_else(|| panic!("{text} is visible"));
        crate::tests::click_at(app, ctx, pos, button, 6);
    }

    /// Heights of filled task bars painted in the chart, by bar colour.
    fn bar_heights(output: &egui::FullOutput, color: egui::Color32) -> Vec<f32> {
        output
            .shapes
            .iter()
            .filter_map(|item| match &item.shape {
                Shape::Rect(rect)
                    if rect.fill == color
                        && item.clip_rect.left() > 500.0
                        && rect.corner_radius == egui::CornerRadius::same(2) =>
                {
                    Some(rect.rect.height())
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn format_dialog_says_whether_it_edits_one_task_or_a_whole_category() {
        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        app.command(Command::SaveCategories(vec![Category::new("Nice to have")]));
        let category = app.session.plan().categories.list[0].id;
        let (task, other) = (TaskId(3), TaskId(6));
        app.command(Command::SetTaskCategories {
            tasks: vec![task, other],
            categories: BTreeSet::from([category]),
        });
        let task_color = crate::theme::Palette::LIGHT.task_bar;
        let initial_heights = bar_heights(&frame(&mut app, &ctx, vec![]), task_color);
        assert!(!initial_heights.is_empty());
        assert!(
            initial_heights.iter().all(|h| (*h - 12.0).abs() < 0.1),
            "{initial_heights:?}"
        );

        click(
            &mut app,
            &ctx,
            "Task B · Validate kit",
            PointerButton::Secondary,
        );
        click(&mut app, &ctx, "Format bar…", PointerButton::Primary);
        assert_eq!(app.bar_format.as_ref().unwrap().scope, FormatScope::Task);
        let text = all_text(&frame(&mut app, &ctx, vec![]));
        assert!(text.contains(&"Editing this task only".to_owned()));
        assert!(
            text.contains(&"Settings left on Automatic follow this task's categories.".to_owned())
        );

        click(
            &mut app,
            &ctx,
            "All tasks in “Nice to have” (2)",
            PointerButton::Primary,
        );
        assert_eq!(
            app.bar_format.as_ref().unwrap().scope,
            FormatScope::Category(category)
        );
        let text = all_text(&frame(&mut app, &ctx, vec![]));
        assert!(text.contains(&"Editing category “Nice to have” · changes 2 tasks".to_owned()));
        // The colour radio comes first, then the Height list.
        click_nth(&mut app, &ctx, "Automatic", PointerButton::Primary, 1);
        click(&mut app, &ctx, "Thick", PointerButton::Primary);
        let text = all_text(&frame(&mut app, &ctx, vec![]));
        assert!(text.contains(&"Changes to apply: category “Nice to have” (2 tasks).".to_owned()));
        click(&mut app, &ctx, "Apply format", PointerButton::Primary);
        assert!(app.bar_format.is_none());
        let plan = app.session.plan();
        assert_eq!(plan.categories.list[0].bar.height, Some(BarHeight::Thick));
        assert!(plan.task_styles.is_empty());
        // Both tasks in the category are drawn thick: Task B is critical, so
        // its automatic colour is the critical one; Review field guide has the standard task color.
        let output = frame(&mut app, &ctx, vec![]);
        assert!(
            bar_heights(&output, task_color).contains(&18.0),
            "{:?}",
            bar_heights(&output, task_color)
        );

        // Reopen at task scope to see the category settings the task inherits.
        click(
            &mut app,
            &ctx,
            "Task B · Validate kit",
            PointerButton::Secondary,
        );
        click(&mut app, &ctx, "Format bar…", PointerButton::Primary);
        assert_eq!(app.bar_format.as_ref().unwrap().task, task);
        let text = all_text(&frame(&mut app, &ctx, vec![]));
        assert!(
            text.contains(&"From Nice to have: Thick".to_owned()),
            "{text:?}"
        );
        let automatic_pattern = text.iter().filter(|t| *t == "Automatic").count();
        assert!(automatic_pattern >= 2);
        app.bar_format.as_mut().unwrap().style_mut().pattern = Some(BarPattern::Outline);
        click(&mut app, &ctx, "Apply format", PointerButton::Primary);
        let plan = app.session.plan();
        assert_eq!(plan.task_bar_style(task).pattern, Some(BarPattern::Outline));
        assert_eq!(plan.task_bar_style(other).pattern, None);
        assert_eq!(plan.bar_style(task).height, Some(BarHeight::Thick));

        app.command(Command::Undo);
        app.command(Command::Undo);
        assert!(app.session.plan().categories.list[0].bar.is_default());
    }
}
