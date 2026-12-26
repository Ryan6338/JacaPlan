use super::{
    ReportDesigner,
    actions::{self, Action},
    combo, menu,
    properties::{Detail, Tab},
    tables,
};
use crate::theme::Palette;
use eframe::egui::{
    self, Color32, CursorIcon, FontId, Painter, Pos2, Rect, ScrollArea, Sense, Stroke, StrokeKind,
    Ui, Vec2, vec2,
};
use jacaplan_core::{
    Plan,
    report::{
        Report, ReportBlock, ReportBounds, ReportChartPointKey, ReportChartTitleKind,
        ReportContent, ReportDataLabelKey, ReportDataLabelOffset, ReportField, ReportPicture,
        ReportTableRowKey, ReportTemplate, ReportTitlePosition,
    },
};
use jacaplan_formats::reports::design::{
    BoxRect, ChartDataLabelRegion, ChartPointRegion, ChartTitleRegion, Drawing, FillPath, Mark,
    PAGE_HEIGHT, PAGE_WIDTH, PageGeometry, ReportData, ReportPaint, TableCellRegion, block_rect,
    clip_fill_polygon, report_picture_pixels,
};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Pictures(HashMap<usize, Option<egui::TextureHandle>>);

impl Pictures {
    fn get(
        &mut self,
        ctx: &egui::Context,
        picture: &ReportPicture,
    ) -> Option<&egui::TextureHandle> {
        self.0
            .entry(picture.jpeg.as_ptr() as usize)
            .or_insert_with(|| {
                let rgb = report_picture_pixels(picture).ok()?;
                let image = egui::ColorImage::from_rgb(
                    [rgb.width() as usize, rgb.height() as usize],
                    rgb.as_raw(),
                );
                Some(ctx.load_texture("report-picture", image, egui::TextureOptions::LINEAR))
            })
            .as_ref()
    }
}

pub(super) struct Gesture {
    index: usize,
    start: Pos2,
    target: DragTarget,
}

enum DragTarget {
    Section {
        bounds: ReportBounds,
        resize: bool,
    },
    Title {
        region: ChartTitleRegion,
        position: ReportTitlePosition,
    },
    Label {
        region: ChartDataLabelRegion,
        offset: ReportDataLabelOffset,
    },
}

enum SectionDetail<'a> {
    Title(ChartTitleRegion),
    Label(&'a ChartDataLabelRegion),
    Cell(&'a TableCellRegion),
    Point(&'a ChartPointRegion),
}

enum DetailKey {
    Title(ReportChartTitleKind),
    Label(ReportDataLabelKey),
    Point(ReportChartPointKey),
    Cell {
        row: ReportTableRowKey,
        field: Option<ReportField>,
    },
}

impl SectionDetail<'_> {
    fn edit_label(&self) -> &'static str {
        match self {
            Self::Cell(_) => "Format table cell…",
            Self::Point(_) => "Format data point…",
            Self::Label(_) => "Edit data label…",
            Self::Title(region) if region.kind == ReportChartTitleKind::Heading => "Edit title…",
            Self::Title(_) => "Format axis title…",
        }
    }

    fn editor(&self, block: &ReportBlock, plan: &Plan) -> (Tab, Option<Detail>) {
        let detail = match self {
            Self::Cell(region) => Detail::Cell(tables::CellEditor::new(region, plan)),
            Self::Point(region) => Detail::Point(combo::PointEditor::new(region)),
            Self::Label(region) => Detail::label(block, region),
            Self::Title(region) if region.kind == ReportChartTitleKind::Heading => {
                return (Tab::Content, None);
            }
            Self::Title(region) => Detail::Axis(region.kind),
        };
        (Tab::Detail, Some(detail))
    }

    fn key(&self) -> DetailKey {
        match self {
            Self::Title(region) => DetailKey::Title(region.kind),
            Self::Label(region) => DetailKey::Label(region.key.clone()),
            Self::Point(region) => DetailKey::Point(region.key.clone()),
            Self::Cell(region) => DetailKey::Cell {
                row: region.row.clone(),
                field: region.field,
            },
        }
    }

    fn start_drag(self) -> Option<DragTarget> {
        Some(match self {
            Self::Title(region) => DragTarget::Title {
                region,
                position: drag_title(region, Vec2::ZERO),
            },
            Self::Label(region) => DragTarget::Label {
                region: region.clone(),
                offset: drag_label(region, Vec2::ZERO),
            },
            Self::Cell(_) | Self::Point(_) => return None,
        })
    }
}

