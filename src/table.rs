pub(crate) mod columns;
pub(crate) mod dropdown;
mod insertion;
pub(crate) mod reorder;
pub(crate) mod resource_picker;
pub(crate) use insertion::{InsertButton, TaskGap};

use crate::{
    table_keys::{self, GridPaste, GridRange, Position, TableKey},
    theme::Palette,
};
use eframe::egui::{
    self, Align, Color32, FontId, Id, Painter, Rect, Response, RichText, Sense, Stroke, StrokeKind,
    Ui, pos2, vec2,
};
use std::hash::Hash;

pub(crate) const SHEET_HEADER: f32 = 53.0;
pub(crate) const ROW_HEIGHT: f32 = 32.0;
const INSET: f32 = 9.0;

#[derive(Clone, Copy)]
pub(crate) enum EditFocus {
    SelectAll,
    End,
    At(egui::Pos2),
}

impl EditFocus {
    pub(crate) fn place(
        self,
        output: &mut egui::text_edit::TextEditOutput,
        text: &str,
        ctx: &egui::Context,
    ) -> egui::text::CCursorRange {
        use egui::text::{CCursor, CCursorRange};

        let end = CCursor::new(text.chars().count());
        let range = match self {
            Self::SelectAll => CCursorRange::two(CCursor::new(0), end),
            Self::End => CCursorRange::one(end),
            Self::At(position) => CCursorRange::one(
                output
                    .galley
                    .cursor_from_pos(vec2(position.x - output.galley_pos.x, 0.0)),
            ),
        };
        output.state.cursor.set_char_range(Some(range));
        output.state.clone().store(ctx, output.response.id);
        ctx.request_repaint();
        range
    }
}

pub(crate) fn cell_editor(
    ui: &mut Ui,
    text: &mut String,
    id: Id,
    size: egui::Vec2,
    font: FontId,
    margin: egui::Margin,
    hint: &str,
) -> egui::text_edit::TextEditOutput {
    let palette = Palette::ui(ui);
    let style = ui.style().clone();
    ui.visuals_mut().selection.bg_fill = palette.selected.lerp_to_gamma(palette.ink, 0.22);
    let color = ui
        .visuals()
        .override_text_color
        .unwrap_or_else(|| ui.visuals().widgets.inactive.text_color());
    // Use the full editable cell height for hit-testing. Keep glyphs centred inside
    // that row so a click below them still resolves to its horizontal position.
    let mut layout = |ui: &Ui, buffer: &dyn egui::TextBuffer, _: f32| {
        let mut job = egui::text::LayoutJob::simple_singleline(
            buffer.as_str().to_owned(),
            font.clone(),
            color,
        );
        job.first_row_min_height = size.y - margin.sum().y;
        job.sections[0].format.valign = Align::Center;
        ui.fonts(|fonts| fonts.layout_job(job))
    };
    let first_shape = ui
        .ctx()
        .graphics_mut(|graphics| graphics.entry(ui.layer_id()).next_idx());
    let output = egui::TextEdit::singleline(text)
        .id(id)
        .frame(false)
        .font(font.clone())
        .vertical_align(Align::Center)
        .margin(margin)
        .hint_text(hint)
        .desired_width(size.x)
        .lock_focus(true)
        .layouter(&mut layout)
        .show(ui);
    ui.set_style(style);

    // Keep the tall row for pointer input and clip only the painted selection and caret
    // back to the font's normal line height.
    let line_height = ui.fonts(|fonts| fonts.row_height(&font));
    let center_y = output.galley_pos.y + output.galley.size().y * 0.5;
    let has_selection = output.cursor_range.is_some_and(|range| !range.is_empty());
    ui.ctx().graphics_mut(|graphics| {
        let list = graphics.entry(ui.layer_id());
        for index in first_shape.0..list.next_idx().0 {
            list.mutate_shape(egui::layers::ShapeIdx(index), |shape| {
                let half_height = match &shape.shape {
                    egui::Shape::Text(text)
                        if has_selection
                            && std::sync::Arc::ptr_eq(&text.galley, &output.galley) =>
                    {
                        line_height * 0.5
                    }
                    egui::Shape::LineSegment { .. } => line_height * 0.5 + 1.0,
                    _ => return,
                };
                shape.clip_rect.min.y = shape.clip_rect.min.y.max(center_y - half_height);
                shape.clip_rect.max.y = shape.clip_rect.max.y.min(center_y + half_height);
            });
        }
    });
    output
}

pub(crate) fn wheel_zoom(ui: &Ui, bounds: Rect) -> Option<(egui::Pos2, f32)> {
    if !ui.is_enabled() || egui::Popup::is_any_open(ui.ctx()) {
        return None;
    }
    let pointer = ui.ctx().pointer_hover_pos()?;
    if !bounds.intersect(ui.clip_rect()).contains(pointer) {
        return None;
    }
    ui.input(|input| {
        let factor = input.zoom_delta();
        (factor.is_finite() && factor > 0.0 && factor != 1.0).then_some((pointer, factor))
    })
}

pub(crate) struct Grid {
    pub columns: Vec<f32>,
    layout: columns::Layout,
    pub left: f32,
    pub width: f32,
}

impl Grid {
    pub fn new(left: f32, width: f32, widths: &[f32], offset: f32) -> Self {
        let mut columns = Vec::with_capacity(widths.len() + 1);
        columns.push(left - offset);
        for &width in widths {
            columns.push(columns.last().copied().unwrap() + width);
        }
        Self {
            columns,
            layout: Default::default(),
            left,
            width,
        }
    }

    pub fn ordered(left: f32, width: f32, widths: &[f32], offset: f32, order: Vec<usize>) -> Self {
        let ordered: Vec<_> = order.iter().map(|&i| widths[i]).collect();
        let mut grid = Self::new(left, width, &ordered, offset);
        grid.layout = columns::Layout::new(order, widths);
        grid
    }

    pub fn shows(&self, column: usize) -> bool {
        let column = self.layout.visual(column);
        self.columns[column] < self.columns[column + 1]
    }

    pub fn cell(&self, row: Rect, index: usize) -> Rect {
        let index = self.layout.visual(index);
        Rect::from_min_max(
            pos2(self.columns[index], row.top()),
            pos2(self.columns[index + 1], row.bottom()),
        )
    }

    pub fn column_at(&self, x: f32) -> Option<usize> {
        let column = self
            .columns
            .partition_point(|&edge| edge <= x)
            .saturating_sub(1);
        (column..self.column_count())
            .chain((0..self.column_count()).rev())
            .map(|i| self.layout.field(i))
            .find(|&i| self.shows(i))
    }

    pub fn edge(&self) -> f32 {
        self.left + self.width
    }

    pub fn clip(&self, rect: Rect) -> Rect {
        rect.intersect(Rect::from_x_y_ranges(
            self.left..=self.edge(),
            rect.y_range(),
        ))
    }

