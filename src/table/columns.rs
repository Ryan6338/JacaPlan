//! Column positions are visual. Cell editors, widths and persisted layouts use field identities.
use super::*;
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Move {
    pub from: usize,
    pub to: usize,
}

impl Move {
    pub fn apply<T>(self, columns: &mut [T]) {
        if self.from < self.to {
            columns[self.from..=self.to].rotate_left(1);
        } else {
            columns[self.to..=self.from].rotate_right(1);
        }
    }
}

/// Use the header response registered before the resize handles, so a border
/// drag always resizes. Only commit on a primary release inside the table.
pub(crate) fn drag(
    ui: &Ui,
    header: &Response,
    left: f32,
    widths: impl Iterator<Item = f32>,
    mut scroll: impl FnMut(f32),
) -> Option<Move> {
    let primary = egui::PointerButton::Primary;
    let released = header.drag_stopped_by(primary);
    if !released && !header.dragged_by(primary) {
        return None;
    }
    let clip = header.rect.intersect(ui.clip_rect());
    let point = ui.input(|i| i.pointer.interact_pos())?;
    let id = header.id.with("move-column");
    let mut edges = vec![left];
    for width in widths {
        edges.push(edges.last().unwrap() + width);
    }
    if header.drag_started_by(primary) {
        let origin = ui.input(|i| i.pointer.press_origin())?;
        let from = edges
            .windows(2)
            .position(|w| origin.x >= w[0] && origin.x < w[1]);
        ui.data_mut(|d| d.insert_temp(id, from));
    }
    let from = ui.data(|d| d.get_temp::<Option<usize>>(id))??;
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        ui.data_mut(|d| d.remove::<Option<usize>>(id));
        return None;
    }
    if from + 1 >= edges.len() || !clip.is_positive() {
        return None;
    }
    let zone = clip.expand2(vec2(20.0, 32.0));
    if !zone.contains(point) {
        return None;
    }
    let slot = edges
        .windows(2)
        .take_while(|w| point.x > (w[0] + w[1]) * 0.5)
        .count();
    let to = slot - usize::from(slot > from);
    if released {
        return (from != to).then_some(Move { from, to });
    }
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    let painter = ui.painter().with_clip_rect(clip);
    let accent = Palette::ui(ui).accent;
    painter.rect_filled(
        Rect::from_x_y_ranges(edges[from]..=edges[from + 1], clip.y_range()),
        0,
        accent.gamma_multiply(0.20),
    );
    if from != to {
        let x = edges[slot].clamp(clip.left(), clip.right());
        painter.vline(x, clip.y_range(), Stroke::new(3.0_f32, accent));
    }
    let margin = 18.0_f32.min(clip.width() * 0.25);
    let delta = point.x - point.x.clamp(clip.left() + margin, clip.right() - margin);
    if delta != 0.0 {
        scroll(delta.clamp(-18.0, 18.0));
        ui.ctx().request_repaint();
    }
    None
}

#[derive(Clone, Default)]
struct Orders {
    file: Option<PathBuf>,
    saved: BTreeMap<u64, Vec<u64>>,
}

fn key() -> Id {
    Id::new("sheet-column-orders")
}

pub(crate) fn load(ctx: &egui::Context, file: PathBuf) {
    let saved = std::fs::read(&file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    ctx.data_mut(|d| {
        d.insert_temp(
            key(),
            Orders {
                file: Some(file),
                saved,
            },
        )
    });
}

pub(crate) fn order(ctx: &egui::Context, table: Id, keys: &[Id]) -> Vec<usize> {
    let mut order: Vec<_> = (0..keys.len()).collect();
    ctx.data_mut(|d| {
        if let Some(saved) = d
            .get_temp_mut_or_default::<Orders>(key())
            .saved
            .get(&table.value())
        {
            let ranks: BTreeMap<_, _> = saved
                .iter()
                .enumerate()
                .map(|(rank, &id)| (id, rank))
                .collect();
            order.sort_by_key(|&i| ranks.get(&keys[i].value()).copied().unwrap_or(usize::MAX));
        }
    });
    order
}

pub(crate) fn save(ui: &Ui, table: Id, keys: &[Id], order: &[usize], change: Move) {
    let mut ids: Vec<_> = order.iter().map(|&i| keys[i].value()).collect();
    change.apply(&mut ids);
    let snapshot = ui.data_mut(|d| {
        let orders = d.get_temp_mut_or_default::<Orders>(key());
        let saved = orders.saved.entry(table.value()).or_default();
        // Keep fields hidden by this view in their original slots.
        let mut seen = std::collections::BTreeSet::new();
        saved.retain(|&id| seen.insert(id));
        let mut current: std::collections::BTreeSet<_> = ids.iter().copied().collect();
        let mut visible = ids.iter().copied();
        for id in saved.iter_mut() {
            if current.remove(id) {
                *id = visible.next().unwrap();
            }
        }
        saved.extend(visible);
        orders.file.clone().map(|file| (file, orders.saved.clone()))
    });
    if let Some((file, saved)) = snapshot {
        let write = || -> std::io::Result<()> {
            if let Some(parent) = file.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let bytes = serde_json::to_vec_pretty(&saved).map_err(std::io::Error::other)?;
            jacaplan_formats::atomic::private(&file, &bytes)
        };
        if let Err(error) = write() {
            ui.data_mut(|d| {
                d.insert_temp(
                    key().with("error"),
                    format!("Could not save column order. {error}"),
                )
            });
        }
    }
    ui.ctx().request_repaint();
}

pub(crate) fn take_error(ctx: &egui::Context) -> Option<String> {
    ctx.data_mut(|d| d.remove_temp(key().with("error")))
}

#[derive(Default, Clone)]
pub(crate) struct Layout {
    pub order: Vec<usize>,
    positions: Vec<usize>,
    offsets: Vec<f32>,
}

impl Layout {
    pub fn new(order: Vec<usize>, widths: &[f32]) -> Self {
        let mut positions = vec![0; order.len()];
        let mut offsets = vec![0.0; order.len()];
        let mut x = 0.0;
        for (position, &column) in order.iter().enumerate() {
            positions[column] = position;
            offsets[column] = x;
            x += widths[column];
        }
        x = 0.0;
        for (offset, width) in offsets.iter_mut().zip(widths) {
            *offset -= x;
            x += width;
        }
        Self {
            order,
            positions,
            offsets,
        }
    }
    pub fn visual(&self, field: usize) -> usize {
        self.positions.get(field).copied().unwrap_or(field)
    }
    pub fn field(&self, visual: usize) -> usize {
        self.order.get(visual).copied().unwrap_or(visual)
    }
    pub fn offset(&self, field: usize) -> f32 {
        self.offsets.get(field).copied().unwrap_or(0.0)
    }
}
