use crate::{App, Switch, file_dialog, menu};
use eframe::egui::{self, Context, Id, Modal, ScrollArea};
use jacaplan_core::{Plan, Session};
use jacaplan_formats::{
    spreadsheet::{self, Table},
    spreadsheet_map::{Column, Dataset, Mapping, Mode, Preview},
};
use std::path::PathBuf;

#[cfg(windows)]
mod windows_picker;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum Direction {
    Import,
    Export,
}

enum PickerChoice {
    Selected(PathBuf),
    #[cfg(windows)]
    Configure(Option<PathBuf>),
}

pub(super) struct SpreadsheetExchange {
    direction: Direction,
    configuring: bool,
    path: Option<PathBuf>,
    sheets: Vec<String>,
    sheet: Option<String>,
    table: Option<Table>,
    mode: Mode,
    mapping: Mapping,
    preview: Option<(u64, Preview)>,
    skip_invalid: bool,
    message: Option<String>,
    error: Option<String>,
}

impl SpreadsheetExchange {
    pub(super) fn new(plan: &Plan, direction: Direction) -> Self {
        Self {
            direction,
            configuring: false,
            path: None,
            sheets: vec![],
            sheet: None,
            table: None,
            mode: Mode::Append,
            mapping: Mapping::new(Dataset::Tasks, plan),
            preview: None,
            skip_invalid: false,
            message: None,
            error: None,
        }
    }

    pub(super) fn read(&mut self, path: PathBuf) -> anyhow::Result<()> {
        self.preview = None;
        self.skip_invalid = false;
        let sheets = spreadsheet::worksheets(&path)?;
        let sheet = sheets.first().cloned();
        let table = spreadsheet::open(&path, sheet.as_deref())?;
        self.path = Some(path);
        self.sheets = sheets;
        self.sheet = sheet;
        self.table = Some(table);
        Ok(())
    }

    fn browse(&mut self, frame: Option<&eframe::Frame>, app: &App) -> bool {
        let choice = match pick_spreadsheet(frame, self.direction) {
            Ok(Some(choice)) => choice,
            Ok(None) => return false,
            Err(error) => {
                self.error = Some(format!("{error:#}"));
                return true;
            }
        };
        self.message = None;
        self.error = match choice {
            PickerChoice::Selected(path) => match self.direction {
                Direction::Import => self.read(path).err(),
                Direction::Export => match app
                    .check_export(&path)
                    .and_then(|_| self.mapping.export(&path, &app.session))
                {
                    Ok(()) => {
                        self.message = Some(format!("Exported {}", path.display()));
                        None
                    }
                    Err(error) => Some(error),
                },
            },
            #[cfg(windows)]
            PickerChoice::Configure(path) => {
                self.configuring = true;
                path.and_then(|path| self.read(path).err())
            }
        }
        .map(|error| format!("{error:#}"));
        true
    }

    fn new_project(&self, current: &Plan, today: chrono::NaiveDate) -> anyhow::Result<Session> {
        let title = self
            .path
            .as_ref()
            .and_then(|path| path.file_stem())
            .and_then(|name| name.to_str())
            .unwrap_or("Imported spreadsheet");
        let mut plan = Plan::new(title, today);
        plan.work_time_units = current.work_time_units;
        plan.custom_fields = current.custom_fields.clone();
        for field in plan.custom_fields.values_mut() {
            field.values.clear();
        }
        Ok(Session::new(plan)?)
    }
}

impl App {
    pub(super) fn open_spreadsheet(&mut self, direction: Direction, frame: Option<&eframe::Frame>) {
        let mut exchange = SpreadsheetExchange::new(self.session.plan(), direction);
        if cfg!(windows) {
            if !exchange.browse(frame, self) {
                return;
            }
            if let Some(message) = exchange.message.take() {
                self.status = Some(message);
                return;
            }
        }
        self.spreadsheet_exchange = Some(exchange);
    }

