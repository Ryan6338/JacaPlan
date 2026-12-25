use std::{fs, path::Path, process::Command};

const PLAN: &[u8] = include_bytes!("../examples/parallel-tracks.jplan");

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_jacaplan-cli"))
}

#[test]
#[cfg(feature = "external-refresh")]
fn reviews_must_use_the_current_file_version_before_applying_any_changes() {
    let dir = tempfile::tempdir().unwrap();
    let plan = dir.path().join("review.jplan");
    let file = dir.path().join("review.json");
    fs::write(&plan, PLAN).unwrap();
    let mut review = serde_json::json!({
        "project_revision": "stale", "at": "2026-01-01T00:00:00Z",
        "results": [], "changes": []
    });
    for version in [None, Some(0), Some(2), Some(1)] {
        if let Some(version) = version {
            review["version"] = version.into();
        }
        fs::write(&file, serde_json::to_vec(&review).unwrap()).unwrap();
        let result = cli()
            .arg("external-apply")
            .arg(&plan)
            .arg(&file)
            .output()
            .unwrap();
        assert!(!result.status.success());
        let error = String::from_utf8_lossy(&result.stderr);
        let expected = match version {
            None => "missing field",
            Some(1) => "saved project changed",
            _ => "Unsupported external work review version",
        };
        assert!(error.contains(expected), "{error}");
        assert_eq!(fs::read(&plan).unwrap(), PLAN);
    }
}

#[test]
fn exports_never_replace_their_source() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("input.jplan");
    fs::write(&source, PLAN).unwrap();
    for (command, args) in [
        ("report-pdf", &["Overview"][..]),
        ("pdf", &["2026-01-09", "2026-01-20"]),
        ("calendar-pdf", &["2026-01-09", "2026-01-20"]),
        ("network-pdf", &[]),
        ("timeline-pdf", &[]),
        ("html", &[]),
        ("csv", &["tasks"]),
        ("export", &[]),
        ("export", &["--procurement-as-tasks"]),
        ("export", &["--no-procurement-as-tasks"]),
        ("import", &[]),
        ("usage-xlsx", &[]),
        ("master-network-pdf", &[]),
    ] {
        let mut cmd = cli();
        cmd.arg(command).arg(&source);
        if command == "master-network-pdf" {
            cmd.arg("project");
        }
        let output = cmd
            .arg(dir.path().join("./input.jplan"))
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{command}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("different from the project file"),
            "{command}"
        );
        assert_eq!(fs::read(&source).unwrap(), PLAN);
    }
}

#[test]
fn xml_export_includes_purchases_by_default_and_supports_opt_out() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("purchase.jplan");
    let xml = dir.path().join("copy.xml");
    let mut file: serde_json::Value = serde_json::from_slice(PLAN).unwrap();
    file["plan"]["procurement"] = serde_json::json!({
        "last_id": 1, "items": [{"id": 1, "depth": 0, "details": {
            "name": "Bearing", "part_number": "001", "supplier": "Shop",
            "quantity": 2, "price_cents": 3500, "ordered_date": null, "received_date": null,
            "lead_time": {"length": 480, "basis": "working"},
            "predecessors": [2], "required_by": [3]
        }}]
    });
    let bytes = serde_json::to_vec(&file).unwrap();
    fs::write(&source, &bytes).unwrap();
    let export = |args: &[&str]| {
        cli()
            .arg("export")
            .arg(&source)
            .arg(&xml)
            .args(args)
            .output()
            .unwrap()
    };
    let explicit = export(&["--procurement-as-tasks"]);
    assert!(explicit.status.success());
    let previous = fs::read(&xml).unwrap();
    let linked = export(&[]);
    assert!(
        linked.status.success(),
        "{}",
        String::from_utf8_lossy(&linked.stderr)
    );
    assert_eq!(fs::read(&xml).unwrap(), previous);
    let copy = jacaplan_formats::mspdi::open(&xml).unwrap();
    let purchase = copy
        .tasks
        .iter()
        .find(|task| task.name == "Bearing")
        .unwrap();
    assert_eq!(copy.fixed_cost(purchase.id).cents, 7000);
    assert!(copy.tasks[2].predecessors.contains(&purchase.id));
    assert_eq!(fs::read(&source).unwrap(), bytes);
    let mut session = jacaplan_formats::open_native_session(&source).unwrap();
    session
        .execute(jacaplan_core::Command::CaptureBaseline(
            session.plan().start,
        ))
        .unwrap();
    jacaplan_formats::save_native(&source, session.plan()).unwrap();
    let previous = fs::read(&xml).unwrap();
    let removed = export(&["--procurement-as-tasks", "--merge-procurement-baselines"]);
    assert!(!removed.status.success());
    assert!(String::from_utf8_lossy(&removed.stderr).contains("Unknown XML export option"));
    assert_eq!(fs::read(&xml).unwrap(), previous);
    let merged = export(&[]);
    assert!(
        merged.status.success(),
        "{}",
        String::from_utf8_lossy(&merged.stderr)
    );
    let imported = jacaplan_formats::mspdi::open(&xml).unwrap();
    let baseline = imported.baseline_at(0).unwrap();
    assert_eq!(baseline.usage.cost, 7000);
    assert_eq!(baseline.fixed_costs[&purchase.id].cents, 7000);

    let disabled = export(&["--no-procurement-as-tasks"]);
    assert!(
        disabled.status.success(),
        "{}",
        String::from_utf8_lossy(&disabled.stderr)
    );
    let task_only = jacaplan_formats::mspdi::open(&xml).unwrap();
    assert_eq!(task_only.tasks, session.plan().tasks);
    assert_eq!(task_only.baseline_at(0).unwrap().usage.cost, 0);
    assert_eq!(
        jacaplan_formats::open_native(&source).unwrap(),
        *session.plan()
    );
}

