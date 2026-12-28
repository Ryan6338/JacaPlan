use super::{App, Palette, ScheduleView, TaskId, WorkDuration, configure};
use eframe::egui::{self, Context, Event, Key, Modifiers, Shape};

mod collaboration;
mod desktop;
mod gantt;
mod master;
mod procurement;
mod project_records;
mod reports;
mod resource_picker;
mod resources;
mod selection;
mod workflow_navigation;

pub(super) const SAMPLE: &[u8] = include_bytes!("../examples/parallel-tracks.jplan");

pub(super) fn example_app() -> App {
    let session = jacaplan_formats::parse_native_session(SAMPLE).expect("valid example plan");
    let mut app = App::from_session(session);
    app.selected = Some(TaskId(2));
    app
}

pub(super) fn key(key: Key, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

pub(super) fn frame(app: &mut App, ctx: &Context, events: Vec<Event>) -> egui::FullOutput {
    frame_with_time(app, ctx, events, None)
}

fn frame_with_time(
    app: &mut App,
    ctx: &Context,
    events: Vec<Event>,
    time: Option<f64>,
) -> egui::FullOutput {
    let modifiers = events
        .iter()
        .find_map(|event| match event {
            Event::Key { modifiers, .. } => Some(*modifiers),
            _ => None,
        })
        .unwrap_or_default();
    ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1260.0, 780.0),
            )),
            events,
            modifiers,
            time,
            ..Default::default()
        },
        |ctx| app.draw(ctx, None),
    )
}

fn drag_table_rows(app: &mut App, ctx: &Context, source: &str, target: &str, after: bool) {
    ctx.enable_accesskit();
    let output = frame(app, ctx, vec![]);
    let tree = output.platform_output.accesskit_update.unwrap();
    let bounds = |label: &str| {
        tree.nodes
            .iter()
            .find_map(|(_, node)| {
                (node.label() == Some(label))
                    .then(|| node.bounds())
                    .flatten()
            })
            .unwrap_or_else(|| panic!("Missing reorder handle: {label}"))
    };
    let source = bounds(source);
    let target = bounds(target);
    let from = egui::pos2(
        ((source.x0 + source.x1) / 2.0) as f32,
        ((source.y0 + source.y1) / 2.0) as f32,
    );
    let to = egui::pos2(
        ((target.x0 + target.x1) / 2.0) as f32,
        (target.y0 + if after { 0.75 } else { 0.25 } * (target.y1 - target.y0)) as f32,
    );
    let button = |pos, pressed| Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    let original = app.session.plan().clone();
    frame(
        app,
        ctx,
        vec![Event::PointerMoved(from), button(from, true)],
    );
    frame(app, ctx, vec![Event::PointerMoved(to)]);
    assert_eq!(
        app.session.plan(),
        &original,
        "reordering commits only on drop"
    );
    frame(app, ctx, vec![button(to, false)]);
}

