use super::{InstallPhase, State, UPDATES, Updates, bundled_notes, titlebar};
use crate::{menu, table, theme::Palette};
use eframe::egui::{
    self, Align, Button, Context, Frame, Layout, RichText, Sense, Stroke, Ui, vec2,
};
use std::{sync::atomic::Ordering, time::Duration};

impl Updates {
    pub(crate) fn titlebar_controls(&self, ui: &mut Ui) {
        let mut state = self.0.lock();
        // This end of the title bar is laid out from right to left.
        if let Some(release) = state.available_update() {
            let label = if state.phase.is_some() {
                "Updating…".to_owned()
            } else {
                format!("Update to {}", release.version)
            };
            if update_button(ui, &label).clicked() {
                state.open = true;
            }
            ui.add_space(3.0);
        }
        let tooltip = if state.installed.is_some() {
            "Update installed. Open release notes and restart options."
        } else if state.updates_disabled || state.release.is_some() {
            "View release notes"
        } else {
            "View release notes and check for updates"
        };
        let version = ui.push_id("installed-version", |ui| {
            ui.spacing_mut().button_padding = vec2(8.0, 3.0);
            ui.add(
                Button::new(
                    RichText::new(titlebar::VERSION)
                        .size(13.0)
                        .color(Palette::ui(ui).ink),
                )
                .stroke(Stroke::NONE)
                .frame_when_inactive(false)
                .corner_radius(6)
                .min_size(vec2(0.0, 24.0)),
            )
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(tooltip)
        });
        if version.inner.clicked() {
            state.open = true;
            if state.release.is_none() {
                state.check(ui.ctx());
            }
        }
    }
}

fn update_button(ui: &mut Ui, label: &str) -> egui::Response {
    let palette = Palette::ui(ui);
    let font = egui::FontId::proportional(13.0);
    let text = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, palette.on_primary);
    let width = text.size().x + 28.0;
    // Leave space for Help, the running version and the compact master toolbar.
    let compact = ui.available_width() - width < 490.0;
    // Keep the pointer target easy to hit even with a slim highlight.
    let (_, target) = ui.allocate_space(vec2(if compact { 26.0 } else { width }, 24.0));
    let rect = egui::Rect::from_center_size(
        target.center(),
        vec2(if compact { 18.0 } else { width }, 18.0),
    );
    let response = ui.interact(target, ui.id().with("available-update"), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    let fill = if response.is_pointer_button_down_on() {
        palette.primary_pressed
    } else if response.hovered() || response.has_focus() {
        palette.primary_hover
    } else {
        palette.primary
    };
    ui.painter().rect_filled(rect, 9, fill);
    let center = if compact {
        rect.center()
    } else {
        rect.left_center() + vec2(11.5, 0.0)
    };
    update_icon(ui, center, 3.6, palette.on_primary);
    if !compact {
        ui.painter().galley(
            rect.left_center() + vec2(21.0, -text.size().y / 2.0),
            text,
            palette.on_primary,
        );
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!("{label} — view release notes and update options"))
}

fn update_icon(ui: &Ui, center: egui::Pos2, radius: f32, color: egui::Color32) {
    let stroke = Stroke::new(radius * 0.24, color);
    for sign in [-1.0, 1.0] {
        let point = |x, y| center + vec2(x, y) * (sign * radius);
        let arc = (0..=12)
            .map(|i| {
                let angle = -1.2 + i as f32 * 0.2;
                point(angle.cos(), angle.sin())
            })
            .collect::<Vec<_>>();
        ui.painter().add(egui::Shape::line(arc, stroke));
        ui.painter().add(egui::Shape::line(
            vec![point(0.58, 0.41), point(0.36, 0.93), point(0.9, 1.15)],
            stroke,
        ));
    }
}

fn update_now(ui: &mut Ui) -> egui::Response {
    ui.scope(|ui| {
        let palette = Palette::ui(ui);
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = palette.primary;
        widgets.hovered.weak_bg_fill = palette.primary_hover;
        widgets.active.weak_bg_fill = palette.primary_pressed;
        ui.add(
            Button::new(table::bold(RichText::new("Update now")).color(palette.on_primary))
                .min_size(vec2(120.0, 34.0))
                .stroke(Stroke::NONE),
        )
    })
    .inner
}

