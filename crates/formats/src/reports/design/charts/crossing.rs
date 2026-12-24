use super::{LINE, Rgb, Scale, TICK_INK};
use jacaplan_core::report::{ReportAxisCrossing, ReportCategoryLabels, ReportValueAxis};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Labels {
    Low,
    High,
    Near,
    Hidden,
}

#[derive(Clone, Copy)]
pub(super) struct CategoryLine {
    pub position: f32,
    pub explicit: bool,
    pub labels: Labels,
}

impl CategoryLine {
    pub fn new(scale: &Scale, axis: ReportValueAxis, labels: ReportCategoryLabels) -> Self {
        let [min, max] = scale.bounds();
        let position = scale.position(match axis.category_crossing {
            ReportAxisCrossing::Automatic => 0.0,
            ReportAxisCrossing::Minimum => min,
            ReportAxisCrossing::Maximum => max,
            ReportAxisCrossing::At(value) => value.get(),
        });
        let explicit = !axis.category_crossing.is_automatic();
        let labels = match labels {
            ReportCategoryLabels::Automatic if !explicit => Labels::Low,
            ReportCategoryLabels::Low => Labels::Low,
            ReportCategoryLabels::High => Labels::High,
            ReportCategoryLabels::Hidden => Labels::Hidden,
            ReportCategoryLabels::Automatic | ReportCategoryLabels::NearAxis => {
                if position >= 0.995 {
                    Labels::High
                } else if position <= 0.005 {
                    Labels::Low
                } else {
                    Labels::Near
                }
            }
        };
        Self {
            position,
            explicit,
            labels,
        }
    }

    pub fn color(self, axes_visible: bool) -> Rgb {
        if self.explicit && axes_visible {
            TICK_INK
        } else {
            LINE
        }
    }

    pub fn vertical_y(self, top: f32, height: f32) -> f32 {
        top + height * (1.0 - self.position)
    }
}