#[test]
fn row_reorder_packs_nonadjacent_backlog_selections_in_rank_order() {
    use egui::accesskit::Role;
    use jacaplan_core::{
        Command,
        backlog::{Details, Edit},
    };

    let ctx = Context::default();
    ctx.enable_accesskit();
    configure(&ctx);
    let mut app = App::new();
    for title in ["First item", "Second item", "Third item", "Fourth item"] {
        assert!(app.command(Command::Backlog(Edit::Add {
            details: Details {
                title: title.into(),
                ..Default::default()
            },
            block: None,
        })));
    }
    app.view = ScheduleView::Backlog;
    let original = app.session.plan().clone();
    for label in [
        "Move backlog item First item",
        "Move backlog item Third item",
    ] {
        let output = frame(&mut app, &ctx, vec![]);
        let tree = output.platform_output.accesskit_update.unwrap();
        let handle = tree
            .nodes
            .iter()
            .find_map(|(_, node)| {
                (node.label() == Some(label))
                    .then(|| node.bounds())
                    .flatten()
            })
            .unwrap();
        let y = (handle.y0 + handle.y1) / 2.0;
        let checkbox = tree
            .nodes
            .iter()
            .find_map(|(_, node)| {
                (node.role() == Role::CheckBox)
                    .then(|| node.bounds())
                    .flatten()
                    .filter(|rect| (rect.y0..=rect.y1).contains(&y))
            })
            .expect("selection checkbox for row");
        let point = egui::pos2(((checkbox.x0 + checkbox.x1) / 2.0) as f32, y as f32);
        let click = |pressed| Event::PointerButton {
            pos: point,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        frame(
            &mut app,
            &ctx,
            vec![Event::PointerMoved(point), click(true)],
        );
        frame(&mut app, &ctx, vec![click(false)]);
    }
    drag_table_rows(
        &mut app,
        &ctx,
        "Move backlog item First item",
        "Move backlog item Fourth item",
        true,
    );

    let ids = app
        .session
        .plan()
        .backlog
        .items()
        .iter()
        .map(|row| row.id.0)
        .collect::<Vec<_>>();
    assert_eq!(ids, [2, 4, 1, 3]);
    assert!(app.command(Command::Undo));
    assert_eq!(app.session.plan(), &original);
}

pub(super) fn open_project_menu(app: &mut App, ctx: &Context) {
    frame(app, ctx, vec![]);
    let pos = ctx
        .read_response(crate::menu::toolbar::project_menu_id())
        .expect("project menu button")
        .rect
        .center();
    let mouse = |pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(app, ctx, vec![Event::PointerMoved(pos), mouse(true)]);
    frame(app, ctx, vec![mouse(false)]);
    frame(app, ctx, vec![]);
}

pub(super) fn click_label(app: &mut App, ctx: &Context, label: &str) {
    click_label_at(app, ctx, label, 0);
}

fn click_insert(app: &mut App, ctx: &Context, label: &str, bottom: bool, height: f32) {
    let output = frame(app, ctx, vec![]);
    let mut pos = output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Text(t) if t.galley.job.text == label => Some(t.pos + t.galley.size() * 0.5),
            _ => None,
        })
        .unwrap_or_else(|| panic!("Missing cell {label}"));
    pos.y += (height / 2.0 - 2.0) * if bottom { 1.0 } else { -1.0 };
    let output = frame(app, ctx, vec![Event::PointerMoved(pos)]);
    let center = output
        .shapes
        .iter()
        .find_map(|s| match &s.shape {
            Shape::Circle(c)
                if (8.5..=9.5).contains(&c.radius) && (c.center.y - pos.y).abs() <= 5.0 =>
            {
                Some(c.center)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("Missing insert control near {label} at {pos:?}"));
    frame(app, ctx, vec![Event::PointerMoved(center)]);
    click_at(app, ctx, center, egui::PointerButton::Primary, 4);
}

fn right_click_at(app: &mut App, ctx: &Context, pos: egui::Pos2) {
    let pointer = |pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(app, ctx, vec![Event::PointerMoved(pos), pointer(true)]);
    frame(app, ctx, vec![pointer(false)]);
}

fn right_click_task(app: &mut App, ctx: &Context, id: TaskId) {
    let plan = app.session.plan();
    let name = plan.tasks[plan.index(id).unwrap()].name.clone();
    let output = frame(app, ctx, vec![]);
    let pos = output
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(text) if text.galley.job.text == name => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("Task {name} is visible"));
    right_click_at(app, ctx, pos);
}

fn workspace_refresh_fixture(
    remote: &super::EditorSnapshot,
) -> (
    super::EditorConnection,
    std::thread::JoinHandle<Vec<Vec<u8>>>,
) {
    use jacaplan_core::server_api::PresenceResponse;
    let heartbeat = PresenceResponse {
        access: remote.access,
        revision: remote.revision,
        participants: Vec::new(),
    };
    workspace_http_fixture([
        (
            "PUT",
            "/v1/projects/1/presence/controls",
            "200 OK",
            json_body(&heartbeat),
        ),
        ("GET", "/v1/projects/1/editor", "200 OK", json_body(remote)),
    ])
}

pub(super) fn json_body(value: &impl serde::Serialize) -> Vec<u8> {
    reqwest::blocking::Client::new()
        .put("http://127.0.0.1/")
        .json(value)
        .build()
        .unwrap()
        .body()
        .unwrap()
        .as_bytes()
        .unwrap()
        .to_vec()
}

