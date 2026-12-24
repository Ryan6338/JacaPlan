//! The user's chosen visual theme, kept per UI thread and saved between sessions.

use super::Palette;
use std::{cell::Cell, fs, path::Path};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
    Harbour,
    Neon,
    Monochrome,
    HighContrast,
    Sunlight,
}

impl ThemeChoice {
    pub(crate) const ALL: [Self; 8] = [
        Self::System,
        Self::Light,
        Self::Dark,
        Self::Harbour,
        Self::Neon,
        Self::Monochrome,
        Self::HighContrast,
        Self::Sunlight,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::System => "Match system",
            Self::Light => "Jacaranda Light",
            Self::Dark => "Jacaranda Dark",
            Self::Harbour => "Harbour",
            Self::Neon => "Neon",
            Self::Monochrome => "Monochrome",
            Self::HighContrast => "High contrast (accessibility)",
            Self::Sunlight => "Sunlight (outdoor)",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
            Self::Harbour => "harbour",
            Self::Neon => "neon",
            Self::Monochrome => "monochrome",
            Self::HighContrast => "high-contrast",
            Self::Sunlight => "sunlight",
        }
    }

    /// `None` follows the desktop's light or dark setting.
    pub(crate) fn palette(self) -> Option<&'static Palette> {
        Some(match self {
            Self::System => return None,
            Self::Light => &Palette::LIGHT,
            Self::Dark => &Palette::DARK,
            Self::Harbour => &Palette::HARBOUR,
            Self::Neon => &Palette::NEON,
            Self::Monochrome => &Palette::MONOCHROME,
            Self::HighContrast => &Palette::HIGH_CONTRAST,
            Self::Sunlight => &Palette::SUNLIGHT,
        })
    }

    pub(crate) fn dark(self) -> Option<bool> {
        match self {
            Self::System => None,
            Self::Light | Self::Monochrome | Self::Sunlight => Some(false),
            _ => Some(true),
        }
    }

    /// Themes for hard viewing conditions get thicker outlines and larger text.
    pub(crate) fn high_visibility(self) -> bool {
        matches!(self, Self::HighContrast | Self::Sunlight)
    }
}

thread_local! {
    static CURRENT: Cell<ThemeChoice> = const { Cell::new(ThemeChoice::System) };
}

pub(crate) fn current() -> ThemeChoice {
    CURRENT.with(Cell::get)
}

pub(super) fn store(choice: ThemeChoice) {
    CURRENT.with(|current| current.set(choice));
}

pub(crate) fn load(path: &Path) -> ThemeChoice {
    let saved = fs::read_to_string(path).unwrap_or_default();
    if saved.trim() == "tokyo-night" {
        return ThemeChoice::Harbour;
    }
    ThemeChoice::ALL
        .into_iter()
        .find(|choice| choice.key() == saved.trim())
        .unwrap_or_default()
}

pub(crate) fn save(path: &Path, choice: ThemeChoice) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    jacaplan_formats::atomic::private(path, choice.key().as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{Color32, Context, RawInput};

    fn luminance(color: Color32) -> f64 {
        let channel = |value: u8| {
            let value = f64::from(value) / 255.0;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(color.r()) + 0.7152 * channel(color.g()) + 0.0722 * channel(color.b())
    }

    fn contrast(a: Color32, b: Color32) -> f64 {
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn every_theme_meets_wcag_contrast() {
        for choice in ThemeChoice::ALL {
            let Some(palette) = choice.palette() else {
                continue;
            };
            // AA for ordinary themes; AAA for the accessibility and outdoor themes.
            let (text, marks) = if choice.high_visibility() {
                (7.0, 4.5)
            } else {
                (4.5, 3.0)
            };
            for background in [palette.surface, palette.panel, palette.stripe] {
                for (name, color, minimum) in [
                    ("ink", palette.ink, text),
                    ("muted", palette.muted, text),
                    ("critical", palette.critical, marks),
                    ("task bars", palette.task_bar, marks),
                ] {
                    let ratio = contrast(color, background);
                    assert!(
                        ratio >= minimum,
                        "{choice:?} {name} is {ratio:.2}:1 against {background:?}"
                    );
                }
            }
            assert!(
                contrast(palette.on_primary, palette.primary) >= text,
                "{choice:?} button text"
            );
            assert!(
                contrast(palette.ink, palette.selected) >= text,
                "{choice:?} selected row and template button text"
            );
            assert!(
                contrast(palette.accent, palette.panel) >= marks,
                "{choice:?} template button outline"
            );
        }
    }

    #[test]
    fn sunlight_theme_is_built_for_glare() {
        let palette = &Palette::SUNLIGHT;
        assert_eq!(
            (palette.surface, palette.panel, palette.ink),
            (Color32::WHITE, Color32::WHITE, Color32::BLACK)
        );
        assert!(contrast(palette.ink, palette.surface) >= 21.0);
        assert!(
            contrast(palette.task_bar, palette.panel) >= 7.0,
            "task bars stay visible in glare"
        );
        assert!(ThemeChoice::Sunlight.high_visibility());
    }

    #[test]
    fn applying_a_theme_switches_palette_and_dark_mode() {
        let ctx = Context::default();
        for (choice, expected, dark) in [
            (ThemeChoice::Harbour, &Palette::HARBOUR, true),
            (ThemeChoice::Sunlight, &Palette::SUNLIGHT, false),
            (ThemeChoice::Light, &Palette::LIGHT, false),
            (ThemeChoice::Dark, &Palette::DARK, true),
            (ThemeChoice::System, &Palette::LIGHT, false),
        ] {
            super::super::apply(&ctx, choice);
            let _ = ctx.run(RawInput::default(), |ctx| {
                assert_eq!(ctx.style().visuals.dark_mode, dark, "{choice:?}");
                let palette = Palette::current(ctx);
                assert_eq!(
                    (palette.surface, palette.task_bar, palette.critical),
                    (expected.surface, expected.task_bar, expected.critical),
                    "{choice:?}"
                );
                assert_eq!(ctx.style().visuals.panel_fill, expected.surface);
            });
        }
    }

    #[test]
    fn jacaranda_status_text_and_buttons_remain_readable() {
        for palette in [Palette::LIGHT, Palette::DARK] {
            for ink in [palette.critical_text, palette.warning_text] {
                for background in [palette.surface, palette.panel, palette.selected] {
                    assert!(contrast(ink, background) >= 4.5);
                }
            }
            for fill in [
                palette.primary,
                palette.primary_hover,
                palette.primary_pressed,
            ] {
                assert!(contrast(palette.on_primary, fill) >= 4.5);
            }
        }
    }

    #[test]
    fn choice_round_trips_through_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/theme");
        assert_eq!(load(&path), ThemeChoice::System, "missing file falls back");
        for choice in ThemeChoice::ALL {
            save(&path, choice).unwrap();
            assert_eq!(load(&path), choice);
        }
        fs::write(&path, "unknown").unwrap();
        assert_eq!(load(&path), ThemeChoice::System);
    }
}
