use eframe::egui::{
    self, Color32, DragValue, FontData, FontFamily, FontId, Key, Modifiers, ScrollArea, Stroke,
    TextBuffer, TextEdit, Ui,
    text::{CCursorRange, LayoutJob, TextFormat},
};
use jacaplan_core::report::{ReportAppearance, ReportTextSpan, ReportTextStyle, text_runs};
use jacaplan_formats::reports::design::ReportTextFace;
use std::{cell::RefCell, collections::VecDeque, ops::Range, sync::Arc};

pub(in crate::report_designer) fn font(face: ReportTextFace, size: f32) -> FontId {
    let family = if face == ReportTextFace::Regular {
        FontFamily::Proportional
    } else {
        FontFamily::Name(face.name().into())
    };
    FontId::new(size, family)
}

pub(in crate::report_designer) fn install_fonts(ctx: &egui::Context) {
    let mut fonts = crate::theme::font_definitions();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    for face in ReportTextFace::EMPHASIS {
        let name = face.name();
        fonts
            .font_data
            .insert(name.into(), Arc::new(FontData::from_static(face.bytes())));
        fonts.families.insert(
            FontFamily::Name(name.into()),
            std::iter::once(name.into())
                .chain(fallback.clone())
                .collect(),
        );
    }
    ctx.set_fonts(fonts);
}

#[derive(Clone)]
struct Document {
    body: String,
    spans: Vec<ReportTextSpan>,
}

pub(super) struct Editor {
    document: Document,
    size: u8,
    color: [u8; 3],
    selection: Option<CCursorRange>,
    undo: VecDeque<Document>,
    redo: Vec<Document>,
    opened: bool,
    focus_on_open: bool,
    rows: usize,
}

impl Editor {
    pub fn new(body: String, appearance: &ReportAppearance) -> Self {
        Self::with_text(
            body,
            appearance.text_spans.clone(),
            appearance.text_size,
            appearance.ink.unwrap_or([30, 40, 60]),
            false,
        )
    }

    pub fn label(body: String, spans: Vec<ReportTextSpan>, size: u8, color: [u8; 3]) -> Self {
        Self::with_text(body, spans, size, color, true)
    }

    fn with_text(
        body: String,
        spans: Vec<ReportTextSpan>,
        size: u8,
        color: [u8; 3],
        label: bool,
    ) -> Self {
        Self {
            document: Document { body, spans },
            size,
            color,
            selection: None,
            undo: VecDeque::new(),
            redo: Vec::new(),
            opened: false,
            focus_on_open: label,
            rows: if label { 3 } else { 6 },
        }
    }

    pub fn differs_from_plain(&self, body: &str) -> bool {
        self.document.body != body || !self.document.spans.is_empty()
    }

    pub fn restore_plain(&mut self, body: String) {
        if self.differs_from_plain(&body) {
            let before = std::mem::replace(
                &mut self.document,
                Document {
                    body,
                    spans: Vec::new(),
                },
            );
            self.remember(before);
            self.selection = None;
            self.opened = false;
        }
    }

    pub fn finish(self) -> (String, Vec<ReportTextSpan>) {
        (self.document.body, self.document.spans)
    }

    pub(super) fn spans(&self) -> &[ReportTextSpan] {
        &self.document.spans
    }

    pub(super) fn plain_text(&self) -> &str {
        &self.document.body
    }

    fn remember(&mut self, before: Document) {
        if self.undo.len() == 64 {
            self.undo.pop_front();
        }
        self.undo.push_back(before);
        self.redo.clear();
    }

    pub(super) fn show_body(&mut self, ui: &mut Ui, appearance: &ReportAppearance) {
        self.size = appearance.text_size;
        self.color = appearance.ink.unwrap_or([30, 40, 60]);
        self.show(ui);
    }