impl DetailKey {
    fn bounds(self, drawing: &Drawing) -> Option<BoxRect> {
        match self {
            Self::Title(kind) => drawing
                .chart_titles()
                .iter()
                .find(|region| region.kind == kind)
                .map(|region| region.bounds),
            Self::Label(key) => drawing
                .data_labels()
                .find(|region| region.key == key)
                .map(|region| region.bounds),
            Self::Point(_) => None,
            Self::Cell { row, field } => drawing
                .table_cells()
                .iter()
                .find(|region| region.row == row && region.field == field)
                .map(|region| region.bounds),
        }
    }
}

impl DragTarget {
    fn bounds(&self, fallback: ReportBounds) -> ReportBounds {
        match self {
            Self::Section { bounds, .. } => *bounds,
            Self::Title { .. } | Self::Label { .. } => fallback,
        }
    }

    fn update(&mut self, block: &ReportBlock, delta: Vec2, cell: [f32; 2]) {
        match self {
            Self::Section { bounds, resize } => {
                let dx = (delta.x / cell[0]).round() as i32;
                let dy = (delta.y / cell[1]).round() as i32;
                *bounds = if *resize {
                    block.bounds.resized(dx, dy)
                } else {
                    block.bounds.moved(dx, dy)
                };
            }
            Self::Title { region, position } => {
                *position = drag_title(*region, delta);
            }
            Self::Label { region, offset } => *offset = drag_label(region, delta),
        }
    }

    fn apply(&self, block: &mut ReportBlock) {
        match self {
            Self::Section { bounds, .. } => block.bounds = *bounds,
            Self::Title { region, position } => {
                block
                    .appearance
                    .set_chart_title_position(region.kind, Some(*position));
            }
            Self::Label { region, offset } => {
                block
                    .appearance
                    .edit_data_label(region.key.clone(), |label| label.offset = Some(*offset));
            }
        }
    }
}

fn drag_label(region: &ChartDataLabelRegion, delta: Vec2) -> ReportDataLabelOffset {
    let frame = region.frame;
    let bounds = region.bounds;
    let x = bounds.x + bounds.width * 0.5 + delta.x - region.anchor[0];
    let y = bounds.y + bounds.height * 0.5 + delta.y - region.anchor[1];
    ReportDataLabelOffset::from_fractions(x / frame.width.max(1.0), y / frame.height.max(1.0))
}

fn drag_title(region: ChartTitleRegion, delta: Vec2) -> ReportTitlePosition {
    let travel_x = region.frame.width - region.bounds.width;
    let travel_y = region.frame.height - region.bounds.height;
    let x = if travel_x > 0.0 {
        (region.bounds.x + delta.x - region.frame.x) / travel_x
    } else {
        0.0
    };
    let y = if travel_y > 0.0 {
        (region.bounds.y + delta.y - region.frame.y) / travel_y
    } else {
        0.0
    };
    ReportTitlePosition::from_fractions(x, y)
}

struct Surface {
    origin: Pos2,
    scale: f32,
}

impl Surface {
    fn pos(&self, x: f32, y: f32) -> Pos2 {
        self.origin + vec2(x, y) * self.scale
    }

    fn location(&self, position: Pos2) -> [f32; 2] {
        let point = (position - self.origin) / self.scale;
        [point.x, point.y]
    }

    fn grid_cell(&self, position: Pos2, geometry: PageGeometry) -> [u8; 2] {
        let [x, y] = self.location(position);
        let origin = geometry.block_rect(ReportBounds::new(0, 0, 1, 1));
        [
            ((x - origin.x) / geometry.cell[0]) as u8,
            ((y - origin.y) / geometry.cell[1]) as u8,
        ]
    }

    fn rect(&self, rect: BoxRect) -> Rect {
        Rect::from_min_size(
            self.pos(rect.x, rect.y),
            vec2(rect.width, rect.height) * self.scale,
        )
    }

