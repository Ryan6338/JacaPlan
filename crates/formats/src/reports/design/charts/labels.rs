use super::super::text::StyledText;
use super::{BoxRect, Drawing, INK, Mark, Rgb, WHITE, report_text_width};
use jacaplan_core::report::{
    ReportChart, ReportDataLabelFormat, ReportDataLabelKey, ReportDataLabelOffset,
    ReportDataLabelOverride, ReportDataLabelPosition, ReportLabelSeparator, ReportPointKey,
    ReportSeriesKey, ReportTextAlign, ReportTextSpan,
};

const GAP: f32 = 2.0;

pub(super) fn contrast([r, g, b]: Rgb) -> Rgb {
    if 299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b) > 130_000 {
        INK
    } else {
        WHITE
    }
}

#[derive(Clone)]
pub struct ChartDataLabelRegion {
    pub key: ReportDataLabelKey,
    pub bounds: BoxRect,
    pub frame: BoxRect,
    pub anchor: [f32; 2],
    pub caption: String,
    pub text: String,
    pub chart_text: String,
    pub font_size: u8,
}

#[derive(Default)]
struct Labels {
    marks: Vec<Mark>,
    regions: Vec<ChartDataLabelRegion>,
}

#[derive(Default)]
pub(in crate::reports::design) struct Layer {
    frame: Option<BoxRect>,
    overrides: Vec<ReportDataLabelOverride>,
    automatic: Labels,
    moved: Labels,
    occupied: Vec<BoxRect>,
}

#[derive(Clone, Copy)]
pub(in crate::reports::design) struct PointLabel<'a> {
    pub key: Option<&'a ReportPointKey>,
    pub series: ReportSeriesKey,
    pub category: &'a str,
    pub name: &'a str,
}

