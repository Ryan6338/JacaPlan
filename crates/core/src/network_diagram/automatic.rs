//! Automatic layouts work left to right in grid coordinates, including the
//! transposed view. Allocate shared space once, before drawing or hit testing.
use super::{NetworkCell, NetworkDiagram, NetworkLink};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

/// Sweep from each side, sorting by the mean row of already placed neighbours.
/// Only permute existing slots within the same band and priority. Unconnected
/// cards (including outline headings) and ties retain their original order.
pub(super) fn order(
    columns: &mut [Vec<usize>],
    cells: &mut [Option<NetworkCell>],
    incoming: &[Vec<NetworkLink>],
    group: impl Fn(usize) -> (Option<usize>, bool),
) {
    let mut neighbours = vec![Vec::new(); cells.len()];
    for (target, links) in incoming.iter().enumerate() {
        for link in links {
            neighbours[target].push(link.source);
            neighbours[link.source].push(target);
        }
    }
    let mut slots = Vec::new();
    let mut ranked = Vec::new();
    for forward in [true, false] {
        for step in 0..columns.len() {
            let column = if forward {
                step
            } else {
                columns.len() - 1 - step
            };
            for band in columns[column].chunk_by_mut(|&a, &b| group(a) == group(b)) {
                if band.len() < 2 {
                    continue;
                }
                slots.clear();
                ranked.clear();
                for (pos, &task) in band.iter().enumerate() {
                    let mut sum = 0.0;
                    let mut count = 0;
                    for other in neighbours[task].iter().filter_map(|&i| cells[i]) {
                        if other.column != column && (other.column < column) == forward {
                            sum += other.row as f64;
                            count += 1;
                        }
                    }
                    if count > 0 {
                        slots.push((pos, cells[task]));
                        ranked.push((sum / f64::from(count), task));
                    }
                }
                ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
                for (&(pos, cell), &(_, task)) in slots.iter().zip(&ranked) {
                    band[pos] = task;
                    cells[task] = cell;
                }
            }
        }
    }
}

const PITCH: f32 = 12.0;
const CLEARANCE: f32 = 14.0;

struct Edge {
    tasks: [usize; 2],
    reverse: bool,
    gaps: [usize; 2],
    via: Option<usize>,
    turns: [usize; 2],
    lane: usize,
    ports: [[f32; 2]; 2],
}

struct Port {
    edge: usize,
    end: usize,
    toward: usize,
}

/// A run occupies a closed interval in one gap. Even coordinates denote
/// cards and odd coordinates denote the gaps between them.
struct Run {
    gap: usize,
    start: usize,
    end: usize,
    edge: usize,
    leg: usize,
    same_column: bool,
}

impl Run {
    fn bundle(&self) -> (usize, bool, bool) {
        (
            self.gap,
            !self.same_column,
            !self.same_column && self.start > self.end,
        )
    }
}

fn allocate(mut runs: Vec<Run>, count: usize, mut assign: impl FnMut(&Run, usize)) -> Vec<usize> {
    let mut lanes = vec![0; count];
    // Separate opposite directions. At a shared endpoint, outer turns wrap
    // around inner ones, including links returning to the same date column.
    runs.sort_by_key(|r| {
        let end = r.start.max(r.end);
        (
            r.bundle(),
            r.start.min(r.end),
            if r.same_column { usize::MAX - end } else { end },
        )
    });
    let mut busy = BinaryHeap::<Reverse<(usize, usize)>>::new();
    let mut assigned = Vec::new();
    for group in runs.chunk_by(|a, b| a.bundle() == b.bundle()) {
        busy.clear();
        assigned.clear();
        let first = lanes[group[0].gap];
        for run in group {
            let (start, end) = (run.start.min(run.end), run.start.max(run.end));
            let lane = if let Some(&Reverse((last, lane))) = busy.peek()
                && last < start
            {
                busy.pop();
                lane
            } else {
                busy.len()
            };
            busy.push(Reverse((end, lane)));
            assigned.push(lane);
        }
        lanes[group[0].gap] += busy.len();
        for (run, &lane) in group.iter().zip(&assigned) {
            let slot = if run.same_column || run.start <= run.end {
                busy.len() - 1 - lane
            } else {
                lane
            };
            assign(run, first + slot);
        }
    }
    lanes
}