impl State {
    pub(super) fn show_dialog(&mut self, ctx: &Context, native: bool, can_restart: bool) {
        let palette = Palette::current(ctx);
        let margin = egui::Margin::symmetric(16, 12);
        if native {
            egui::CentralPanel::default()
                .frame(Frame::new().fill(palette.panel).inner_margin(margin))
                .show(ctx, |ui| self.content(ui, can_restart));
        } else {
            let size =
                egui::Vec2::from(UPDATES.size).min(ctx.screen_rect().size() - vec2(32.0, 32.0));
            let modal = egui::Modal::new(egui::Id::new("software-updates"))
                .frame(
                    Frame::popup(&ctx.style())
                        .fill(palette.panel)
                        .corner_radius(12)
                        .inner_margin(margin),
                )
                .show(ctx, |ui| {
                    let inner = size - margin.sum();
                    ui.set_width(inner.x);
                    ui.set_height(inner.y);
                    self.content(ui, can_restart);
                });
            if modal.should_close() {
                self.open = false;
            }
        }
    }

    fn content(&mut self, ui: &mut Ui, can_restart: bool) {
        let palette = Palette::ui(ui);
        let available = self.release.as_ref().is_some_and(|r| r.newer)
            && self.job.is_none()
            && self.installed.is_none()
            && !self.updates_disabled;
        let title = if self.installed.is_some() {
            "Update installed"
        } else if self.phase.is_some() {
            "Updating JacaPlan"
        } else if available {
            "Update available"
        } else {
            "Release notes"
        };
        ui.spacing_mut().item_spacing.y = 9.0;
        ui.spacing_mut().interact_size.y = 30.0;
        let widgets = &mut ui.visuals_mut().widgets;
        widgets.inactive.weak_bg_fill = palette.surface;
        for state in [
            &mut widgets.inactive,
            &mut widgets.hovered,
            &mut widgets.active,
        ] {
            state.corner_radius = egui::CornerRadius::same(7);
        }
        ui.horizontal(|ui| {
            let (icon, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
            update_icon(ui, icon.center(), 7.5, palette.accent);
            ui.label(table::bold(RichText::new(title).size(17.0)));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add(
                        Button::new(RichText::new("×").size(20.0).color(palette.muted))
                            .frame_when_inactive(false)
                            .stroke(Stroke::NONE),
                    )
                    .on_hover_text("Close")
                    .clicked()
                {
                    self.open = false;
                }
            });
        });
        ui.separator();
        ui.add_space(2.0);
        self.summary(ui, can_restart);

