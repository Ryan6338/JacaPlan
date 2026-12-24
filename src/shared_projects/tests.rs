use std::{
    thread,
    time::{Duration, Instant},
};

use eframe::egui::{self, Context, Event, Key, Modifiers, Shape, ViewportId};
use jacaplan_core::server_api::{
    Account, AccountProfile, AddServerUser, DeleteProject, FindProjectPerson, PersonLookup,
    ProjectAccess, ProjectPerson, ServerRole, ServerUser, SetProjectAccess, TeamCapacity, TeamLoad,
    TeamOverallocation, TeamResource,
};
use jacaplan_core::{Resource, ResourceId, ResourceKind};

use crate::{
    App,
    tests::{click_label, frame, json_body, key, workspace_http_fixture},
};

use super::{ProjectSummary, Server};

fn sign_in(app: &App, server: Server, account: Account) {
    let mut state = app.shared_projects.state.lock();
    state.server = Some(server);
    state.account = Some(account);
}

#[test]
fn shared_projects_accepts_input_and_closes_while_the_editor_is_idle() {
    let ctx = Context::default();
    crate::configure(&ctx);
    ctx.set_embed_viewports(false);
    let mut app = App::new();
    let local_plan = app.session.plan().clone();
    app.shared_projects.open();
    let root = frame(&mut app, &ctx, vec![]);
    let id = crate::popup::SHARED_PROJECTS.id();
    let popup = &root.viewport_output[&id];
    assert_eq!(popup.parent, ViewportId::ROOT);
    assert!(popup.class == egui::ViewportClass::Deferred);
    let draw = popup.viewport_ui_cb.as_ref().unwrap();
    let mut child_frame = |focused, events, close| {
        let mut input = egui::RawInput {
            viewport_id: id,
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(780.0, 625.0),
            )),
            focused,
            events,
            ..Default::default()
        };
        let info = input.viewports.entry(id).or_default();
        info.parent = Some(ViewportId::ROOT);
        info.focused = Some(focused);
        if close {
            info.events.push(egui::ViewportEvent::Close);
        }
        eframe::App::raw_input_hook(&mut app, &ctx, &mut input);
        ctx.run(input, |ctx| {
            draw(ctx);
            if !focused {
                assert!(ctx.memory(|memory| memory.focused().is_none()));
            }
        })
    };
    // The compositor may activate the window after its first frame.
    child_frame(false, vec![], false);
    child_frame(true, vec![Event::Text("https://".into())], false);
    child_frame(
        true,
        vec![Event::Paste("projects.example.com".into())],
        false,
    );
    let closing = child_frame(true, vec![], true);
    assert_eq!(
        app.shared_projects.state.lock().login.address,
        "https://projects.example.com"
    );
    assert!(!app.shared_projects.is_open());
    assert!(
        !closing.viewport_output[&ViewportId::ROOT]
            .commands
            .contains(&egui::ViewportCommand::Close)
    );
    let root = frame(&mut app, &ctx, vec![]);
    assert!(!root.viewport_output.contains_key(&id));
    assert_eq!(app.session.plan(), &local_plan);
}

