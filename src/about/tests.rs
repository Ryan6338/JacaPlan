use super::*;
use crate::tests::{click_label, example_app, frame, key};
use egui::{Event, FullOutput, Key, Modifiers, OutputCommand, PointerButton, Pos2, Shape};

fn label(output: &FullOutput, name: &str) -> Option<Pos2> {
    output
        .shapes
        .iter()
        .rev()
        .find_map(|item| match &item.shape {
            Shape::Text(text) if text.galley.job.text == name => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
}

fn click(mut draw: impl FnMut(Vec<Event>) -> FullOutput, pos: Pos2) -> FullOutput {
    let button = |pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    draw(vec![Event::PointerMoved(pos), button(true)]);
    draw(vec![button(false)])
}

fn check_issue(output: &FullOutput) {
    let destination = issue_url().unwrap();
    assert!(matches!(output.platform_output.commands.as_slice(),
        [OutputCommand::OpenUrl(open)] if open.url == destination.as_str()));
}

#[test]
fn report_an_issue_opens_from_the_help_menu_at_every_window_width() {
    assert_eq!(
        DEFAULT_ISSUE_URL,
        "https://github.com/Ryan6338/JacaPlan/issues/new"
    );
    if option_env!("JACAPLAN_GITHUB_ISSUE_URL").is_none() {
        assert_eq!(issue_url().unwrap().as_str(), DEFAULT_ISSUE_URL);
    }
    for width in [640.0, 820.0, 1260.0, 1920.0] {
        let ctx = Context::default();
        crate::configure(&ctx);
        ctx.enable_accesskit();
        let mut app = example_app();
        let mut plan = app.session.plan().clone();
        plan.name = "A project with a long caption ".repeat(4);
        app.load(plan, None);
        let mut draw = |events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(width, 560.0))),
                    events,
                    ..Default::default()
                },
                |ctx| app.draw(ctx, None),
            )
        };
        draw(vec![]);
        let output = draw(vec![]);
        assert!(output.platform_output.commands.is_empty());
        let nodes = &output
            .platform_output
            .accesskit_update
            .as_ref()
            .unwrap()
            .nodes;
        assert!(nodes.iter().any(|(_, n)| n.label() == Some(HELP)));
        assert!(!nodes.iter().any(|(_, n)| n.label() == Some("More help")));
        assert!(label(&output, REPORT).is_none());
        let help = label(&output, "?").unwrap();
        assert!(help.x > width * 0.5 && help.y < 30.0);
        assert!(click(&mut draw, help).platform_output.commands.is_empty());
        draw(vec![]);
        assert!(Popup::is_any_open(&ctx));
        let pos = label(&draw(vec![]), REPORT).unwrap();
        assert!(pos.y > 30.0);
        check_issue(&click(&mut draw, pos));
        assert!(!app.updates.is_open());
        assert!(app.help.is_none());
    }
}

#[test]
fn question_mark_offers_walkthrough_and_about_at_both_title_bar_sizes() {
    for width in [1260.0, 640.0] {
        let ctx = Context::default();
        crate::configure(&ctx);
        let mut app = example_app();
        let mut draw = |events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(width, 560.0))),
                    events,
                    ..Default::default()
                },
                |ctx| app.draw(ctx, None),
            )
        };
        draw(vec![]);
        let help = label(&draw(vec![]), "?").unwrap();
        click(&mut draw, help);
        draw(vec![]);
        let menu = draw(vec![]);
        assert!(Popup::is_any_open(&ctx));
        let walkthrough = label(&menu, WALKTHROUGH).unwrap();
        let about = label(&menu, ABOUT).unwrap();
        assert!(walkthrough.y > help.y && about.y > walkthrough.y);
        let report = label(&menu, REPORT).unwrap();
        assert!(report.y > about.y);
        click(&mut draw, walkthrough);
        draw(vec![]);
        assert!(!Popup::is_any_open(&ctx));
        assert!(app.walkthrough.is_some());
        assert!(!app.modal_open());
    }
}