    fn paint_fill(
        &self,
        painter: &Painter,
        path: &FillPath,
        paint: ReportPaint,
        pictures: &mut Pictures,
    ) {
        let mut mesh = egui::Mesh::default();
        match paint {
            ReportPaint::Gradient(gradient) => {
                let stops = gradient.stops();
                let fraction = |point| gradient.fraction(point);
                path.for_each_polygon(|polygon| {
                    for pair in stops.windows(2) {
                        let low = if pair[0].position == 0 {
                            -0.001
                        } else {
                            f32::from(pair[0].position) * 0.01
                        };
                        let high = if pair[1].position == 100 {
                            1.001
                        } else {
                            f32::from(pair[1].position) * 0.01
                        };
                        let clipped = clip_fill_polygon(polygon, low, true, fraction);
                        let clipped = clip_fill_polygon(&clipped, high, false, fraction);
                        let start = mesh.vertices.len() as u32;
                        for point in &clipped {
                            let [r, g, b] = gradient.gradient.color(fraction(*point));
                            mesh.colored_vertex(
                                self.pos(point[0], point[1]),
                                Color32::from_rgb(r, g, b),
                            );
                        }
                        add_fill_triangles(&mut mesh, start, clipped.len());
                    }
                });
            }
            ReportPaint::Picture {
                rect,
                source,
                picture,
            } => {
                let Some(texture) = pictures.get(painter.ctx(), &picture) else {
                    return;
                };
                mesh.texture_id = texture.id();
                path.for_each_polygon(|polygon| {
                    let clipped = clip_fill_polygon(polygon, rect.x, true, |point| point[0]);
                    let clipped =
                        clip_fill_polygon(&clipped, rect.x + rect.width, false, |point| point[0]);
                    let clipped = clip_fill_polygon(&clipped, rect.y, true, |point| point[1]);
                    let clipped =
                        clip_fill_polygon(&clipped, rect.y + rect.height, false, |point| point[1]);
                    let start = mesh.vertices.len() as u32;
                    for &[x, y] in &clipped {
                        let u = source.x + source.width * ((x - rect.x) / rect.width);
                        let v = source.y + source.height * ((y - rect.y) / rect.height);
                        mesh.vertices.push(egui::epaint::Vertex {
                            pos: self.pos(x, y),
                            uv: egui::pos2(u, v),
                            color: Color32::WHITE,
                        });
                    }
                    add_fill_triangles(&mut mesh, start, clipped.len());
                });
            }
        }
        if !mesh.indices.is_empty() {
            painter.add(egui::Shape::mesh(mesh));
        }
    }

    fn draw(&self, painter: &Painter, drawing: Drawing, pictures: &mut Pictures) {
        let color = |[r, g, b]: [u8; 3]| Color32::from_rgb(r, g, b);
        for mark in drawing.0 {
            match mark {
                Mark::Fill(rect, rgb) => {
                    painter.rect_filled(self.rect(rect), 0, color(rgb));
                }
                Mark::Line {
                    from,
                    to,
                    width,
                    color: rgb,
                } => {
                    painter.line_segment(
                        [self.pos(from[0], from[1]), self.pos(to[0], to[1])],
                        Stroke::new(width * self.scale, color(rgb)),
                    );
                }
                Mark::Polygon {
                    points,
                    fill,
                    stroke,
                    width,
                } => {
                    let points = points.into_iter().map(|[x, y]| self.pos(x, y)).collect();
                    let stroke = Stroke::new(width * self.scale, color(stroke));
                    if let Some(fill) = fill {
                        painter.add(egui::Shape::convex_polygon(points, color(fill), stroke));
                    } else {
                        painter.add(egui::Shape::closed_line(points, stroke));
                    }
                }
                Mark::Slice { rim, color: rgb } => {
                    let mut mesh = egui::Mesh::default();
                    for [x, y] in rim.iter().flatten().copied() {
                        mesh.colored_vertex(self.pos(x, y), color(rgb));
                    }
                    for index in (0..rim.len().saturating_sub(1) as u32).map(|index| index * 2) {
                        mesh.add_triangle(index, index + 2, index + 1);
                        mesh.add_triangle(index + 1, index + 2, index + 3);
                    }
                    painter.add(egui::Shape::mesh(mesh));
                }
                Mark::Painted { path, paint } => self.paint_fill(painter, &path, paint, pictures),
                Mark::Picture {
                    rect,
                    source,
                    picture,
                } => {
                    let image = pictures.get(painter.ctx(), &picture);
                    let screen = self.rect(rect);
                    if let Some(image) = image {
                        painter.image(
                            image.id(),
                            screen,
                            Rect::from_min_size(
                                Pos2::new(source.x, source.y),
                                vec2(source.width, source.height),
                            ),
                            Color32::WHITE,
                        );
                    } else {
                        painter.text(
                            screen.center(),
                            egui::Align2::CENTER_CENTER,
                            "Picture unavailable",
                            FontId::proportional(12.0),
                            Palette::LIGHT.muted,
                        );
                    }
                }
                Mark::Text {
                    x,
                    top,
                    size,
                    width,
                    color: rgb,
                    face,
                    rotation,
                    text,
                } => {
                    let font = super::text::font(face, size * self.scale);
                    let rgb = color(rgb);
                    let mut job = egui::text::LayoutJob::simple_singleline(text, font, rgb);
                    job.wrap.max_width = width * self.scale;
                    job.wrap.max_rows = 1;
                    job.wrap.break_anywhere = true;
                    let galley = painter.layout_job(job);
                    let galley = if galley.elided && face.width(&galley.job.text, size) <= width {
                        // A line that fits in the PDF can exceed the same box on screen
                        // because the canvas uses pixel-rounded glyph advances.
                        let full = painter.layout_no_wrap(
                            galley.job.text.clone(),
                            super::text::font(face, size * self.scale),
                            rgb,
                        );
                        let ratio = (width * self.scale / full.size().x).min(1.0);
                        painter.layout_no_wrap(
                            galley.job.text.clone(),
                            super::text::font(face, size * self.scale * ratio),
                            rgb,
                        )
                    } else {
                        galley
                    };
                    let position = self.pos(x, top);
                    let turns = rotation.quarter_turns();
                    if turns == 0 {
                        painter.galley(position, galley, rgb);
                    } else {
                        painter.add(
                            egui::epaint::TextShape::new(position, galley, rgb)
                                .with_angle(f32::from(turns) * std::f32::consts::FRAC_PI_2),
                        );
                    }
                }
            };
        }
    }
}

