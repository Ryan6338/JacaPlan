//! Run with `cargo bench --no-default-features --bench schedule_views --locked`.
//! Omit --no-default-features to include MCP staging.
#[path = "../src/resource_graph/usage.rs"]
mod usage;

use chrono::NaiveDate;
use jacaplan_core::{
    AssignmentAmount, Dependency, FULL_UNITS, Plan, Resource, ResourceId, ResourceKind,
    ResourcePeriod, Session, Task, TaskId, WorkDuration,
    report::{
        ReportAccent, ReportBlock, ReportBounds, ReportContent, ReportTimeChart, ReportTimeData,
        ReportTimeScope,
    },
};
use jacaplan_formats::reports::design::ReportData;
use std::{
    collections::BTreeSet,
    hint::black_box,
    time::{Duration, Instant},
};

fn fixture() -> Session {
    let mut plan = Plan::new(
        "Schedule views",
        NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
    );
    for number in 1..=200 {
        let id = ResourceId(number);
        let mut resource = Resource::new(id, format!("Worker {number}"), ResourceKind::Work);
        resource.standard_rate = 5_000;
        plan.resources.pool.insert(id, resource);
    }
    plan.resources.next_id = 201;
    for number in 1..=2_500 {
        let id = TaskId(number);
        let worker = ResourceId(1 + (number - 1) % 200);
        plan.tasks.push(Task {
            id,
            name: format!("Task {number}"),
            predecessors: if (number - 1) % 20 == 0 {
                vec![]
            } else {
                vec![TaskId(number - 1)]
            },
            depth: 0,
            duration: WorkDuration::DAY,
            duration_basis: Default::default(),
        });
        plan.resources
            .tasks
            .entry(id)
            .or_default()
            .assignments
            .insert(worker, AssignmentAmount::WorkUnits(FULL_UNITS));
    }
    plan.next_id = 2_501;
    Session::new(plan).unwrap()
}

fn timed<T>(run: impl FnOnce() -> T) -> Duration {
    let start = Instant::now();
    drop(black_box(run()));
    start.elapsed()
}

fn compare(name: &str, before: impl FnMut() -> Duration, after: impl FnMut() -> Duration) {
    compare_samples(name, 31, before, after);
}

fn compare_samples(
    name: &str,
    samples: usize,
    mut before: impl FnMut() -> Duration,
    mut after: impl FnMut() -> Duration,
) {
    before();
    after();
    let (mut old, mut new) = (Vec::new(), Vec::new());
    for i in 0..samples {
        if i % 2 == 0 {
            old.push(before());
            new.push(after());
        } else {
            new.push(after());
            old.push(before());
        }
    }
    old.sort_unstable();
    new.sort_unstable();
    println!(
        "{name}: {:.2} -> {:.2} us",
        old[samples / 2].as_secs_f64() * 1e6,
        new[samples / 2].as_secs_f64() * 1e6
    );
}

fn graph(session: &Session) {
    let plan = session.plan();
    let period = ResourcePeriod::Month;
    let dates = plan.start..=period.advance(plan.start, 12).unwrap().pred_opt().unwrap();
    let selection = || plan.resources.pool.keys().copied().collect::<BTreeSet<_>>();
    let aggregate = || {
        session
            .schedule()
            .resources
            .resource_usage(plan, &selection(), dates.clone(), period)
            .unwrap()
    };
    let mut cache = usage::UsageCache::default();
    assert_eq!(
        aggregate(),
        cache
            .periods(session, selection(), dates.clone(), period)
            .unwrap()
    );
    compare(
        "Resource Graph, aggregate vs cached repaint",
        || timed(aggregate),
        || {
            timed(|| {
                black_box(
                    cache
                        .periods(session, selection(), dates.clone(), period)
                        .unwrap(),
                );
            })
        },
    );
}