    pub fn show(&mut self, ui: &mut Ui) {
        let id = ui.id().with("report-text-box");
        if !self.opened {
            TextEdit::store_state(ui.ctx(), id, Default::default());
            self.opened = true;
        }
        if ui.memory(|memory| memory.has_focus(id)) {
            let (undo, redo) = ui.input_mut(|input| {
                let redo = input.consume_key(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z)
                    || input.consume_key(Modifiers::COMMAND, Key::Y);
                (input.consume_key(Modifiers::COMMAND, Key::Z), redo)
            });
            if redo && let Some(next) = self.redo.pop() {
                self.undo
                    .push_back(std::mem::replace(&mut self.document, next));
                self.selection = None;
            } else if undo && let Some(previous) = self.undo.pop_back() {
                self.redo
                    .push(std::mem::replace(&mut self.document, previous));
                self.selection = None;
            }
        }
        let refocus = self.toolbar(ui, id);
        let styles = RefCell::new(std::mem::take(&mut self.document.spans));
        let mut buffer = Buffer {
            body: &mut self.document.body,
            spans: &styles,
            before: None,
            replaced: None,
        };
        let mut layouter = |ui: &Ui, text: &dyn TextBuffer, width: f32| {
            let mut job = LayoutJob::default();
            job.wrap.max_width = width;
            for (part, style) in text_runs(text.as_str(), &styles.borrow()) {
                let size = f32::from(style.size.unwrap_or(self.size));
                let [r, g, b] = style.color.unwrap_or(self.color);
                let color = Color32::from_rgb(r, g, b);
                let stroke = Stroke::new((size * 0.055).max(0.5), color);
                job.append(
                    part,
                    0.0,
                    TextFormat {
                        font_id: font(ReportTextFace::from_style(style), size),
                        color,
                        underline: if style.underline {
                            stroke
                        } else {
                            Stroke::NONE
                        },
                        strikethrough: if style.strikethrough {
                            stroke
                        } else {
                            Stroke::NONE
                        },
                        ..Default::default()
                    },
                );
            }
            ui.fonts(|fonts| fonts.layout_job(job))
        };
        let mut output = ScrollArea::vertical()
            .max_height(260.0)
            .show(ui, |ui| {
                TextEdit::multiline(&mut buffer)
                    .id(id)
                    .desired_width(f32::INFINITY)
                    .desired_rows(self.rows)
                    .background_color(Color32::WHITE)
                    .layouter(&mut layouter)
                    .show(ui)
            })
            .inner;
        if std::mem::take(&mut self.focus_on_open) {
            output.response.request_focus();
        }
        let before = buffer.before;
        self.document.spans = styles.into_inner();
        if let Some(before) = before {
            self.remember(before);
        }
        if refocus {
            output.response.request_focus();
            output.state.cursor.set_char_range(self.selection);
            output.state.store(ui.ctx(), id);
        } else if output.response.has_focus() || output.response.changed() {
            self.selection = output.cursor_range;
        }
    }

