mod support;
use support::sample;

use jacaplan_core::{Category, Command, TaskId, TimelineBar, TimelinePick};
use std::collections::BTreeSet;

#[test]
fn picks_select_milestones_summaries_critical_tasks_and_categories() {
    let mut project = sample();
    let (plan, schedule) = (project.plan(), project.schedule());
    let pick = |pick| plan.timeline_pick(schedule, pick);
    assert_eq!(pick(TimelinePick::Milestones), vec![TaskId(7)]);
    assert_eq!(pick(TimelinePick::SummaryTasks), vec![TaskId(1), TaskId(4)]);
    assert_eq!(
        pick(TimelinePick::TopLevelSummaries),
        vec![TaskId(1), TaskId(4)]
    );
    let critical = pick(TimelinePick::CriticalTasks);
    assert!(!critical.is_empty());
    for task in &critical {
        let index = plan.index(*task).unwrap();
        assert!(schedule.rows[index].critical() && !plan.is_summary(index));
    }
    assert_eq!(TimelinePick::Milestones.label(plan), "Milestones");

    // Nested summaries count as summaries but not as top-level ones.
    project.execute(Command::Indent(TaskId(4))).unwrap();
    let (plan, schedule) = (project.plan(), project.schedule());
    assert_eq!(
        plan.timeline_pick(schedule, TimelinePick::SummaryTasks),
        vec![TaskId(1), TaskId(4)]
    );
    assert_eq!(
        plan.timeline_pick(schedule, TimelinePick::TopLevelSummaries),
        vec![TaskId(1)]
    );
    project.execute(Command::Undo).unwrap();

    project
        .execute(Command::SaveCategories(vec![Category::new(
            "Client visible",
        )]))
        .unwrap();
    let id = project.plan().categories.list[0].id;
    project
        .execute(Command::SetTaskCategories {
            tasks: vec![TaskId(6), TaskId(2)],
            categories: BTreeSet::from([id]),
        })
        .unwrap();
    let plan = project.plan();
    let category = TimelinePick::Category(id);
    // Outline order, not the order the tasks were tagged.
    assert_eq!(
        plan.timeline_pick(project.schedule(), category),
        vec![TaskId(2), TaskId(6)]
    );
    assert_eq!(category.label(plan), "Client visible");
}

#[test]
fn adding_tasks_keeps_existing_entries_and_counts_new_ones() {
    let mut bar = TimelineBar::new("Roadmap");
    assert_eq!(bar.add_tasks([TaskId(7), TaskId(1)]), 2);
    bar.entries.get_mut(&TaskId(7)).unwrap().callout = true;
    assert_eq!(bar.add_tasks([TaskId(7), TaskId(4)]), 1);
    assert!(bar.entries[&TaskId(7)].callout);
    assert_eq!(bar.entries.len(), 3);
}