#[test]
fn shared_projects_find_and_grant_access_without_an_account_id() {
    let owner = account("owner-fixture-id", "Morgan Example", "morgan@example.com");
    let person = account(
        "teammate-fixture-id",
        "Taylor Example",
        "taylor@example.com",
    );
    let owner_entry = ProjectPerson {
        account: owner.clone(),
        access: Some(ProjectAccess::OWNER),
        owner: true,
    };
    let candidate = ProjectPerson {
        account: person.clone(),
        access: None,
        owner: false,
    };
    let grant = ProjectAccess {
        tasks: ProjectAccess::OWNER.tasks,
        ..Default::default()
    };
    let project = ProjectSummary {
        id: "1".into(),
        name: "North plan".into(),
        access: ProjectAccess::OWNER,
        can_delete: false,
    };
    let (connection, requests) = workspace_http_fixture([
        (
            "GET",
            "/v1/projects/1/access",
            "200 OK",
            json_body(&vec![owner_entry.clone()]),
        ),
        (
            "POST",
            "/v1/projects/1/access/lookup",
            "200 OK",
            json_body(&PersonLookup::Found(candidate.clone())),
        ),
        ("PUT", "/v1/projects/1/access", "204 No Content", vec![]),
        (
            "GET",
            "/v1/projects/1/access",
            "200 OK",
            json_body(&vec![
                owner_entry,
                ProjectPerson {
                    access: Some(grant),
                    ..candidate
                },
            ]),
        ),
    ]);
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = App::new();
    let local_plan = app.session.plan().clone();
    sign_in(&app, connection.server, owner);
    app.shared_projects
        .state
        .lock()
        .replace_projects(vec![project]);
    app.shared_projects.open();
    frame(&mut app, &ctx, vec![]);
    let picker = frame(&mut app, &ctx, vec![]);
    assert!(picker.shapes.iter().any(|shape| {
        matches!(&shape.shape, Shape::Text(text) if text.galley.job.text == "Open project")
    }));
    assert!(!picker.shapes.iter().any(|shape| {
        matches!(&shape.shape, Shape::Text(text) if text.galley.job.text == "Project details")
    }));
    click_label(&mut app, &ctx, "Manage access");
    wait_for_request(&mut app, &ctx);
    click_label(&mut app, &ctx, "name@example.com");
    frame(
        &mut app,
        &ctx,
        vec![Event::Text("taylor@example.com".into())],
    );
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    wait_for_request(&mut app, &ctx);
    click_label(&mut app, &ctx, "Edit Tasks");
    click_label(&mut app, &ctx, "Grant access");
    wait_for_request(&mut app, &ctx);
    let output = frame(&mut app, &ctx, vec![]);
    let visible_texts: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            Shape::Text(text) => Some(text.galley.job.text.as_str()),
            _ => None,
        })
        .collect();
    assert!(visible_texts.contains(&"Taylor Example · taylor@example.com"));
    assert!(!visible_texts.iter().any(|label| {
        matches!(
            *label,
            "Open in editor" | "Reload project" | "Export project…"
        )
    }));
    assert!(
        !visible_texts
            .iter()
            .any(|label| label.contains("fixture-id"))
    );
    assert_eq!(app.session.plan(), &local_plan);

    let requests = requests.join().unwrap();
    assert_eq!(
        requests[1],
        json_body(&FindProjectPerson {
            sign_in: "taylor@example.com".into()
        })
    );
    assert_eq!(
        requests[2],
        json_body(&SetProjectAccess {
            account: person.id,
            access: Some(grant)
        })
    );
}

fn account(id: &str, name: &str, sign_in: &str) -> Account {
    Account {
        id: id.into(),
        role: Default::default(),
        profile: AccountProfile {
            name: Some(name.into()),
            sign_in: Some(sign_in.into()),
        },
    }
}

#[test]
fn shared_visits_follow_the_account_and_permissions_across_sessions() {
    use crate::{EditorConnection, EditorSnapshot, workspace::AppliedSnapshot};
    let directory = tempfile::tempdir().unwrap();
    let mut app = App::new();
    app.visits_dir = Some(directory.path().to_owned());
    let ctx = Context::default();
    let mut snapshot = EditorSnapshot {
        revision: 1,
        access: ProjectAccess::OWNER,
        plan: app.saved.clone(),
    };
    let mut open = |user: &str, token: &str, snapshot: &EditorSnapshot| {
        let server = Server::offline_test().with_test_token(token.into());
        sign_in(&app, server.clone(), account(user, user, ""));
        assert!(app.open_workspace(
            &ctx,
            EditorConnection {
                server,
                project: "1".into()
            },
            snapshot.clone(),
        ));
        app.earlier_visits.len()
    };
    assert_eq!(open("alice", "first", &snapshot), 0);
    assert_eq!(open("bob", "second", &snapshot), 0);
    assert_eq!(open("alice", "third", &snapshot), 1);
    snapshot.access.resources.read = false;
    snapshot.access.resources.edit = false;
    assert_eq!(open("alice", "third", &snapshot), 0);
    assert_eq!(open("alice", "third", &snapshot), 1);
    app.visit_summary = Some(crate::access_history::VisitSummary::new(
        &app.earlier_visits,
        &app.session,
    ));
    let previous_access = snapshot.access;
    snapshot.access = ProjectAccess::default();
    app.apply_workspace_snapshot(
        AppliedSnapshot {
            snapshot,
            submitted: None,
        },
        previous_access,
    );
    assert!(app.earlier_visits.is_empty());
    assert!(app.visit_summary.is_none());
}