#[cfg(test)]
#[test]
fn preview_preserves_text_that_fits_the_print_layout() {
    use jacaplan_formats::reports::design::{ReportTextFace, TextRotation};

    let ctx = egui::Context::default();
    crate::configure(&ctx);
    let title = "Progress by phase";
    let size = 15.0;
    let width = ReportTextFace::Regular.width(title, size) + 0.5;
    for scale in [0.43, 0.63, 0.78, 1.0] {
        let output = ctx.run(egui::RawInput::default(), |ctx| {
            let surface = Surface {
                origin: Pos2::ZERO,
                scale,
            };
            let painter = ctx.layer_painter(egui::LayerId::background());
            let mut drawing = Drawing::default();
            drawing.0.push(Mark::Text {
                x: 0.0,
                top: 0.0,
                size,
                width,
                color: [0, 0, 0],
                face: ReportTextFace::Regular,
                rotation: TextRotation::None,
                text: title.into(),
            });
            surface.draw(&painter, drawing, &mut Pictures::default());
        });
        assert!(
            output.shapes.iter().any(|shape| matches!(&shape.shape,
            egui::Shape::Text(text) if text.galley.job.text == title && !text.galley.elided)),
            "scale {scale}"
        );
    }
}

fn add_fill_triangles(mesh: &mut egui::Mesh, start: u32, vertices: usize) {
    for index in 2..vertices as u32 {
        mesh.add_triangle(start, start + index - 1, start + index);
    }
}

