use crate::{App, theme::Palette};
use eframe::egui::{self, Color32, FontId, Id, Painter, Rect, RichText, Stroke, Ui, pos2};
use jacaplan_core::{
    Category, CategoryId, Command, FontStyle, MAX_FONT_SIZE, MIN_FONT_SIZE, Plan, Rgb,
};

pub(super) struct CategoryDraft {
    rows: Vec<Category>,
    error: Option<String>,
    focus: Option<usize>,
}

impl CategoryDraft {
    pub(super) fn new(plan: &Plan) -> Self {
        Self {
            rows: plan.categories.list.clone(),
            error: None,
            focus: None,
        }
    }

    fn add(&mut self) {
        let mut number = self.rows.len() + 1;
        let name = loop {
            let name = format!("Category {number}");
            if !self
                .rows
                .iter()
                .any(|row| row.name.eq_ignore_ascii_case(&name))
            {
                break name;
            }
            number += 1;
        };
        self.rows.push(Category::new(name));
        self.focus = Some(self.rows.len() - 1);
    }
}

pub(super) fn color32(rgb: Rgb) -> Color32 {
    let [red, green, blue] = rgb.0;
    Color32::from_rgb(red, green, blue)
}

/// Text formatting for a table cell, built from a task's categories.
pub(super) fn text_format(style: &FontStyle, size: f32, color: Color32) -> egui::TextFormat {
    let line = Stroke::new(1.0_f32, color);
    egui::TextFormat {
        font_id: if style.bold {
            FontId::new(size, crate::table::bold_family())
        } else {
            FontId::proportional(size)
        },
        color,
        italics: style.italic,
        underline: if style.underline { line } else { Stroke::NONE },
        strikethrough: if style.strikethrough {
            line
        } else {
            Stroke::NONE
        },
        ..Default::default()
    }
}

fn sample(ui: &mut Ui, category: &Category) {
    let palette = Palette::ui(ui);
    let color = category.font.color.map_or(palette.ink, color32);
    let size = category.font.size.map_or(14.0, f32::from);
    let mut job = egui::text::LayoutJob::default();
    job.append("Sample task", 0.0, text_format(&category.font, size, color));
    let galley = ui.painter().layout_job(job);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(110.0, 30.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 3, palette.panel);
    let at = pos2(rect.left() + 6.0, rect.center().y - galley.size().y / 2.0);
    ui.painter().with_clip_rect(rect).galley(at, galley, color);
}

fn toggle(ui: &mut Ui, value: &mut bool, label: RichText, hover: &str) {
    if ui
        .add(egui::Button::selectable(*value, label).min_size(egui::vec2(26.0, 24.0)))
        .on_hover_text(hover)
        .clicked()
    {
        *value = !*value;
    }
}

enum RowAction {
    Up(usize),
    Down(usize),
    Remove(usize),
}

impl App {
    pub(super) fn open_categories(&mut self) {
        if self.finish_edit() {
            self.categories = Some(CategoryDraft::new(self.session.plan()));
        }
    }

    pub(super) fn toggle_task_category(
        &mut self,
        tasks: Vec<jacaplan_core::TaskId>,
        category: CategoryId,
        on: bool,
    ) {
        self.command(Command::ToggleTaskCategory {
            tasks,
            category,
            on,
        });
    }

