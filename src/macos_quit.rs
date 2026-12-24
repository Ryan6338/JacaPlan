use eframe::egui::{Context, ViewportId};
use std::cell::{Cell, RefCell};

thread_local! {
    static CONTEXT: RefCell<Option<Context>> = const { RefCell::new(None) };
    static REQUESTED: Cell<bool> = const { Cell::new(false) };
}

unsafe extern "C" {
    fn jacaplan_install_quit_handler() -> bool;
}

pub(super) fn install(ctx: &Context) -> anyhow::Result<()> {
    // eframe calls the app creator on the main thread, after installing its
    // AppKit delegate. AppKit calls applicationShouldTerminate: on that thread.
    if !unsafe { jacaplan_install_quit_handler() } {
        anyhow::bail!("Could not install the macOS Quit handler.");
    }
    CONTEXT.set(Some(ctx.clone()));
    Ok(())
}

#[unsafe(no_mangle)]
extern "C" fn jacaplan_request_quit() {
    REQUESTED.set(true);
    CONTEXT.with_borrow(|ctx| {
        if let Some(ctx) = ctx {
            ctx.request_repaint_of(ViewportId::ROOT);
        }
    });
}

pub(super) fn take_request() -> bool {
    REQUESTED.replace(false)
}
