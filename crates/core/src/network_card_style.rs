use crate::{NetworkCardPattern as Pattern, NetworkCardShape as Shape, NetworkRect};

impl Shape {
    pub fn width_factor(self) -> f32 {
        match self {
            Self::WideRectangle | Self::WideRoundedRectangle => 1.25,
            _ => 1.0,
        }
    }

    pub fn content_inset(self, height: f32) -> f32 {
        match self {
            Self::Capsule => height * 0.33,
            Self::PointedEnds
            | Self::SlantLeft
            | Self::SlantRight
            | Self::TrapezoidUp
            | Self::TrapezoidDown => slant(height),
            _ => 0.0,
        }
    }

    pub fn corner_radius(self, rect: NetworkRect) -> Option<f32> {
        match self {
            Self::Rectangle | Self::WideRectangle => Some(0.0),
            Self::RoundedRectangle | Self::WideRoundedRectangle => Some(6.0),
            Self::Capsule => Some(rect.height.min(rect.width) * 0.5),
            _ => None,
        }
    }

    pub fn outline(self, rect: NetworkRect) -> Vec<[f32; 2]> {
        let [l, t, r, b] = [rect.x, rect.y, rect.right(), rect.bottom()];
        if let Some(radius) = self.corner_radius(rect) {
            if radius == 0.0 {
                return vec![[l, t], [r, t], [r, b], [l, b]];
            }
            // In local card coordinates the outside is clockwise.
            use std::f32::consts::FRAC_PI_2;
            let centers = [
                [r - radius, t + radius],
                [r - radius, b - radius],
                [l + radius, b - radius],
                [l + radius, t + radius],
            ];
            return centers
                .into_iter()
                .enumerate()
                .flat_map(|(corner, [x, y])| {
                    (0..=6).map(move |step| {
                        let angle = FRAC_PI_2 * (corner as f32 - 1.0 + step as f32 / 6.0);
                        [x + radius * angle.cos(), y + radius * angle.sin()]
                    })
                })
                .collect();
        }
        let inset = slant(rect.height).min(rect.width * 0.25);
        match self {
            Self::PointedEnds => {
                let middle = rect.center()[1];
                vec![
                    [l + inset, t],
                    [r - inset, t],
                    [r, middle],
                    [r - inset, b],
                    [l + inset, b],
                    [l, middle],
                ]
            }
            Self::SlantLeft => vec![[l, t], [r - inset, t], [r, b], [l + inset, b]],
            Self::SlantRight => vec![[l + inset, t], [r, t], [r - inset, b], [l, b]],
            Self::TrapezoidUp => vec![[l + inset, t], [r - inset, t], [r, b], [l, b]],
            Self::TrapezoidDown => vec![[l, t], [r, t], [r - inset, b], [l + inset, b]],
            _ => vec![[l, t], [r, t], [r, b], [l, b]],
        }
    }
}

fn slant(height: f32) -> f32 {
    (height * 0.25).min(25.0)
}

/// Keep links attached to the rendered edge of a shaped card.
pub fn attach_network_route(
    path: &mut [[f32; 2]],
    source: (NetworkRect, Shape),
    target: (NetworkRect, Shape),
) {
    if path.len() < 2 {
        return;
    }
    let attach = |point: &mut [f32; 2], (rect, shape): (NetworkRect, Shape)| {
        // The existing attachment already fits the rectangular styles.
        if shape.content_inset(rect.height) == 0.0 {
            return;
        }
        if let Some([_, boundary]) = clip_segment(&shape.outline(rect), rect.center(), *point) {
            *point = boundary;
        }
    };
    attach(&mut path[0], source);
    let last = path.len() - 1;
    attach(&mut path[last], target);
}

pub fn network_card_marks(
    pattern: Pattern,
    rect: NetworkRect,
    shape: Shape,
    mut draw: impl FnMut([f32; 2], [f32; 2], f32),
) {
    let (spacing, stroke) = match pattern {
        Pattern::DiagonalLeft | Pattern::DiagonalRight => (9.0, 0.8),
        Pattern::DenseDiagonalLeft | Pattern::DenseDiagonalRight => (7.0, 1.6),
        Pattern::ThinStripes => (7.0, 0.8),
        Pattern::ThickStripes => (7.0, 1.6),
        Pattern::LightDots => (11.0, 1.0),
        Pattern::MediumDots => (8.0, 1.2),
        Pattern::DenseDots => (6.0, 1.5),
        _ => return,
    };
    let outline = shape.outline(rect);
    let mut mark = |start, end| {
        if let Some([start, end]) = clip_segment(&outline, start, end) {
            draw(start, end, stroke);
        }
    };
    match pattern {
        Pattern::LightDots | Pattern::MediumDots | Pattern::DenseDots => {
            let rows = (rect.height / spacing).ceil() as usize;
            let columns = (rect.width / spacing).ceil() as usize;
            for row in 0..rows {
                let y = rect.y + (row as f32 + 0.5) * spacing;
                let offset = if row % 2 == 0 { 0.35 } else { 0.75 };
                for column in 0..columns {
                    let x = rect.x + (column as f32 + offset) * spacing;
                    mark([x, y], [x + stroke, y]);
                }
            }
        }
        Pattern::ThinStripes | Pattern::ThickStripes => {
            let count = (rect.width / spacing).ceil() as usize;
            for index in 0..count {
                let x = rect.x + (index as f32 + 0.5) * spacing;
                mark([x, rect.y], [x, rect.bottom()]);
            }
        }
        _ => {
            let count = ((rect.width + rect.height) / spacing).ceil() as usize;
            let slopes_left = matches!(pattern, Pattern::DiagonalLeft | Pattern::DenseDiagonalLeft);
            for index in 0..count {
                let x = rect.x - rect.height + (index as f32 + 0.5) * spacing;
                let (start, end) = if slopes_left {
                    (x + rect.height, x)
                } else {
                    (x, x + rect.height)
                };
                mark([start, rect.y], [end, rect.bottom()]);
            }
        }
    }
}