#[test]
fn about_shows_build_details_and_copies_no_plan_data() {
    let ctx = Context::default();
    crate::configure(&ctx);
    let mut app = example_app();
    click_label(&mut app, &ctx, "?");
    click_label(&mut app, &ctx, ABOUT);
    assert!(app.modal_open() && !app.updates.is_open());
    let output = frame(&mut app, &ctx, vec![]);
    for text in [
        ABOUT,
        &build_info(),
        "ATTRIBUTIONS (ATTRIBUTION.MD)",
        "FONTS",
        "LICENCES",
    ] {
        assert!(label(&output, text).is_some(), "missing {text}");
    }
    assert!(build_info().starts_with(concat!("Version ", env!("CARGO_PKG_VERSION"))));
    assert!(build_info().contains(" · built "));
    let mut draw = |events| frame(&mut app, &ctx, events);
    let pos = label(&output, "Copy diagnostic information").unwrap();
    let copied = click(&mut draw, pos);
    assert!(matches!(copied.platform_output.commands.as_slice(),
        [OutputCommand::CopyText(text)] if text == &format!("JacaPlan {}\nTarget: {}", build_info(), env!("JACAPLAN_TARGET"))));
    let report = label(&draw(vec![]), REPORT).unwrap();
    check_issue(&click(&mut draw, report));
    let selected = app.selected;
    frame(&mut app, &ctx, vec![key(Key::Delete, Modifiers::NONE)]);
    assert_eq!(app.selected, selected);
    assert!(app.deletion.is_none());
    frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
    assert!(app.help.is_none());
}

#[test]
fn attribution_is_rendered_and_opens_the_public_example_on_click() {
    let ctx = Context::default();
    crate::configure(&ctx);
    ctx.style_mut(|style| style.animation_time = 0.0);
    let mut app = example_app();
    click_label(&mut app, &ctx, "?");
    click_label(&mut app, &ctx, ABOUT);
    click_label(&mut app, &ctx, "ATTRIBUTIONS (ATTRIBUTION.MD)");
    let output = frame(&mut app, &ctx, vec![]);
    assert!(output.platform_output.commands.is_empty());
    assert!(label(&output, "Attribution").is_some());
    assert!(label(&output, "•").is_some());
    assert!(label(&output, "# Attribution").is_none());
    assert!(output.shapes.iter().any(|item| matches!(&item.shape,
        Shape::Text(text) if text.galley.text() == "Orchard survey rover pilot"
            && text.galley.job.sections[0].format.underline.width > 0.0
    )));
    let pos = label(&output, "Orchard survey rover pilot").unwrap();
    let clicked = click(|events| frame(&mut app, &ctx, events), pos);
    assert!(matches!(clicked.platform_output.commands.as_slice(),
        [OutputCommand::OpenUrl(open)] if open.url ==
        "https://github.com/Ryan6338/JacaPlan/blob/main/examples/orchard-pilot.jplan"));
}

#[test]
fn licences_expand_offline_and_close_returns_to_the_plan() {
    let ctx = Context::default();
    crate::configure(&ctx);
    ctx.style_mut(|style| style.animation_time = 0.0);
    let mut app = example_app();
    click_label(&mut app, &ctx, "?");
    click_label(&mut app, &ctx, ABOUT);
    click_label(&mut app, &ctx, "LICENCES");
    let output = frame(&mut app, &ctx, vec![]);
    for text in [
        "JacaPlan · MIT",
        "JacaPlan · Apache License 2.0",
        "Third-party software",
    ] {
        assert!(label(&output, text).is_some(), "missing {text}");
    }
    click_label(&mut app, &ctx, "Find a dependency…");
    frame(&mut app, &ctx, vec![Event::Text("WEBPKI-ROOTS".into())]);
    let output = frame(&mut app, &ctx, vec![]);
    assert!(label(&output, "CDLA-Permissive-2.0").is_some());
    click_label(&mut app, &ctx, "JacaPlan · MIT");
    let output = frame(&mut app, &ctx, vec![]);
    assert!(label(&output, include_str!("../../LICENSE-MIT").trim()).is_some());
    let mut small = || {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(820.0, 560.0))),
                ..Default::default()
            },
            |ctx| app.draw(ctx, None),
        )
    };
    small();
    small();
    let resized = small();
    assert!(label(&resized, ABOUT).unwrap().y > 14.0);
    assert!(label(&resized, "Close").unwrap().y < 546.0);
    frame(&mut app, &ctx, vec![]);
    frame(&mut app, &ctx, vec![]);
    click_label(&mut app, &ctx, "Close");
    assert!(!app.modal_open());
}
