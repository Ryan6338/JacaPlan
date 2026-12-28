use super::{Dialog, ReportDesigner, menu, properties::Tab};
use eframe::egui::Ui;
use jacaplan_core::report::{
    ProjectReportSource, ProjectReportTable, REPORT_COLUMNS, REPORT_ROWS, Report, ReportAccent,
    ReportBlock, ReportBounds, ReportContent, ReportMetric, ReportShape, ReportSource,
    ReportTimeChart, ReportTimeData, ScheduleRiskSection,
};

// Defer structural changes until the canvas and section list have finished iterating.
pub(super) enum Action {
    Insert(Box<ReportBlock>, Option<[u8; 2]>),
    #[cfg(not(target_arch = "wasm32"))]
    Picture(Option<[u8; 2]>),
    Layer(usize, usize),
    Remove(usize),
}

fn section(title: &str, content: ReportContent, width: u8, height: u8) -> ReportBlock {
    ReportBlock {
        title: title.into(),
        bounds: ReportBounds::new(0, 0, width, height),
        accent: ReportAccent::Blue,
        content,
        appearance: Default::default(),
    }
}

pub(super) fn add_menu(ui: &mut Ui, at: Option<[u8; 2]>) -> Option<Action> {
    let mut action = None;
    let mut add = |label: &str, title: &str, content, width, height| {
        if menu::item(ui, label).clicked() {
            action = Some(Action::Insert(
                Box::new(section(title, content, width, height)),
                at,
            ));
            ui.close();
        }
    };
    for (title, content, width, height) in [
        (
            "Notes",
            ReportContent::Text {
                body: String::new(),
            },
            8,
            5,
        ),
        (
            "Project finish",
            ReportContent::Metric {
                metric: ReportMetric::Finish,
                baseline: 0,
            },
            8,
            3,
        ),
        ("Work by phase", ReportContent::work_chart(), 10, 8),
        (
            "Shape",
            ReportContent::Shape {
                shape: ReportShape::Rectangle,
                filled: true,
                stroke: 1,
            },
            6,
            4,
        ),
        (
            "Cash flow",
            ReportContent::TimeChart {
                chart: ReportTimeChart::new(ReportTimeData::CashFlow),
            },
            13,
            8,
        ),
        (
            ReportSource::Tasks.label(),
            ReportContent::table(ReportSource::Tasks),
            13,
            9,
        ),
    ] {
        add(content.label(), title, content, width, height);
    }
    for &section in ScheduleRiskSection::ALL {
        add(
            section.label(),
            section.label(),
            ReportContent::ScheduleRisk { section },
            20,
            9,
        );
    }
    let source = ProjectReportSource::BacklogCapacity;
    add(
        source.label(),
        source.label(),
        ReportContent::ProjectTable {
            table: ProjectReportTable::new(source),
        },
        20,
        9,
    );
    let capacity = ReportTimeData::ResourceCapacity;
    add(
        capacity.label(),
        capacity.label(),
        ReportContent::TimeChart {
            chart: ReportTimeChart::new(capacity),
        },
        20,
        9,
    );
    #[cfg(not(target_arch = "wasm32"))]
    if menu::item(ui, "Picture…").clicked() {
        action = Some(Action::Picture(at));
        ui.close();
    }
    action
}

pub(super) fn move_layer(blocks: &mut Vec<ReportBlock>, index: usize, layer: usize) {
    if index != layer {
        let block = blocks.remove(index);
        blocks.insert(layer, block);
    }
}

