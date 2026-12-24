use super::*;

#[test]
fn task_and_summary_fixed_costs_accrue_and_exchange_with_baselines() {
    use jacaplan_core::{BaselineRollup, EarnedValueReport, FixedCost, TaskProgressEdit};

    let mut session = session();
    let project = TaskId(0);
    add(&mut session, "Phase", "1d", &[]);
    add(&mut session, "Preparation", "16h", &[]);
    add(&mut session, "Permit", "0h", &[SECOND]);
    for task in [SECOND, THIRD] {
        session.execute(Command::Indent(task)).unwrap();
    }
    for (task, cents, accrual) in [
        (project, 3_000, Accrual::Finish),
        (FIRST, 2_000, Accrual::Start),
        (SECOND, 10_000, Accrual::Prorated),
        (THIRD, 5_000, Accrual::Finish),
    ] {
        session
            .execute(Command::SetFixedCost {
                task,
                cost: FixedCost { cents, accrual },
            })
            .unwrap();
    }
    let report = |session: &Session, through| {
        EarnedValueReport::calculate(session.plan(), session.schedule(), through, 0)
    };
    let schedule = &session.schedule().resources;
    assert_eq!(schedule.total_cost, 20_000);
    assert_eq!(schedule.task_totals[&FIRST].1, 17_000);
    assert_eq!(schedule.task_totals[&SECOND].1, 10_000);
    assert_eq!(schedule.fixed_costs[&FIRST].daily[&date(5)].cost, 2_000);
    assert_eq!(schedule.fixed_costs[&SECOND].daily[&date(5)].cost, 5_000);
    assert_eq!(schedule.fixed_costs[&SECOND].daily[&date(6)].cost, 5_000);
    assert_eq!(schedule.actual_cost, 0);
    assert!(schedule.assignments.is_empty());
    session.execute(Command::CaptureBaseline(date(5))).unwrap();
    let saved = session.plan().baseline_at(0).unwrap();
    assert_eq!(saved.usage.totals_for(date(5), 1).1, Some(7_000));
    assert_eq!(saved.usage.totals_for(date(6), 1).1, Some(13_000));
    assert_eq!(saved.fixed_costs[&project].cents, 3_000);
    session
        .execute(Command::SetTaskProgress {
            id: SECOND,
            edit: TaskProgressEdit::Percent(Some(50)),
        })
        .unwrap();
    let preparation = &session.schedule().rows[1];
    assert_eq!(preparation.remaining_start.unwrap().datetime(), at(6, 8));
    assert_eq!(preparation.finish.datetime(), at(6, 17));
    let partial = report(&session, date(5));
    assert_eq!(partial.project.budget, Some(20_000));
    assert_eq!(partial.project.planned, Some(7_000));
    assert_eq!(partial.project.earned, Some(7_000));
    assert_eq!(partial.project.actual, Some(7_000));
    assert_eq!(partial.tasks[0].values.actual, Some(7_000));
    assert_eq!(partial.tasks[1].values.actual, Some(5_000));
    assert_eq!(report(&session, date(4)).project.actual, Some(0));
    session
        .execute(Command::CaptureTaskBaselines {
            slot: 0,
            saved_on: date(5),
            tasks: BTreeSet::from([SECOND]),
            rollup: BaselineRollup {
                to_all_summaries: true,
                from_subtasks: false,
            },
        })
        .unwrap();
    assert_eq!(session.plan().baseline_at(0).unwrap().usage.cost, 20_000);
    assert_eq!(
        session.plan().baseline_at(0).unwrap().tasks[&FIRST]
            .usage
            .cost,
        17_000
    );

    let path = tempfile::tempdir().unwrap();
    let native = path.path().join("fixed-costs.jplan");
    save_native(&native, session.plan()).unwrap();
    assert_eq!(&open_native(&native).unwrap(), session.plan());
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<FixedCost>10000</FixedCost>"));
    assert!(xml.contains("<FixedCostAccrual>3</FixedCostAccrual>"));
    let imported = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(
        imported.plan().baseline_at(0),
        session.plan().baseline_at(0)
    );
    assert_eq!(
        imported.schedule().resources.fixed_costs,
        session.schedule().resources.fixed_costs
    );
    assert_eq!(report(&imported, date(5)), report(&session, date(5)));
    for task in [SECOND, THIRD] {
        session
            .execute(Command::SetTaskProgress {
                id: task,
                edit: TaskProgressEdit::Percent(Some(100)),
            })
            .unwrap();
    }
    assert_eq!(session.schedule().resources.actual_cost, 20_000);
    assert_eq!(report(&session, date(6)).project.earned, Some(20_000));
    session
        .execute(Command::SetManualActualCosts(true))
        .unwrap();
    assert_eq!(session.schedule().resources.actual_cost, 0);
    assert_eq!(session.schedule().resources.total_cost, 20_000);
}

