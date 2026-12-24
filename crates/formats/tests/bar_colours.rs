mod support;
use support::sample;

use jacaplan_core::{BarSource, BarStyle, Category, Command, Rgb, TaskId};
use jacaplan_formats::{open_native, save_native};

const RED: Rgb = Rgb([190, 45, 45]);
const GREEN: Rgb = Rgb([46, 139, 63]);
const BLUE: Rgb = Rgb([46, 85, 198]);

fn category(name: &str, fill: Option<Rgb>) -> Category {
    Category {
        bar: BarStyle {
            fill,
            ..BarStyle::default()
        },
        ..Category::new(name)
    }
}

#[test]
fn task_colour_wins_then_categories_in_list_order() {
    let mut project = sample();
    project
        .execute(Command::SaveCategories(vec![
            category("Plain", None),
            category("Future feature", Some(GREEN)),
            category("Nice to have", Some(BLUE)),
        ]))
        .unwrap();
    let ids: Vec<_> = project
        .plan()
        .categories
        .list
        .iter()
        .map(|c| c.id)
        .collect();
    let task = TaskId(3);
    assert_eq!(project.plan().bar_style(task).fill, None);
    assert_eq!(project.plan().bar_fill_source(task), BarSource::Automatic);

    for &id in ids.iter().rev() {
        project
            .execute(Command::ToggleTaskCategory {
                tasks: vec![task],
                category: id,
                on: true,
            })
            .unwrap();
    }
    // "Plain" has no colour, so the next category in list order sets it.
    assert_eq!(project.plan().bar_style(task).fill, Some(GREEN));
    assert!(matches!(
        project.plan().bar_fill_source(task),
        BarSource::Category(category) if category.name == "Future feature"
    ));

    project
        .execute(Command::SetTaskBarStyle {
            tasks: vec![task],
            style: Some(BarStyle {
                fill: Some(RED),
                ..BarStyle::default()
            }),
        })
        .unwrap();
    assert_eq!(project.plan().bar_style(task).fill, Some(RED));
    assert_eq!(project.plan().bar_fill_source(task), BarSource::Task);

    // Automatic removes the task's own colour and the category shows again.
    project
        .execute(Command::SetTaskBarStyle {
            tasks: vec![task],
            style: None,
        })
        .unwrap();
    assert!(project.plan().task_styles.is_empty());
    assert_eq!(project.plan().bar_style(task).fill, Some(GREEN));
}

#[test]
fn colours_apply_to_subtasks_and_round_trip() {
    let mut project = sample();
    let before = project.plan().clone();
    let hardware = TaskId(1);
    let branch = project.plan().with_subtasks(hardware, true);
    assert_eq!(branch, vec![TaskId(1), TaskId(2), TaskId(3)]);
    assert_eq!(
        project.plan().with_subtasks(hardware, false),
        vec![hardware]
    );
    project
        .execute(Command::SetTaskBarStyle {
            tasks: branch.clone(),
            style: Some(BarStyle {
                fill: Some(RED),
                ..BarStyle::default()
            }),
        })
        .unwrap();
    for task in &branch {
        assert_eq!(project.plan().bar_style(*task).fill, Some(RED));
    }
    assert_eq!(project.plan().bar_style(TaskId(5)).fill, None);

    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("colours.jplan");
    save_native(&path, project.plan()).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(json["version"], jacaplan_formats::NATIVE_VERSION);
    assert_eq!(json["plan"]["task_styles"]["2"]["fill"], "#be2d2d");
    assert_eq!(&open_native(&path).unwrap(), project.plan());

    // Deleting a task drops its colour; a missing task is rejected.
    project.execute(Command::Remove(TaskId(3))).unwrap();
    assert!(!project.plan().task_styles.contains_key(&TaskId(3)));
    assert!(
        project
            .execute(Command::SetTaskBarStyle {
                tasks: vec![TaskId(99)],
                style: Some(BarStyle {
                    fill: Some(RED),
                    ..BarStyle::default()
                }),
            })
            .is_err()
    );
    project.execute(Command::Undo).unwrap();
    project.execute(Command::Undo).unwrap();
    assert_eq!(project.plan(), &before);

    project
        .execute(Command::SaveCategories(vec![category(
            "Coloured",
            Some(BLUE),
        )]))
        .unwrap();
    save_native(&path, project.plan()).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(json["version"], jacaplan_formats::NATIVE_VERSION);
}