    pub fn max_offset(&self) -> f32 {
        (self.columns.last().unwrap() - self.columns[0] - self.width).max(0.0)
    }

    pub fn column_count(&self) -> usize {
        self.columns.len() - 1
    }

    pub fn shift(&mut self, old: f32, new: f32) {
        for edge in &mut self.columns {
            *edge += old - new;
        }
    }
}

pub(crate) fn paint_label(
    painter: &Painter,
    rect: Rect,
    text: &str,
    size: f32,
    color: Color32,
    center: bool,
    inset: f32,
) {
    paint_font_label(
        painter,
        rect,
        text,
        FontId::proportional(size),
        color,
        center,
        inset,
    );
}

pub(crate) fn paint_font_label(
    painter: &Painter,
    rect: Rect,
    text: &str,
    font: FontId,
    color: Color32,
    center: bool,
    inset: f32,
) {
    let job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    let (position, galley) = label_layout(painter, rect, job, center, inset);
    painter.with_clip_rect(rect).galley(position, galley, color);
}

pub(crate) fn label_layout(
    painter: &Painter,
    rect: Rect,
    mut job: egui::text::LayoutJob,
    center: bool,
    inset: f32,
) -> (egui::Pos2, std::sync::Arc<egui::Galley>) {
    let available = (rect.width() - if center { 4.0 } else { inset + 5.0 }).max(1.0);
    job.wrap.max_width = available;
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = painter.layout_job(job);
    let x = if center {
        rect.center().x - galley.size().x / 2.0
    } else {
        rect.left() + inset
    };
    let y = rect.center().y - galley.size().y / 2.0;
    (pos2(x, y), galley)
}

pub(crate) fn paint_header_background(painter: &Painter, rect: Rect, palette: &Palette) {
    painter.rect_filled(rect, 0, palette.stripe);
}

pub(crate) fn paint_header_label(
    painter: &Painter,
    rect: Rect,
    palette: &Palette,
    label: &str,
    centered: bool,
) {
    paint_label(painter, rect, label, 12.0, palette.muted, centered, INSET);
}

pub(crate) fn paint_read_only(painter: &Painter, rect: Rect, dark: bool) {
    let shade = if dark {
        Color32::from_white_alpha(26)
    } else {
        Color32::from_black_alpha(24)
    };
    painter.rect_filled(rect.shrink(0.5), 0, shade);
}

pub(crate) fn shade_calculated(ui: &mut Ui, rect: Rect) {
    paint_read_only(ui.painter(), rect, ui.visuals().dark_mode);
}

pub(crate) fn bold_family() -> egui::FontFamily {
    use jacaplan_formats::reports::design::ReportTextFace;
    egui::FontFamily::Name(ReportTextFace::Bold.name().into())
}

pub(crate) fn bold(text: RichText) -> RichText {
    text.family(bold_family())
}

pub(crate) fn paint_row(
    painter: &Painter,
    rect: Rect,
    palette: &Palette,
    index: usize,
    selected: bool,
    left_edge: bool,
) {
    let fill = if selected {
        palette.cell_selection
    } else if index.is_multiple_of(2) {
        palette.panel
    } else {
        palette.stripe
    };
    painter.rect_filled(rect, 0, fill);
    if selected && left_edge {
        painter.rect_filled(
            Rect::from_min_size(rect.min, vec2(3.0, rect.height())),
            0,
            palette.accent,
        );
    }
    painter.hline(
        rect.x_range(),
        rect.bottom(),
        Stroke::new(1.0_f32, palette.line),
    );
}

/// Each outline operation moves a whole subtree, including collapsed rows.
/// Skip descendants already covered by a selected ancestor.
pub(crate) fn outline_roots(
    selected: impl Iterator<Item = usize>,
    subtree_end: impl Fn(usize) -> usize,
) -> Vec<usize> {
    let mut end = 0;
    selected
        .filter(|&row| {
            if row < end {
                return false;
            }
            end = subtree_end(row);
            true
        })
        .collect()
}

pub(crate) fn outline_command(
    mut commands: Vec<jacaplan_core::Command>,
    outdent: bool,
) -> jacaplan_core::Command {
    // Outdent inserts immediately after the parent. Work backwards to preserve order.
    if outdent {
        commands.reverse();
    }
    if commands.len() == 1 {
        commands.pop().unwrap()
    } else {
        jacaplan_core::Command::Batch(commands)
    }
}

/// Draw once for the whole block, after the grid rules. Clip the painter rather
/// than the rectangle so scrolling never invents a border at the viewport edge.
pub(crate) fn paint_selection(painter: &Painter, rect: Rect, palette: &Palette, multiple: bool) {
    if multiple {
        painter.rect_filled(rect, 0, palette.range_selection);
    }
    painter.rect_stroke(
        rect.shrink(0.6),
        0,
        Stroke::new(2.0_f32, palette.accent),
        StrokeKind::Inside,
    );
}

/// Keep extending the range when the pointer crosses the visible sheet edge.
pub(crate) fn scroll_selection(ui: &Ui) {
    let clip = ui.clip_rect();
    if clip.is_positive()
        && let Some(point) = ui.input(|i| {
            i.pointer
                .interact_pos()
                .filter(|_| i.pointer.primary_down())
        })
    {
        let delta = (clip.clamp(point) - point).clamp(vec2(-30.0, -20.0), vec2(30.0, 20.0));
        if delta != egui::Vec2::ZERO {
            ui.scroll_with_delta(delta);
            ui.ctx().request_repaint();
        }
    }
}

pub(crate) struct SheetCells {
    grid: Grid,
    viewport: Rect,
    top: f32,
}

impl SheetCells {
    pub fn new(viewport: Rect, offset: f32, gutter: f32, widths: &[f32]) -> Self {
        Self {
            grid: Grid::new(
                viewport.left() + gutter,
                viewport.width() - gutter,
                widths,
                0.0,
            ),
            viewport,
            top: viewport.top() - offset,
        }
    }

    fn cell(&self, (row, column): Position) -> Rect {
        let y = self.top + row as f32 * ROW_HEIGHT;
        self.grid.cell(
            Rect::from_x_y_ranges(self.viewport.x_range(), y..=y + ROW_HEIGHT),
            column,
        )
    }

    pub fn paint(&self, ui: &Ui, range: GridRange) {
        if range.last.1 >= self.grid.column_count() {
            return;
        }
        let rect = self.cell(range.first).union(self.cell(range.last));
        paint_selection(
            &ui.painter().with_clip_rect(self.viewport),
            rect,
            Palette::ui(ui),
            range.first != range.last,
        );
    }

    pub fn drag_target(&self, ui: &Ui, rows: usize) -> Option<Position> {
        let pointer = ui.input(|i| i.pointer.interact_pos())?;
        let clip = self.viewport.intersect(ui.clip_rect());
        if !clip.is_positive() || rows == 0 {
            return None;
        }
        let point = clip.clamp(pointer);
        let row = (((point.y - self.top) / ROW_HEIGHT) as usize).min(rows - 1);
        let column = self.grid.column_at(point.x)?;
        Some((row, column))
    }
}