    pub(super) fn show_spreadsheet_exchange(
        &mut self,
        ctx: &Context,
        frame: Option<&eframe::Frame>,
    ) {
        let Some(mut state) = self.spreadsheet_exchange.take() else {
            return;
        };
        let plan = self.session.plan();
        let access = self.project_access();
        let today = chrono::Local::now().date_naive();
        let mut preview_requested = false;
        let mut edited = false;
        let modal = Modal::new(Id::new("spreadsheet-field-maps")).show(ctx, |ui| {
            ui.set_width(620.0);
            ui.heading("Spreadsheet");
            ui.horizontal(|ui| {
                if state.direction == Direction::Import
                    && menu::command(ui, "Choose spreadsheet…", true).clicked()
                {
                    state.browse(frame, self);
                }
                if let Some(path) = &state.path {
                    ui.label(path.file_name().unwrap_or_default().to_string_lossy());
                }
                let label = if state.configuring {
                    "Done configuring"
                } else {
                    "Configure"
                };
                if menu::command(ui, label, true).clicked() {
                    state.configuring = !state.configuring;
                }
            });
            if let Some(sheet) = &mut state.sheet {
                let previous = sheet.clone();
                menu::combo("exchange-worksheet")
                    .selected_text(sheet.as_str())
                    .show_ui(ui, |ui| {
                        for option in &state.sheets {
                            ui.selectable_value(sheet, option.clone(), option);
                        }
                    });
                if *sheet != previous
                    && let Some(path) = &state.path
                {
                    match spreadsheet::open(path, Some(sheet)) {
                        Ok(table) => {
                            state.table = Some(table);
                            state.error = None;
                        }
                        Err(error) => {
                            state.table = None;
                            state.error = Some(format!("{error:#}"));
                        }
                    }
                    edited = true;
                }
            }
            if state.configuring {
                ui.horizontal_wrapped(|ui| {
                    let mut dataset = state.mapping.dataset;
                    menu::combo("exchange-dataset")
                        .selected_text(dataset.label())
                        .show_ui(ui, |ui| {
                            for kind in Dataset::ALL {
                                ui.selectable_value(&mut dataset, kind, kind.label());
                            }
                        });
                    if dataset != state.mapping.dataset {
                        state.mapping = Mapping::new(dataset, plan);
                        edited = true;
                    }
                    if state.direction == Direction::Import {
                        menu::combo("exchange-import-mode")
                            .selected_text(state.mode.label())
                            .show_ui(ui, |ui| {
                                for mode in Mode::ALL {
                                    edited |= ui
                                        .selectable_value(&mut state.mode, mode, mode.label())
                                        .changed();
                                }
                            });
                        if state.mode == Mode::Update
                            && state.mapping.dataset != Dataset::Assignments
                        {
                            menu::combo("exchange-key")
                                .selected_text(state.mapping.key.label(plan))
                                .show_ui(ui, |ui| {
                                    for field in state
                                        .mapping
                                        .dataset
                                        .fields(plan)
                                        .into_iter()
                                        .filter(|field| field.can_match())
                                    {
                                        edited |= ui
                                            .selectable_value(
                                                &mut state.mapping.key,
                                                field,
                                                field.label(plan),
                                            )
                                            .changed();
                                    }
                                });
                        }
                    }
                });
                let mut reorder = None;
                let mut remove = None;
                let fields = state.mapping.dataset.fields(plan);
                let count = state.mapping.columns.len();
                ScrollArea::vertical()
                    .id_salt("spreadsheet-fields")
                    .max_height(180.0)
                    .show(ui, |ui| {
                        for (index, column) in state.mapping.columns.iter_mut().enumerate() {
                            ui.push_id(index, |ui| {
                                ui.horizontal(|ui| {
                                    edited |= ui
                                        .add(
                                            egui::TextEdit::singleline(&mut column.heading)
                                                .desired_width(160.0),
                                        )
                                        .changed();
                                    if let Some(table) = &state.table {
                                        menu::combo("spreadsheet-heading")
                                            .selected_text("Sheet headings")
                                            .show_ui(ui, |ui| {
                                                for heading in &table.headings {
                                                    edited |= ui
                                                        .selectable_value(
                                                            &mut column.heading,
                                                            heading.clone(),
                                                            heading,
                                                        )
                                                        .changed();
                                                }
                                            });
                                    }
                                    menu::combo("spreadsheet-field")
                                        .selected_text(column.field.label(plan))
                                        .show_ui(ui, |ui| {
                                            for field in &fields {
                                                edited |= ui
                                                    .selectable_value(
                                                        &mut column.field,
                                                        *field,
                                                        field.label(plan),
                                                    )
                                                    .changed();
                                            }
                                        });
                                    if ui.small_button("Up").clicked() && index > 0 {
                                        reorder = Some((index, index - 1));
                                    }
                                    if ui.small_button("Down").clicked() && index + 1 < count {
                                        reorder = Some((index, index + 1));
                                    }
                                    if ui.small_button("Remove").clicked() {
                                        remove = Some(index);
                                    }
                                });
                            });
                        }
                    });
                if let Some((from, to)) = reorder {
                    state.mapping.columns.swap(from, to);
                    edited = true;
                }
                if let Some(index) = remove {
                    state.mapping.columns.remove(index);
                    edited = true;
                }
                ui.horizontal(|ui| {
                    if menu::command(ui, "Add column", true).clicked() {
                        let field = fields
                            .iter()
                            .copied()
                            .find(|field| {
                                state
                                    .mapping
                                    .columns
                                    .iter()
                                    .all(|column| column.field != *field)
                            })
                            .unwrap_or(fields[0]);
                        state.mapping.columns.push(Column {
                            heading: field.label(plan).into(),
                            field,
                        });
                        edited = true;
                    }
                    if menu::command(ui, "Load mapping…", true).clicked()
                        && let Some(path) = file_dialog(frame)
                            .add_filter("JacaPlan column mapping", &["jmap"])
                            .pick_file()
                    {
                        match Mapping::load(&path) {
                            Ok(mapping) => {
                                state.mapping = mapping;
                                state.error = None;
                                edited = true;
                            }
                            Err(error) => state.error = Some(format!("{error:#}")),
                        }
                    }
                    if menu::command(ui, "Save mapping…", !state.mapping.columns.is_empty())
                        .clicked()
                        && let Some(path) = file_dialog(frame)
                            .set_file_name("Fields.jmap")
                            .add_filter("JacaPlan column mapping", &["jmap"])
                            .save_file()
                    {
                        state.error = self
                            .check_export(&path)
                            .and_then(|_| state.mapping.save(&path))
                            .err()
                            .map(|error| format!("{error:#}"));
                    }
                });
            }
            if edited
                || state
                    .preview
                    .as_ref()
                    .is_some_and(|(revision, _)| *revision != self.session.revision())
            {
                state.preview = None;
                state.skip_invalid = false;
            }
            let writable = match state.mapping.dataset {
                Dataset::Tasks => access.tasks.read && access.tasks.edit,
                Dataset::Resources => access.resources.read && access.resources.edit,
                Dataset::Assignments => {
                    access.tasks.read && access.resources.read && access.resources.edit
                }
            };
            ui.separator();
            ui.horizontal(|ui| match state.direction {
                Direction::Import => {
                    preview_requested = menu::command(
                        ui,
                        "Preview spreadsheet import",
                        writable && state.table.is_some(),
                    )
                    .clicked();
                }
                Direction::Export
                    if menu::command(ui, "Export spreadsheet…", access.can_export_plan())
                        .clicked() =>
                {
                    state.browse(frame, self);
                }
                Direction::Export => {}
            });
            if let Some(error) = &state.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            if let Some(message) = &state.message {
                ui.label(message);
            }
            if let Some((_, preview)) = &state.preview {
                ScrollArea::vertical()
                    .id_salt("spreadsheet-preview")
                    .max_height(190.0)
                    .show(ui, |ui| {
                        ui.strong(format!("{} changes", preview.changes.len()));
                        for row in &preview.changes {
                            ui.label(row);
                        }
                        for issue in &preview.issues {
                            ui.colored_label(ui.visuals().error_fg_color, issue);
                        }
                    });
                if !preview.issues.is_empty() {
                    ui.checkbox(
                        &mut state.skip_invalid,
                        "Exclude invalid rows from this import",
                    );
                }
            }
            ui.horizontal(|ui| {
                let enabled = writable
                    && state.preview.as_ref().is_some_and(|(_, preview)| {
                        !preview.changes.is_empty()
                            && (preview.issues.is_empty() || state.skip_invalid)
                    });
                let apply = state.direction == Direction::Import
                    && menu::command(ui, "Apply spreadsheet import", enabled).clicked();
                let cancel = menu::command(ui, "Cancel", true).clicked();
                (apply, cancel)
            })
            .inner
        });
        let (apply, cancel) = modal.inner;
        if preview_requested {
            let result = if state.mode == Mode::Create {
                state
                    .new_project(self.session.plan(), today)
                    .and_then(|session| {
                        state
                            .mapping
                            .preview(state.table.as_ref().unwrap(), &session, state.mode)
                    })
            } else {
                state
                    .mapping
                    .preview(state.table.as_ref().unwrap(), &self.session, state.mode)
            };
            state.skip_invalid = false;
            match result {
                Ok(preview) => {
                    state.preview = Some((self.session.revision(), preview));
                    state.error = None;
                }
                Err(error) => {
                    state.preview = None;
                    state.error = Some(format!("{error:#}"));
                }
            }
        }
        if apply
            && let Some((revision, preview)) = state.preview.take()
            && revision == self.session.revision()
        {
            if state.mode == Mode::Create {
                let session =
                    state
                        .new_project(self.session.plan(), today)
                        .and_then(|mut session| {
                            session.execute(preview.command)?;
                            Ok(session)
                        });
                match session {
                    Ok(session) => {
                        self.prepared_plan = Some(session);
                        self.switch(Switch::OpenPreparedPlan, ctx, frame);
                        return;
                    }
                    Err(error) => state.error = Some(format!("{error:#}")),
                }
            } else if self.command(preview.command) {
                self.status = Some("Applied spreadsheet import.".into());
                return;
            }
        }
        if !cancel && !modal.should_close() {
            self.spreadsheet_exchange = Some(state);
        }
    }
}

fn pick_spreadsheet(
    frame: Option<&eframe::Frame>,
    direction: Direction,
) -> anyhow::Result<Option<PickerChoice>> {
    #[cfg(windows)]
    {
        Ok(windows_picker::choose(frame, direction)?)
    }
    #[cfg(not(windows))]
    {
        let dialog = file_dialog(frame);
        let path = match direction {
            Direction::Import => dialog
                .add_filter("Workbook or CSV", &["xlsx", "csv"])
                .pick_file(),
            Direction::Export => dialog
                .set_file_name("Plan.xlsx")
                .add_filter("Workbook (.xlsx)", &["xlsx"])
                .add_filter("CSV", &["csv"])
                .save_file(),
        };
        Ok(path.map(PickerChoice::Selected))
    }
}