/// Return the visible diagonals for an in-progress or completed card.
pub fn network_progress_segments(
    rect: NetworkRect,
    shape: Shape,
    percent_complete: u8,
) -> impl Iterator<Item = [[f32; 2]; 2]> {
    let diagonals = [
        [[rect.x, rect.bottom()], [rect.right(), rect.y]],
        [[rect.x, rect.y], [rect.right(), rect.bottom()]],
    ];
    let count = usize::from(percent_complete > 0) + usize::from(percent_complete >= 100);
    let outline = (count > 0).then(|| shape.outline(rect));
    diagonals
        .into_iter()
        .take(count)
        .filter_map(move |[from, to]| {
            let [a, b] = clip_segment(outline.as_deref()?, from, to)?;
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let length = dx.hypot(dy);
            (length > 0.0).then(|| {
                let inset = 3.0_f32.min(length * 0.25) / length;
                [
                    [a[0] + dx * inset, a[1] + dy * inset],
                    [b[0] - dx * inset, b[1] - dy * inset],
                ]
            })
        })
}

fn clip_segment(outline: &[[f32; 2]], a: [f32; 2], b: [f32; 2]) -> Option<[[f32; 2]; 2]> {
    let delta = [b[0] - a[0], b[1] - a[1]];
    let cross = |u: [f32; 2], v: [f32; 2]| u[0] * v[1] - u[1] * v[0];
    let (mut enter, mut leave) = (0.0_f32, 1.0_f32);
    for (&p, &q) in outline.iter().zip(outline.iter().cycle().skip(1)) {
        let edge = [q[0] - p[0], q[1] - p[1]];
        let offset = cross(edge, [a[0] - p[0], a[1] - p[1]]);
        let rate = cross(edge, delta);
        if rate > 0.0 {
            enter = enter.max(-offset / rate);
        } else if rate < 0.0 {
            leave = leave.min(-offset / rate);
        } else if offset < 0.0 {
            return None;
        }
    }
    (enter <= leave).then(|| {
        let point = |t: f32| [a[0] + t * delta[0], a[1] + t * delta[1]];
        [point(enter), point(leave)]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_diagonals_cross_at_the_center_and_stay_inside_shaped_cards() {
        let card = NetworkRect {
            x: 20.0,
            y: 30.0,
            width: 160.0,
            height: 60.0,
        };
        for shape in [
            Shape::Rectangle,
            Shape::Capsule,
            Shape::PointedEnds,
            Shape::TrapezoidUp,
        ] {
            assert_eq!(network_progress_segments(card, shape, 0).count(), 0);
            let partial: Vec<_> = network_progress_segments(card, shape, 50).collect();
            let complete: Vec<_> = network_progress_segments(card, shape, 100).collect();
            assert_eq!(partial.as_slice(), &complete[..1]);
            let [descending, rising] = complete.try_into().unwrap();
            assert!(descending[0][1] > descending[1][1]);
            assert!(rising[0][1] < rising[1][1]);
            let outline = shape.outline(card);
            for [a, b] in [descending, rising] {
                let clipped = clip_segment(&outline, a, b).unwrap();
                for (actual, expected) in clipped
                    .into_iter()
                    .flatten()
                    .zip([a, b].into_iter().flatten())
                {
                    assert!((actual - expected).abs() < 0.01);
                }
                assert!(a[0] < card.center()[0] && b[0] > card.center()[0]);
            }
        }
    }

    #[test]
    fn links_meet_sloped_borders_and_pattern_marks_stay_inside() {
        let source = NetworkRect {
            x: 0.0,
            y: 0.0,
            width: 160.0,
            height: 80.0,
        };
        let target = NetworkRect { x: 210.0, ..source };
        let mut path = [[source.right(), 40.0], [target.x, 40.0]];
        attach_network_route(
            &mut path,
            (source, Shape::TrapezoidUp),
            (target, Shape::SlantRight),
        );
        assert!(path[0][0] < source.right() && path[0][0] > source.center()[0]);
        assert!(path[1][0] > target.x && path[1][0] < target.center()[0]);
        assert!((path[0][1] - path[1][1]).abs() < 0.01);

        let mut marks = Vec::new();
        network_card_marks(
            Pattern::DenseDiagonalRight,
            source,
            Shape::TrapezoidUp,
            |a, b, _| {
                marks.extend([a, b]);
            },
        );
        assert!(marks.iter().any(|[x, _]| *x < 30.0));
        for [x, y] in marks {
            let inset = slant(source.height) * (1.0 - y / source.height);
            assert!(y >= -0.01 && y <= source.bottom() + 0.01);
            assert!(x >= inset - 0.01 && x <= source.right() - inset + 0.01);
        }
    }
}