fn column_rule(painter: &Painter, rect: Rect, palette: &Palette, header: bool) {
    let trim = if header { 7.0 } else { 0.0 };
    painter.vline(
        rect.right(),
        rect.top() + trim..=rect.bottom() - trim,
        Stroke::new(1.0_f32, palette.line),
    );
}

pub(crate) fn resize_handle(ui: &Ui, rect: Rect, id: Id) -> Response {
    let response = ui
        .interact(rect, id, Sense::click_and_drag())
        .on_hover_and_drag_cursor(egui::CursorIcon::ResizeHorizontal);
    if response.clicked() || response.drag_started() {
        response.request_focus();
    }
    if response.has_focus() {
        ui.data_mut(|data| data.insert_temp(Id::new("active-table-resize-handle"), id));
        ui.ctx().memory_mut(|memory| {
            memory.set_focus_lock_filter(
                id,
                egui::EventFilter {
                    horizontal_arrows: true,
                    ..Default::default()
                },
            );
        });
    }
    response
}

pub(crate) fn resize_delta(response: &Response) -> f32 {
    let drag = response.drag_delta().x;
    if drag != 0.0 || !response.has_focus() {
        return drag;
    }
    response.ctx.input_mut(|input| {
        let left = input.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft) as f32;
        let right =
            input.count_and_consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight) as f32;
        12.0 * (right - left)
    })
}

pub(crate) fn resize_has_focus(ctx: &egui::Context) -> bool {
    ctx.data(|data| data.get_temp::<Id>(Id::new("active-table-resize-handle")))
        .is_some_and(|id| ctx.memory(|memory| memory.has_focus(id)))
}

pub(crate) fn column_resize_handle(ui: &Ui, header: Rect, right: f32, id: Id) -> Response {
    let clip = ui.clip_rect().intersect(header);
    let handle = if clip.x_range().contains(right) {
        Rect::from_min_max(
            pos2(right - 9.0, header.top()),
            pos2(right + 7.0, header.bottom()),
        )
        .intersect(clip)
    } else {
        Rect::from_min_size(header.min, egui::Vec2::ZERO)
    };
    resize_handle(ui, handle, id)
}

pub(crate) fn paint_column_resize(
    painter: &Painter,
    rect: Rect,
    handle: &Response,
    palette: &Palette,
) {
    let active = handle.hovered() || handle.dragged() || handle.has_focus();
    painter.vline(
        rect.right() - 1.0,
        rect.top() + 7.0..=rect.bottom() - 7.0,
        if active {
            Stroke::new(2.0_f32, palette.accent)
        } else {
            Stroke::new(1.0_f32, palette.line)
        },
    );
}

pub(crate) struct SheetColumns<'a> {
    fields: Vec<(&'a str, f32)>,
    pub layout: columns::Layout,
}
impl<'a> std::ops::Deref for SheetColumns<'a> {
    type Target = [(&'a str, f32)];
    fn deref(&self) -> &Self::Target {
        &self.fields
    }
}

/// Return the shared column widths and a header response for context menus.
pub(crate) fn resizable_header<'a>(
    ui: &mut Ui,
    id: impl Hash,
    columns: impl IntoIterator<Item = (Id, &'a str, f32)>,
    cutoff: Option<usize>,
) -> (SheetColumns<'a>, Response) {
    resizable_header_with_gutter(ui, id, columns, cutoff, 0.0)
}

pub(crate) fn resizable_header_with_gutter<'a>(
    ui: &mut Ui,
    id: impl Hash,
    columns: impl IntoIterator<Item = (Id, &'a str, f32)>,
    cutoff: Option<usize>,
    gutter: f32,
) -> (SheetColumns<'a>, Response) {
    let table = Id::new(&id);
    let columns: Vec<_> = columns.into_iter().collect();
    let keys: Vec<_> = columns.iter().map(|c| c.0).collect();
    let order = columns::order(ui.ctx(), table, &keys);
    let cutoff = cutoff.and_then(|i| order.iter().position(|&v| v == i));
    let (ordered, response, moved) =
        resizing_header(ui, id, order.iter().map(|&i| columns[i]), cutoff, gutter);
    if let Some(change) = moved {
        columns::save(ui, table, &keys, &order, change);
    }
    let mut fields = ordered.clone();
    for (&index, field) in order.iter().zip(ordered) {
        fields[index] = field;
    }
    let layout = columns::Layout::new(order, &fields.iter().map(|c| c.1).collect::<Vec<_>>());
    (SheetColumns { fields, layout }, response)
}

fn resizing_header<'a>(
    ui: &mut Ui,
    id: impl Hash,
    columns: impl IntoIterator<Item = (Id, &'a str, f32)>,
    cutoff: Option<usize>,
    gutter: f32,
) -> (Vec<(&'a str, f32)>, Response, Option<columns::Move>) {
    let table = ui.make_persistent_id(id);
    let origin = ui.next_widget_position();
    let header =
        Rect::from_x_y_ranges(ui.clip_rect().x_range(), origin.y..=origin.y + SHEET_HEADER);
    // Register the header before the resize handles so the edges still receive drags.
    let response = ui.interact(
        header,
        table.with("header-context"),
        Sense::click_and_drag(),
    );
    let mut left = origin.x + gutter;
    let mut handles = Vec::new();
    let mut widths = Vec::new();
    for (key, label, default) in columns {
        let id = table.with(key);
        let width_id = id.with("column-width");
        let old = ui
            .data(|data| data.get_temp::<f32>(width_id))
            .unwrap_or(default);
        let right = left + old;
        let mut handle = column_resize_handle(ui, header, right, id);
        let width = (old + resize_delta(&handle)).clamp(default.min(64.0), 1200.0);
        if width != old {
            ui.data_mut(|data| data.insert_temp(width_id, width));
            handle.mark_changed();
            ui.ctx().request_repaint();
        }
        let readable_label = label.replace('\n', " ");
        handle.widget_info(|| {
            egui::WidgetInfo::slider(
                true,
                f64::from(width.round()),
                format!("{readable_label} column width"),
            )
        });
        handles
            .push(handle.on_hover_text(format!("Resize {readable_label} · drag or press ← / →")));
        widths.push((label, width));
        left = right;
    }
    draw_header(ui, &widths, cutoff, &handles, gutter, SHEET_HEADER);
    let moved = columns::drag(
        ui,
        &response,
        origin.x + gutter,
        widths.iter().map(|c| c.1),
        |delta| ui.scroll_with_delta(vec2(-delta, 0.0)),
    );
    (widths, response, moved)
}

pub(crate) fn header(ui: &mut Ui, columns: &[(impl AsRef<str>, f32)]) {
    draw_header(ui, columns, None, &[], 0.0, SHEET_HEADER);
}

fn draw_header(
    ui: &mut Ui,
    columns: &[(impl AsRef<str>, f32)],
    cutoff: Option<usize>,
    handles: &[Response],
    gutter: f32,
    height: f32,
) {
    if height == SHEET_HEADER {
        let palette = Palette::ui(ui);
        let origin = ui.next_widget_position();
        let header = Rect::from_min_max(
            origin,
            pos2(ui.clip_rect().right().max(origin.x), origin.y + height),
        );
        paint_header_background(ui.painter(), header, palette);
        ui.painter().hline(
            header.x_range(),
            header.bottom(),
            Stroke::new(1.0_f32, palette.line),
        );
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let palette = Palette::ui(ui);
        if gutter > 0.0 {
            let (_, mut rect) = ui.allocate_space(vec2(gutter, height));
            let pinned = gutter == reorder::OUTLINE_WIDTH || gutter == reorder::TOGGLE_WIDTH;
            if pinned {
                rect = rect.translate(vec2((ui.clip_rect().left() - rect.left()).max(0.0), 0.0));
            }
            paint_header_background(ui.painter(), rect, palette);
            column_rule(ui.painter(), rect, palette, true);
            if pinned {
                let mut clip = ui.clip_rect();
                clip.min.x = rect.right();
                ui.set_clip_rect(clip);
            }
        }
        for (index, (title, width)) in columns.iter().enumerate() {
            let title = title.as_ref();
            let (rect, response) = ui.allocate_exact_size(vec2(*width, height), Sense::hover());
            paint_header_background(ui.painter(), rect, palette);
            if let Some((top, bottom)) = title.split_once('\n') {
                let split = rect.center().y;
                let upper = Rect::from_min_max(rect.min, pos2(rect.right(), split));
                let lower = Rect::from_min_max(pos2(rect.left(), split), rect.max);
                paint_label(ui.painter(), upper, top, 10.0, palette.muted, true, 0.0);
                paint_label(ui.painter(), lower, bottom, 12.0, palette.ink, true, 0.0);
            } else {
                paint_header_label(ui.painter(), rect, palette, title, title == "ID");
            }
            if let Some(handle) = handles.get(index) {
                paint_column_resize(ui.painter(), rect, handle, palette);
            } else {
                column_rule(ui.painter(), rect, palette, true);
            }
            ui.painter().hline(
                rect.x_range(),
                rect.bottom(),
                Stroke::new(1.0_f32, palette.line),
            );
            ui.ctx().accesskit_node_builder(response.id, |node| {
                node.set_role(egui::accesskit::Role::ColumnHeader);
                node.set_label(title.replace('\n', " "));
                if cutoff == Some(index) {
                    node.set_description("Contains the status date");
                }
            });
            if cutoff == Some(index) {
                ui.painter().vline(
                    rect.right() - 2.0,
                    rect.y_range(),
                    Stroke::new(2.0_f32, palette.accent),
                );
                response.on_hover_text("Contains the status date");
            }
        }
    });
}

pub(crate) fn sheet_border(ui: &Ui, rect: Rect) {
    ui.painter().rect_stroke(
        rect,
        4,
        Stroke::new(1.0_f32, Palette::ui(ui).line),
        StrokeKind::Inside,
    );
}

pub(crate) fn sheet_scroll<R>(
    ui: &mut Ui,
    scroll: egui::ScrollArea,
    draw: impl FnOnce(&mut Ui) -> R,
) -> R {
    let output = scroll.auto_shrink([false, false]).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        draw(ui)
    });
    sheet_border(ui, output.inner_rect);
    output.inner
}