pub(super) struct Routing {
    edges: Vec<Edge>,
    columns: Vec<usize>,
    rows: Vec<usize>,
    // Both facing sides of each gap at a given row.
    ports: BTreeMap<(usize, usize), [Vec<Port>; 2]>,
}

impl Routing {
    pub(super) fn new(
        cells: &[Option<NetworkCell>],
        incoming: &[Vec<NetworkLink>],
        columns: usize,
        rows: usize,
    ) -> Self {
        let mut edges = Vec::new();
        let mut across = Vec::new();
        let mut down = Vec::new();
        let mut ports = BTreeMap::<_, [Vec<Port>; 2]>::new();
        for (target, links) in incoming.iter().enumerate() {
            for link in links {
                let edge = edges.len();
                let mut tasks = [link.source, target];
                let reverse = cells[link.source].unwrap().column > cells[target].unwrap().column;
                if reverse {
                    tasks.swap(0, 1);
                }
                let [a, b] = tasks.map(|i| cells[i].unwrap());
                // Within a date column both ends use the right edge. Long links
                // cross intervening columns in a gap between the endpoint rows.
                let same = a.column == b.column;
                let gaps = [a.column, if same { a.column } else { b.column - 1 }];
                let via = (gaps[0] != gaps[1]).then_some((a.row + b.row) / 2);
                let (start, end) = (2 * a.row, 2 * b.row);
                let middle = via.map(|row| 2 * row + 1);
                ports.entry((gaps[0], a.row)).or_default()[0].push(Port {
                    edge,
                    end: 0,
                    toward: middle.unwrap_or(end),
                });
                ports.entry((gaps[1], b.row)).or_default()[usize::from(!same)].push(Port {
                    edge,
                    end: 1,
                    toward: middle.unwrap_or(start),
                });
                down.push(Run {
                    gap: gaps[0],
                    start,
                    end: middle.unwrap_or(end),
                    edge,
                    leg: 0,
                    same_column: same,
                });
                if let Some(row) = via {
                    across.push(Run {
                        gap: row,
                        start: gaps[0],
                        end: gaps[1],
                        edge,
                        leg: 0,
                        same_column: false,
                    });
                    down.push(Run {
                        gap: gaps[1],
                        start: 2 * row + 1,
                        end,
                        edge,
                        leg: 1,
                        same_column: false,
                    });
                }
                edges.push(Edge {
                    tasks,
                    reverse,
                    gaps,
                    via,
                    turns: [0; 2],
                    lane: 0,
                    ports: [[0.0; 2]; 2],
                });
            }
        }
        let columns = allocate(down, columns, |run, lane| {
            edges[run.edge].turns[run.leg] = lane;
        });
        let rows = allocate(across, rows, |run, lane| edges[run.edge].lane = lane);
        Self {
            edges,
            columns,
            rows,
            ports,
        }
    }

    pub(super) fn reserve(
        &self,
        across: &mut [f32],
        down: &mut [f32],
        tracks: &mut [f32],
        sizes: &mut [[f32; 2]],
        vertical: bool,
    ) {
        for (spaces, counts) in [(across, &self.columns), (down, &self.rows)] {
            for (space, &count) in spaces.iter_mut().zip(counts) {
                if count > 0 {
                    *space = 2.0 * CLEARANCE + (count - 1) as f32 * PITCH;
                }
            }
        }
        for (&(_, row), sides) in &self.ports {
            for side in sides {
                if let Some(port) = side.first() {
                    let task = self.edges[port.edge].tasks[port.end];
                    let length = &mut sizes[task][usize::from(!vertical)];
                    *length = length.max(20.0 + (side.len() - 1) as f32 * PITCH);
                    tracks[row] = tracks[row].max(*length);
                }
            }
        }
    }