#[test]
fn saved_baseline_preserves_splits_work_cost_and_rules_in_native_files() {
    use jacaplan_core::{ConstraintKind, DateConstraint, TaskSplit};

    let mut session = session();
    add(&mut session, "Build", "4h", &[]);
    let mut worker = session.plan().resources.pool[&A].clone();
    worker.standard_rate = 3500;
    session.execute(Command::SaveResource(worker)).unwrap();
    assign(&mut session, FIRST, crew(&[A]));
    let gap = TaskSplit {
        pause: at(5, 10),
        resume: at(5, 14),
    };
    session
        .execute(Command::SetTaskSplits {
            id: FIRST,
            splits: vec![gap],
        })
        .unwrap();
    session
        .execute(Command::AddLinked {
            after: None,
            name: "Test".into(),
            duration: work("1h").into(),
            predecessors: vec!["1FS+1h".parse().unwrap()],
        })
        .unwrap();
    session
        .execute(Command::SetTaskRules {
            id: SECOND,
            constraint: Some(DateConstraint {
                kind: ConstraintKind::StartNoEarlier,
                at: at(6, 9),
            }),
            deadline: Some(at(6, 12)),
        })
        .unwrap();
    session.execute(Command::CaptureBaseline(date(5))).unwrap();
    let baseline = session.plan().baseline.clone().unwrap();
    let saved = &baseline.tasks[&FIRST];
    assert_eq!(saved.start, Some(at(5, 8)));
    assert_eq!(saved.finish, Some(at(5, 16)));
    assert_eq!(saved.duration, work("4h"));
    assert_eq!(saved.usage.work, work("4h"));
    assert_eq!(saved.usage.cost, 14_000);
    assert_eq!(saved.splits, [gap]);

    session
        .execute(Command::EditFields {
            id: FIRST,
            name: "Build".into(),
            duration: Some(work("5h")),
            predecessors: vec![],
        })
        .unwrap();
    assert_eq!(session.plan().baseline.as_ref(), Some(&baseline));
    assert_eq!(session.schedule().rows[0].finish.datetime(), at(5, 17));
    assert_ne!(session.schedule().resources.total_cost, baseline.usage.cost);

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tracked.jplan");
    save_native(&path, session.plan()).unwrap();
    assert_eq!(open_native(&path).unwrap(), *session.plan());
    let xml_error = mspdi::export(session.plan()).unwrap_err().to_string();
    assert!(xml_error.contains("baseline has historical tasks, splits"));
    session.execute(Command::ClearBaseline).unwrap();
    assert!(session.plan().baseline.is_none());
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan().baseline.as_ref(), Some(&baseline));
}

