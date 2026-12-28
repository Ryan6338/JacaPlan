//! Window defaults shared by the planner and the crash reporter.
#[cfg(not(target_arch = "wasm32"))]
use eframe::NativeOptions;
use eframe::egui::ViewportBuilder;

pub fn viewport(size: [f32; 2], minimum: [f32; 2]) -> ViewportBuilder {
    let builder = ViewportBuilder::default()
        .with_inner_size(size)
        .with_min_inner_size(minimum);
    #[cfg(not(target_arch = "wasm32"))]
    let builder = builder.with_icon(crate::icon::window_icon());
    builder
}

#[cfg(not(target_arch = "wasm32"))]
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
