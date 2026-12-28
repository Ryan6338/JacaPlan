//! Targets are resolved against the current frame of the planner. No screen
//! coordinates or assumptions about the user's task IDs are recorded here.
use crate::walkthrough::{App, Column, Exercise::*, Page, Step, exercises::worker};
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
    ClickSubmenuItem(Target),
    Drag(Target, Target),
    Keypress(Key),
    Type(String),
}

pub(super) fn report_buttons() -> [Target; 2] {
    ["Preview", "Export PDF…"].map(|label| Target::Text(label.into()))
}

pub(super) fn script(app: &App, step: &Step) -> Vec<Action> {
    use Action::*;
    use Target::*;
    let plan = app.session.plan();
    let tasks = &plan.tasks;
    let person = || plan.resources.pool[&worker(plan).unwrap()].name.clone();
    let click = |label: &'static str| Click(Text(label.into()), Primary);
    const ENTER: Action = Keypress(Key::Enter);
    // The active tab dismisses a menu without changing the view. A tall
    // popup can cover its own opener in a small window.
    let close_menu = || click(step.page.label());
    let type_in = |label, value: &str| vec![click(label), Type(value.into()), ENTER];
    let task_cell = |row: usize, column| {
        let column = crate::board::grid_column(&app.board_layout.view, column);
        Widget(crate::board::gantt_cell_id(tasks[row].id, column))
    };
    match step.exercise {
        FirstTask => type_in("New task name", "Prepare kit"),
        SecondTask => type_in("New task name", "Check kit"),
        EntryColumns => vec![
            click("Columns"),
            Point(Text("Presaved".into())),
            ClickSubmenuItem(Text("Entry".into())),
        ],
        Link | Connect => {
            let row = if step.exercise == Link { 1 } else { 2 };
            vec![
                Point(task_cell(row, Column::Predecessors)),
                Click(task_cell(row, Column::Predecessors), Primary),
                Type(tasks[row - 1].id.to_string()),
                ENTER,
            ]
        }
        Milestone if tasks.len() >= 3 => vec![
            Point(task_cell(2, Column::Duration)),
            Click(task_cell(2, Column::Duration), Primary),
            Type("0d".into()),
            ENTER,
        ],
        Milestone => vec![
            click("New task name"),
            Type("Kit ready".into()),
            Click(Widget(Id::new(("new-gantt-task", 2usize))), Primary),
            Type("0d".into()),
            ENTER,
        ],
        Baseline => vec![click("Baseline"), click("Set baseline")],
        Delay => vec![
            Point(task_cell(0, Column::Duration)),
            Click(task_cell(0, Column::Duration), Primary),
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
            close_menu(),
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
        Durations => vec![click("Calendar format"), click("Duration"), close_menu()],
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
        Preview => {
            let [preview, export] = report_buttons();
            // Show the sharing control without opening the system save dialog.
            vec![Click(preview, Primary), Point(export)]
        }
        Explore(_) => match step.page {
            Page::Network => vec![
                click("Card layout"),
                click("By start day"),
                click("Dependency order"),
                close_menu(),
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
