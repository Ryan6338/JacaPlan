use super::{color_option, option_picker};
use eframe::egui::{DragValue, Grid, Label, ScrollArea, Ui};
use jacaplan_core::{
    Plan,
    report::{
        ReportField, ReportSeriesKey, ReportTableBorder, ReportTableCellStyle,
        ReportTableCellTarget, ReportTableFormat, ReportTableHeader, ReportTableLine,
        ReportTableRowKey, ReportTextAlign,
    },
};
use jacaplan_formats::reports::design::TableCellRegion;

pub(super) struct CellEditor {
    caption: String,
    scopes: Vec<(&'static str, ReportTableCellTarget, ReportTableCellStyle)>,
    selected: usize,
}

impl CellEditor {
    pub(super) fn new(cell: &TableCellRegion, plan: &Plan, format: &ReportTableFormat) -> Self {
        let row_name = match &cell.row {
            ReportTableRowKey::Heading => "Column headings",
            ReportTableRowKey::Task(id) => ReportSeriesKey::Task(*id).name(plan),
            ReportTableRowKey::Resource(id) => ReportSeriesKey::Resource(*id).name(plan),
            ReportTableRowKey::Group { label, .. } if !label.is_empty() => label,
            ReportTableRowKey::Group { .. } => "Unspecified",
        };
        let mut scopes = Vec::new();
        let mut add = |name, target| {
            let style = format.cell_style(&target);
            scopes.push((name, target, style));
        };
        let caption = if let Some(field) = cell.field {
            add(
                "Cell",
                ReportTableCellTarget::Cell {
                    row: cell.row.clone(),
                    field,
                },
            );
            add("Row", ReportTableCellTarget::Row(cell.row.clone()));
            add("Column", ReportTableCellTarget::Column(field));
            format!("{row_name} · {}", field.name(plan))
        } else {
            add("Row", ReportTableCellTarget::Row(cell.row.clone()));
            row_name.into()
        };
        Self {
            caption,
            scopes,
            selected: 0,
        }
    }

    pub(super) fn show(&mut self, ui: &mut Ui) {
        ui.label(&self.caption);
        if self.scopes.len() > 1 {
            ui.horizontal(|ui| {
                for (index, (name, _, _)) in self.scopes.iter().enumerate() {
                    ui.selectable_value(&mut self.selected, index, *name);
                }
            });
        }
        let (_, _, style) = &mut self.scopes[self.selected];
        let height = (ui.ctx().screen_rect().height() - 160.0).clamp(120.0, 440.0);
        ScrollArea::vertical().max_height(height).show(ui, |ui| {
            color_option(ui, "Cell fill", &mut style.fill, [220, 236, 246]);
            color_option(ui, "Text color", &mut style.text_color, [30, 40, 60]);
            ui.horizontal(|ui| text_size(ui, &mut style.text_size));
            option_picker(
                ui,
                "Alignment",
                &mut style.alignment,
                &[
                    None,
                    Some(ReportTextAlign::Left),
                    Some(ReportTextAlign::Center),
                    Some(ReportTextAlign::Right),
                ],
                |alignment| alignment.map_or("Inherited", ReportTextAlign::label),
            );
            for (name, setting) in [("Bold", &mut style.bold), ("Italic", &mut style.italic)] {
                option_picker(
                    ui,
                    name,
                    setting,
                    &[None, Some(true), Some(false)],
                    |choice| match choice {
                        None => "Inherited",
                        Some(true) => "On",
                        Some(false) => "Off",
                    },
                );
            }
            ui.collapsing("Borders", |ui| {
                for (name, edge) in [
                    ("Top", &mut style.borders.top),
                    ("Right", &mut style.borders.right),
                    ("Bottom", &mut style.borders.bottom),
                    ("Left", &mut style.borders.left),
                ] {
                    border(ui, name, edge);
                }
            });
            if ui.button("Reset this formatting").clicked() {
                *style = ReportTableCellStyle::default();
            }
        });
    }

