use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportTextStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub size: Option<u8>,
    pub color: Option<[u8; 3]>,
}

impl ReportTextStyle {
    pub const SIZES: std::ops::RangeInclusive<u8> = 8..=48;
}

/// A half-open range of Unicode scalar indices in the formatted text.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportTextSpan {
    pub start: usize,
    pub end: usize,
    pub style: ReportTextStyle,
}

pub(super) fn valid_spans(body: &str, spans: &[ReportTextSpan]) -> bool {
    let count = body.chars().count();
    let mut end = 0;
    spans.iter().all(|span| {
        let valid = span.start >= end
            && span.end > span.start
            && span.end <= count
            && span
                .style
                .size
                .is_none_or(|size| ReportTextStyle::SIZES.contains(&size));
        end = span.end;
        valid
    })
}

/// Visit the styled ranges and the intervening plain text in their original order.
pub fn text_runs<'a>(
    body: &'a str,
    spans: &'a [ReportTextSpan],
) -> impl Iterator<Item = (&'a str, ReportTextStyle)> {
    let plain = ReportTextStyle::default();
    let mut chars = body.char_indices().enumerate().peekable();
    let mut start = 0;
    spans
        .iter()
        .flat_map(move |span| [(span.start, plain), (span.end, span.style)])
        .chain(std::iter::once((usize::MAX, plain)))
        .filter_map(move |(until, style)| {
            while chars.next_if(|(index, _)| *index < until).is_some() {}
            let end = chars.peek().map_or(body.len(), |(_, (byte, _))| *byte);
            let text = &body[start..end];
            start = end;
            (!text.is_empty()).then_some((text, style))
        })
}