#[test]
fn shared_project_delete_sends_only_the_exact_confirmed_name() {
    let project = ProjectSummary {
        id: "1".into(),
        name: "North plan".into(),
        access: ProjectAccess::OWNER,
        can_delete: true,
    };
    let (connection, requests) =
        workspace_http_fixture([("DELETE", "/v1/projects/1", "204 No Content", vec![])]);
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = App::new();
    let local_plan = app.session.plan().clone();
    app.shared_projects.state.lock().server = Some(connection.server);
    app.shared_projects
        .state
        .lock()
        .replace_projects(vec![project]);
    app.shared_projects.open();
    frame(&mut app, &ctx, vec![]);
    click_label(&mut app, &ctx, "Delete project…");
    frame(&mut app, &ctx, vec![Event::Text("north plan".into())]);
    click_label(&mut app, &ctx, "Delete project permanently");
    assert!(app.shared_projects.state.lock().result.is_none());
    assert_eq!(app.shared_projects.state.lock().projects.len(), 1);
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.shared_projects.is_open());
    assert!(
        app.shared_projects
            .state
            .lock()
            .delete_confirmation
            .is_none()
    );

    click_label(&mut app, &ctx, "Delete project…");
    frame(&mut app, &ctx, vec![Event::Text("North plan".into())]);
    click_label(&mut app, &ctx, "Delete project permanently");
    wait_for_request(&mut app, &ctx);
    assert!(app.shared_projects.state.lock().projects.is_empty());
    assert_eq!(app.session.plan(), &local_plan);
    assert_eq!(
        requests.join().unwrap()[0],
        json_body(&DeleteProject {
            name: "North plan".into()
        }),
    );
}

#[test]
fn server_admin_can_add_a_pending_user_by_work_email() {
    let admin = Account {
        role: ServerRole::Admin,
        ..account("server-admin", "Morgan Example", "morgan@example.com")
    };
    let pending = ServerUser {
        id: 9,
        email: Some("new@example.com".into()),
        name: None,
        role: ServerRole::User,
        pending: true,
    };
    let (connection, requests) = workspace_http_fixture([
        ("GET", "/v1/account", "200 OK", json_body(&admin)),
        (
            "GET",
            "/v1/users",
            "200 OK",
            json_body(&Vec::<ServerUser>::new()),
        ),
        ("POST", "/v1/users", "201 Created", vec![]),
        ("GET", "/v1/account", "200 OK", json_body(&admin)),
        ("GET", "/v1/users", "200 OK", json_body(&vec![pending])),
    ]);
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = App::new();
    sign_in(&app, connection.server, admin);
    app.shared_projects.open();
    frame(&mut app, &ctx, vec![]);
    click_label(&mut app, &ctx, "Server users…");
    wait_for_request(&mut app, &ctx);
    click_label(&mut app, &ctx, "name@example.com");
    frame(&mut app, &ctx, vec![Event::Text("new@example.com".into())]);
    click_label(&mut app, &ctx, "Add user");
    wait_for_request(&mut app, &ctx);
    let output = frame(&mut app, &ctx, vec![]);
    assert!(output.shapes.iter().any(|shape| {
        matches!(&shape.shape, Shape::Text(text)
            if text.galley.job.text == "new@example.com · User · Awaiting first sign-in")
    }));
    let received = requests.join().unwrap();
    assert_eq!(
        received[2],
        json_body(&AddServerUser {
            email: "new@example.com".into(),
            role: ServerRole::User
        })
    );
}