    pub(super) fn show_categories(&mut self, ctx: &egui::Context, mut draft: CategoryDraft) {
        let plan = self.session.plan();
        let counts: Vec<usize> = draft
            .rows
            .iter()
            .map(|row| plan.categories.members(row.id).count())
            .collect();
        let mut action = None;
        let modal = egui::Modal::new(Id::new("categories")).show(ctx, |ui| {
            ui.set_width(800.0);
            ui.heading("Task categories");
            ui.label(
                RichText::new(
                    "Tasks can have no category, one, or several. Right-click a task to set its categories. \
                     When a task has several, emphasis adds up and the first category in this list sets size and colour.",
                )
                .weak(),
            );
            ui.add_space(6.0);
            egui::ScrollArea::vertical()
                .max_height((ctx.screen_rect().height() - 260.0).max(160.0))
                .show(ui, |ui| {
                    if draft.rows.is_empty() {
                        ui.label(
                            RichText::new("No categories yet. Add one, such as Nice to have or Future feature.")
                                .weak(),
                        );
                    }
                    let last = draft.rows.len().saturating_sub(1);
                    let focus = draft.focus.take();
                    for (index, row) in draft.rows.iter_mut().enumerate() {
                        ui.push_id(("category", index), |ui| {
                            ui.horizontal(|ui| {
                                let name = ui.add(
                                    egui::TextEdit::singleline(&mut row.name)
                                        .hint_text("Category name")
                                        .desired_width(150.0),
                                );
                                if focus == Some(index) {
                                    name.request_focus();
                                }
                                let font = &mut row.font;
                                toggle(ui, &mut font.bold, RichText::new("B").strong(), "Bold");
                                toggle(ui, &mut font.italic, RichText::new("I").italics(), "Italic");
                                toggle(ui, &mut font.underline, RichText::new("U").underline(), "Underline");
                                toggle(ui, &mut font.strikethrough, RichText::new("S").strikethrough(), "Strikethrough");
                                let mut sized = font.size.is_some();
                                if ui.checkbox(&mut sized, "Size").on_hover_text("Set a font size").changed() {
                                    font.size = sized.then_some(14);
                                }
                                if let Some(size) = &mut font.size {
                                    ui.add(
                                        egui::DragValue::new(size)
                                            .range(MIN_FONT_SIZE..=MAX_FONT_SIZE)
                                            .suffix(" pt"),
                                    );
                                }
                                let mut colored = font.color.is_some();
                                if ui.checkbox(&mut colored, "Colour").on_hover_text("Set a text colour").changed() {
                                    font.color = colored.then_some(Rgb([172, 65, 32]));
                                }
                                if let Some(color) = &mut font.color {
                                    egui::color_picker::color_edit_button_srgb(ui, &mut color.0);
                                }
                                let mut barred = row.bar.fill.is_some();
                                if ui
                                    .checkbox(&mut barred, "Bar")
                                    .on_hover_text("Colour the Gantt bars of tasks in this category")
                                    .changed()
                                {
                                    row.bar.fill = barred.then_some(crate::colour_dialog::SWATCHES[2].1);
                                }
                                if let Some(fill) = &mut row.bar.fill {
                                    egui::color_picker::color_edit_button_srgb(ui, &mut fill.0);
                                }
                                sample(ui, row);
                                if ui.add_enabled(index > 0, egui::Button::new("↑").small()).on_hover_text("Move up").clicked() {
                                    action = Some(RowAction::Up(index));
                                }
                                if ui.add_enabled(index < last, egui::Button::new("↓").small()).on_hover_text("Move down").clicked() {
                                    action = Some(RowAction::Down(index));
                                }
                                let used = counts.get(index).copied().unwrap_or(0);
                                let hover = match used {
                                    0 => "Delete category".to_owned(),
                                    1 => "Delete category and remove it from 1 task".to_owned(),
                                    count => format!("Delete category and remove it from {count} tasks"),
                                };
                                if ui.small_button("×").on_hover_text(hover).clicked() {
                                    action = Some(RowAction::Remove(index));
                                }
                            });
                        });
                    }
                });
            if ui.button("+ Category").clicked() {
                draft.add();
            }
            if let Some(error) = &draft.error {
                ui.label(RichText::new(error).color(ui.visuals().error_fg_color));
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let save = crate::dialogs::primary(ui, "Save categories");
                (save, ui.button("Cancel").clicked())
            })
            .inner
        });
        match action {
            Some(RowAction::Up(index)) => draft.rows.swap(index, index - 1),
            Some(RowAction::Down(index)) => draft.rows.swap(index, index + 1),
            Some(RowAction::Remove(index)) => {
                draft.rows.remove(index);
            }
            None => {}
        }
        let (save, cancel) = modal.inner;
        if cancel || modal.should_close() {
            return;
        }
        if save {
            let rows = draft.rows.clone();
            match self.session.preview(Command::SaveCategories(rows.clone())) {
                Ok(_) => {
                    self.command(Command::SaveCategories(rows));
                    self.status = Some("Categories saved".into());
                    return;
                }
                Err(error) => draft.error = Some(error.to_string()),
            }
        }
        self.categories = Some(draft);
    }
}

/// Paint styled single-line text clipped to a cell, like `table::paint_label`.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_styled_label(
    painter: &Painter,
    rect: Rect,
    text: &str,
    size: f32,
    color: Color32,
    center: bool,
    inset: f32,
    style: &FontStyle,
) {
    let mut job = egui::text::LayoutJob::default();
    job.append(text, 0.0, text_format(style, size, color));
    let (position, galley) = crate::table::label_layout(painter, rect, job, center, inset);
    painter.with_clip_rect(rect).galley(position, galley, color);
}

pub(super) fn row_font_size(font: &FontStyle, size: f32) -> f32 {
    font.size
        .map_or(size, |points| size * f32::from(points) / 14.0)
}