#[test]
fn all_baseline_slots_round_trip_with_independent_values_and_capture_dates() {
    use jacaplan_core::MAX_BASELINE_SLOT;

    let mut session = session();
    add(&mut session, "Installation", "1h", &[]);
    let mut resource = session.plan().resources.pool[&A].clone();
    resource.standard_rate = 1200;
    session.execute(Command::SaveResource(resource)).unwrap();
    assign(&mut session, FIRST, crew(&[A]));
    for slot in 0..=MAX_BASELINE_SLOT {
        let duration = work(&format!("{}h", u32::from(slot) + 1));
        session
            .execute(Command::Edit {
                id: FIRST,
                name: "Installation".into(),
                duration,
                predecessors: Vec::new(),
            })
            .unwrap();
        session
            .execute(Command::CaptureBaselineSlot {
                slot,
                saved_on: date(u32::from(slot) + 5),
            })
            .unwrap();
        let saved = session.plan().baseline_at(slot).unwrap();
        assert_eq!(saved.tasks[&FIRST].duration, duration);
        assert_eq!(saved.tasks[&FIRST].usage.work, duration);
        assert_eq!(saved.usage.cost, u128::from(slot + 1) * 1200);
    }

    let original = session.plan().clone();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("baselines.jplan");
    save_native(&file, &original).unwrap();
    assert_eq!(open_native(&file).unwrap(), original);
    let xml = mspdi::export(&original).unwrap();
    assert!(xml.contains("<?jacaplan-baseline-date 10 2026-01-15?>"));
    assert_eq!(xml.matches("<Baseline>").count(), 44);
    let imported = mspdi::parse(&xml).unwrap();
    assert!(original.baselines().eq(imported.baselines()));
    let plain = xml
        .lines()
        .filter(|line| !line.starts_with("<?jacaplan-baseline-date"))
        .collect::<Vec<_>>()
        .join("\n");
    let plain = mspdi::parse(&plain).unwrap();
    assert_eq!(plain.baselines().count(), 11);
    assert!(plain.baselines().all(|(_, saved)| saved.saved_on.is_none()));

    session.execute(Command::ClearBaselineSlot(4)).unwrap();
    assert!(session.plan().baseline_at(4).is_none());
    assert_eq!(session.plan().baseline_at(0), original.baseline_at(0));
    assert_eq!(session.plan().baseline_at(10), original.baseline_at(10));
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &original);
    assert!(
        session
            .execute(Command::CaptureBaselineSlot {
                slot: 11,
                saved_on: date(15)
            })
            .is_err()
    );
    assert!(session.execute(Command::ClearBaselineSlot(11)).is_err());
    assert_eq!(session.plan(), &original);

    let duplicate = xml.replacen("<Number>1</Number>", "<Number>0</Number>", 1);
    assert!(
        mspdi::parse(&duplicate)
            .unwrap_err()
            .to_string()
            .contains("Duplicate Baseline record")
    );
}

