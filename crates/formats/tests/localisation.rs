mod support;
use support::sample;

use jacaplan_core::{Command, DateFormat, Localisation, Session, TaskId, TimeFormat};
use jacaplan_formats::{open_native, save_native};

#[test]
fn date_format_is_a_saved_undoable_project_setting() {
    let mut project = sample();
    let before = project.plan().clone();
    assert!(before.localisation.is_default());
    let us = Localisation {
        date_format: DateFormat::MonthDayYear,
        time_format: TimeFormat::TwelveHour,
        ..Default::default()
    };
    project.execute(Command::SetLocalisation(us)).unwrap();
    assert_eq!(project.plan().localisation, us);

    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("dates.jplan");
    save_native(&path, project.plan()).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(json["version"], jacaplan_formats::NATIVE_VERSION);
    assert_eq!(
        json["plan"]["localisation"],
        serde_json::json!({ "date_format": "month_day_year", "time_format": "twelve_hour" })
    );
    assert_eq!(&open_native(&path).unwrap(), project.plan());

    project.execute(Command::Undo).unwrap();
    assert_eq!(project.plan(), &before);
    save_native(&path, project.plan()).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert!(json["plan"].get("localisation").is_none());
    assert_eq!(json["version"], jacaplan_formats::NATIVE_VERSION);
}

#[test]
fn short_date_order_can_differ_from_the_display_format_and_round_trip() {
    let mut project = sample();
    let settings = Localisation {
        short_date_order: Some(jacaplan_core::ShortDateOrder::MonthDay),
        ..Default::default()
    };
    project.execute(Command::SetLocalisation(settings)).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("short-dates.jplan");
    save_native(&path, project.plan()).unwrap();
    assert_eq!(open_native(&path).unwrap().localisation, settings);
    project.execute(Command::Undo).unwrap();
    assert!(project.plan().localisation.is_default());
}

#[test]
fn start_driver_text_follows_the_project_date_format() {
    let mut project = sample();
    let index = project.plan().index(TaskId(3)).unwrap();
    let explain = |project: &Session| {
        project
            .plan()
            .explain_start(&project.schedule().rows[index])
    };
    let default = explain(&project);
    assert!(default.contains("Tue, 13 Jan 08:00"), "{default}");
    project
        .execute(Command::SetLocalisation(Localisation {
            date_format: DateFormat::DayMonthYear,
            time_format: TimeFormat::TwelveHour,
            ..Default::default()
        }))
        .unwrap();
    let local = explain(&project);
    assert!(local.contains("Tue, 13/01 8:00 AM"), "{local}");
    assert!(!local.contains("13 Jan"), "{local}");
}