/// Continue column dividers without creating extra selectable rows or scroll range.
pub(crate) fn sheet_tail(
    ui: &Ui,
    viewport: Rect,
    top: f32,
    gutter: f32,
    widths: impl Iterator<Item = f32>,
) {
    if top >= viewport.bottom() || !viewport.is_finite() {
        return;
    }
    let painter = ui.painter().with_clip_rect(viewport);
    let palette = Palette::ui(ui);
    let mut x = viewport.left();
    painter.rect_filled(
        Rect::from_min_max(pos2(x, top), viewport.max),
        0,
        palette.panel,
    );
    for width in std::iter::once(gutter)
        .chain(widths)
        .filter(|width| *width > 0.0)
    {
        let rect = Rect::from_min_max(pos2(x, top), pos2(x + width, viewport.bottom()));
        column_rule(&painter, rect, palette, false);
        x += width;
    }
}

/// Reserve the full cell for selection and give its editor a padded, clipped UI.
pub(crate) fn grid_slot(
    ui: &mut Ui,
    id: Id,
    width: f32,
    stripe: Option<usize>,
    first: bool,
    selected: bool,
) -> (Rect, Ui) {
    grid_slot_at(ui, id, width, stripe, first, selected, 0.0)
}

/// Keep allocation in renderer order but place the entire interactive cell at
/// its displayed position, including the editor, hit target and selection.
pub(crate) fn grid_slot_at(
    ui: &mut Ui,
    id: Id,
    width: f32,
    stripe: Option<usize>,
    first: bool,
    selected: bool,
    offset: f32,
) -> (Rect, Ui) {
    let (slot, _) = ui.allocate_exact_size(vec2(width, ROW_HEIGHT), Sense::hover());
    let rect = slot.translate(vec2(offset, 0.0));
    let palette = Palette::ui(ui);
    if let Some(index) = stripe {
        paint_row(ui.painter(), rect, palette, index, selected, first);
    } else {
        ui.painter().rect_filled(
            rect,
            0,
            if selected {
                palette.cell_selection
            } else {
                palette.panel
            },
        );
    }
    column_rule(ui.painter(), rect, palette, false);
    let mut cell = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(id)
            .max_rect(rect.shrink2(vec2(INSET, 0.0)))
            .layout(egui::Layout::left_to_right(Align::Center)),
    );
    cell.set_clip_rect(ui.clip_rect().intersect(rect));
    cell.spacing_mut().button_padding.x = 0.0;
    (rect, cell)
}

pub(crate) fn cell_response(ui: &Ui, rect: Rect, id: Id, sense: Sense) -> Response {
    ui.interact(rect.intersect(ui.clip_rect()), id, sense)
}

pub(crate) fn cell_access(response: &Response, label: &str, value: &str, selected: bool) {
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_role(egui::accesskit::Role::Cell);
        node.set_label(label);
        node.set_value(value);
        node.set_selected(selected);
    });
}

/// Keep row controls at the visible left edge while the cells scroll underneath.
pub(crate) fn pinned_gutter(
    ui: &mut Ui,
    id: Id,
    width: f32,
    stripe: Option<usize>,
    selected: bool,
) -> (Rect, Ui) {
    let mut clip = ui.clip_rect();
    let offset = (clip.left() - ui.next_widget_position().x).max(0.0);
    let (rect, controls) = grid_slot_at(ui, id, width, stripe, true, selected, offset);
    clip.min.x = rect.right();
    ui.set_clip_rect(clip);
    (rect, controls)
}

