use crate::App;
use eframe::egui;
use jacaplan_formats::reports::design::report_page_image;

impl App {
    pub(super) fn copy_report_page(&mut self, ctx: &egui::Context, report: usize, page: usize) {
        let plan = self.session.plan();
        match report_page_image(plan, self.session.schedule(), &plan.reports[report], page) {
            Ok(image) => {
                ctx.copy_image(egui::ColorImage::from_rgba_unmultiplied(
                    image.size,
                    &image.rgba,
                ));
                self.status = Some(format!("Copied page {} as an image", page + 1));
            }
            Err(error) => self.error = Some(format!("{error:#}")),
        }
    }

    #[cfg(target_os = "linux")]
    pub(super) fn print_designed_report(&mut self, index: usize) {
        let plan = self.session.plan();
        let report = &plan.reports[index];
        let result =
            jacaplan_formats::reports::designed_report_pdf(plan, self.session.schedule(), report)
                .and_then(|pdf| crate::system_print::print_pdf(&pdf, &report.name, report.setup));
        match result {
            Ok(true) => self.status = Some("Report sent to the print service".into()),
            Ok(false) => {}
            Err(error) => self.error = Some(format!("Could not print this report. {error:#}")),
        }
    }
}