impl PointLabel<'_> {
    pub fn identity(self) -> Option<ReportDataLabelKey> {
        Some(ReportDataLabelKey {
            series: self.series,
            point: self.key?.clone(),
        })
    }

    pub fn caption(self) -> String {
        [self.name, self.category]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

pub(super) struct Leader {
    pub elbow: Option<[f32; 2]>,
    pub color: Rgb,
}

impl Layer {
    pub fn new(frame: BoxRect, overrides: &[ReportDataLabelOverride]) -> Self {
        Self {
            frame: Some(frame),
            overrides: overrides.to_vec(),
            ..Self::default()
        }
    }

    pub fn regions(&self) -> impl DoubleEndedIterator<Item = &ChartDataLabelRegion> {
        self.automatic.regions.iter().chain(&self.moved.regions)
    }

    pub(super) fn label(
        &self,
        format: ReportDataLabelFormat,
        style: ReportChart,
        point: PointLabel<'_>,
        value: impl FnOnce() -> String,
        percentage: Option<String>,
    ) -> Option<Label> {
        let identity = point.identity();
        let saved = identity
            .as_ref()
            .and_then(|key| self.overrides.iter().find(|entry| &entry.key == key));
        if saved.is_some_and(|entry| entry.hidden) {
            return None;
        }
        let generated = Label::new(format, style, point.category, point.name, value, percentage);
        let chart_text = generated
            .as_ref()
            .map_or_else(String::new, |label| label.lines.join("\n"));
        let mut label = if let Some(entry) = saved
            && let Some(text) = &entry.text
        {
            Label::custom(text, &entry.text_spans, f32::from(format.font_size(style)))?
        } else {
            generated?
        };
        label.identity = identity.map(|key| Identity {
            key,
            caption: point.caption(),
            offset: saved.and_then(|entry| entry.offset),
            custom_text: saved.is_some_and(|entry| entry.text.is_some()),
            chart_text,
        });
        Some(label)
    }

    pub(super) fn place(
        &mut self,
        label: &Label,
        anchor: [f32; 2],
        placement: Option<(BoxRect, Rgb)>,
        format: ReportDataLabelFormat,
        background: Option<Rgb>,
        leader: Option<Leader>,
    ) -> bool {
        let offset = label.identity.as_ref().and_then(|identity| identity.offset);
        let fallback = placement.is_none()
            && label
                .identity
                .as_ref()
                .is_some_and(|entry| entry.custom_text);
        let (bounds, color) = if let Some(frame) = self.frame
            && (offset.is_some() || fallback)
        {
            let [x, y] = offset.map_or([0.0; 2], ReportDataLabelOffset::fractions);
            let width = label.width.min(frame.width);
            let height = label.height.min(frame.height);
            let box_at = BoxRect {
                x: (anchor[0] + x * frame.width - width * 0.5)
                    .clamp(frame.x, frame.x + (frame.width - width)),
                y: (anchor[1] + y * frame.height - height * 0.5)
                    .clamp(frame.y, frame.y + (frame.height - height)),
                width,
                height,
            };
            (box_at, INK)
        } else if let Some(placement) = placement {
            placement
        } else {
            return false;
        };
        if bounds.width <= 0.0
            || bounds.height < label.size
            || (offset.is_none() && !reserve(&mut self.occupied, bounds))
        {
            return false;
        }
        let layer = if offset.is_some() {
            &mut self.moved
        } else {
            &mut self.automatic
        };
        let mut out = Drawing::default();
        if let Some(leader) = &leader {
            draw_leader(
                &mut out,
                anchor,
                bounds,
                offset.is_none().then_some(leader.elbow).flatten(),
                leader.color,
            );
        }
        label.draw(&mut out, bounds, format, color, background);
        if let Some(leader) = leader
            && format.position == ReportDataLabelPosition::Callout
        {
            let left = bounds.x - 1.0;
            let right = bounds.x + bounds.width + 1.0;
            let top = bounds.y;
            let bottom = top + bounds.height + 1.0;
            out.0.push(Mark::Polygon {
                points: vec![[left, top], [right, top], [right, bottom], [left, bottom]],
                fill: None,
                stroke: leader.color,
                width: 0.5,
            });
        }
        layer.marks.extend(out.0);
        if let (Some(identity), Some(frame)) = (&label.identity, self.frame) {
            layer.regions.push(ChartDataLabelRegion {
                key: identity.key.clone(),
                bounds,
                frame,
                anchor,
                text: label
                    .custom
                    .as_ref()
                    .map_or_else(|| label.lines.join("\n"), |custom| custom.body.clone()),
                caption: identity.caption.clone(),
                chart_text: identity.chart_text.clone(),
                font_size: label.size as u8,
            });
        }
        true
    }

    pub fn finish(&mut self, out: &mut Vec<Mark>) {
        out.append(&mut self.automatic.marks);
        out.append(&mut self.moved.marks);
    }
}

fn draw_leader(
    out: &mut Drawing,
    anchor: [f32; 2],
    bounds: BoxRect,
    elbow: Option<[f32; 2]>,
    color: Rgb,
) {
    let [x, y] = elbow.unwrap_or(anchor);
    let edge = [
        x.clamp(bounds.x - 1.0, bounds.x + bounds.width + 1.0),
        y.clamp(bounds.y, bounds.y + bounds.height),
    ];
    if let Some(elbow) = elbow {
        out.line(anchor, elbow, 0.65, color);
        out.line(elbow, edge, 0.65, color);
    } else if edge != anchor {
        out.line(anchor, edge, 0.65, color);
    }
}

#[derive(PartialEq)]
struct Identity {
    key: ReportDataLabelKey,
    caption: String,
    offset: Option<ReportDataLabelOffset>,
    custom_text: bool,
    chart_text: String,
}

#[derive(PartialEq)]
struct CustomText {
    body: String,
    spans: Vec<ReportTextSpan>,
}

impl CustomText {
    fn styled(&self, size: f32, color: Rgb) -> StyledText<'_> {
        StyledText {
            body: &self.body,
            spans: &self.spans,
            size,
            color,
        }
    }
}

#[derive(PartialEq)]
pub(super) struct Label {
    lines: Vec<String>,
    compact: Option<String>,
    custom: Option<CustomText>,
    size: f32,
    pub width: f32,
    pub height: f32,
    identity: Option<Identity>,
}

impl Label {
    fn custom(text: &str, spans: &[ReportTextSpan], size: f32) -> Option<Self> {
        let mut label = Self::from_lines(text.lines().map(str::to_owned).collect(), None, size)?;
        let custom = CustomText {
            body: text.into(),
            spans: spans.to_vec(),
        };
        if !spans.is_empty() {
            let [width, height] = custom.styled(size, INK).dimensions(GAP);
            label.width = width + 0.5;
            label.height = height;
        }
        label.custom = Some(custom);
        Some(label)
    }