#[test]
fn selected_baselines_use_saved_subtasks_and_keep_other_slots_and_branches() {
    use jacaplan_core::BaselineRollup;

    let (phase, first_leaf, second_leaf, other_phase, other_leaf) =
        (SECOND, THIRD, TaskId(4), TaskId(5), TaskId(6));
    let mut draft = session();
    let mut resource = draft.plan().resources.pool[&A].clone();
    resource.standard_rate = 1200;
    draft.execute(Command::SaveResource(resource)).unwrap();
    for (name, predecessors) in [
        ("Site upgrade", vec![]),
        ("Installation", vec![]),
        ("Lift equipment", vec![]),
        ("Anchor equipment", vec![first_leaf]),
        ("Documentation", vec![]),
        ("Draft handover", vec![]),
    ] {
        add(&mut draft, name, "2h", &predecessors);
    }
    let mut plan = draft.plan().clone();
    for (task, depth) in plan.tasks.iter_mut().zip([0, 1, 2, 2, 1, 2]) {
        task.depth = depth;
    }
    let mut session = Session::new(plan).unwrap();
    for id in [first_leaf, second_leaf, other_leaf] {
        assign(&mut session, id, crew(&[A]));
    }
    for slot in [0, 4] {
        session
            .execute(Command::CaptureBaselineSlot {
                slot,
                saved_on: date(5),
            })
            .unwrap();
    }
    let initial = session.plan().baseline_at(4).unwrap().clone();
    for (id, name, duration, predecessors) in [
        (first_leaf, "Lift equipment", "6h", vec![]),
        (second_leaf, "Anchor equipment", "4h", vec![first_leaf]),
        (other_leaf, "Draft handover", "8h", vec![]),
    ] {
        session
            .execute(Command::Edit {
                id,
                name: name.into(),
                duration: work(duration),
                predecessors,
            })
            .unwrap();
    }

    let capture =
        |day, tasks: &[TaskId], from_subtasks, to_all_summaries| Command::CaptureTaskBaselines {
            slot: 4,
            saved_on: date(day),
            tasks: tasks.iter().copied().collect(),
            rollup: BaselineRollup {
                from_subtasks,
                to_all_summaries,
            },
        };
    session
        .execute(capture(6, &[first_leaf], false, false))
        .unwrap();
    let saved = session.plan().baseline_at(4).unwrap();
    assert_eq!(saved.saved_on, Some(date(6)));
    assert_eq!(saved.tasks[&first_leaf].usage.work, work("6h"));
    assert_eq!(
        saved.assignment(first_leaf, A).unwrap().usage.work,
        work("6h")
    );
    assert_eq!(
        saved.assignment(second_leaf, A),
        initial.assignment(second_leaf, A)
    );
    assert_eq!(saved.resources, initial.resources);
    for task in [FIRST, phase, second_leaf, other_phase, other_leaf] {
        assert_eq!(saved.tasks[&task], initial.tasks[&task]);
    }
    assert_eq!(
        (saved.finish, saved.usage.cost),
        (initial.finish, initial.usage.cost)
    );

    session.execute(capture(7, &[phase], true, false)).unwrap();
    let saved = session.plan().baseline_at(4).unwrap();
    let rolled = &saved.tasks[&phase];
    assert_eq!(rolled.start, saved.tasks[&first_leaf].start);
    assert_eq!(rolled.finish, saved.tasks[&first_leaf].finish);
    assert_eq!(rolled.duration, work("6h"));
    assert_eq!(rolled.usage.work, work("8h"));
    assert_eq!(rolled.usage.cost, 9600);
    assert_eq!(
        rolled.usage.totals_for(date(5), 1),
        (Some(work("8h")), Some(9600))
    );
    assert_eq!(saved.tasks[&FIRST], initial.tasks[&FIRST]);
    assert_eq!(
        (saved.finish, saved.usage.cost),
        (initial.finish, initial.usage.cost)
    );

    // Capturing the phase as well as its child still counts the saved children once.
    session
        .execute(capture(8, &[phase, first_leaf], true, true))
        .unwrap();
    let saved = session.plan().baseline_at(4).unwrap();
    assert_eq!(saved.tasks[&phase].usage.work, work("8h"));
    assert_eq!(saved.tasks[&FIRST].usage.work, work("10h"));
    assert_eq!(saved.usage.cost, 12000);
    assert_eq!(
        saved.usage.totals_for(date(5), 1),
        (Some(work("10h")), Some(12000))
    );
    assert_eq!(
        saved.tasks[&FIRST].usage.totals_for(date(5), 1),
        saved.usage.totals_for(date(5), 1)
    );
    assert_eq!(saved.finish, saved.tasks[&first_leaf].finish);
    assert_eq!(saved.tasks[&other_phase], initial.tasks[&other_phase]);
    assert_eq!(saved.tasks[&other_leaf], initial.tasks[&other_leaf]);
    assert_eq!(session.plan().baseline_at(0), Some(&initial));

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("selected.jplan");
    save_native(&file, session.plan()).unwrap();
    assert_eq!(open_native(&file).unwrap(), *session.plan());
    let exchanged = mspdi::parse(&mspdi::export(session.plan()).unwrap()).unwrap();
    assert!(exchanged.baselines().eq(session.plan().baselines()));

    session.execute(Command::Remove(second_leaf)).unwrap();
    session.execute(capture(9, &[phase], true, true)).unwrap();
    let saved = session.plan().baseline_at(4).unwrap();
    assert_eq!(saved.tasks[&phase].usage.work, work("6h"));
    assert_eq!(saved.tasks[&FIRST].usage.work, work("8h"));
    assert_eq!(saved.usage.cost, 9600);
    assert_eq!(saved.tasks[&second_leaf], initial.tasks[&second_leaf]);
}

