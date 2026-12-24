mod support;
use support::sample;

use jacaplan_core::{BarHeight, BarLabel, BarPattern, BarStyle, Category, Command, Rgb, TaskId};
use jacaplan_formats::{open_native, save_native};
use std::collections::BTreeSet;

#[test]
fn each_format_setting_inherits_separately_from_task_then_categories() {
    let mut project = sample();
    project
        .execute(Command::SaveCategories(vec![
            Category {
                bar: BarStyle {
                    height: Some(BarHeight::Thick),
                    label: Some(BarLabel::Name),
                    ..BarStyle::default()
                },
                ..Category::new("Milestone review")
            },
            Category {
                bar: BarStyle {
                    fill: Some(Rgb([1, 2, 3])),
                    height: Some(BarHeight::Thin),
                    pattern: Some(BarPattern::Hatched),
                    ..BarStyle::default()
                },
                ..Category::new("Optional")
            },
        ]))
        .unwrap();
    let ids: BTreeSet<_> = project
        .plan()
        .categories
        .list
        .iter()
        .map(|c| c.id)
        .collect();
    let task = TaskId(3);
    project
        .execute(Command::SetTaskCategories {
            tasks: vec![task],
            categories: ids,
        })
        .unwrap();
    project
        .execute(Command::SetTaskBarStyle {
            tasks: vec![task],
            style: Some(BarStyle {
                pattern: Some(BarPattern::Outline),
                ..BarStyle::default()
            }),
        })
        .unwrap();
    assert_eq!(
        project.plan().bar_style(task),
        BarStyle {
            fill: Some(Rgb([1, 2, 3])),
            height: Some(BarHeight::Thick),
            pattern: Some(BarPattern::Outline),
            label: Some(BarLabel::Name),
        }
    );

    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("format.jplan");
    save_native(&path, project.plan()).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(json["version"], jacaplan_formats::NATIVE_VERSION);
    assert_eq!(
        json["plan"]["task_styles"]["3"],
        serde_json::json!({ "pattern": "outline" })
    );
    assert_eq!(
        json["plan"]["categories"]["list"][0]["bar"],
        serde_json::json!({ "height": "thick", "label": "name" })
    );
    assert_eq!(&open_native(&path).unwrap(), project.plan());
}

#[test]
fn colour_only_styles_round_trip() {
    let mut project = sample();
    project
        .execute(Command::SetTaskBarStyle {
            tasks: vec![TaskId(2)],
            style: Some(BarStyle {
                fill: Some(Rgb([9, 9, 9])),
                ..BarStyle::default()
            }),
        })
        .unwrap();
    assert!(!project.plan().task_styles[&TaskId(2)].has_format());
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("colour.jplan");
    save_native(&path, project.plan()).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(json["version"], jacaplan_formats::NATIVE_VERSION);
}