    pub fn new(
        format: ReportDataLabelFormat,
        style: ReportChart,
        category: &str,
        series: &str,
        value: impl FnOnce() -> String,
        percentage: Option<String>,
    ) -> Option<Self> {
        let content = format.content_for(style);
        let parts = [
            content.series.then(|| series.trim().to_owned()),
            content.category.then(|| category.trim().to_owned()),
            content.value.then(value),
            percentage.filter(|_| content.percentage && style.circular()),
        ];
        let populated = |index: usize| parts[index].as_deref().filter(|part| !part.is_empty());
        let mut lines: Vec<_> = (0..parts.len())
            .filter_map(populated)
            .map(str::to_owned)
            .collect();
        let compact = match format.separator {
            ReportLabelSeparator::NewLine => None,
            separator if lines.len() > 1 => {
                let separator = match separator {
                    ReportLabelSeparator::Comma => ", ",
                    ReportLabelSeparator::Space => " ",
                    ReportLabelSeparator::Bullet => " · ",
                    ReportLabelSeparator::NewLine => unreachable!(),
                };
                lines = vec![lines.join(separator)];
                Some(
                    [2, 3, 0, 1]
                        .into_iter()
                        .filter_map(populated)
                        .collect::<Vec<_>>()
                        .join(separator),
                )
            }
            _ => None,
        };
        Self::from_lines(lines, compact, f32::from(format.font_size(style)))
    }

    fn from_lines(lines: Vec<String>, compact: Option<String>, size: f32) -> Option<Self> {
        if lines.is_empty() {
            return None;
        }
        let width = lines
            .iter()
            .map(|line| report_text_width(line, size))
            .fold(0.0, f32::max)
            + 0.25;
        let height = size + (size + GAP) * (lines.len() - 1) as f32;
        Some(Self {
            lines,
            compact,
            custom: None,
            size,
            width,
            height,
            identity: None,
        })
    }

    pub fn is_moved(&self) -> bool {
        self.identity
            .as_ref()
            .is_some_and(|identity| identity.offset.is_some())
    }

    pub fn same_text(&self, other: &Self) -> bool {
        self.lines == other.lines && self.custom == other.custom
    }

    pub fn rect(&self, x: f32, y: f32, width: f32) -> BoxRect {
        BoxRect {
            x,
            y,
            width: self.width.min(width),
            height: self.height,
        }
    }

    pub fn centered(&self, [x, y]: [f32; 2]) -> BoxRect {
        self.rect(x - self.width * 0.5, y - self.height * 0.5, self.width)
    }

    pub fn draw(
        &self,
        out: &mut Drawing,
        rect: BoxRect,
        format: ReportDataLabelFormat,
        color: Rgb,
        background: Option<Rgb>,
    ) {
        if rect.width <= 0.0 {
            return;
        }
        if let Some(fill) = format.background.or(background) {
            out.fill(
                rect.x - 1.0,
                rect.y,
                rect.width + 2.0,
                rect.height + 1.0,
                fill,
            );
        }
        let color = format
            .color
            .unwrap_or_else(|| format.background.map_or(color, contrast));
        if let Some(custom) = &self.custom
            && !custom.spans.is_empty()
        {
            custom.styled(self.size, color).draw(
                out,
                BoxRect {
                    height: rect.height + GAP,
                    ..rect
                },
                ReportTextAlign::Left,
                GAP,
            );
            return;
        }
        for (index, line) in self.lines.iter().enumerate() {
            if index as f32 * (self.size + GAP) + self.size > rect.height + 0.01 {
                break;
            }
            let text = if rect.width < self.width {
                self.compact.as_ref().unwrap_or(line)
            } else {
                line
            };
            out.text(
                rect.x,
                rect.y + index as f32 * (self.size + GAP),
                rect.width,
                self.size,
                color,
                text,
            );
        }
    }

