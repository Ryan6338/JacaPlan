use super::{Layout, PADDING};
use eframe::egui::{Key, Pos2, Rect, Vec2, pos2, vec2};
use jacaplan_core::{NetworkLayout, NetworkPosition, Plan, Schedule, TaskId};
use std::collections::{BTreeMap, HashMap, HashSet};

pub(super) enum Action {
    Begin(HashMap<TaskId, Pos2>, Pos2),
    Reset(TaskId),
    Related(TaskId),
}

struct Drag {
    starts: HashMap<TaskId, Pos2>,
    press: Pos2,
}

#[derive(Default)]
pub(super) struct ManualPlacement {
    pub enabled: bool,
    positions: HashMap<TaskId, Pos2>,
    drag: Option<Drag>,
}

impl ManualPlacement {
    pub fn saved_positions(&self, plan: &Plan) -> BTreeMap<TaskId, NetworkPosition> {
        let coordinate = |value: f32| (value.round() as u32).min(NetworkLayout::MAX_COORDINATE);
        if self.positions.is_empty() {
            return BTreeMap::new();
        }
        plan.tasks
            .iter()
            .filter_map(|task| {
                let position = self.positions.get(&task.id)?;
                Some((
                    task.id,
                    NetworkPosition {
                        x: coordinate(position.x),
                        y: coordinate(position.y),
                    },
                ))
            })
            .collect()
    }

    pub fn restore(&mut self, saved: &NetworkLayout) {
        self.cancel_drag();
        self.enabled = saved.manual;
        self.positions = saved
            .positions
            .iter()
            .map(|(&id, position)| (id, pos2(position.x as f32, position.y as f32)))
            .collect();
    }

    pub fn positions(&self) -> Option<&HashMap<TaskId, Pos2>> {
        self.enabled.then_some(&self.positions)
    }

    pub fn place_created(&mut self, task: TaskId, position: NetworkPosition) {
        self.enabled = true;
        self.positions
            .insert(task, pos2(position.x as f32, position.y as f32));
    }

    pub fn has_positions(&self) -> bool {
        !self.positions.is_empty()
    }

    pub fn has_position(&self, task: TaskId) -> bool {
        self.positions.contains_key(&task)
    }

    pub fn clear(&mut self) {
        self.cancel_drag();
        self.positions.clear();
    }

    pub fn cancel_drag(&mut self) -> bool {
        self.drag.take().is_some()
    }

    pub fn starts(
        &self,
        layout: &Layout,
        tasks: impl IntoIterator<Item = TaskId>,
    ) -> HashMap<TaskId, Pos2> {
        let minimum = pos2(PADDING, PADDING + layout.header_height());
        tasks
            .into_iter()
            .filter_map(|task| {
                let index = *layout.indices.get(&task)?;
                let card = layout.card(index)?;
                let point = self
                    .positions()
                    .and_then(|positions| positions.get(&task))
                    .copied()
                    .unwrap_or(pos2(card.x, card.y));
                Some((task, point.max(minimum)))
            })
            .collect()
    }

    pub fn nudge(&mut self, starts: HashMap<TaskId, Pos2>, direction: Vec2, minimum: Pos2) {
        self.positions
            .extend(translate(starts, direction * 24.0, minimum));
    }

    pub fn preview(
        &self,
        pointer: Option<Pos2>,
        scale: f32,
        minimum: Pos2,
    ) -> Option<HashMap<TaskId, Pos2>> {
        let drag = self.drag.as_ref()?;
        Some(translate(
            drag.starts.clone(),
            (pointer? - drag.press) / scale,
            minimum,
        ))
    }

    pub fn finish(&mut self, preview: Option<HashMap<TaskId, Pos2>>) -> bool {
        if self.cancel_drag()
            && let Some(positions) = preview
        {
            if !self.enabled {
                self.positions.clear();
                self.enabled = true;
            }
            self.positions.extend(positions);
            return true;
        }
        false
    }

    pub fn reset_selected(&mut self, tasks: &std::collections::BTreeSet<TaskId>) {
        self.cancel_drag();
        self.positions.retain(|id, _| !tasks.contains(id));
    }

    pub fn apply(&mut self, action: Action, plan: &Plan) {
        match action {
            Action::Begin(starts, press) => self.drag = Some(Drag { starts, press }),
            Action::Reset(task) => {
                self.positions.remove(&task);
            }
            Action::Related(task) => {
                let related = related_cards(plan, task);
                self.positions
                    .retain(|id, _| *id == task || !related.contains(id));
            }
        }
    }
}

fn translate(
    mut starts: HashMap<TaskId, Pos2>,
    delta: Vec2,
    minimum: Pos2,
) -> HashMap<TaskId, Pos2> {
    if let Some((first, last)) = starts
        .values()
        .copied()
        .map(|point| (point, point))
        .reduce(|(low, high), (point, _)| (low.min(point), high.max(point)))
    {
        // Clamp the translation once to keep the group rigid at the canvas edge.
        let lower = minimum - first;
        let upper = (Vec2::splat(NetworkLayout::MAX_COORDINATE as f32) - last.to_vec2()).max(lower);
        let delta = delta.max(lower).min(upper);
        for point in starts.values_mut() {
            *point += delta;
        }
    }
    starts
}

pub(super) struct Diagram<'a> {
    pub layout: &'a Layout,
    pub plan: &'a Plan,
    pub schedule: &'a Schedule,
    pub positions: Option<&'a HashMap<TaskId, Pos2>>,
    pub preview: Option<&'a HashMap<TaskId, Pos2>>,
    pub origin: Pos2,
    pub scale: f32,
}

