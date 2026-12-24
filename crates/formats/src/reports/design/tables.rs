use super::{
    BoxRect, Drawing, INK, LINE, MUTED, Mark, ReportData, ReportTextFace, Rgb, SHADE, TextRotation,
    WHITE, rows::Row,
};
use jacaplan_core::report::{
    ProjectReportColumn, ProjectReportTable, ReportBlock, ReportContent, ReportField,
    ReportTableBorder, ReportTableBorders, ReportTableCellStyle, ReportTableCellTarget,
    ReportTableFormat, ReportTableHeader, ReportTableRowKey, ReportTextAlign, ReportTextStyle,
};

#[derive(Clone)]
pub struct TableCellRegion {
    pub row: ReportTableRowKey,
    pub field: Option<ReportField>,
    pub bounds: BoxRect,
}

#[derive(Clone, Copy)]
struct Column {
    field: ReportField,
    x: f32,
    width: f32,
    align: ReportTextAlign,
    style: ReportTableCellStyle,
}

#[derive(Clone, Copy)]
enum RowKind {
    Heading,
    Group,
    Data { banded: bool },
}

struct TableRow {
    key: ReportTableRowKey,
    kind: RowKind,
    cells: Vec<TableCell>,
    top: f32,
    height: f32,
}

struct TableCell {
    field: Option<ReportField>,
    text: String,
    x: f32,
    width: f32,
    font: f32,
    align: ReportTextAlign,
    style: ReportTableCellStyle,
    border_layers: [ReportTableBorders; 3],
}

impl TableCell {
    fn new(
        column: Column,
        row: &ReportTableRowKey,
        text: String,
        font: f32,
        row_style: ReportTableCellStyle,
        format: &ReportTableFormat,
    ) -> Self {
        let exact = format.cell_style(&ReportTableCellTarget::Cell {
            row: row.clone(),
            field: column.field,
        });
        let style = exact.over(row_style.over(column.style));
        Self {
            field: Some(column.field),
            text,
            x: column.x,
            width: column.width,
            font: style.text_size.map_or(font, f32::from),
            align: style.alignment.unwrap_or(column.align),
            style,
            border_layers: [column.style.borders, row_style.borders, exact.borders],
        }
    }

    fn border(
        &self,
        edge: impl Fn(ReportTableBorders) -> ReportTableBorder,
    ) -> Option<(usize, ReportTableBorder)> {
        self.border_layers
            .iter()
            .copied()
            .enumerate()
            .rev()
            .find_map(|(rank, sides)| {
                let border = edge(sides);
                (border != ReportTableBorder::Inherit).then_some((rank, border))
            })
    }

    fn draw_text(&self, out: &mut Drawing, top: f32, color: Rgb) {
        let padding = (self.width * 0.5).min(3.0);
        let available = self.width - 2.0 * padding;
        if available <= 0.0 {
            return;
        }
        let face = ReportTextFace::from_style(ReportTextStyle {
            bold: self.style.bold.unwrap_or(false),
            italic: self.style.italic.unwrap_or(false),
            ..Default::default()
        });
        let text_width = self.text.chars().map(|ch| face.glyph(ch).1).sum::<f32>() * self.font;
        let space = (available - text_width - 0.3).max(0.0);
        let offset = match self.align {
            ReportTextAlign::Left => 0.0,
            ReportTextAlign::Center => space * 0.5,
            ReportTextAlign::Right => space,
        };
        let ink = self.style.text_color.unwrap_or_else(|| {
            self.style.fill.map_or(color, |[r, g, b]| {
                if 299 * u32::from(r) + 587 * u32::from(g) + 114 * u32::from(b) > 130_000 {
                    INK
                } else {
                    WHITE
                }
            })
        });
        out.0.push(Mark::Text {
            x: self.x + padding + offset,
            top,
            width: available - offset,
            size: self.font,
            color: ink,
            face,
            rotation: TextRotation::None,
            text: self.text.clone(),
        });
    }
}

impl TableRow {
    fn bottom(&self) -> f32 {
        self.top + self.height
    }

    fn cell_at(&self, column: usize) -> &TableCell {
        if matches!(self.kind, RowKind::Group) {
            &self.cells[0]
        } else {
            &self.cells[column]
        }
    }
}