    fn place_ports(&mut self, diagram: &NetworkDiagram, vertical: bool) {
        for (&(_, row), sides) in &mut self.ports {
            for (side, ports) in sides.iter_mut().enumerate() {
                let Some(first) = ports.first() else { continue };
                let task = self.edges[first.edge].tasks[first.end];
                let card = diagram.card(task).unwrap();
                let center = card.center()[usize::from(!vertical)];
                let boundary = match (vertical, side) {
                    (true, 0) => card.bottom(),
                    (true, _) => card.y,
                    (false, 0) => card.right(),
                    (false, _) => card.x,
                };
                ports.sort_by_key(|port| {
                    let edge = &self.edges[port.edge];
                    let turn = edge.turns[if edge.via.is_some() { port.end } else { 0 }];
                    let below = port.toward > row * 2;
                    let reverse = below != (side == 1);
                    // The first line to turn away gets the outermost port.
                    let direction = port.toward.cmp(&(row * 2));
                    (direction, if reverse { usize::MAX - turn } else { turn })
                });
                let mid = (ports.len() - 1) as f32 * 0.5;
                for (i, port) in ports.iter().enumerate() {
                    self.edges[port.edge].ports[port.end] =
                        [boundary, center + (i as f32 - mid) * PITCH];
                }
            }
            // Facing stubs at the same height must not look like one through link.
            let [left, right] = sides;
            let mut next = right.iter().peekable();
            for a in left {
                let ay = self.edges[a.edge].ports[a.end][1];
                while let Some(b) = next.peek() {
                    let by = self.edges[b.edge].ports[b.end][1];
                    if by >= ay + PITCH / 2.0 {
                        break;
                    }
                    if a.edge != b.edge && by > ay - PITCH / 2.0 {
                        let shift = (PITCH / 2.0 - (by - ay).abs()).copysign(by - ay) * 0.5;
                        self.edges[a.edge].ports[a.end][1] -= shift;
                        self.edges[b.edge].ports[b.end][1] += shift;
                    }
                    next.next();
                }
            }
        }
    }

    pub(super) fn apply(mut self, diagram: &mut NetworkDiagram, vertical: bool) {
        self.place_ports(diagram, vertical);
        let lane_at = |horizontal: bool, i: usize, lane: usize| {
            let counts = if horizontal {
                &self.rows
            } else {
                &self.columns
            };
            let (bounds, sizes, gap) = if horizontal == vertical {
                (
                    &diagram.column_bounds,
                    &diagram.column_sizes,
                    diagram.spacing[0],
                )
            } else {
                (&diagram.row_bounds, &diagram.row_sizes, diagram.spacing[1])
            };
            let span = (counts[i] - 1) as f32 * PITCH;
            let inset = if i + 1 == counts.len() {
                CLEARANCE
            } else {
                CLEARANCE.max((gap - span) * 0.5)
            };
            bounds[i] + sizes[i] + inset + lane as f32 * PITCH
        };
        for (edge, link) in self
            .edges
            .into_iter()
            .zip(diagram.incoming.iter_mut().flatten())
        {
            let [start, end] = edge.ports;
            let [sy, ty] = [start[1], end[1]];
            let exit = lane_at(false, edge.gaps[0], edge.turns[0]);
            let mut path = if let Some(row) = edge.via {
                let via = lane_at(true, row, edge.lane);
                let enter = lane_at(false, edge.gaps[1], edge.turns[1]);
                vec![
                    start,
                    [exit, sy],
                    [exit, via],
                    [enter, via],
                    [enter, ty],
                    end,
                ]
            } else if sy == ty {
                vec![start, end]
            } else {
                vec![start, [exit, sy], [exit, ty], end]
            };
            if vertical {
                for point in &mut path {
                    point.swap(0, 1);
                }
            }
            if edge.reverse {
                path.reverse();
            }
            link.route = path;
        }
    }
}