    fn toolbar(&mut self, ui: &mut Ui, editor: egui::Id) -> bool {
        let count = self.document.body.chars().count();
        let range = self
            .selection
            .map(|cursor| {
                let [start, end] = cursor.sorted_cursors();
                start.index.min(count)..end.index.min(count)
            })
            .unwrap_or_default();
        let mut refocus = false;
        let editing = ui.memory(|memory| memory.has_focus(editor));
        ui.label("Select text to format it.");
        ui.add_enabled_ui(!range.is_empty(), |ui| {
            ui.horizontal_wrapped(|ui| {
                type Toggle = (
                    &'static str,
                    Option<Key>,
                    fn(ReportTextStyle) -> bool,
                    fn(&mut ReportTextStyle, bool),
                );
                let toggles: [Toggle; 4] = [
                    ("Bold", Some(Key::B), |s| s.bold, |s, b| s.bold = b),
                    ("Italic", Some(Key::I), |s| s.italic, |s, b| s.italic = b),
                    (
                        "Underline",
                        Some(Key::U),
                        |s| s.underline,
                        |s, b| s.underline = b,
                    ),
                    (
                        "Strikethrough",
                        None,
                        |s| s.strikethrough,
                        |s, b| s.strikethrough = b,
                    ),
                ];
                for (label, key, value, set) in toggles {
                    let active = self.styles_in(&range).all(value) && !range.is_empty();
                    let shortcut = editing
                        && !range.is_empty()
                        && key.is_some_and(|key| {
                            ui.input_mut(|input| input.consume_key(Modifiers::COMMAND, key))
                        });
                    if ui.selectable_label(active, label).clicked() || shortcut {
                        self.format(range.clone(), |mut style| {
                            set(&mut style, !active);
                            style
                        });
                        refocus = true;
                    }
                }
                if ui.button("Clear formatting").clicked() {
                    self.format(range.clone(), |_| ReportTextStyle::default());
                    refocus = true;
                }
            });
            ui.horizontal(|ui| {
                let style = style_at(&self.document.spans, range.start);
                let mut size = style.size.unwrap_or(self.size);
                let label = ui.label("Size");
                if ui
                    .add(
                        DragValue::new(&mut size)
                            .range(ReportTextStyle::SIZES)
                            .clamp_existing_to_range(false)
                            .suffix(" pt"),
                    )
                    .labelled_by(label.id)
                    .changed()
                {
                    self.format(range.clone(), |style| ReportTextStyle {
                        size: Some(size),
                        ..style
                    });
                }
                let mut color = style.color.unwrap_or(self.color);
                let label = ui.label("Color");
                if ui
                    .color_edit_button_srgb(&mut color)
                    .labelled_by(label.id)
                    .changed()
                {
                    self.format(range, |style| ReportTextStyle {
                        color: Some(color),
                        ..style
                    });
                }
            });
        });
        refocus
    }

    fn styles_in(&self, range: &Range<usize>) -> impl Iterator<Item = ReportTextStyle> {
        ranges(&self.document)
            .filter_map(|run| (run.end > range.start && run.start < range.end).then_some(run.style))
    }

    fn format(&mut self, range: Range<usize>, change: impl Fn(ReportTextStyle) -> ReportTextStyle) {
        let mut spans = Vec::new();
        for run in ranges(&self.document) {
            let (start, end) = (run.start.max(range.start), run.end.min(range.end));
            if start < end {
                append(&mut spans, run.start, start, run.style);
                append(&mut spans, start, end, change(run.style));
                append(&mut spans, end, run.end, run.style);
            } else {
                append(&mut spans, run.start, run.end, run.style);
            }
        }
        if spans != self.document.spans {
            let before = std::mem::replace(&mut self.document.spans, spans);
            self.remember(Document {
                body: self.document.body.clone(),
                spans: before,
            });
        }
    }
}

fn ranges(document: &Document) -> impl Iterator<Item = ReportTextSpan> {
    text_runs(&document.body, &document.spans).scan(0, |start, (text, style)| {
        let end = *start + text.chars().count();
        let span = ReportTextSpan {
            start: *start,
            end,
            style,
        };
        *start = end;
        Some(span)
    })
}

fn style_at(spans: &[ReportTextSpan], at: usize) -> ReportTextStyle {
    spans
        .iter()
        .find(|span| span.start <= at && at < span.end)
        .map_or_else(ReportTextStyle::default, |span| span.style)
}

fn append(spans: &mut Vec<ReportTextSpan>, start: usize, end: usize, style: ReportTextStyle) {
    if start >= end || style == ReportTextStyle::default() {
        return;
    }
    if let Some(previous) = spans.last_mut()
        && previous.end == start
        && previous.style == style
    {
        previous.end = end;
    } else {
        spans.push(ReportTextSpan { start, end, style });
    }
}