pub(crate) fn summary_toggle(
    ui: &Ui,
    painter: &Painter,
    cell: Rect,
    id: Id,
    collapsed: bool,
) -> Response {
    let mark = pos2(cell.left() + 10.0, cell.center().y);
    let points = if collapsed {
        [vec2(-2.0, -4.0), vec2(-2.0, 4.0), vec2(3.0, 0.0)]
    } else {
        [vec2(-4.0, -2.0), vec2(4.0, -2.0), vec2(0.0, 3.0)]
    };
    painter.add(egui::Shape::convex_polygon(
        points.into_iter().map(|offset| mark + offset).collect(),
        Palette::ui(ui).muted,
        Stroke::NONE,
    ));
    let area = Rect::from_center_size(mark, vec2(16.0, 25.0)).intersect(painter.clip_rect());
    ui.interact(area, id, Sense::click())
        .on_hover_text(if collapsed {
            "Expand summary"
        } else {
            "Collapse summary"
        })
}

pub(crate) fn label(ui: &mut Ui, rect: Rect, text: RichText) {
    paint_label_truncated(ui, rect, text);
}

/// Paint a single-line cell and report whether it needs a full-text tooltip.
pub(crate) fn paint_label_truncated(ui: &mut Ui, rect: Rect, text: RichText) -> bool {
    let (position, galley, _) = egui::Label::new(text)
        .selectable(false)
        .truncate()
        .layout_in_ui(ui);
    let truncated = galley.elided;
    if ui.is_rect_visible(rect) {
        ui.painter().galley(position, galley, Palette::ui(ui).ink);
    }
    truncated
}

#[derive(Clone, Copy)]
struct Selection {
    row: Id,
    column: usize,
    anchor: Option<(Id, usize)>,
    focus: (Id, usize),
    editor: Option<(Id, bool)>,
}

pub(crate) struct Row<'a> {
    insert: &'a mut InsertButton,
    insertable: bool,
    ui: &'a mut Ui,
    table: Id,
    columns: &'a [f32],
    layout: &'a columns::Layout,
    headings: &'a [String],
    gutter: f32,
    index: usize,
    stripe: Option<usize>,
    key: Id,
    column: usize,
    selection: &'a mut Option<Selection>,
    drag: &'a mut Option<Position>,
    reveal: bool,
    copied: Option<(&'a mut [String], usize)>,
}

impl Row<'_> {
    pub fn allow_insertion(&mut self) {
        self.insertable = self.ui.is_visible();
    }

    /// Start alternating at the first visible data row after a fixed summary.
    pub fn stripe_after_summary(&mut self, populated: bool) {
        self.stripe = self.index.checked_sub(1).filter(|_| populated);
    }

    pub fn interactive(&mut self, value: &str, render: impl FnOnce(&mut Ui, Rect, Response, bool)) {
        self.capture(value);
        self.cell(|ui, rect, response, active, heading| {
            cell_access(&response, heading, value, active);
            render(ui, rect, response, active);
        });
    }

    pub fn gutter(&mut self, render: impl FnOnce(&mut Ui, Rect)) {
        let (rect, mut ui) = pinned_gutter(
            self.ui,
            self.table.with((self.key, "gutter")),
            self.gutter,
            self.stripe,
            self.selection
                .is_some_and(|selected| selected.row == self.key),
        );
        render(&mut ui, rect);
    }

    pub fn text(&mut self, value: impl Into<RichText>) -> Response {
        self.text_with(value, |_, _| {})
    }

    pub fn indented_text(&mut self, value: impl Into<RichText>, indent: f32) -> Response {
        self.text_cell(value, indent, |_, _| {})
    }

    pub fn text_with(
        &mut self,
        value: impl Into<RichText>,
        render: impl FnOnce(&mut Ui, &Response),
    ) -> Response {
        self.text_cell(value, 0.0, render)
    }

    fn text_cell(
        &mut self,
        value: impl Into<RichText>,
        indent: f32,
        render: impl FnOnce(&mut Ui, &Response),
    ) -> Response {
        let text = value.into();
        let value = text.text().to_owned();
        self.capture(&value);
        self.cell(|ui, rect, response, active, heading| {
            shade_calculated(ui, rect);
            if indent > 0.0 {
                ui.add_space(indent);
            }
            label(ui, rect, text);
            cell_access(&response, heading, &value, active);
            render(ui, &response);
            response
        })
    }

    pub fn widget<R>(&mut self, render: impl FnOnce(&mut Ui, &Response) -> R) -> R {
        self.widget_value("", render)
    }

    pub fn widget_value<R>(
        &mut self,
        value: impl AsRef<str>,
        render: impl FnOnce(&mut Ui, &Response) -> R,
    ) -> R {
        let value = value.as_ref();
        self.capture(value);
        self.cell(|ui, _, response, active, heading| {
            cell_access(&response, heading, value, active);
            render(ui, &response)
        })
    }

    pub fn input(&mut self, text: &mut String) {
        self.input_focused(text, false);
    }

    pub fn input_focused(&mut self, text: &mut String, focus: bool) {
        let value = text.clone();
        let column = self.layout.visual(self.column);
        let response = self.widget_value(value, |ui, cell| {
            ui.add(egui::TextEdit::singleline(text).desired_width(ui.available_width()))
                .labelled_by(cell.id)
        });
        if focus {
            response.request_focus();
            response.scroll_to_me(None);
        }
        self.track_control(&response, column, true);
    }

    pub fn control(
        &mut self,
        value: impl AsRef<str>,
        render: impl FnOnce(&mut Ui, &Response) -> Response,
    ) {
        let column = self.layout.visual(self.column);
        let response = self.widget_value(value, render);
        self.track_control(&response, column, false);
    }

    fn track_control(&mut self, response: &Response, column: usize, editing_text: bool) {
        if !response.has_focus() {
            return;
        }
        let focus = (self.key, column);
        if let Some(selection) = &mut self.selection
            && selection.focus == focus
        {
            selection.editor = Some((response.id, editing_text));
        } else if response.gained_focus() {
            *self.selection = Some(Selection {
                row: self.key,
                column,
                anchor: None,
                focus,
                editor: Some((response.id, editing_text)),
            });
        }
    }

    fn capture(&mut self, value: &str) {
        if let Some((cells, first_column)) = &mut self.copied
            && let Some(column) = self.layout.visual(self.column).checked_sub(*first_column)
            && let Some(cell) = cells.get_mut(column)
        {
            cell.push_str(value);
        }
    }

    fn cell<R>(&mut self, render: impl FnOnce(&mut Ui, Rect, Response, bool, &str) -> R) -> R {
        let field = self.column;
        let column = self.layout.visual(field);
        self.column += 1;
        let id = self.table.with((self.key, column));
        let selected = self.selection.is_some_and(|cell| cell.row == self.key);
        let active = selected && self.selection.is_some_and(|cell| cell.column == column);
        let (rect, mut ui) = grid_slot_at(
            self.ui,
            id,
            self.columns[column],
            self.stripe,
            column == 0 && self.gutter == 0.0,
            selected,
            self.layout.offset(field),
        );
        if self.insertable && ui.rect_contains_pointer(rect) {
            self.insert.cell(rect, self.index);
        }
        let response = cell_response(&ui, rect, id, Sense::click_and_drag());
        if response.drag_started_by(egui::PointerButton::Primary) {
            *self.drag = Some((self.index, column));
            response.request_focus();
        }
        if active && self.reveal {
            ui.scroll_to_rect(rect, None);
        }
        lock_arrows(&response);
        let result = render(
            &mut ui,
            rect,
            response.clone(),
            active,
            &self.headings[field],
        );
        // Embedded widgets can handle the click themselves. Select their cell without taking focus.
        let widget_clicked = response.contains_pointer()
            && ui.input(|input| input.pointer.button_clicked(egui::PointerButton::Primary));
        if self.drag.is_none()
            && (response.clicked()
                || widget_clicked
                || (response.gained_focus()
                    && !self
                        .selection
                        .is_some_and(|s| s.focus == (self.key, column))))
        {
            let anchor = ui
                .input(|input| input.modifiers.shift)
                .then(|| {
                    self.selection
                        .map(|cell| cell.anchor.unwrap_or((cell.row, cell.column)))
                })
                .flatten();
            *self.selection = Some(Selection {
                row: self.key,
                column,
                anchor,
                focus: (self.key, column),
                editor: None,
            });
            if response.clicked() {
                response.request_focus();
            }
            ui.ctx().request_repaint();
        }
        result
    }
}

