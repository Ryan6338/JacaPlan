//! Shared text renderer for the desktop's credits, notices and release notes.
//! Images contribute only their alt text. HTML is never executed.
use eframe::egui::{self, FontFamily, RichText, TextStyle, Ui};
use jacaplan_formats::reports::design::ReportTextFace;
use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd, TextMergeStream};
use url::Url;

#[derive(Clone, Copy)]
pub(super) enum Source {
    Attribution,
    Licence,
    ReleaseNotes,
}

impl Source {
    fn link(self, target: &str) -> Option<Url> {
        // Release notes can come from the network. Keep their links inert.
        if matches!(self, Self::ReleaseNotes) {
            return None;
        }
        if let Ok(url) = Url::parse(target) {
            return (url.scheme() == "https" && url.has_host()).then_some(url);
        }
        // Only the bundled ATTRIBUTION.md is relative to this repository.
        if !matches!(self, Self::Attribution) || target.starts_with(['/', '#', '\\']) {
            return None;
        }
        let kind = if target.ends_with('/') {
            "tree"
        } else {
            "blob"
        };
        let repo = env!("CARGO_PKG_REPOSITORY");
        Url::parse(&format!("{repo}/{kind}/main/{target}")).ok()
    }
}

#[derive(Default)]
struct Block {
    marker: Option<String>,
    spans: Vec<(RichText, Option<Url>)>,
}

impl Block {
    fn flush(&mut self, ui: &mut Ui) {
        if self.spans.is_empty() {
            return;
        }
        let height = Some(ui.spacing().interact_size.y);
        ui.horizontal_top(|ui| {
            if let Some(marker) = self.marker.take() {
                ui.label(RichText::new(marker).line_height(height));
            }
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                for (text, link) in self.spans.drain(..) {
                    let text = text.line_height(height);
                    if let Some(url) = link {
                        let text = text.color(ui.visuals().hyperlink_color).underline();
                        ui.hyperlink_to(text, url.as_str());
                    } else {
                        ui.add(egui::Label::new(text).wrap().selectable(true));
                    }
                }
            });
        });
    }
}

pub(super) fn show(ui: &mut Ui, markdown: &str, source: Source) {
    ui.scope(|ui| {
        let size = ui.text_style_height(&TextStyle::Body);
        ui.spacing_mut().interact_size.y = size * 1.25;
        ui.style_mut().url_in_tooltip = true;
        let mut block = Block::default();
        let mut lists = Vec::new();
        let mut heading = None;
        let mut bold = false;
        let mut italic = false;
        let mut code = false;
        let mut link = None;
        for event in TextMergeStream::new(Parser::new(markdown)) {
            match event {
                Event::Start(Tag::Heading { level, .. }) => heading = Some(level),
                Event::End(TagEnd::Heading(_)) => {
                    block.flush(ui);
                    heading = None;
                }
                Event::Start(Tag::List(start)) => {
                    block.flush(ui);
                    lists.push(start);
                }
                Event::End(TagEnd::List(_)) => {
                    lists.pop();
                }
                Event::Start(Tag::Item) => {
                    block.marker = Some(if let Some(Some(n)) = lists.last_mut() {
                        let marker = format!("{n}.");
                        *n += 1;
                        marker
                    } else {
                        "•".into()
                    });
                }
                Event::End(TagEnd::Item | TagEnd::Paragraph) => block.flush(ui),
                Event::Start(Tag::Link { dest_url, .. }) => link = source.link(&dest_url),
                Event::End(TagEnd::Link) => link = None,
                Event::Start(Tag::Strong) => bold = true,
                Event::End(TagEnd::Strong) => bold = false,
                Event::Start(Tag::Emphasis) => italic = true,
                Event::End(TagEnd::Emphasis) => italic = false,
                Event::Start(Tag::CodeBlock(_)) => code = true,
                Event::End(TagEnd::CodeBlock) => {
                    block.flush(ui);
                    code = false;
                }
                Event::Text(text) => {
                    let mut run = RichText::new(text.as_ref());
                    if code {
                        run = run.code();
                    } else if let Some(level) = heading {
                        let scale = match level {
                            HeadingLevel::H1 => 1.25,
                            HeadingLevel::H2 => 1.1,
                            _ => 1.0,
                        };
                        run = run.size(size * scale);
                    }
                    if !code && (bold || heading.is_some()) {
                        run = run.family(FontFamily::Name(ReportTextFace::Bold.name().into()));
                    }
                    if italic {
                        run = run.italics();
                    }
                    block.spans.push((run, link.clone()));
                }
                Event::Code(text) => block
                    .spans
                    .push((RichText::new(text.as_ref()).code(), link.clone())),
                Event::SoftBreak => block.spans.push((RichText::new(" "), None)),
                Event::HardBreak => block.flush(ui),
                Event::Rule => {
                    ui.separator();
                }
                _ => {}
            }
        }
        block.flush(ui);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_bundled_markdown_can_open_links() {
        let site = "https://thanks.rust-lang.org/";
        assert_eq!(
            Source::Attribution
                .link("manual/src/samples/")
                .unwrap()
                .as_str(),
            "https://github.com/Ryan6338/JacaPlan/tree/main/manual/src/samples/"
        );
        assert_eq!(Source::Licence.link(site).unwrap().as_str(), site);
        assert!(Source::Licence.link("example.txt").is_none());
        assert!(Source::Attribution.link("file:///tmp/example").is_none());
        assert!(Source::ReleaseNotes.link(site).is_none());
    }

    #[test]
    fn release_notes_style_text_without_loading_images_or_linking() {
        let ctx = egui::Context::default();
        crate::configure(&ctx);
        ctx.enable_accesskit();
        let output = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                show(ui, "## Changes\n\n- **Bold** and `code` with [details](https://example.com) and ![preview](image.png)", Source::ReleaseNotes);
            });
        });
        let nodes = output.platform_output.accesskit_update.unwrap().nodes;
        assert!(!nodes.iter().any(|(_, node)| matches!(
            node.role(),
            egui::accesskit::Role::Link | egui::accesskit::Role::Image
        )));
        for label in ["Changes", "Bold", "code", "details", "preview"] {
            assert!(output.shapes.iter().any(|shape| matches!(&shape.shape, egui::Shape::Text(text) if text.galley.text() == label)), "Missing {label}");
        }
    }
}
