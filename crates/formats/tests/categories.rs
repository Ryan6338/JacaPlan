mod support;
use support::sample;

use jacaplan_core::{Category, CategoryId, Command, FontStyle, Rgb, Session, TaskId};
use jacaplan_formats::{open_native, save_native};
use std::collections::BTreeSet;

fn styled(name: &str, font: FontStyle) -> Category {
    Category {
        font,
        ..Category::new(name)
    }
}

fn ids(project: &Session) -> Vec<CategoryId> {
    project
        .plan()
        .categories
        .list
        .iter()
        .map(|c| c.id)
        .collect()
}

#[test]
fn categories_are_a_project_list_that_tasks_can_share() {
    let mut project = sample();
    let before = project.plan().clone();
    project
        .execute(Command::SaveCategories(vec![
            styled(
                " Optional testing ",
                FontStyle {
                    italic: true,
                    color: Some(Rgb([90, 90, 90])),
                    ..FontStyle::default()
                },
            ),
            styled(
                "Nice to have",
                FontStyle {
                    bold: true,
                    size: Some(12),
                    color: Some(Rgb([0, 120, 0])),
                    ..FontStyle::default()
                },
            ),
            Category::new("Future feature"),
        ]))
        .unwrap();
    let [testing, nice, future] = ids(&project)[..] else {
        panic!("three categories")
    };
    assert_eq!(project.plan().categories.list[0].name, "Optional testing");
    assert!(testing.0 > 0 && nice.0 > testing.0 && future.0 > nice.0);

    // None, one or several categories per task.
    let (a, b) = (TaskId(2), TaskId(3));
    project
        .execute(Command::SetTaskCategories {
            tasks: vec![a, b],
            categories: BTreeSet::from([nice]),
        })
        .unwrap();
    project
        .execute(Command::ToggleTaskCategory {
            tasks: vec![b],
            category: testing,
            on: true,
        })
        .unwrap();
    let categories = &project.plan().categories;
    assert_eq!(categories.names(a), "Nice to have");
    assert_eq!(categories.names(b), "Optional testing, Nice to have");
    assert_eq!(categories.names(TaskId(5)), "");
    // Emphasis adds up; the first category in the list sets size and colour.
    assert_eq!(
        categories.font(b),
        FontStyle {
            bold: true,
            italic: true,
            size: Some(12),
            color: Some(Rgb([90, 90, 90])),
            ..FontStyle::default()
        }
    );
    assert_eq!(
        categories.parse_names("nice TO have; future feature"),
        Ok(BTreeSet::from([nice, future]))
    );
    assert!(categories.parse_names("Gold plating").is_err());
    let mut members: Vec<_> = categories.members(nice).collect();
    members.sort();
    assert_eq!(members, vec![a, b]);

    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("categories.jplan");
    save_native(&path, project.plan()).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(json["version"], jacaplan_formats::NATIVE_VERSION);
    assert_eq!(
        json["plan"]["categories"]["list"][1]["font"]["color"],
        "#007800"
    );
    assert_eq!(&open_native(&path).unwrap(), project.plan());

    // Deleting a category removes it from its tasks; reordering keeps IDs.
    let mut list = project.plan().categories.list.clone();
    list.retain(|category| category.id != nice);
    list.reverse();
    project.execute(Command::SaveCategories(list)).unwrap();
    assert_eq!(ids(&project), vec![future, testing]);
    assert_eq!(project.plan().categories.names(b), "Optional testing");
    assert!(!project.plan().categories.tasks.contains_key(&a));

    // Deleting a task removes its categories.
    project.execute(Command::Remove(b)).unwrap();
    assert!(project.plan().categories.tasks.is_empty());

    for _ in 0..6 {
        project.execute(Command::Undo).unwrap();
    }
    assert_eq!(project.plan(), &before);
}

#[test]
fn invalid_categories_are_rejected() {
    let mut project = sample();
    for (list, message) in [
        (
            vec![Category::new("A"), Category::new(" a ")],
            "more than one",
        ),
        (vec![Category::new("  ")], "Enter a name"),
        (vec![Category::new("Red, green")], "commas"),
        (
            vec![styled(
                "Huge",
                FontStyle {
                    size: Some(72),
                    ..FontStyle::default()
                },
            )],
            "font size",
        ),
    ] {
        let error = project.execute(Command::SaveCategories(list)).unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
    }
    project
        .execute(Command::SaveCategories(vec![Category::new("Real")]))
        .unwrap();
    let missing = project.execute(Command::SetTaskCategories {
        tasks: vec![TaskId(2)],
        categories: BTreeSet::from([CategoryId(99)]),
    });
    assert!(missing.is_err());
    let stale = Category {
        id: CategoryId(42),
        ..Category::new("Stale")
    };
    assert!(
        project
            .execute(Command::SaveCategories(vec![stale]))
            .is_err()
    );
    let unknown_task = project.execute(Command::ToggleTaskCategory {
        tasks: vec![TaskId(999)],
        category: ids(&project)[0],
        on: true,
    });
    assert!(unknown_task.is_err());
}
