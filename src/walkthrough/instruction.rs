//! The guide is laid out before the planner knows which widgets are visible.
//! Reserve a paint slot behind the label, then mark the exact phrase when the
//! matching control is resolved later in the same frame.
use super::{App, Exercise, Step, spotlight};
use crate::{table, theme::Palette};
use eframe::egui::{self, FontId, Galley, Painter, Pos2, Shape, TextFormat, Ui, text::LayoutJob};
use std::{ops::Range, sync::Arc};

pub(super) struct Instruction {
    painter: Painter,
    background: egui::layers::ShapeIdx,
    origin: Pos2,
    galley: Arc<Galley>,
    phrases: Vec<Range<usize>>,
}

impl Step {
    pub(super) fn prompt(&self, app: &App) -> String {
        let plan = app.session.plan();
        let row = match self.exercise {
            Exercise::Link => 0,
            Exercise::Connect => 1,
            Exercise::AssignFirst => {
                let value = super::exercises::assignment_entry(plan);
                let label = if value.starts_with('#') {
                    "resource ID"
                } else {
                    "name"
                };
                return self
                    .instruction
                    .replace("{person}", &format!("{label} (`{value}`)"));
            }
            _ => return self.instruction.into(),
        };
        let id = plan.tasks[row].id;
        self.instruction.replace("{id}", &id.to_string())
    }
}

impl Instruction {
    fn layout(ui: &Ui, title: &str, body: &str) -> (Arc<Galley>, Vec<Range<usize>>) {
        let palette = Palette::ui(ui);
        let mut job = LayoutJob::default();
        let mut append = |text: &str, bold, color| {
            let font = if bold {
                FontId::new(14.0, table::bold_family())
            } else {
                FontId::proportional(14.0)
            };
            job.append(text, 0.0, TextFormat::simple(font, color));
        };
        append(title, true, palette.ink);
        append("   ", false, palette.ink);
        // Galley rows count characters, not UTF-8 bytes.
        let mut offset = title.chars().count() + 3;
        let mut phrases = Vec::new();
        for (index, chunk) in body.split(['[', ']']).enumerate() {
            let start = offset;
            for (n, span) in chunk.split('`').enumerate() {
                append(span, n % 2 == 1, palette.ink);
                offset += span.chars().count();
            }
            if index % 2 == 1 {
                phrases.push(start..offset);
            }
        }
        job.wrap.max_width = ui.available_width();
        (ui.fonts(|f| f.layout_job(job)), phrases)
    }

    pub(super) fn show(ui: &mut Ui, app: &App, step: &Step, setup: bool, feedback: bool) -> Self {
        // Keep the planner still when the instructions give way to the result.
        let (galley, phrases, extra) = if setup {
            let (text, _) = Self::layout(
                ui,
                step.title,
                "Choose `Set up` to add the examples needed for this lesson, or `Back` to practise the previous step.",
            );
            (text, Vec::new(), 0.)
        } else {
            let (prompt, phrases) = Self::layout(ui, step.title, &step.prompt(app));
            let (result, _) =
                Self::layout(ui, step.title, &step.exercise.feedback(app, step.result));
            let diff = result.size().y - prompt.size().y;
            if feedback {
                (result, Vec::new(), -diff)
            } else {
                (prompt, phrases, diff)
            }
        };
        let painter = ui.painter().clone();
        let background = painter.add(Shape::Noop);
        let origin = ui.label(galley.clone()).rect.min;
        if extra > 0. {
            ui.add_space(extra);
        }
        Self {
            painter,
            background,
            origin,
            galley,
            phrases,
        }
    }

    pub(super) fn highlight(self, index: usize) {
        let Some(phrase) = self.phrases.get(index) else {
            return;
        };
        let accent = Palette::current(self.painter.ctx()).accent;
        let pulse = spotlight::pulse(&self.painter);
        let fill = accent.gamma_multiply(0.17 + 0.12 * pulse);
        let mut shapes = Vec::new();
        let mut offset = 0;
        for row in &self.galley.rows {
            let start = phrase.start.saturating_sub(offset);
            let end = phrase.end.saturating_sub(offset).min(row.glyphs.len());
            offset += row.char_count_including_newline();
            if start >= end {
                continue;
            }
            let mut rect = row.rect().translate(self.origin.to_vec2());
            rect.max.x = rect.min.x + row.x_offset(end);
            rect.min.x += row.x_offset(start);
            shapes.push(Shape::rect_filled(
                rect.expand2(egui::vec2(1.0, 0.0)),
                3,
                fill,
            ));
            shapes.push(Shape::line_segment(
                [rect.left_bottom(), rect.right_bottom()],
                (1.5, accent),
            ));
        }
        self.painter.set(self.background, shapes);
    }
}