#[test]
fn assignment_and_resource_baselines_keep_historical_usage_until_refreshed() {
    use jacaplan_core::{BaselineAmount, BaselineRollup};

    let mut session = session();
    add(&mut session, "Install", "2d", &[]);
    let mut resource = session.plan().resources.pool[&A].clone();
    resource.standard_rate = 1250;
    session.execute(Command::SaveResource(resource)).unwrap();
    assign(&mut session, FIRST, crew(&[A]));
    session
        .execute(Command::CaptureBaselineSlot {
            slot: 7,
            saved_on: date(5),
        })
        .unwrap();
    let captured = session.plan().baseline_at(7).unwrap().clone();
    let assignment = captured.assignment(FIRST, A).unwrap();
    assert_eq!(
        (assignment.start, assignment.finish),
        (Some(at(5, 8)), Some(at(6, 17)))
    );
    assert_eq!(assignment.usage.work, work("16h"));
    assert_eq!(assignment.usage.cost, 20000);
    assert_eq!(captured.resources[&A], assignment.usage);
    assert_eq!(captured.tasks[&FIRST].usage, assignment.usage);
    assert_eq!(captured.usage, assignment.usage);
    assert_eq!(
        assignment.usage.totals_for(date(5), 1),
        (Some(work("8h")), Some(10000))
    );
    assert_eq!(
        assignment.usage.totals_for(date(5), 7),
        (Some(work("16h")), Some(20000))
    );
    assert_eq!(
        assignment.usage.periods[0].amount,
        BaselineAmount::Work(work("8h"))
    );
    assert_eq!(
        assignment.usage.periods[1].amount,
        BaselineAmount::Cost(10000)
    );

    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<Type>52</Type>"));
    assert!(xml.contains("<Type>57</Type>"));
    assert_eq!(mspdi::parse(&xml).unwrap().baseline_at(7), Some(&captured));

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("allocations.jplan");
    save_native(&path, session.plan()).unwrap();
    let envelope: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(envelope["version"], jacaplan_formats::NATIVE_VERSION);
    assert_eq!(open_native(&path).unwrap().baseline_at(7), Some(&captured));

    assign(&mut session, FIRST, crew(&[B]));
    assert_eq!(session.plan().baseline_at(7), Some(&captured));
    assert!(
        mspdi::export(session.plan())
            .unwrap_err()
            .to_string()
            .contains("historical assignment")
    );
    session
        .execute(Command::CaptureTaskBaselines {
            slot: 7,
            saved_on: date(6),
            tasks: BTreeSet::from([FIRST]),
            rollup: BaselineRollup {
                to_all_summaries: true,
                from_subtasks: false,
            },
        })
        .unwrap();
    let refreshed = session.plan().baseline_at(7).unwrap().clone();
    assert!(refreshed.assignment(FIRST, A).is_none());
    assert_eq!(
        refreshed.assignment(FIRST, B).unwrap().usage.work,
        work("16h")
    );
    assert_eq!(refreshed.resources, captured.resources);
    session
        .execute(Command::ClearTaskBaselines {
            slot: 7,
            tasks: BTreeSet::from([FIRST]),
        })
        .unwrap();
    let cleared = session.plan().baseline_at(7).unwrap();
    assert!(cleared.assignments.is_empty());
    assert!(cleared.tasks.is_empty());
    assert_eq!(cleared.resources, captured.resources);
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan().baseline_at(7), Some(&refreshed));
    session.execute(Command::ClearBaselineSlot(7)).unwrap();
    assert!(session.plan().baseline_at(7).is_none());
}

#[test]
fn project_xml_reads_baseline_periods_in_records_and_on_assignments() {
    use jacaplan_core::BaselineAmount;

    let mut session = session();
    add(&mut session, "Install", "1d", &[]);
    assign(&mut session, FIRST, crew(&[A]));
    let xml = mspdi::export(session.plan()).unwrap().replace(
        "    </Assignment>",
        concat!(
            "      <Baseline><TimephasedData><Type>4</Type><UID>1</UID>",
            "<Start>2026-01-05T08:00:00</Start><Finish>2026-01-05T12:00:00</Finish>",
            "<Unit>2</Unit><Value>PT4H0M0S</Value></TimephasedData>",
            "<Number>3</Number><Work>PT4H0M0S</Work><Cost>125</Cost></Baseline>\n",
            "      <TimephasedData><Type>29</Type><UID>1</UID>",
            "<Start>2026-01-05T00:00:00</Start><Finish>2026-01-12T00:00:00</Finish>",
            "<Unit>3</Unit><Value>125</Value></TimephasedData>\n",
            "    </Assignment>",
        ),
    );
    let parsed = mspdi::parse(&xml).unwrap();
    let saved = parsed.baseline_at(3).unwrap().assignment(FIRST, A).unwrap();
    assert_eq!((saved.start, saved.finish), (None, None));
    assert_eq!(saved.usage.periods.len(), 2);
    assert_eq!(saved.usage.periods[0].amount, BaselineAmount::Cost(125));
    assert_eq!(saved.usage.totals_for(date(5), 1), (Some(work("4h")), None));
    assert_eq!(
        saved.usage.totals_for(date(5), 7),
        (Some(work("4h")), Some(125))
    );
    let roundtrip = mspdi::parse(&mspdi::export(&parsed).unwrap()).unwrap();
    assert_eq!(roundtrip.baseline_at(3), parsed.baseline_at(3));
}