#[test]
fn team_pool_can_create_a_resource_and_show_its_capacity_conflicts() {
    let admin = Account {
        role: ServerRole::Admin,
        ..account("server-admin", "Morgan Example", "morgan@example.com")
    };
    let member = ServerUser {
        id: 9,
        email: Some("casey@example.com".into()),
        name: Some("Casey Example".into()),
        role: ServerRole::User,
        pending: false,
    };
    let resource = TeamResource {
        resource: Resource::new(ResourceId(3), "Robotics engineer", ResourceKind::Work),
        member: Some(member.id),
        active: true,
        calendar: None,
        revision: 0,
    };
    let day = chrono::Local::now().date_naive();
    let private_load = TeamLoad {
        start: day.and_hms_opt(13, 0, 0).unwrap(),
        finish: day.and_hms_opt(17, 0, 0).unwrap(),
        units: 5_000,
        capacity: 10_000,
    };
    let capacity = TeamCapacity {
        unresolved_reservations: 0,
        resource: resource.clone(),
        bookings: vec![],
        load: vec![private_load.clone()],
        overallocations: vec![TeamOverallocation {
            start: day.and_hms_opt(8, 0, 0).unwrap(),
            finish: day.and_hms_opt(12, 0, 0).unwrap(),
            units: 15_000,
            capacity: 10_000,
        }],
    };
    let (connection, requests) = workspace_http_fixture([
        ("GET", "/v1/team-pool", "200 OK", b"[]".to_vec()),
        ("GET", "/v1/users", "200 OK", json_body(&vec![member])),
        ("POST", "/v1/team-pool", "201 Created", json_body(&resource)),
        (
            "GET",
            "/v1/team-pool/capacity",
            "200 OK",
            json_body(&vec![capacity]),
        ),
    ]);
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = App::new();
    sign_in(&app, connection.server, admin);
    app.shared_projects.open();
    frame(&mut app, &ctx, vec![]);
    click_label(&mut app, &ctx, "Team pool");
    wait_for_request(&mut app, &ctx);
    click_label(&mut app, &ctx, "Add team resource");
    wait_for_request(&mut app, &ctx);
    frame(
        &mut app,
        &ctx,
        vec![Event::Text("Robotics engineer".into())],
    );
    click_label(&mut app, &ctx, "No sign-in account");
    click_label(&mut app, &ctx, "Casey Example · casey@example.com");
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(has_visible_text(&mut app, &ctx, "Save Changes?"));
    click_label(&mut app, &ctx, "Keep editing");
    assert!(has_visible_text(&mut app, &ctx, "Robotics engineer"));
    click_label(&mut app, &ctx, "Save resource");
    wait_for_request(&mut app, &ctx);
    assert!(has_visible_text(&mut app, &ctx, "Robotics engineer"));
    click_label(&mut app, &ctx, "Capacity");
    wait_for_request(&mut app, &ctx);
    assert!(has_visible_text(&mut app, &ctx, "1 overallocation"));
    click_label(&mut app, &ctx, "Load");
    let locale = crate::locale::get();
    assert!(has_visible_text(
        &mut app,
        &ctx,
        &format!(
            "{} to {} · 50.00% assigned / 100.00% available",
            locale.date_time(private_load.start),
            locale.date_time(private_load.finish),
        ),
    ));

    let mut draft = resource;
    draft.resource.id = ResourceId(0);
    assert_eq!(requests.join().unwrap()[2], json_body(&draft));
}

#[test]
fn team_pool_conflict_keeps_unsaved_resource_changes_visible() {
    let admin = Account {
        role: ServerRole::Admin,
        ..account("server-admin", "Morgan Example", "morgan@example.com")
    };
    let base = TeamResource {
        resource: Resource::new(ResourceId(3), "Controls engineer", ResourceKind::Work),
        revision: 4,
        member: None,
        active: true,
        calendar: None,
    };
    let mut latest = base.clone();
    latest.revision += 1;
    latest.resource.name = "Controls lead".into();
    let (connection, requests) = workspace_http_fixture([
        (
            "GET",
            "/v1/team-pool",
            "200 OK",
            json_body(&vec![base.clone()]),
        ),
        ("GET", "/v1/users", "200 OK", b"[]".to_vec()),
        (
            "PUT",
            "/v1/team-pool/3",
            "409 Conflict",
            br#"{"code":"team_resource_conflict"}"#.to_vec(),
        ),
        ("GET", "/v1/team-pool", "200 OK", json_body(&vec![latest])),
    ]);
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = App::new();
    sign_in(&app, connection.server, admin);
    app.shared_projects.open();
    frame(&mut app, &ctx, vec![]);
    click_label(&mut app, &ctx, "Team pool");
    wait_for_request(&mut app, &ctx);
    click_label(&mut app, &ctx, "Edit");
    wait_for_request(&mut app, &ctx);
    frame(
        &mut app,
        &ctx,
        vec![
            key(Key::A, Modifiers::COMMAND),
            Event::Text("Draft engineer".into()),
        ],
    );
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(has_visible_text(&mut app, &ctx, "Save Changes?"));
    click_label(&mut app, &ctx, "Save");
    wait_for_request(&mut app, &ctx);
    assert!(app.shared_projects.is_open());
    assert!(has_visible_text(
        &mut app,
        &ctx,
        crate::server_client::TEAM_RESOURCE_CONFLICT
    ));
    assert!(has_visible_text(&mut app, &ctx, "Draft engineer"));
    assert!(has_visible_text(&mut app, &ctx, "Controls lead"));
    click_label(&mut app, &ctx, "Discard draft and load current settings");
    assert!(!has_visible_text(&mut app, &ctx, "Draft engineer"));
    assert!(!has_visible_text(
        &mut app,
        &ctx,
        crate::server_client::TEAM_RESOURCE_CONFLICT
    ));

    let mut draft = base;
    draft.resource.name = "Draft engineer".into();
    assert_eq!(requests.join().unwrap()[2], json_body(&draft));
}

