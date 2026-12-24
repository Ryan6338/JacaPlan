use super::{ReportPicture, ReportPictureFormat};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportGradientStop {
    pub position: u8,
    pub color: [u8; 3],
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ReportGradient {
    /// Clockwise from left to right, in degrees.
    pub angle: u16,
    pub stops: Vec<ReportGradientStop>,
}

impl ReportGradient {
    pub const MAX_STOPS: usize = 10;
    pub const ANGLES: std::ops::RangeInclusive<u16> = 0..=359;

    pub fn between(start: [u8; 3], end: [u8; 3], angle: u16) -> Self {
        Self {
            angle,
            stops: vec![
                ReportGradientStop {
                    position: 0,
                    color: start,
                },
                ReportGradientStop {
                    position: 100,
                    color: end,
                },
            ],
        }
    }

    pub fn valid(&self) -> bool {
        Self::ANGLES.contains(&self.angle)
            && (2..=Self::MAX_STOPS).contains(&self.stops.len())
            && self.stops.last().is_some_and(|stop| stop.position <= 100)
            && self
                .stops
                .windows(2)
                .all(|pair| pair[0].position < pair[1].position)
    }

    pub fn color(&self, fraction: f32) -> [u8; 3] {
        let position = fraction * 100.0;
        let at = self
            .stops
            .partition_point(|stop| f32::from(stop.position) < position);
        match (
            at.checked_sub(1).and_then(|i| self.stops.get(i)),
            self.stops.get(at),
        ) {
            (Some(left), Some(right)) => {
                let fraction = (position - f32::from(left.position))
                    / f32::from(right.position - left.position);
                std::array::from_fn(|i| {
                    let start = f32::from(left.color[i]);
                    let end = f32::from(right.color[i]);
                    (start + (end - start) * fraction).round() as u8
                })
            }
            (Some(stop), None) | (None, Some(stop)) => stop.color,
            (None, None) => [255; 3],
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportChartFill {
    #[default]
    Inherit,
    Solid([u8; 3]),
    None,
    Gradient(ReportGradient),
    Picture {
        picture: ReportPicture,
        format: ReportPictureFormat,
    },
}

impl ReportChartFill {
    pub fn is_inherited(&self) -> bool {
        *self == Self::Inherit
    }

    pub fn picture(&self) -> Option<&ReportPicture> {
        match self {
            Self::Picture { picture, .. } => Some(picture),
            _ => None,
        }
    }

    pub fn representative_color(&self, inherited: [u8; 3]) -> Option<[u8; 3]> {
        match self {
            Self::Inherit | Self::Picture { .. } => Some(inherited),
            Self::Solid(color) => Some(*color),
            Self::None => None,
            Self::Gradient(gradient) => Some(gradient.color(0.5)),
        }
    }

    pub(super) fn valid(&self) -> bool {
        match self {
            Self::Gradient(gradient) => gradient.valid(),
            Self::Picture { picture, format } => picture.valid() && format.valid(),
            _ => true,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReportChartFills {
    #[serde(skip_serializing_if = "ReportChartFill::is_inherited")]
    pub area: ReportChartFill,
    #[serde(skip_serializing_if = "ReportChartFill::is_inherited")]
    pub plot: ReportChartFill,
}

impl ReportChartFills {
    pub(super) fn is_default(&self) -> bool {
        self.area.is_inherited() && self.plot.is_inherited()
    }

    pub(super) fn valid(&self) -> bool {
        self.area.valid() && self.plot.valid()
    }
}