pub(super) fn workspace_http_fixture<const N: usize>(
    replies: [(&'static str, &'static str, &'static str, Vec<u8>); N],
) -> (
    super::EditorConnection,
    std::thread::JoinHandle<Vec<Vec<u8>>>,
) {
    use super::EditorConnection;
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        thread,
        time::{Duration, Instant},
    };

    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let connection = EditorConnection {
        server: crate::server_client::Server::offline_test_at(listener.local_addr().unwrap()),
        project: "1".into(),
    };
    let server = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut requests = Vec::with_capacity(N);
        for (method, path, status, body) in replies {
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error)
                        if error.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        thread::sleep(Duration::from_millis(10))
                    }
                    Err(error) => panic!("{method} {path} was not received: {error}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut request = BufReader::new(&stream);
            let mut line = String::new();
            request.read_line(&mut line).unwrap();
            assert!(line.starts_with(&format!("{method} {path} ")));
            let mut length = 0;
            loop {
                line.clear();
                if request.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                if let Some((header, value)) = line.split_once(':')
                    && header.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap();
                }
            }
            let mut payload = vec![0; length];
            request.read_exact(&mut payload).unwrap();
            requests.push(payload);
            write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
            stream.write_all(&body).unwrap();
        }
        requests
    });

    (connection, server)
}

fn modal_presence_markers(
    app: &mut App,
    ctx: &Context,
    dialog: &str,
    targets: impl IntoIterator<Item = super::PresenceTarget>,
) -> usize {
    use super::{PresenceActivity, PresenceMode};
    use jacaplan_core::server_api::CollaboratorPresence;

    app.workspace.as_mut().unwrap().participants = targets
        .into_iter()
        .enumerate()
        .map(|(index, target)| CollaboratorPresence {
            session: format!("{index}"),
            display_name: format!("Collaborator {}", index + 1),
            activity: PresenceActivity {
                mode: PresenceMode::Editing,
                target: Some(target),
            },
        })
        .collect();
    let output = frame(app, ctx, vec![]);
    let dialog = ctx
        .memory(|memory| memory.area_rect(egui::Id::new(dialog)))
        .unwrap();
    let color = super::Palette::current(ctx).accent;
    output
        .shapes
        .iter()
        .filter(|shape| {
            matches!(&shape.shape, Shape::Circle(marker) if marker.radius == 2.7
            && marker.fill == color && dialog.contains_rect(shape.clip_rect))
        })
        .count()
}

pub(super) fn click_label_at(app: &mut App, ctx: &Context, label: &str, occurrence: usize) {
    click_label_with_button(app, ctx, label, occurrence, egui::PointerButton::Primary);
}

pub(super) fn right_click_label(app: &mut App, ctx: &Context, label: &str) {
    click_label_with_button(app, ctx, label, 0, egui::PointerButton::Secondary);
}

fn click_label_with_button(
    app: &mut App,
    ctx: &Context,
    label: &str,
    occurrence: usize,
    button: egui::PointerButton,
) {
    let output = frame(app, ctx, vec![]);
    let pos = output
        .shapes
        .iter()
        .filter_map(|item| match &item.shape {
            Shape::Text(shape) if shape.galley.job.text == label => {
                Some(shape.pos + shape.galley.size() * 0.5)
            }
            _ => None,
        })
        .nth(occurrence)
        .unwrap_or_else(|| panic!("{label} is visible"));
    click_at(app, ctx, pos, button, 8);
}

pub(super) fn click_at(
    app: &mut App,
    ctx: &Context,
    pos: egui::Pos2,
    button: egui::PointerButton,
    settle_frames: usize,
) {
    let mouse = |pressed| Event::PointerButton {
        pos,
        button,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(app, ctx, vec![Event::PointerMoved(pos), mouse(true)]);
    frame(app, ctx, vec![mouse(false)]);
    for _ in 0..settle_frames {
        frame(app, ctx, vec![]);
    }
}

fn scroll_report_inspector(app: &mut App, ctx: &Context, delta: f32) {
    frame(
        app,
        ctx,
        vec![
            Event::PointerMoved(egui::pos2(1160.0, 585.0)),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, delta),
                modifiers: Modifiers::NONE,
            },
        ],
    );
    for _ in 0..8 {
        frame(app, ctx, vec![]);
    }
}

fn scroll_to_report_control(app: &mut App, ctx: &Context, label: &str) {
    for _ in 0..20 {
        if frame(app, ctx, vec![])
            .shapes
            .iter()
            .any(|item| match &item.shape {
                Shape::Text(shape) if shape.galley.job.text == label => {
                    shape.pos.x > 1000.0
                        && item
                            .clip_rect
                            .contains(shape.pos + shape.galley.size() * 0.5)
                }
                _ => false,
            })
        {
            return;
        }
        scroll_report_inspector(app, ctx, -85.0);
    }
    panic!("{label} is visible in the report inspector");
}