struct Buffer<'a> {
    body: &'a mut String,
    spans: &'a RefCell<Vec<ReportTextSpan>>,
    before: Option<Document>,
    replaced: Option<(usize, ReportTextStyle)>,
}

impl Buffer<'_> {
    fn splice(&mut self, range: Range<usize>, text: &str, count: usize, style: ReportTextStyle) {
        let bytes = self.byte_index_from_char_index(range.start)
            ..self.byte_index_from_char_index(range.end);
        let mut spans = self.spans.borrow_mut();
        self.before.get_or_insert_with(|| Document {
            body: self.body.clone(),
            spans: spans.clone(),
        });
        let mut next = Vec::new();
        for span in spans.iter() {
            append(&mut next, span.start, span.end.min(range.start), span.style);
        }
        let end = range.start + count;
        append(&mut next, range.start, end, style);
        for span in spans.iter().filter(|span| span.end > range.end) {
            append(
                &mut next,
                end + span.start.saturating_sub(range.end),
                end + span.end - range.end,
                span.style,
            );
        }
        *spans = next;
        self.body.replace_range(bytes, text);
    }
}

impl TextBuffer for Buffer<'_> {
    fn type_id(&self) -> std::any::TypeId {
        std::any::TypeId::of::<Buffer<'static>>()
    }

    fn is_mutable(&self) -> bool {
        true
    }

    fn as_str(&self) -> &str {
        self.body
    }

    fn insert_text(&mut self, text: &str, index: usize) -> usize {
        let count = text.chars().count();
        if count > 0 {
            let index = index.min(self.body.chars().count());
            let style = self
                .replaced
                .take()
                .filter(|(at, _)| *at == index)
                .map_or_else(
                    || style_at(&self.spans.borrow(), index.saturating_sub(1)),
                    |(_, style)| style,
                );
            self.splice(index..index, text, count, style);
        }
        count
    }

    fn delete_char_range(&mut self, range: Range<usize>) {
        let end = range.end.min(self.body.chars().count());
        if range.start < end {
            self.replaced = Some((range.start, style_at(&self.spans.borrow(), range.start)));
            self.splice(range.start..end, "", 0, ReportTextStyle::default());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_symbols_have_glyphs_in_every_text_style() {
        let ctx = egui::Context::default();
        crate::theme::configure(&ctx);
        let _ = ctx.run(Default::default(), |ctx| {
            ctx.fonts(|fonts| {
                let styles = [FontId::proportional(14.0), FontId::monospace(14.0)]
                    .into_iter()
                    .chain(ReportTextFace::EMPHASIS.map(|face| font(face, 14.0)));
                for style in styles {
                    for symbol in "°·×–—‘’“”•…‹›←↑→↓↻−≈■▲▶▸▼▾◆●✔".chars()
                    {
                        assert!(
                            fonts.has_glyph(&style, symbol),
                            "Missing {symbol} in {style:?}"
                        );
                    }
                }
            });
        });
    }

    #[test]
    fn typing_and_replacing_preserve_ranges_in_unicode_text() {
        let bold = ReportTextStyle {
            bold: true,
            ..Default::default()
        };
        let mut body = "Équipe prête".to_owned();
        let styles = RefCell::new(vec![ReportTextSpan {
            start: 0,
            end: 6,
            style: bold,
        }]);
        let mut buffer = Buffer {
            body: &mut body,
            spans: &styles,
            before: None,
            replaced: None,
        };
        buffer.delete_char_range(0..6);
        assert_eq!(buffer.insert_text("✓ équipe", 0), 8);
        assert_eq!(buffer.insert_text("!", 14), 1);
        assert_eq!(buffer.as_str(), "✓ équipe prête!");
        assert_eq!(
            styles.borrow().as_slice(),
            &[ReportTextSpan {
                start: 0,
                end: 8,
                style: bold
            }]
        );
        assert_eq!(buffer.before.unwrap().body, "Équipe prête");
    }
}