fn successors(session: &Session) {
    let plan = session.plan();
    let visible = &plan.tasks[..40];
    let scan = || {
        visible
            .iter()
            .map(|task| {
                plan.tasks
                    .iter()
                    .filter_map(|next| {
                        let dep = plan.dependencies(next).find(|d| d.predecessor == task.id)?;
                        Some(
                            Dependency {
                                predecessor: next.id,
                                link: dep.link,
                            }
                            .to_string(),
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .collect::<Vec<_>>()
    };
    let indexed = |session: &Session| {
        visible
            .iter()
            .map(|task| {
                session
                    .successors(task.id)
                    .iter()
                    .map(|&(predecessor, link)| Dependency { predecessor, link }.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(scan(), indexed(session));
    compare(
        "40 successor cells, scans vs first use including index build",
        || timed(scan),
        || {
            let draft = session.draft();
            timed(|| indexed(draft.session()))
        },
    );
    compare(
        "40 successor cells, scans vs warm index",
        || timed(scan),
        || timed(|| indexed(session)),
    );
}

fn task_chart(session: &Session) {
    let mut chart = ReportTimeChart::new(ReportTimeData::CashFlow);
    chart.scope = ReportTimeScope::Task(TaskId(1));
    let block = ReportBlock {
        title: "Task cash flow".into(),
        bounds: ReportBounds::new(0, 0, 12, 8),
        accent: ReportAccent::Blue,
        content: ReportContent::TimeChart { chart },
        appearance: Default::default(),
    };
    let data = || ReportData::at(session.plan(), session.schedule(), session.plan().start);
    let shared = data();
    assert!(!shared.block(&block).chart_points().is_empty());
    compare(
        "Task cash-flow block, first vs shared assignment index",
        || {
            let fresh = data();
            timed(|| fresh.block(&block))
        },
        || timed(|| shared.block(&block)),
    );
}

fn revisions(session: &Session) {
    use jacaplan_formats::{
        NativeSnapshot, encode_native,
        plan_diff::{self, Identity},
    };

    let mut edited = session.plan().clone();
    edited.tasks[0].name = "Edited".into();
    let next = Session::new(edited).unwrap();
    let raw = || plan_diff::compare(session.plan(), next.plan(), Identity::SharedIds).unwrap();
    let retained = || plan_diff::compare_sessions(session, &next, Identity::SharedIds);
    assert_eq!(raw(), retained());
    assert_eq!(retained().len(), 1);
    compare(
        "Compare one rename, raw plans vs retained sessions",
        || timed(raw),
        || timed(retained),
    );

    let encode = || encode_native(session.plan()).unwrap();
    let snapshot = || NativeSnapshot::from_session(session).unwrap();
    assert_eq!(encode(), snapshot().bytes());
    compare(
        "Native encoding, raw plan vs validated session",
        || timed(encode),
        || timed(snapshot),
    );
}

// Exercise the real filesystem, lock, revision and atomic writers. Use fewer
// samples here to keep disk traffic bounded, and validate outside the timer.
fn native_files(session: &Session) {
    use jacaplan_formats::{
        NativeSnapshot, atomic, encode_native, open_native_session_snapshot, save_native_versioned,
    };
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("project.jplan");
    let history = dir.path().join("visit.jplan");
    let snapshot = NativeSnapshot::from_session(session).unwrap();
    let revision = snapshot.save(&source, None).unwrap();
    let open = || open_native_session_snapshot(&source).unwrap().0;
    compare_samples(
        "Open and write visit, revalidate vs reuse (7 samples)",
        7,
        || timed(|| atomic::private(&history, &encode_native(open().plan()).unwrap()).unwrap()),
        || {
            timed(|| {
                atomic::private(
                    &history,
                    NativeSnapshot::from_session(&open()).unwrap().bytes(),
                )
                .unwrap()
            })
        },
    );
    assert_eq!(std::fs::read(history).unwrap(), snapshot.bytes());
    compare_samples(
        "Versioned save, revalidate vs reuse (7 samples)",
        7,
        || timed(|| save_native_versioned(&source, session.plan(), Some(&revision)).unwrap()),
        || {
            timed(|| {
                NativeSnapshot::from_session(session)
                    .unwrap()
                    .save(&source, Some(&revision))
                    .unwrap()
            })
        },
    );
    assert_eq!(std::fs::read(&source).unwrap(), snapshot.bytes());
    assert_eq!(open().plan(), session.plan());
}

fn phase_groups() {
    use jacaplan_core::{SheetField, SheetView};
    let mut plan = Plan::new("Phases", NaiveDate::from_ymd_opt(2026, 1, 1).unwrap());
    for i in 1..=10_000 {
        plan.tasks.push(Task {
            id: TaskId(i),
            name: format!("Task {i}"),
            depth: usize::from(i > 1),
            predecessors: vec![],
            duration: WorkDuration::DAY,
            duration_basis: Default::default(),
        });
    }
    plan.next_id = 10_001;
    let schedule = jacaplan_core::Schedule::calculate(&plan).unwrap();
    let view = SheetView {
        group: Some(SheetField::Phase),
        ..Default::default()
    };
    let scan = || {
        (0..plan.tasks.len())
            .map(|i| {
                let root = plan.tasks[..=i]
                    .iter()
                    .rposition(|task| task.depth == 0)
                    .unwrap();
                let task = &plan.tasks[root];
                vec![format!("{} (#{})", task.name, task.id)]
            })
            .collect::<Vec<_>>()
    };
    let indexed = || {
        (0..plan.tasks.len())
            .map(|i| view.task_groups(&plan, &schedule, i, 0))
            .collect::<Vec<_>>()
    };
    assert_eq!(scan(), indexed());
    compare(
        "10,000 phase labels, backward scans vs scheduled roots",
        || timed(scan),
        || timed(indexed),
    );
}

// The desktop feature includes the MCP library. Decode inputs before timing,
// matching the staging boundary used for both file and live previews.
#[cfg(feature = "desktop")]
fn stage_renames(session: &Session) {
    use jacaplan_mcp::{Operation, stage};
    for count in [1, 10, 25] {
        let operations = || {
            (1..=count)
                .map(|id| {
                    serde_json::from_value::<Operation>(serde_json::json!({
                        "op":"edit_task", "task":id, "name": format!("Renamed {}", id-1)
                    }))
                    .unwrap()
                })
                .collect::<Vec<_>>()
        };
        let mut times = Vec::new();
        for _ in 0..7 {
            let mut sequential = session.draft();
            let singles = operations();
            let start = Instant::now();
            for operation in singles {
                sequential = stage(sequential, [Ok(operation)], |_| Ok(())).unwrap().0;
            }
            let reference = start.elapsed();
            let draft = session.draft();
            let ops = operations();
            let start = Instant::now();
            let staged = stage(draft, ops.into_iter().map(Ok), |_| Ok(())).unwrap().0;
            times.push((reference, start.elapsed()));
            assert_eq!(staged.session().plan(), sequential.session().plan());
            assert_eq!(staged.session().schedule(), sequential.session().schedule());
        }
        times.sort_by_key(|pair| pair.0);
        let reference = times[3].0;
        times.sort_by_key(|pair| pair.1);
        println!(
            "{count} renames, separate vs one MCP stage (7 samples): {reference:?} -> {:?}",
            times[3].1
        );
    }
}

fn main() {
    let session = fixture();
    println!("Median of 31 paired samples, 2,500 tasks, 2,500 assignments, 200 resources");
    graph(&session);
    successors(&session);
    task_chart(&session);
    revisions(&session);
    phase_groups();
    native_files(&session);
    #[cfg(feature = "desktop")]
    stage_renames(&session);
}