impl ReportDesigner {
    pub(super) fn workspace(
        &mut self,
        ui: &mut Ui,
        report: &mut Report,
        data: &ReportData<'_>,
        plan: &Plan,
        shared: bool,
    ) -> Option<Action> {
        let height = ui.available_height();
        if self.preview {
            return self.canvas(ui, report, data, plan, shared);
        }
        let palette = Palette::ui(ui);
        let inspector_width = 220.0;
        let canvas_width =
            (ui.available_width() - inspector_width - ui.spacing().item_spacing.x).max(160.0);
        let mut action = None;
        ui.horizontal_top(|ui| {
            ui.allocate_ui_with_layout(
                vec2(canvas_width, height),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(canvas_width);
                    action = self.canvas(ui, report, data, plan, shared);
                },
            );
            egui::Frame::new()
                .fill(palette.panel)
                .stroke(Stroke::new(1.0_f32, palette.line))
                .corner_radius(6)
                .inner_margin(11)
                .show(ui, |ui| {
                    ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                        ui.set_width(inspector_width - 24.0);
                        ui.set_height((height - 24.0).max(60.0));
                        ScrollArea::vertical()
                            .id_salt("report-inspector")
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                action = self
                                    .inspector(ui, &mut report.pages[self.page], plan)
                                    .or(action.take());
                            });
                    });
                });
        });
        action
    }

    fn canvas(
        &mut self,
        ui: &mut Ui,
        report: &mut Report,
        data: &ReportData<'_>,
        plan: &Plan,
        shared: bool,
    ) -> Option<Action> {
        let available = ui.available_size();
        let geometry = PageGeometry::new(report.setup);
        let page_size = vec2(geometry.width, geometry.height);
        let scale = if self.actual_size {
            1.0
        } else {
            let fit = (available - Vec2::splat(26.0)) / page_size;
            fit.x.min(fit.y).clamp(0.35, 1.0)
        };
        let size = page_size * scale;
        let palette = Palette::ui(ui);
        let header = data.header(report, self.page);
        let page = &mut report.pages[self.page];
        self.pictures.0.retain(|key, _| {
            page.blocks
                .iter()
                .flat_map(ReportBlock::pictures)
                .any(|picture| picture.jpeg.as_ptr() as usize == *key)
        });
        let scroll = ScrollArea::both()
            .id_salt(("report-canvas", self.report, self.page))
            .scroll_source(egui::scroll_area::ScrollSource {
                drag: false,
                ..Default::default()
            })
            .auto_shrink([false, false]);
        let mut action = None;
        scroll.show(ui, |ui| {
            let outer = ui.allocate_space(size.max(available - Vec2::splat(14.0))).1;
            let rect = Rect::from_center_size(outer.center(), size);
            let surface = Surface {
                origin: rect.min,
                scale,
            };
            let painter = ui.painter().with_clip_rect(rect);
            ui.painter()
                .rect_filled(rect.translate(vec2(0.0, 3.0)), 2, palette.shadow);
            painter.rect_filled(rect, 0, Color32::WHITE);
            painter.rect_stroke(
                rect,
                0,
                Stroke::new(1.0_f32, palette.line),
                StrokeKind::Inside,
            );
            surface.draw(&painter, header, &mut self.pictures);
            let canvas = ui.interact(rect, ui.id().with("paper"), Sense::click());
            if canvas.clicked() || canvas.secondary_clicked() {
                self.reset_selection();
            }
            if !self.preview {
                menu::context(&canvas, |ui| {
                    ui.strong("Add section");
                    menu::divider(ui);
                    let at = popup_position(&canvas).map(|pos| surface.grid_cell(pos, geometry));
                    action = actions::add_menu(ui, at);
                    menu::divider(ui);
                    if menu::item(ui, "Page setup…").clicked() {
                        self.dialog = Some(super::Dialog::PageSetup(report.setup));
                    }
                });
            }
            if !self.preview && page.blocks.is_empty() {
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "Right-click to add a section",
                    FontId::proportional(13.0),
                    Palette::LIGHT.muted,
                );
            }
            let count = page.blocks.len();
            for (index, block) in page.blocks.iter_mut().enumerate() {
                let mut draft = None;
                let mut active_detail = None;
                let mut preview_focused = false;
                let selected = !self.preview && self.selected == Some(index);
                let mut drawing = ((selected
                    || ui.input(|input| input.pointer.secondary_clicked()))
                    && (block.content.chart_style().is_some()
                        || matches!(&block.content, ReportContent::Table { .. }))
                    && self.gesture.is_none())
                .then(|| data.block_on(block, geometry));
                if !self.preview {
                    if selected
                        && self.gesture.is_none()
                        && !self.has_dialog()
                        && !ui.ctx().wants_keyboard_input()
                        && let Some(key) = self.selected_label.clone()
                    {
                        if drawing.as_ref().is_some_and(|drawing| {
                            drawing.data_labels().any(|label| label.key == key)
                        }) && ui.input_mut(|input| {
                            input.consume_key(egui::Modifiers::NONE, egui::Key::Delete)
                        }) {
                            block
                                .appearance
                                .edit_data_label(key, |label| label.hidden = true);
                            self.selected_label = None;
                            drawing = None;
                        } else if ui.input_mut(|input| {
                            input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                        }) {
                            self.selected_label = None;
                        }
                    }
                    let bounds = self
                        .gesture
                        .as_ref()
                        .filter(|gesture| gesture.index == index)
                        .map_or(block.bounds, |gesture| gesture.target.bounds(block.bounds));
                    let target = surface.rect(geometry.block_rect(bounds));
                    let handle = resize_handle(target);
                    let response = ui.interact(
                        target,
                        ui.id().with(("section", index)),
                        Sense::click_and_drag(),
                    );
                    let detail_at = |position| {
                        let drawing = drawing.as_ref()?;
                        let hit = |bounds| surface.rect(bounds).expand(2.0).contains(position);
                        drawing
                            .chart_titles()
                            .iter()
                            .rev()
                            .copied()
                            .find(|region| hit(region.bounds))
                            .map(SectionDetail::Title)
                            .or_else(|| {
                                drawing
                                    .data_labels()
                                    .rev()
                                    .find(|region| hit(region.bounds))
                                    .map(SectionDetail::Label)
                            })
                            .or_else(|| {
                                drawing
                                    .table_cells()
                                    .iter()
                                    .find(|region| surface.rect(region.bounds).contains(position))
                                    .map(SectionDetail::Cell)
                            })
                            .or_else(|| {
                                let location = surface.location(position);
                                drawing
                                    .chart_points()
                                    .iter()
                                    .rev()
                                    .find(|region| region.contains(location))
                                    .map(SectionDetail::Point)
                            })
                    };
                    let resize =
                        selected && response.hover_pos().is_some_and(|pos| handle.contains(pos));
                    let hover_detail = if resize {
                        None
                    } else {
                        response.hover_pos().and_then(detail_at)
                    };
                    let response = response.on_hover_cursor(if resize {
                        CursorIcon::ResizeNwSe
                    } else {
                        match &hover_detail {
                            Some(SectionDetail::Cell(_) | SectionDetail::Point(_)) => {
                                CursorIcon::Default
                            }
                            Some(SectionDetail::Title(_) | SectionDetail::Label(_)) => {
                                CursorIcon::Move
                            }
                            None => CursorIcon::Grab,
                        }
                    });
                    active_detail = hover_detail.as_ref().map(SectionDetail::key);
                    if response.clicked() || response.secondary_clicked() {
                        self.select_section(index);
                        if let Some(SectionDetail::Label(region)) = &hover_detail {
                            self.selected_label = Some(region.key.clone());
                        }
                    }
                    if self.section_double_clicked(&response) {
                        let (tab, detail) = hover_detail
                            .as_ref()
                            .map_or((Tab::Content, None), |hit| hit.editor(block, plan));
                        self.properties(index, block, tab, detail);
                    }
                    menu::context(&response, |ui| {
                        let anchor = popup_position(&response);
                        if let Some(hit) = anchor.and_then(detail_at) {
                            if menu::item(ui, hit.edit_label()).clicked() {
                                let (tab, detail) = hit.editor(block, plan);
                                self.properties(index, block, tab, detail);
                            }
                            menu::divider(ui);
                        }
                        action = self.section_menu(ui, index, block, count);
                        menu::divider(ui);
                        menu::submenu(ui, "Add section", |ui| {
                            let at = anchor.map(|pos| surface.grid_cell(pos, geometry));
                            action = actions::add_menu(ui, at);
                        });
                    });
                    if response.drag_started_by(egui::PointerButton::Primary)
                        && let Some(start) = ui.input(|input| input.pointer.press_origin())
                    {
                        let resize = selected && handle.contains(start);
                        let detail = if resize { None } else { detail_at(start) };
                        let target = detail.and_then(SectionDetail::start_drag).unwrap_or(
                            DragTarget::Section {
                                bounds: block.bounds,
                                resize,
                            },
                        );
                        self.select_section(index);
                        if let DragTarget::Label { region, .. } = &target {
                            self.selected_label = Some(region.key.clone());
                        }
                        self.gesture = Some(Gesture {
                            index,
                            start,
                            target,
                        });
                    }
                    if let Some(gesture) = self
                        .gesture
                        .as_mut()
                        .filter(|gesture| gesture.index == index)
                    {
                        if let Some(position) = response.interact_pointer_pos() {
                            gesture.target.update(
                                block,
                                (position - gesture.start) / surface.scale,
                                geometry.cell,
                            );
                        }
                        if response.drag_stopped() {
                            if response.drag_stopped_by(egui::PointerButton::Primary) {
                                gesture.target.apply(block);
                                drawing = None;
                            }
                            self.cancel_gesture();
                        } else if response.dragged() {
                            let mut pending = block.clone();
                            gesture.target.apply(&mut pending);
                            draft = Some(pending);
                            drawing = None;
                            let cursor = match &gesture.target {
                                DragTarget::Section { resize: true, .. } => CursorIcon::ResizeNwSe,
                                DragTarget::Section { resize: false, .. } => CursorIcon::Grabbing,
                                DragTarget::Title { region, .. } => {
                                    active_detail = Some(DetailKey::Title(region.kind));
                                    CursorIcon::Grabbing
                                }
                                DragTarget::Label { region, .. } => {
                                    active_detail = Some(DetailKey::Label(region.key.clone()));
                                    CursorIcon::Grabbing
                                }
                            };
                            ui.ctx().set_cursor_icon(cursor);
                        } else {
                            self.cancel_gesture();
                        }
                    }
                } else if shared {
                    let rect = surface.rect(geometry.block_rect(block.bounds));
                    let response = ui.interact(
                        rect,
                        ui.id().with(("preview-section", index)),
                        Sense::click(),
                    );
                    let title = if block.title.is_empty() {
                        block.content.label()
                    } else {
                        &block.title
                    };
                    if response.clicked() {
                        self.select_section(index);
                        response.request_focus();
                    }
                    preview_focused = response.has_focus();
                    response.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::WidgetType::SelectableLabel,
                            true,
                            self.selected == Some(index),
                            title,
                        )
                    });
                }
                let display = draft.as_ref().unwrap_or(block);
                let drawing = drawing.unwrap_or_else(|| data.block_on(display, geometry));
                if active_detail.is_none() && self.selected == Some(index) {
                    active_detail = self.selected_label.clone().map(DetailKey::Label);
                }
                let point_outline = match &active_detail {
                    Some(DetailKey::Point(key)) => drawing
                        .chart_points()
                        .iter()
                        .rev()
                        .find(|point| &point.key == key)
                        .map(|point| {
                            point
                                .paths
                                .iter()
                                .map(|path| {
                                    path.iter()
                                        .map(|&[x, y]| surface.pos(x, y))
                                        .collect::<Vec<_>>()
                                })
                                .collect::<Vec<_>>()
                        }),
                    _ => None,
                };
                let detail_outline = active_detail
                    .and_then(|detail| detail.bounds(&drawing))
                    .map(|bounds| surface.rect(bounds).expand(2.0));
                surface.draw(&painter, drawing, &mut self.pictures);
                if let Some((_, _, name)) = self
                    .peer_items
                    .iter()
                    .find(|(page, item, _)| *page as usize == self.page && *item as usize == index)
                {
                    let remote = surface.rect(geometry.block_rect(display.bounds));
                    painter.rect_stroke(
                        remote.expand(2.0),
                        2.0,
                        Stroke::new(1.5_f32, palette.accent),
                        StrokeKind::Inside,
                    );
                    painter.text(
                        remote.right_top(),
                        egui::Align2::RIGHT_TOP,
                        name,
                        FontId::proportional(12.0),
                        palette.accent,
                    );
                }
                if (shared || !self.preview) && self.selected == Some(index) || preview_focused {
                    let selected = surface.rect(geometry.block_rect(display.bounds));
                    for path in point_outline.into_iter().flatten() {
                        painter.add(egui::Shape::closed_line(
                            path.clone(),
                            Stroke::new(2.5_f32, Color32::WHITE),
                        ));
                        painter.add(egui::Shape::closed_line(
                            path,
                            Stroke::new(1.0_f32, Palette::LIGHT.accent),
                        ));
                    }
                    if let Some(detail) = detail_outline {
                        painter.rect_stroke(
                            detail,
                            2,
                            Stroke::new(1.0_f32, Palette::LIGHT.accent),
                            StrokeKind::Inside,
                        );
                    }
                    painter.rect_stroke(
                        selected,
                        1,
                        Stroke::new(1.5_f32, Palette::LIGHT.accent),
                        StrokeKind::Inside,
                    );
                    if !self.preview {
                        painter.rect_filled(resize_handle(selected), 1, Palette::LIGHT.accent);
                    }
                }
            }
        });
        action
    }
}

