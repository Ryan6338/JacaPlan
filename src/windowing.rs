//! Window defaults shared by the planner and the crash reporter.
use eframe::{NativeOptions, egui::ViewportBuilder};

pub fn viewport(size: [f32; 2], minimum: [f32; 2]) -> ViewportBuilder {
    ViewportBuilder::default()
        .with_inner_size(size)
        .with_min_inner_size(minimum)
        .with_icon(crate::icon::window_icon())
}

pub fn native_options(viewport: ViewportBuilder) -> NativeOptions {
    // Mesa can wait indefinitely for a Wayland frame callback when a window
    // is covered. All child viewports inherit the host's renderer settings.
    let wayland = cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some();
    NativeOptions {
        viewport,
        vsync: !wayland,
        ..Default::default()
    }
}
