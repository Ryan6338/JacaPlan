use crate::{App, categories_dialog::color32, theme::Palette};
use eframe::egui::{self, Color32, Id, RichText, Sense, Stroke, StrokeKind, Ui, vec2};
use jacaplan_core::{CategoryId, Command, Plan, Rgb, TaskId};
use std::collections::BTreeSet;

/// Bar colours offered as one-click swatches.
pub(super) const SWATCHES: [(&str, Rgb); 10] = [
    ("Blue", Rgb([46, 85, 198])),
    ("Teal", Rgb([8, 119, 122])),
    ("Green", Rgb([46, 139, 63])),
    ("Yellow", Rgb([204, 160, 0])),
    ("Orange", Rgb([214, 120, 22])),
    ("Red", Rgb([190, 45, 45])),
    ("Pink", Rgb([200, 70, 140])),
    ("Purple", Rgb([124, 77, 186])),
    ("Brown", Rgb([140, 90, 50])),
    ("Grey", Rgb([110, 118, 130])),
];

pub(super) struct ColourDraft {
    pub(super) task: TaskId,
    pub(super) fill: Option<Rgb>,
    pub(super) categories: BTreeSet<CategoryId>,
    original: BTreeSet<CategoryId>,
    pub(super) subtasks: bool,
}

impl ColourDraft {
    pub(super) fn new(plan: &Plan, task: TaskId) -> Self {
        let categories: BTreeSet<_> = plan.categories.of(task).map(|c| c.id).collect();
        Self {
            task,
            fill: plan.task_bar_style(task).fill,
            original: categories.clone(),
            categories,
            subtasks: false,
        }
    }

    /// One undoable batch: each task keeps the parts of its bar style that
    /// this dialog does not edit, and only changed categories are touched.
    pub(super) fn command(&self, plan: &Plan) -> Command {
        let tasks = plan.with_subtasks(self.task, self.subtasks);
        let mut commands: Vec<_> = tasks
            .iter()
            .map(|&task| {
                let mut style = plan.task_bar_style(task);
                style.fill = self.fill;
                Command::SetTaskBarStyle {
                    tasks: vec![task],
                    style: Some(style),
                }
            })
            .collect();
        for &category in self.categories.symmetric_difference(&self.original) {
            commands.push(Command::ToggleTaskCategory {
                tasks: tasks.clone(),
                category,
                on: self.categories.contains(&category),
            });
        }
        if self.subtasks {
            // Ticked categories also reach subtasks that did not have them.
            for &category in self.categories.intersection(&self.original) {
                commands.push(Command::ToggleTaskCategory {
                    tasks: tasks.clone(),
                    category,
                    on: true,
                });
            }
        }
        Command::Batch(commands)
    }
}

/// A square colour button. Returns true when clicked.
pub(super) fn swatch(ui: &mut Ui, name: &str, color: Rgb, selected: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
    let palette = Palette::ui(ui);
    ui.painter()
        .rect_filled(rect.shrink(2.0), 4, color32(color));
    if selected {
        ui.painter().rect_stroke(
            rect,
            5,
            Stroke::new(2.0_f32, palette.ink),
            StrokeKind::Inside,
        );
    } else if response.hovered() {
        ui.painter().rect_stroke(
            rect,
            5,
            Stroke::new(1.0_f32, palette.muted),
            StrokeKind::Inside,
        );
    }
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, selected, name));
    response.on_hover_text(name).clicked()
}

