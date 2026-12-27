//! Help controls shared by the planner and both master views.
mod licences;
#[cfg(test)]
mod tests;

use crate::{board::Walkthrough, menu, theme::Palette};
use eframe::egui::{
    self, Align, Align2, Context, FontId, Id, Layout, Popup, Response, RichText, Ui, vec2,
};

const HELP: &str = "Help";
const WALKTHROUGH: &str = "Walkthrough";
const ABOUT: &str = "About JacaPlan";
const REPORT: &str = "Report an issue";
const DEFAULT_ISSUE_URL: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/issues/new");

// Local builds and the crash reporter share the public tracker. Releases of
// forks set the destination at build time, independently of update checks.
pub(super) fn issue_url() -> Option<url::Url> {
    let destination = option_env!("JACAPLAN_GITHUB_ISSUE_URL").unwrap_or(DEFAULT_ISSUE_URL);
    let url = url::Url::parse(destination).ok()?;
    (url.scheme() == "https" && url.host_str() == Some("github.com")).then_some(url)
}

fn report(response: Response, url: &url::Url) {
    let response = response.on_hover_text(url.as_str());
    if response.clicked() {
        response.ctx.open_url(egui::OpenUrl::new_tab(url.as_str()));
    }
}

fn icon(ui: &Ui, center: egui::Pos2) {
    let palette = Palette::ui(ui);
    ui.painter().circle_filled(center, 8.5, palette.ink);
    ui.painter().text(
        center,
        Align2::CENTER_CENTER,
        "?",
        FontId::proportional(14.0),
        palette.panel,
    );
}

pub(super) fn help_button(ui: &mut Ui) {
    let (_, rect) = ui.allocate_space(vec2(24.0, 24.0));
    let help = ui
        .interact(rect, Id::new("help-button"), egui::Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    help.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, HELP));
    let open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&help));
    ui.ctx()
        .accesskit_node_builder(help.id, |node| node.set_expanded(open));
    if open || help.hovered() || help.has_focus() {
        let palette = Palette::ui(ui);
        ui.painter().rect_filled(
            rect,
            5,
            if open {
                palette.selected
            } else {
                palette.hover
            },
        );
    }
    icon(ui, help.rect.center());
    Popup::menu(&help)
        .style(menu::popup_style)
        .width(175.0)
        .show(|ui| {
            for label in [WALKTHROUGH, ABOUT] {
                if menu::item(ui, label).clicked() {
                    ui.data_mut(|data| data.insert_temp(Id::new(HELP), label));
                    ui.close();
                }
            }
            if let Some(url) = issue_url() {
                menu::divider(ui);
                report(menu::item(ui, REPORT), &url);
            }
        });
    if !open {
        help.on_hover_text(HELP);
    }
}

pub(super) enum Help {
    Walkthrough(Walkthrough),
    About(About),
}

#[derive(Default)]
pub(super) struct About {
    licences: licences::Browser,
    copied: bool,
}

fn build_info() -> String {
    let mut info = format!("Version {}", env!("CARGO_PKG_VERSION"));
    if let Some(sha) = option_env!("GITHUB_SHA")
        && sha.len() >= 8
        && sha.bytes().all(|b| b.is_ascii_hexdigit())
    {
        info.push_str(&format!(" · commit {}", &sha[..8]));
    }
    if let Ok(seconds) = env!("JACAPLAN_BUILD_TIMESTAMP").parse()
        && let Some(date) = chrono::DateTime::from_timestamp(seconds, 0)
    {
        info.push_str(&format!(" · built {}", date.date_naive()));
    }
    info
}

pub(super) fn show(ctx: &Context, state: &mut Option<Help>) {
    match ctx.data_mut(|data| data.remove_temp::<&'static str>(Id::new(HELP))) {
        Some(WALKTHROUGH) => *state = Some(Help::Walkthrough(Walkthrough::new())),
        Some(ABOUT) => *state = Some(Help::About(About::default())),
        _ => {}
    }
    let Some(help) = state else { return };
    let close = ctx.input(|input| input.viewport().close_requested())
        || match help {
            Help::Walkthrough(walkthrough) => walkthrough.show(ctx),
            Help::About(about) => show_about(ctx, about),
        };
    if close {
        *state = None;
    }
}

fn show_about(ctx: &Context, about: &mut About) -> bool {
    let palette = Palette::current(ctx);
    let frame = egui::Frame::popup(&ctx.style())
        .fill(palette.panel)
        .inner_margin(egui::Margin::symmetric(16, 12))
        .corner_radius(12);
    let modal = egui::Modal::new(Id::new("about-jacaplan"))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width((ctx.screen_rect().width() - 56.0).clamp(160.0, 624.0));
            ui.spacing_mut().item_spacing.y = 9.0;
            ui.spacing_mut().interact_size.y = 32.0;
            let widgets = &mut ui.visuals_mut().widgets;
            widgets.inactive.weak_bg_fill = palette.surface;
            for state in [
                &mut widgets.inactive,
                &mut widgets.hovered,
                &mut widgets.active,
            ] {
                state.corner_radius = egui::CornerRadius::same(6);
            }
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), egui::Sense::hover());
                icon(ui, rect.center());
                ui.label(RichText::new(ABOUT).size(17.0).strong());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(egui::Button::new(RichText::new("×").size(18.0)).frame(false))
                        .on_hover_text("Close")
                        .clicked()
                    {
                        ui.close();
                    }
                });
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height((ctx.screen_rect().height() - 165.0).max(80.0))
                .auto_shrink([false, true])
                .show(ui, |ui| about.content(ui));
            ui.separator();
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), ui.spacing().interact_size.y),
                Layout::right_to_left(Align::Center),
                |ui| {
                    if ui.button("Close").clicked() {
                        ui.close();
                    }
                },
            );
        });
    modal.should_close()
}

impl About {
    fn content(&mut self, ui: &mut Ui) {
        let build = build_info();
        ui.add(egui::Label::new(&build).selectable(true));
        ui.weak("Open-source project planning in Rust. Licensed under MIT or Apache-2.0.");
        ui.horizontal_wrapped(|ui| {
            if ui.button("View on GitHub").clicked() {
                ui.ctx()
                    .open_url(egui::OpenUrl::new_tab(env!("CARGO_PKG_REPOSITORY")));
            }
            if let Some(url) = issue_url() {
                report(ui.button(REPORT), &url);
            }
        });
        ui.horizontal_wrapped(|ui| {
            if ui.button("Copy diagnostic information").clicked() {
                ui.ctx().copy_text(format!(
                    "JacaPlan {build}\nTarget: {}",
                    env!("JACAPLAN_TARGET")
                ));
                self.copied = true;
            }
            if self.copied {
                ui.weak("Copied");
            }
        });
        ui.add_space(3.0);
        self.licences.show(ui);
    }
}