/// Paint a Gantt table cell in the task's category style. Warning colours
/// such as critical or inactive keep priority over the category colour.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_row_label(
    painter: &Painter,
    rect: Rect,
    text: &str,
    size: f32,
    color: Color32,
    center: bool,
    inset: f32,
    font: &FontStyle,
    ink: Color32,
) {
    if font.is_default() {
        crate::table::paint_label(painter, rect, text, size, color, center, inset);
        return;
    }
    let color = if color == ink {
        font.color.map_or(color, color32)
    } else {
        color
    };
    paint_styled_label(
        painter,
        rect,
        text,
        row_font_size(font, size),
        color,
        center,
        inset,
        font,
    );
}

#[cfg(test)]
mod tests {
    use crate::{App, configure, tests::frame};
    use eframe::egui::{self, Context, Event, Modifiers, PointerButton, Pos2, Shape};
    use jacaplan_core::{Command, GanttField, TaskId};

    fn texts(output: &egui::FullOutput, label: &str) -> Vec<(Pos2, egui::Color32)> {
        output
            .shapes
            .iter()
            .filter_map(|item| match &item.shape {
                Shape::Text(text) if text.galley.job.text == label => Some((
                    text.pos + text.galley.size() * 0.5,
                    text.galley.job.sections[0].format.color,
                )),
                _ => None,
            })
            .collect()
    }

    fn click(app: &mut App, ctx: &Context, label: &str, button: PointerButton) {
        let output = frame(app, ctx, vec![]);
        // Popups paint last, so the last match is the topmost one.
        let pos = texts(&output, label)
            .last()
            .unwrap_or_else(|| panic!("{label} is visible"))
            .0;
        crate::tests::click_at(app, ctx, pos, button, 6);
    }

    #[test]
    fn set_up_categories_assign_them_by_right_click_and_style_the_row() {
        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        let task = TaskId(3);
        let name = app.session.plan().tasks[app.session.plan().index(task).unwrap()]
            .name
            .clone();
        assert_eq!(texts(&frame(&mut app, &ctx, vec![]), &name).len(), 1);

        crate::tests::open_project_menu(&mut app, &ctx);
        click(&mut app, &ctx, "Task categories", PointerButton::Primary);
        assert!(app.categories.is_some());
        assert!(app.session.plan().categories.list.is_empty());
        click(&mut app, &ctx, "+ Category", PointerButton::Primary);
        // The new name is selected for typing.
        frame(
            &mut app,
            &ctx,
            vec![
                Event::Key {
                    key: egui::Key::A,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Modifiers::COMMAND,
                },
                Event::Text("Nice to have".into()),
            ],
        );
        click(&mut app, &ctx, "B", PointerButton::Primary);
        click(&mut app, &ctx, "Save categories", PointerButton::Primary);
        assert!(app.categories.is_none());
        let category = &app.session.plan().categories.list[0];
        assert_eq!(category.name, "Nice to have");
        assert!(category.font.bold);
        let id = category.id;

        click(&mut app, &ctx, &name, PointerButton::Secondary);
        click(&mut app, &ctx, "Categories", PointerButton::Primary);
        click(&mut app, &ctx, "Nice to have", PointerButton::Primary);
        assert!(app.session.plan().categories.has(task, id));
        // Summary tasks and explicitly styled tasks use the same bold font as the BOM.
        let is_bold = |output: &egui::FullOutput, label: &str| {
            output.shapes.iter().any(|shape| {
                matches!(&shape.shape,
                Shape::Text(t) if t.galley.job.text == label &&
                    t.galley.job.sections[0].format.font_id.family == crate::table::bold_family())
            })
        };
        let drawn = frame(&mut app, &ctx, vec![]);
        assert_eq!(texts(&drawn, &name).len(), 1);
        assert!(is_bold(&drawn, &name));
        assert!(is_bold(&drawn, &app.session.plan().tasks[0].name));

        // The Categories column shows and edits the names.
        let plan = app.session.plan();
        let index = plan.index(task).unwrap();
        assert_eq!(
            crate::gantt_fields::text(&app.session, index, GanttField::Categories, false, 0),
            "Nice to have"
        );
        let mut edits = crate::gantt_fields::TaskEdits::new(plan, app.session.schedule(), index);
        assert!(edits.edit(GanttField::Categories, "Missing").is_err());

        assert!(app.command(Command::Undo));
        assert!(!app.session.plan().categories.has(task, id));
        let undone = frame(&mut app, &ctx, vec![]);
        assert!(!is_bold(&undone, &name));
        assert!(is_bold(&undone, &app.session.plan().tasks[0].name));
    }
}