    pub(super) fn apply_to(self, format: &mut ReportTableFormat) {
        for (_, target, style) in self.scopes {
            format.set_cell_style(target, style);
        }
    }
}

fn border(ui: &mut Ui, name: &str, edge: &mut ReportTableBorder) {
    ui.push_id(name, |ui| {
        ui.horizontal(|ui| {
            let choices = [
                ReportTableBorder::Inherit,
                ReportTableBorder::Hidden,
                ReportTableBorder::Line(ReportTableLine::default()),
            ];
            let selected = match *edge {
                ReportTableBorder::Inherit => 0,
                ReportTableBorder::Hidden => 1,
                ReportTableBorder::Line(_) => 2,
            };
            let mut choice = selected;
            option_picker(ui, name, &mut choice, &[0, 1, 2], |index| {
                ["Inherited", "Hidden", "Solid"][index]
            });
            if choice != selected {
                *edge = choices[choice];
            }
            if let ReportTableBorder::Line(line) = edge {
                ui.color_edit_button_srgb(&mut line.color)
                    .on_hover_text("Border color");
                let mut points = f32::from(line.weight) / 10.0;
                if ui
                    .add(
                        DragValue::new(&mut points)
                            .range(0.5..=4.0)
                            .speed(0.1)
                            .fixed_decimals(1)
                            .suffix(" pt"),
                    )
                    .on_hover_text("Border weight")
                    .changed()
                {
                    line.weight = (points * 10.0).round() as u8;
                }
            }
        });
    });
}

fn text_size(ui: &mut Ui, size: &mut Option<u8>) {
    let mut custom = size.is_some();
    let label = ui.checkbox(&mut custom, "Custom text size");
    if label.changed() {
        *size = custom.then_some(10);
    }
    if let Some(size) = size {
        ui.add(
            DragValue::new(size)
                .range(ReportTableFormat::TEXT_SIZES)
                .suffix(" pt"),
        )
        .labelled_by(label.id);
    }
}

pub(super) fn format(
    ui: &mut Ui,
    plan: &Plan,
    fields: &[ReportField],
    format: &mut ReportTableFormat,
) {
    ui.collapsing("Table formatting", |ui| {
        option_picker(
            ui,
            "Column headings",
            &mut format.header,
            ReportTableHeader::ALL,
            ReportTableHeader::label,
        );
        ui.checkbox(&mut format.banded_rows, "Banded rows");
        ui.checkbox(&mut format.banded_columns, "Banded columns");
        ui.checkbox(&mut format.horizontal_borders, "Horizontal borders");
        ui.checkbox(&mut format.vertical_borders, "Vertical borders");
        ui.checkbox(&mut format.outline, "Table outline");
        ui.checkbox(&mut format.align_numbers, "Right-align numbers");

        ui.horizontal(|ui| {
            let label = ui.label("Row height");
            ui.add(
                DragValue::new(&mut format.row_height)
                    .range(ReportTableFormat::ROW_HEIGHTS)
                    .suffix(" pt"),
            )
            .labelled_by(label.id)
            .on_hover_text("Rows expand to fit larger text.");
        });
        ui.horizontal(|ui| text_size(ui, &mut format.font_size));
        ui.weak("Double-click a cell to format it, its row, or its column.");

        ui.collapsing("Column widths", |ui| {
            ui.label("100% uses the automatic width. Other columns adjust to fit the table.");
            Grid::new("report-table-widths")
                .num_columns(2)
                .show(ui, |ui| {
                    for &field in fields {
                        let label =
                            ui.add_sized([120.0, 0.0], Label::new(field.name(plan)).truncate());
                        let mut width = format.column_width(field);
                        if ui
                            .add(
                                DragValue::new(&mut width)
                                    .range(ReportTableFormat::COLUMN_WIDTHS)
                                    .suffix("%"),
                            )
                            .labelled_by(label.id)
                            .changed()
                        {
                            format.set_column_width(field, width);
                        }
                        ui.end_row();
                    }
                });
        });
        if ui.button("Reset table formatting").clicked() {
            *format = ReportTableFormat::default();
        }
    });
}
