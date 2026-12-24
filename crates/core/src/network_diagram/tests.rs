use super::*;
use crate::{DurationBasis, Task};

fn network(predecessors: &[&[u32]]) -> Plan {
    let mut plan = Plan::new("Network", "2026-01-05".parse().unwrap());
    for &links in predecessors {
        plan.tasks.push(Task {
            id: TaskId(plan.next_id),
            name: format!("Task {}", plan.next_id),
            depth: 0,
            duration: WorkDuration::DAY,
            duration_basis: DurationBasis::Working,
            predecessors: links.iter().copied().map(TaskId).collect(),
        });
        plan.next_id += 1;
    }
    plan
}

#[test]
fn automatic_order_uncrosses_reversed_chains_but_leaves_manual_slots_alone() {
    let plan = network(&[&[], &[], &[2], &[1], &[3], &[4]]);
    let schedule = Schedule::calculate(&plan).unwrap();
    let mut config = NetworkLayout::default();
    let diagram = NetworkDiagram::new(&plan, &schedule, &config);
    assert_eq!(diagram.columns, [vec![0, 1], vec![3, 2], vec![5, 4]]);
    for (a, b) in [(0, 3), (1, 2), (2, 4), (3, 5)] {
        assert_eq!(diagram.automatic_link_route(a, b, false).len(), 2);
        assert_eq!(diagram.card(a).unwrap().y, diagram.card(b).unwrap().y);
    }
    config.manual = true;
    let manual = NetworkDiagram::new(&plan, &schedule, &config);
    assert_eq!(manual.columns, [vec![0, 1], vec![2, 3], vec![4, 5]]);
}

/// Crossings are possible, but no two distinct paths may share a run, and
/// no path may cut through a card, even after scrolling to the outer lanes.
fn check_paths(diagram: &NetworkDiagram) {
    let size = diagram.size();
    let mut segments = Vec::new();
    for (target, incoming) in diagram.incoming.iter().enumerate() {
        for link in incoming {
            let path = diagram.automatic_link_route(link.source, target, false);
            assert!(path.len() >= 2);
            for (index, [x, y]) in [(link.source, path[0]), (target, *path.last().unwrap())] {
                let rect = diagram.card(index).unwrap();
                assert!(
                    (rect.x..=rect.right()).contains(&x) && (rect.y..=rect.bottom()).contains(&y)
                );
                assert!(x == rect.x || x == rect.right() || y == rect.y || y == rect.bottom());
            }
            for &[a, b] in path.array_windows() {
                assert_ne!(a, b);
                let axis = usize::from(a[0] == b[0]);
                let fixed = a[1 - axis];
                assert_eq!(fixed, b[1 - axis]);
                let lo = a[axis].min(b[axis]);
                let hi = a[axis].max(b[axis]);
                assert!(lo >= 0.0 && hi <= size[axis] && (0.0..=size[1 - axis]).contains(&fixed));
                for index in diagram.columns.iter().flatten() {
                    let card = diagram.card(*index).unwrap();
                    let start = [card.x, card.y];
                    let end = [card.right(), card.bottom()];
                    assert!(
                        fixed <= start[1 - axis]
                            || fixed >= end[1 - axis]
                            || hi <= start[axis]
                            || lo >= end[axis],
                        "path {path:?} enters {card:?}"
                    );
                }
                for &(other_axis, line, start, end) in &segments {
                    assert!(
                        axis != other_axis || fixed != line || hi <= start || lo >= end,
                        "path {path:?} overlaps {start}..{end} at {line}"
                    );
                }
                segments.push((axis, fixed, lo, hi));
            }
        }
    }
}

#[test]
fn busy_gaps_expand_and_fan_in_and_out_use_distinct_ports() {
    let plan = network(&[
        &[],
        &[1],
        &[1],
        &[1],
        &[1],
        &[1],
        &[1],
        &[1],
        &[1],
        &[2, 3, 4, 5, 6, 7, 8, 9],
        &[1, 2, 3, 4, 9, 10],
    ]);
    let schedule = Schedule::calculate(&plan).unwrap();
    for arrangement in [
        Arrangement::Dependencies,
        Arrangement::CenteredAcross,
        Arrangement::CenteredDown,
        Arrangement::CriticalFirst,
        Arrangement::StartDay,
        Arrangement::StartWeek,
        Arrangement::StartMonth,
    ] {
        let config = NetworkLayout {
            arrangement,
            ids_only: true,
            column_spacing: 24,
            row_spacing: 24,
            ..Default::default()
        };
        let diagram = NetworkDiagram::new(&plan, &schedule, &config);
        check_paths(&diagram);
        let again = NetworkDiagram::new(&plan, &schedule, &config);
        assert_eq!(diagram.size(), again.size());
        for (target, links) in diagram.incoming.iter().enumerate() {
            for link in links {
                assert_eq!(
                    link.route,
                    again.automatic_link_route(link.source, target, false)
                );
                assert_eq!(
                    diagram
                        .automatic_link_route(link.source, target, true)
                        .len(),
                    2
                );
            }
        }
        if arrangement == Arrangement::Dependencies {
            let a = diagram.card(0).unwrap();
            assert!(diagram.card(1).unwrap().x - a.right() > 24.0);
            assert!(a.height > 42.0);
        }
    }
}

#[test]
fn print_footprints_cover_outer_bends_in_a_single_column_or_row() {
    let plan = network(&[&[], &[1], &[1, 2]]);
    let schedule = Schedule::calculate(&plan).unwrap();
    for arrangement in [Arrangement::StartWeek, Arrangement::Dependencies] {
        let layout = NetworkLayout {
            arrangement,
            ..Default::default()
        };
        let diagram = NetworkDiagram::new(&plan, &schedule, &layout);
        let mut cards: Vec<_> = (0..3).map(|i| diagram.card(i)).collect();
        let path = diagram.automatic_link_route(0, 2, false);
        let outside = |cards: &[Option<NetworkRect>]| {
            path.iter().any(|&[x, y]| {
                cards.iter().flatten().all(|card| x > card.right())
                    || cards.iter().flatten().all(|card| y > card.bottom())
            })
        };
        assert!(outside(&cards));
        diagram.include_link_space(&mut cards);
        assert!(!outside(&cards));
    }
}

#[test]
fn same_date_and_backward_links_clear_fitted_cards_and_other_links() {
    let plan = network(&[&[], &[], &[1], &[2], &[1, 2, 3, 4], &[2, 3, 5], &[1, 4, 6]]);
    let mut schedule = Schedule::calculate(&plan).unwrap();
    for (timing, day) in schedule.rows.iter_mut().zip([8, 5, 5, 8, 7, 5, 9]) {
        timing.start.date = plan.start.with_day(day).unwrap();
    }
    let layout = NetworkLayout {
        arrangement: Arrangement::StartDay,
        grid: crate::NetworkGrid {
            fit_columns: true,
            fit_rows: true,
            column_alignment: NetworkAlignment::End,
            row_alignment: NetworkAlignment::Start,
        },
        ..Default::default()
    };
    let diagram = NetworkDiagram::new(&plan, &schedule, &layout);
    check_paths(&diagram);
    let backwards = diagram.automatic_link_route(0, 2, false);
    assert_eq!(backwards[0][0], diagram.card(0).unwrap().x);
    assert_eq!(
        backwards.last().unwrap()[0],
        diagram.card(2).unwrap().right()
    );
}