fn lock_arrows(response: &Response) {
    if response.has_focus() {
        response.ctx.memory_mut(|memory| {
            memory.set_focus_lock_filter(
                response.id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    ..Default::default()
                },
            )
        });
    }
}

pub(crate) fn select_cell(ui: &Ui, table: impl Hash, key: impl Hash, column: usize) {
    let id = ui.make_persistent_id(table);
    let row = Id::new(key);
    ui.memory_mut(|memory| memory.request_focus(id.with((row, column))));
    ui.ctx().data_mut(|data| {
        data.insert_temp(
            id,
            Selection {
                row,
                column,
                anchor: None,
                focus: (row, column),
                editor: None,
            },
        )
    });
}

pub(crate) fn reveal_row(ui: &Ui, table: impl Hash, row: usize) {
    let id = ui.make_persistent_id(table).with("reveal-row");
    ui.ctx().data_mut(|data| data.insert_temp(id, row));
}

/// A scrollable data table with stable row keys and cell selection. The row renderer can
/// mix text cells and native controls without tying the table to a particular record type.
pub(crate) fn show<R, K: Hash>(
    ui: &mut Ui,
    id: impl Hash,
    columns: &[(impl AsRef<str>, f32)],
    rows: &[R],
    key: impl Fn(&R) -> K,
    max_height: f32,
    render: impl FnMut(&mut Row<'_>, &R),
) -> Option<Result<GridPaste, String>> {
    show_grid(
        ui,
        id,
        columns,
        rows,
        key,
        TableLayout {
            max_height,
            ..Default::default()
        },
        render,
    )
    .paste
}

#[derive(Default)]
pub(crate) struct TableLayout<'a> {
    pub max_height: f32,
    pub gutter: f32,
    pub fill_height: bool,
    pub header_menu: Option<&'a mut dyn FnMut(&Response)>,
}

pub(crate) struct GridOutput {
    pub insert: Option<usize>,
    pub column_move: Option<columns::Move>,
    pub paste: Option<Result<GridPaste, String>>,
    pub selection: Option<(GridRange, Position)>,
}

