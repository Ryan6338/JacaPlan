//! Fonts and glyph placement shared by the Gantt grid and PDF exporter.
use ab_glyph::{Font, FontRef, GlyphId, point};
use rustybuzz::{Direction, Face, UnicodeBuffer};
use std::{borrow::Cow, sync::OnceLock};
use unicode_bidi::{BidiInfo, Level};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum GanttFont {
    Regular,
    Cjk,
    Arabic,
    Hebrew,
    Devanagari,
}

impl GanttFont {
    pub const FALLBACKS: [Self; 4] = [Self::Cjk, Self::Arabic, Self::Hebrew, Self::Devanagari];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Regular => "Ubuntu-Light",
            Self::Cjk => "DroidSansFallback",
            Self::Arabic => "NotoSansArabic-Regular",
            Self::Hebrew => "NotoSansHebrew-Regular",
            Self::Devanagari => "NotoSansDevanagari-Regular",
        }
    }

    pub const fn bytes(self) -> &'static [u8] {
        match self {
            Self::Regular => epaint_default_fonts::UBUNTU_LIGHT,
            Self::Cjk => include_bytes!("../assets/gantt-fonts/DroidSansFallbackFull.ttf"),
            Self::Arabic => include_bytes!("../assets/gantt-fonts/NotoSansArabic-Regular.ttf"),
            Self::Hebrew => include_bytes!("../assets/gantt-fonts/NotoSansHebrew-Regular.ttf"),
            Self::Devanagari => {
                include_bytes!("../assets/gantt-fonts/NotoSansDevanagari-Regular.ttf")
            }
        }
    }

    pub(crate) fn face(self) -> &'static Face<'static> {
        static FACES: [OnceLock<Face<'static>>; 5] = [const { OnceLock::new() }; 5];
        FACES[self as usize].get_or_init(|| Face::from_slice(self.bytes(), 0).unwrap())
    }

    fn for_char(ch: char) -> Self {
        [
            Self::Regular,
            Self::Arabic,
            Self::Hebrew,
            Self::Devanagari,
            Self::Cjk,
        ]
        .into_iter()
        .find(|font| font.face().glyph_index(ch).is_some())
        .unwrap_or(Self::Regular)
    }
}

pub fn needs_shaping(text: &str) -> bool {
    text.chars().any(|ch| matches!(ch,
        '\u{0590}'..='\u{08ff}' | '\u{0900}'..='\u{097f}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}'))
}

pub(crate) fn needs_fallback(text: &str) -> bool {
    needs_shaping(text)
        || text
            .chars()
            .any(|ch| !ch.is_ascii() && GanttFont::Regular.face().glyph_index(ch).is_none())
}

pub(crate) struct PositionedGlyph {
    pub font: GanttFont,
    pub id: u16,
    pub offset: [f32; 2],
    cluster: usize,
}

pub(crate) struct ShapedText<'a> {
    pub text: Cow<'a, str>,
    pub glyphs: Vec<PositionedGlyph>,
    width: f32,
}

impl<'a> ShapedText<'a> {
    fn shape(text: Cow<'a, str>) -> Self {
        // The surrounding Gantt table is left to right, including task IDs
        // prefixed to names in the PDF. The name's own RTL runs still shape RTL.
        let bidi = BidiInfo::new(&text, Some(Level::ltr()));
        let mut glyphs = Vec::new();
        let mut width = 0.0;
        for paragraph in &bidi.paragraphs {
            let (levels, runs) = bidi.visual_runs(paragraph, paragraph.range.clone());
            for run in runs {
                let rtl = levels[run.start].is_rtl();
                let mut font_runs = Vec::new();
                let mut previous = None;
                for (offset, ch) in text[run.clone()].char_indices() {
                    let font = if matches!(ch, '\u{200c}' | '\u{200d}') {
                        previous.unwrap_or(GanttFont::Regular)
                    } else {
                        GanttFont::for_char(ch)
                    };
                    if previous != Some(font) {
                        font_runs.push((run.start + offset, font));
                        previous = Some(font);
                    }
                }
                let mut segments: Vec<_> = font_runs
                    .iter()
                    .zip(
                        font_runs
                            .iter()
                            .skip(1)
                            .map(|&(offset, _)| offset)
                            .chain(std::iter::once(run.end)),
                    )
                    .collect();
                if rtl {
                    segments.reverse();
                }
                for (&(start, font), end) in segments {
                    let face = font.face();
                    let em = face.units_per_em() as f32;
                    let mut buffer = UnicodeBuffer::new();
                    buffer.push_str(&text[start..end]);
                    buffer.set_direction(if rtl {
                        Direction::RightToLeft
                    } else {
                        Direction::LeftToRight
                    });
                    let shaped = rustybuzz::shape(face, &[], buffer);
                    for (glyph, placement) in
                        shaped.glyph_infos().iter().zip(shaped.glyph_positions())
                    {
                        glyphs.push(PositionedGlyph {
                            font,
                            id: glyph.glyph_id as u16,
                            offset: [
                                width + placement.x_offset as f32 / em,
                                placement.y_offset as f32 / em,
                            ],
                            cluster: start + glyph.cluster as usize,
                        });
                        width += placement.x_advance as f32 / em;
                    }
                }
            }
        }
        Self {
            text,
            glyphs,
            width,
        }
    }

