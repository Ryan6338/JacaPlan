use super::{BoxRect, Drawing, Mark, Rgb};
use jacaplan_core::report::ReportShape;

pub(super) fn shape(
    out: &mut Drawing,
    rect: BoxRect,
    shape: ReportShape,
    fill: Option<Rgb>,
    stroke: Rgb,
    width: f32,
) {
    let half = width * 0.5;
    let left = rect.x + half;
    let top = rect.y + half;
    let right = rect.x + rect.width - half;
    let bottom = rect.y + rect.height - half;
    let center = [(left + right) * 0.5, (top + bottom) * 0.5];
    let points = match shape {
        ReportShape::Rectangle => vec![[left, top], [right, top], [right, bottom], [left, bottom]],
        ReportShape::Ellipse => (0..48)
            .map(|index| {
                let theta = index as f32 * std::f32::consts::TAU / 48.0;
                [
                    center[0] + (right - left) * 0.5 * theta.cos(),
                    center[1] + (bottom - top) * 0.5 * theta.sin(),
                ]
            })
            .collect(),
        ReportShape::Triangle => vec![[center[0], top], [right, bottom], [left, bottom]],
        ReportShape::Line => {
            out.line([left, center[1]], [right, center[1]], width, stroke);
            return;
        }
        ReportShape::Arrow => {
            let offset = (bottom - top).min(right - left) * 0.28;
            out.line(
                [left, center[1]],
                [right - offset, center[1]],
                width,
                stroke,
            );
            vec![
                [right - offset, center[1] - offset],
                [right, center[1]],
                [right - offset, center[1] + offset],
            ]
        }
    };
    out.0.push(Mark::Polygon {
        points,
        fill,
        stroke,
        width,
    });
}
