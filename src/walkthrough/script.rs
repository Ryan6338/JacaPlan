//! Targets are resolved against the current frame of the planner. No screen
//! coordinates or assumptions about the user's task IDs are recorded here.
use crate::walkthrough::{App, Exercise::*, Page, Step, exercises::worker};
use eframe::egui::{Id, Key, PointerButton, PointerButton::*};
use jacaplan_core::ResourceId;

#[derive(Debug)]
pub(super) enum Target {
    Widget(Id),
    Text(String),
    Prefix(&'static str),
    Cell(String),
    Field(&'static str),
    Label(String),
}

#[derive(Debug)]
pub(super) enum Action {
    Point(Target),
    Click(Target, PointerButton),
    Drag(Target, Target),
    Keypress(Key),
    Type(String),
}

pub(super) fn script(app: &App, step: &Step) -> Vec<Action> {
    use Action::*;
    use Target::*;
    let plan = app.session.plan();
    let tasks = &plan.tasks;
    let person = || plan.resources.pool[&worker(plan).unwrap()].name.clone();
    let click = |label: &'static str| Click(Text(label.into()), Primary);
    const ENTER: Action = Keypress(Key::Enter);
    // A tall menu can cover its own opener in a small window.
    const CLOSE_MENU: Action = Keypress(Key::Escape);
    let type_in = |label, value: &str| vec![click(label), Type(value.into()), ENTER];
    let task_name = |row: usize| Widget(Id::new(("task-cell", tasks[row].id, 1usize)));
    match step.exercise {
        FirstTask => type_in("New task name", "Prepare kit"),
        SecondTask => type_in("New task name", "Check kit"),
        Link | Connect => {
            let row = if step.exercise == Link { 1 } else { 2 };
            vec![
                Click(task_name(row), Primary),
                Keypress(Key::F4),
                Type(tasks[row - 1].id.to_string()),
                ENTER,
            ]
        }
        Milestone if tasks.len() >= 3 => vec![
            Click(task_name(2), Primary),
            Keypress(Key::F3),
            Type("0d".into()),
            ENTER,
        ],
        Milestone => vec![
            click("New task name"),
            Type("Kit ready".into()),
            Keypress(Key::Tab),
            Type("0d".into()),
            ENTER,
        ],
        Baseline => vec![click("Baseline"), click("Set baseline")],
        Delay => vec![
            Click(task_name(0), Primary),
            Keypress(Key::F3),
            Type("2d".into()),
            ENTER,
        ],
        SelectCard => vec![Click(
            Widget(Id::new(("network-task", tasks[1].id))),
            Primary,
        )],
        Labels => vec![
            click("Link display"),
            click("Dependency labels"),
            CLOSE_MENU,
        ],
        Idea => type_in("New backlog item", "Write packing notes"),
        Estimate => vec![
            Click(Cell("Remaining".into()), Primary),
            Type("2h".into()),
            ENTER,
        ],
        Started => vec![Click(Cell("Status".into()), Primary), click("In progress")],
        MilestoneTimeline => vec![
            click("Quick timeline"),
            Click(Prefix("Milestones ("), Primary),
        ],
        TimelineTasks => vec![
            click("Add tasks"),
            Click(Prefix("Critical tasks ("), Primary),
        ],
        Week => vec![click("Project start"), click("Week")],
        Durations => vec![click("Calendar format"), click("Duration"), CLOSE_MENU],
        Worker => type_in("New resource name", "Alex"),
        AssignFirst => vec![
            click("Assign Resource"),
            Type(super::exercises::assignment_entry(plan)),
            ENTER,
        ],
        WeeklyWork => vec![click("Total work"), click("Weeks")],
        WorkGraph => vec![click("Peak units"), click("Work"), click("Days")],
        AssignSecond => vec![
            click("Project start"),
            Drag(
                Widget(Id::new(("team-booking", tasks[1].id, None::<ResourceId>))),
                Label(format!(
                    "Resource #{} · {}",
                    worker(plan).unwrap(),
                    person()
                )),
            ),
        ],
        Purchase => type_in("+ Add item", "Packing box"),
        Price => vec![
            Click(Cell("Qty".into()), Primary),
            Type("2".into()),
            ENTER,
            Click(Cell("Price".into()), Primary),
            Type("12".into()),
            ENTER,
        ],
        Supply => {
            let task = &tasks[0];
            let link = Label(format!("Requires item · #{} {}", task.id, task.name));
            let linked = plan.procurement.items()[0]
                .details
                .required_by
                .contains(&task.id);
            vec![
                Click(Cell("BOM".into()), Secondary),
                click("Item information…"),
                Click(Field("Estimated Lead Time"), Primary),
                Type("1d".into()),
                if linked {
                    Point(link)
                } else {
                    Click(link, Primary)
                },
                Click(Label("Save item".into()), Primary),
            ]
        }
        Report => vec![
            click("New report…"),
            Type("Kit delivery".into()),
            click("Create report"),
        ],
        Preview => vec![click("Preview")],
        Explore(_) => match step.page {
            Page::Network => vec![
                click("Card layout"),
                click("By start day"),
                click("Dependency order"),
                CLOSE_MENU,
            ],
            Page::Sheet => vec![
                Click(Cell(person()), Secondary),
                click("Edit details"),
                Point(Text("Max units".into())),
                click("Cancel"),
            ],
            Page::TaskUsage => vec![
                click("Days"),
                click("Project start"),
                Point(Text("Actual".into())),
                Point(Text("Remaining".into())),
            ],
            Page::Team => vec![
                click("14 days"),
                click("7 days"),
                click("Prevent overallocations"),
            ],
            Page::Reports => vec![
                click("+ Page"),
                click("Add section"),
                click("Resource demand and capacity"),
            ],
            _ => vec![],
        },
    }
}