pub(crate) fn show_grid<R, K: Hash>(
    ui: &mut Ui,
    id: impl Hash,
    columns: &[(impl AsRef<str>, f32)],
    rows: &[R],
    key: impl Fn(&R) -> K,
    layout: TableLayout<'_>,
    mut render: impl FnMut(&mut Row<'_>, &R),
) -> GridOutput {
    let TableLayout {
        max_height,
        gutter,
        fill_height,
        header_menu,
    } = layout;
    let table_key = Id::new(&id);
    let id = ui.make_persistent_id(id);
    let mut insert = InsertButton::new(ui);
    let mut column_move = None;
    // Procurement supplies its own already-ordered fields and preset store.
    let field_keys: Vec<_> = (0..columns.len()).map(Id::new).collect();
    let order = if header_menu.is_some() {
        (0..columns.len()).collect()
    } else {
        columns::order(ui.ctx(), table_key, &field_keys)
    };
    let layout = columns::Layout::new(order, &columns.iter().map(|c| c.1).collect::<Vec<_>>());
    let mut widths: Vec<_> = layout.order.iter().map(|&i| columns[i].1).collect();
    let headings: Vec<_> = columns
        .iter()
        .map(|(heading, _)| heading.as_ref().to_owned())
        .collect();
    let keys: Vec<_> = rows.iter().map(|row| Id::new(key(row))).collect();
    let index_of = |key| keys.iter().position(|&id| id == key);
    let mut selection: Option<Selection> = ui.ctx().data(|data| data.get_temp(id));
    selection =
        selection.filter(|cell| cell.column < columns.len() && index_of(cell.row).is_some());
    let drag_id = id.with("cell-drag");
    let mut drag: Option<Position> = ui.ctx().data_mut(|d| d.remove_temp(drag_id));
    let mut reveal = None;
    let mut paste = None;
    let mut copy = false;
    if let Some(cell) = &mut selection
        && let Some(index) = index_of(cell.row)
        && !egui::Popup::is_any_open(ui.ctx())
    {
        let range = GridRange::new(
            cell.anchor
                .and_then(|(row, column)| index_of(row).map(|row| (row, column))),
            (index, cell.column),
        );
        let focused_control = cell
            .editor
            .filter(|(editor, _)| ui.memory(|memory| memory.has_focus(*editor)));
        let key = if ui.memory(|memory| memory.has_focus(id.with(cell.focus)))
            || focused_control.is_some_and(|(_, editing_text)| !editing_text)
        {
            table_keys::read(ui.ctx(), false, false)
        } else if focused_control.is_some() {
            table_keys::take_grid_paste(ui.ctx()).map(TableKey::Paste)
        } else {
            None
        };
        match key {
            Some(TableKey::Move {
                row,
                column,
                extend,
            }) => {
                let next = index
                    .saturating_add_signed(row as isize)
                    .min(rows.len() - 1);
                cell.anchor = extend.then_some(cell.anchor.unwrap_or((cell.row, cell.column)));
                cell.row = keys[next];
                cell.column = cell
                    .column
                    .saturating_add_signed(column as isize)
                    .min(columns.len() - 1);
                reveal = Some(next);
            }
            Some(TableKey::Copy) => copy = true,
            Some(TableKey::Paste(text)) => paste = Some(GridPaste::parse(range.first, &text)),
            _ => {}
        }
    }
    let resolve = |cell: Selection| {
        let cursor = (index_of(cell.row)?, cell.column);
        let anchor = cell.anchor.and_then(|(key, column)| {
            Some((index_of(key)?, column.min(columns.len().checked_sub(1)?)))
        });
        Some((GridRange::new(anchor, cursor), cursor))
    };
    let copy_range = selection
        .and_then(resolve)
        .map(|pair| pair.0)
        .filter(|_| copy);
    let mut copied = copy_range.map(|range| {
        vec![
            vec![String::new(); range.last.1 - range.first.1 + 1];
            range.last.0 - range.first.0 + 1
        ]
    });
    // Inline editors and drag handles own pointer gestures on editable grids.
    let source = egui::scroll_area::ScrollSource {
        drag: false,
        ..Default::default()
    };
    let sheet = egui::ScrollArea::horizontal()
        .auto_shrink([!fill_height, !fill_height])
        .scroll_source(source)
        .id_salt(id)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            if let Some(menu) = header_menu {
                let (resized, response, moved) = resizing_header(
                    ui,
                    id.with("columns"),
                    columns
                        .iter()
                        .map(|(title, width)| (Id::new(title.as_ref()), title.as_ref(), *width)),
                    None,
                    gutter,
                );
                widths = resized.into_iter().map(|(_, width)| width).collect();
                column_move = moved;
                menu(&response);
            } else {
                let height = if fill_height {
                    SHEET_HEADER
                } else {
                    ROW_HEIGHT
                };
                let origin = ui.next_widget_position();
                let header =
                    Rect::from_x_y_ranges(ui.clip_rect().x_range(), origin.y..=origin.y + height);
                let response = ui.interact(header, id.with("header-drag"), Sense::click_and_drag());
                let ordered: Vec<_> = layout
                    .order
                    .iter()
                    .map(|&i| (headings[i].as_str(), columns[i].1))
                    .collect();
                draw_header(ui, &ordered, None, &[], gutter, height);
                if let Some(change) = columns::drag(
                    ui,
                    &response,
                    origin.x + gutter,
                    widths.iter().copied(),
                    |d| ui.scroll_with_delta(vec2(-d, 0.0)),
                ) {
                    columns::save(ui, table_key, &field_keys, &layout.order, change);
                    selection = None;
                }
            }
            let mut scroll = egui::ScrollArea::vertical()
                .scroll_source(source)
                .auto_shrink([true, !fill_height])
                .id_salt(id.with("rows"))
                .max_height(max_height);
            let requested: Option<usize> = ui
                .ctx()
                .data_mut(|data| data.remove_temp(id.with("reveal-row")));
            if let Some(row) = reveal.or(requested) {
                if let Some(cursor) = selection.filter(|cursor| keys.get(row) == Some(&cursor.row))
                {
                    let left = ui.next_widget_position().x
                        + gutter
                        + widths[..cursor.column].iter().sum::<f32>();
                    let top = ui.next_widget_position().y;
                    ui.scroll_to_rect(
                        Rect::from_min_size(
                            pos2(left, top),
                            vec2(widths[cursor.column], ROW_HEIGHT),
                        ),
                        None,
                    );
                }
                let offset = egui::scroll_area::State::load(
                    ui.ctx(),
                    ui.make_persistent_id(Id::new(id.with("rows"))),
                )
                .map_or(0.0, |state| state.offset.y);
                let top = row as f32 * ROW_HEIGHT;
                let height = ui.available_height().min(max_height);
                if top < offset {
                    scroll = scroll.vertical_scroll_offset(top);
                } else if top + ROW_HEIGHT > offset + height {
                    scroll = scroll.vertical_scroll_offset(top + ROW_HEIGHT - height);
                }
            }
            let body = scroll.show_rows(ui, ROW_HEIGHT, rows.len(), |ui, visible| {
                // Keep keyboard focus when the cell that received the click scrolls out of view.
                if let Some(cell) = selection
                    && ui.memory(|memory| memory.has_focus(id.with(cell.focus)))
                    && index_of(cell.focus.0).is_none_or(|index| !visible.contains(&index))
                {
                    let response = ui.interact(
                        Rect::from_min_size(ui.clip_rect().min, vec2(0.0, 0.0)),
                        id.with(cell.focus),
                        Sense::focusable_noninteractive(),
                    );
                    lock_arrows(&response);
                }
                let mut draw = |ui: &mut Ui, index: usize| {
                    let table_id = if ui.is_visible() {
                        id
                    } else {
                        id.with("clipboard")
                    };
                    let captured = copy_range.and_then(|range| {
                        copied
                            .as_mut()?
                            .get_mut(index.checked_sub(range.first.0)?)
                            .map(|cells| (cells.as_mut_slice(), range.first.1))
                    });
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        render(
                            &mut Row {
                                insert: &mut insert,
                                insertable: false,
                                ui,
                                table: table_id,
                                columns: &widths,
                                layout: &layout,
                                headings: &headings,
                                gutter,
                                index,
                                stripe: Some(index),
                                key: keys[index],
                                column: 0,
                                selection: &mut selection,
                                drag: &mut drag,
                                reveal: reveal == Some(index),
                                copied: captured,
                            },
                            &rows[index],
                        );
                    });
                };
                for index in visible.clone() {
                    draw(ui, index);
                }
                // A range can include virtual rows the user skipped while scrolling.
                // Read those rows through the same renderer without drawing or interacting.
                if let Some(range) = copy_range {
                    let mut hidden =
                        ui.new_child(egui::UiBuilder::new().id_salt("clipboard").invisible());
                    for index in
                        (range.first.0..=range.last.0).filter(|index| !visible.contains(index))
                    {
                        draw(&mut hidden, index);
                    }
                }
                if drag.is_some() {
                    scroll_selection(ui);
                }
            });
            if fill_height {
                let viewport = body.inner_rect;
                let y = viewport.top() + rows.len() as f32 * ROW_HEIGHT - body.state.offset.y;
                sheet_tail(ui, viewport, y, gutter, widths.iter().copied());
            }
            let cells = SheetCells::new(body.inner_rect, body.state.offset.y, gutter, &widths);
            if let Some((start, col)) = drag
                && start < keys.len()
                && col < widths.len()
                && let Some((end, column)) = cells.drag_target(ui, rows.len())
            {
                let focus = (keys[start], col);
                selection = Some(Selection {
                    row: keys[end],
                    column,
                    anchor: Some(focus),
                    focus,
                    editor: None,
                });
                ui.ctx().request_repaint();
            }
            if let Some((range, _)) = selection.and_then(resolve) {
                cells.paint(ui, range);
            }
        });
    if let Some(anchor) = drag
        && ui.input(|i| i.pointer.primary_down())
    {
        ui.ctx().data_mut(|d| d.insert_temp(drag_id, anchor));
    }
    if fill_height {
        sheet_border(ui, sheet.inner_rect);
    }
    ui.ctx().data_mut(|data| {
        if let Some(selection) = selection {
            data.insert_temp(id, selection);
        } else {
            data.remove::<Selection>(id);
        }
    });
    if let Some(copied) = copied {
        table_keys::copy(ui.ctx(), &copied);
    }
    if let Some(Ok(paste)) = &mut paste {
        paste.map_columns(&layout.order);
    }
    GridOutput {
        insert: insert.show(ui, id),
        column_move,
        paste,
        selection: selection.and_then(resolve),
    }
}