fn mark(ui: &mut Ui, color: Option<Color32>) {
    let (rect, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
    match color {
        Some(color) => ui.painter().rect_filled(rect.shrink(1.0), 3, color),
        None => ui.painter().rect_stroke(
            rect.shrink(1.5),
            3,
            Stroke::new(1.0_f32, Palette::ui(ui).line),
            StrokeKind::Inside,
        ),
    };
}

impl App {
    pub(super) fn open_colour(&mut self, task: TaskId) {
        if self.finish_edit() {
            self.select(task, false);
            self.colour = Some(ColourDraft::new(self.session.plan(), task));
        }
    }

    pub(super) fn show_colour(&mut self, ctx: &egui::Context, mut draft: ColourDraft) {
        let plan = self.session.plan();
        let Some(index) = plan.index(draft.task) else {
            return;
        };
        let task = &plan.tasks[index];
        let subtasks = plan.subtree_end(index) - index - 1;
        let mut manage = false;
        let modal = egui::Modal::new(Id::new("task-colour")).show(ctx, |ui| {
            ui.set_width(430.0);
            ui.heading("Colour and category");
            ui.label(RichText::new(format!("#{}  ·  {}", task.id, task.name)).weak());
            ui.add_space(6.0);
            ui.label(RichText::new("Bar colour").strong());
            ui.horizontal(|ui| {
                if ui
                    .radio(draft.fill.is_none(), "Automatic")
                    .on_hover_text("Use the category colour, or the normal and critical colours")
                    .clicked()
                {
                    draft.fill = None;
                }
                let automatic = plan
                    .categories
                    .of(draft.task)
                    .find(|category| category.bar.fill.is_some())
                    .map_or_else(
                        || "normal and critical colours".to_owned(),
                        |category| format!("from category {}", category.name),
                    );
                ui.label(RichText::new(automatic).size(12.0).weak());
            });
            ui.horizontal_wrapped(|ui| {
                for (name, color) in SWATCHES {
                    if swatch(ui, name, color, draft.fill == Some(color)) {
                        draft.fill = Some(color);
                    }
                }
                let mut custom = draft.fill.unwrap_or(SWATCHES[0].1).0;
                if egui::color_picker::color_edit_button_srgb(ui, &mut custom)
                    .on_hover_text("Choose any colour")
                    .changed()
                {
                    draft.fill = Some(Rgb(custom));
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Categories").strong());
                if ui.small_button("Manage…").clicked() {
                    manage = true;
                }
            });
            if plan.categories.list.is_empty() {
                ui.label(RichText::new("No categories yet. Choose Manage… to add some.").weak());
            }
            for category in &plan.categories.list {
                ui.horizontal(|ui| {
                    let mut on = draft.categories.contains(&category.id);
                    if ui.checkbox(&mut on, &category.name).changed() {
                        if on {
                            draft.categories.insert(category.id);
                        } else {
                            draft.categories.remove(&category.id);
                        }
                    }
                    mark(ui, category.bar.fill.map(color32));
                });
            }
            if !plan.categories.list.is_empty() {
                ui.label(
                    RichText::new(
                        "A task's own colour wins. Without one, its first category with a bar colour sets it.",
                    )
                    .size(12.0)
                    .weak(),
                );
            }
            if subtasks > 0 {
                ui.add_space(6.0);
                let label = if subtasks == 1 {
                    "Also apply to its subtask".to_owned()
                } else {
                    format!("Also apply to all {subtasks} subtasks")
                };
                ui.checkbox(&mut draft.subtasks, label);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                (
                    crate::dialogs::primary(ui, "Apply"),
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
            let command = draft.command(self.session.plan());
            if self.command(command) {
                self.status = Some("Colour and categories updated".into());
            }
            return;
        }
        self.colour = Some(draft);
    }
}

#[cfg(test)]
mod tests {
    use super::SWATCHES;
    use crate::{App, categories_dialog::color32, configure, tests::frame};
    use eframe::egui::{self, Context, PointerButton, Pos2, Shape};
    use jacaplan_core::{BarStyle, Category, Command, TaskId};

    fn label(output: &egui::FullOutput, text: &str) -> Option<Pos2> {
        output
            .shapes
            .iter()
            .rev()
            .find_map(|item| match &item.shape {
                Shape::Text(shape) if shape.galley.job.text == text => {
                    Some(shape.pos + shape.galley.size() * 0.5)
                }
                _ => None,
            })
    }

    fn filled(output: &egui::FullOutput, color: egui::Color32) -> Vec<egui::Rect> {
        output
            .shapes
            .iter()
            .filter_map(|item| match &item.shape {
                Shape::Rect(rect) if rect.fill == color => Some(rect.rect),
                _ => None,
            })
            .collect()
    }

    fn click_at(app: &mut App, ctx: &Context, pos: Pos2, button: PointerButton) {
        crate::tests::click_at(app, ctx, pos, button, 6);
    }

    fn click(app: &mut App, ctx: &Context, text: &str, button: PointerButton) {
        let pos =
            label(&frame(app, ctx, vec![]), text).unwrap_or_else(|| panic!("{text} is visible"));
        click_at(app, ctx, pos, button);
    }

    #[test]
    fn colour_a_summary_and_its_subtasks_then_colour_by_category() {
        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        let (name, red) = SWATCHES[5];
        assert_eq!(name, "Red");
        let red32 = color32(red);
        assert!(filled(&frame(&mut app, &ctx, vec![]), red32).is_empty());

        click(&mut app, &ctx, "Hardware", PointerButton::Secondary);
        click(
            &mut app,
            &ctx,
            "Colour and category…",
            PointerButton::Primary,
        );
        assert!(app.colour.is_some());
        let output = frame(&mut app, &ctx, vec![]);
        let swatch = filled(&output, red32)[0].center();
        click_at(&mut app, &ctx, swatch, PointerButton::Primary);
        assert_eq!(app.colour.as_ref().unwrap().fill, Some(red));
        click(
            &mut app,
            &ctx,
            "Also apply to all 2 subtasks",
            PointerButton::Primary,
        );
        click(&mut app, &ctx, "Apply", PointerButton::Primary);
        assert!(app.colour.is_none());
        let plan = app.session.plan();
        for id in [1, 2, 3] {
            assert_eq!(plan.bar_style(TaskId(id)).fill, Some(red), "task {id}");
        }
        assert_eq!(plan.bar_style(TaskId(5)).fill, None);
        // Two task bars are red; the summary uses red lines.
        assert_eq!(filled(&frame(&mut app, &ctx, vec![]), red32).len(), 2);
        // One apply is one undo.
        app.command(Command::Undo);
        assert!(app.session.plan().task_styles.is_empty());

        // A category's bar colour colours its tasks.
        let (_, green) = SWATCHES[2];
        app.command(Command::SaveCategories(vec![Category {
            bar: BarStyle {
                fill: Some(green),
                ..BarStyle::default()
            },
            ..Category::new("Future feature")
        }]));
        click(
            &mut app,
            &ctx,
            "Draft field guide",
            PointerButton::Secondary,
        );
        click(
            &mut app,
            &ctx,
            "Colour and category…",
            PointerButton::Primary,
        );
        click(&mut app, &ctx, "Future feature", PointerButton::Primary);
        click(&mut app, &ctx, "Apply", PointerButton::Primary);
        let task = TaskId(5);
        let category = app.session.plan().categories.list[0].id;
        assert!(app.session.plan().categories.has(task, category));
        assert!(!app.session.plan().task_styles.contains_key(&task));
        assert_eq!(app.session.plan().bar_style(task).fill, Some(green));
        assert_eq!(
            filled(&frame(&mut app, &ctx, vec![]), color32(green)).len(),
            1
        );
    }
}