    pub(crate) fn fit(text: &'a str, width: f32) -> Self {
        let text = if text.chars().any(char::is_control) {
            Cow::Owned(
                text.chars()
                    .map(|ch| if ch.is_control() { ' ' } else { ch })
                    .collect(),
            )
        } else {
            Cow::Borrowed(text)
        };
        let full = Self::shape(text);
        if full.width <= width {
            return full;
        }
        // Cut at shaped cluster boundaries so truncation preserves ligatures and marks.
        let mut boundaries: Vec<_> = full.glyphs.iter().map(|glyph| glyph.cluster).collect();
        boundaries.sort_unstable();
        boundaries.dedup();
        let prefix = boundaries.partition_point(|&end| {
            Self::shape(Cow::Owned(format!("{}…", &full.text[..end]))).width <= width
        });
        if prefix == 0 {
            Self::shape(Cow::Borrowed(""))
        } else {
            Self::shape(Cow::Owned(format!(
                "{}…",
                &full.text[..boundaries[prefix - 1]]
            )))
        }
    }

    pub(crate) fn character(&self, glyph: &PositionedGlyph) -> char {
        self.text[glyph.cluster..].chars().next().unwrap_or(' ')
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn international_task_labels_have_renderable_glyphs() {
        for (label, fallback) in [
            ("日本語のタスク", GanttFont::Cjk),
            ("中文任务", GanttFont::Cjk),
            ("مراجعة الخطة", GanttFont::Arabic),
            ("योजना की समीक्षा", GanttFont::Devanagari),
            ("סקירת התוכנית", GanttFont::Hebrew),
        ] {
            let shaped = ShapedText::fit(label, 100.0);
            assert_eq!(shaped.text, label);
            assert!(shaped.glyphs.iter().all(|glyph| glyph.id != 0), "{label}");
            assert!(shaped.glyphs.iter().any(|glyph| glyph.font == fallback));
            let mask = rasterize(label, 18.0, 200.0).unwrap();
            assert!(mask.alpha.iter().any(|&alpha| alpha > 200));
        }
        let arabic = ShapedText::fit("سلام", 100.0);
        assert!(arabic.glyphs.first().unwrap().cluster > arabic.glyphs.last().unwrap().cluster);
        assert!(
            arabic.glyphs.len() < "سلام".chars().count(),
            "lam-alef ligature"
        );
    }
}

pub struct TextMask {
    pub width: usize,
    pub height: usize,
    pub left: f32,
    pub alpha: Vec<u8>,
}

pub fn rasterize(text: &str, size: f32, width: f32) -> Option<TextMask> {
    if size <= 0.0 || width <= 0.0 {
        return None;
    }
    static FONTS: [OnceLock<FontRef<'static>>; 5] = [const { OnceLock::new() }; 5];
    let shaped = ShapedText::fit(text, width / size);
    let outlines: Vec<_> = shaped
        .glyphs
        .iter()
        .filter_map(|glyph| {
            let font = FONTS[glyph.font as usize]
                .get_or_init(|| FontRef::try_from_slice(glyph.font.bytes()).unwrap());
            let scale = size * font.height_unscaled() / font.units_per_em().unwrap();
            let [x, y] = glyph.offset;
            font.outline_glyph(
                GlyphId(glyph.id).with_scale_and_position(scale, point(x * size, -y * size)),
            )
        })
        .collect();
    let bounds = outlines
        .iter()
        .map(|glyph| glyph.px_bounds())
        .reduce(|a, b| ab_glyph::Rect {
            min: point(a.min.x.min(b.min.x), a.min.y.min(b.min.y)),
            max: point(a.max.x.max(b.max.x), a.max.y.max(b.max.y)),
        })?;
    let width = (bounds.max.x - bounds.min.x) as usize;
    let height = (bounds.max.y - bounds.min.y) as usize;
    let mut alpha = vec![0_u8; width * height];
    for glyph in outlines {
        let at = glyph.px_bounds().min;
        let left = (at.x - bounds.min.x) as usize;
        let top = (at.y - bounds.min.y) as usize;
        glyph.draw(|x, y, coverage| {
            let pixel = &mut alpha[(top + y as usize) * width + left + x as usize];
            *pixel = (*pixel).max((coverage * 255.0).round() as u8);
        });
    }
    Some(TextMask {
        width,
        height,
        left: bounds.min.x,
        alpha,
    })
}
