use eframe::egui::{self, Color32, Context, FontId, Stroke, Theme, Ui};

#[path = "choice.rs"]
pub(crate) mod choice;
#[path = "palettes.rs"]
mod palettes;

pub(crate) use choice::ThemeChoice;

pub(crate) fn font_definitions() -> egui::FontDefinitions {
    use jacaplan_formats::gantt_text::GanttFont;
    let mut fonts = egui::FontDefinitions::default();
    // The bundled monospace face covers arrows and geometric symbols missing
    // from the proportional and emoji fonts. Keep their existing glyphs first.
    let fallback = fonts.families[&egui::FontFamily::Monospace].clone();
    let regular = fonts
        .families
        .get_mut(&egui::FontFamily::Proportional)
        .unwrap();
    for name in fallback {
        if !regular.contains(&name) {
            regular.push(name);
        }
    }
    for face in GanttFont::FALLBACKS {
        let name = face.name().to_owned();
        fonts.font_data.insert(
            name.clone(),
            std::sync::Arc::new(egui::FontData::from_static(face.bytes())),
        );
        for family in fonts.families.values_mut() {
            family.push(name.clone());
        }
    }
    fonts
}

pub(crate) struct Palette {
    pub ink: Color32,
    pub muted: Color32,
    pub line: Color32,
    pub surface: Color32,
    pub panel: Color32,
    pub accent: Color32,
    pub secondary: Color32,
    pub primary: Color32,
    pub primary_hover: Color32,
    pub primary_pressed: Color32,
    pub on_primary: Color32,
    pub critical: Color32,
    pub critical_text: Color32,
    pub warning_text: Color32,
    pub task_bar: Color32,
    pub hover: Color32,
    pub pressed: Color32,
    pub selected: Color32,
    pub cell_selection: Color32,
    pub chart_selection: Color32,
    pub range_selection: Color32,
    pub stripe: Color32,
    pub nonworking: Color32,
    pub holiday: Color32,
    pub day_line: Color32,
    pub dependency: Color32,
    pub path_predecessor: Color32,
    pub path_driving: Color32,
    pub path_successor: Color32,
    pub path_driven: Color32,
    pub baseline: [Color32; jacaplan_core::MAX_BASELINE_SLOT as usize + 1],
    pub interim: Color32,
    pub progress: Color32,
    pub in_progress: Color32,
    pub status_date: Color32,
    pub unsaved: Color32,
    pub saved: Color32,
    pub local: Color32,
    pub shadow: Color32,
}

const fn rgb(red: u8, green: u8, blue: u8) -> Color32 {
    Color32::from_rgb(red, green, blue)
}

const fn baseline_colors<const N: usize>(source: [(u8, u8, u8); N]) -> [Color32; N] {
    let mut result = [Color32::TRANSPARENT; N];
    let mut index = 0;
    while index < source.len() {
        let (red, green, blue) = source[index];
        result[index] = rgb(red, green, blue);
        index += 1;
    }
    result
}

impl Palette {
    pub const LIGHT: Self = Self {
        ink: rgb(0x20, 0x24, 0x38),
        muted: rgb(0x62, 0x69, 0x7A),
        line: rgb(0xE2, 0xE5, 0xEB),
        surface: rgb(0xF7, 0xF8, 0xFA),
        panel: Color32::WHITE,
        accent: rgb(0x79, 0x52, 0xB3),
        secondary: rgb(0xA7, 0x8B, 0xDA),
        primary: rgb(0x79, 0x52, 0xB3),
        primary_hover: rgb(0x6D, 0x46, 0xA7),
        primary_pressed: rgb(0x60, 0x38, 0x93),
        on_primary: Color32::WHITE,
        critical: rgb(0xDC, 0x47, 0x54),
        critical_text: rgb(0xB8, 0x31, 0x44),
        warning_text: rgb(0x87, 0x58, 0x08),
        task_bar: rgb(0x79, 0x52, 0xB3),
        hover: rgb(0xF4, 0xEF, 0xFA),
        pressed: rgb(0xE6, 0xD8, 0xF4),
        selected: rgb(0xED, 0xE5, 0xF8),
        cell_selection: rgb(0xED, 0xE5, 0xF8),
        chart_selection: Color32::from_rgba_premultiplied(10, 7, 15, 22),
        range_selection: Color32::from_rgba_premultiplied(14, 9, 20, 29),
        stripe: rgb(0xF3, 0xF0, 0xF7),
        nonworking: rgb(0xED, 0xF0, 0xF4),
        holiday: rgb(255, 237, 223),
        day_line: rgb(0xE2, 0xE5, 0xEB),
        dependency: rgb(126, 140, 159),
        path_predecessor: rgb(134, 71, 162),
        path_driving: rgb(108, 46, 150),
        path_successor: rgb(129, 83, 31),
        path_driven: rgb(25, 83, 177),
        baseline: baseline_colors(jacaplan_formats::reports::BASELINE_COLORS),
        interim: rgb(105, 94, 37),
        progress: rgb(0x26, 0x8A, 0x60),
        in_progress: rgb(0x39, 0x7A, 0xCB),
        status_date: rgb(0x79, 0x52, 0xB3),
        unsaved: rgb(0xC5, 0x8A, 0x20),
        saved: rgb(0x26, 0x8A, 0x60),
        local: rgb(0x92, 0x99, 0xA8),
        shadow: Color32::from_rgba_premultiplied(2, 4, 8, 32),
    };