    pub fn segment(
        &self,
        rect: BoxRect,
        area: BoxRect,
        direction: Direction,
        position: ReportDataLabelPosition,
        leading: bool,
    ) -> Option<(BoxRect, Rgb)> {
        use ReportDataLabelPosition::{Automatic, InsideBase, InsideEnd, OutsideEnd};
        let center = [rect.x + rect.width * 0.5, rect.y + rect.height * 0.5];
        let [dx, dy] = direction.unit();
        let half_segment = (rect.width * dx.abs() + rect.height * dy.abs()) * 0.5;
        let half_label = (self.width * dx.abs() + self.height * dy.abs()) * 0.5;
        let shift =
            |distance| self.centered([center[0] + dx * distance, center[1] + dy * distance]);
        if position == OutsideEnd {
            let outside = shift(half_segment + half_label + GAP);
            if contains(area, outside) {
                return Some((outside, INK));
            }
        }
        let offset = (half_segment - half_label - GAP).max(0.0);
        let mut inside = shift(match position {
            InsideEnd | OutsideEnd => offset,
            InsideBase => -offset,
            _ => 0.0,
        });
        if leading && position == Automatic {
            inside.x = rect.x + GAP;
        }
        if self.width + 4.0 <= rect.width && self.height + 1.0 <= rect.height {
            Some((inside, WHITE))
        } else {
            None
        }
    }
}

pub(super) fn contains(area: BoxRect, inner: BoxRect) -> bool {
    inner.x >= area.x
        && inner.y >= area.y
        && inner.x + inner.width <= area.x + area.width
        && inner.y + inner.height <= area.y + area.height
}

pub(super) fn reserve(occupied: &mut Vec<BoxRect>, label: BoxRect) -> bool {
    let overlaps = occupied.iter().any(|other| {
        label.x < other.x + other.width + GAP
            && other.x < label.x + label.width + GAP
            && label.y < other.y + other.height + GAP
            && other.y < label.y + label.height + GAP
    });
    if overlaps {
        return false;
    }
    occupied.push(label);
    true
}

#[derive(Clone, Copy)]
pub(super) enum Direction {
    Right,
    Left,
    Up,
    Down,
}

impl Direction {
    pub fn bar(start: f32, end: f32) -> Self {
        if end >= start {
            Self::Right
        } else {
            Self::Left
        }
    }

    pub fn column(start: f32, end: f32) -> Self {
        if end <= start { Self::Up } else { Self::Down }
    }

    pub fn tip(self, rect: BoxRect) -> [f32; 2] {
        let [dx, dy] = self.unit();
        [
            rect.x + rect.width * (0.5 + dx * 0.5),
            rect.y + rect.height * (0.5 + dy * 0.5),
        ]
    }

    fn unit(self) -> [f32; 2] {
        match self {
            Self::Right => [1.0, 0.0],
            Self::Left => [-1.0, 0.0],
            Self::Up => [0.0, -1.0],
            Self::Down => [0.0, 1.0],
        }
    }
}

pub(super) fn vertical_inset(format: ReportDataLabelFormat, area: BoxRect) -> f32 {
    let content = format.content_for(ReportChart::Column);
    let lines = if format.separator == ReportLabelSeparator::NewLine {
        [content.value, content.category, content.series]
            .into_iter()
            .filter(|part| *part)
            .count()
            .max(1)
    } else {
        1
    };
    ((f32::from(format.font_size(ReportChart::Column)) + GAP) * lines as f32 + 3.0)
        .min(area.height * 0.20)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_positions_follow_the_rendered_tip_in_both_directions() {
        use ReportDataLabelPosition::{InsideBase, InsideEnd, OutsideEnd};
        let label = Label::new(
            Default::default(),
            ReportChart::Bar,
            "",
            "",
            || "12".into(),
            None,
        )
        .unwrap();
        let bar = BoxRect {
            x: 60.0,
            y: 60.0,
            width: 35.0,
            height: 24.0,
        };
        let bounds = BoxRect {
            x: 10.0,
            y: 10.0,
            width: 160.0,
            height: 110.0,
        };
        let place = |direction, position| {
            label
                .segment(bar, bounds, direction, position, false)
                .unwrap()
                .0
        };
        let left = Direction::bar(95.0, 60.0);
        assert!((place(left, OutsideEnd).x + label.width - (bar.x - GAP)).abs() < 0.001);
        assert!((place(left, InsideEnd).x - (bar.x + GAP)).abs() < 0.001);
        assert!(
            (place(left, InsideBase).x + label.width - (bar.x + bar.width - GAP)).abs() < 0.001
        );
        let down = Direction::column(60.0, 84.0);
        assert_eq!(place(down, OutsideEnd).y, bar.y + bar.height + GAP);
        assert_eq!(
            place(down, InsideEnd).y + label.height,
            bar.y + bar.height - GAP
        );
    }
}
