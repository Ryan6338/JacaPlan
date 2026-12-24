use eframe::egui::{Context, Id};
use std::sync::Arc;

#[derive(Clone, Copy)]
enum DeferredFocus {
    Pending(Id),
    Retried(Id),
}

pub(super) fn install(ctx: &Context) {
    ctx.on_begin_pass("restore deferred accessibility focus", Arc::new(restore));
    ctx.on_end_pass("validate accessibility focus", Arc::new(validate));
}

fn focus_key(ctx: &Context) -> Id {
    ctx.viewport_id().0.with("deferred-accessibility-focus")
}

fn restore(ctx: &Context) {
    let key = focus_key(ctx);
    let deferred = ctx.data_mut(|data| data.remove_temp::<Option<DeferredFocus>>(key).flatten());
    if let Some(DeferredFocus::Pending(id)) = deferred
        && ctx.memory(|memory| memory.focused().is_none())
    {
        ctx.memory_mut(|memory| memory.request_focus(id));
        ctx.data_mut(|data| data.insert_temp(key, Some(DeferredFocus::Retried(id))));
    }
}

fn validate(ctx: &Context) {
    let key = focus_key(ctx);
    let deferred = ctx.data_mut(|data| data.remove_temp::<Option<DeferredFocus>>(key).flatten());
    let Some(focus) = ctx.memory(|memory| memory.focused()) else {
        return;
    };
    let missing = ctx.viewport(|viewport| {
        viewport
            .this_pass
            .accesskit_state
            .as_ref()
            .is_some_and(|tree| !tree.nodes.contains_key(&focus))
    });
    if !missing {
        return;
    }

    // egui can keep a newly requested ID for one pass even when the widget
    // has not rendered. Publishing that ID makes AccessKit reject the tree.
    ctx.memory_mut(|memory| memory.surrender_focus(focus));
    if !matches!(deferred, Some(DeferredFocus::Retried(id)) if id == focus) {
        ctx.data_mut(|data| data.insert_temp(key, Some(DeferredFocus::Pending(focus))));
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use accesskit_consumer::{Node, Tree, TreeChangeHandler};
    use eframe::egui::{self, CentralPanel, RawInput, TextEdit, accesskit::NodeId};

    struct IgnoreChanges;

    impl TreeChangeHandler for IgnoreChanges {
        fn node_added(&mut self, _: &Node) {}
        fn node_updated(&mut self, _: &Node, _: &Node) {}
        fn focus_moved(&mut self, _: Option<&Node>, _: Option<&Node>) {}
        fn node_removed(&mut self, _: &Node) {}
    }

    fn pass(ctx: &Context, draw: impl FnMut(&Context)) -> egui::accesskit::TreeUpdate {
        ctx.run(RawInput::default(), draw)
            .platform_output
            .accesskit_update
            .unwrap()
    }

    #[test]
    fn accesskit_receives_valid_focus_while_an_editor_is_opening() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        install(&ctx);
        let editor = Id::new("deferred-editor");
        let initial = pass(&ctx, |ctx| {
            CentralPanel::default().show(ctx, |ui| ui.label("Project"));
        });
        let root = initial.tree.as_ref().unwrap().root;
        let mut consumer = Tree::new(initial, true);

        let opening = pass(&ctx, |ctx| {
            CentralPanel::default().show(ctx, |ui| ui.label("Opening task editor"));
            ctx.memory_mut(|memory| memory.request_focus(editor));
        });
        assert_eq!(opening.focus, root);
        consumer.update_and_process_changes(opening, &mut IgnoreChanges);

        let mut text = String::new();
        let opened = pass(&ctx, |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                assert!(
                    ui.add(TextEdit::singleline(&mut text).id(editor))
                        .has_focus()
                );
            });
        });
        assert_eq!(opened.focus, NodeId(editor.value()));
        consumer.update_and_process_changes(opened, &mut IgnoreChanges);
    }

    #[test]
    fn an_editor_that_never_appears_does_not_reclaim_focus_later() {
        let ctx = Context::default();
        ctx.enable_accesskit();
        install(&ctx);
        let editor = Id::new("closed-editor");
        let initial = pass(&ctx, |ctx| {
            CentralPanel::default().show(ctx, |ui| ui.label("Editor closed"));
            ctx.memory_mut(|memory| memory.request_focus(editor));
        });
        let root = initial.tree.as_ref().unwrap().root;
        assert_eq!(initial.focus, root);
        let mut consumer = Tree::new(initial, true);

        let waiting = pass(&ctx, |ctx| {
            CentralPanel::default().show(ctx, |ui| ui.label("Project"));
        });
        assert_eq!(waiting.focus, root);
        consumer.update_and_process_changes(waiting, &mut IgnoreChanges);

        let mut text = String::new();
        let later = pass(&ctx, |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                assert!(
                    !ui.add(TextEdit::singleline(&mut text).id(editor))
                        .has_focus()
                );
            });
        });
        assert_eq!(later.focus, root);
        consumer.update_and_process_changes(later, &mut IgnoreChanges);
    }
}