impl Diagram<'_> {
    pub fn size(&self) -> Vec2 {
        let mut size = self.layout.size(self.scale);
        for (&task, &point) in self
            .positions
            .into_iter()
            .flatten()
            .chain(self.preview.into_iter().flatten())
        {
            if let Some(card) = self
                .layout
                .indices
                .get(&task)
                .and_then(|&index| self.layout.card(index))
            {
                size = size.max(
                    (point.to_vec2()
                        + eframe::egui::vec2(card.width, card.height)
                        + Vec2::splat(PADDING))
                        * self.scale,
                );
            }
        }
        size
    }

    pub fn is_positioned(&self, task: TaskId) -> bool {
        self.preview.is_some_and(|moved| moved.contains_key(&task))
            || self
                .positions
                .is_some_and(|positions| positions.contains_key(&task))
    }

    pub fn rect(&self, index: usize) -> Option<Rect> {
        let base = self.layout.rect(index, self.origin, self.scale)?;
        let task = self.plan.tasks[index].id;
        let point = self
            .preview
            .and_then(|moved| moved.get(&task))
            .or_else(|| self.positions.and_then(|positions| positions.get(&task)))
            .copied();
        Some(point.map_or(base, |point| {
            let point = point.max(pos2(PADDING, PADDING + self.layout.header_height()));
            Rect::from_min_size(self.origin + point.to_vec2() * self.scale, base.size())
        }))
    }

    pub fn neighbor(&self, index: usize, key: Key) -> Option<usize> {
        if self.preview.is_none() && self.positions.is_none_or(HashMap::is_empty) {
            return self.layout.neighbor(index, key);
        }
        let origin = self.rect(index)?.center();
        let direction = arrow_direction(key);
        self.layout
            .columns
            .iter()
            .flatten()
            .copied()
            .filter_map(|candidate| {
                let delta = self.rect(candidate)?.center() - origin;
                let forward = delta.dot(direction);
                (forward > 0.0).then(|| {
                    let across = delta.x * direction.y - delta.y * direction.x;
                    (candidate, forward * forward + across * across * 4.0)
                })
            })
            .min_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(index, _)| index)
    }

    pub fn edge(&self, direction: Vec2) -> Option<usize> {
        self.layout
            .columns
            .iter()
            .flatten()
            .copied()
            .filter_map(|index| {
                let card = self.rect(index)?;
                let extent =
                    card.center().to_vec2().dot(direction) + 0.5 * card.size().dot(direction.abs());
                Some((index, extent))
            })
            .max_by(|(a_index, a), (b_index, b)| a.total_cmp(b).then_with(|| b_index.cmp(a_index)))
            .map(|(index, _)| index)
    }
}

pub(super) fn arrow_direction(key: Key) -> Vec2 {
    match key {
        Key::ArrowLeft => vec2(-1.0, 0.0),
        Key::ArrowRight => vec2(1.0, 0.0),
        Key::ArrowUp => vec2(0.0, -1.0),
        Key::ArrowDown => vec2(0.0, 1.0),
        _ => Vec2::ZERO,
    }
}

fn related_cards(plan: &Plan, task: TaskId) -> HashSet<TaskId> {
    let mut successors = HashMap::<_, Vec<_>>::new();
    let predecessors: HashMap<_, _> = plan
        .tasks
        .iter()
        .map(|row| (row.id, &row.predecessors))
        .collect();
    for row in &plan.tasks {
        for &predecessor in &row.predecessors {
            successors.entry(predecessor).or_default().push(row.id);
        }
    }

    let mut related = HashSet::new();
    if let Some(index) = plan.index(task) {
        related.extend(
            plan.tasks[index + 1..plan.subtree_end(index)]
                .iter()
                .map(|row| row.id),
        );
    }
    for outgoing in [false, true] {
        let mut seen = HashSet::new();
        let mut pending = vec![task];
        while let Some(id) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            let next = if outgoing {
                successors.get(&id)
            } else {
                predecessors.get(&id).copied()
            };
            if let Some(next) = next {
                pending.extend(next);
            }
        }
        related.extend(seen);
    }
    related
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_keeps_its_spacing_when_a_card_hits_the_canvas_edge() {
        let first = TaskId(2);
        let second = TaskId(3);
        let minimum = pos2(PADDING, PADDING + 30.0);
        let starts = HashMap::from([(first, pos2(32.0, 68.0)), (second, pos2(232.0, 100.0))]);
        let moved = translate(starts.clone(), vec2(-90.0, -200.0), minimum);
        assert_eq!(moved[&first], minimum);
        assert_eq!(
            moved[&second] - moved[&first],
            starts[&second] - starts[&first]
        );
    }

    #[test]
    fn relayout_keeps_the_anchor_and_unrelated_cards_at_their_manual_positions() {
        let mut plan = jacaplan_formats::parse_native(crate::tests::SAMPLE).unwrap();
        let anchor = TaskId(2);
        let child = TaskId(3);
        let mut independent = plan.tasks.last().unwrap().clone();
        independent.id = TaskId(plan.next_id);
        independent.depth = 0;
        independent.predecessors.clear();
        let unrelated = independent.id;
        plan.tasks.push(independent);

        let mut placement = ManualPlacement {
            enabled: true,
            ..Default::default()
        };
        let origin = pos2(PADDING, PADDING);
        for task in [anchor, child, unrelated] {
            placement.nudge([(task, origin)].into(), Vec2::X, origin);
        }
        let prior_anchor = placement.positions[&anchor];
        let prior_unrelated = placement.positions[&unrelated];
        placement.apply(Action::Related(anchor), &plan);
        assert_eq!(placement.positions[&anchor], prior_anchor);
        assert_eq!(placement.positions[&unrelated], prior_unrelated);
        assert!(!placement.has_position(child));
    }
}
