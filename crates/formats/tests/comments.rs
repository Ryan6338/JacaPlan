mod support;
use support::sample;

use jacaplan_core::{Command, CommentImage, ImageFormat, MAX_COMMENT_IMAGES, TaskComment, TaskId};
use jacaplan_formats::{mspdi, open_native, parse_native, save_native};

fn png() -> Vec<u8> {
    let mut bytes = Vec::new();
    image::RgbaImage::from_pixel(3, 2, image::Rgba([200, 40, 20, 255]))
        .write_to(
            &mut std::io::Cursor::new(&mut bytes),
            image::ImageFormat::Png,
        )
        .unwrap();
    bytes
}

#[test]
fn comment_text_and_pictures_survive_native_save_and_undo() {
    let mut project = sample();
    let task = TaskId(3);
    let before = project.plan().clone();
    let image = CommentImage::new("bench.png", png()).unwrap();
    assert_eq!(image.format, ImageFormat::Png);
    let comment = TaskComment {
        text: "Check the bench wiring\nwith the supplier.  \n".into(),
        images: vec![image.clone()],
    };
    project
        .execute(Command::SetTaskComment {
            id: task,
            comment: Some(comment),
        })
        .unwrap();
    let saved = &project.plan().comments[&task];
    assert_eq!(saved.text, "Check the bench wiring\nwith the supplier.");
    assert_eq!(saved.images, vec![image]);
    assert_eq!(saved.summary(10), "Check the …\n1 picture");
    // Undo history keeps plan copies; they must share picture bytes, not duplicate them.
    let copy = project.plan().clone();
    assert!(std::sync::Arc::ptr_eq(
        &copy.comments[&task].images[0].data,
        &project.plan().comments[&task].images[0].data,
    ));

    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("comments.jplan");
    save_native(&path, project.plan()).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(json["version"], jacaplan_formats::NATIVE_VERSION);
    // Pictures are stored as base64 text, not as arrays of numbers.
    assert!(json["plan"]["comments"]["3"]["images"][0]["data"].is_string());
    assert_eq!(&open_native(&path).unwrap(), project.plan());

    project.execute(Command::Undo).unwrap();
    assert_eq!(project.plan(), &before);
    project.execute(Command::Redo).unwrap();
    assert!(project.plan().comments.contains_key(&task));

    // An empty comment deletes it, as does None.
    project
        .execute(Command::SetTaskComment {
            id: task,
            comment: Some(TaskComment {
                text: "  \n".into(),
                images: Vec::new(),
            }),
        })
        .unwrap();
    assert!(project.plan().comments.is_empty());
}

#[test]
fn deleting_a_task_removes_its_comment() {
    let mut project = sample();
    let task = TaskId(3);
    project
        .execute(Command::SetTaskComment {
            id: task,
            comment: Some(TaskComment {
                text: "Gone soon".into(),
                images: Vec::new(),
            }),
        })
        .unwrap();
    project.execute(Command::Remove(task)).unwrap();
    assert!(project.plan().comments.is_empty());
    let temporary = tempfile::tempdir().unwrap();
    let path = temporary.path().join("removed.jplan");
    save_native(&path, project.plan()).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(json["version"], jacaplan_formats::NATIVE_VERSION);
}

#[test]
fn comments_reject_missing_tasks_and_invalid_pictures() {
    let mut project = sample();
    let missing = project.execute(Command::SetTaskComment {
        id: TaskId(999),
        comment: Some(TaskComment {
            text: "Nowhere".into(),
            images: Vec::new(),
        }),
    });
    assert!(missing.is_err());

    assert!(CommentImage::new("notes.txt", b"plain text".to_vec()).is_err());
    let oversized = TaskComment {
        text: String::new(),
        images: vec![CommentImage::new("pin.png", png()).unwrap(); MAX_COMMENT_IMAGES + 1],
    };
    assert!(
        project
            .execute(Command::SetTaskComment {
                id: TaskId(3),
                comment: Some(oversized),
            })
            .is_err()
    );

    // A plan file whose picture bytes do not match their format does not open.
    let mut plan = project.plan().clone();
    plan.comments.insert(
        TaskId(3),
        TaskComment {
            text: String::new(),
            images: vec![CommentImage {
                name: "fake.png".into(),
                format: ImageFormat::Png,
                data: b"not a png".as_slice().into(),
            }],
        },
    );
    let bytes = serde_json::to_vec(
        &serde_json::json!({ "version": jacaplan_formats::NATIVE_VERSION, "plan": plan }),
    )
    .unwrap();
    let error = parse_native(&bytes).unwrap_err();
    assert!(format!("{error:#}").contains("fake.png"));
}

#[test]
fn comment_text_round_trips_through_project_xml_notes() {
    let mut project = sample();
    let task = TaskId(3);
    project
        .execute(Command::SetTaskComment {
            id: task,
            comment: Some(TaskComment {
                text: "Supplier <Acme> & co\nconfirmed".into(),
                images: vec![CommentImage::new("pin.png", png()).unwrap()],
            }),
        })
        .unwrap();
    let xml = mspdi::export(project.plan()).unwrap();
    assert!(xml.contains("<Notes>Supplier &lt;Acme&gt; &amp; co\nconfirmed</Notes>"));
    let imported = mspdi::parse(&xml).unwrap();
    // Schedule XML carries text only; pictures stay in the native file.
    assert_eq!(
        imported.comments[&task],
        TaskComment {
            text: "Supplier <Acme> & co\nconfirmed".into(),
            images: Vec::new(),
        }
    );
    assert_eq!(imported.comments.len(), 1);
}
