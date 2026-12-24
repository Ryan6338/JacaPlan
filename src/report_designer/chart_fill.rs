use super::option_picker;
use eframe::egui::{self, Color32, DragValue, Grid, Sense, Ui, vec2};
use jacaplan_core::report::{
    ReportAppearance, ReportChartFill, ReportChartFills, ReportGradient, ReportGradientStop,
    ReportPicture, ReportPictureFit, ReportPictureFormat,
};

pub(super) struct AreaEditor {
    pub fills: ReportChartFills,
    background: [u8; 3],
    plot: bool,
}

impl AreaEditor {
    pub(super) fn new(appearance: &ReportAppearance) -> Self {
        Self {
            fills: appearance.chart_fills.clone(),
            background: appearance.fill.unwrap_or([247, 250, 253]),
            plot: false,
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui) -> bool {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.plot, false, "Chart area");
            ui.selectable_value(&mut self.plot, true, "Plot area");
        });
        let background = self.background;
        show(ui, self.fill(), background, "Automatic")
    }

    fn fill(&mut self) -> &mut ReportChartFill {
        if self.plot {
            &mut self.fills.plot
        } else {
            &mut self.fills.area
        }
    }

    pub(super) fn set_picture(&mut self, picture: ReportPicture) {
        replace_picture(self.fill(), picture);
    }
}

pub(super) fn replace_picture(fill: &mut ReportChartFill, picture: ReportPicture) {
    let format = match fill {
        ReportChartFill::Picture { format, .. } => *format,
        _ => ReportPictureFormat {
            fit: ReportPictureFit::Fill,
            ..Default::default()
        },
    };
    *fill = ReportChartFill::Picture { picture, format };
}

pub(super) fn show(
    ui: &mut Ui,
    fill: &mut ReportChartFill,
    inherited: [u8; 3],
    inherited_name: &'static str,
) -> bool {
    let previous = match fill {
        ReportChartFill::Inherit => 0,
        ReportChartFill::Solid(_) => 1,
        ReportChartFill::None => 2,
        ReportChartFill::Gradient(_) => 3,
        ReportChartFill::Picture { .. } => 4,
    };
    let mut choice = previous;
    option_picker(ui, "Fill", &mut choice, &[0, 1, 2, 3, 4], |choice| {
        [
            inherited_name,
            "Solid color",
            "No fill",
            "Gradient",
            "Picture",
        ][choice]
    });
    if choice != previous {
        let light = inherited.map(|channel| channel + (255 - channel) / 2);
        *fill = match choice {
            0 => ReportChartFill::Inherit,
            1 => ReportChartFill::Solid(inherited),
            2 => ReportChartFill::None,
            3 => ReportChartFill::Gradient(ReportGradient::between(
                if light == inherited {
                    [220, 232, 247]
                } else {
                    inherited
                },
                light,
                90,
            )),
            _ => return true,
        };
    }

    match fill {
        ReportChartFill::Solid(color) => {
            ui.horizontal(|ui| {
                ui.label("Fill color");
                ui.color_edit_button_srgb(color);
            });
        }
        ReportChartFill::Gradient(gradient) => edit_gradient(ui, gradient),
        ReportChartFill::Picture { format, .. } => {
            let replace = ui.button("Replace picture…").clicked();
            picture_format(ui, format);
            return replace;
        }
        _ => {}
    }
    false
}

pub(super) fn picture_format(ui: &mut Ui, format: &mut ReportPictureFormat) {
    option_picker(
        ui,
        "Picture fit",
        &mut format.fit,
        ReportPictureFit::ALL,
        ReportPictureFit::label,
    );
    Grid::new("report-picture-crop")
        .num_columns(2)
        .show(ui, |ui| {
            for ((first, near), (second, far)) in [
                (
                    ("Crop left", &mut format.left),
                    ("Crop right", &mut format.right),
                ),
                (
                    ("Crop top", &mut format.top),
                    ("Crop bottom", &mut format.bottom),
                ),
            ] {
                let mut crop = |name, edge: &mut u8, opposite| {
                    let label = ui.label(name);
                    ui.add(DragValue::new(edge).range(0..=99 - opposite).suffix("%"))
                        .labelled_by(label.id);
                    ui.end_row();
                };
                crop(first, near, *far);
                crop(second, far, *near);
            }
        });
}

fn edit_gradient(ui: &mut Ui, gradient: &mut ReportGradient) {
    ui.horizontal(|ui| {
        let label = ui.label("Gradient angle");
        ui.add(
            DragValue::new(&mut gradient.angle)
                .range(ReportGradient::ANGLES)
                .suffix("°"),
        )
        .labelled_by(label.id);
    });
    let (response, painter) = ui.allocate_painter(vec2(ui.available_width(), 15.0), Sense::hover());
    let mut mesh = egui::Mesh::default();
    // The strip presents stop positions. The configured angle is used on the chart.
    let fractions = std::iter::once(0)
        .chain(gradient.stops.iter().map(|stop| stop.position))
        .chain([100]);
    for (index, position) in fractions.enumerate() {
        let fraction = f32::from(position) / 100.0;
        let [r, g, b] = gradient.color(fraction);
        let color = Color32::from_rgb(r, g, b);
        let x = response.rect.left() + response.rect.width() * fraction;
        mesh.colored_vertex(egui::pos2(x, response.rect.top()), color);
        mesh.colored_vertex(egui::pos2(x, response.rect.bottom()), color);
        if index > 0 {
            let i = index as u32 * 2;
            mesh.add_triangle(i - 2, i, i - 1);
            mesh.add_triangle(i - 1, i, i + 1);
        }
    }
    painter.add(egui::Shape::mesh(mesh));

    let mut remove = None;
    let count = gradient.stops.len();
    let height = (ui.ctx().screen_rect().height() - 380.0).clamp(95.0, 205.0);
    egui::ScrollArea::vertical()
        .max_height(height)
        .show(ui, |ui| {
            for index in 0..count {
                let minimum = index
                    .checked_sub(1)
                    .map_or(0, |i| gradient.stops[i].position + 1);
                let maximum = gradient
                    .stops
                    .get(index + 1)
                    .map_or(100, |next| next.position - 1);
                let stop = &mut gradient.stops[index];
                ui.push_id(index, |ui| {
                    ui.horizontal(|ui| {
                        ui.color_edit_button_srgb(&mut stop.color)
                            .on_hover_text("Stop color");
                        ui.add(
                            DragValue::new(&mut stop.position)
                                .range(minimum..=maximum)
                                .suffix("%"),
                        )
                        .on_hover_text("Stop position");
                        if ui
                            .add_enabled(count > 2, egui::Button::new("Remove"))
                            .clicked()
                        {
                            remove = Some(index);
                        }
                    });
                });
            }
        });
    if let Some(index) = remove {
        gradient.stops.remove(index);
    }

    if ui
        .add_enabled(
            gradient.stops.len() < ReportGradient::MAX_STOPS,
            egui::Button::new("Add stop"),
        )
        .clicked()
    {
        let mut left = 0;
        let mut widest = (0, 0);
        for right in gradient.stops.iter().map(|stop| stop.position).chain([100]) {
            if right - left > widest.1 - widest.0 {
                widest = (left, right);
            }
            left = right;
        }
        let position = widest.0 + (widest.1 - widest.0) / 2;
        let color = gradient.color(f32::from(position) / 100.0);
        let index = gradient
            .stops
            .partition_point(|stop| stop.position < position);
        gradient
            .stops
            .insert(index, ReportGradientStop { position, color });
    }
}