#[test]
fn selected_baselines_start_sparse_clear_individually_and_undo() {
    use jacaplan_core::BaselineRollup;

    let mut session = session();
    add(&mut session, "Inspect", "2h", &[]);
    add(&mut session, "Prepare", "4h", &[]);
    let capture = Command::CaptureTaskBaselines {
        slot: 10,
        saved_on: date(6),
        tasks: BTreeSet::from([SECOND]),
        rollup: BaselineRollup::default(),
    };
    session.execute(capture).unwrap();
    let original = session.plan().clone();
    let saved = original.baseline_at(10).unwrap();
    assert_eq!(saved.tasks.keys().copied().collect::<Vec<_>>(), [SECOND]);
    assert_eq!(saved.finish, saved.tasks[&SECOND].finish);
    assert!(
        mspdi::parse(&mspdi::export(&original).unwrap())
            .unwrap()
            .baselines()
            .eq(original.baselines())
    );

    let clear = |tasks| Command::ClearTaskBaselines { slot: 10, tasks };
    assert!(session.execute(clear(BTreeSet::new())).is_err());
    assert!(
        session
            .execute(clear(BTreeSet::from([SECOND, TaskId(999)])))
            .is_err()
    );
    session.execute(clear(BTreeSet::from([FIRST]))).unwrap();
    assert_eq!(session.plan(), &original);
    session.execute(clear(BTreeSet::from([SECOND]))).unwrap();
    assert!(session.plan().baseline_at(10).is_none());
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &original);
    session.execute(Command::Redo).unwrap();
    assert!(session.plan().baseline_at(10).is_none());
}

#[test]
fn interim_plans_copy_dates_roll_up_selected_rows_and_round_trip() {
    use jacaplan_core::{BaselineRollup, InterimSource};

    let mut session = support::sample();
    let save = |slot, source, ids: Option<&[TaskId]>, rollup| Command::SaveInterimPlan {
        slot,
        source,
        saved_on: date(17),
        tasks: ids.map(|ids| ids.iter().copied().collect()),
        rollup,
    };
    session
        .execute(Command::CaptureBaselineSlot {
            slot: 4,
            saved_on: date(9),
        })
        .unwrap();
    let baseline = session.plan().baseline_at(4).unwrap().clone();
    session
        .execute(save(
            1,
            InterimSource::Current,
            None,
            BaselineRollup::default(),
        ))
        .unwrap();
    let first = session.plan().interim_plans[&1].clone();
    session
        .execute(Command::Edit {
            id: SECOND,
            name: "Bench setup rescheduled".into(),
            duration: work("7d"),
            predecessors: vec![],
        })
        .unwrap();
    let live_schedule = session.schedule().clone();
    session
        .execute(save(
            1,
            InterimSource::Current,
            Some(&[SECOND]),
            BaselineRollup::default(),
        ))
        .unwrap();
    let isolated = &session.plan().interim_plans[&1];
    assert_eq!(isolated.tasks[&THIRD], first.tasks[&THIRD]);
    assert_eq!(isolated.tasks[&FIRST], first.tasks[&FIRST]);
    assert_eq!(isolated.project, first.project);
    assert_eq!(
        isolated.tasks[&SECOND].finish,
        Some(live_schedule.rows[1].finish.datetime())
    );

    session
        .execute(save(
            1,
            InterimSource::Current,
            Some(&[FIRST]),
            BaselineRollup {
                to_all_summaries: false,
                from_subtasks: true,
            },
        ))
        .unwrap();
    let rebuilt = &session.plan().interim_plans[&1];
    assert_eq!(rebuilt.tasks[&FIRST].finish, rebuilt.tasks[&SECOND].finish);
    assert_eq!(rebuilt.project, first.project);

    session
        .execute(save(
            1,
            InterimSource::Current,
            Some(&[SECOND]),
            BaselineRollup {
                to_all_summaries: true,
                from_subtasks: false,
            },
        ))
        .unwrap();
    let rolled = &session.plan().interim_plans[&1];
    assert_eq!(rolled.project.finish, rolled.tasks[&SECOND].finish);
    assert_eq!(rolled.tasks[&TaskId(4)], first.tasks[&TaskId(4)]);

    session
        .execute(save(
            10,
            InterimSource::Baseline(4),
            None,
            BaselineRollup::default(),
        ))
        .unwrap();
    assert_eq!(
        session.plan().interim_plans[&10].tasks[&SECOND],
        first.tasks[&SECOND]
    );
    session
        .execute(save(
            10,
            InterimSource::Interim(1),
            Some(&[SECOND]),
            BaselineRollup::default(),
        ))
        .unwrap();
    let copied = &session.plan().interim_plans[&10];
    assert_eq!(
        copied.tasks[&SECOND],
        session.plan().interim_plans[&1].tasks[&SECOND]
    );
    assert_eq!(copied.tasks[&THIRD], first.tasks[&THIRD]);
    assert_eq!(session.plan().baseline_at(4), Some(&baseline));
    assert_eq!(session.schedule(), &live_schedule);

    let saved = session.plan().clone();
    for command in [
        save(0, InterimSource::Current, None, BaselineRollup::default()),
        save(
            10,
            InterimSource::Interim(10),
            None,
            BaselineRollup::default(),
        ),
        save(
            10,
            InterimSource::Current,
            Some(&[TaskId(999)]),
            BaselineRollup::default(),
        ),
    ] {
        assert!(session.execute(command).is_err());
        assert_eq!(session.plan(), &saved);
    }
    session
        .execute(Command::ClearInterimPlan {
            slot: 10,
            tasks: Some(BTreeSet::from([SECOND])),
        })
        .unwrap();
    assert!(
        !session.plan().interim_plans[&10]
            .tasks
            .contains_key(&SECOND)
    );
    assert_eq!(
        session.plan().interim_plans[&10].tasks[&THIRD],
        first.tasks[&THIRD]
    );
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan(), &saved);
    session
        .execute(Command::ClearInterimPlan {
            slot: 1,
            tasks: None,
        })
        .unwrap();
    assert!(!session.plan().interim_plans.contains_key(&1));
    session.execute(Command::Undo).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("interim.jplan");
    save_native(&path, session.plan()).unwrap();
    assert!(std::fs::read_to_string(&path).unwrap().contains(&format!(
        r#""version": {}"#,
        jacaplan_formats::NATIVE_VERSION
    )));
    assert_eq!(open_native(&path).unwrap(), saved);
    let xml = mspdi::export(&saved).unwrap();
    assert!(xml.contains("<FieldName>Start1</FieldName>"));
    assert!(xml.contains("<FieldName>Finish10</FieldName>"));
    assert!(xml.contains("<?jacaplan-interim-date 10 2026-01-17?>"));
    let reopened = mspdi::parse(&xml).unwrap();
    assert_eq!(reopened.interim_plans, saved.interim_plans);
    assert_eq!(reopened.baseline_at(4), saved.baseline_at(4));
}