#[test]
fn xml_export_preserves_comments_when_an_alias_points_to_the_input() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("input.xml");
    let folder = dir.path().join("nested");
    fs::create_dir(&folder).unwrap();
    let mut bytes = include_bytes!("../manual/src/samples/parallel-tracks.xml").to_vec();
    bytes.extend_from_slice(b"\n<!-- Preserve this note -->");
    fs::write(&source, &bytes).unwrap();
    let run = |path: &Path| cli().arg("export").arg(&source).arg(path).output().unwrap();
    assert!(run(&folder.join("copy.xml")).status.success());
    assert!(!run(&folder.join("../input.xml")).status.success());
    assert_eq!(fs::read(source).unwrap(), bytes);
}

fn export_csv(source: &Path, destination: &Path) -> bool {
    cli()
        .arg("csv")
        .arg(source)
        .arg(destination)
        .arg("tasks")
        .output()
        .unwrap()
        .status
        .success()
}

#[test]
fn exports_can_create_and_replace_other_files() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("input.jplan");
    let output = dir.path().join("tasks.csv");
    fs::write(&source, PLAN).unwrap();
    assert!(export_csv(&source, &output));
    let csv = fs::read(&output).unwrap();
    assert!(!csv.is_empty());
    fs::write(&output, "old").unwrap();
    assert!(export_csv(&source, &output));
    assert_eq!(fs::read(&output).unwrap(), csv);
    assert_eq!(fs::read(&source).unwrap(), PLAN);
    #[cfg(unix)]
    {
        let alias = dir.path().join("alias.csv");
        std::os::unix::fs::symlink("input.jplan", &alias).unwrap();
        assert!(!export_csv(&source, &alias));
        assert_eq!(fs::read(&source).unwrap(), PLAN);
    }
}

#[test]
fn master_export_protects_linked_plans_and_the_pool() {
    let dir = tempfile::tempdir().unwrap();
    let master = dir.path().join("root.jmaster");
    fs::write(&master, r#"{"version":1,"name":"Test","next_project":2,"projects":[{"id":1,"path":"child.jplan"}],"pool":"pool.jplan"}"#).unwrap();
    let sources = ["child.jplan", "pool.jplan"].map(|name| dir.path().join(name));
    for source in &sources {
        fs::write(source, PLAN).unwrap();
    }
    let run = |path: &Path| {
        cli()
            .arg("master-network-pdf")
            .arg(&master)
            .arg("1")
            .arg(path)
            .output()
            .unwrap()
    };
    assert!(run(&dir.path().join("network.pdf")).status.success());
    for source in sources {
        let alias = source.with_extension("pdf");
        fs::hard_link(&source, &alias).unwrap();
        let output = run(&alias);
        assert_eq!(output.status.code(), Some(1));
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("different from the project file")
        );
        assert_eq!(fs::read(&alias).unwrap(), PLAN);
        assert_eq!(fs::read(&source).unwrap(), PLAN);
    }
}

#[test]
fn help_matches_available_external_commands() {
    let help = cli().arg("--help").output().unwrap();
    assert!(help.status.success());
    assert!(help.stderr.is_empty());
    let text = String::from_utf8(help.stdout).unwrap();
    assert!(text.contains("jacaplan-cli inspect "));
    for name in ["work", "repo", "link", "unlink", "preview", "apply"] {
        assert_eq!(
            text.contains(&format!("jacaplan-cli external-{name} ")),
            cfg!(feature = "external-refresh")
        );
    }
    let invalid = cli().arg("invalid-command").output().unwrap();
    assert!(!invalid.status.success());
    assert_eq!(invalid.stderr, text.as_bytes());
    #[cfg(not(feature = "external-refresh"))]
    {
        let output = cli()
            .args(["external-work", "unused.jplan"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .contains("require the external-refresh feature")
        );
    }
}
