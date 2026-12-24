use chrono::NaiveDate;
use jacaplan_core::{
    CALENDAR_DAY, CalendarSpan, CalendarStyle, Command, ConstraintKind, DateConstraint, Plan,
    Session, TaskId, TaskSplit, calendar_weeks,
};
use jacaplan_formats::{open_native, save_native};

fn jan(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 1, day).unwrap()
}

#[test]
fn calendar_weeks_round_or_show_exact_bars_and_preserve_split_days() {
    let mut session = Session::new(Plan::new("Calendar", jan(5))).unwrap();
    let task = session
        .execute(Command::Add {
            after: None,
            name: "Installation".into(),
            duration: "5d".parse().unwrap(),
            predecessors: Vec::new(),
        })
        .unwrap()
        .unwrap();
    session
        .execute(Command::SetTaskSplits {
            id: task,
            splits: vec![TaskSplit {
                pause: jan(6).and_hms_opt(17, 0, 0).unwrap(),
                resume: jan(8).and_hms_opt(8, 0, 0).unwrap(),
            }],
        })
        .unwrap();
    let gate = session
        .execute(Command::Add {
            after: None,
            name: "Delivery".into(),
            duration: "0".parse().unwrap(),
            predecessors: Vec::new(),
        })
        .unwrap()
        .unwrap();
    session
        .execute(Command::SetTaskRules {
            id: gate,
            constraint: Some(DateConstraint {
                kind: ConstraintKind::MustStart,
                at: jan(7).and_hms_opt(10, 0, 0).unwrap(),
            }),
            deadline: None,
        })
        .unwrap();
    let style = CalendarStyle {
        weekdays_only: true,
        ..Default::default()
    };
    let weeks = calendar_weeks(
        session.plan(),
        session.schedule(),
        jan(5)..=jan(18),
        style,
        |_| true,
    )
    .unwrap();
    assert_eq!(weeks.len(), 2);
    assert_eq!(weeks[0].days, [jan(5), jan(6), jan(7), jan(8), jan(9)]);
    let install = &weeks[0].bars[0];
    assert_eq!(
        install.spans,
        [
            CalendarSpan {
                from: 0,
                until: 2 * CALENDAR_DAY
            },
            CalendarSpan {
                from: 3 * CALENDAR_DAY,
                until: 5 * CALENDAR_DAY
            },
        ]
    );
    assert!(!install.on_day(2));
    assert!(weeks[0].bars[1].milestone && weeks[0].bars[1].on_day(2));
    assert_eq!(weeks[1].bars[0].spans[0].until, CALENDAR_DAY);
    let exact = CalendarStyle {
        round_bars: false,
        ..style
    };
    let week = calendar_weeks(
        session.plan(),
        session.schedule(),
        jan(5)..=jan(11),
        exact,
        |index| index == 0,
    )
    .unwrap();
    assert_eq!(week[0].bars.len(), 1);
    assert_eq!(week[0].bars[0].spans[0].from, 8 * 60);
    assert_eq!(week[0].bars[0].spans[0].until, CALENDAR_DAY + 17 * 60);
    assert_eq!(week[0].bars[0].spans[1].from, 3 * CALENDAR_DAY + 8 * 60);

    let solid = CalendarStyle {
        show_splits: false,
        ..style
    };
    let normal = calendar_weeks(
        session.plan(),
        session.schedule(),
        jan(5)..=jan(11),
        solid,
        |_| true,
    )
    .unwrap();
    assert_eq!(
        normal[0].bars[0].spans,
        [CalendarSpan {
            from: 0,
            until: 5 * CALENDAR_DAY
        }]
    );

    session.execute(Command::SetCalendarStyle(exact)).unwrap();
    let temporary = tempfile::tempdir().unwrap();
    let file = temporary.path().join("calendar.jplan");
    save_native(&file, session.plan()).unwrap();
    assert_eq!(open_native(&file).unwrap().calendar_style, exact);
    let bytes = std::fs::read(file).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()["version"],
        jacaplan_formats::NATIVE_VERSION
    );
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan().calendar_style, CalendarStyle::default());
    assert_eq!(TaskId(1), task);
}

#[test]
fn calendar_pdf_paginates_dense_weeks_instead_of_hiding_tasks() {
    use jacaplan_formats::reports::{CalendarPdf, calendar_pdf};
    use std::collections::BTreeSet;
    let mut session = Session::new(Plan::new("Delivery", jan(5))).unwrap();
    for number in 1..=28 {
        session
            .execute(Command::Add {
                after: None,
                name: format!("Delivery item {number}"),
                duration: "1h".parse().unwrap(),
                predecessors: Vec::new(),
            })
            .unwrap();
    }
    let options = CalendarPdf {
        from: jan(5),
        through: jan(11),
        weeks_per_page: 1,
        resource: None,
    };
    let all = calendar_pdf(session.plan(), session.schedule(), options, None).unwrap();
    assert!(String::from_utf8_lossy(&all).contains("/Count 2"));
    let selected = BTreeSet::from([TaskId(28)]);
    let filtered =
        calendar_pdf(session.plan(), session.schedule(), options, Some(&selected)).unwrap();
    assert!(String::from_utf8_lossy(&filtered).contains("/Count 1"));
}
