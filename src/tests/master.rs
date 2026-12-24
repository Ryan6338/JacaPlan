use super::*;

#[test]
fn master_network_shows_external_cards_and_opens_the_source_task() {
    use jacaplan_core::Command;
    use jacaplan_core::master::{ExternalLink, TaskRef};
    use jacaplan_formats::{master, save_native};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = App::new();
    let directory = tempfile::tempdir().unwrap();
    let start = app.session.plan().start;
    for (name, task) in [("Design", "Approve design"), ("Delivery", "Release kit")] {
        let mut session = crate::Session::new(crate::Plan::new(name, start)).unwrap();
        session
            .execute(Command::Add {
                after: None,
                name: task.into(),
                duration: WorkDuration::DAY,
                predecessors: vec![],
            })
            .unwrap();
        save_native(
            &directory.path().join(format!("{name}.jplan")),
            session.plan(),
        )
        .unwrap();
    }
    let mut master_file = master::MasterFile::new("Program");
    let design = master_file.add_project("Design.jplan".into()).unwrap();
    let delivery = master_file.add_project("Delivery.jplan".into()).unwrap();
    master_file.links.push(ExternalLink {
        predecessor: TaskRef {
            project: design.into(),
            task: TaskId(1),
        },
        successor: TaskRef {
            project: delivery.into(),
            task: TaskId(1),
        },
        link: Default::default(),
    });
    let path = directory.path().join("Program.jmaster");
    master::save(&path, &master_file, None).unwrap();
    app.open(path);
    click_label(&mut app, &ctx, "Network");
    let output = frame(&mut app, &ctx, vec![]);
    let external = output
        .shapes
        .iter()
        .find_map(|item| match &item.shape {
            Shape::Text(text) if text.galley.job.text == "Release kit · Delivery" => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .unwrap();
    for _ in 0..2 {
        for pressed in [true, false] {
            frame(
                &mut app,
                &ctx,
                vec![
                    Event::PointerMoved(external),
                    Event::PointerButton {
                        pos: external,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
    }
    assert!(!app.master_visible);
    assert_eq!(app.session.plan().name, "Delivery");
    assert_eq!(app.selected, Some(TaskId(1)));
}

#[test]
fn master_view_opens_a_task_for_editing_in_its_linked_source() {
    use jacaplan_formats::{master, save_native};
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("linked.jplan");
    let mut linked = app.session.plan().clone();
    linked.tasks[1].name = "Linked work".into();
    save_native(&source, &linked).unwrap();
    let mut master = master::MasterFile::new("Program");
    master.add_project("linked.jplan".into()).unwrap();
    let path = directory.path().join("program.jmaster");
    master::save(&path, &master, None).unwrap();
    app.open(path);
    assert!(app.master_visible);
    click_label(&mut app, &ctx, "Linked work");
    click_label(&mut app, &ctx, "Task information…");
    assert!(!app.master_visible);
    assert_eq!(app.path, Some(source.canonicalize().unwrap()));
    assert!(app.task_information.is_some());
    assert_eq!(app.selected, Some(crate::TaskId(2)));
}

#[test]
fn nested_master_outline_can_open_its_child_and_return_to_a_linked_task() {
    use jacaplan_formats::{master, save_native};
    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("build.jplan");
    let mut plan = app.session.plan().clone();
    plan.name = "Cell build".into();
    plan.tasks[1].name = "Assemble housing".into();
    save_native(&source, &plan).unwrap();
    let mut child = master::MasterFile::new("Fabrication");
    child.add_project("build.jplan".into()).unwrap();
    master::save(&directory.path().join("fabrication.jmaster"), &child, None).unwrap();
    let mut root = master::MasterFile::new("Program");
    root.add_project("fabrication.jmaster".into()).unwrap();
    let pool = jacaplan_core::Plan::new("Program crew", plan.start);
    save_native(&directory.path().join("pool.jplan"), &pool).unwrap();
    root.pool = Some("pool.jplan".into());
    let path = directory.path().join("program.jmaster");
    master::save(&path, &root, None).unwrap();
    app.open(path);
    click_label(&mut app, &ctx, "Open nested master");
    click_label(&mut app, &ctx, "Resource pool");
    let output = frame(&mut app, &ctx, vec![]);
    assert!(
        output
            .shapes
            .iter()
            .any(|item| matches!(&item.shape, Shape::Text(text)
        if text.galley.job.text == "From parent master"))
    );
    click_label(&mut app, &ctx, "Parent master");
    click_label(&mut app, &ctx, "Cell build");
    click_label(&mut app, &ctx, "Assemble housing");
    click_label(&mut app, &ctx, "Task information…");
    assert!(!app.master_visible);
    assert_eq!(app.path, Some(source.canonicalize().unwrap()));
    assert!(app.task_information.is_some());
    assert_eq!(app.selected, Some(crate::TaskId(2)));
}

#[test]
fn master_grid_edits_with_keyboard_and_saves_to_the_linked_plan() {
    use jacaplan_formats::{master, open_native, save_native};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("linked.jplan");
    let mut plan = app.session.plan().clone();
    plan.tasks[1].name = "Original task".into();
    save_native(&source, &plan).unwrap();
    app.open(source.clone());
    let mut file = master::MasterFile::new("Program");
    file.add_project("linked.jplan".into()).unwrap();
    let path = directory.path().join("master.jmaster");
    master::save(&path, &file, None).unwrap();
    app.open(path.clone());

    click_label(&mut app, &ctx, "Original task");
    frame(&mut app, &ctx, vec![Event::Text("Revised task".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(open_native(&source).unwrap(), plan);

    click_label(&mut app, &ctx, "Undo");
    click_label(&mut app, &ctx, "Original task");
    click_label(&mut app, &ctx, "Redo");
    click_label(&mut app, &ctx, "Task B · Validate kit");
    click_label(&mut app, &ctx, "Revised task");
    frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
    frame(&mut app, &ctx, vec![Event::Text("2d".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);

    click_label(&mut app, &ctx, "+ Add task");
    frame(&mut app, &ctx, vec![Event::Text("Field test".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
    assert_eq!(open_native(&source).unwrap(), plan);

    for _ in 0..5 {
        frame(&mut app, &ctx, vec![]);
    }
    click_insert(&mut app, &ctx, "Revised task", true, 32.0);
    frame(&mut app, &ctx, vec![Event::Text("Linked insertion".into())]);
    frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);

    click_label(&mut app, &ctx, "Save master");
    let updated = open_native(&source).unwrap();
    assert_eq!(updated.tasks[1].name, "Revised task");
    assert_eq!(updated.tasks[1].duration, WorkDuration::from_minutes(960));
    assert_eq!(updated.tasks[2].name, "Linked insertion");
    assert_eq!(updated.tasks[2].depth, plan.tasks[2].depth);
    assert_eq!(updated.tasks.last().unwrap().name, "Field test");
    assert_eq!(master::open(&path).unwrap().0, file);
    assert_eq!(app.session.plan(), &updated);
}

#[test]
fn master_grid_copies_and_pastes_a_task_range_as_one_undo_step() {
    use jacaplan_formats::{master, open_native, save_native};

    let ctx = Context::default();
    configure(&ctx);
    let mut app = crate::tests::example_app();
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("linked.jplan");
    let plan = app.session.plan().clone();
    save_native(&source, &plan).unwrap();
    let mut file = master::MasterFile::new("Clipboard project");
    file.add_project("linked.jplan".into()).unwrap();
    let path = directory.path().join("master.jmaster");
    master::save(&path, &file, None).unwrap();
    app.open(path);

    click_label(&mut app, &ctx, &plan.tasks[1].name);
    frame(
        &mut app,
        &ctx,
        vec![Event::Paste("Edited A\t2d\r\nEdited B\t3d\r\n".into())],
    );
    frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::SHIFT)]);
    frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::SHIFT)]);
    let copied = frame(&mut app, &ctx, vec![Event::Copy]);
    assert!(
        copied
            .platform_output
            .commands
            .iter()
            .any(|command| matches!(
                command, egui::OutputCommand::CopyText(text) if text == "Edited A\t2d\nEdited B\t3d"
            ))
    );
    click_label(&mut app, &ctx, "Undo");
    click_label(&mut app, &ctx, &plan.tasks[1].name);
    click_label(&mut app, &ctx, &plan.tasks[2].name);
    assert_eq!(open_native(&source).unwrap(), plan);
    click_label(&mut app, &ctx, "Redo");
    click_label(&mut app, &ctx, "Save master");
    let updated = open_native(&source).unwrap();
    assert_eq!(updated.tasks[1].name, "Edited A");
    assert_eq!(updated.tasks[1].duration, WorkDuration::from_minutes(960));
    assert_eq!(updated.tasks[2].name, "Edited B");
    assert_eq!(updated.tasks[2].duration, WorkDuration::from_minutes(1440));
}
