use eframe::egui::{Context, Event, Key, Modifiers};

pub(super) enum TableKey {
    Move { row: i32, column: i32, extend: bool },
    Edit,
    Type(String),
    Copy,
    Paste(String),
    FillDown,
}

pub(super) type Position = (usize, usize);

#[derive(Clone, Copy)]
pub(super) struct GridRange {
    pub first: Position,
    pub last: Position,
}

impl GridRange {
    pub fn new(anchor: Option<Position>, cursor: Position) -> Self {
        let (row, column) = anchor.unwrap_or(cursor);
        Self {
            first: (row.min(cursor.0), column.min(cursor.1)),
            last: (row.max(cursor.0), column.max(cursor.1)),
        }
    }

    pub fn contains(self, (row, column): Position) -> bool {
        (self.first.0..=self.last.0).contains(&row)
            && (self.first.1..=self.last.1).contains(&column)
    }
}

pub(super) fn read(ctx: &Context, editable: bool, fill_down: bool) -> Option<TableKey> {
    ctx.input_mut(|input| {
        if fill_down && input.consume_key(Modifiers::COMMAND, Key::D) {
            return Some(TableKey::FillDown);
        }
        if let Some(index) = input
            .events
            .iter()
            .position(|event| matches!(event, Event::Copy | Event::Paste(_)))
        {
            return match input.events.remove(index) {
                Event::Copy => Some(TableKey::Copy),
                Event::Paste(text) => Some(TableKey::Paste(text)),
                _ => unreachable!(),
            };
        }
        if let Some(key) = navigation(input) {
            return Some(key);
        }
        if !editable {
            return None;
        }
        if input.consume_key(Modifiers::NONE, Key::F2) {
            return Some(TableKey::Edit);
        }
        typed(input).map(TableKey::Type)
    })
}

pub(super) fn typed_text(ctx: &Context) -> Option<String> {
    ctx.input_mut(typed)
}

fn typed(input: &mut eframe::egui::InputState) -> Option<String> {
    if input.modifiers.command || input.modifiers.ctrl || input.modifiers.alt {
        return None;
    }
    let mut typed = String::new();
    input.events.retain(|event| {
        if let Event::Text(text) = event
            && text.chars().all(|ch| !ch.is_control())
        {
            typed.push_str(text);
            false
        } else {
            true
        }
    });
    (!typed.is_empty()).then_some(typed)
}

pub(super) fn read_step(ctx: &Context) -> Option<(i32, i32)> {
    ctx.input_mut(step)
}

fn step(input: &mut eframe::egui::InputState) -> Option<(i32, i32)> {
    let (index, direction) = input.events.iter().enumerate().find_map(|(index, event)| {
        let Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } = event
        else {
            return None;
        };
        let direction = if modifiers.matches_exact(Modifiers::SHIFT) {
            -1
        } else if modifiers.matches_exact(Modifiers::NONE) {
            1
        } else {
            return None;
        };
        let step = match key {
            Key::Enter => (direction, 0),
            Key::Tab => (0, direction),
            _ => return None,
        };
        Some((index, step))
    })?;
    input.events.remove(index);
    Some(direction)
}

fn navigation(input: &mut eframe::egui::InputState) -> Option<TableKey> {
    if let Some((row, column)) = step(input) {
        return Some(TableKey::Move {
            row,
            column,
            extend: false,
        });
    }
    for (key, row, column) in [
        (Key::ArrowUp, -1, 0),
        (Key::ArrowDown, 1, 0),
        (Key::ArrowLeft, 0, -1),
        (Key::ArrowRight, 0, 1),
    ] {
        let extend = input.consume_key(Modifiers::SHIFT, key);
        if extend || input.consume_key(Modifiers::NONE, key) {
            return Some(TableKey::Move {
                row,
                column,
                extend,
            });
        }
    }
    None
}

pub(super) fn copy(ctx: &Context, rows: &[Vec<String>]) {
    if rows.is_empty() {
        return;
    }
    let text = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|value| {
                    if value.contains(['\t', '\n', '\r', '"']) {
                        format!("\"{}\"", value.replace('"', "\"\""))
                    } else {
                        value.clone()
                    }
                })
                .collect::<Vec<_>>()
                .join("\t")
        })
        .collect::<Vec<_>>()
        .join("\n");
    ctx.copy_text(text);
}

pub(super) fn clipboard(text: &str) -> Result<Vec<Vec<String>>, String> {
    let mut input = text
        .strip_prefix('\u{feff}')
        .unwrap_or(text)
        .chars()
        .peekable();
    let mut rows = Vec::new();
    let mut row = Vec::new();
    loop {
        let mut cell = String::new();
        if input.peek() == Some(&'"') {
            input.next();
            loop {
                match input.next() {
                    Some('"') if input.next_if_eq(&'"').is_some() => cell.push('"'),
                    Some('"') => break,
                    Some(ch) => cell.push(ch),
                    None => return Err("The clipboard contains an unclosed quoted cell.".into()),
                }
            }
        } else {
            while let Some(ch) = input.next_if(|ch| !matches!(ch, '\t' | '\n' | '\r')) {
                cell.push(ch);
            }
        }
        row.push(cell);
        match input.next() {
            Some('\t') => {}
            Some(separator @ ('\r' | '\n')) => {
                if separator == '\r' && input.peek() == Some(&'\n') {
                    // CRLF is one row separator.
                    input.next();
                }
                rows.push(std::mem::take(&mut row));
                if input.peek().is_none() {
                    break;
                }
            }
            None => {
                rows.push(row);
                break;
            }
            _ => return Err("The clipboard contains invalid text after a quoted cell.".into()),
        }
    }
    Ok(rows)
}

pub(super) struct GridPaste {
    columns: Vec<usize>,
    pub start: Position,
    pub rows: Vec<Vec<String>>,
}

impl GridPaste {
    pub fn parse(start: Position, text: &str) -> Result<Self, String> {
        Ok(Self {
            columns: Vec::new(),
            start,
            rows: clipboard(text)?,
        })
    }

    pub fn fill_down(range: GridRange, source: Vec<String>) -> Self {
        Self {
            columns: Vec::new(),
            start: (range.first.0 + 1, range.first.1),
            rows: vec![source; range.last.0 - range.first.0],
        }
    }

    pub fn map_columns(&mut self, order: &[usize]) {
        self.columns = order.to_vec();
    }

    pub fn cells(&self) -> impl Iterator<Item = (Position, &str)> {
        self.rows.iter().enumerate().flat_map(move |(row, cells)| {
            cells.iter().enumerate().map(move |(column, value)| {
                let visual = self.start.1 + column;
                let field = self.columns.get(visual).copied().unwrap_or(visual);
                ((self.start.0 + row, field), value.as_str())
            })
        })
    }
}

pub(super) fn paste_bool(text: &str) -> Result<bool, &'static str> {
    match text.trim().to_ascii_lowercase().as_str() {
        "true" | "yes" | "1" => Ok(true),
        "false" | "no" | "0" | "" => Ok(false),
        _ => Err("Enter Yes or No."),
    }
}

pub(super) fn location((row, column): Position, error: impl std::fmt::Display) -> String {
    format!("Row {}, column {}. {error}", row + 1, column + 1)
}

pub(super) fn take_grid_paste(ctx: &Context) -> Option<String> {
    ctx.input_mut(|input| {
        let index = input.events.iter().position(
            |event| matches!(event, Event::Paste(text) if text.contains(['\t', '\n', '\r'])),
        )?;
        match input.events.remove(index) {
            Event::Paste(text) => Some(text),
            _ => unreachable!(),
        }
    })
}