    pub const DARK: Self = Self {
        ink: rgb(0xEE, 0xF0, 0xF6),
        muted: rgb(0xA0, 0xA6, 0xB8),
        line: rgb(0x34, 0x37, 0x46),
        surface: rgb(0x14, 0x15, 0x1D),
        panel: rgb(0x1E, 0x20, 0x2C),
        accent: rgb(0xB3, 0x9A, 0xE8),
        secondary: rgb(0x90, 0x70, 0xCA),
        primary: rgb(0xB3, 0x9A, 0xE8),
        primary_hover: rgb(0xC1, 0xAB, 0xF0),
        primary_pressed: rgb(0xA3, 0x88, 0xDB),
        on_primary: Self::LIGHT.ink,
        critical: rgb(0xF8, 0x71, 0x80),
        critical_text: rgb(0xF8, 0x71, 0x80),
        warning_text: rgb(0xF5, 0xC4, 0x62),
        task_bar: rgb(0xB3, 0x9A, 0xE8),
        hover: rgb(0x29, 0x23, 0x36),
        pressed: rgb(0x3E, 0x30, 0x52),
        selected: rgb(0x34, 0x27, 0x47),
        cell_selection: rgb(0x34, 0x27, 0x47),
        chart_selection: Color32::from_rgba_premultiplied(16, 14, 21, 23),
        range_selection: Color32::from_rgba_premultiplied(22, 19, 29, 32),
        stripe: rgb(0x25, 0x27, 0x35),
        nonworking: rgb(0x19, 0x1A, 0x24),
        holiday: rgb(0x39, 0x2D, 0x22),
        day_line: rgb(0x34, 0x37, 0x46),
        dependency: rgb(128, 150, 179),
        path_predecessor: rgb(226, 158, 244),
        path_driving: rgb(194, 144, 255),
        path_successor: rgb(227, 192, 117),
        path_driven: rgb(129, 180, 255),
        baseline: [
            rgb(170, 154, 194),
            rgb(115, 183, 248),
            rgb(248, 159, 98),
            rgb(118, 200, 143),
            rgb(230, 148, 207),
            rgb(100, 198, 217),
            rgb(220, 187, 102),
            rgb(179, 150, 255),
            rgb(239, 145, 145),
            rgb(185, 201, 122),
            rgb(148, 180, 196),
        ],
        interim: rgb(222, 209, 115),
        progress: rgb(0x4A, 0xDE, 0xA0),
        in_progress: rgb(0x78, 0xAE, 0xF5),
        status_date: rgb(0xB3, 0x9A, 0xE8),
        unsaved: rgb(0xF5, 0xC4, 0x62),
        saved: rgb(0x4A, 0xDE, 0xA0),
        local: rgb(0x74, 0x7C, 0x90),
        shadow: Color32::from_black_alpha(120),
    };

    pub fn current(ctx: &Context) -> &'static Self {
        Self::for_dark_mode(ctx.theme() == Theme::Dark)
    }

    pub fn ui(ui: &Ui) -> &'static Self {
        Self::for_dark_mode(ui.visuals().dark_mode)
    }

    pub fn for_dark_mode(dark: bool) -> &'static Self {
        match choice::current().palette() {
            Some(palette) => palette,
            None if dark => &Self::DARK,
            None => &Self::LIGHT,
        }
    }
}

/// Switches the visual theme for this UI thread and restyles every widget.
pub(crate) fn apply(ctx: &Context, theme: ThemeChoice) {
    choice::store(theme);
    configure(ctx);
}