#[test]
fn project_xml_imports_independent_interim_fields() {
    let mut session = session();
    add(&mut session, "Calibrate", "2h", &[]);
    let xml = mspdi::export(session.plan()).unwrap().replace(
        "      <Name>Calibrate</Name>",
        concat!(
            "      <Name>Calibrate</Name>\n",
            "      <ExtendedAttribute><FieldID>188743970</FieldID><Value>2026-01-05T09:15:00</Value></ExtendedAttribute>\n",
            "      <ExtendedAttribute><FieldID>188743971</FieldID><Value>NA</Value></ExtendedAttribute>\n",
            "      <ExtendedAttribute><FieldID>188743733</FieldID><Value>2026-01-06T15:00:00</Value></ExtendedAttribute>",
        ),
    );
    let imported = mspdi::parse(&xml).unwrap();
    let start = &imported.interim_plans[&10].tasks[&FIRST];
    assert_eq!(start.start, date(5).and_hms_opt(9, 15, 0));
    assert_eq!(start.finish, None);
    let finish = &imported.interim_plans[&1].tasks[&FIRST];
    assert_eq!(finish.finish, Some(at(6, 15)));
    assert_eq!(finish.start, None);
    assert!(
        imported
            .interim_plans
            .values()
            .all(|interim| interim.saved_on.is_none())
    );
    assert!(imported.baselines().next().is_none());
    let exchanged = mspdi::parse(&mspdi::export(&imported).unwrap()).unwrap();
    assert_eq!(exchanged.interim_plans, imported.interim_plans);

    let unsupported = xml.replace(
        "<Name>Calibrate</Name>",
        "<Name>Calibrate</Name><Baseline><Number>1</Number><Interim>1</Interim><Finish>2026-01-06T15:00:00</Finish></Baseline>",
    );
    assert!(format!("{:#}", mspdi::parse(&unsupported).unwrap_err()).contains("interim dates"));
}

