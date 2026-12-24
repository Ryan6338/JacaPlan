use anyhow::{Context, Result, bail, ensure};
use eframe::egui::{self, Context as UiContext, DragValue, Id};
use jacaplan_formats::reports::{NetworkPaper, NetworkPrintDocument};
use std::{
    io::Write,
    ops::RangeInclusive,
    path::Path,
    process::{Command, Output},
};

use crate::{menu, theme::Palette};

pub(crate) enum PrintOutcome {
    Pending,
    Cancelled,
    Submitted,
}

pub(crate) struct PrintDialog {
    pub(crate) heading: &'static str,
    document: NetworkPrintDocument,
    name: String,
    paper: NetworkPaper,
    queues: Vec<String>,
    selected: usize,
    copies: u16,
    from: usize,
    through: usize,
    range: bool,
    focus: bool,
    error: Option<String>,
}

impl PrintDialog {
    #[cfg(target_os = "macos")]
    pub fn open(document: NetworkPrintDocument, name: String, paper: NetworkPaper) -> Result<Self> {
        let output = Command::new("/usr/bin/lpstat")
            .args(["-a", "-d"])
            .env("LC_ALL", "C")
            .output()
            .context("Could not list system printers")?;
        if !output.status.success()
            && !String::from_utf8_lossy(&output.stderr).contains("No destinations added")
        {
            check_output(&output, "Could not list system printers")?;
        }
        Self::from_status(
            document,
            name,
            paper,
            &String::from_utf8_lossy(&output.stdout),
        )
    }

    fn from_status(
        document: NetworkPrintDocument,
        name: String,
        paper: NetworkPaper,
        status: &str,
    ) -> Result<Self> {
        let printers = Printers::read(status);
        ensure!(
            !printers.queues.is_empty(),
            "No printers are accepting jobs. Check Printers & Scanners in System Settings."
        );
        let pages = document.pages;
        Ok(Self {
            heading: "Print Network diagram",
            document,
            name,
            paper,
            queues: printers.queues,
            selected: printers.default,
            copies: 1,
            from: 1,
            through: pages,
            range: false,
            focus: true,
            error: None,
        })
    }

    pub fn show(&mut self, ctx: &UiContext) -> PrintOutcome {
        let response = egui::Modal::new(Id::new("network-printer")).show(ctx, |ui| {
            ui.set_min_width(310.0);
            ui.heading(self.heading);
            let caption = ui.label("Printer");
            let printer = menu::combo("network-printers")
                .selected_text(&self.queues[self.selected])
                .show_ui(ui, |ui| {
                    for (index, name) in self.queues.iter().enumerate() {
                        ui.selectable_value(&mut self.selected, index, name);
                    }
                })
                .response
                .labelled_by(caption.id);
            if std::mem::take(&mut self.focus) {
                printer.request_focus();
            }
            ui.weak(format!(
                "{} · {} pages",
                self.paper.label(),
                self.document.pages
            ));
            ui.horizontal(|ui| {
                let caption = ui.label("Copies");
                ui.add(DragValue::new(&mut self.copies).range(1..=99))
                    .labelled_by(caption.id);
            });
            ui.horizontal(|ui| {
                ui.radio_value(&mut self.range, false, "All pages");
                ui.radio_value(&mut self.range, true, "Page range");
            });
            if self.range {
                ui.horizontal(|ui| {
                    let from = ui.label("From page");
                    ui.add(DragValue::new(&mut self.from).range(1..=self.document.pages))
                        .labelled_by(from.id);
                    let through = ui.label("Through page");
                    ui.add(DragValue::new(&mut self.through).range(1..=self.document.pages))
                        .labelled_by(through.id);
                });
                if self.from > self.through {
                    ui.colored_label(
                        Palette::ui(ui).critical_text,
                        "The last page must be at or after the first page.",
                    );
                }
            }
            if let Some(error) = &self.error {
                ui.colored_label(Palette::ui(ui).critical_text, error);
            }
            ui.separator();
            ui.horizontal(|ui| {
                let valid = !self.range || self.from <= self.through;
                let print = ui
                    .add_enabled_ui(valid, |ui| menu::primary(ui, "Print"))
                    .inner
                    .clicked();
                let cancel = menu::command(ui, "Cancel", true).clicked();
                (print, cancel)
            })
            .inner
        });
        let (print, cancel) = response.inner;
        if cancel || response.should_close() {
            return PrintOutcome::Cancelled;
        }
        if print {
            match self.submit() {
                Ok(()) => return PrintOutcome::Submitted,
                Err(error) => self.error = Some(format!("{error:#}")),
            }
        }
        PrintOutcome::Pending
    }