pub(crate) fn configure(ctx: &Context) {
    let theme_choice = choice::current();
    let desktop_theme =
        ctx.data(|data| data.get_temp::<Theme>(egui::Id::new("desktop-appearance")));
    ctx.set_theme(match theme_choice.dark() {
        None => egui::ThemePreference::System,
        Some(true) => egui::ThemePreference::Dark,
        Some(false) => egui::ThemePreference::Light,
    });
    ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(match theme_choice.dark() {
        None => match (ctx.system_theme(), desktop_theme) {
            (None, Some(Theme::Light)) => egui::SystemTheme::Light,
            (None, Some(Theme::Dark)) => egui::SystemTheme::Dark,
            _ => egui::SystemTheme::SystemDefault,
        },
        Some(true) => egui::SystemTheme::Dark,
        Some(false) => egui::SystemTheme::Light,
    }));
    let stroke_width = if theme_choice.high_visibility() {
        2.0_f32
    } else {
        1.0
    };
    let text_size = if theme_choice.high_visibility() {
        15.0
    } else {
        14.0
    };
    ctx.options_mut(|options| options.fallback_theme = desktop_theme.unwrap_or(Theme::Light));

    for theme in [Theme::Light, Theme::Dark] {
        let palette = Palette::for_dark_mode(theme == Theme::Dark);
        let mut style = (*ctx.style_of(theme)).clone();
        style.interaction.tooltip_delay = 0.0;
        style.interaction.show_tooltips_only_when_still = false;
        let visuals = &mut style.visuals;
        visuals.panel_fill = palette.surface;
        visuals.window_fill = palette.panel;
        visuals.window_stroke = Stroke::new(stroke_width, palette.line);
        visuals.override_text_color = Some(palette.ink);
        visuals.weak_text_color = Some(palette.muted);
        visuals.faint_bg_color = palette.stripe;
        visuals.extreme_bg_color = match theme {
            Theme::Light => palette.panel,
            Theme::Dark => palette.surface,
        };
        visuals.hyperlink_color = palette.accent;
        visuals.warn_fg_color = palette.warning_text;
        visuals.error_fg_color = palette.critical_text;
        visuals.selection.bg_fill = palette.selected;
        visuals.selection.stroke = Stroke::new(stroke_width, palette.accent);
        visuals.widgets.noninteractive.bg_stroke.color = palette.line;
        for (widget, fill, border) in [
            (&mut visuals.widgets.inactive, palette.panel, palette.line),
            (&mut visuals.widgets.hovered, palette.hover, palette.accent),
            (&mut visuals.widgets.active, palette.pressed, palette.accent),
            (&mut visuals.widgets.open, palette.pressed, palette.line),
        ] {
            widget.bg_fill = fill;
            widget.weak_bg_fill = fill;
            widget.bg_stroke = Stroke::new(stroke_width, border);
            widget.fg_stroke.color = palette.ink;
        }
        style.spacing.item_spacing = egui::vec2(8.0, 7.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        for text_style in [egui::TextStyle::Body, egui::TextStyle::Button] {
            style
                .text_styles
                .insert(text_style, FontId::proportional(text_size));
        }
        style.spacing.menu_margin = egui::Margin::same(7);
        visuals.menu_corner_radius = egui::CornerRadius::same(10);
        visuals.popup_shadow = egui::Shadow {
            offset: [0, 5],
            blur: 16,
            spread: 0,
            color: palette.shadow,
        };
        ctx.set_style_of(theme, style);
    }
}

// Winit does not supply an OS theme on Linux. Keep desktop portal calls off the UI thread.
#[cfg(target_os = "linux")]
pub(crate) mod linux {
    use ashpd::desktop::settings::{ColorScheme, Settings};
    use futures_lite::{StreamExt, future};
    use std::sync::mpsc::{self, Receiver};

    use super::{Context, Theme, egui};

    pub fn watch(ctx: &Context) -> Receiver<Theme> {
        let (send, updates) = mpsc::channel();
        let ctx = ctx.clone();
        let _ = std::thread::Builder::new()
            .name("desktop-appearance".into())
            .spawn(move || {
                future::block_on(async {
                    let Ok(settings) = Settings::new().await else {
                        return;
                    };
                    let changes = settings.receive_color_scheme_changed().await;
                    let publish = |scheme| {
                        let theme = match scheme {
                            ColorScheme::PreferDark => Theme::Dark,
                            ColorScheme::PreferLight | ColorScheme::NoPreference => Theme::Light,
                        };
                        send.send(theme).map(|()| ctx.request_repaint())
                    };
                    if let Ok(scheme) = settings.color_scheme().await
                        && publish(scheme).is_err()
                    {
                        return;
                    }
                    if let Ok(changes) = changes {
                        let mut changes = std::pin::pin!(changes);
                        while let Some(scheme) = changes.next().await {
                            if publish(scheme).is_err() {
                                break;
                            }
                        }
                    }
                });
            });
        updates
    }

    pub fn apply(ctx: &Context, updates: &Receiver<Theme>) {
        if let Some(theme) = updates.try_iter().last() {
            ctx.data_mut(|data| data.insert_temp(egui::Id::new("desktop-appearance"), theme));
            ctx.options_mut(|options| options.fallback_theme = theme);
            if ctx.system_theme().is_none() && super::choice::current().dark().is_none() {
                let decorations = match theme {
                    Theme::Dark => egui::SystemTheme::Dark,
                    Theme::Light => egui::SystemTheme::Light,
                };
                ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(decorations));
            }
        }
    }
}