/// Apply a paste to a dialog draft. Keep validation feedback alongside the table.
pub(crate) fn apply_paste(
    ui: &mut Ui,
    id: impl Hash,
    paste: Option<Result<GridPaste, String>>,
    apply: impl FnOnce(GridPaste) -> Result<(), String>,
) {
    let id = ui.make_persistent_id(id).with("paste-error");
    if let Some(paste) = paste {
        ui.ctx().data_mut(|data| data.remove::<String>(id));
        if let Err(error) = paste.and_then(apply) {
            ui.ctx().data_mut(|data| data.insert_temp(id, error));
        }
    }
    if let Some(error) = ui.ctx().data(|data| data.get_temp::<String>(id)) {
        ui.colored_label(ui.visuals().error_fg_color, error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{CentralPanel, Context, Event, Key, Modifiers, PointerButton, RawInput};

    #[test]
    fn copy_includes_rows_outside_the_viewport_and_escapes_excel_values() {
        use egui::OutputCommand;

        let ctx = Context::default();
        let rows: Vec<_> = (0..16).collect();
        let column_data = |row| {
            [
                format!("Part {row}"),
                format!("Quote \"{row}\"\twith newline\n"),
            ]
        };
        let render = |events, select| {
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 250.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        if select {
                            let id = ui.make_persistent_id("copy-table");
                            let focus = (Id::new(0), 0);
                            ctx.memory_mut(|memory| memory.request_focus(id.with(focus)));
                            ctx.data_mut(|data| {
                                data.insert_temp(
                                    id,
                                    Selection {
                                        row: Id::new(15),
                                        column: 1,
                                        anchor: Some(focus),
                                        focus,
                                        editor: None,
                                    },
                                )
                            });
                        }
                        show(
                            ui,
                            "copy-table",
                            &[("Part", 130.0), ("Notes", 150.0)],
                            &rows,
                            |&row| row,
                            ROW_HEIGHT * 2.0,
                            |cells, &row| {
                                for value in column_data(row) {
                                    cells.text(value);
                                }
                            },
                        );
                    });
                },
            )
        };
        render(vec![], false);
        let output = render(vec![Event::Copy], true);
        let expected: Vec<_> = rows
            .into_iter()
            .map(|row| column_data(row).to_vec())
            .collect();
        assert!(output.platform_output.commands.iter().any(|command| matches!(command,
            OutputCommand::CopyText(text) if table_keys::clipboard(text).as_ref() == Ok(&expected)
        )));
    }

    #[test]
    fn excel_block_paste_targets_the_grid_even_when_a_cell_text_editor_has_focus() {
        let ctx = Context::default();
        let mut inputs = ["first", "second", "third", "fourth"].map(String::from);
        let mut paste = None;
        let mut render = |events| {
            ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 250.0))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        paste = show(
                            ui,
                            "editable-table",
                            &[("From", 130.0), ("To", 130.0)],
                            &[0, 1],
                            |&row| row,
                            120.0,
                            |cells, &row| {
                                cells.input(&mut inputs[2 * row]);
                                cells.input(&mut inputs[2 * row + 1]);
                            },
                        );
                    });
                },
            )
        };
        render(vec![]);
        let output = render(vec![]);
        let cursor = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == "first" => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("the first input is visible");
        let click = |pressed| Event::PointerButton {
            pos: cursor,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        render(vec![Event::PointerMoved(cursor), click(true)]);
        render(vec![click(false)]);
        render(vec![Event::Paste("A\tB\r\nC\tD\r\n".into())]);
        let paste = paste.expect("the table received the block").unwrap();
        assert_eq!(paste.start, (0, 0));
        assert_eq!(paste.rows, [["A", "B"], ["C", "D"]]);
        assert_eq!(
            inputs[0], "first",
            "a block is handled by the table draft, not inserted as text"
        );
    }

    #[test]
    fn cell_selection_tracks_row_keys_and_moves_beyond_the_visible_rows() {
        let ctx = Context::default();
        let mut table_id = Id::NULL;
        let mut first_cell = Rect::NOTHING;
        let mut render = |rows: &[usize], events, modifiers| {
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 250.0))),
                    events,
                    modifiers,
                    ..Default::default()
                },
                |ctx| {
                    CentralPanel::default().show(ctx, |ui| {
                        table_id = ui.make_persistent_id("test-table");
                        show(
                            ui,
                            "test-table",
                            &[("Task", 140.0), ("Cost", 90.0)],
                            rows,
                            |&row| row,
                            2.0 * ROW_HEIGHT,
                            |cells, &row| {
                                let response = cells.text(format!("Task {row}"));
                                if row == 0 {
                                    first_cell = response.rect;
                                }
                                cells.text("$10");
                            },
                        );
                    });
                },
            );
            (table_id, first_cell)
        };
        let rows: Vec<_> = (0..12).collect();
        let (id, _) = render(&rows, vec![], Modifiers::NONE);
        let (_, cell) = render(&rows, vec![], Modifiers::NONE);
        let pos = cell.center();
        let click = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        render(
            &rows,
            vec![Event::PointerMoved(pos), click(true)],
            Modifiers::NONE,
        );
        render(&rows, vec![click(false)], Modifiers::NONE);
        render(&rows, vec![], Modifiers::NONE);
        let selected = || ctx.data(|data| data.get_temp::<Selection>(id).unwrap());
        assert_eq!(selected().row, Id::new(0_usize));
        let key = |key, modifiers| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        render(
            &rows,
            vec![key(Key::ArrowRight, Modifiers::SHIFT)],
            Modifiers::SHIFT,
        );
        assert_eq!(selected().column, 1);
        assert_eq!(selected().anchor, Some((Id::new(0_usize), 0)));
        for _ in 0..5 {
            render(
                &rows,
                vec![key(Key::ArrowDown, Modifiers::NONE)],
                Modifiers::NONE,
            );
        }
        assert_eq!(selected().row, Id::new(5_usize));
        let reversed: Vec<_> = rows.into_iter().rev().collect();
        render(&reversed, vec![], Modifiers::NONE);
        assert_eq!(selected().row, Id::new(5_usize));
    }
}
