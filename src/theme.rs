use eframe::egui::Context;

mod shared;

#[cfg(target_os = "linux")]
pub(super) use shared::linux;
pub(super) use shared::{Palette, ThemeChoice, choice, font_definitions};

pub(super) fn apply(ctx: &Context, choice: ThemeChoice) {
    crate::report_designer::install_text_fonts(ctx);
    shared::apply(ctx, choice);
}

#[cfg(test)]
pub(super) fn configure(ctx: &Context) {
    crate::report_designer::install_text_fonts(ctx);
    shared::configure(ctx);
}