fn add_time_block_in_desktop(app: &mut App, ctx: &Context, name: &str) -> jacaplan_core::TaskId {
    frame(app, ctx, vec![]);
    right_click_at(app, ctx, egui::pos2(1010.0, 540.0));
    let output = frame(app, ctx, vec![]);
    assert!(
        output
            .shapes
            .iter()
            .any(|shape| matches!(&shape.shape, Shape::Text(text)
        if text.galley.job.text == "Add time block…")),
        "Blank menu was missing in {}",
        if app.view == ScheduleView::Network {
            "Network"
        } else {
            "Gantt"
        }
    );
    click_label(app, ctx, "Add time block…");
    frame(app, ctx, vec![Event::Text(name.into())]);
    click_label_at(app, ctx, "Add time block", 1);
    let id = app.selected.expect("created time block is selected");
    assert!(app.session.plan().backlog.blocks().contains(&id));
    id
}

fn report_canvas_text(app: &mut App, ctx: &Context, label: &str) -> egui::Pos2 {
    let output = frame(app, ctx, vec![]);
    let paper = output
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Rect(shape)
                if shape.fill == egui::Color32::WHITE
                    && shape.rect.width() > 400.0
                    && shape.rect.height() > 250.0 =>
            {
                Some(shape.rect)
            }
            _ => None,
        })
        .expect("report canvas");
    output
        .shapes
        .iter()
        .rev()
        .find_map(|item| match &item.shape {
            Shape::Text(shape) if shape.galley.job.text == label && paper.contains(shape.pos) => {
                Some(shape.pos + shape.galley.size() * 0.5)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("Canvas text {label} is visible"))
}

fn report_pointer_button(pos: egui::Pos2, pressed: bool) -> Event {
    Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    }
}

fn click_report_canvas_text(app: &mut App, ctx: &Context, label: &str) {
    let pos = report_canvas_text(app, ctx, label);
    frame(
        app,
        ctx,
        vec![Event::PointerMoved(pos), report_pointer_button(pos, true)],
    );
    frame(app, ctx, vec![report_pointer_button(pos, false)]);
}

fn drag_report_item(app: &mut App, ctx: &Context, from: egui::Pos2, to: egui::Pos2) {
    frame(app, ctx, vec![Event::PointerMoved(from)]);
    frame(app, ctx, vec![report_pointer_button(from, true)]);
    frame(app, ctx, vec![Event::PointerMoved(from.lerp(to, 0.5))]);
    frame(app, ctx, vec![Event::PointerMoved(to)]);
    frame(app, ctx, vec![report_pointer_button(to, false)]);
}

fn task_grid_and_bars(output: &egui::FullOutput, task: &str) -> (Vec<String>, Vec<f32>) {
    let y = output
        .shapes
        .iter()
        .filter_map(|item| match &item.shape {
            Shape::Text(shape) if shape.galley.job.text == task => Some(shape.pos.y),
            _ => None,
        })
        .next()
        .expect("task text rendered");
    let labels = output
        .shapes
        .iter()
        .filter_map(|item| match &item.shape {
            Shape::Text(shape) if (shape.pos.y - y).abs() < 15.0 => {
                Some(shape.galley.job.text.clone())
            }
            _ => None,
        })
        .collect();
    let bars = output
        .shapes
        .iter()
        .filter_map(|item| match &item.shape {
            Shape::Rect(shape)
                if shape.fill == Palette::LIGHT.critical
                    && (shape.rect.center().y - (y + 8.0)).abs() < 5.0 =>
            {
                Some(shape.rect.min.x)
            }
            _ => None,
        })
        .collect();
    (labels, bars)
}

#[test]
fn task_labels_follow_renames_and_fall_back_to_the_missing_id() {
    let mut plan = example_app().session.plan().clone();
    let id = TaskId(2);
    assert_eq!(crate::task_name(&plan, id), "Task A · Bench setup");
    assert_eq!(crate::task_name(&plan, TaskId(999)), "Task #999");
    let index = plan.index(id).unwrap();
    plan.tasks[index].name = "Renamed".into();
    assert_eq!(crate::task_name(&plan, id), "Renamed");
}
