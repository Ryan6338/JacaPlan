//! Everything here travels inside the signed executable. Parse the dependency
//! index only on first use, and lay out just the selected package's notices.
use crate::{markdown, menu, theme::Palette};
use eframe::egui::{self, RichText, Ui};
use serde::Deserialize;
use std::sync::OnceLock;

const ATTRIBUTION: &str = include_str!("../../ATTRIBUTION.md");
const NOTICE: &str = include_str!("../../NOTICE");
const MIT: &str = include_str!("../../LICENSE-MIT");
const APACHE: &str = include_str!("../../LICENSE-APACHE");

const FONTS: &[(&str, &str)] = &[
    (
        "Ubuntu Bold, Bold Italic and Light Italic · reports",
        include_str!("../../crates/formats/assets/report-fonts/LICENCE.txt"),
    ),
    (
        "Ubuntu Light",
        concat!(
            "Copyright 2011 Canonical Ltd.\n\n",
            include_str!("../../licenses/third-party/egui-default-fonts/UFL.txt")
        ),
    ),
    (
        "Noto Emoji",
        concat!(
            "Copyright 2013 Google Inc. All Rights Reserved.\n\n",
            include_str!("../../licenses/third-party/egui-default-fonts/OFL.txt")
        ),
    ),
    (
        "Noto Sans Arabic, Hebrew and Devanagari",
        include_str!("../../crates/formats/assets/gantt-fonts/NOTO-LICENSE.txt"),
    ),
    (
        "Droid Sans Fallback",
        concat!(
            include_str!("../../crates/formats/assets/gantt-fonts/DROID-NOTICE.txt"),
            "\n",
            include_str!("../../LICENSE-APACHE")
        ),
    ),
    (
        "Hack Regular",
        include_str!("../../licenses/third-party/egui-default-fonts/Hack-Regular.txt"),
    ),
    (
        "Emoji icon font",
        include_str!(
            "../../licenses/third-party/egui-default-fonts/emoji-icon-font-mit-license.txt"
        ),
    ),
];

#[derive(Deserialize)]
struct Package {
    name: String,
    license: String,
    files: Vec<(String, usize)>,
}

#[derive(Deserialize)]
struct Inventory {
    packages: Vec<Package>,
    texts: Vec<String>,
}

fn inventory() -> &'static Inventory {
    static INVENTORY: OnceLock<Inventory> = OnceLock::new();
    INVENTORY.get_or_init(|| {
        serde_json::from_str(include_str!("../../licenses/desktop.json"))
            .expect("invalid embedded desktop licence inventory")
    })
}

#[test]
fn embedded_notices_resolve_for_every_package() {
    let data = inventory();
    for package in &data.packages {
        assert!(
            !package.license.is_empty() && !package.files.is_empty(),
            "{}",
            package.name
        );
        for (name, id) in &package.files {
            assert!(!name.is_empty() && !data.texts[*id].trim().is_empty());
        }
    }
    for (name, required) in [
        ("webpki-roots ", "Community Data License Agreement"),
        ("ring ", "BoringSSL"),
        ("egui ", "Emil Ernerfeldt"),
        ("unicode-ident ", "UNICODE"),
    ] {
        let package = data
            .packages
            .iter()
            .find(|p| p.name.starts_with(name))
            .unwrap();
        assert!(
            package
                .files
                .iter()
                .any(|(_, id)| data.texts[*id].contains(required)),
            "{name}"
        );
    }
    assert!(FONTS.iter().all(|(_, text)| text.contains("Copyright")));
}

fn section(ui: &mut Ui, label: &str, contents: impl FnOnce(&mut Ui)) {
    let palette = Palette::ui(ui);
    ui.add_space(2.0);
    let header = egui::CollapsingHeader::new(RichText::new(label).strong().color(palette.muted))
        .show_unindented(ui, contents)
        .header_response
        .rect;
    if header.right() + 12.0 < ui.max_rect().right() {
        ui.painter().hline(
            header.right() + 12.0..=ui.max_rect().right(),
            header.center().y,
            egui::Stroke::new(1.0_f32, palette.line),
        );
    }
}

fn document(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(text.trim()).wrap().selectable(true));
}

#[derive(Default)]
pub(super) struct Browser {
    filter: String,
    selected: Option<usize>,
}

impl Browser {
    pub(super) fn show(&mut self, ui: &mut Ui) {
        section(ui, "ATTRIBUTIONS (ATTRIBUTION.MD)", |ui| {
            document(ui, NOTICE);
            ui.separator();
            markdown::show(ui, ATTRIBUTION, markdown::Source::Attribution);
        });
        section(ui, "FONTS", |ui| {
            for &(name, notice) in FONTS {
                ui.collapsing(name, |ui| document(ui, notice));
            }
        });
        section(ui, "LICENCES", |ui| {
            ui.collapsing("JacaPlan · MIT", |ui| document(ui, MIT));
            ui.collapsing("JacaPlan · Apache License 2.0", |ui| document(ui, APACHE));
            ui.collapsing("Rust standard library", |ui| {
                ui.label(
                    "Copyright The Rust Project Developers. Licensed under Apache-2.0 or MIT.",
                );
                document(ui, APACHE);
            });
            ui.separator();
            self.dependencies(ui);
        });
    }

    fn dependencies(&mut self, ui: &mut Ui) {
        let data = inventory();
        ui.strong("Third-party software");
        ui.weak("Includes dependencies for Windows, macOS and Linux.");
        let changed = ui
            .add(
                egui::TextEdit::singleline(&mut self.filter)
                    .hint_text("Find a dependency…")
                    .desired_width(f32::INFINITY),
            )
            .changed();
        let filter = self.filter.trim().to_ascii_lowercase();
        let mut matches = data
            .packages
            .iter()
            .enumerate()
            .filter(|(_, p)| p.name.to_ascii_lowercase().contains(&filter))
            .peekable();
        if changed {
            self.selected = matches.peek().map(|(index, _)| *index);
        }
        if matches.peek().is_none() {
            ui.weak("No matching dependencies");
            return;
        }
        let current = self
            .selected
            .map_or("Choose a dependency", |i| data.packages[i].name.as_str());
        menu::combo("dependency")
            .accessible_name("Dependency")
            .selected_text(current)
            .width(ui.available_width())
            .truncate()
            .show_ui(ui, |ui| {
                for (index, package) in matches {
                    ui.selectable_value(&mut self.selected, Some(index), &package.name);
                }
            });
        if let Some(index) = self.selected {
            let package = &data.packages[index];
            ui.strong(&package.license);
            for (name, id) in &package.files {
                ui.separator();
                ui.weak(name);
                let text = &data.texts[*id];
                // Some licences use a .md suffix for preformatted legal text.
                // Others, including the Mozilla root data terms, have no suffix.
                if text.starts_with("# ") {
                    markdown::show(ui, text, markdown::Source::Licence);
                } else {
                    document(ui, text);
                }
            }
        }
    }
}
