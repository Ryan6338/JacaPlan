//! Paint the lesson after the planner has resolved the current control. A
//! painter keeps the text out of hit testing. Only the buttons accept input.
use super::{App, Exercise, Step, spotlight};
use crate::{table, theme::Palette};
use eframe::egui::{
    self, Context, FontId, Galley, Id, Painter, Pos2, Rect, RectAlign, Shape, TextFormat, Vec2,
    accesskit, text::LayoutJob, vec2,
};
use std::{ops::Range, sync::Arc};

impl Step {
    // Keep both report actions clear, even when the toolbar wraps. The
    // spotlight still follows just the button relevant to the current phrase.
    pub(super) fn instruction_anchor(&self, ctx: &Context, active: Rect) -> Rect {
        if self.exercise != Exercise::Preview {
            return active;
        }
        super::script::report_buttons()
            .into_iter()
            .filter_map(|button| button.rect(ctx))
            .fold(active, Rect::union)
    }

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

fn layout(
    ctx: &Context,
    title: &str,
    body: &str,
    width: f32,
    active: Option<usize>,
) -> (Arc<Galley>, Option<Range<usize>>) {
    let palette = Palette::current(ctx);
    let mut job = LayoutJob::default();
    job.append(
        &format!("{title}\n"),
        0.0,
        TextFormat {
            line_height: Some(23.0),
            ..TextFormat::simple(FontId::new(15.0, table::bold_family()), palette.accent)
        },
    );
    // Galley rows count characters, not UTF-8 bytes.
    let mut offset = title.chars().count() + 1;
    let mut phrase = None;
    for (index, chunk) in body.split(['[', ']']).enumerate() {
        let start = offset;
        for (n, span) in chunk.split('`').enumerate() {
            let font = if n % 2 == 1 {
                FontId::new(14.0, table::bold_family())
            } else {
                FontId::proportional(14.0)
            };
            job.append(
                span,
                0.0,
                TextFormat {
                    line_height: Some(18.0),
                    ..TextFormat::simple(font, palette.ink)
                },
            );
            offset += span.chars().count();
        }
        if index % 2 == 1 && active == Some(index / 2) {
            phrase = Some(start..offset);
        }
    }
    job.wrap.max_width = width;
    (ctx.fonts(|f| f.layout_job(job)), phrase)
}

fn position(bounds: Rect, size: Vec2, anchor: Option<Rect>) -> Rect {
    let fallback = Rect::from_min_size(bounds.max - size, size);
    let Some(target) = anchor.filter(Rect::is_positive) else {
        return fallback;
    };
    // Slide along the edge of the target before trying a different side.
    // This also places instructions for Set up and Finish below the toolbar.
    let limits = Rect::from_min_max(bounds.min, (bounds.max - size).max(bounds.min));
    // Leave the arrows on either side of a network card in view.
    let sides = if target.height() > 60.0 {
        [
            RectAlign::BOTTOM,
            RectAlign::TOP,
            RectAlign::RIGHT,
            RectAlign::LEFT,
        ]
    } else {
        [
            RectAlign::RIGHT,
            RectAlign::LEFT,
            RectAlign::BOTTOM,
            RectAlign::TOP,
        ]
    };
    for side in sides {
        let suggested = side.align_rect(&target, size, 16.0);
        let card = Rect::from_min_size(limits.clamp(suggested.min), size);
        if !card.intersects(target.expand(12.0)) {
            return card;
        }
    }
    fallback
}

const INSTRUCTION: &str = "walkthrough-instruction";

pub(super) fn painter(ctx: &Context) -> Painter {
    ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        Id::new(INSTRUCTION),
    ))
}

pub(super) enum Mode {
    Demo,
    Practice,
    Complete,
    Answer,
    Tab(&'static str),
}

const PADDING: Vec2 = vec2(14., 11.);
const ROW_HEIGHT: f32 = crate::menu_layout::ROW_HEIGHT;

pub(super) fn controls(painter: &Painter, card: Rect) -> egui::Ui {
    let inner = card.shrink2(PADDING);
    let row = inner.with_min_y(inner.bottom() - ROW_HEIGHT);
    painter.hline(
        inner.x_range(),
        row.top() - 6.,
        (1., Palette::current(painter.ctx()).line),
    );
    let mut ui = egui::Ui::new(
        painter.ctx().clone(),
        painter.layer_id().id.with("buttons"),
        egui::UiBuilder::new()
            .layer_id(painter.layer_id())
            .max_rect(row)
            .layout(egui::Layout::right_to_left(egui::Align::Center)),
    );
    ui.spacing_mut().item_spacing.x = 5.;
    ui
}

pub(super) fn show(
    painter: &Painter,
    app: &App,
    step: &Step,
    anchor: Option<Rect>,
    phrase: Option<usize>,
    mode: Mode,
) -> Rect {
    let ctx = painter.ctx();
    let body = if let Mode::Tab(label) = mode {
        format!("Click the `{label}` tab to continue.")
    } else if !step.exercise.ready(app) {
        "Choose `Set up` to add the examples needed for this lesson, or `Back` to practise the previous step.".into()
    } else if matches!(mode, Mode::Complete | Mode::Answer) {
        step.exercise.feedback(app, step.result)
    } else {
        step.prompt(app)
    };
    let bounds = ctx.available_rect().shrink(10.0);
    let width = (bounds.width() - 2.0 * PADDING.x).clamp(100.0, 332.0);
    let (galley, highlight) = layout(ctx, step.title, &body, width, phrase);
    let mut size = galley.size();
    if matches!(mode, Mode::Demo | Mode::Complete) {
        size.x = width;
        size.y += ROW_HEIGHT + 12.;
    }
    let card = position(bounds, size + PADDING * 2.0, anchor);
    let origin = card.min + PADDING;
    let palette = Palette::current(ctx);
    painter.add(ctx.style().visuals.popup_shadow.as_shape(card, 10));
    painter.rect(
        card,
        10,
        palette.panel,
        (1.0, palette.secondary),
        egui::StrokeKind::Inside,
    );
    if let Some(phrase) = highlight {
        highlight_phrase(painter, &galley, origin, phrase);
    }
    ctx.accesskit_node_builder(Id::new(INSTRUCTION), |node| {
        node.set_role(accesskit::Role::Label);
        node.set_value(galley.text());
        node.set_live(accesskit::Live::Polite);
        node.set_bounds(accesskit::Rect {
            x0: card.left().into(),
            y0: card.top().into(),
            x1: card.right().into(),
            y1: card.bottom().into(),
        });
    });
    painter.galley(origin, galley, palette.ink);
    card
}

fn highlight_phrase(painter: &Painter, galley: &Galley, origin: Pos2, phrase: Range<usize>) {
    let accent = Palette::current(painter.ctx()).accent;
    let pulse = spotlight::pulse(painter);
    let fill = accent.gamma_multiply(0.17 + 0.12 * pulse);
    let mut shapes = Vec::new();
    let mut offset = 0;
    for row in &galley.rows {
        let start = phrase.start.saturating_sub(offset);
        let end = phrase.end.saturating_sub(offset).min(row.glyphs.len());
        offset += row.char_count_including_newline();
        if start >= end {
            continue;
        }
        let mut rect = row.rect().translate(origin.to_vec2());
        rect.max.x = rect.min.x + row.x_offset(end);
        rect.min.x += row.x_offset(start);
        shapes.push(Shape::rect_filled(rect.expand2(vec2(1.0, 0.0)), 3, fill));
        shapes.push(Shape::line_segment(
            [rect.left_bottom(), rect.right_bottom()],
            (1.5, accent),
        ));
    }
    painter.add(shapes);
}