        // Lay out the actions from the bottom so only the release notes scroll.
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.scope(|ui| self.actions(ui, available, can_restart));
            ui.separator();
            if available {
                self.browser_download(ui);
            } else if self.target.is_some() && !self.updates_disabled && self.installed.is_none() {
                self.automatic_checks(ui);
            }
            ui.with_layout(Layout::top_down(Align::Min), |ui| self.notes(ui));
        });
    }

    fn summary(&self, ui: &mut Ui, can_restart: bool) {
        if let Some(InstallPhase::Downloading { bytes, size }) = &self.phase {
            let fraction = bytes.load(Ordering::Relaxed) as f32 / *size as f32;
            ui.label("Downloading update…");
            ui.add(egui::ProgressBar::new(fraction).show_percentage());
            ui.ctx().request_repaint_after(Duration::from_millis(150));
        } else if matches!(self.phase, Some(InstallPhase::Installing)) {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Installing update…");
            });
        } else if self.job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Checking for updates…");
            });
        } else if self.installed.is_some() {
            ui.label("Restart to use the updated app.");
            if !can_restart {
                ui.weak("Save or close your work, then return here to restart.");
            }
        } else if let Some(release) = self.release.as_ref().filter(|r| r.newer) {
            ui.label(
                RichText::new(format!("JacaPlan {} is available.", release.version)).size(15.0),
            );
            ui.weak(concat!("You have ", env!("CARGO_PKG_VERSION"), "."));
        } else {
            ui.label(format!("JacaPlan {}", titlebar::VERSION));
            if self.updates_disabled {
                ui.weak("This build has no update repository. Use your original installation method to update JacaPlan.");
            } else if self.error.is_none() {
                ui.weak("JacaPlan is up to date.");
            }
        }
    }

    fn notes(&self, ui: &mut Ui) {
        let palette = Palette::ui(ui);
        let notes = self
            .release
            .as_ref()
            .filter(|release| release.newer || !release.notes.trim().is_empty())
            .map(|release| release.notes.trim())
            .unwrap_or_else(|| bundled_notes());
        Frame::new()
            .stroke(ui.visuals().window_stroke)
            .corner_radius(7)
            .inner_margin(egui::Margin::symmetric(12, 9))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt(("update-details", self.release.as_ref().map(|r| &r.version), self.error.is_some(), self.settings_error))
                    .auto_shrink([false, false])
                    .min_scrolled_height(20.0)
                    .show(ui, |ui| {
                        if let Some(error) = &self.error {
                            ui.colored_label(palette.critical_text, error);
                        }
                        if self.settings_error {
                            ui.colored_label(palette.critical_text, "Could not save update preferences. They apply to this session only.");
                        }
                        if notes.is_empty() {
                            ui.weak("No release notes were provided for this version.");
                        } else {
                            crate::markdown::show(ui, notes, crate::markdown::Source::ReleaseNotes);
                        }
                    });
            });
    }

    fn automatic_checks(&mut self, ui: &mut Ui) {
        if ui
            .checkbox(
                &mut self.preferences.automatic,
                "Check for updates automatically",
            )
            .changed()
        {
            self.persist(ui.ctx());
        }
    }

    fn browser_download(&mut self, ui: &mut Ui) {
        let hint = ui
            .horizontal(|ui| {
                let Some(release) = self.release.as_ref() else {
                    return String::new();
                };
                let (label, url, hint) = if let Some(package) = &release.package {
                    (
                        "Download in web browser",
                        &package.browser_url,
                        format!("Your browser will download {}.", package.binary.name),
                    )
                } else {
                    (
                        "View release on GitHub",
                        &release.page,
                        "This release has no signed download for this platform.".to_owned(),
                    )
                };
                if ui.button(label).on_hover_text(url).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    menu::dropdown(ui, "Settings", 276.0, false, |ui| {
                        if self.target.is_some() {
                            self.automatic_checks(ui);
                        } else {
                            ui.weak("Use your original installation method to update this copy.");
                        }
                        if menu::item(ui, "Check now").clicked() {
                            self.check(ui.ctx());
                            ui.close();
                        }
                    });
                });
                hint
            })
            .inner;
        ui.weak(hint);
    }

    fn actions(&mut self, ui: &mut Ui, available: bool, can_restart: bool) {
        let installable = available
            && self.target.is_some()
            && self.release.as_ref().is_some_and(|r| r.package.is_some());
        ui.spacing_mut().button_padding.x = 14.0;
        ui.spacing_mut().interact_size.y = 34.0;
        let row = vec2(ui.available_width(), 34.0);
        let right = Layout::right_to_left(Align::Center);
        let stacked = installable && row.x < 430.0;
        let mut install = false;
        if stacked {
            install = ui
                .allocate_ui_with_layout(row, right, |ui| update_now(ui).clicked())
                .inner;
        }
        ui.allocate_ui_with_layout(row, right, |ui| {
            if available {
                if installable && !stacked {
                    install = update_now(ui).clicked();
                }
                let skip = ui.button("Skip this version").clicked();
                let remind = ui
                    .button("Remind me later")
                    .on_hover_text("Remind me in three days")
                    .clicked();
                if skip || remind {
                    let version = self
                        .release
                        .as_ref()
                        .expect("available update")
                        .version
                        .to_string();
                    self.preferences.skipped = skip.then(|| version.clone());
                    self.preferences.remind =
                        remind.then(|| (version, chrono::Utc::now().timestamp() + 3 * 86400));
                    self.persist(ui.ctx());
                    self.open = false;
                }
            } else {
                if self.installed.is_some() && can_restart && menu::primary(ui, "Restart").clicked()
                {
                    self.restart = true;
                }
                if ui.button("Close").clicked() {
                    self.open = false;
                }
                if !self.updates_disabled
                    && self.installed.is_none()
                    && ui
                        .add_enabled(self.job.is_none(), Button::new("Check now"))
                        .clicked()
                {
                    self.check(ui.ctx());
                }
            }
        });
        if install {
            self.install_update(ui.ctx());
        }
    }
}
