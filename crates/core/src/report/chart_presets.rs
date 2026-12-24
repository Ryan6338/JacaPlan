use super::{ReportAppearance, ReportChart, ReportChartFill, ReportChartPalette, ReportFrame};
use serde::{Deserialize, Serialize};

report_options!(
    #[derive(Default)]
    ReportChartMarkEffect {
        #[default]
        Flat => "None",
        Outline => "Outline",
        Shadow => "Offset shadow",
    }
);

impl ReportChartMarkEffect {
    pub(super) fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

report_options!(ReportChartStylePreset {
    Classic => "Classic",
    Clean => "Clean",
    SoftGrid => "Soft Grid",
    Outlined => "Outlined",
    SoftShadow => "Soft Shadow",
    Monochrome => "Monochrome",
});

impl ReportChartStylePreset {
    pub fn apply(self, appearance: &mut ReportAppearance) {
        use ReportChartMarkEffect as Effect;
        use ReportChartPalette as Palette;
        use ReportFrame as Frame;
        let (frame, background, palette, gridlines, effect) = match self {
            Self::Classic => (
                Frame::Card,
                None,
                Palette::ReportAccent,
                false,
                Effect::Flat,
            ),
            Self::Clean => (
                Frame::Plain,
                None,
                Palette::ReportAccent,
                false,
                Effect::Flat,
            ),
            Self::SoftGrid => (
                Frame::Outline,
                Some([243, 248, 251]),
                Palette::Cool,
                true,
                Effect::Flat,
            ),
            Self::Outlined => (Frame::Outline, None, Palette::Warm, false, Effect::Outline),
            Self::SoftShadow => (
                Frame::Outline,
                Some([248, 250, 252]),
                Palette::ReportAccent,
                false,
                Effect::Shadow,
            ),
            Self::Monochrome => (
                Frame::Plain,
                None,
                Palette::Monochrome,
                true,
                Effect::Outline,
            ),
        };
        appearance.frame = frame;
        appearance.fill = background;
        appearance.chart_fills.area = ReportChartFill::Inherit;
        appearance.chart.palette = palette;
        appearance.chart.gridlines = gridlines;
        appearance.chart.mark_effect = effect;
    }
}

report_options!(ReportChartQuickLayout {
    Standard => "Title and Legend",
    DirectLabels => "Direct Labels",
    WithTable => "Chart with Data Table",
    PlotOnly => "Plot Only",
});

impl ReportChartQuickLayout {
    pub fn supports(self, chart: ReportChart) -> bool {
        self != Self::WithTable || chart.supports_data_table()
    }

    pub fn apply(self, appearance: &mut ReportAppearance, chart: ReportChart) {
        if !self.supports(chart) {
            return;
        }
        appearance.chart_heading.visible = self != Self::PlotOnly;
        appearance.chart.legend = matches!(self, Self::Standard | Self::WithTable);
        appearance.chart.axes = !chart.circular() && self != Self::PlotOnly;
        appearance.chart.hide_axis_titles = self == Self::PlotOnly;
        appearance.chart.gridlines &= self != Self::PlotOnly;
        appearance.chart.data_labels = self == Self::DirectLabels;
        appearance.chart.data_table = self == Self::WithTable;
        appearance.series_styles.retain_mut(|series| {
            series.format.data_labels = None;
            !series.is_default()
        });
    }
}
