use serde::{Deserialize, Serialize};
use std::fmt;

mod profile;
pub(crate) use profile::apportioned;
pub use profile::{PlannedWorkPeriod, PlannedWorkProfile};

/// The Project work distribution applied to an assignment's remaining regular work.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkContour {
    #[default]
    Flat,
    BackLoaded,
    FrontLoaded,
    DoublePeak,
    EarlyPeak,
    LatePeak,
    Bell,
    Turtle,
    Contoured,
}

impl WorkContour {
    pub const ALL: [Self; 8] = [
        Self::Flat,
        Self::BackLoaded,
        Self::FrontLoaded,
        Self::DoublePeak,
        Self::EarlyPeak,
        Self::LatePeak,
        Self::Bell,
        Self::Turtle,
    ];

    pub fn is_flat(&self) -> bool {
        *self == Self::Flat
    }

    pub fn project_code(self) -> u8 {
        if self == Self::Contoured {
            8
        } else {
            Self::ALL
                .iter()
                .position(|&contour| contour == self)
                .unwrap() as u8
        }
    }

    // Percent of the peak assignment units in each tenth of the working duration.
    pub(crate) fn weights(self) -> [u64; 10] {
        match self {
            Self::Flat => [100; 10],
            Self::Contoured => unreachable!("edited profiles have their own work periods"),
            Self::BackLoaded => [10, 15, 25, 50, 50, 75, 75, 100, 100, 100],
            Self::FrontLoaded => [100, 100, 100, 75, 75, 50, 50, 25, 15, 10],
            Self::DoublePeak => [25, 50, 100, 50, 25, 25, 50, 100, 50, 25],
            Self::EarlyPeak => [25, 50, 100, 100, 75, 50, 50, 25, 15, 10],
            Self::LatePeak => [10, 15, 25, 50, 50, 75, 100, 100, 50, 25],
            Self::Bell => [10, 20, 40, 80, 100, 100, 80, 40, 20, 10],
            Self::Turtle => [25, 50, 75, 100, 100, 100, 100, 75, 50, 25],
        }
    }
}

impl fmt::Display for WorkContour {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Flat => "Flat",
            Self::BackLoaded => "Back loaded",
            Self::FrontLoaded => "Front loaded",
            Self::DoublePeak => "Double peak",
            Self::EarlyPeak => "Early peak",
            Self::LatePeak => "Late peak",
            Self::Bell => "Bell",
            Self::Turtle => "Turtle",
            Self::Contoured => "Contoured",
        })
    }
}
