use super::{BoxRect, Drawing, Mark, Rgb};
use jacaplan_core::report::{
    ReportAppearance, ReportTextAlign, ReportTextSpan, ReportTextStyle, text_runs,
};
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ReportTextFace {
    Regular,
    Bold,
    Italic,
    BoldItalic,
}

impl ReportTextFace {
    pub const EMPHASIS: [Self; 3] = [Self::Bold, Self::Italic, Self::BoldItalic];

    pub fn from_style(style: ReportTextStyle) -> Self {
        match (style.bold, style.italic) {
            (false, false) => Self::Regular,
            (true, false) => Self::Bold,
            (false, true) => Self::Italic,
            (true, true) => Self::BoldItalic,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Regular => "Ubuntu-Light",
            Self::Bold => "Ubuntu-Bold",
            Self::Italic => "Ubuntu-LightItalic",
            Self::BoldItalic => "Ubuntu-BoldItalic",
        }
    }

    pub const fn bytes(self) -> &'static [u8] {
        match self {
            Self::Regular => epaint_default_fonts::UBUNTU_LIGHT,
            Self::Bold => include_bytes!("../../../assets/report-fonts/Ubuntu-B.ttf"),
            Self::Italic => include_bytes!("../../../assets/report-fonts/Ubuntu-LI.ttf"),
            Self::BoldItalic => include_bytes!("../../../assets/report-fonts/Ubuntu-BI.ttf"),
        }
    }

    pub(crate) fn metrics(self) -> &'static ttf_parser::Face<'static> {
        static FACES: [OnceLock<ttf_parser::Face<'static>>; 4] = [const { OnceLock::new() }; 4];
        FACES[self as usize].get_or_init(|| ttf_parser::Face::parse(self.bytes(), 0).unwrap())
    }

    pub(crate) fn glyph(self, ch: char) -> (u16, f32) {
        let face = self.metrics();
        let glyph = face
            .glyph_index(ch)
            .or_else(|| face.glyph_index('?'))
            .unwrap();
        let advance = face.glyph_hor_advance(glyph).unwrap_or_default();
        (glyph.0, f32::from(advance) / f32::from(face.units_per_em()))
    }

    pub fn width(self, text: &str, size: f32) -> f32 {
        text.chars().map(|ch| self.glyph(ch).1).sum::<f32>() * size
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Format {
    face: ReportTextFace,
    size: f32,
    color: Rgb,
    underline: bool,
    strikethrough: bool,
}

struct Glyph {
    ch: char,
    width: f32,
    format: Format,
}

pub(super) fn draw(
    out: &mut Drawing,
    body: BoxRect,
    text: &str,
    appearance: &ReportAppearance,
    ink: Rgb,
) {
    StyledText {
        body: text,
        spans: &appearance.text_spans,
        size: f32::from(appearance.text_size),
        color: ink,
    }
    .draw(out, body, appearance.text_align, 4.0);
}

#[derive(Clone, Copy)]
pub(super) struct StyledText<'a> {
    pub body: &'a str,
    pub spans: &'a [ReportTextSpan],
    pub size: f32,
    pub color: Rgb,
}

impl StyledText<'_> {
    pub fn dimensions(self, line_gap: f32) -> [f32; 2] {
        let (mut width, mut height) = (0.0_f32, 0.0);
        self.lines(f32::INFINITY, |row, advance| {
            width = width.max(advance);
            height += self.row_size(row) + line_gap;
            true
        });
        [width, (height - line_gap).max(0.0)]
    }

    pub fn draw(self, out: &mut Drawing, body: BoxRect, align: ReportTextAlign, line_gap: f32) {
        let mut y = body.y;
        self.lines(body.width, |row, _| {
            let size = self.row_size(row);
            let height = size + line_gap;
            if y + height > body.y + body.height + 0.001 {
                return false;
            }
            draw_line(out, body, y + size, row, align);
            y += height;
            true
        });
    }

    fn row_size(self, row: &[Glyph]) -> f32 {
        row.iter()
            .map(|glyph| glyph.format.size)
            .fold(self.size, f32::max)
    }

    fn lines(self, max_width: f32, mut visit: impl FnMut(&[Glyph], f32) -> bool) {
        let mut line: Vec<Glyph> = Vec::new();
        let mut width = 0.0;
        for (text, style) in text_runs(self.body, self.spans) {
            let format = Format {
                face: ReportTextFace::from_style(style),
                size: style.size.map_or(self.size, f32::from),
                color: style.color.unwrap_or(self.color),
                underline: style.underline,
                strikethrough: style.strikethrough,
            };
            for ch in text.chars() {
                if ch == '\r' {
                    continue;
                }
                if ch == '\n' {
                    if !visit(&line, width) {
                        return;
                    }
                    line.clear();
                    width = 0.0;
                    continue;
                }
                let ch = if ch.is_control() { ' ' } else { ch };
                let advance = format.face.glyph(ch).1 * format.size;
                let mut wrapped = false;
                while !line.is_empty() && width + advance > max_width {
                    let split = line
                        .iter()
                        .rposition(|glyph| break_space(glyph.ch))
                        .map_or(line.len(), |index| index + 1);
                    if !visit(
                        &line[..split],
                        line[..split].iter().map(|glyph| glyph.width).sum(),
                    ) {
                        return;
                    }
                    line.drain(..split);
                    width = line.iter().map(|glyph| glyph.width).sum();
                    wrapped = true;
                }
                if wrapped && line.is_empty() && break_space(ch) {
                    continue;
                }
                line.push(Glyph {
                    ch,
                    width: advance,
                    format,
                });
                width += advance;
            }
        }
        visit(&line, width);
    }
}

fn break_space(ch: char) -> bool {
    ch.is_whitespace() && !matches!(ch, '\u{00a0}' | '\u{202f}')
}

fn draw_line(
    out: &mut Drawing,
    body: BoxRect,
    baseline: f32,
    glyphs: &[Glyph],
    align: ReportTextAlign,
) {
    let visible = glyphs
        .iter()
        .rposition(|glyph| !glyph.ch.is_whitespace())
        .map_or(0, |index| index + 1);
    let glyphs = &glyphs[..visible];
    let width = glyphs.iter().map(|glyph| glyph.width).sum::<f32>();
    let space = (body.width - width).max(0.0);
    let mut x = body.x
        + match align {
            ReportTextAlign::Left => 0.0,
            ReportTextAlign::Center => space * 0.5,
            ReportTextAlign::Right => space,
        };
    for run in glyphs.chunk_by(|first, second| first.format == second.format) {
        let format = run[0].format;
        let width = run.iter().map(|glyph| glyph.width).sum::<f32>();
        let available = (body.x + body.width - x).max(0.0);
        out.0.push(Mark::Text {
            x,
            top: baseline - format.size,
            size: format.size,
            width: (width + 0.5).min(available),
            color: format.color,
            face: format.face,
            rotation: super::TextRotation::None,
            text: run.iter().map(|glyph| glyph.ch).collect(),
        });
        let end = x + width.min(available);
        for (enabled, dy) in [(format.underline, 0.10), (format.strikethrough, -0.32)] {
            if enabled {
                let y = baseline + dy * format.size;
                out.line(
                    [x, y],
                    [end, y],
                    (format.size * 0.055).max(0.5),
                    format.color,
                );
            }
        }
        x = end;
    }
}
