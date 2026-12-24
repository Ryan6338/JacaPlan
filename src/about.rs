//! Help controls shared by the planner and both master views.
mod licences;
#[cfg(test)]
mod tests;

use crate::{menu, theme::Palette};
use eframe::egui::{
    self, Align, Align2, Context, FontId, Id, Layout, Popup, Response, RichText, Ui, vec2,
};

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

fn icon_button(ui: &mut Ui, label: &str) -> Response {
    let (_, rect) = ui.allocate_space(vec2(24.0, 24.0));
    let response = ui.interact(rect, Id::new(("help", label)), egui::Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label));
    if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 5, Palette::ui(ui).hover);
    }
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn help_button(ui: &mut Ui) {
    let help = icon_button(ui, ABOUT);
    icon(ui, help.rect.center());
    if help.on_hover_text(ABOUT).clicked() {
        ui.data_mut(|data| data.insert_temp(Id::new(ABOUT), true));
    }
}

pub(super) fn controls(ui: &mut Ui, midpoint: f32, title: &str) {
    let Some(url) = issue_url() else {
        return help_button(ui);
    };
    // Keep room for the save status and a centred, draggable caption. The
    // available span already excludes the version and native window controls.
    let measure = |label: &str, font| {
        ui.painter()
            .layout_no_wrap(label.to_owned(), font, Palette::ui(ui).ink)
            .size()
            .x
    };
    let half_caption = measure(title, egui::TextStyle::Button.resolve(ui.style())) * 0.5;
    let status = measure("Saving shared project", FontId::proportional(12.0)) + 36.0;
    let width = measure(REPORT, FontId::proportional(12.0)) + 16.0;
    let space =
        ui.available_rect_before_wrap().right() - midpoint - 24.0 - ui.spacing().item_spacing.x;
    if space >= status + half_caption.clamp(60.0, 150.0) + width {
        help_button(ui);
        ui.spacing_mut().button_padding = vec2(8.0, 3.0);
        ui.spacing_mut().interact_size.y = 22.0;
        report(
            ui.add(egui::Button::new(RichText::new(REPORT).size(12.0)).corner_radius(6)),
            &url,
        );
    } else {
        let arrow = icon_button(ui, "More help");
        let open = Popup::is_id_open(ui.ctx(), Popup::default_response_id(&arrow));
        ui.ctx()
            .accesskit_node_builder(arrow.id, |node| node.set_expanded(open));
        menu::chevron(ui, arrow.rect.center(), Palette::ui(ui).ink, open);
        Popup::menu(&arrow)
            .style(menu::popup_style)
            .width(175.0)
            .show(|ui| {
                report(menu::item(ui, REPORT), &url);
                if menu::item(ui, ABOUT).clicked() {
                    ui.data_mut(|data| data.insert_temp(Id::new(ABOUT), true));
                }
            });
        if !open {
            arrow.on_hover_text("More help · Report an issue");
        }
        help_button(ui);
    }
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

pub(super) fn show(ctx: &Context, state: &mut Option<About>) {
    if ctx.data_mut(|data| data.remove_temp::<bool>(Id::new(ABOUT))) == Some(true) {
        *state = Some(About::default());
    }
    let Some(about) = state else { return };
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
    if modal.should_close() {
        *state = None;
    }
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