    fn submit(&self) -> Result<()> {
        let mut file = tempfile::Builder::new()
            .prefix("jacaplan-")
            .suffix(".pdf")
            .tempfile()?;
        file.write_all(&self.document.bytes)?;
        let path = file.into_temp_path();
        let pages = self.range.then_some(self.from..=self.through);
        let output = print_command(
            &self.queues[self.selected],
            &self.name,
            self.paper,
            self.copies,
            pages,
            &path,
        )
        .output()
        .context("Could not reach the system print service")?;
        check_output(&output, "The print service rejected the Network diagram")
    }
}

struct Printers {
    queues: Vec<String>,
    default: usize,
}

impl Printers {
    fn read(status: &str) -> Self {
        let mut queues: Vec<_> = status
            .lines()
            .map(str::trim)
            .filter_map(|line| {
                let (name, detail) = line.split_once(' ')?;
                detail
                    .trim_start()
                    .starts_with("accepting requests")
                    .then(|| name.to_owned())
            })
            .collect();
        queues.sort();
        queues.dedup();
        let default = status
            .lines()
            .map(str::trim)
            .find_map(|line| line.strip_prefix("system default destination: "))
            .and_then(|name| queues.iter().position(|queue| queue == name))
            .unwrap_or(0);
        Self { queues, default }
    }
}

fn print_command(
    queue: &str,
    name: &str,
    paper: NetworkPaper,
    copies: u16,
    pages: Option<RangeInclusive<usize>>,
    file: &Path,
) -> Command {
    let (media, orientation) = match paper {
        NetworkPaper::A4Landscape => ("media=A4", "orientation-requested=4"),
        NetworkPaper::A4Portrait => ("media=A4", "orientation-requested=3"),
        NetworkPaper::LetterLandscape => ("media=Letter", "orientation-requested=4"),
        NetworkPaper::LetterPortrait => ("media=Letter", "orientation-requested=3"),
    };
    let mut command = Command::new("/usr/bin/lp");
    command.args(["-c", "-d", queue, "-t", name, "-n", &copies.to_string()]);
    command.args([
        "-o",
        media,
        "-o",
        orientation,
        "-o",
        "fit-to-page",
        "-o",
        "number-up=1",
    ]);
    if let Some(pages) = pages {
        command.args(["-P", &format!("{}-{}", pages.start(), pages.end())]);
    }
    command.arg("--").arg(file);
    command.env("LC_ALL", "C");
    command
}

fn check_output(output: &Output, operation: &str) -> Result<()> {
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        if detail.trim().is_empty() {
            bail!("{operation} ({})", output.status);
        }
        bail!("{operation}. {}", detail.trim());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_default_printer_and_passes_page_and_media_settings_to_cups() {
        let status = "Alpha accepting requests since Monday\n            Offline not accepting requests since Monday\n            Workshop accepting requests since Friday\n            system default destination: Workshop";
        let dialog = PrintDialog::from_status(
            NetworkPrintDocument {
                bytes: Vec::new(),
                pages: 6,
            },
            "Project · Network diagram".into(),
            NetworkPaper::LetterPortrait,
            status,
        )
        .unwrap();
        assert_eq!(dialog.queues[dialog.selected], "Workshop");
        assert!(!dialog.queues.iter().any(|queue| queue == "Offline"));
        let command = print_command(
            &dialog.queues[dialog.selected],
            &dialog.name,
            dialog.paper,
            2,
            Some(2..=5),
            Path::new("a project with spaces.pdf"),
        );
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy())
            .collect();
        assert!(args.windows(2).any(|args| args == ["-P", "2-5"]));
        assert!(args.windows(2).any(|args| args == ["-o", "media=Letter"]));
        assert!(
            args.windows(2)
                .any(|args| args == ["-o", "orientation-requested=3"])
        );
        assert!(args.windows(2).any(|args| args == ["-n", "2"]));
        assert_eq!(args.last().unwrap(), "a project with spaces.pdf");
    }

    #[test]
    fn print_dialog_waits_for_confirmation_and_closes_on_escape() {
        let mut dialog = PrintDialog::from_status(
            NetworkPrintDocument {
                bytes: Vec::new(),
                pages: 4,
            },
            "Network".into(),
            NetworkPaper::A4Landscape,
            "Workshop accepting requests since Friday",
        )
        .unwrap();
        let ctx = UiContext::default();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            assert!(matches!(dialog.show(ctx), PrintOutcome::Pending));
        });
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            assert!(matches!(dialog.show(ctx), PrintOutcome::Cancelled));
        });
    }

    #[test]
    fn missing_or_unavailable_printers_cannot_produce_a_job() {
        let status =
            "Workshop not accepting requests since Friday\nsystem default destination: Workshop";
        let dialog = PrintDialog::from_status(
            NetworkPrintDocument {
                bytes: Vec::new(),
                pages: 3,
            },
            "Project · Network diagram".into(),
            NetworkPaper::A4Landscape,
            status,
        );
        assert!(dialog.is_err());
    }
}
