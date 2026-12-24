use eframe::egui::IconData;
use std::sync::{Arc, OnceLock};

pub const PNG: &[u8] = include_bytes!("../assets/jacaplan.png");

pub(super) fn window_icon() -> Arc<IconData> {
    static ICON: OnceLock<Arc<IconData>> = OnceLock::new();
    ICON.get_or_init(|| {
        Arc::new(eframe::icon_data::from_png_bytes(PNG).expect("bundled icon is a valid PNG"))
    })
    .clone()
}

#[cfg(test)]
mod tests {
    #[test]
    fn bundled_icon_decodes_as_square_rgba() {
        let icon = super::window_icon();
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
    }
}