impl ReportDesigner {
    pub(super) fn act(
        &mut self,
        action: Action,
        report: &mut Report,
        _frame: Option<&eframe::Frame>,
    ) -> anyhow::Result<()> {
        let blocks = &mut report.pages[self.page].blocks;
        match action {
            Action::Layer(index, layer) => {
                move_layer(blocks, index, layer);
                self.select_section(layer);
            }
            Action::Remove(index) => {
                blocks.remove(index);
                self.reset_selection();
            }
            Action::Insert(block, at) => self.insert(blocks, *block, at),
            #[cfg(not(target_arch = "wasm32"))]
            Action::Picture(at) => {
                if let Some(path) = crate::file_dialog(_frame)
                    .set_title("Insert a report picture")
                    .add_filter("PNG or JPEG picture", &["png", "jpg", "jpeg"])
                    .pick_file()
                {
                    let picture = jacaplan_formats::reports::design::open_report_picture(&path)?;
                    self.insert(
                        blocks,
                        section("", ReportContent::Picture { picture }, 10, 8),
                        at,
                    );
                }
            }
        }
        Ok(())
    }

    fn insert(
        &mut self,
        blocks: &mut Vec<ReportBlock>,
        mut block: ReportBlock,
        at: Option<[u8; 2]>,
    ) {
        let ReportBounds { width, height, .. } = block.bounds;
        let positions = (0..=REPORT_ROWS - height)
            .flat_map(|y| {
                (0..=REPORT_COLUMNS - width).map(move |x| ReportBounds::new(x, y, width, height))
            })
            .filter(|bounds| blocks.iter().all(|other| !bounds.overlaps(other.bounds)));
        block.bounds = positions
            .min_by_key(|bounds| {
                // Without a pointer anchor, keep the toolbar's row-major placement.
                at.map_or(0, |[x, y]| {
                    i32::from(bounds.x.abs_diff(x)).pow(2) + i32::from(bounds.y.abs_diff(y)).pow(2)
                })
            })
            .unwrap_or_else(|| {
                // On a full page, overlap existing sections, keeping the new one in bounds.
                let [x, y] = at.unwrap_or([0, 0]);
                ReportBounds::new(0, 0, width, height).moved(i32::from(x), i32::from(y))
            });
        self.select_section(blocks.len());
        blocks.push(block);
    }

    pub(super) fn section_menu(
        &mut self,
        ui: &mut Ui,
        index: usize,
        block: &ReportBlock,
        count: usize,
    ) -> Option<Action> {
        if menu::item(ui, "Section properties…").clicked() {
            self.properties(index, block, Tab::Content, None);
        }
        if matches!(block.content, ReportContent::Text { .. })
            && menu::item(ui, "Edit text…").clicked()
        {
            self.edit_section(index, block);
        }
        if block.content.chart_style().is_some() && menu::item(ui, "Chart gallery…").clicked() {
            self.dialog = Some(Dialog::ChartGallery {
                index,
                editor: Default::default(),
            });
        }
        if let ReportContent::Table { source, query, .. }
        | ReportContent::DataChart { source, query, .. } = &block.content
            && menu::item(ui, "Filter rules…").clicked()
        {
            self.dialog = Some(Dialog::Filter {
                index,
                source: *source,
                draft: query.filter.clone(),
            });
        }
        if menu::item(
            ui,
            &format!("Format {}…", block.content.label().to_lowercase()),
        )
        .clicked()
        {
            self.properties(index, block, Tab::Appearance, None);
        }
        if menu::item(ui, "Size and position…").clicked() {
            self.properties(index, block, Tab::Layout, None);
        }
        menu::divider(ui);
        if menu::item(ui, "Duplicate section").clicked() {
            return Some(Action::Insert(
                Box::new(block.clone()),
                Some([block.bounds.x, block.bounds.y]),
            ));
        }
        if menu::item_with(ui, "Bring to front", index + 1 < count, None, false).clicked() {
            return Some(Action::Layer(index, count - 1));
        }
        if menu::item_with(ui, "Send to back", index > 0, None, false).clicked() {
            return Some(Action::Layer(index, 0));
        }
        menu::divider(ui);
        if menu::item_with(ui, "Remove section", true, None, true).clicked() {
            return Some(Action::Remove(index));
        }
        None
    }
}