impl ReportData<'_> {
    pub(super) fn project_table(
        &self,
        out: &mut Drawing,
        body: BoxRect,
        color: Rgb,
        block: &ReportBlock,
        table: &ProjectReportTable,
    ) {
        if table.columns.is_empty() || body.width <= 0.0 || body.height < 24.0 {
            return;
        }
        let weights = |column: ProjectReportColumn| match column {
            ProjectReportColumn::Title => 2.1,
            ProjectReportColumn::Owner | ProjectReportColumn::LinkedTasks => 1.4,
            _ => 1.0,
        };
        let total: f32 = table.columns.iter().copied().map(weights).sum();
        let width = |column| weights(column) * body.width / total;
        let font = f32::from(block.appearance.table.font_size.unwrap_or(9));
        let row_height = (font + 2.0) * 2.0 + 4.0;
        let header_height = font + 8.0;
        out.fill(body.x, body.y, body.width, header_height, SHADE);
        let mut x = body.x;
        for &column in &table.columns {
            out.text(
                x + 3.0,
                body.y + 3.0,
                (width(column) - 6.0).max(0.0),
                font,
                color,
                column.label(),
            );
            x += width(column);
        }
        let rows = table.rows(self.plan, self.schedule);
        let skip = table.skip as usize;
        let available = (body.height - header_height - 12.0).max(0.0) / row_height;
        let mut y = body.y + header_height;
        let mut shown = 0;
        for (index, row) in rows.iter().enumerate().skip(skip).take(available as usize) {
            if block.appearance.table.banded_rows && index.is_multiple_of(2) {
                out.fill(body.x, y, body.width, row_height, SHADE);
            }
            x = body.x;
            for &column in &table.columns {
                let text_width = (width(column) - 6.0).max(0.0);
                for (line, text) in super::wrap_report_text(&row.text(column), text_width, font, 2)
                    .into_iter()
                    .enumerate()
                {
                    out.text(
                        x + 3.0,
                        y + 3.0 + line as f32 * (font + 2.0),
                        text_width,
                        font,
                        INK,
                        text,
                    );
                }
                x += width(column);
            }
            y += row_height;
            shown += 1;
        }
        let summary = if rows.is_empty() {
            "No matching rows".into()
        } else if shown == 0 {
            format!("0 rows shown · {} available", rows.len())
        } else {
            format!("Rows {}–{} of {}", skip + 1, skip + shown, rows.len())
        };
        let status = table
            .as_of
            .map_or(summary.clone(), |date| format!("{summary} · As of {date}"));
        out.text(body.x + 3.0, y + 1.0, body.width - 6.0, 8.0, MUTED, status);
    }

    pub(super) fn table(&self, out: &mut Drawing, body: BoxRect, color: Rgb, block: &ReportBlock) {
        let ReportContent::Table {
            source,
            fields,
            skip,
            query,
        } = &block.content
        else {
            unreachable!("Only table sections use the report table renderer");
        };
        if fields.is_empty() || body.width <= 0.0 || body.height <= 0.0 {
            return;
        }
        let format = &block.appearance.table;
        let skip = *skip as usize;
        let base_width: f32 = fields.iter().copied().map(base_column_width).sum();
        let font = format.font_size.map_or_else(
            || (10.0 * body.width / base_width).clamp(7.0, 10.0),
            f32::from,
        );
        let weights =
            |field| base_column_width(field) * f32::from(format.column_width(field)) / 100.0;
        let total: f32 = fields.iter().copied().map(weights).sum();
        let mut x = body.x;
        let columns: Vec<_> = fields
            .iter()
            .map(|&field| {
                let width = body.width * weights(field) / total;
                let column = Column {
                    field,
                    x,
                    width,
                    align: if format.align_numbers
                        && (field.unit().is_some() || field == ReportField::Id)
                    {
                        ReportTextAlign::Right
                    } else {
                        ReportTextAlign::Left
                    },
                    style: format.cell_style(&ReportTableCellTarget::Column(field)),
                };
                x += width;
                column
            })
            .collect();

        let mut rows = Vec::new();
        let mut y = body.y;
        if format.header != ReportTableHeader::Hidden {
            let key = ReportTableRowKey::Heading;
            let style = format.cell_style(&ReportTableCellTarget::Row(key.clone()));
            let cells: Vec<_> = columns
                .iter()
                .map(|&column| {
                    TableCell::new(
                        column,
                        &key,
                        column.field.name(self.plan).into(),
                        font,
                        style,
                        format,
                    )
                })
                .collect();
            let height = (largest_font(&cells, font.max(10.0)) + 9.0).min(body.height);
            rows.push(TableRow {
                key,
                kind: RowKind::Heading,
                cells,
                top: y,
                height,
            });
            y += height;
        }

        let group_font = format.font_size.map_or(10.0, f32::from);
        let body_font = if query.group.is_some() {
            font.max(group_font)
        } else {
            font
        };
        let base_height = f32::from(format.row_height).max(body_font + 6.0);
        let limit = body.y + body.height - 14.0;
        let records = self.rows(*source, query);
        let count = records.len();
        let mut shown = 0;
        let mut previous_group = None;
        for &record in records.iter().skip(skip) {
            if y + base_height > limit {
                break;
            }
            let group = query.group.map(|field| ReportTableRowKey::Group {
                field,
                label: self.cell(record, field, query.baseline).text(),
            });
            let group_row = group
                .as_ref()
                .filter(|&key| previous_group.as_ref() != Some(key))
                .map(|key| table_group(key.clone(), format, body, y, group_font, base_height));
            let top = group_row.as_ref().map_or(y, TableRow::bottom);
            let key = match record {
                Row::Task(index, _) => ReportTableRowKey::Task(self.plan.tasks[index].id),
                Row::Resource(resource) => ReportTableRowKey::Resource(resource.id),
            };
            let style = format.cell_style(&ReportTableCellTarget::Row(key.clone()));
            let cells: Vec<_> = columns
                .iter()
                .map(|&column| {
                    let value = self.cell(record, column.field, query.baseline).text();
                    TableCell::new(column, &key, value, font, style, format)
                })
                .collect();
            let height = base_height.max(largest_font(&cells, font) + 6.0);
            if top + height > limit {
                break;
            }
            if let Some(group_row) = group_row {
                rows.push(group_row);
                previous_group = group;
            }
            rows.push(TableRow {
                key,
                top,
                height,
                cells,
                kind: RowKind::Data {
                    banded: format.banded_rows && !(skip + shown).is_multiple_of(2),
                },
            });
            y = top + height;
            shown += 1;
        }

        paint_table(out, &rows, &columns, body, format, color);
        let message = if count == 0 {
            Some("No matching rows".into())
        } else if shown == 0 {
            Some(format!("0 rows shown · {count} available"))
        } else if skip > 0 || shown < count {
            Some(format!("Rows {}–{} of {count}", skip + 1, skip + shown))
        } else {
            None
        };
        if let Some(message) = message {
            out.text(body.x + 4.0, y + 1.0, body.width - 8.0, 9.0, MUTED, message);
        }
    }
}