#[test]
fn project_xml_preserves_baseline_values_without_inventing_dates() {
    let mut session = session();
    add(&mut session, "Installation", "1h", &[]);
    let xml = mspdi::export(session.plan())
        .unwrap()
        .replacen(
            "</Task>",
            "<Baseline><Number>0</Number><Cost>12500</Cost></Baseline></Task>",
            1,
        )
        .replacen(
            "<BaseCalendarUID>-1</BaseCalendarUID>",
            "<BaseCalendarUID>0</BaseCalendarUID>",
            1,
        );
    let plan = mspdi::parse(&xml).unwrap();
    let row = &plan.baseline_at(0).unwrap().tasks[&FIRST];
    assert_eq!(row.usage.cost, 12500);
    assert_eq!(row.start, None);
    assert_eq!(row.finish, None);
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("cost-baseline.jplan");
    save_native(&path, &plan).unwrap();
    let envelope: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(envelope["version"], jacaplan_formats::NATIVE_VERSION);
    let reopened = open_native(&path).unwrap();
    assert_eq!(&reopened, &plan);

    let xml = xml.replacen(
        "</Task>",
        "<Baseline><Number>5</Number><Start>2026-01-06T08:00:00</Start></Baseline></Task>",
        1,
    );
    let imports = mspdi::parse(&xml).unwrap();
    let start_only = &imports.baseline_at(5).unwrap().tasks[&FIRST];
    assert_eq!(start_only.start, Some(at(6, 8)));
    assert!(start_only.dates().is_none());
    assert!(
        imports
            .baselines()
            .eq(mspdi::parse(&mspdi::export(&imports).unwrap())
                .unwrap()
                .baselines())
    );
}

#[test]
fn project_xml_preserves_links_date_rules_and_baseline_values() {
    use jacaplan_core::{ConstraintKind, DateConstraint};

    let mut session = session();
    add(&mut session, "Bench work", "4h", &[]);
    let mut worker = session.plan().resources.pool[&A].clone();
    worker.standard_rate = 2875;
    session.execute(Command::SaveResource(worker)).unwrap();
    assign(&mut session, FIRST, crew(&[A]));
    for (link, kind) in [
        ("1FS+30m", ConstraintKind::StartNoEarlier),
        ("1SS-30m", ConstraintKind::StartNoLater),
        ("1FF+1h", ConstraintKind::FinishNoEarlier),
        ("1SF-15m", ConstraintKind::FinishNoLater),
        ("1FS", ConstraintKind::MustStart),
        ("1SS", ConstraintKind::MustFinish),
    ] {
        let id = session
            .execute(Command::AddLinked {
                after: None,
                name: link.into(),
                duration: work("2h").into(),
                predecessors: vec![link.parse().unwrap()],
            })
            .unwrap()
            .unwrap();
        session
            .execute(Command::SetTaskRules {
                id,
                constraint: Some(DateConstraint {
                    kind,
                    at: at(6, 12),
                }),
                deadline: Some(at(6, 17)),
            })
            .unwrap();
    }
    session.execute(Command::CaptureBaseline(date(7))).unwrap();
    session
        .execute(Command::EditFields {
            id: FIRST,
            name: "Bench work".into(),
            duration: Some(work("5h")),
            predecessors: vec![],
        })
        .unwrap();

    let xml = mspdi::export(session.plan()).unwrap();
    for fragment in [
        "<Type>0</Type>",
        "<Type>1</Type>",
        "<Type>2</Type>",
        "<Type>3</Type>",
        "<LinkLag>-300</LinkLag>",
        "<LagFormat>3</LagFormat>",
        "<ConstraintDate>2026-01-06T12:00:00</ConstraintDate>",
        "<Deadline>2026-01-06T17:00:00</Deadline>",
        "<Cost>11500</Cost>",
    ] {
        assert!(xml.contains(fragment), "missing {fragment}");
    }
    let roundtrip = mspdi::parse(&xml).unwrap();
    assert_eq!(roundtrip.task_rules, session.plan().task_rules);
    assert_eq!(roundtrip.baseline, session.plan().baseline);
    assert_eq!(
        jacaplan_core::Schedule::calculate(&roundtrip).unwrap(),
        *session.schedule()
    );

    let without_capture_date = xml.replace("<?jacaplan-baseline-date 2026-01-07?>\n", "");
    let baseline = mspdi::parse(&without_capture_date)
        .unwrap()
        .baseline
        .unwrap();
    assert!(baseline.saved_on.is_none());
    assert_eq!(baseline.tasks[&FIRST].usage.cost, 11500);
    let unsupported = xml.replace("<LagFormat>3</LagFormat>", "<LagFormat>999</LagFormat>");
    assert!(
        mspdi::parse(&unsupported)
            .unwrap_err()
            .to_string()
            .contains("Unsupported dependency lag format 999")
    );
}
