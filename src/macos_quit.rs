use eframe::egui::{Context, ViewportId};
use std::cell::{Cell, RefCell};
use std::ffi::{CStr, OsStr, c_char};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

thread_local! {
    static CONTEXT: RefCell<Option<Context>> = const { RefCell::new(None) };
    static REQUESTED: Cell<bool> = const { Cell::new(false) };
}

unsafe extern "C" {
    fn jacaplan_install_quit_handler() -> bool;
    fn jacaplan_prepare_documents(empty_window: bool);
    fn jacaplan_launch_document() -> *const c_char;
}

pub(super) fn prepare_documents(empty_window: bool) {
    // Register before AppKit delivers the first Finder event.
    unsafe { jacaplan_prepare_documents(empty_window) };
}

pub(super) fn launch_document() -> Option<PathBuf> {
    // Copy the file-system bytes on the main thread within AppKit's autorelease pool.
    let path = unsafe { jacaplan_launch_document() };
    (!path.is_null()).then(|| {
        let bytes = unsafe { CStr::from_ptr(path) }.to_bytes();
        PathBuf::from(OsStr::from_bytes(bytes))
    })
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