fn popup_position(response: &egui::Response) -> Option<Pos2> {
    egui::Popup::position_of_id(&response.ctx, egui::Popup::default_response_id(response))
}

fn resize_handle(rect: Rect) -> Rect {
    Rect::from_min_max(rect.max - Vec2::splat(9.0), rect.max)
}

pub(super) fn layout_preview(
    ui: &mut Ui,
    report: &Report,
    page: usize,
    index: usize,
    layer: usize,
    bounds: ReportBounds,
) {
    let palette = Palette::ui(ui);
    let geometry = PageGeometry::new(report.setup);
    let size = vec2(geometry.width, geometry.height);
    let scale = ((ui.available_width() - 8.0) / size.x).min(240.0 / size.y);
    let (response, painter) =
        ui.allocate_painter(vec2(ui.available_width(), size.y * scale), Sense::hover());
    let paper = Rect::from_center_size(response.rect.center(), size * scale);
    let surface = Surface {
        origin: paper.min,
        scale,
    };
    painter.rect_filled(paper, 2, palette.panel);
    painter.rect_stroke(
        paper,
        2,
        Stroke::new(1.0_f32, palette.line),
        StrokeKind::Inside,
    );
    let blocks = &report.pages[page].blocks;
    let mut others = blocks.iter().enumerate().filter(|(i, _)| *i != index);
    for slot in 0..blocks.len() {
        let (bounds, color) = if slot == layer {
            (bounds, palette.accent)
        } else {
            (others.next().unwrap().1.bounds, palette.line)
        };
        painter.rect_filled(surface.rect(geometry.block_rect(bounds)), 1, color);
    }
    // Keep the outline visible even when another section covers the selected one.
    painter.rect_stroke(
        surface.rect(geometry.block_rect(bounds)),
        1,
        Stroke::new(1.5_f32, palette.accent),
        StrokeKind::Inside,
    );
}