#[test]
#[ignore = "requires the disposable JacaPlan Server desktop_workspace_live_fixture"]
fn live_desktop_can_assign_from_the_team_pool() {
    use crate::desktop_fixture::{LiveFixture, PROJECT_NAME, TASK_NAME};
    use jacaplan_core::server_api::EditorSnapshot;

    let fixture = LiveFixture::load();
    let project = &fixture.project;
    let task = fixture.task;
    let admin = &fixture.admin;
    let accounts: Vec<ServerUser> = admin.get("/users").unwrap();
    let person = accounts
        .iter()
        .find(|account| account.id == fixture.member_id)
        .unwrap();
    let name = person.name.as_deref().unwrap();
    let person_label = match person.email.as_deref() {
        Some(email) if email != name => format!("{name} · {email}"),
        _ => name.to_owned(),
    };
    let task_path = format!("/projects/{project}/editor");

    let admin_ctx = Context::default();
    crate::configure(&admin_ctx);
    let mut planner = App::new();
    sign_in(&planner, admin.clone(), admin.get("/account").unwrap());
    let projects: Vec<ProjectSummary> = admin.get("/projects").unwrap();
    let verification = projects
        .into_iter()
        .find(|entry| &entry.id == project)
        .unwrap();
    assert_eq!(verification.name, PROJECT_NAME);
    planner
        .shared_projects
        .state
        .lock()
        .replace_projects(vec![verification]);
    planner.shared_projects.open();
    frame(&mut planner, &admin_ctx, vec![]);
    click_label(&mut planner, &admin_ctx, "Team pool");
    wait_for_request(&mut planner, &admin_ctx);
    click_label(&mut planner, &admin_ctx, "Add team resource");
    wait_for_request(&mut planner, &admin_ctx);
    let resource_name = "Casey verification";
    frame(
        &mut planner,
        &admin_ctx,
        vec![Event::Text(resource_name.into())],
    );
    click_label(&mut planner, &admin_ctx, "No sign-in account");
    click_label(&mut planner, &admin_ctx, &person_label);
    click_label(&mut planner, &admin_ctx, "Save resource");
    wait_for_request(&mut planner, &admin_ctx);
    assert!(has_visible_text(&mut planner, &admin_ctx, resource_name));

    click_label(&mut planner, &admin_ctx, "Projects");
    click_label(&mut planner, &admin_ctx, "Open project");
    wait_for_request(&mut planner, &admin_ctx);
    planner.workspace.as_mut().unwrap().defer_test_heartbeat();
    click_label(&mut planner, &admin_ctx, TASK_NAME);
    frame(
        &mut planner,
        &admin_ctx,
        vec![key(Key::Enter, Modifiers::ALT)],
    );
    click_label(&mut planner, &admin_ctx, "Assignments");
    click_label(&mut planner, &admin_ctx, "Assign resources");
    click_label(&mut planner, &admin_ctx, "+ Assign resource");
    let option_label = format!("{resource_name} · Team pool");
    wait_until(|| has_visible_text(&mut planner, &admin_ctx, &option_label));
    click_label(&mut planner, &admin_ctx, &option_label);
    click_label(&mut planner, &admin_ctx, "Save changes");
    let assigned = |plan: &jacaplan_core::Plan| {
        plan.assignment_settings(task).assignments.keys().any(|id| {
            plan.resources
                .pool
                .get(id)
                .is_some_and(|entry| entry.name == resource_name)
        })
    };
    wait_until(|| {
        frame(&mut planner, &admin_ctx, vec![]);
        assigned(planner.session.plan())
    });
    let scheduled: EditorSnapshot = admin.get(&task_path).unwrap();
    assert!(assigned(&scheduled.plan));
}

fn has_visible_text(app: &mut App, ctx: &Context, expected: &str) -> bool {
    frame(app, ctx, vec![])
        .shapes
        .iter()
        .any(|shape| matches!(&shape.shape, Shape::Text(text) if text.galley.job.text == expected))
}

fn wait_until(mut condition: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !condition() {
        assert!(
            Instant::now() < deadline,
            "The expected UI state did not appear"
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn wait_for_request(app: &mut App, ctx: &egui::Context) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.shared_projects.state.lock().result.is_some() {
        assert!(
            Instant::now() < deadline,
            "The project server request did not finish"
        );
        thread::sleep(Duration::from_millis(5));
        frame(app, ctx, vec![]);
    }
}