fn largest_font(cells: &[TableCell], base: f32) -> f32 {
    cells.iter().map(|cell| cell.font).fold(base, f32::max)
}

fn table_group(
    key: ReportTableRowKey,
    format: &ReportTableFormat,
    body: BoxRect,
    top: f32,
    font: f32,
    base_height: f32,
) -> TableRow {
    let ReportTableRowKey::Group { label, .. } = &key else {
        unreachable!()
    };
    let style = format.cell_style(&ReportTableCellTarget::Row(key.clone()));
    let font = style.text_size.map_or(font, f32::from);
    let cell = TableCell {
        field: None,
        text: if label.is_empty() {
            "Unspecified".into()
        } else {
            label.clone()
        },
        x: body.x,
        width: body.width,
        font,
        align: style.alignment.unwrap_or(ReportTextAlign::Left),
        style,
        border_layers: [Default::default(), style.borders, Default::default()],
    };
    TableRow {
        key,
        top,
        height: base_height.max(font + 6.0),
        cells: vec![cell],
        kind: RowKind::Group,
    }
}

fn paint_table(
    out: &mut Drawing,
    rows: &[TableRow],
    columns: &[Column],
    body: BoxRect,
    format: &ReportTableFormat,
    color: Rgb,
) {
    let column_band = color.map(|channel| ((u16::from(channel) + 11 * 255) / 12) as u8);
    let combined_band = color.map(|channel| ((u16::from(channel) + 7 * 255) / 8) as u8);
    for row in rows {
        match row.kind {
            RowKind::Heading if format.header == ReportTableHeader::Shaded => {
                out.fill(body.x, row.top, body.width, row.height, SHADE);
            }
            RowKind::Heading if format.header == ReportTableHeader::Accent => {
                out.fill(body.x, row.top, body.width, row.height, color);
            }
            RowKind::Group => out.fill(body.x, row.top, body.width, row.height - 1.0, SHADE),
            RowKind::Data { banded } => {
                if banded {
                    out.fill(body.x, row.top, body.width, row.height, SHADE);
                }
                if format.banded_columns {
                    let fill = if banded { combined_band } else { column_band };
                    for cell in row.cells.iter().skip(1).step_by(2) {
                        out.fill(cell.x, row.top, cell.width, row.height, fill);
                    }
                }
            }
            _ => {}
        }
        for cell in &row.cells {
            if let Some(fill) = cell.style.fill {
                out.fill(cell.x, row.top, cell.width, row.height, fill);
            }
            out.3.push(TableCellRegion {
                row: row.key.clone(),
                field: cell.field,
                bounds: BoxRect {
                    x: cell.x,
                    y: row.top,
                    width: cell.width,
                    height: row.height,
                },
            });
        }
    }

    paint_borders(out, rows, columns, body, format);
    for row in rows {
        for cell in &row.cells {
            let (top, ink) = match row.kind {
                RowKind::Heading => (
                    row.top + 3.0,
                    if format.header == ReportTableHeader::Accent {
                        WHITE
                    } else {
                        INK
                    },
                ),
                _ => (row.top + (row.height - cell.font - 4.0) * 0.5, INK),
            };
            if row.height >= cell.font + 3.0 {
                cell.draw_text(out, top, ink);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum BorderPaint {
    Fill,
    Stroke(f32, Rgb),
    None,
}

impl BorderPaint {
    fn resolve(
        preferred: Option<(usize, ReportTableBorder)>,
        alternate: Option<(usize, ReportTableBorder)>,
        fallback: Self,
    ) -> Self {
        // Specificity wins first. On ties the edge belongs to the cell below or to the right.
        let border = match (preferred, alternate) {
            (Some((rank, border)), other) if other.is_none_or(|(other, _)| rank >= other) => border,
            (_, Some((_, border))) => border,
            _ => return fallback,
        };
        match border {
            ReportTableBorder::Inherit => fallback,
            ReportTableBorder::Hidden => Self::None,
            ReportTableBorder::Line(line) => {
                Self::Stroke(f32::from(line.weight) / 10.0, line.color)
            }
        }
    }

    fn draw(self, out: &mut Drawing, from: [f32; 2], to: [f32; 2]) {
        match self {
            Self::Fill => out.fill(from[0], from[1] - 1.0, to[0] - from[0], 1.0, LINE),
            Self::Stroke(width, color) => out.line(from, to, width, color),
            Self::None => {}
        }
    }
}

fn paint_borders(
    out: &mut Drawing,
    rows: &[TableRow],
    columns: &[Column],
    body: BoxRect,
    format: &ReportTableFormat,
) {
    if rows.is_empty() {
        return;
    }
    let right = body.x + body.width;
    let outline = BorderPaint::Stroke(0.5, LINE);
    for row in rows {
        for edge in (1..row.cells.len()).chain([0, row.cells.len()]) {
            let left = edge.checked_sub(1).and_then(|index| row.cells.get(index));
            let right_cell = row.cells.get(edge);
            let fallback = if left.is_none() || right_cell.is_none() {
                if format.outline {
                    outline
                } else {
                    BorderPaint::None
                }
            } else if format.vertical_borders {
                outline
            } else {
                BorderPaint::None
            };
            let paint = BorderPaint::resolve(
                right_cell.and_then(|cell| cell.border(|edges| edges.left)),
                left.and_then(|cell| cell.border(|edges| edges.right)),
                fallback,
            );
            let x = right_cell.map_or(right, |cell| cell.x);
            paint.draw(out, [x, row.top], [x, row.bottom()]);
        }
    }

    for edge in 0..=rows.len() {
        let above = edge.checked_sub(1).and_then(|index| rows.get(index));
        let below = rows.get(edge);
        let y = below.map_or_else(|| rows[rows.len() - 1].bottom(), |row| row.top);
        let fallback = if format.outline && (above.is_none() || below.is_none()) {
            outline
        } else if format.horizontal_borders {
            match above.map(|row| row.kind) {
                Some(RowKind::Data { .. }) => BorderPaint::Fill,
                Some(RowKind::Heading) if format.header == ReportTableHeader::Plain => outline,
                _ => BorderPaint::None,
            }
        } else {
            BorderPaint::None
        };
        let mut start = body.x;
        let mut last_paint = BorderPaint::None;
        for (index, column) in columns.iter().enumerate() {
            let paint = BorderPaint::resolve(
                below.and_then(|row| row.cell_at(index).border(|edges| edges.top)),
                above.and_then(|row| row.cell_at(index).border(|edges| edges.bottom)),
                fallback,
            );
            if paint != last_paint {
                last_paint.draw(out, [start, y], [column.x, y]);
                start = column.x;
                last_paint = paint;
            }
        }
        last_paint.draw(out, [start, y], [right, y]);
    }
}

fn base_column_width(field: ReportField) -> f32 {
    match field {
        ReportField::Name | ReportField::ResourceNames => 112.0,
        ReportField::Start
        | ReportField::Finish
        | ReportField::ActualStart
        | ReportField::ActualFinish
        | ReportField::BaselineStart
        | ReportField::BaselineFinish
        | ReportField::Deadline => 69.0,
        ReportField::BaselineStartAt(_) | ReportField::BaselineFinishAt(_) => 88.0,
        ReportField::Status => 73.0,
        ReportField::Progress => 66.0,
        ReportField::Id => 30.0,
        _ => 70.0,
    }
}