pub(super) fn chart_preview(
    painter: &Painter,
    viewport: Rect,
    data: &ReportData<'_>,
    block: &ReportBlock,
    geometry: PageGeometry,
    pictures: &mut Pictures,
) {
    let chart = geometry.block_rect(block.bounds);
    let scale = (viewport.width() / chart.width)
        .min(viewport.height() / chart.height)
        .min(1.0);
    let chart_size = vec2(chart.width, chart.height) * scale;
    let rect = Rect::from_center_size(viewport.center(), chart_size);
    let surface = Surface {
        origin: rect.min - vec2(chart.x, chart.y) * scale,
        scale,
    };
    painter.rect_filled(rect, 0, Color32::WHITE);
    surface.draw(
        &painter.with_clip_rect(rect),
        data.block_on(block, geometry),
        pictures,
    );
}

pub(super) fn thumbnail(ui: &mut Ui, template: ReportTemplate) {
    let palette = Palette::ui(ui);
    let size = vec2(175.0, 87.0);
    let (rect, painter) = ui.allocate_painter(size, Sense::hover());
    let rect = rect.rect;
    painter.rect_filled(rect, 4, palette.surface);
    let scale = 0.125;
    let surface = Surface {
        origin: rect.center() - vec2(PAGE_WIDTH, PAGE_HEIGHT) * scale * 0.5,
        scale,
    };
    let paper = Rect::from_min_size(surface.origin, vec2(PAGE_WIDTH, PAGE_HEIGHT) * scale);
    painter.rect_filled(paper, 2, palette.panel);
    painter.rect_stroke(
        paper,
        2,
        Stroke::new(1.0_f32, palette.line),
        StrokeKind::Inside,
    );
    let report = template.create(String::new());
    let header = Rect::from_min_size(surface.pos(34.0, 42.0), vec2(40.0, 3.0));
    painter.rect_filled(header, 1, palette.accent);
    for block in &report.pages[0].blocks {
        let rect = surface.rect(block_rect(block.bounds));
        let color = match block.content {
            ReportContent::Metric { .. } => palette.selected,
            ReportContent::Chart { .. }
            | ReportContent::DataChart { .. }
            | ReportContent::TimeChart { .. } => palette.secondary.gamma_multiply(0.5),
            _ => palette.hover,
        };
        painter.rect_filled(rect, 1, color);
    }
}
