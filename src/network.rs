mod dependencies;
mod outline;
mod placement;
mod print;
pub(super) use print::PrintAction;
mod routes;
mod style;
mod templates;

use crate::{backlog_view::BlockAction, menu, table::paint_label, theme::Palette};
use eframe::egui::{
    self, Align, Align2, FontId, Id, Key, Modifiers, Painter, Pos2, Rect, RichText, Sense, Shape,
    Stroke, StrokeKind, Ui, Vec2, WidgetInfo, WidgetType, pos2, vec2,
};
use jacaplan_core::{
    NetworkAlignment, NetworkAppearance, NetworkArrangement as Arrangement,
    NetworkBackgroundPattern, NetworkCardPattern, NetworkCardTemplate, NetworkCell as Cell,
    NetworkDiagram, NetworkGrid, NetworkLayout, NetworkPosition, NetworkProjectSummary,
    NetworkRect, Plan, PlanError, Schedule, TaskId, Timing, network_progress_segments,
    network_rounded_route,
};
use jacaplan_core::{
    NetworkGrouping, NetworkHighlight, NetworkHighlightFilter, NetworkPathRole, NetworkTaskPath,
    TaskPathOptions,
};
use outline::SummaryDisplay;
use placement::{Diagram, ManualPlacement, arrow_direction};
use std::collections::BTreeSet;
use templates::Templates;

const COLUMN_GAP: f32 = 54.0;
const ROW_GAP: f32 = 36.0;
const DEFAULT_SPACING: Vec2 = vec2(COLUMN_GAP, ROW_GAP);
const PADDING: f32 = NetworkDiagram::PADDING;
const DATE_HEADER_HEIGHT: f32 = NetworkDiagram::DATE_HEADER_HEIGHT;
const COMMAND_NAME: &str = if cfg!(target_os = "macos") {
    "Command"
} else {
    "Ctrl"
};

pub(super) enum Action {
    Inspect(TaskId),
    Block(BlockAction),
    Delete(BTreeSet<TaskId>),
    AddTimeBlock(Option<TaskId>),
    Dependency(Box<jacaplan_core::Command>),
    Create {
        position: Option<NetworkPosition>,
        milestone: bool,
    },
}

impl Action {
    fn dependency(command: jacaplan_core::Command) -> Self {
        Self::Dependency(Box::new(command))
    }
}

pub(super) enum ToolAction {
    SaveLayout(Box<NetworkLayout>),
    ImportTemplates,
    Create {
        position: NetworkPosition,
        milestone: bool,
    },
}

struct Layout {
    diagram: NetworkDiagram,
    spacing: Vec2,
}

impl std::ops::Deref for Layout {
    type Target = NetworkDiagram;

    fn deref(&self) -> &Self::Target {
        &self.diagram
    }
}

impl Layout {
    fn new(plan: &Plan, schedule: &Schedule, config: &NetworkLayout) -> Self {
        let diagram = NetworkDiagram::new(plan, schedule, config);
        let [x, y] = diagram.spacing;
        Self {
            diagram,
            spacing: vec2(x, y),
        }
    }

    fn size(&self, scale: f32) -> Vec2 {
        let [width, height] = self.diagram.size();
        vec2(width, height) * scale
    }

    fn rect(&self, index: usize, origin: Pos2, scale: f32) -> Option<Rect> {
        let card = self.card(index)?;
        Some(Rect::from_min_size(
            origin + vec2(card.x, card.y) * scale,
            vec2(card.width, card.height) * scale,
        ))
    }

    fn neighbor(&self, index: usize, key: Key) -> Option<usize> {
        let Cell { column, row } = self.cells[index]?;
        let row_at = |index: usize| self.cells[index].map_or(row, |cell| cell.row);
        match key {
            Key::ArrowLeft | Key::ArrowRight => {
                let next = if key == Key::ArrowLeft {
                    self.columns[..column]
                        .iter()
                        .rev()
                        .find(|column| !column.is_empty())
                } else {
                    self.columns[column + 1..]
                        .iter()
                        .find(|column| !column.is_empty())
                }?;
                next.iter().copied().min_by_key(|&candidate| {
                    let (source, target) = if key == Key::ArrowRight {
                        (index, candidate)
                    } else {
                        (candidate, index)
                    };
                    let linked = self.incoming[target]
                        .iter()
                        .any(|link| link.source == source);
                    (!linked, row_at(candidate).abs_diff(row))
                })
            }
            Key::ArrowUp | Key::ArrowDown => {
                let rows = &self.columns[column];
                let position = rows.iter().position(|&candidate| candidate == index)?;
                if key == Key::ArrowUp {
                    rows.get(position.checked_sub(1)?).copied()
                } else {
                    rows.get(position + 1).copied()
                }
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
struct LinkDisplay {
    straight: bool,
    arrows: bool,
    labels: bool,
    appearance: NetworkAppearance,
}

impl Default for LinkDisplay {
    fn default() -> Self {
        Self {
            straight: false,
            arrows: true,
            labels: false,
            appearance: NetworkAppearance::default(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct CardDisplay {
    compact: bool,
    progress: bool,
}

impl Default for CardDisplay {
    fn default() -> Self {
        Self {
            compact: false,
            progress: true,
        }
    }
}

pub(super) struct Network {
    layout: Option<Layout>,
    zoom: u16,
    saved_layout: NetworkLayout,
    links: LinkDisplay,
    arrangement: Arrangement,
    grouping: NetworkGrouping,
    cards: CardDisplay,
    templates: Templates,
    print: print::PrintSettings,
    #[cfg(target_os = "macos")]
    pub(super) print_dialog: Option<crate::system_print::macos::PrintDialog>,
    routes: routes::Editor,
    dependencies: dependencies::Editor,
    placement: ManualPlacement,
    selection: Option<BTreeSet<TaskId>>,
    selection_origin: Option<Vec2>,
    convert_block: Option<TaskId>,
    creation_position: Option<NetworkPosition>,
    summaries: SummaryDisplay,
    highlight: NetworkHighlight,
    task_path: TaskPathOptions,
    spacing: Vec2,
    grid: NetworkGrid,
    reveal: bool,
    focus: bool,
}

impl Default for Network {
    fn default() -> Self {
        Self {
            layout: None,
            zoom: 100,
            saved_layout: NetworkLayout::default(),
            links: LinkDisplay::default(),
            arrangement: Arrangement::default(),
            grouping: NetworkGrouping::None,
            cards: CardDisplay::default(),
            templates: Templates::default(),
            print: print::PrintSettings::default(),
            #[cfg(target_os = "macos")]
            print_dialog: None,
            routes: routes::Editor::default(),
            dependencies: dependencies::Editor::default(),
            placement: ManualPlacement::default(),
            selection: None,
            selection_origin: None,
            convert_block: None,
            creation_position: None,
            summaries: SummaryDisplay::default(),
            highlight: NetworkHighlight::default(),
            task_path: TaskPathOptions::default(),
            spacing: DEFAULT_SPACING,
            grid: NetworkGrid::default(),
            reveal: true,
            focus: false,
        }
    }
}

impl Network {
    pub(super) fn fit_example(&mut self, plan: &Plan, schedule: &Schedule, width: f32) {
        if self.zoom == 100 && plan.tasks.len() == 3 {
            let diagram = NetworkDiagram::new(plan, schedule, &self.current_layout(plan));
            self.zoom = (width * 100.0 / diagram.size()[0]).clamp(70., 100.) as u16;
        }
    }

    pub(super) fn copy_view_from(&mut self, source: &Self) {
        self.zoom = source.zoom;
        self.links.labels = source.links.labels;
        self.arrangement = source.arrangement;
    }

    pub(super) fn arrangement(&self) -> Arrangement {
        self.arrangement
    }

    pub(super) fn dependency_labels(&self) -> bool {
        self.links.labels
    }

    pub(super) fn show_dependency_labels(&mut self) {
        self.links.labels = true;
    }

    pub(super) fn invalidate(&mut self) {
        self.layout = None;
        self.placement.cancel_drag();
        self.routes.cancel();
        self.dependencies.clear_source();
        self.selection_origin = None;
        self.reveal = true;
    }

    pub(super) fn cancel_drag(&mut self) -> bool {
        let cancelled =
            self.placement.cancel_drag() | self.routes.cancel() | self.dependencies.cancel();
        if self.selection_origin.take().is_some() || cancelled {
            return true;
        }
        if self
            .selection
            .as_ref()
            .is_some_and(|group| !group.is_empty())
        {
            self.selection = None;
            return true;
        }
        false
    }

    pub(super) fn deselect_all(&mut self, ctx: &egui::Context) {
        self.cancel_drag();
        self.selection = Some(BTreeSet::new());
        self.focus = false;
        self.reveal = false;
        ctx.memory_mut(|memory| {
            if let Some(focused) = memory.focused() {
                memory.surrender_focus(focused);
            }
        });
    }

    pub(super) fn place_created_card(
        &mut self,
        task: TaskId,
        position: NetworkPosition,
        saved: Option<&NetworkLayout>,
    ) {
        if let Some(saved) = saved {
            self.saved_layout = saved.clone();
        }
        self.placement.place_created(task, position);
        self.focus_selection();
    }

    pub(super) fn clear_card_selection(&mut self) {
        self.selection = None;
    }

    pub(super) fn dialog_open(&self) -> bool {
        self.dependencies.dialog_open() || self.convert_block.is_some()
    }

    pub(super) fn finish_dependency_edit(&mut self) {
        self.dependencies.close_dialog();
    }

    pub(super) fn focus_selection(&mut self) {
        self.reveal = true;
        self.focus = true;
    }

    pub(super) fn sync_saved(&mut self, saved: &NetworkLayout) {
        if &self.saved_layout == saved {
            return;
        }
        self.arrangement = saved.arrangement;
        self.grouping = saved.grouping;
        self.grid = saved.grid;
        self.spacing = vec2(
            f32::from(saved.column_spacing),
            f32::from(saved.row_spacing),
        );
        self.zoom = saved.zoom;
        self.placement.restore(saved);
        self.routes.restore(&saved.routes);
        self.print.options.paper = saved.print_paper;
        self.print.options.legend = saved.print_legend;
        self.print
            .legend_labels
            .clone_from(&saved.print_legend_labels);
        self.print.options.keep_cards_together = saved.keep_cards_together;
        self.templates = Templates::from_saved(saved.card_templates.clone());
        self.summaries = SummaryDisplay {
            visible: saved.show_summaries,
            project: saved.show_project_summary,
            grouped: saved.group_summaries,
            collapsed: saved.collapsed_summaries.clone(),
        };
        self.cards = CardDisplay {
            compact: saved.ids_only,
            progress: saved.progress_marks,
        };
        self.highlight = saved.highlight.clone();
        self.task_path = saved.task_path;
        self.links = LinkDisplay {
            straight: saved.straight_links,
            arrows: saved.arrowheads,
            labels: saved.link_labels,
            appearance: saved.appearance,
        };
        self.saved_layout = saved.clone();
        self.invalidate();
    }

    pub(super) fn current_layout(&self, plan: &Plan) -> NetworkLayout {
        NetworkLayout {
            arrangement: self.arrangement,
            grouping: self.grouping,
            grid: self.grid,
            positions: self.placement.saved_positions(plan),
            manual: self.placement.enabled,
            column_spacing: self.spacing.x as u16,
            row_spacing: self.spacing.y as u16,
            zoom: self.zoom,
            ids_only: self.cards.compact,
            card_templates: {
                let mut templates = self.templates.saved().clone();
                if !templates.overrides.is_empty() {
                    let task_ids: std::collections::BTreeSet<_> =
                        plan.tasks.iter().map(|task| task.id).collect();
                    templates
                        .overrides
                        .retain(|task, _| task_ids.contains(task));
                }
                templates
            },
            show_summaries: self.summaries.visible,
            show_project_summary: self.summaries.project,
            highlight: self.highlight.clone(),
            task_path: self.task_path,
            group_summaries: self.summaries.grouped,
            collapsed_summaries: plan
                .tasks
                .iter()
                .enumerate()
                .filter(|(index, task)| {
                    plan.is_summary(*index) && self.summaries.collapsed.contains(&task.id)
                })
                .map(|(_, task)| task.id)
                .collect(),
            progress_marks: self.cards.progress,
            straight_links: self.links.straight,
            arrowheads: self.links.arrows,
            link_labels: self.links.labels,
            routes: self.routes.saved(plan),
            appearance: self.links.appearance,
            print_legend: self.print.options.legend,
            print_legend_labels: self.print.legend_labels.clone(),
            print_paper: self.print.options.paper,
            keep_cards_together: self.print.options.keep_cards_together,
        }
    }

    pub(super) fn tools(
        &mut self,
        ui: &mut Ui,
        plan: &Plan,
        selected: Option<TaskId>,
        can_save: bool,
        can_edit: bool,
    ) -> Option<ToolAction> {
        let mut action = None;
        let palette = Palette::ui(ui);
        self.zoom_control(ui);
        menu::dropdown(ui, "Card layout", 268.0, true, |ui| {
            let previous = (
                self.arrangement,
                self.cards.compact,
                self.spacing,
                self.grid,
            );
            ui.radio_value(
                &mut self.arrangement,
                Arrangement::Dependencies,
                "Dependency order",
            );
            ui.radio_value(&mut self.arrangement, Arrangement::StartDay, "By start day");
            ui.radio_value(
                &mut self.arrangement,
                Arrangement::StartWeek,
                "By start week",
            );
            ui.radio_value(
                &mut self.arrangement,
                Arrangement::StartMonth,
                "By start month",
            );
            ui.radio_value(
                &mut self.arrangement,
                Arrangement::CriticalFirst,
                "Critical tasks first",
            );
            ui.radio_value(
                &mut self.arrangement,
                Arrangement::CenteredAcross,
                "Centered across",
            );
            ui.radio_value(
                &mut self.arrangement,
                Arrangement::CenteredDown,
                "Centered down",
            );
            ui.separator();
            for (spacing, default, label) in [
                (&mut self.spacing.x, DEFAULT_SPACING.x, "Column spacing"),
                (&mut self.spacing.y, DEFAULT_SPACING.y, "Row spacing"),
            ] {
                style::slider(ui, spacing, 24.0..=200.0, default, |slider| {
                    slider.step_by(1.0).text(label)
                });
            }
            ui.separator();
            ui.collapsing("Card sizing and alignment", |ui| {
                menu::check(
                    ui,
                    &mut self.grid.fit_columns,
                    "Fit each column to its cards",
                );
                menu::check(ui, &mut self.grid.fit_rows, "Fit each row to its cards");
                align_control(
                    ui,
                    "Horizontal alignment",
                    &mut self.grid.column_alignment,
                    ["Left", "Right"],
                );
                align_control(
                    ui,
                    "Vertical alignment",
                    &mut self.grid.row_alignment,
                    ["Top", "Bottom"],
                );
            });
            ui.horizontal(|ui| {
                menu::check(ui, &mut self.cards.compact, "Task IDs only");
                menu::check(ui, &mut self.cards.progress, "Progress marks");
            });
            ui.horizontal(|ui| {
                self.highlight_tools(ui);
                let previous = self.grouping;
                ui.add_enabled_ui(!self.placement.enabled, |ui| {
                    menu::submenu(ui, "Group by", |ui| {
                        for (mode, label) in [
                            (NetworkGrouping::None, "No grouping"),
                            (NetworkGrouping::Status, "Task status"),
                            (NetworkGrouping::Criticality, "Criticality"),
                            (NetworkGrouping::Category, "Task category"),
                        ] {
                            ui.radio_value(&mut self.grouping, mode, label);
                        }
                    });
                })
                .response
                .on_disabled_hover_text("Turn off manual placement to group cards.");
                if previous != self.grouping {
                    self.invalidate();
                }
            });
            let (summary_visibility, project_summary) = ui
                .horizontal(|ui| {
                    let summaries =
                        menu::check(ui, &mut self.summaries.visible, "Show summary cards")
                            .changed();
                    let project =
                        menu::check(ui, &mut self.summaries.project, "Project summary").changed();
                    (summaries, project)
                })
                .inner;
            let grouping = ui
                .add_enabled_ui(self.summaries.visible, |ui| {
                    menu::check(
                        ui,
                        &mut self.summaries.grouped,
                        "Keep subtasks with summaries",
                    )
                    .changed()
                })
                .inner;
            if summary_visibility || grouping || project_summary {
                self.invalidate();
            }
            if menu::check(ui, &mut self.placement.enabled, "Move cards manually").changed() {
                self.invalidate();
            }
            if let Some(task) = selected.filter(|_| self.placement.enabled) {
                ui.weak(format!("{COMMAND_NAME}+arrow moves the selected cards"));
                if menu::command(ui, "Reset card position", self.placement.has_position(task))
                    .clicked()
                {
                    self.placement.apply(placement::Action::Reset(task), plan);
                    self.reveal = true;
                }
                if menu::command(ui, "Relayout related cards", self.placement.has_positions())
                    .clicked()
                {
                    self.placement.apply(placement::Action::Related(task), plan);
                    self.reveal = true;
                }
            }
            if let Some(group) = self.selection.as_ref() {
                ui.weak(format!("{} cards selected", group.len()));
                if self.placement.enabled
                    && menu::command(
                        ui,
                        "Reset selected card positions",
                        group.iter().any(|&id| self.placement.has_position(id)),
                    )
                    .clicked()
                {
                    self.placement.reset_selected(group);
                    self.reveal = true;
                }
                if menu::command(ui, "Clear card selection", true).clicked() {
                    self.selection = None;
                }
            }
            if menu::command(
                ui,
                "Reset all card positions",
                self.placement.has_positions(),
            )
            .clicked()
            {
                self.placement.clear();
                self.reveal = true;
            }
            ui.separator();
            ui.collapsing("Diagram background", |ui| {
                let appearance = &mut self.links.appearance;
                style::choose_color(
                    ui,
                    "Custom background",
                    &mut appearance.background,
                    palette.panel,
                );
                for (pattern, label) in [
                    (NetworkBackgroundPattern::Plain, "Plain background"),
                    (NetworkBackgroundPattern::Grid, "Background grid"),
                    (NetworkBackgroundPattern::Dots, "Background dots"),
                ] {
                    ui.radio_value(&mut appearance.pattern, pattern, label);
                }
            });
            let current = self.current_layout(plan);
            if menu::command(
                ui,
                "Save layout to project",
                can_save && current != plan.network_layout,
            )
            .on_disabled_hover_text(if can_save {
                "The project already uses this layout."
            } else {
                "Saving Network layouts is available in local project files."
            })
            .clicked()
            {
                action = Some(ToolAction::SaveLayout(Box::new(current)));
                ui.close();
            }
            if (
                self.arrangement,
                self.cards.compact,
                self.spacing,
                self.grid,
            ) != previous
            {
                self.invalidate();
            }
        });
        menu::dropdown(ui, "Card templates", 344.0, true, |ui| {
            let task = selected
                .and_then(|id| plan.index(id))
                .map(|index| &plan.tasks[index]);
            if self.templates.show(ui, plan, task) {
                action = Some(ToolAction::ImportTemplates);
            }
        });
        menu::dropdown(ui, "Link display", 214.0, true, |ui| {
            let was_linking = self.dependencies.linking;
            self.dependencies.tools(ui, plan, selected, can_edit);
            if self.dependencies.linking && !was_linking {
                self.selection = None;
                self.routes.cancel();
                self.routes.enabled = false;
            }
            ui.separator();
            ui.radio_value(&mut self.links.straight, false, "Right-angle lines");
            ui.radio_value(&mut self.links.straight, true, "Straight lines");
            ui.horizontal(|ui| {
                menu::check(ui, &mut self.links.arrows, "Arrowheads");
                ui.collapsing("Task path", |ui| {
                    for (label, enabled) in [
                        ("Predecessors", &mut self.task_path.predecessors),
                        (
                            "Driving predecessors",
                            &mut self.task_path.driving_predecessors,
                        ),
                        ("Successors", &mut self.task_path.successors),
                        ("Driven successors", &mut self.task_path.driven_successors),
                    ] {
                        menu::check(ui, enabled, label);
                    }
                    if menu::command(ui, "Clear task path", !self.task_path.is_empty()).clicked() {
                        self.task_path = TaskPathOptions::default();
                        ui.close();
                    }
                });
            });
            menu::check(ui, &mut self.links.labels, "Dependency labels");
            let edges = self.layout.iter().flat_map(|layout| {
                layout
                    .incoming
                    .iter()
                    .enumerate()
                    .flat_map(|(target, links)| {
                        links
                            .iter()
                            .map(move |link| (plan.tasks[link.source].id, plan.tasks[target].id))
                    })
            });
            let was_editing_routes = self.routes.enabled;
            self.routes.tools(ui, selected, edges);
            if self.routes.enabled && !was_editing_routes {
                self.dependencies.cancel();
            }
            let appearance = &mut self.links.appearance;
            ui.separator();
            menu::check(
                ui,
                &mut appearance.match_predecessor_border,
                "Match predecessor border",
            );
            ui.add_enabled_ui(!appearance.match_predecessor_border, |ui| {
                style::choose_color(
                    ui,
                    "Custom link color",
                    &mut appearance.link_color,
                    palette.muted,
                );
                style::choose_color(
                    ui,
                    "Custom critical link color",
                    &mut appearance.critical_link_color,
                    palette.critical,
                );
            });
        });
        ui.separator();
        let (mark, _) = ui.allocate_exact_size(vec2(14.0, 8.0), Sense::hover());
        ui.painter().hline(
            mark.x_range(),
            mark.center().y,
            Stroke::new(
                2.5_f32,
                self.links
                    .appearance
                    .critical_link_color
                    .map_or(palette.critical, style::color),
            ),
        );
        let legend = if self.links.appearance.match_predecessor_border {
            "Critical links are thicker"
        } else {
            "Critical path"
        };
        ui.label(RichText::new(legend).weak());
        if can_edit && self.placement.enabled {
            menu::dropdown(ui, "Add at position", 180.0, false, |ui| {
                for (milestone, label) in [(false, "Add task…"), (true, "Add milestone…")] {
                    if menu::command(ui, label, true).clicked() {
                        action = Some(ToolAction::Create {
                            position: self.suggested_card_position(selected),
                            milestone,
                        });
                        ui.close();
                    }
                }
            });
        }
        action
    }

    fn highlight_tools(&mut self, ui: &mut Ui) {
        use NetworkHighlightFilter as Filter;
        menu::submenu(ui, "Highlight tasks", |ui| {
            let caption = ui.label("Find by name, ID, or custom field");
            let search = ui
                .add(egui::TextEdit::singleline(&mut self.highlight.search).char_limit(120))
                .labelled_by(caption.id);
            let mut changed = search.changed();
            changed |=
                menu::check(ui, &mut self.highlight.only_matches, "Show only matches").changed();
            for (filter, label) in [
                (Filter::All, "Any task"),
                (Filter::Critical, "Critical tasks"),
                (Filter::Milestones, "Milestones"),
                (Filter::Overdue, "Overdue tasks"),
                (Filter::Unassigned, "Unassigned tasks"),
                (Filter::NotStarted, "Not started"),
                (Filter::InProgress, "In progress"),
                (Filter::Complete, "Completed tasks"),
            ] {
                changed |= ui
                    .radio_value(&mut self.highlight.filter, filter, label)
                    .changed();
            }
            if menu::command(ui, "Clear highlight", !self.highlight.is_default()).clicked() {
                self.highlight = NetworkHighlight::default();
                changed = true;
                ui.close();
            }
            if changed {
                self.invalidate();
            }
        });
    }

    fn suggested_card_position(&self, selected: Option<TaskId>) -> NetworkPosition {
        let Some(layout) = &self.layout else {
            return canvas_position(pos2(PADDING, PADDING), 0.0);
        };
        let point = selected
            .and_then(|task| {
                let index = *layout.indices.get(&task)?;
                let card = layout.card(index)?;
                let start = self.placement.starts(layout, [task]).remove(&task)?;
                Some(start + vec2(card.width + layout.spacing.x, 0.0))
            })
            .unwrap_or(pos2(PADDING, PADDING + layout.header_height()));
        canvas_position(point, layout.header_height())
    }

    pub(super) fn import_templates(
        &mut self,
        source: &Plan,
        destination: &Plan,
    ) -> Result<(usize, usize), PlanError> {
        self.templates.import(source, destination)
    }

    pub(super) fn print_tools(&mut self, ui: &mut Ui) -> Option<PrintAction> {
        self.print.tools(ui)
    }

    pub(super) fn zoom_control(&mut self, ui: &mut Ui) {
        if style::slider(
            ui,
            &mut self.zoom,
            NetworkLayout::ZOOM,
            NetworkLayout::default().zoom,
            |slider| slider.suffix("%").text("Zoom"),
        )
        .changed()
        {
            self.reveal = true;
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        plan: &Plan,
        schedule: &Schedule,
        selected: &mut Option<TaskId>,
        access: jacaplan_core::server_api::ProjectAccess,
        highlights: &crate::workspace::TaskHighlights<'_>,
    ) -> Option<Action> {
        let palette = Palette::ui(ui);
        let can_edit = access.tasks.read && access.tasks.edit;
        if let Some(task) = self.convert_block.take() {
            let action = BlockAction::ConvertToTask(task);
            if plan.backlog.blocks().contains(&task) && action.available(access) {
                let confirm = egui::Modal::new(Id::new("network-time-block-conversion")).show(
                    ui.ctx(),
                    |ui| {
                        ui.set_width(350.0);
                        ui.heading("Convert time block to task?");
                        ui.label("All backlog items in this time block will move to Unplanned.");
                        ui.horizontal(|ui| {
                            let cancel = ui.button("Cancel").clicked();
                            let convert = ui.button("Convert time block to task").clicked();
                            (cancel, convert)
                        })
                        .inner
                    },
                );
                let (cancel, convert) = confirm.inner;
                if convert {
                    return Some(Action::Block(action));
                }
                if !cancel && !confirm.should_close() {
                    self.convert_block = Some(task);
                }
            }
        }
        if can_edit {
            if let Some(command) = self.dependencies.show_dialog(ui.ctx(), plan) {
                return Some(Action::dependency(command));
            }
        } else {
            self.dependencies.cancel();
            self.dependencies.close_dialog();
        }
        let linking = self.dependencies.linking;
        if linking {
            if let Some(index) = self.dependencies.source.and_then(|task| plan.index(task)) {
                ui.add(
                    egui::Label::new(format!(
                        "Predecessor · {}. Select the successor, or press Esc to exit.",
                        plan.tasks[index].name
                    ))
                    .truncate(),
                );
            } else {
                ui.label("Select or drag a predecessor to link tasks. Esc exits linking.");
            }
        }
        if self.templates.take_layout_change() {
            self.invalidate();
        }
        if self.layout.is_none() {
            let config = self.current_layout(plan);
            self.layout = Some(Layout::new(plan, schedule, &config));
        }
        let layout = self.layout.as_ref()?;
        let can_select = !linking && !self.routes.enabled;
        let can_create = can_edit && can_select;
        let Some(&first) = layout.columns.iter().flatten().next() else {
            if self.highlight.filters_cards() {
                *selected = None;
            }
            return egui::Frame::new()
                .fill(palette.panel)
                .show(ui, |ui| {
                    let (_, rect) = ui.allocate_space(ui.available_size());
                    let scale = self.zoom as f32 / 100.0;
                    let origin = rect.min + vec2(0.0, layout.project_summary_height() * scale);
                    let notice = if self.highlight.filters_cards() {
                        "No tasks match the Network filter."
                    } else if can_create {
                        "Double-click an empty spot to add a task."
                    } else {
                        "No scheduled tasks to show."
                    };
                    ui.painter().text(
                        origin + vec2(16.0, 16.0),
                        Align2::LEFT_TOP,
                        notice,
                        FontId::proportional(13.0),
                        palette.muted,
                    );
                    let response = canvas_response(ui, rect, Sense::click(), can_create);
                    if let Some(summary) = &layout.project_summary {
                        paint_project_summary(
                            ui,
                            origin,
                            scale,
                            summary,
                            &plan.name,
                            self.cards,
                            palette.panel,
                        );
                    }
                    if !can_create {
                        return None;
                    }
                    create_on_canvas(
                        &response,
                        origin,
                        scale,
                        0.0,
                        self.placement.enabled,
                        &mut self.creation_position,
                    )
                })
                .inner;
        };
        if let Some(group) = &mut self.selection {
            group.retain(|id| layout.indices.contains_key(id));
        }
        let before = *selected;
        let mut has_active = before.is_some() || self.selection.is_none();
        let mut active = selected
            .and_then(|id| {
                layout.indices.get(&id).copied().or_else(|| {
                    let index = plan.index(id)?;
                    layout.representative[index].or_else(|| {
                        (index + 1..plan.subtree_end(index))
                            .find(|&row| layout.cells[row].is_some())
                    })
                })
            })
            .unwrap_or(first);
        let mut focus = std::mem::take(&mut self.focus);
        let minimum = pos2(PADDING, PADDING + layout.header_height());
        let arrows = [
            Key::ArrowLeft,
            Key::ArrowRight,
            Key::ArrowUp,
            Key::ArrowDown,
        ];
        let (pointer, additive) = ui.input(|input| {
            let command = input
                .events
                .iter()
                .rev()
                .find_map(|event| match event {
                    egui::Event::PointerButton {
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers,
                        ..
                    } => Some(modifiers.command),
                    _ => None,
                })
                .unwrap_or(input.modifiers.command);
            (input.pointer.clone(), command)
        });
        let owns_focus = ui.memory(|memory| {
            memory.allows_interaction(ui.layer_id())
                && (focus || memory.has_focus(card_id(plan.tasks[active].id)))
        });
        let mut summary_toggle = None;
        let mut action = None;
        let mut page = Vec2::ZERO;
        if owns_focus {
            if !linking
                && has_active
                && !egui::Popup::is_any_open(ui.ctx())
                && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Delete))
            {
                let tasks = self
                    .selection
                    .clone()
                    .unwrap_or_else(|| [plan.tasks[active].id].into());
                if !tasks.is_empty() && access.tasks.edit {
                    action = Some(Action::Delete(tasks));
                }
            }
            if !linking && ui.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::A)) {
                self.selection = Some(layout.indices.keys().copied().collect());
            }
            if !linking && ui.input_mut(|input| input.consume_key(Modifiers::COMMAND, Key::Space)) {
                let task = plan.tasks[active].id;
                if let Some(group) = self.selection.as_mut() {
                    toggle_card(group, task);
                } else {
                    self.selection = Some(BTreeSet::from([task]));
                }
            }
            if linking && ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Enter)) {
                action = self
                    .dependencies
                    .activate(plan, plan.tasks[active].id)
                    .map(Action::dependency);
            }
            if plan.is_summary(active) {
                let task = plan.tasks[active].id;
                let collapsed = self.summaries.collapsed.contains(&task);
                let key = if collapsed {
                    Key::ArrowRight
                } else {
                    Key::ArrowLeft
                };
                if ui.input_mut(|input| input.consume_key(Modifiers::ALT, key)) {
                    summary_toggle = Some(task);
                }
            }
            let modifiers = ui.input(|input| input.modifiers);
            let consume = |key| ui.input_mut(|input| input.consume_key(modifiers, key));
            let navigation_key = (!modifiers.alt)
                .then(|| {
                    arrows
                        .into_iter()
                        .chain([Key::Home, Key::End, Key::PageUp, Key::PageDown])
                        .find(|&key| consume(key))
                })
                .flatten();
            if let Some(key) = navigation_key {
                let diagram = Diagram {
                    layout,
                    plan,
                    schedule,
                    positions: self.placement.positions(),
                    preview: None,
                    origin: Pos2::ZERO,
                    scale: 1.0,
                };
                match key {
                    Key::Home | Key::End => {
                        let axis = if modifiers.command { Vec2::Y } else { Vec2::X };
                        let direction = if key == Key::Home { -axis } else { axis };
                        if let Some(next) = diagram.edge(direction) {
                            if modifiers.shift && !linking {
                                extend_selection(
                                    &mut self.selection,
                                    plan.tasks[active].id,
                                    plan.tasks[next].id,
                                );
                            }
                            active = next;
                            self.reveal = true;
                        }
                    }
                    Key::PageUp | Key::PageDown => {
                        let axis = if modifiers.command { Vec2::X } else { Vec2::Y };
                        page = if key == Key::PageUp { axis } else { -axis };
                        self.reveal = false;
                    }
                    _ if modifiers.command => {
                        if self.placement.enabled && !linking && !modifiers.shift {
                            let tasks =
                                movement_tasks(self.selection.as_ref(), plan.tasks[active].id);
                            let starts = self.placement.starts(layout, tasks);
                            self.placement.nudge(starts, arrow_direction(key), minimum);
                            self.reveal = true;
                        }
                    }
                    _ => {
                        if let Some(next) = diagram.neighbor(active, key) {
                            if modifiers.shift && !linking {
                                extend_selection(
                                    &mut self.selection,
                                    plan.tasks[active].id,
                                    plan.tasks[next].id,
                                );
                            }
                            active = next;
                            self.reveal = true;
                        }
                    }
                }
                // Egui applies spatial focus at the end of this frame. Give
                // the selected card focus on the repaint, after that movement.
                self.focus = true;
                focus = false;
                ui.ctx().request_repaint();
            }
        }
        let mut navigating = self.focus;
        let reveal = std::mem::take(&mut self.reveal);
        let available = ui.available_size();
        let bounds = Rect::from_min_size(ui.next_widget_position(), available);
        let previous_zoom = self.zoom;
        let zoom_anchor = crate::table::wheel_zoom(ui, bounds).and_then(|(pointer, factor)| {
            self.zoom = ((f32::from(self.zoom) * factor).round() as u16)
                .clamp(*NetworkLayout::ZOOM.start(), *NetworkLayout::ZOOM.end());
            (self.zoom != previous_zoom).then_some(pointer)
        });
        let scale = self.zoom as f32 / 100.0;
        let mut placement_action = None;
        let preview = self.placement.preview(pointer.latest_pos(), scale, minimum);
        let appearance = self.links.appearance;
        let background = appearance.background.map_or(palette.panel, style::color);
        let mut diagram = Diagram {
            layout,
            plan,
            schedule,
            positions: self.placement.positions(),
            preview: preview.as_ref(),
            origin: Pos2::ZERO,
            scale,
        };
        let guide_size = self.print.prepare(&diagram, self.links.straight);
        egui::Frame::new()
            .fill(background)
            .stroke(Stroke::new(1.0_f32, palette.line))
            .corner_radius(5)
            .show(ui, |ui| {
                let scroll_id = Id::new("dependency-network");
                let mut scroll = egui::ScrollArea::both()
                    .id_salt(scroll_id)
                    .auto_shrink([false, false])
                    .scroll_source(egui::scroll_area::ScrollSource {
                        drag: false,
                        ..Default::default()
                    })
                    .max_height((available.y - 2.0).max(1.0));
                if let Some(pointer) = zoom_anchor {
                    let id = ui.make_persistent_id(scroll_id);
                    let offset = egui::scroll_area::State::load(ui.ctx(), id)
                        .map_or(Vec2::ZERO, |state| state.offset);
                    let anchor = pointer - ui.next_widget_position();
                    let ratio = f32::from(self.zoom) / f32::from(previous_zoom);
                    scroll = scroll.scroll_offset(((offset + anchor) * ratio - anchor).max(Vec2::ZERO));
                }
                scroll.show(ui, |ui| {
                        let header = vec2(0.0, layout.project_summary_height() * scale);
                        let (_, surface) = ui.allocate_space(diagram.size().max(self.routes.size(&diagram)).max(guide_size) + header);
                        let origin = surface.min + header;
                        diagram.origin = origin;
                        let clip = ui.clip_rect();
                        if page != Vec2::ZERO {
                            ui.scroll_with_delta(page * clip.size());
                        }
                        let mut selection_box = None;
                        let mut selection_preview = None;
                        let canvas = canvas_response(
                            ui, clip, if can_select { Sense::click_and_drag() } else { Sense::click() }, can_create,
                        );
                        if canvas.clicked_by(egui::PointerButton::Primary)
                            && canvas.interact_pointer_pos().is_some()
                        {
                            self.selection = Some(BTreeSet::new());
                            self.dependencies.clear_source();
                            has_active = false;
                            focus = false;
                            canvas.request_focus();
                        }
                        if can_select {
                            if can_create && let Some(create) = create_on_canvas(
                                &canvas, origin, scale, layout.header_height(),
                                self.placement.enabled, &mut self.creation_position,
                            ) {
                                action = Some(create);
                            }
                            if canvas.drag_started_by(egui::PointerButton::Primary)
                                && let Some(start) = pointer.press_origin()
                                && !layout.columns.iter().flatten().any(|&index| {
                                    diagram.rect(index).is_some_and(|card| card.contains(start))
                                })
                                && !layout.project_summary.as_ref().is_some_and(|summary| {
                                    project_summary_rect(origin, scale, summary).contains(start)
                                })
                            {
                                self.selection_origin = Some((start - origin) / scale);
                            }
                            if let Some(start) = self.selection_origin
                                && let Some(end) = pointer.latest_pos()
                            {
                                let start = origin + start * scale;
                                let end = end.clamp(clip.min, clip.max);
                                let area = SelectionBox::new(start, end);
                                let included = layout.columns.iter().flatten().copied().filter(|&index| {
                                    diagram.rect(index).is_some_and(|card| area.includes(card))
                                });
                                let first = included.clone().next();
                                let group: BTreeSet<_> = included.map(|index| plan.tasks[index].id).collect();
                                if pointer.primary_released() {
                                    self.selection_origin = None;
                                    if let Some(first) = first {
                                        if !group.contains(&plan.tasks[active].id) {
                                            active = first;
                                        }
                                        ui.memory_mut(|memory| memory.request_focus(card_id(plan.tasks[active].id)));
                                        navigating = true;
                                    } else {
                                        canvas.request_focus();
                                        focus = false;
                                    }
                                    has_active = first.is_some();
                                    self.selection = Some(group);
                                } else {
                                    selection_box = Some(area);
                                    selection_preview = Some(group);
                                }
                            } else if !pointer.primary_down() {
                                self.selection_origin = None;
                            }
                        } else {
                            self.selection_origin = None;
                        }
                        style::paint_background(ui.painter(), origin, scale, background, appearance.pattern);
                        for (index, band) in layout.bands.iter().enumerate() {
                            let header = band.header;
                            let rect = Rect::from_min_size(origin + vec2(header.x, header.y) * scale,
                                vec2(header.width, header.height) * scale);
                            if clip.intersects(rect) {
                                ui.interact(rect, Id::new(("network-group-header", index)), Sense::hover())
                                    .widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, band.label.clone()));
                                ui.painter().rect_filled(rect, 3, palette.selected);
                                paint_label(ui.painter(), rect, &band.label, 12.0 * scale, palette.ink, false, 7.0 * scale);
                            }
                        }
                        if let Some(summary) = &layout.project_summary {
                            paint_project_summary(ui, origin, scale, summary, &plan.name, self.cards, background);
                        }
                        if reveal
                            && let Some(rect) = diagram.rect(active)
                            && !clip.contains_rect(rect)
                        {
                            ui.scroll_to_rect(rect, Some(Align::Center));
                        }
                        if focus {
                            ui.memory_mut(|memory| {
                                memory.request_focus(card_id(plan.tasks[active].id))
                            });
                        }
                        for (column, &date) in layout.dates.iter().enumerate() {
                            let center = origin + vec2(
                                layout.column_center(column),
                                PADDING + DATE_HEADER_HEIGHT * 0.5,
                            ) * scale;
                            ui.painter().text(
                                center,
                                Align2::CENTER_CENTER,
                                layout.date_label(date, &crate::locale::get()),
                                FontId::proportional(13.0 * scale),
                                appearance.background.map_or(palette.muted, |color| style::color(color.contrast_ink())),
                            );
                        }
                        let paths = if has_active {
                            layout.task_path(plan, schedule, plan.tasks[active].id, self.task_path)
                        } else {
                            NetworkTaskPath::default()
                        };
                        paint_links(ui.painter(), &diagram, &self.templates, &self.routes, active, self.links, &paths);
                        if self.dependencies.dragging {
                            if pointer.primary_released() {
                                let source = self.dependencies.source;
                                let destination = pointer.latest_pos().filter(|point| clip.contains(*point))
                                    .and_then(|point| layout.columns.iter().flatten().rev().copied().find(|&index| {
                                        Some(plan.tasks[index].id) != source && diagram.rect(index).is_some_and(|card| card.contains(point))
                                    }));
                                if let Some(index) = destination {
                                    action = self.dependencies.activate(plan, plan.tasks[index].id).map(Action::dependency);
                                    if linking {
                                        active = index;
                                        self.focus = true;
                                    }
                                    ui.ctx().request_repaint();
                                }
                                self.dependencies.clear_source();
                            }
                        } else if !linking {
                            self.routes.show(ui, &diagram, self.links.straight);
                            if can_edit
                                && let Some(key) = self.routes.dependency_at_pointer(ui, &diagram, self.links.straight)
                            {
                                self.dependencies.open(plan, key);
                            }
                        }
                        let moved = |index: usize| preview.as_ref().is_some_and(|positions| positions.contains_key(&plan.tasks[index].id));
                        let cards = || layout.columns.iter().flatten().copied();
                        let cards = cards().filter(|&index| !moved(index))
                            .chain(cards().filter(|&index| moved(index)));
                        for index in cards {
                            let Some(rect) = diagram.rect(index) else {
                                continue;
                            };
                            let task = &plan.tasks[index];
                            let card_was_selected = self.selection.as_ref().map_or(has_active && index == active,
                                |group| group.contains(&task.id));
                            let sense = if can_select || linking {
                                Sense::click_and_drag()
                            } else {
                                Sense::click()
                            };
                            let response = ui.interact(rect, card_id(task.id), sense);
                            if response.secondary_clicked() {
                                self.selection = None;
                                response.request_focus();
                                active = index;
                                has_active = true;
                            } else if linking {
                                if response.drag_started_by(egui::PointerButton::Primary) {
                                    self.dependencies.source = Some(task.id);
                                    self.dependencies.dragging = true;
                                    response.request_focus();
                                    active = index;
                                    has_active = true;
                                } else if response.clicked() {
                                    response.request_focus();
                                    active = index;
                                    has_active = true;
                                    action = self.dependencies.activate(plan, task.id).map(Action::dependency);
                                }
                            } else if can_select && response.drag_started_by(egui::PointerButton::Primary)
                                && let Some(press) = pointer.press_origin()
                            {
                                if card_was_selected {
                                    response.request_focus();
                                    active = index;
                                    has_active = true;
                                    let tasks = movement_tasks(self.selection.as_ref(), task.id);
                                    let starts = self.placement.starts(layout, tasks);
                                    placement_action = Some(placement::Action::Begin(starts, press));
                                } else if can_edit {
                                    self.dependencies.source = Some(task.id);
                                    self.dependencies.dragging = true;
                                }
                            } else if response.double_clicked() && !additive {
                                self.selection = None;
                                response.request_focus();
                                active = index;
                                has_active = true;
                                action = Some(Action::Inspect(task.id));
                            } else if response.clicked() {
                                if additive {
                                    let previous = plan.tasks[active].id;
                                    let group = self.selection.get_or_insert_with(|| BTreeSet::from([previous]));
                                    toggle_card(group, task.id);
                                } else {
                                    self.selection = None;
                                }
                                active = index;
                                has_active = true;
                                response.request_focus();
                            }
                            if !navigating && !self.dependencies.dragging && response.has_focus()
                                && (!has_active || index != active) && action.is_none()
                            {
                                active = index;
                                if !has_active && self.selection.as_ref().is_some_and(BTreeSet::is_empty) {
                                    self.selection = None;
                                }
                                has_active = true;
                                if !clip.contains_rect(rect) {
                                    ui.scroll_to_rect(rect, Some(Align::Center));
                                }
                            }
                            if !clip.intersects(rect) && !response.has_focus() {
                                continue;
                            }
                            let block_action = if plan.backlog.blocks().contains(&task.id) {
                                Some(BlockAction::ConvertToTask(task.id))
                            } else {
                                BlockAction::for_task(plan, schedule, task.id)
                            };
                            menu::context(&response, |ui| {
                                if let Some(block_action) = block_action {
                                    let label = match block_action {
                                        BlockAction::Designate(_) => "Convert task to time block",
                                        _ => block_action.label(),
                                    };
                                    if menu::item_with(ui, label, block_action.available(access), None, false).clicked() {
                                        if let BlockAction::ConvertToTask(task) = block_action {
                                            self.convert_block = Some(task);
                                        } else {
                                            action = Some(Action::Block(block_action));
                                        }
                                        ui.close();
                                    }
                                }
                                if menu::item_with(ui, "Delete", access.tasks.edit, Some("Delete".into()), true).clicked() {
                                    let tasks = self.selection.as_ref()
                                        .filter(|group| group.contains(&task.id))
                                        .cloned()
                                        .unwrap_or_else(|| [task.id].into());
                                    action = Some(Action::Delete(tasks));
                                    ui.close();
                                }
                            });
                            let timing = &schedule.rows[index];
                            let predecessor_names = layout.incoming[index].iter()
                                .map(|link| {
                                    format!("#{} ({})", plan.tasks[link.source].id, link.label_with_units(plan.work_time_units))
                                })
                                .collect::<Vec<_>>()
                                .join(", ");
                            let summary = plan.is_summary(index);
                            let highlighted = layout.is_highlighted(index);
                            let role = paths.cards.get(&index).copied();
                            let template = self.templates.saved().for_card(task.id, timing, summary, highlighted);
                            let card_selected = selection_preview.as_ref().or(self.selection.as_ref())
                                .map_or(index == active, |group| group.contains(&task.id));
                            response.widget_info(|| {
                                let name = if self.cards.compact {
                                    format!("#{} · {}", task.id, task.name)
                                } else {
                                    format!("{} (#{})", task.name, task.id)
                                };
                                let progress = if self.cards.progress && timing.percent_complete > 0 {
                                    format!(", {}% complete", timing.percent_complete)
                                } else {
                                    String::new()
                                };
                                let detail = template.filter(|item| !self.cards.compact && !item.fields.is_empty())
                                    .map(|item| format!(", {}", templates::details(item, plan, schedule, index)))
                                    .unwrap_or_default();
                                let match_note = if highlighted { ", matches highlight" } else { "" };
                                let path_note = role.map_or_else(String::new, |role| format!(", {}", role.label()));
                                WidgetInfo::selected(
                                    WidgetType::SelectableLabel,
                                    response.enabled(),
                                    card_selected,
                                    if predecessor_names.is_empty() {
                                        format!("{name}, {}{progress}{detail}{match_note}{path_note}", status(plan, timing))
                                    } else {
                                        format!(
                                            "{name}, {}{progress}{detail}{match_note}{path_note}, predecessors {}",
                                            status(plan, timing),
                                            predecessor_names
                                        )
                                    },
                                )
                            });
                            paint_card(
                                ui.painter(),
                                rect,
                                &diagram,
                                index,
                                card_selected || self.dependencies.source == Some(task.id),
                                CardStyle {
                                    display: self.cards,
                                    template,
                                    background,
                                    match_predecessor_border: appearance.match_predecessor_border,
                                },
                            );
                            if highlighted {
                                let center = rect.center_top() + vec2(0.0, 4.0 * scale);
                                ui.painter().line_segment([center - vec2(13.0, 0.0) * scale, center + vec2(13.0, 0.0) * scale],
                                    Stroke::new(3.0 * scale, palette.warning_text));
                            }
                            if let Some(role) = role {
                                let center = rect.center_bottom() - vec2(0.0, 3.0 * scale);
                                ui.painter().line_segment([center - vec2(18.0, 0.0) * scale, center + vec2(18.0, 0.0) * scale],
                                    Stroke::new(3.0 * scale, path_color(role, palette)));
                            }
                            if response.has_focus() && !card_selected {
                                ui.painter().rect_stroke(rect.expand(3.0), 5, Stroke::new(1.5_f32, palette.ink), StrokeKind::Outside);
                            }
                            if plan.is_summary(index) {
                                let collapsed = self.summaries.collapsed.contains(&task.id);
                                let size = (24.0 * scale).max(20.0);
                                let inset = layout.card_shape(index).content_inset(rect.height() / scale);
                                let corner = rect.right_top() + vec2(-4.0 - inset, 4.0) * scale;
                                let toggle_rect = Rect::from_min_max(corner - vec2(size, 0.0), corner + vec2(0.0, size));
                                let label = if collapsed { "Expand subtasks" } else { "Collapse subtasks" };
                                let symbol = if collapsed { "+" } else { "-" };
                                let face = RichText::new(symbol).strong().size((16.0 * scale).max(14.0));
                                let toggle = ui.push_id(task.id, |ui| {
                                    ui.put(toggle_rect, egui::Button::new(face).min_size(vec2(size, size)))
                                }).inner;
                                toggle.widget_info(|| WidgetInfo::selected(
                                    WidgetType::Button, toggle.enabled(), !collapsed, format!("{label} for {}", task.name),
                                ));
                                if toggle.on_hover_text(label).clicked() {
                                    summary_toggle = Some(task.id);
                                    active = index;
                                    has_active = true;
                                }
                            }
                            highlights.paint(ui.painter(), &response, task.id);
                            let response = if linking {
                                response.on_hover_cursor(egui::CursorIcon::PointingHand)
                            } else if card_selected && can_select {
                                response.on_hover_cursor(egui::CursorIcon::Grab)
                            } else {
                                response
                            };
                            response.on_hover_ui(|ui| {
                                ui.label(&task.name);
                                if let Some(role) = role {
                                    ui.label(role.label());
                                }
                                if self.cards.progress && timing.percent_complete > 0 {
                                    ui.label(format!("{}% complete", timing.percent_complete));
                                }
                                if let Some(item) = template.filter(|item| !self.cards.compact && !item.fields.is_empty()) {
                                    ui.label(templates::details(item, plan, schedule, index));
                                }
                                if can_select && card_selected {
                                    ui.weak("Drag to move");
                                } else if can_select && can_edit {
                                    ui.weak("Drag to another block to create a dependency");
                                }
                                if !linking {
                                    ui.weak(format!("Shift+arrow extends the selection. {COMMAND_NAME}+click or {COMMAND_NAME}+Space toggles a card."));
                                }
                            });
                        }
                        if self.dependencies.dragging
                            && let Some(source) = self.dependencies.source
                            && let Some(from) = layout.indices.get(&source).and_then(|&index| diagram.rect(index))
                            && let Some(point) = pointer.latest_pos()
                        {
                            ui.painter().line_segment([from.center(), point], Stroke::new(2.0_f32, palette.accent));
                        }
                        self.print.paint(ui, origin, scale);
                        if let Some(area) = selection_box {
                            area.paint(ui.painter(), palette);
                        }
                    });
            });
        if let Some(task) = summary_toggle {
            self.summaries.toggle(task);
            self.invalidate();
            self.focus_selection();
            ui.ctx().request_repaint();
        }
        if let Some(change) = placement_action {
            self.placement.apply(change, plan);
            ui.ctx().request_repaint();
        }
        if pointer.primary_released() && self.placement.finish(preview) {
            ui.ctx().request_repaint();
        }
        *selected = has_active.then(|| plan.tasks[active].id);
        if *selected != before {
            ui.ctx().request_repaint();
        }
        action
    }
}

fn canvas_position(point: Pos2, header: f32) -> NetworkPosition {
    let coordinate = |value: f32| (value.round() as u32).min(NetworkLayout::MAX_COORDINATE);
    NetworkPosition {
        x: coordinate(point.x.max(PADDING)),
        y: coordinate(point.y.max(PADDING + header)),
    }
}

fn canvas_response(ui: &Ui, bounds: Rect, sense: Sense, can_create: bool) -> egui::Response {
    // Cards and link handles register later and take priority where they overlap the canvas.
    let response = ui.interact(bounds, ui.id().with("network-create-canvas"), sense);
    if can_create {
        response.widget_info(|| {
            WidgetInfo::labeled(
                WidgetType::Button,
                response.enabled(),
                "Network canvas, add task",
            )
        });
    }
    response
}

fn create_on_canvas(
    response: &egui::Response,
    origin: Pos2,
    scale: f32,
    header: f32,
    manual: bool,
    target: &mut Option<NetworkPosition>,
) -> Option<Action> {
    let position = || {
        manual.then(|| {
            let pointer = response.interact_pointer_pos().unwrap_or(origin);
            canvas_position(((pointer - origin) / scale).to_pos2(), header)
        })
    };
    if response.double_clicked() || response.clicked() && response.interact_pointer_pos().is_none()
    {
        return Some(Action::Create {
            position: position(),
            milestone: false,
        });
    }
    if response.secondary_clicked() {
        *target = position();
    }
    let mut action = None;
    menu::context(response, |ui| {
        if menu::item(
            ui,
            if manual {
                "Add task here…"
            } else {
                "Add task…"
            },
        )
        .clicked()
        {
            action = Some(Action::Create {
                position: *target,
                milestone: false,
            });
            ui.close();
        }
        if menu::item(
            ui,
            if manual {
                "Add milestone here…"
            } else {
                "Add milestone…"
            },
        )
        .clicked()
        {
            action = Some(Action::Create {
                position: *target,
                milestone: true,
            });
            ui.close();
        }
        if menu::item(ui, "Add time block…").clicked() {
            action = Some(Action::AddTimeBlock(None));
            ui.close();
        }
    });
    action
}

struct SelectionBox {
    rect: Rect,
    crossing: bool,
}

impl SelectionBox {
    fn new(start: Pos2, end: Pos2) -> Self {
        Self {
            rect: Rect::from_two_pos(start, end),
            crossing: end.x < start.x,
        }
    }

    fn includes(&self, card: Rect) -> bool {
        if self.crossing {
            self.rect.intersects(card)
        } else {
            self.rect.contains_rect(card)
        }
    }

    fn paint(&self, painter: &Painter, palette: &Palette) {
        let stroke = Stroke::new(1.5_f32, palette.accent);
        painter.rect_filled(self.rect, 0, palette.accent.gamma_multiply(0.12));
        if self.crossing {
            let rect = self.rect;
            painter.extend(Shape::dashed_line(
                &[
                    rect.left_top(),
                    rect.right_top(),
                    rect.right_bottom(),
                    rect.left_bottom(),
                    rect.left_top(),
                ],
                stroke,
                5.0,
                3.0,
            ));
        } else {
            painter.rect_stroke(self.rect, 0, stroke, StrokeKind::Inside);
        }
    }
}

fn toggle_card(group: &mut BTreeSet<TaskId>, task: TaskId) {
    if !group.remove(&task) {
        group.insert(task);
    }
}

fn extend_selection(selection: &mut Option<BTreeSet<TaskId>>, active: TaskId, target: TaskId) {
    selection
        .get_or_insert_with(|| BTreeSet::from([active]))
        .insert(target);
}

fn movement_tasks(selection: Option<&BTreeSet<TaskId>>, task: TaskId) -> Vec<TaskId> {
    selection.map_or_else(|| vec![task], |group| group.iter().copied().collect())
}

fn card_id(id: TaskId) -> Id {
    Id::new(("network-task", id))
}

fn status(plan: &Plan, timing: &Timing) -> String {
    if timing.critical() {
        "Critical".into()
    } else {
        format!(
            "{} slack",
            timing
                .slack_duration()
                .unwrap_or_default()
                .display_with_units(plan.work_time_units)
        )
    }
}

fn align_control(
    ui: &mut Ui,
    label: &str,
    alignment: &mut NetworkAlignment,
    [start, end]: [&str; 2],
) {
    let caption = ui.label(label);
    let choices = [
        (NetworkAlignment::Fill, "Fill"),
        (NetworkAlignment::Start, start),
        (NetworkAlignment::Center, "Center"),
        (NetworkAlignment::End, end),
    ];
    let selected = choices
        .iter()
        .find(|(value, _)| value == alignment)
        .map_or("Fill", |(_, text)| *text);
    menu::combo(("network-card-alignment", label))
        .selected_text(selected)
        .show_ui(ui, |ui| {
            for (value, text) in choices {
                ui.selectable_value(alignment, value, text);
            }
        })
        .response
        .labelled_by(caption.id);
}

fn project_summary_rect(origin: Pos2, scale: f32, summary: &NetworkProjectSummary) -> Rect {
    let card = summary.card;
    Rect::from_min_size(
        origin + vec2(card.x, card.y) * scale,
        vec2(card.width, card.height) * scale,
    )
}

fn paint_project_summary(
    ui: &Ui,
    origin: Pos2,
    scale: f32,
    summary: &NetworkProjectSummary,
    name: &str,
    display: CardDisplay,
    background: egui::Color32,
) {
    let rect = project_summary_rect(origin, scale, summary);
    let palette = Palette::ui(ui);
    let response = ui.interact(rect, Id::new("network-project-summary"), Sense::click());
    let mut description = format!("{name}\n{}\n{}", summary.dates, summary.detail);
    for value in summary.fields.iter().filter(|value| !value.is_empty()) {
        description.push('\n');
        description.push_str(value);
    }
    response.widget_info(|| {
        WidgetInfo::labeled(
            WidgetType::Label,
            true,
            format!("Project summary, {description}"),
        )
    });
    let template = summary.template.as_ref();
    let base = style::rgb(palette.panel).blend(style::rgb(palette.accent), 0.09);
    let pattern = template.map_or(NetworkCardPattern::Solid, |template| template.fill_pattern);
    let custom_fill = template.and_then(|template| template.fill);
    let fill = pattern.background(custom_fill.unwrap_or(base), style::rgb(background));
    let custom_ink = custom_fill.is_some() || pattern != NetworkCardPattern::Solid;
    let ink = if custom_ink {
        style::color(fill.contrast_ink())
    } else {
        palette.ink
    };
    let border = template
        .and_then(|template| template.border)
        .map_or(palette.accent, style::color);
    let width = f32::from(template.map_or(1, NetworkCardTemplate::border_width));
    let painter = ui.painter();
    let shape = summary.shape();
    style::paint_card_frame(
        painter,
        rect,
        scale,
        shape,
        pattern,
        fill,
        Stroke::new(width, border),
    );
    if display.progress {
        let color = if custom_ink {
            style::color(fill.blend(fill.contrast_ink(), 0.65))
        } else if summary.percent_complete >= 100 {
            palette.progress
        } else {
            palette.in_progress
        };
        for segment in network_progress_segments(summary.card, shape, summary.percent_complete) {
            painter.line_segment(
                segment.map(|[x, y]| origin + vec2(x, y) * scale),
                Stroke::new(1.2 * scale, color),
            );
        }
    }
    if display.compact {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "#0",
            FontId::proportional(14.0 * scale),
            ink,
        );
    } else if let Some(template) = template {
        let rect = rect.shrink2(vec2(shape.content_inset(summary.card.height) * scale, 0.0));
        let title = Rect::from_min_size(
            rect.min + vec2(11.0, 6.0) * scale,
            vec2(rect.width() - 22.0 * scale, 23.0 * scale),
        );
        paint_label(painter, title, name, 15.0 * scale, ink, false, 0.0);
        templates::paint_field_grid(painter, rect, scale, template, fill, ink, |slot, _| {
            summary.fields[slot].clone()
        });
    } else {
        for (top, text, size) in [
            (7.0, "Project summary", 11.0),
            (24.0, name, 16.0),
            (47.0, summary.dates.as_str(), 12.0),
            (64.0, summary.detail.as_str(), 12.0),
        ] {
            let label = Rect::from_min_size(
                rect.min + vec2(10.0, top) * scale,
                vec2(summary.card.width - 20.0, 19.0) * scale,
            );
            paint_label(painter, label, text, size * scale, palette.ink, false, 0.0);
        }
    }
    response.on_hover_text(description);
}

struct CardStyle<'a> {
    display: CardDisplay,
    template: Option<&'a NetworkCardTemplate>,
    background: egui::Color32,
    match_predecessor_border: bool,
}

fn paint_card(
    painter: &Painter,
    rect: Rect,
    diagram: &Diagram<'_>,
    index: usize,
    highlighted: bool,
    style: CardStyle<'_>,
) {
    let CardStyle {
        display,
        template,
        background,
        match_predecessor_border,
    } = style;
    let plan = diagram.plan;
    let schedule = diagram.schedule;
    let scale = diagram.scale;
    let task = &plan.tasks[index];
    let timing = &schedule.rows[index];
    let summary = plan.is_summary(index);
    let time_block = plan.backlog.blocks().contains(&task.id);
    let palette = Palette::current(painter.ctx());
    let border = if highlighted {
        palette.accent
    } else {
        style::card_border(
            palette,
            timing.critical(),
            template,
            match_predecessor_border,
        )
    };
    let default_fill = if summary {
        style::color(style::rgb(palette.panel).blend(style::rgb(palette.accent), 0.09))
    } else {
        palette.panel
    };
    let custom_fill = template.and_then(|item| item.fill);
    let pattern = template.map_or(NetworkCardPattern::Solid, |item| item.fill_pattern);
    let fill = pattern.background(
        custom_fill.unwrap_or_else(|| style::rgb(default_fill)),
        style::rgb(background),
    );
    let shape = template.map_or_else(Default::default, NetworkCardTemplate::shape);
    let status_ink = if timing.critical() {
        palette.critical_text
    } else {
        palette.muted
    };
    let width =
        f32::from(template.map_or(1, NetworkCardTemplate::border_width)) + f32::from(highlighted);
    style::paint_card_frame(
        painter,
        rect,
        scale,
        shape,
        pattern,
        fill,
        Stroke::new(width, border),
    );
    if display.progress && timing.percent_complete > 0 {
        let color = if custom_fill.is_some() || pattern != NetworkCardPattern::Solid {
            style::color(fill.blend(fill.contrast_ink(), 0.65))
        } else if timing.percent_complete >= 100 {
            palette.progress
        } else {
            palette.in_progress
        };
        let logical = NetworkRect {
            x: 0.0,
            y: 0.0,
            width: rect.width() / scale,
            height: rect.height() / scale,
        };
        for segment in network_progress_segments(logical, shape, timing.percent_complete) {
            painter.line_segment(
                segment.map(|[x, y]| rect.min + vec2(x, y) * scale),
                Stroke::new(1.2 * scale, color),
            );
        }
    }
    let rect = rect.shrink2(vec2(
        shape.content_inset(rect.height() / scale) * scale,
        0.0,
    ));
    if summary {
        let rail = Rect::from_min_max(
            rect.min + vec2(4.0, 7.0) * scale,
            pos2(rect.left() + 7.0 * scale, rect.bottom() - 7.0 * scale),
        );
        let accent = if custom_fill.is_some() || pattern != NetworkCardPattern::Solid {
            style::color(fill.contrast_ink())
        } else {
            palette.accent
        };
        painter.rect_filled(rail, 2, accent);
    }
    if display.compact {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            format!("#{}", task.id),
            FontId::proportional(14.0 * scale),
            palette.ink,
        );
        return;
    }

    if let Some(template) = template {
        templates::paint_fields(painter, rect, diagram, index, template, fill);
        return;
    }

    let head = Rect::from_min_max(
        rect.min + vec2(11.0, 8.0) * scale,
        rect.max - vec2(11.0, 58.0) * scale,
    );
    let name = Rect::from_min_max(
        rect.min + vec2(11.0, 32.0) * scale,
        rect.max - vec2(11.0, 31.0) * scale,
    );
    let foot = Rect::from_min_max(
        rect.min + vec2(11.0, 60.0) * scale,
        rect.max - vec2(11.0, 8.0) * scale,
    );
    let code = if summary {
        format!("#{} · Summary", task.id)
    } else if time_block {
        format!("#{} · Time block", task.id)
    } else if timing.milestone {
        format!("#{} · Milestone", task.id)
    } else {
        format!("#{}", task.id)
    };
    let status_right = head.right() - if summary { 25.0 * scale } else { 0.0 };
    let header_split = status_right - 74.0 * scale;
    paint_label(
        painter,
        Rect::from_min_max(head.min, pos2(header_split, head.bottom())),
        &code,
        11.0 * scale,
        palette.muted,
        false,
        0.0,
    );
    paint_label(
        painter,
        Rect::from_min_max(
            pos2(header_split, head.top()),
            pos2(status_right, head.bottom()),
        ),
        &status(plan, timing),
        11.0 * scale,
        status_ink,
        true,
        0.0,
    );
    paint_label(
        painter,
        name,
        &task.name,
        16.0 * scale,
        palette.ink,
        false,
        0.0,
    );

    let locale = crate::locale::get();
    let start = locale.short_date(timing.start.date);
    let dates = if timing.duration.is_zero() {
        format!("{start} {}", locale.time(timing.start.time))
    } else if timing.start.date == timing.finish.date {
        format!(
            "{start} {}–{}",
            locale.time(timing.start.time),
            locale.time(timing.finish.time)
        )
    } else {
        format!("{start} – {}", locale.short_date(timing.finish.date))
    };
    let footer_split = foot.right() - 51.0 * scale;
    paint_label(
        painter,
        Rect::from_min_max(foot.min, pos2(footer_split, foot.bottom())),
        &dates,
        12.0 * scale,
        palette.muted,
        false,
        0.0,
    );
    paint_label(
        painter,
        Rect::from_min_max(pos2(footer_split, foot.top()), foot.max),
        &timing
            .duration_input()
            .display_with_units(plan.work_time_units)
            .to_string(),
        12.0 * scale,
        palette.muted,
        true,
        0.0,
    );
}

fn paint_links(
    painter: &Painter,
    diagram: &Diagram<'_>,
    templates: &Templates,
    routes: &routes::Editor,
    active: usize,
    display: LinkDisplay,
    paths: &NetworkTaskPath,
) {
    let palette = Palette::current(painter.ctx());
    let scale = diagram.scale;
    for &target in diagram.layout.columns.iter().flatten() {
        let Some(to) = diagram.rect(target) else {
            continue;
        };
        let task = &diagram.plan.tasks[target];
        for link in &diagram.layout.incoming[target] {
            let source = link.source;
            let id = diagram.plan.tasks[source].id;
            let Some(from) = diagram.rect(source) else {
                continue;
            };
            let [x, y] = diagram.layout.link_margin;
            if !painter
                .clip_rect()
                .intersects(from.union(to).expand2(vec2(x, y) * scale))
            {
                continue;
            }
            let critical = link.critical;
            let appearance = display.appearance;
            let default = if critical {
                palette.critical
            } else {
                palette.muted
            };
            let role = paths.links.get(&(source, target)).copied();
            let color = if let Some(role) = role {
                path_color(role, palette)
            } else if appearance.match_predecessor_border {
                let timing = &diagram.schedule.rows[source];
                let template = templates.saved().for_card(
                    id,
                    timing,
                    diagram.plan.is_summary(source),
                    diagram.layout.is_highlighted(source),
                );
                style::card_border(palette, timing.critical(), template, true)
            } else {
                appearance
                    .dependency_color(critical)
                    .map_or(default, style::color)
            };
            let stroke = Stroke::new(
                if role.is_some() {
                    if critical { 3.6_f32 } else { 3.0_f32 }
                } else if critical || source == active || target == active {
                    2.3_f32
                } else {
                    1.3_f32
                },
                color,
            );
            let edge = routes::Edge {
                key: (id, task.id),
                from,
                to,
            };
            let path = routes.path(diagram, edge, display.straight);
            paint_link(
                painter,
                path,
                stroke,
                scale,
                display
                    .labels
                    .then(|| link.label_with_units(diagram.plan.work_time_units)),
                display,
                palette,
            );
        }
    }
}

fn path_color(role: NetworkPathRole, palette: &Palette) -> egui::Color32 {
    match role {
        NetworkPathRole::Predecessor => palette.path_predecessor,
        NetworkPathRole::DrivingPredecessor => palette.path_driving,
        NetworkPathRole::Successor => palette.path_successor,
        NetworkPathRole::DrivenSuccessor => palette.path_driven,
    }
}

fn paint_link(
    painter: &Painter,
    path: Vec<Pos2>,
    stroke: Stroke,
    scale: f32,
    label: Option<String>,
    display: LinkDisplay,
    palette: &Palette,
) {
    let points: Vec<_> = path.iter().map(|point| [point.x, point.y]).collect();
    let path: Vec<_> = network_rounded_route(&points, 11.0 * scale)
        .into_iter()
        .map(|[x, y]| pos2(x, y))
        .collect();
    let Some(&end) = path.last() else { return };
    // Leave a small break in the underlying line at unavoidable crossings.
    if !display.straight {
        let paper = display
            .appearance
            .background
            .map_or(palette.panel, style::color);
        painter.add(Shape::line(
            path.clone(),
            Stroke::new(stroke.width + 4.0 * scale, paper),
        ));
    }
    let line = painter.add(Shape::Noop);
    if display.arrows
        && let Some(previous) = path.iter().rev().find(|&&point| point != end)
    {
        let direction = (end - *previous).normalized();
        let back = end - direction * (7.0 * scale);
        let wing = vec2(-direction.y, direction.x) * (4.0 * scale);
        painter.add(Shape::convex_polygon(
            vec![end, back + wing, back - wing],
            stroke.color,
            Stroke::NONE,
        ));
    }
    if let Some(label) = label
        && let Some(segment) = path
            .windows(2)
            .max_by(|a, b| a[0].distance_sq(a[1]).total_cmp(&b[0].distance_sq(b[1])))
    {
        let anchor = segment[0].lerp(segment[1], 0.5);
        let galley = painter.layout_no_wrap(label, FontId::proportional(12.0 * scale), palette.ink);
        let label = Rect::from_center_size(anchor, galley.size()).expand2(vec2(4.0, 2.0) * scale);
        painter.rect(
            label,
            3,
            palette.panel,
            Stroke::new(1.0_f32, palette.line),
            StrokeKind::Inside,
        );
        painter.galley(anchor - galley.size() * 0.5, galley, palette.ink);
    }
    painter.set(line, Shape::line(path, stroke));
}

#[cfg(test)]
fn route_points(from: Rect, to: Rect, straight: bool, spacing: Option<Vec2>) -> Vec<Pos2> {
    use jacaplan_core::{NetworkRect, network_link_route};
    let card = |rect: Rect| NetworkRect {
        x: rect.min.x,
        y: rect.min.y,
        width: rect.width(),
        height: rect.height(),
    };
    network_link_route(
        card(from),
        card(to),
        straight,
        spacing.map(|gap| [gap.x, gap.y]),
    )
    .into_iter()
    .map(|[x, y]| pos2(x, y))
    .collect()
}

#[cfg(test)]
fn placed_link_route(from: Rect, to: Rect) -> Vec<Pos2> {
    route_points(from, to, false, None)
}

#[cfg(test)]
fn link_route(from: Rect, to: Rect, spacing: Vec2) -> Vec<Pos2> {
    route_points(from, to, false, Some(spacing))
}

#[cfg(test)]
mod tests {
    use super::{
        Arrangement, DEFAULT_SPACING, Layout, LinkDisplay, SummaryDisplay, card_id, link_route,
        paint_link, placed_link_route,
    };
    use crate::{
        App, configure,
        tests::{SAMPLE, click_label, frame, key},
        theme::Palette,
    };
    use eframe::egui::{Context, Event, Key, Modifiers, PointerButton, Pos2, Rect, Shape};
    use jacaplan_core::{Command, Dependency, Schedule, Session, TaskId, TaskProgressEdit};
    use jacaplan_formats::parse_native;

    fn test_layout(
        plan: &jacaplan_core::Plan,
        schedule: &Schedule,
        arrangement: Arrangement,
        compact: bool,
        spacing: eframe::egui::Vec2,
        summaries: &SummaryDisplay,
    ) -> Layout {
        Layout::new(
            plan,
            schedule,
            &jacaplan_core::NetworkLayout {
                arrangement,
                ids_only: compact,
                show_summaries: summaries.visible,
                group_summaries: summaries.grouped,
                collapsed_summaries: summaries.collapsed.clone(),
                column_spacing: spacing.x as u16,
                row_spacing: spacing.y as u16,
                ..Default::default()
            },
        )
    }

    #[test]
    fn control_wheel_zooms_the_gantt_timeline_and_network_canvas() {
        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        frame(&mut app, &ctx, vec![]);
        let zoom = |app: &mut App, pointer, delta| {
            frame(
                app,
                &ctx,
                vec![
                    Event::PointerMoved(pointer),
                    Event::MouseWheel {
                        unit: eframe::egui::MouseWheelUnit::Point,
                        delta: eframe::egui::vec2(0.0, delta),
                        modifiers: Modifiers::CTRL,
                    },
                ],
            );
        };
        let scale = app.scale;
        zoom(&mut app, Pos2::new(100.0, 260.0), 50.0);
        assert_eq!(app.scale, scale);
        zoom(&mut app, Pos2::new(1000.0, 260.0), 50.0);
        assert!(app.scale > scale);
        click_label(&mut app, &ctx, "Network");
        let scale = app.network.zoom;
        zoom(&mut app, Pos2::new(650.0, 270.0), 50.0);
        assert!(app.network.zoom > scale);
    }

    #[test]
    fn network_zoom_and_card_spacing_share_a_visible_slider_track() {
        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        click_label(&mut app, &ctx, "Network");

        let label_y = |output: &eframe::egui::FullOutput, label: &str| {
            output
                .shapes
                .iter()
                .find_map(|item| match &item.shape {
                    Shape::Text(text) if text.galley.job.text == label => {
                        Some(text.pos.y + text.galley.size().y / 2.0)
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("{label} is visible"))
        };
        let track_color = Palette::current(&ctx).line;
        let track = |output: &eframe::egui::FullOutput, label: &str| {
            let y = label_y(output, label);
            output.shapes.iter().find_map(|item| match &item.shape {
                Shape::Rect(shape) if shape.fill == track_color
                    && shape.rect.width() > 70.0 && shape.rect.height() <= 8.0
                    && (shape.rect.center().y - y).abs() < 1.5 => Some(shape.rect),
                _ => None,
            }).unwrap_or_else(|| {
                let rails: Vec<_> = output.shapes.iter().filter_map(|item| match &item.shape {
                    Shape::Rect(shape) if shape.rect.width() > 70.0 && shape.rect.height() <= 10.0 => {
                        Some((shape.rect, shape.fill))
                    }
                    _ => None,
                }).collect();
                panic!("{label} at y={y} should have a {track_color:?} track. Candidate rails: {rails:?}");
            })
        };
        let toolbar = frame(&mut app, &ctx, vec![]);
        let zoom = track(&toolbar, "Zoom");
        let card_layout_y = label_y(&toolbar, "Card layout");
        assert!((zoom.center().y - card_layout_y).abs() < 1.5);

        click_label(&mut app, &ctx, "Card layout");
        let popup = frame(&mut app, &ctx, vec![]);
        let columns = track(&popup, "Column spacing");
        let rows = track(&popup, "Row spacing");
        assert_eq!(zoom.size(), columns.size());
        assert_eq!(zoom.size(), rows.size());

        let original = app.network.spacing;
        let pos = columns.lerp_inside(eframe::egui::vec2(0.8, 0.5));
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(&mut app, &ctx, vec![Event::PointerMoved(pos), button(true)]);
        frame(&mut app, &ctx, vec![button(false)]);
        assert!(app.network.spacing.x > original.x);
        assert_eq!(app.network.spacing.y, original.y);
        frame(&mut app, &ctx, vec![button(true)]);
        frame(&mut app, &ctx, vec![button(false)]);
        assert_eq!(app.network.spacing, DEFAULT_SPACING);
        assert!(!app.dirty());
    }

    #[test]
    fn links_follow_dependency_order_and_clear_cards_in_skipped_columns() {
        let mut plan = parse_native(SAMPLE).unwrap();
        let mut release = plan.tasks.pop().unwrap();
        let setup = TaskId(2);
        release.predecessors.push(setup);
        let release_id = release.id;
        plan.tasks.insert(0, release);
        let schedule = Schedule::calculate(&plan).unwrap();
        let layout = test_layout(
            &plan,
            &schedule,
            Arrangement::Dependencies,
            false,
            DEFAULT_SPACING,
            &SummaryDisplay {
                visible: false,
                ..Default::default()
            },
        );
        let card = |id| layout.rect(plan.index(id).unwrap(), Pos2::ZERO, 1.0);
        let before = card(setup).unwrap();
        let through = card(TaskId(3)).unwrap();
        let after = card(release_id).unwrap();
        assert!(before.right() < through.left() && through.right() < after.left());
        assert!(card(TaskId(1)).is_none());
        let spaced = test_layout(
            &plan,
            &schedule,
            Arrangement::Dependencies,
            false,
            DEFAULT_SPACING * 2.0,
            &SummaryDisplay {
                visible: false,
                ..Default::default()
            },
        );
        let spaced_card = |id| {
            spaced
                .rect(plan.index(id).unwrap(), Pos2::ZERO, 1.0)
                .unwrap()
        };
        assert!(spaced_card(release_id).left() > after.left());
        let wider = link_route(spaced_card(setup), spaced_card(release_id), spaced.spacing);
        let intervening = spaced_card(TaskId(3));
        assert!(
            wider
                .windows(2)
                .all(|points| !Rect::from_two_pos(points[0], points[1]).intersects(intervening))
        );
        let path = link_route(before, after, layout.spacing);
        assert!(
            path.windows(2)
                .all(|points| { !Rect::from_two_pos(points[0], points[1]).intersects(through) })
        );
    }

    #[test]
    fn dated_layout_groups_scheduled_starts_and_routes_same_column_links() {
        let plan = parse_native(SAMPLE).unwrap();
        let mut schedule = Schedule::calculate(&plan).unwrap();
        let dates = [
            "2026-01-09",
            "2026-01-05",
            "2026-01-06",
            "2026-01-06",
            "2026-01-12",
        ];
        for (timing, date) in schedule
            .rows
            .iter_mut()
            .filter(|row| row.dependency_rank.is_some())
            .zip(dates)
        {
            timing.start.date = date.parse().unwrap();
        }
        let setup = plan.index(TaskId(2)).unwrap();
        let dependent = plan.index(TaskId(3)).unwrap();
        let day = test_layout(
            &plan,
            &schedule,
            Arrangement::StartDay,
            false,
            DEFAULT_SPACING,
            &SummaryDisplay {
                visible: false,
                ..Default::default()
            },
        );
        let week = test_layout(
            &plan,
            &schedule,
            Arrangement::StartWeek,
            false,
            DEFAULT_SPACING,
            &SummaryDisplay {
                visible: false,
                ..Default::default()
            },
        );
        let left = |layout: &Layout, index| layout.rect(index, Pos2::ZERO, 1.0).unwrap().left();
        assert!(left(&day, dependent) < left(&day, setup));
        assert_eq!(left(&week, dependent), left(&week, setup));
        assert!(week.dates.len() < day.dates.len());

        let from = week.rect(setup, Pos2::ZERO, 1.0).unwrap();
        let to = week.rect(dependent, Pos2::ZERO, 1.0).unwrap();
        let path = link_route(from, to, week.spacing);
        assert!(path[1].x > from.right());
        assert!(path[path.len() - 2].x < to.left());
        for segment in path.windows(2) {
            let bounds = Rect::from_two_pos(segment[0], segment[1]);
            assert!(!bounds.intersects(from.shrink(1.0)) && !bounds.intersects(to.shrink(1.0)));
        }
    }

    #[test]
    fn month_groups_tasks_across_day_and_week_boundaries() {
        let plan = parse_native(SAMPLE).unwrap();
        let mut schedule = Schedule::calculate(&plan).unwrap();
        let setup = plan.index(TaskId(2)).unwrap();
        let validate = plan.index(TaskId(3)).unwrap();
        let draft = plan.index(TaskId(5)).unwrap();
        schedule.rows[setup].start.date = "2026-01-04".parse().unwrap();
        schedule.rows[validate].start.date = "2026-01-30".parse().unwrap();
        schedule.rows[draft].start.date = "2026-02-01".parse().unwrap();

        let layout = test_layout(
            &plan,
            &schedule,
            Arrangement::StartMonth,
            false,
            DEFAULT_SPACING,
            &SummaryDisplay::default(),
        );
        let left = |index| layout.rect(index, Pos2::ZERO, 1.0).unwrap().left();
        assert_eq!(left(setup), left(validate));
        assert!(left(validate) < left(draft));
        assert!(
            layout
                .date_label(layout.dates[0], &plan.localisation)
                .contains("2026")
        );
    }

    #[test]
    fn critical_tasks_get_first_place_within_each_dependency_rank() {
        let mut plan = parse_native(SAMPLE).unwrap();
        plan.tasks.swap(1, 4);
        let schedule = Schedule::calculate(&plan).unwrap();
        let setup = plan.index(TaskId(2)).unwrap();
        let draft = plan.index(TaskId(5)).unwrap();
        let summary = SummaryDisplay {
            visible: false,
            ..Default::default()
        };
        let normal = test_layout(
            &plan,
            &schedule,
            Arrangement::Dependencies,
            false,
            DEFAULT_SPACING,
            &summary,
        );
        let critical = test_layout(
            &plan,
            &schedule,
            Arrangement::CriticalFirst,
            false,
            DEFAULT_SPACING,
            &summary,
        );
        assert!(normal.card(draft).unwrap().y < normal.card(setup).unwrap().y);
        assert!(critical.card(setup).unwrap().y < critical.card(draft).unwrap().y);
    }

    #[test]
    fn centered_layouts_balance_short_ranks_and_route_downward_links() {
        let plan = parse_native(SAMPLE).unwrap();
        let schedule = Schedule::calculate(&plan).unwrap();
        let setup = plan.index(TaskId(2)).unwrap();
        let release = plan.index(TaskId(7)).unwrap();
        let summary = SummaryDisplay {
            visible: false,
            ..Default::default()
        };
        let normal = test_layout(
            &plan,
            &schedule,
            Arrangement::Dependencies,
            false,
            DEFAULT_SPACING,
            &summary,
        );
        let across = test_layout(
            &plan,
            &schedule,
            Arrangement::CenteredAcross,
            false,
            DEFAULT_SPACING,
            &summary,
        );
        let down = test_layout(
            &plan,
            &schedule,
            Arrangement::CenteredDown,
            false,
            DEFAULT_SPACING,
            &summary,
        );
        assert!(across.card(release).unwrap().y > normal.card(release).unwrap().y);
        let source = down.card(setup).unwrap();
        let target = down.card(release).unwrap();
        assert!(source.bottom() < target.y);
        let path = down.automatic_link_route(setup, release, false);
        assert_eq!(path.first(), Some(&[source.center()[0], source.bottom()]));
        assert_eq!(path.last(), Some(&[target.center()[0], target.y]));
        let through = down
            .rect(plan.index(TaskId(3)).unwrap(), Pos2::ZERO, 1.0)
            .unwrap();
        assert!(path.windows(2).all(|segment| {
            let [x1, y1] = segment[0];
            let [x2, y2] = segment[1];
            !Rect::from_two_pos(Pos2::new(x1, y1), Pos2::new(x2, y2)).intersects(through)
        }));
    }

    #[test]
    fn best_fit_tracks_align_smaller_cards_and_keep_links_outside_neighbors() {
        use jacaplan_core::{NetworkAlignment, NetworkCardTemplate, NetworkLayout};

        let mut plan = parse_native(SAMPLE).unwrap();
        let index = |id| plan.index(TaskId(id)).unwrap();
        let (setup, validate, draft, review, release) =
            (index(2), index(3), index(5), index(6), index(7));
        plan.tasks[setup].name = "Setup".into();
        plan.tasks[draft].name = "Draft the field guide for the entire delivery team".into();
        plan.tasks[release].predecessors.push(TaskId(2));
        let schedule = Schedule::calculate(&plan).unwrap();
        let mut settings = NetworkLayout {
            show_summaries: false,
            ..Default::default()
        };
        settings
            .card_templates
            .templates
            .insert("Title only".into(), NetworkCardTemplate::default());
        for id in [2, 5, 6] {
            settings
                .card_templates
                .overrides
                .insert(TaskId(id), "Title only".into());
        }
        let fixed = Layout::new(&plan, &schedule, &settings);
        settings.grid.fit_columns = true;
        settings.grid.fit_rows = true;
        settings.grid.column_alignment = NetworkAlignment::End;
        settings.grid.row_alignment = NetworkAlignment::End;
        let fitted = Layout::new(&plan, &schedule, &settings);
        let small = fitted.card(setup).unwrap();
        let wide = fitted.card(draft).unwrap();
        let tall = fitted.card(validate).unwrap();
        assert!(small.width < wide.width && small.height < tall.height);
        assert_eq!(small.right(), wide.right());
        assert_eq!(small.bottom(), tall.bottom());
        assert!(fitted.size(1.0).y < fixed.size(1.0).y);

        let route = fitted.automatic_link_route(setup, release, false);
        let obstacle = |index| fitted.rect(index, Pos2::ZERO, 1.0).unwrap();
        for adjacent in route.windows(2) {
            let [a, b] = [adjacent[0], adjacent[1]].map(|[x, y]| Pos2::new(x, y));
            let segment = Rect::from_two_pos(a, b);
            for index in [validate, draft, review] {
                assert!(!segment.intersects(obstacle(index)));
            }
        }
    }

    #[test]
    fn network_link_options_control_the_diagram_without_editing_the_plan() {
        let ctx = Context::default();
        configure(&ctx);
        let mut app = App::new();
        let mut plan = parse_native(SAMPLE).unwrap();
        let dependency: Dependency = "2SS+3h".parse().unwrap();
        plan.task_rules
            .entry(TaskId(3))
            .or_default()
            .links
            .insert(dependency.predecessor, dependency.link);
        app.session = Session::new(plan).unwrap();
        assert!(app.command(Command::SetTaskProgress {
            id: TaskId(2),
            edit: TaskProgressEdit::Percent(Some(50)),
        }));
        let plan = app.session.plan().clone();
        click_label(&mut app, &ctx, "Network");
        let initial = frame(&mut app, &ctx, vec![]);
        let labels_link = |output: &eframe::egui::FullOutput| {
            output.shapes.iter().any(|item| {
                matches!(&item.shape, Shape::Text(text)
                if text.galley.job.text == "SS+3h")
            })
        };
        let progress_shown = |output: &eframe::egui::FullOutput| {
            output.shapes.iter().any(|item| matches!(&item.shape, Shape::LineSegment { points, stroke }
                if stroke.color == Palette::LIGHT.in_progress && points[0].x < points[1].x && points[0].y > points[1].y))
        };
        assert!(!labels_link(&initial));
        assert!(progress_shown(&initial));
        click_label(&mut app, &ctx, "Link display");
        click_label(&mut app, &ctx, "Dependency labels");
        assert!(labels_link(&frame(&mut app, &ctx, vec![])));
        click_label(&mut app, &ctx, "Straight lines");
        click_label(&mut app, &ctx, "Arrowheads");
        assert!(app.network.links.straight);
        assert!(!app.network.links.arrows);
        click_label(&mut app, &ctx, "Link display");
        click_label(&mut app, &ctx, "Card layout");
        click_label(&mut app, &ctx, "By start month");
        assert!(app.network.arrangement == Arrangement::StartMonth);
        let layout = app.network.layout.as_ref().unwrap();
        assert!(!layout.dates.is_empty());
        let normal_width = layout.card(plan.index(TaskId(2)).unwrap()).unwrap().width;
        click_label(&mut app, &ctx, "Task IDs only");
        let compact = frame(&mut app, &ctx, vec![]);
        assert!(
            app.network
                .layout
                .as_ref()
                .unwrap()
                .card(plan.index(TaskId(2)).unwrap())
                .unwrap()
                .width
                < normal_width
        );
        assert!(
            compact
                .shapes
                .iter()
                .any(|item| matches!(&item.shape, Shape::Text(text)
            if text.galley.job.text == "#2"))
        );
        assert!(
            !compact
                .shapes
                .iter()
                .any(|item| matches!(&item.shape, Shape::Text(text)
            if text.galley.job.text == plan.tasks[plan.index(TaskId(2)).unwrap()].name))
        );
        click_label(&mut app, &ctx, "Progress marks");
        assert!(!progress_shown(&frame(&mut app, &ctx, vec![])));
        assert_eq!(app.session.plan(), &plan);
    }

    #[test]
    fn straight_link_arrow_follows_the_line_on_a_diagonal() {
        use eframe::egui::{CentralPanel, Color32, RawInput, Stroke, pos2, vec2};
        let ctx = Context::default();
        let from = Rect::from_min_size(pos2(20.0, 20.0), vec2(60.0, 20.0));
        let to = from.translate(vec2(160.0, 75.0));
        let dependency: Dependency = "2FF-50%".parse().unwrap();
        let draw = |arrows| {
            ctx.run(RawInput::default(), |ctx| {
                CentralPanel::default().show(ctx, |ui| {
                    paint_link(
                        ui.painter(),
                        super::route_points(from, to, true, Some(DEFAULT_SPACING)),
                        Stroke::new(1.0_f32, Color32::RED),
                        1.0,
                        Some(dependency.link.to_string()),
                        LinkDisplay {
                            straight: true,
                            arrows,
                            labels: true,
                            ..LinkDisplay::default()
                        },
                        &Palette::LIGHT,
                    );
                });
            })
        };
        let with_arrow = draw(true);
        let paths: Vec<_> = with_arrow
            .shapes
            .iter()
            .filter_map(|item| match &item.shape {
                Shape::Path(path) => Some(path),
                _ => None,
            })
            .collect();
        let line = paths.iter().find(|path| !path.closed).unwrap();
        assert_eq!(line.points.len(), 2);
        assert_eq!(line.points[0].y, from.bottom());
        assert_eq!(line.points[1].y, to.top());
        assert!(
            (line.points[1] - line.points[0])
                .normalized()
                .dot((to.center() - from.center()).normalized())
                > 0.999
        );
        let arrow = paths.iter().find(|path| path.closed).unwrap();
        let base = arrow.points[1].lerp(arrow.points[2], 0.5);
        assert_eq!(arrow.points[0], line.points[1]);
        let direction = (line.points[1] - line.points[0]).normalized();
        assert!((arrow.points[0] - base).normalized().dot(direction) > 0.999);
        assert!(
            !draw(false)
                .shapes
                .iter()
                .any(|item| matches!(&item.shape, Shape::Path(path) if path.closed))
        );
    }

    #[test]
    fn manually_moving_cards_keeps_task_data_and_supports_cancel_and_reset() {
        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        let plan = app.session.plan().clone();
        let task = TaskId(2);
        app.select(task, false);
        click_label(&mut app, &ctx, "Network");
        assert!(!app.network.placement.enabled);

        let card_position = |app: &mut App| {
            let name = &plan.tasks[plan.index(task).unwrap()].name;
            frame(app, &ctx, vec![])
                .shapes
                .iter()
                .find_map(|item| match &item.shape {
                    Shape::Text(text) if &text.galley.job.text == name => Some(text.pos),
                    _ => None,
                })
                .unwrap()
        };
        let start = card_position(&mut app);
        let press = |app: &mut App, pos, pressed| {
            frame(
                app,
                &ctx,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        };
        let moved = start + eframe::egui::vec2(43.0, 48.0);
        press(&mut app, start, true);
        frame(&mut app, &ctx, vec![Event::PointerMoved(moved)]);
        press(&mut app, moved, false);
        let placed = card_position(&mut app);
        assert!(placed.x > start.x + 30.0 && placed.y > start.y + 30.0);
        assert!(ctx.memory(|memory| memory.has_focus(card_id(task))));
        frame(
            &mut app,
            &ctx,
            vec![key(Key::ArrowRight, Modifiers::COMMAND)],
        );
        let nudged = card_position(&mut app);
        assert!(nudged.x > placed.x);
        assert!((nudged.y - placed.y).abs() < 1.0);

        let cancelled = nudged + eframe::egui::vec2(55.0, 55.0);
        press(&mut app, nudged, true);
        frame(&mut app, &ctx, vec![Event::PointerMoved(cancelled)]);
        frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
        press(&mut app, cancelled, false);
        assert!(card_position(&mut app).distance(nudged) < 1.0);
        assert_eq!(app.selected, None);

        press(&mut app, nudged, true);
        press(&mut app, nudged, false);
        click_label(&mut app, &ctx, "Card layout");
        click_label(&mut app, &ctx, "Reset card position");
        click_label(&mut app, &ctx, "Card layout");
        assert!(card_position(&mut app).distance(start) < 1.0);
        assert_eq!(app.session.plan(), &plan);
    }

    #[test]
    fn a_saved_network_layout_survives_reopening_undo_and_xml_round_trip() {
        use jacaplan_formats::{mspdi, open_native, save_native};

        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        let schedule = app.session.schedule().clone();
        let id = TaskId(2);
        app.select(id, false);
        click_label(&mut app, &ctx, "Network");
        click_label(&mut app, &ctx, "Card layout");
        click_label(&mut app, &ctx, "By start week");
        click_label(&mut app, &ctx, "Card sizing and alignment");
        click_label(&mut app, &ctx, "Fit each column to its cards");
        click_label(&mut app, &ctx, "Fit each row to its cards");
        click_label(&mut app, &ctx, "Card sizing and alignment");
        click_label(&mut app, &ctx, "Move cards manually");
        click_label(&mut app, &ctx, "Card layout");
        app.network.focus_selection();
        frame(&mut app, &ctx, vec![]);
        frame(
            &mut app,
            &ctx,
            vec![key(Key::ArrowRight, Modifiers::COMMAND)],
        );
        click_label(&mut app, &ctx, "Card layout");
        click_label(&mut app, &ctx, "Save layout to project");

        let saved = app.session.plan().network_layout.clone();
        assert!(saved.positions.contains_key(&id));
        assert_eq!(saved.arrangement, Arrangement::StartWeek);
        assert!(saved.manual);
        assert!(saved.grid.fit_columns && saved.grid.fit_rows);
        assert_eq!(app.session.schedule(), &schedule);
        assert!(app.command(Command::Undo));
        frame(&mut app, &ctx, vec![]);
        assert!(app.network.current_layout(app.session.plan()).is_default());
        assert!(app.command(Command::Redo));
        frame(&mut app, &ctx, vec![]);
        assert_eq!(app.network.current_layout(app.session.plan()), saved);

        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("positioned.jplan");
        save_native(&file, app.session.plan()).unwrap();
        let reopened = open_native(&file).unwrap();
        assert_eq!(reopened.network_layout, saved);
        let xml = mspdi::export(&reopened).unwrap();
        let imported = mspdi::parse(&xml).unwrap();
        assert_eq!(imported.network_layout, saved);
        app.load(reopened, None);
        frame(&mut app, &ctx, vec![]);
        assert_eq!(app.network.current_layout(app.session.plan()), saved);
        assert!(app.command(Command::Remove(id)));
        assert!(
            !app.session
                .plan()
                .network_layout
                .positions
                .contains_key(&id)
        );
        assert!(app.command(Command::Undo));
        assert_eq!(app.session.plan().network_layout, saved);
    }

    #[test]
    fn grouped_summaries_keep_separate_outline_bands_and_project_collapsed_links() {
        let mut plan = parse_native(SAMPLE).unwrap();
        let release_task = plan.index(TaskId(7)).unwrap();
        plan.tasks[release_task].predecessors.push(TaskId(2));
        let schedule = Schedule::calculate(&plan).unwrap();
        let index = |id| plan.index(TaskId(id)).unwrap();
        let branch = index(1);
        let other = index(4);
        let release = index(7);
        let mut display = SummaryDisplay {
            grouped: true,
            ..Default::default()
        };
        let expanded = test_layout(
            &plan,
            &schedule,
            Arrangement::Dependencies,
            false,
            DEFAULT_SPACING,
            &display,
        );
        let row = |index: usize| expanded.cells[index].unwrap().row;
        assert!(row(branch).max(row(index(2))).max(row(index(3))) < row(other));
        assert!(
            expanded.incoming[release]
                .iter()
                .any(|link| link.source == index(3))
        );

        display.collapsed.insert(TaskId(1));
        let collapsed = test_layout(
            &plan,
            &schedule,
            Arrangement::Dependencies,
            false,
            DEFAULT_SPACING,
            &display,
        );
        assert!(collapsed.cells[branch].is_some());
        assert!(collapsed.cells[index(2)].is_none() && collapsed.cells[index(3)].is_none());
        assert_eq!(collapsed.representative[index(3)], Some(branch));
        assert!(collapsed.incoming[branch].is_empty());
        assert!(
            collapsed.incoming[release]
                .iter()
                .any(|link| link.source == branch)
        );
        assert!(
            collapsed.incoming[release]
                .iter()
                .any(|link| link.source == index(6))
        );
        let critical = [2, 3].into_iter().any(|task| {
            schedule.rows[release].critical_link_from(TaskId(task), &schedule.rows[index(task)])
        });
        let projected = collapsed.incoming[release]
            .iter()
            .find(|link| link.source == branch)
            .unwrap();
        assert_eq!(projected.critical, critical);
        assert_eq!(projected.label(), "FS ×2");
    }

    #[test]
    fn keyboard_can_collapse_restore_and_save_a_summary_group() {
        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        let summary = TaskId(1);
        app.select(summary, false);
        click_label(&mut app, &ctx, "Network");
        let child_visible = |output: &eframe::egui::FullOutput| {
            output.shapes.iter().any(|item| {
                matches!(&item.shape, Shape::Text(text)
                if text.galley.job.text == "Task A · Bench setup")
            })
        };
        let text_visible = |output: &eframe::egui::FullOutput, label: &str| {
            output.shapes.iter().any(|item| {
                matches!(&item.shape, Shape::Text(text)
                if text.galley.job.text == label)
            })
        };
        let expanded = frame(&mut app, &ctx, vec![]);
        assert!(child_visible(&expanded));
        assert!(text_visible(&expanded, "-"));
        let summary_fill = super::style::color(
            super::style::rgb(Palette::LIGHT.panel)
                .blend(super::style::rgb(Palette::LIGHT.accent), 0.09),
        );
        assert!(
            expanded
                .shapes
                .iter()
                .any(|item| matches!(&item.shape, Shape::Rect(rect)
            if rect.fill == summary_fill))
        );
        frame(&mut app, &ctx, vec![key(Key::ArrowLeft, Modifiers::ALT)]);
        let collapsed = frame(&mut app, &ctx, vec![]);
        assert!(!child_visible(&collapsed));
        assert!(text_visible(&collapsed, "+"));
        assert_eq!(app.selected, Some(summary));
        assert!(ctx.memory(|memory| memory.has_focus(card_id(summary))));

        click_label(&mut app, &ctx, "Card layout");
        click_label(&mut app, &ctx, "Save layout to project");
        assert!(
            app.session
                .plan()
                .network_layout
                .collapsed_summaries
                .contains(&summary)
        );
        app.network.focus_selection();
        frame(&mut app, &ctx, vec![]);
        frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::ALT)]);
        assert!(child_visible(&frame(&mut app, &ctx, vec![])));
    }

    #[test]
    fn network_project_summary_uses_schedule_totals_and_keeps_manual_positions() {
        use jacaplan_formats::{mspdi, reports};

        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        let id = TaskId(2);
        let mut layout = app.session.plan().network_layout.clone();
        layout.manual = true;
        layout
            .positions
            .insert(id, jacaplan_core::NetworkPosition { x: 105, y: 115 });
        assert!(app.command(Command::SetNetworkLayout(layout.clone())));
        click_label(&mut app, &ctx, "Network");
        let index = app.session.plan().index(id).unwrap();
        let before = app
            .network
            .layout
            .as_ref()
            .unwrap()
            .positioned_card(index, id, &layout);
        click_label(&mut app, &ctx, "Card layout");
        click_label(&mut app, &ctx, "Project summary");
        let diagram = app.network.layout.as_ref().unwrap();
        let summary = diagram.project_summary.as_ref().unwrap();
        assert_eq!(
            summary.percent_complete,
            app.session.schedule().project_percent_complete.unwrap()
        );
        assert!(summary.card.bottom() < before.unwrap().y);
        assert_eq!(diagram.positioned_card(index, id, &layout), before);
        let detail = summary.detail.clone();
        let output = frame(&mut app, &ctx, vec![]);
        assert!(
            output
                .shapes
                .iter()
                .any(|shape| matches!(&shape.shape, Shape::Text(text)
            if text.galley.job.text == detail))
        );
        click_label(&mut app, &ctx, "Save layout to project");
        let plan = app.session.plan();
        assert!(plan.network_layout.show_project_summary);
        assert_eq!(plan.network_layout.positions, layout.positions);
        assert!(
            mspdi::parse(&mspdi::export(plan).unwrap())
                .unwrap()
                .network_layout
                .show_project_summary
        );

        let mut empty = jacaplan_core::Plan::new("Empty project", plan.start);
        let schedule = Schedule::calculate(&empty).unwrap();
        let absent = reports::network_pdf(
            &empty,
            &schedule,
            &empty.network_layout,
            reports::NetworkPdf::default(),
        )
        .unwrap();
        empty.network_layout.show_project_summary = true;
        for single_sheet in [false, true] {
            let pdf = reports::network_print_document(
                &empty,
                &schedule,
                &empty.network_layout,
                reports::NetworkPdf {
                    single_sheet,
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(pdf.pages, 1);
            assert!(pdf.bytes.len() > absent.len());
        }
    }

    #[test]
    fn network_highlights_keep_other_tasks_and_links_visible_and_export_the_highlight_style() {
        use jacaplan_core::{NetworkCardKind, NetworkCardShape, NetworkCardTemplate, Rgb};
        use jacaplan_formats::{mspdi, reports};

        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        let mut saved = app.session.plan().network_layout.clone();
        saved.card_templates.templates.insert(
            "Highlight style".into(),
            NetworkCardTemplate {
                border_shape: Some(NetworkCardShape::PointedEnds),
                fill: Some(Rgb([51, 102, 153])),
                ..Default::default()
            },
        );
        saved
            .card_templates
            .assignments
            .insert(NetworkCardKind::Highlighted, "Highlight style".into());
        assert!(app.command(Command::SetNetworkLayout(saved)));
        click_label(&mut app, &ctx, "Network");
        let ordinary = app.session.plan().index(TaskId(2)).unwrap();
        let milestone = app.session.plan().index(TaskId(7)).unwrap();
        let count_links = |app: &App| {
            app.network
                .layout
                .as_ref()
                .unwrap()
                .incoming
                .iter()
                .map(Vec::len)
                .sum::<usize>()
        };
        let links = count_links(&app);
        click_label(&mut app, &ctx, "Card layout");
        click_label(&mut app, &ctx, "Highlight tasks");
        click_label(&mut app, &ctx, "Milestones");
        let diagram = app.network.layout.as_ref().unwrap();
        assert!(diagram.is_highlighted(milestone));
        assert!(!diagram.is_highlighted(ordinary));
        assert!(diagram.card(ordinary).is_some());
        assert_eq!(diagram.card_shape(milestone), NetworkCardShape::PointedEnds);
        assert_eq!(count_links(&app), links);
        let output = frame(&mut app, &ctx, vec![]);
        assert!(output.shapes.iter().any(
            |item| matches!(&item.shape, Shape::LineSegment { stroke, .. }
            if stroke.color == Palette::LIGHT.warning_text)
        ));

        let plan = app.session.plan();
        let layout = app.network.current_layout(plan);
        let pdf = reports::network_pdf(
            plan,
            app.session.schedule(),
            &layout,
            reports::NetworkPdf {
                single_sheet: true,
                ..Default::default()
            },
        )
        .unwrap();
        let color = b"0.2 0.4 0.6 rg";
        assert!(pdf.windows(color.len()).any(|value| value == color));
        assert!(app.command(Command::SetNetworkLayout(layout.clone())));
        let xml = mspdi::export(app.session.plan()).unwrap();
        assert_eq!(mspdi::parse(&xml).unwrap().network_layout, layout);

        frame(&mut app, &ctx, vec![]);
        app.network.highlight.search = "bench setup".into();
        app.network.invalidate();
        frame(&mut app, &ctx, vec![]);
        let diagram = app.network.layout.as_ref().unwrap();
        assert!(!diagram.is_highlighted(milestone));
        assert!(!diagram.is_highlighted(ordinary));
        assert_eq!(count_links(&app), links);
    }

    #[test]
    fn network_grouping_creates_labelled_bands_without_losing_dependencies() {
        use jacaplan_core::{Category, NetworkGrouping};
        use jacaplan_formats::{mspdi, reports};

        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        let (predecessor, successor) = (TaskId(2), TaskId(3));
        assert!(app.command(Command::SetTaskProgress {
            id: predecessor,
            edit: TaskProgressEdit::Percent(Some(100))
        }));
        click_label(&mut app, &ctx, "Network");
        click_label(&mut app, &ctx, "Card layout");
        click_label(&mut app, &ctx, "Group by");
        click_label(&mut app, &ctx, "Task status");
        let plan = app.session.plan();
        let (source, target) = (
            plan.index(predecessor).unwrap(),
            plan.index(successor).unwrap(),
        );
        let diagram = app.network.layout.as_ref().unwrap();
        let completed = diagram
            .bands
            .iter()
            .find(|band| band.label == "Completed")
            .unwrap();
        let pending = diagram
            .bands
            .iter()
            .find(|band| band.label == "Not started")
            .unwrap();
        assert!(pending.header.bottom() <= diagram.card(target).unwrap().y);
        assert!(diagram.card(target).unwrap().bottom() <= completed.header.y);
        assert!(completed.header.bottom() <= diagram.card(source).unwrap().y);
        assert!(
            diagram.incoming[target]
                .iter()
                .any(|link| link.source == source)
        );
        let layout = app.network.current_layout(plan);
        let document = reports::network_print_document(
            plan,
            app.session.schedule(),
            &layout,
            reports::NetworkPdf {
                single_sheet: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(document.pages, 1);
        let output = frame(&mut app, &ctx, vec![]);
        assert!(output.shapes.iter().any(
            |item| matches!(&item.shape, Shape::Text(text) if text.galley.job.text == "Completed")
        ));
        assert!(app.command(Command::SetNetworkLayout(layout.clone())));
        assert_eq!(
            mspdi::parse(&mspdi::export(app.session.plan()).unwrap())
                .unwrap()
                .network_layout,
            layout
        );

        assert!(app.command(Command::SaveCategories(vec![Category::new("Review queue")])));
        let category = app.session.plan().categories.list[0].id;
        assert!(app.command(Command::SetTaskCategories {
            tasks: vec![successor],
            categories: [category].into()
        }));
        let mut layout = layout;
        layout.arrangement = Arrangement::CenteredDown;
        layout.grouping = NetworkGrouping::Category;
        let diagram = Layout::new(app.session.plan(), app.session.schedule(), &layout);
        assert_eq!(diagram.bands[0].label, "Review queue");
        assert!(diagram.bands[0].header.right() <= diagram.card(target).unwrap().x);
        assert!(
            diagram.incoming[target]
                .iter()
                .any(|link| link.source == source)
        );
        layout.manual = true;
        let diagram = Layout::new(app.session.plan(), app.session.schedule(), &layout);
        assert!(diagram.bands.is_empty());
    }

    #[test]
    fn network_task_path_starts_at_the_selected_card_and_exports_the_same_links() {
        use jacaplan_core::NetworkPathRole;
        use jacaplan_formats::{mspdi, reports};

        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        let (upstream, chosen, downstream) = (TaskId(2), TaskId(3), TaskId(7));
        app.select(chosen, false);
        click_label(&mut app, &ctx, "Network");
        click_label(&mut app, &ctx, "Link display");
        click_label(&mut app, &ctx, "Task path");
        click_label(&mut app, &ctx, "Driving predecessors");
        click_label(&mut app, &ctx, "Successors");
        let plan = app.session.plan();
        let index = |id| plan.index(id).unwrap();
        let diagram = app.network.layout.as_ref().unwrap();
        let path = diagram.task_path(plan, app.session.schedule(), chosen, app.network.task_path);
        assert_eq!(
            path.links[&(index(upstream), index(chosen))],
            NetworkPathRole::DrivingPredecessor
        );
        assert_eq!(
            path.links[&(index(chosen), index(downstream))],
            NetworkPathRole::Successor
        );
        assert!(!path.cards.contains_key(&index(chosen)));
        assert!(!path.cards.contains_key(&index(TaskId(5))));
        let layout = app.network.current_layout(plan);
        let pdf = reports::network_pdf(
            plan,
            app.session.schedule(),
            &layout,
            reports::NetworkPdf {
                path_task: Some(chosen),
                single_sheet: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            pdf.windows(b"0.34 0.19 0.58 RG".len())
                .any(|segment| segment == b"0.34 0.19 0.58 RG")
        );
        assert!(
            pdf.windows(b"0.61 0.37 0.09 RG".len())
                .any(|segment| segment == b"0.61 0.37 0.09 RG")
        );
        let output = frame(&mut app, &ctx, vec![]);
        for color in [Palette::LIGHT.path_driving, Palette::LIGHT.path_successor] {
            assert!(output.shapes.iter().any(
                |item| matches!(&item.shape, Shape::LineSegment { stroke, .. }
                if stroke.color == color)
            ));
        }
        assert!(app.command(Command::SetNetworkLayout(layout.clone())));
        assert_eq!(
            mspdi::parse(&mspdi::export(app.session.plan()).unwrap())
                .unwrap()
                .network_layout,
            layout
        );
    }

    #[test]
    fn network_show_only_matches_preserves_visible_dependencies_and_collapsed_branches() {
        use jacaplan_core::{NetworkCardTemplate, Rgb};
        use jacaplan_formats::reports;

        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        let mut saved = app.session.plan().network_layout.clone();
        saved.card_templates.templates.insert(
            "Task style".into(),
            NetworkCardTemplate {
                fill: Some(Rgb([51, 102, 153])),
                ..Default::default()
            },
        );
        let (predecessor, successor, other) = (TaskId(2), TaskId(3), TaskId(5));
        saved
            .card_templates
            .overrides
            .insert(other, "Task style".into());
        assert!(app.command(Command::SetNetworkLayout(saved)));
        click_label(&mut app, &ctx, "Network");
        let plan = app.session.plan().clone();
        let index = |task| plan.index(task).unwrap();
        let contains_other_color = |app: &App| {
            let layout = app.network.current_layout(&plan);
            let pdf = reports::network_pdf(
                &plan,
                app.session.schedule(),
                &layout,
                reports::NetworkPdf {
                    single_sheet: true,
                    ..Default::default()
                },
            )
            .unwrap();
            let color = b"0.2 0.4 0.6 rg";
            pdf.windows(color.len()).any(|value| value == color)
        };
        assert!(contains_other_color(&app));
        click_label(&mut app, &ctx, "Card layout");
        click_label(&mut app, &ctx, "Highlight tasks");
        click_label(&mut app, &ctx, "Critical tasks");
        click_label(&mut app, &ctx, "Show only matches");
        let diagram = app.network.layout.as_ref().unwrap();
        assert!(diagram.card(index(predecessor)).is_some());
        assert!(diagram.card(index(other)).is_none());
        assert!(
            diagram.incoming[index(successor)]
                .iter()
                .any(|link| link.source == index(predecessor))
        );
        assert!(
            diagram
                .incoming
                .iter()
                .flatten()
                .all(|link| link.source != index(other))
        );
        assert!(!contains_other_color(&app));
        assert_eq!(app.session.plan(), &plan);

        app.network.summaries.collapsed.insert(TaskId(1));
        app.network.highlight.filter = jacaplan_core::NetworkHighlightFilter::All;
        app.network.highlight.search = "bench setup".into();
        app.network.invalidate();
        frame(&mut app, &ctx, vec![]);
        let diagram = app.network.layout.as_ref().unwrap();
        assert_eq!(diagram.indices.len(), 1);
        assert_eq!(
            diagram.representative[index(predecessor)],
            Some(index(TaskId(1)))
        );

        app.network.highlight.search = "No matching task".into();
        app.network.invalidate();
        let output = frame(&mut app, &ctx, vec![]);
        assert!(
            output
                .shapes
                .iter()
                .any(|item| matches!(&item.shape, Shape::Text(text)
            if text.galley.job.text == "No tasks match the Network filter."))
        );
        assert!(app.selected.is_none());
    }

    #[test]
    fn project_summary_template_controls_screen_fields_and_pdf_card_style() {
        use jacaplan_core::{
            NetworkCardField, NetworkCardKind, NetworkCardShape, NetworkCardTemplate, Rgb,
        };
        use jacaplan_formats::{mspdi, reports};

        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        let mut layout = app.session.plan().network_layout.clone();
        layout.show_project_summary = true;
        let templates = &mut layout.card_templates;
        let name = "Executive summary";
        templates
            .assignments
            .insert(NetworkCardKind::ProjectSummary, name.into());
        templates.templates.insert(
            name.into(),
            NetworkCardTemplate {
                fields: vec![
                    NetworkCardField::Id,
                    NetworkCardField::Progress,
                    NetworkCardField::Start,
                    NetworkCardField::Finish,
                ],
                columns: 4,
                border_shape: Some(NetworkCardShape::PointedEnds),
                fill: Some(Rgb([51, 102, 153])),
                ..Default::default()
            },
        );
        assert!(app.command(Command::SetNetworkLayout(layout)));
        click_label(&mut app, &ctx, "Network");
        let summary = app
            .network
            .layout
            .as_ref()
            .unwrap()
            .project_summary
            .as_ref()
            .unwrap();
        assert_eq!(summary.shape(), NetworkCardShape::PointedEnds);
        let progress = format!(
            "Progress {}%",
            app.session.schedule().project_percent_complete.unwrap()
        );
        assert_eq!(summary.fields[0], "ID #0");
        assert_eq!(summary.fields[1], progress);
        let output = frame(&mut app, &ctx, vec![]);
        assert!(
            output
                .shapes
                .iter()
                .any(|shape| matches!(&shape.shape, Shape::Text(text)
            if text.galley.job.text == progress))
        );
        let plan = app.session.plan();
        let exported = mspdi::export(plan).unwrap();
        assert_eq!(
            mspdi::parse(&exported).unwrap().network_layout,
            plan.network_layout
        );
        let pdf = reports::network_pdf(
            plan,
            app.session.schedule(),
            &plan.network_layout,
            reports::NetworkPdf {
                single_sheet: true,
                ..Default::default()
            },
        )
        .unwrap();
        let color = b"0.2 0.4 0.6 rg";
        assert!(pdf.windows(color.len()).any(|window| window == color));
    }

    #[test]
    fn network_canvas_placement_and_task_creation_share_an_undo_step() {
        use jacaplan_core::NetworkLayout;
        let ctx = Context::default();
        configure(&ctx);
        let mut app = App::new();
        assert!(app.command(Command::SetNetworkLayout(NetworkLayout {
            manual: true,
            ..NetworkLayout::default()
        })));
        let original = app.session.plan().clone();
        click_label(&mut app, &ctx, "Network");
        app.network.arrangement = Arrangement::StartMonth;
        app.network.invalidate();
        let location = eframe::egui::pos2(950.0, 400.0);
        let press = |pressed| Event::PointerButton {
            pos: location,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(&mut app, &ctx, vec![Event::PointerMoved(location)]);
        for _ in 0..2 {
            frame(&mut app, &ctx, vec![press(true)]);
            frame(&mut app, &ctx, vec![press(false)]);
        }
        assert!(app.task_draft.is_some());
        assert_eq!(app.session.plan(), &original);
        frame(&mut app, &ctx, vec![]);
        frame(&mut app, &ctx, vec![Event::Text("Spare kit check".into())]);
        frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
        assert!(app.task_draft.is_none());
        frame(&mut app, &ctx, vec![]);
        let created = app.session.plan();
        let id = app.selected.unwrap();
        let task = &created.tasks[created.index(id).unwrap()];
        assert_eq!(task.name, "Spare kit check");
        let point = created.network_layout.positions[&id];
        assert!(point.x > 850 && point.y > 200);
        assert_eq!(
            created.network_layout.arrangement,
            original.network_layout.arrangement
        );
        assert_eq!(app.network.arrangement, Arrangement::StartMonth);
        assert_eq!(app.network.current_layout(created).positions[&id], point);
        assert!(app.command(Command::Undo));
        assert_eq!(app.session.plan(), &original);
        assert!(app.command(Command::Redo));
        assert_eq!(app.session.plan().network_layout.positions[&id], point);
    }

    #[test]
    fn network_empty_canvas_can_create_a_milestone_in_automatic_layout() {
        let ctx = Context::default();
        configure(&ctx);
        let mut app = App::new();
        let start = app.session.plan().start;
        app.load(jacaplan_core::Plan::new("Empty diagram", start), None);
        click_label(&mut app, &ctx, "Network");
        let location = eframe::egui::pos2(920.0, 380.0);
        let press = |pressed| Event::PointerButton {
            pos: location,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(
            &mut app,
            &ctx,
            vec![Event::PointerMoved(location), press(true)],
        );
        frame(&mut app, &ctx, vec![press(false)]);
        click_label(&mut app, &ctx, "Add milestone…");
        frame(&mut app, &ctx, vec![Event::Text("Release sign-off".into())]);
        frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
        let plan = app.session.plan();
        assert_eq!(plan.tasks.len(), 1);
        assert_eq!(plan.tasks[0].name, "Release sign-off");
        assert!(plan.tasks[0].duration.is_zero());
        assert!(plan.network_layout.positions.is_empty());
    }

    #[test]
    fn network_drag_creates_a_schedule_dependency_and_undo_reverts_it() {
        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        let (predecessor, successor) = (TaskId(2), TaskId(5));
        let plan = app.session.plan().clone();
        click_label(&mut app, &ctx, "Network");
        frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
        let initial = frame(&mut app, &ctx, vec![]);
        assert_eq!(app.selected, None);
        let task_position = |id| {
            let name = &plan.tasks[plan.index(id).unwrap()].name;
            initial
                .shapes
                .iter()
                .find_map(|item| match &item.shape {
                    Shape::Text(text) if &text.galley.job.text == name => {
                        Some(text.pos + eframe::egui::vec2(8.0, 8.0))
                    }
                    _ => None,
                })
                .unwrap()
        };
        let from = task_position(predecessor);
        let to = task_position(successor);
        let click = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(
            &mut app,
            &ctx,
            vec![Event::PointerMoved(from), click(from, true)],
        );
        let cursor = from.lerp(to, 0.5);
        let preview = frame(&mut app, &ctx, vec![Event::PointerMoved(cursor)]);
        assert!(preview.shapes.iter().any(|item| matches!(&item.shape,
            Shape::LineSegment { points, .. } if points[1] == cursor)));
        assert_eq!(app.selected, None);
        frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
        frame(
            &mut app,
            &ctx,
            vec![Event::PointerMoved(to), click(to, false)],
        );
        assert_eq!(app.session.plan(), &plan);

        frame(
            &mut app,
            &ctx,
            vec![Event::PointerMoved(from), click(from, true)],
        );
        frame(&mut app, &ctx, vec![Event::PointerMoved(cursor)]);
        frame(
            &mut app,
            &ctx,
            vec![Event::PointerMoved(to), click(to, false)],
        );
        let edited = app.session.plan();
        let task = &edited.tasks[edited.index(successor).unwrap()];
        assert!(task.predecessors.contains(&predecessor));
        assert_eq!(
            edited.link(successor, predecessor),
            jacaplan_core::Link::default()
        );
        assert!(app.command(Command::Undo));
        assert_eq!(app.session.plan(), &plan);
    }

    #[test]
    fn network_keyboard_moves_and_resets_only_selected_cards() {
        use jacaplan_core::{NetworkLayout, NetworkPosition};

        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        let source = TaskId(2);
        let target = TaskId(3);
        let other = TaskId(5);
        let saved = NetworkPosition { x: 90, y: 435 };
        assert!(app.command(Command::SetNetworkLayout(NetworkLayout {
            show_summaries: false,
            manual: true,
            positions: [(other, saved)].into(),
            ..Default::default()
        })));
        app.select(source, false);
        click_label(&mut app, &ctx, "Network");
        let base = |app: &App, task| {
            let index = app.session.plan().index(task).unwrap();
            let card = app.network.layout.as_ref().unwrap().card(index).unwrap();
            eframe::egui::pos2(card.x, card.y)
        };
        let initial = (base(&app, source), base(&app, target));
        frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::SHIFT)]);
        frame(&mut app, &ctx, vec![]);
        assert!(ctx.memory(|memory| memory.has_focus(card_id(target))));
        assert_eq!(
            app.network.selection.as_ref().unwrap(),
            &[source, target].into()
        );
        assert_eq!(
            app.network.current_layout(app.session.plan()).positions,
            [(other, saved)].into()
        );
        frame(&mut app, &ctx, vec![key(Key::Space, Modifiers::COMMAND)]);
        assert_eq!(app.network.selection.as_ref().unwrap(), &[source].into());
        frame(&mut app, &ctx, vec![key(Key::Space, Modifiers::COMMAND)]);
        assert_eq!(
            app.network.selection.as_ref().unwrap(),
            &[source, target].into()
        );
        frame(
            &mut app,
            &ctx,
            vec![key(Key::ArrowRight, Modifiers::COMMAND)],
        );
        let moved = app.network.current_layout(app.session.plan()).positions;
        let delta = |id, start: Pos2| {
            let moved = moved[&id];
            eframe::egui::pos2(moved.x as f32, moved.y as f32) - start
        };
        assert!(delta(source, initial.0).x > 0.0);
        assert_eq!(delta(source, initial.0), delta(target, initial.1));
        assert_eq!(moved[&other], saved);

        click_label(&mut app, &ctx, "Card layout");
        click_label(&mut app, &ctx, "Reset selected card positions");
        let reset = app.network.current_layout(app.session.plan()).positions;
        assert_eq!(reset, [(other, saved)].into());
    }

    #[test]
    fn network_keyboard_pages_and_jumps_to_the_visual_edges() {
        use jacaplan_core::{NetworkLayout, NetworkPosition};

        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        let (top_left, far_right, bottom) = (TaskId(2), TaskId(3), TaskId(5));
        assert!(
            app.command(Command::SetNetworkLayout(NetworkLayout {
                positions: [
                    (top_left, NetworkPosition { x: 25, y: 25 }),
                    (far_right, NetworkPosition { x: 1500, y: 25 }),
                    (bottom, NetworkPosition { x: 100, y: 950 }),
                ]
                .into(),
                show_summaries: false,
                manual: true,
                ..Default::default()
            }))
        );
        app.select(top_left, false);
        click_label(&mut app, &ctx, "Network");
        let plan = app.session.plan().clone();
        let visible = |app: &mut App, id| {
            let name = &plan.tasks[plan.index(id).unwrap()].name;
            frame(app, &ctx, vec![])
                .shapes
                .iter()
                .any(|item| match &item.shape {
                    Shape::Text(text) => {
                        &text.galley.job.text == name && item.clip_rect.contains(text.pos)
                    }
                    _ => false,
                })
        };
        let press = |app: &mut App, button, modifiers| {
            frame(app, &ctx, vec![key(button, modifiers)]);
            for _ in 0..30 {
                frame(app, &ctx, vec![]);
            }
        };
        assert!(!visible(&mut app, far_right));
        assert!(!visible(&mut app, bottom));
        press(&mut app, Key::PageDown, Modifiers::COMMAND);
        assert!(visible(&mut app, far_right));
        assert_eq!(app.selected, Some(top_left));
        press(&mut app, Key::PageUp, Modifiers::COMMAND);
        assert!(visible(&mut app, top_left));
        press(&mut app, Key::PageDown, Modifiers::NONE);
        assert!(visible(&mut app, bottom));
        assert_eq!(app.selected, Some(top_left));

        press(&mut app, Key::End, Modifiers::SHIFT);
        assert_eq!(app.selected, Some(far_right));
        assert_eq!(app.network.selection, Some([top_left, far_right].into()));
        press(&mut app, Key::End, Modifiers::COMMAND);
        assert_eq!(app.selected, Some(bottom));
        assert!(ctx.memory(|memory| memory.has_focus(card_id(bottom))));
        press(&mut app, Key::Home, Modifiers::NONE);
        assert_eq!(app.selected, Some(top_left));
        assert_eq!(app.session.plan(), &plan);
    }

    #[test]
    fn network_drag_selection_encloses_to_the_right_and_crosses_to_the_left() {
        use eframe::egui::pos2;
        use jacaplan_core::{NetworkLayout, NetworkPosition};

        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        let (inside, crossing) = (TaskId(2), TaskId(3));
        let positions = app
            .session
            .plan()
            .tasks
            .iter()
            .map(|task| {
                let x = match task.id {
                    id if id == inside => 100,
                    id if id == crossing => 410,
                    _ => 700,
                };
                (task.id, NetworkPosition { x, y: 100 })
            })
            .collect();
        assert!(app.command(Command::SetNetworkLayout(NetworkLayout {
            positions,
            show_summaries: false,
            manual: true,
            ..Default::default()
        })));
        app.select(inside, false);
        click_label(&mut app, &ctx, "Network");
        let left = pos2(65.0, 155.0);
        let right = pos2(450.0, 350.0);
        let click = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let drag = |app: &mut App, start, end| {
            frame(
                app,
                &ctx,
                vec![Event::PointerMoved(start), click(start, true)],
            );
            let preview = frame(app, &ctx, vec![Event::PointerMoved(end)]);
            assert!(app.network.selection_origin.is_some());
            preview.shapes
        };
        let plan = app.session.plan().clone();
        let solid = drag(&mut app, left, right);
        let area = eframe::egui::Rect::from_two_pos(left, right);
        assert!(
            solid
                .iter()
                .any(|shape| matches!(&shape.shape, Shape::Rect(rect)
            if rect.rect == area && !rect.stroke.is_empty()))
        );
        frame(&mut app, &ctx, vec![click(right, false)]);
        assert_eq!(app.network.selection, Some([inside].into()));

        let dashed = drag(&mut app, right, left);
        assert!(
            dashed
                .iter()
                .filter(
                    |shape| matches!(&shape.shape, Shape::LineSegment { points, .. }
            if points.iter().all(|point| point.y == left.y && area.contains(*point)))
                )
                .count()
                > 1
        );
        assert!(
            !dashed
                .iter()
                .any(|shape| matches!(&shape.shape, Shape::Rect(rect)
            if rect.rect == area && !rect.stroke.is_empty()))
        );
        frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
        frame(&mut app, &ctx, vec![click(left, false)]);
        assert_eq!(app.network.selection, Some(Default::default()));
        assert_eq!(app.selected, None);

        drag(&mut app, right, left);
        frame(&mut app, &ctx, vec![click(left, false)]);
        assert_eq!(app.network.selection, Some([inside, crossing].into()));
        assert!(ctx.memory(|memory| memory.has_focus(card_id(inside))));

        frame(
            &mut app,
            &ctx,
            vec![Event::PointerMoved(right), click(right, true)],
        );
        frame(&mut app, &ctx, vec![click(right, false)]);
        frame(&mut app, &ctx, vec![]);
        assert_eq!(app.network.selection, Some(Default::default()));
        assert_eq!(app.selected, None);
        assert!(!ctx.memory(|memory| memory.has_focus(card_id(inside))));

        let card = pos2(175.0, 250.0);
        frame(
            &mut app,
            &ctx,
            vec![Event::PointerMoved(card), click(card, true)],
        );
        frame(&mut app, &ctx, vec![click(card, false)]);
        assert_eq!(app.selected, Some(inside));

        frame(
            &mut app,
            &ctx,
            vec![Event::PointerMoved(right), click(right, true)],
        );
        frame(&mut app, &ctx, vec![click(right, false)]);
        assert_eq!(app.network.selection, Some(Default::default()));
        assert_eq!(app.selected, None);
        assert_eq!(app.session.plan(), &plan);
    }

    #[test]
    fn network_ctrl_click_group_drag_commits_all_cards_and_escape_cancels() {
        use jacaplan_core::NetworkLayout;
        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        assert!(app.command(Command::SetNetworkLayout(NetworkLayout {
            show_summaries: false,
            manual: true,
            ..Default::default()
        })));
        let source = TaskId(2);
        let target = TaskId(5);
        app.select(source, false);
        click_label(&mut app, &ctx, "Network");
        let plan = app.session.plan().clone();
        let view = frame(&mut app, &ctx, vec![]);
        let task_position = |id| {
            let name = &plan.tasks[plan.index(id).unwrap()].name;
            view.shapes
                .iter()
                .find_map(|item| match &item.shape {
                    Shape::Text(text) if &text.galley.job.text == name => {
                        Some(text.pos + eframe::egui::vec2(8.0, 8.0))
                    }
                    _ => None,
                })
                .unwrap()
        };
        let from = task_position(source);
        let to = task_position(target);
        let click = |pos, modifiers, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers,
        };
        frame(
            &mut app,
            &ctx,
            vec![Event::PointerMoved(to), click(to, Modifiers::COMMAND, true)],
        );
        frame(&mut app, &ctx, vec![click(to, Modifiers::COMMAND, false)]);
        assert_eq!(
            app.network.selection.as_ref().unwrap(),
            &[source, target].into()
        );
        let end = from + eframe::egui::vec2(45.0, 52.0);
        let begin = |app: &mut App| {
            frame(
                app,
                &ctx,
                vec![
                    Event::PointerMoved(from),
                    click(from, Modifiers::NONE, true),
                ],
            );
            frame(app, &ctx, vec![Event::PointerMoved(end)]);
        };
        begin(&mut app);
        frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
        frame(&mut app, &ctx, vec![click(end, Modifiers::NONE, false)]);
        assert!(
            app.network
                .current_layout(app.session.plan())
                .positions
                .is_empty()
        );
        assert_eq!(app.selected, None);
        assert_eq!(app.network.selection, Some(Default::default()));
        assert!(!ctx.memory(
            |memory| memory.has_focus(card_id(source)) || memory.has_focus(card_id(target))
        ));

        frame(
            &mut app,
            &ctx,
            vec![
                Event::PointerMoved(from),
                click(from, Modifiers::NONE, true),
            ],
        );
        frame(&mut app, &ctx, vec![click(from, Modifiers::NONE, false)]);
        frame(
            &mut app,
            &ctx,
            vec![Event::PointerMoved(to), click(to, Modifiers::COMMAND, true)],
        );
        frame(&mut app, &ctx, vec![click(to, Modifiers::COMMAND, false)]);
        begin(&mut app);
        frame(&mut app, &ctx, vec![click(end, Modifiers::NONE, false)]);
        let moved = app.network.current_layout(app.session.plan()).positions;
        let delta = |id| {
            let card = app
                .network
                .layout
                .as_ref()
                .unwrap()
                .card(plan.index(id).unwrap())
                .unwrap();
            let position = moved[&id];
            eframe::egui::vec2(position.x as f32 - card.x, position.y as f32 - card.y)
        };
        assert_eq!(delta(source), delta(target));
        assert!(delta(source).x > 0.0 && delta(source).y > 0.0);
        assert_eq!(moved.len(), 2);
    }

    #[test]
    fn network_keyboard_links_the_focused_cards_in_order() {
        use jacaplan_core::NetworkLayout;

        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        assert!(app.command(Command::SetNetworkLayout(NetworkLayout {
            show_summaries: false,
            ..Default::default()
        })));
        let (source, target) = (TaskId(2), TaskId(5));
        app.select(source, false);
        click_label(&mut app, &ctx, "Network");
        click_label(&mut app, &ctx, "Link display");
        click_label(&mut app, &ctx, "Link tasks");
        app.network.focus_selection();
        frame(&mut app, &ctx, vec![]);
        assert!(ctx.memory(|memory| memory.has_focus(card_id(source))));
        frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
        assert_eq!(app.network.dependencies.source, Some(source));
        frame(&mut app, &ctx, vec![key(Key::ArrowDown, Modifiers::NONE)]);
        frame(&mut app, &ctx, vec![]);
        assert!(ctx.memory(|memory| memory.has_focus(card_id(target))));
        frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::NONE)]);
        let plan = app.session.plan();
        assert!(
            plan.tasks[plan.index(target).unwrap()]
                .predecessors
                .contains(&source)
        );
        frame(&mut app, &ctx, vec![key(Key::Escape, Modifiers::NONE)]);
        assert!(!app.network.dependencies.linking);
    }

    #[test]
    fn network_link_editor_saves_kind_and_lag_then_removes_only_that_dependency() {
        use jacaplan_core::{LinkType, NetworkLayout};

        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        assert!(app.command(Command::SetNetworkLayout(NetworkLayout {
            show_summaries: false,
            ..Default::default()
        })));
        let (source, target) = (TaskId(2), TaskId(3));
        app.select(source, false);
        click_label(&mut app, &ctx, "Network");
        let initial = frame(&mut app, &ctx, vec![]);
        let point = initial
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::Path(path)
                    if !path.closed
                        && path.points.len() == 2
                        && path.points[0].y == path.points[1].y
                        && path.stroke.color
                            == eframe::egui::epaint::ColorMode::Solid(Palette::LIGHT.critical) =>
                {
                    Some(path.points[0].lerp(path.points[1], 0.5))
                }
                _ => None,
            })
            .unwrap();
        let click = |pressed| Event::PointerButton {
            pos: point,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(&mut app, &ctx, vec![Event::PointerMoved(point)]);
        for _ in 0..2 {
            frame(&mut app, &ctx, vec![click(true)]);
            frame(&mut app, &ctx, vec![click(false)]);
        }
        assert!(app.network.dependencies.dialog_open());
        click_label(&mut app, &ctx, "Finish to start");
        click_label(&mut app, &ctx, "Start to start");
        click_label(&mut app, &ctx, "0");
        frame(&mut app, &ctx, vec![Event::Text("+2h".into())]);
        click_label(&mut app, &ctx, "Save dependency");
        assert_eq!(
            app.session.plan().link(target, source).kind,
            LinkType::StartStart
        );
        assert_eq!(app.session.plan().link(target, source).lag, 120);
        assert!(!app.network.dependencies.dialog_open());

        click_label(&mut app, &ctx, "Link display");
        click_label(&mut app, &ctx, "Edit dependencies for selected task");
        click_label(&mut app, &ctx, "#2 to #3 · SS+2h");
        click_label(&mut app, &ctx, "Remove dependency");
        let plan = app.session.plan();
        let task = &plan.tasks[plan.index(target).unwrap()];
        assert!(!task.predecessors.contains(&source));
        let release = &plan.tasks[plan.index(TaskId(7)).unwrap()];
        assert!(release.predecessors.contains(&target));
        assert!(app.command(Command::Undo));
        assert_eq!(app.session.plan().link(target, source).lag, 120);
    }

    #[test]
    fn adding_and_dragging_a_link_corner_keeps_the_schedule_unchanged() {
        use eframe::egui::vec2;
        use jacaplan_core::NetworkLayout;
        use jacaplan_formats::mspdi;

        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        assert!(app.command(Command::SetNetworkLayout(NetworkLayout {
            show_summaries: false,
            ..NetworkLayout::default()
        })));
        app.select(TaskId(2), false);
        let schedule = app.session.schedule().clone();
        click_label(&mut app, &ctx, "Network");
        click_label(&mut app, &ctx, "Link display");
        click_label(&mut app, &ctx, "Edit link routes");
        click_label(&mut app, &ctx, "Link display");
        let initial = frame(&mut app, &ctx, vec![]);
        let direct = initial
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                Shape::Path(path)
                    if !path.closed
                        && path.points.len() == 2
                        && path.points[0].y == path.points[1].y
                        && path.stroke.color
                            == eframe::egui::epaint::ColorMode::Solid(Palette::LIGHT.critical) =>
                {
                    Some(path.points[0].lerp(path.points[1], 0.5))
                }
                _ => None,
            })
            .expect("a visible horizontal dependency");
        let pointer = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(&mut app, &ctx, vec![Event::PointerMoved(direct)]);
        frame(&mut app, &ctx, vec![pointer(direct, true)]);
        frame(&mut app, &ctx, vec![pointer(direct, false)]);
        frame(&mut app, &ctx, vec![]);
        let inserted = app.network.current_layout(app.session.plan());
        assert_eq!(inserted.routes.len(), 1);
        let before = inserted.routes[0].corners[0];

        let destination = direct + vec2(8.0, 49.0);
        frame(&mut app, &ctx, vec![pointer(direct, true)]);
        frame(&mut app, &ctx, vec![Event::PointerMoved(destination)]);
        frame(&mut app, &ctx, vec![pointer(destination, false)]);
        let output = frame(&mut app, &ctx, vec![]);
        let moved = &app.network.current_layout(app.session.plan()).routes[0].corners[0];
        assert!(moved.y > before.y + 30);
        assert!(
            output
                .shapes
                .iter()
                .any(|shape| matches!(&shape.shape, Shape::Path(path)
            if !path.closed && path.points.len() >= 8))
        );

        click_label(&mut app, &ctx, "Card layout");
        click_label(&mut app, &ctx, "Save layout to project");
        assert_eq!(app.session.schedule(), &schedule);
        let plan = app.session.plan();
        let restored = mspdi::parse(&mspdi::export(plan).unwrap()).unwrap();
        assert_eq!(restored.network_layout.routes, plan.network_layout.routes);
    }

    #[test]
    fn network_appearance_colors_are_used_by_cards_links_and_background() {
        use jacaplan_core::{
            NetworkAppearance, NetworkBackgroundPattern, NetworkCardKind, NetworkLayout, Rgb,
        };

        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        let background = Rgb([203, 210, 224]);
        let fill = Rgb([31, 40, 77]);
        let border = Rgb([125, 64, 160]);
        let mut layout = NetworkLayout {
            appearance: NetworkAppearance {
                background: Some(background),
                pattern: NetworkBackgroundPattern::Dots,
                match_predecessor_border: true,
                ..Default::default()
            },
            ..NetworkLayout::default()
        };
        layout.card_templates.templates.insert(
            "Review".into(),
            jacaplan_core::NetworkCardTemplate {
                fill: Some(fill),
                border: Some(border),
                gridlines: true,
                ..Default::default()
            },
        );
        layout
            .card_templates
            .assignments
            .insert(NetworkCardKind::Task, "Review".into());
        assert!(app.command(Command::SetNetworkLayout(layout)));
        click_label(&mut app, &ctx, "Network");
        let output = frame(&mut app, &ctx, vec![]);
        for color in [background, fill] {
            assert!(
                output
                    .shapes
                    .iter()
                    .any(|item| matches!(&item.shape, Shape::Rect(shape)
                if shape.fill == super::style::color(color)))
            );
        }
        assert!(output.shapes.iter().any(|item| matches!(&item.shape, Shape::Path(shape)
            if !shape.closed && shape.stroke.color == eframe::egui::epaint::ColorMode::Solid(super::style::color(border)))));
        assert!(output.shapes.iter().any(|item| matches!(&item.shape, Shape::Circle(shape)
            if shape.fill == super::style::color(background.blend(background.contrast_ink(), 0.13)))));
    }

    #[test]
    fn network_custom_background_can_be_enabled_edited_and_disabled() {
        use jacaplan_core::Rgb;

        let ctx = Context::default();
        configure(&ctx);
        let mut app = App::new();
        click_label(&mut app, &ctx, "Network");
        click_label(&mut app, &ctx, "Card layout");
        click_label(&mut app, &ctx, "Diagram background");
        click_label(&mut app, &ctx, "Custom background");
        let default = app.network.links.appearance.background.unwrap();
        click_label(&mut app, &ctx, &default.to_string());
        frame(&mut app, &ctx, vec![key(Key::A, Modifiers::COMMAND)]);
        frame(&mut app, &ctx, vec![Event::Text("#234567".into())]);
        let color = Rgb([35, 69, 103]);
        assert_eq!(app.network.links.appearance.background, Some(color));
        let output = frame(&mut app, &ctx, vec![]);
        assert!(
            output
                .shapes
                .iter()
                .any(|shape| matches!(&shape.shape, Shape::Rect(rect)
            if rect.fill == super::style::color(color)))
        );
        click_label(&mut app, &ctx, "Custom background");
        assert!(app.network.links.appearance.background.is_none());
    }

    #[test]
    fn network_print_setup_shows_page_guides_and_saves_the_export_settings() {
        use jacaplan_core::{NetworkLegend, NetworkPaper};

        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        click_label(&mut app, &ctx, "Network");
        let labeled = |output: eframe::egui::FullOutput| {
            output.shapes.iter().any(|item| {
                matches!(&item.shape, Shape::Text(text)
                if text.galley.job.text == "Page 1")
            })
        };
        assert!(!labeled(frame(&mut app, &ctx, vec![])));
        click_label(&mut app, &ctx, "Print setup");
        click_label(&mut app, &ctx, "Letter portrait");
        click_label(&mut app, &ctx, "Every page");
        click_label(&mut app, &ctx, "Keep cards together across pages");
        click_label(&mut app, &ctx, "Show page guides");
        click_label(&mut app, &ctx, "Print setup");
        assert!(labeled(frame(&mut app, &ctx, vec![])));
        click_label(&mut app, &ctx, "Card layout");
        click_label(&mut app, &ctx, "Save layout to project");
        assert_eq!(
            app.session.plan().network_layout.print_paper,
            NetworkPaper::LetterPortrait
        );
        assert_eq!(
            app.session.plan().network_layout.print_legend,
            NetworkLegend::EveryPage
        );
        assert!(!app.session.plan().network_layout.keep_cards_together);
    }

    #[test]
    fn network_print_legend_keeps_custom_labels_and_single_sheet_stays_on_one_page() {
        use jacaplan_core::NetworkLegend;
        use jacaplan_formats::{mspdi, reports};

        let ctx = Context::default();
        configure(&ctx);
        let mut app = App::new();
        click_label(&mut app, &ctx, "Network");
        click_label(&mut app, &ctx, "Print setup");
        click_label(&mut app, &ctx, "Separate page");
        click_label(&mut app, &ctx, "Edit labels…");
        click_label(&mut app, &ctx, "Default label");
        frame(&mut app, &ctx, vec![Event::Text("Release blocker".into())]);
        assert_eq!(app.network.print.legend_labels.critical, "Release blocker");
        let layout = app.network.current_layout(app.session.plan());
        assert_eq!(layout.print_legend, NetworkLegend::SeparatePage);
        assert!(app.command(Command::SetNetworkLayout(layout.clone())));
        let plan = app.session.plan();
        let schedule = app.session.schedule();
        let xml = mspdi::export(plan).unwrap();
        assert_eq!(mspdi::parse(&xml).unwrap().network_layout, layout);
        let render = |legend, single_sheet| {
            reports::network_print_document(
                plan,
                schedule,
                &layout,
                reports::NetworkPdf {
                    legend,
                    single_sheet,
                    ..Default::default()
                },
            )
            .unwrap()
        };
        let diagram_pages = render(NetworkLegend::None, false).pages;
        assert_eq!(
            render(NetworkLegend::SeparatePage, false).pages,
            diagram_pages + 1
        );
        assert_eq!(render(NetworkLegend::SeparatePage, true).pages, 1);
    }

    #[test]
    fn network_card_templates_can_be_edited_rendered_and_reopened_from_xml() {
        use jacaplan_core::{NetworkCardField, NetworkCardKind};
        use jacaplan_formats::mspdi;

        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        click_label(&mut app, &ctx, "Network");
        click_label(&mut app, &ctx, "Card templates");
        click_label(&mut app, &ctx, "New template");
        let name = "Schedule ?> review";
        frame(&mut app, &ctx, vec![Event::Text(name.into())]);
        click_label(&mut app, &ctx, "Duration");
        click_label(&mut app, &ctx, "Square corners");
        click_label(&mut app, &ctx, "Thicker border");
        click_label(&mut app, &ctx, "Store template");
        let templates = app.network.templates.saved();
        let template = &templates.templates[name];
        assert_eq!(template.fields, [NetworkCardField::Duration]);
        assert!(template.square_corners && template.strong_border);

        let mut layout = app.network.current_layout(app.session.plan());
        layout
            .card_templates
            .assignments
            .insert(NetworkCardKind::Summary, name.into());
        assert!(app.command(Command::SetNetworkLayout(layout.clone())));
        let exported = mspdi::export(app.session.plan()).unwrap();
        assert!(!exported.contains(name));
        assert_eq!(mspdi::parse(&exported).unwrap().network_layout, layout);

        let output = frame(&mut app, &ctx, vec![]);
        assert!(
            output
                .shapes
                .iter()
                .any(|item| matches!(&item.shape, Shape::Text(text)
            if text.galley.job.text.starts_with("Duration ")))
        );
        assert!(
            output
                .shapes
                .iter()
                .any(|item| matches!(&item.shape, Shape::Text(text)
            if text.galley.job.text == "Task A · Bench setup"))
        );
    }

    #[test]
    fn critical_milestones_and_summaries_keep_their_templates_in_the_diagram_and_pdf() {
        use jacaplan_core::{NetworkCardKind, NetworkCardShape, NetworkCardTemplate, Rgb};
        use jacaplan_formats::{mspdi, open_native, reports, save_native};

        let ctx = Context::default();
        configure(&ctx);
        let mut app = App::new();
        let mut plan = parse_native(SAMPLE).unwrap();
        let (summary, milestone, other_summary) = (TaskId(1), TaskId(7), TaskId(4));
        let milestone_index = plan.index(milestone).unwrap();
        plan.tasks[milestone_index].predecessors = vec![summary, TaskId(6)];
        let templates = &mut plan.network_layout.card_templates;
        for (kind, name, shape, fill) in [
            (
                NetworkCardKind::Summary,
                "Summary",
                NetworkCardShape::Rectangle,
                None,
            ),
            (
                NetworkCardKind::Milestone,
                "Milestone",
                NetworkCardShape::Rectangle,
                None,
            ),
            (
                NetworkCardKind::CriticalSummary,
                "Critical summary",
                NetworkCardShape::TrapezoidUp,
                Some(Rgb([51, 102, 153])),
            ),
            (
                NetworkCardKind::CriticalMilestone,
                "Critical milestone",
                NetworkCardShape::Capsule,
                Some(Rgb([153, 51, 102])),
            ),
        ] {
            templates.templates.insert(
                name.into(),
                NetworkCardTemplate {
                    border_shape: Some(shape),
                    fill,
                    ..Default::default()
                },
            );
            templates.assignments.insert(kind, name.into());
        }
        app.load(plan, None);
        click_label(&mut app, &ctx, "Network");
        let plan = app.session.plan();
        let schedule = app.session.schedule();
        let diagram = app.network.layout.as_ref().unwrap();
        let summary_index = plan.index(summary).unwrap();
        assert!(schedule.rows[summary_index].critical());
        assert!(schedule.rows[milestone_index].critical());
        assert_eq!(
            diagram.card_shape(summary_index),
            NetworkCardShape::TrapezoidUp
        );
        assert_eq!(
            diagram.card_shape(milestone_index),
            NetworkCardShape::Capsule
        );
        assert_eq!(
            diagram.card_shape(plan.index(other_summary).unwrap()),
            NetworkCardShape::Rectangle
        );

        let pdf = reports::network_pdf(
            plan,
            schedule,
            &plan.network_layout,
            reports::NetworkPdf {
                single_sheet: true,
                ..Default::default()
            },
        )
        .unwrap();
        for fill in [b"0.2 0.4 0.6 rg", b"0.6 0.2 0.4 rg"] {
            assert!(pdf.windows(fill.len()).any(|window| window == fill));
        }
        let xml = mspdi::export(plan).unwrap();
        assert_eq!(
            mspdi::parse(&xml).unwrap().network_layout,
            plan.network_layout
        );
        let temp = tempfile::tempdir().unwrap();
        let native = temp.path().join("critical-templates.jplan");
        save_native(&native, plan).unwrap();
        assert_eq!(
            open_native(&native).unwrap().network_layout,
            plan.network_layout
        );

        let mut templates = plan.network_layout.card_templates.clone();
        templates.overrides.insert(milestone, "Summary".into());
        assert_eq!(
            templates.for_task(milestone, &schedule.rows[milestone_index], false),
            templates.templates.get("Summary")
        );
        templates.overrides.clear();
        templates
            .assignments
            .remove(&NetworkCardKind::CriticalSummary);
        templates
            .assignments
            .remove(&NetworkCardKind::CriticalMilestone);
        assert_eq!(
            templates.for_task(summary, &schedule.rows[summary_index], true),
            templates.templates.get("Summary")
        );
        assert_eq!(
            templates.for_task(milestone, &schedule.rows[milestone_index], false),
            templates.templates.get("Milestone")
        );
    }

    #[test]
    fn card_style_changes_rebuild_the_automatic_layout() {
        use jacaplan_core::{NetworkCardShape, NetworkCardTemplate};
        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        let task = TaskId(2);
        let mut layout = app.session.plan().network_layout.clone();
        layout
            .card_templates
            .templates
            .insert("Review style".into(), NetworkCardTemplate::default());
        layout
            .card_templates
            .overrides
            .insert(task, "Review style".into());
        assert!(app.command(Command::SetNetworkLayout(layout)));
        app.select(task, false);
        click_label(&mut app, &ctx, "Network");
        let index = app.session.plan().index(task).unwrap();
        let original = app
            .network
            .layout
            .as_ref()
            .unwrap()
            .card(index)
            .unwrap()
            .width;
        click_label(&mut app, &ctx, "Card templates");
        click_label(&mut app, &ctx, "Choose a template");
        click_label(&mut app, &ctx, "Review style");
        click_label(&mut app, &ctx, "Choose a template");
        click_label(&mut app, &ctx, "Card colors and gridlines");
        click_label(&mut app, &ctx, "Border shape");
        let output = frame(&mut app, &ctx, vec![]);
        let pointer = output
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(text) if text.galley.job.text == "Rounded rectangle" => Some(text.pos),
                _ => None,
            })
            .unwrap();
        let scroll = |app: &mut App, delta| {
            frame(
                app,
                &ctx,
                vec![
                    Event::PointerMoved(pointer),
                    Event::MouseWheel {
                        unit: eframe::egui::MouseWheelUnit::Point,
                        delta: eframe::egui::vec2(0.0, delta),
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
            for _ in 0..8 {
                frame(app, &ctx, vec![]);
            }
        };
        scroll(&mut app, -138.0);
        click_label(&mut app, &ctx, "Capsule");
        scroll(&mut app, 138.0);
        click_label(&mut app, &ctx, "Border shape");
        click_label(&mut app, &ctx, "Card colors and gridlines");
        click_label(&mut app, &ctx, "Store template");
        let edited = app.network.layout.as_ref().unwrap();
        assert_eq!(edited.card_shape(index), NetworkCardShape::Capsule);
        assert!(edited.card(index).unwrap().width > original);
        click_label(&mut app, &ctx, "Card templates");
        click_label(&mut app, &ctx, "Card layout");
        click_label(&mut app, &ctx, "Task IDs only");
        let compact = app.network.layout.as_ref().unwrap();
        assert_eq!(compact.card_shape(index), NetworkCardShape::Capsule);
        assert!(compact.card(index).unwrap().width < original);
    }

    #[test]
    fn custom_fields_keep_their_positions_in_wider_card_templates() {
        use jacaplan_core::{
            CustomFieldId, CustomValue, FieldDefinition, FieldKind, FieldScope,
            NetworkCardField as Field, NetworkCardTemplate,
        };
        use jacaplan_formats::mspdi;
        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        let task = TaskId(2);
        let custom = CustomFieldId::slot(FieldScope::Task, FieldKind::Text, 4).unwrap();
        assert!(app.command(Command::SaveCustomField {
            field: custom,
            definition: Some(FieldDefinition {
                name: "Risk owner".into(),
                ..Default::default()
            }),
        }));
        assert!(app.command(Command::SetCustomFieldValue {
            field: custom,
            row: task.0,
            value: Some(CustomValue::Text("Amber".into())),
        }));
        let mut fields = vec![Field::Id, Field::Empty, Field::Custom(custom)];
        fields.resize(12, Field::Empty);
        fields.push(Field::Duration);
        let template = NetworkCardTemplate {
            columns: 4,
            fields,
            gridlines: true,
            ..Default::default()
        };
        let mut layout = app.session.plan().network_layout.clone();
        layout
            .card_templates
            .templates
            .insert("Review".into(), template.clone());
        layout
            .card_templates
            .overrides
            .insert(task, "Review".into());
        assert!(app.command(Command::SetNetworkLayout(layout.clone())));
        let xml = mspdi::export(app.session.plan()).unwrap();
        assert_eq!(mspdi::parse(&xml).unwrap().network_layout, layout);

        app.select(task, false);
        click_label(&mut app, &ctx, "Network");
        let output = frame(&mut app, &ctx, vec![]);
        let text_position = |label: &str| {
            output
                .shapes
                .iter()
                .find_map(|item| match &item.shape {
                    Shape::Text(text) if text.galley.job.text == label => Some(text.pos),
                    _ => None,
                })
                .unwrap()
        };
        let id = text_position("ID #2");
        let custom = text_position("Risk owner Amber");
        let duration = text_position("Duration 1d");
        assert!(id.x < custom.x && (id.y - custom.y).abs() < 1.0);
        assert!(duration.y > id.y && (duration.x - id.x).abs() < 1.0);
        let geometry = app.network.layout.as_ref().unwrap();
        let index = app.session.plan().index(task).unwrap();
        assert!(geometry.card(index).unwrap().height >= template.content_height());
    }

    #[test]
    fn imported_templates_remap_custom_fields_by_name_and_type() {
        use jacaplan_core::{
            CustomField, CustomFieldId, FieldDefinition, FieldKind, FieldScope,
            NetworkCardField as Field, NetworkCardTemplate,
        };
        let mut source = parse_native(SAMPLE).unwrap();
        let mut destination = source.clone();
        let text = |slot| CustomFieldId::slot(FieldScope::Task, FieldKind::Text, slot).unwrap();
        let definition = |name: &str| CustomField {
            definition: FieldDefinition {
                name: name.into(),
                ..Default::default()
            },
            ..Default::default()
        };
        source
            .custom_fields
            .insert(text(1), definition("Risk owner"));
        source.custom_fields.insert(text(2), definition("Site"));
        destination
            .custom_fields
            .insert(text(1), definition("Unrelated owner"));
        destination
            .custom_fields
            .insert(text(3), definition("Risk owner"));
        source.network_layout.card_templates.templates.insert(
            "Review".into(),
            NetworkCardTemplate {
                fields: vec![
                    Field::Custom(text(2)),
                    Field::Custom(text(1)),
                    Field::Duration,
                ],
                ..Default::default()
            },
        );
        let mut network = super::Network::default();
        assert_eq!(
            network.import_templates(&source, &destination).unwrap(),
            (1, 1)
        );
        assert_eq!(
            network.templates.saved().templates["Review"].fields,
            [Field::Empty, Field::Custom(text(3)), Field::Duration]
        );
    }

    #[test]
    fn imported_templates_can_override_one_card_without_copying_source_assignments() {
        use jacaplan_core::{NetworkCardField, NetworkCardKind, NetworkCardTemplate};
        use jacaplan_formats::{mspdi, save_native};

        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        let task = TaskId(2);
        let mut local = app.session.plan().network_layout.clone();
        local.card_templates.templates.insert(
            "Review".into(),
            NetworkCardTemplate {
                fields: vec![NetworkCardField::Duration],
                ..NetworkCardTemplate::default()
            },
        );
        local
            .card_templates
            .assignments
            .insert(NetworkCardKind::Task, "Review".into());
        assert!(app.command(Command::SetNetworkLayout(local.clone())));
        let mut source = app.session.plan().clone();
        source
            .network_layout
            .card_templates
            .templates
            .get_mut("Review")
            .unwrap()
            .fields = vec![NetworkCardField::Progress];
        source
            .network_layout
            .card_templates
            .overrides
            .insert(TaskId(3), "Review".into());

        let dir = tempfile::tempdir().unwrap();
        let source_file = dir.path().join("source.jplan");
        save_native(&source_file, &source).unwrap();
        let source_xml = dir.path().join("source.xml");
        mspdi::save(&source_xml, &source).unwrap();
        app.select(task, false);
        click_label(&mut app, &ctx, "Network");
        app.import_network_templates(&source_file);
        app.import_network_templates(&source_xml);
        let templates = app.network.templates.saved();
        assert_eq!(templates.templates.len(), 2);
        assert_eq!(
            templates.templates["Review"].fields,
            [NetworkCardField::Duration]
        );
        assert_eq!(
            templates.templates["Review (2)"].fields,
            [NetworkCardField::Progress]
        );
        assert!(templates.overrides.is_empty());
        assert_eq!(templates.assignments, local.card_templates.assignments);
        assert_eq!(app.session.plan().network_layout, local);

        click_label(&mut app, &ctx, "Card templates");
        click_label(&mut app, &ctx, "Selected card template");
        click_label(&mut app, &ctx, "Review (2)");
        click_label(&mut app, &ctx, "Card templates");
        click_label(&mut app, &ctx, "Card layout");
        click_label(&mut app, &ctx, "Save layout to project");

        let saved_plan = app.session.plan();
        let templates = &saved_plan.network_layout.card_templates;
        assert_eq!(
            templates.overrides.get(&task).map(String::as_str),
            Some("Review (2)")
        );
        assert_eq!(templates.overrides.len(), 1);
        let timing = &app.session.schedule().rows[saved_plan.index(task).unwrap()];
        assert_eq!(
            templates.for_task(task, timing, false).unwrap().fields,
            [NetworkCardField::Progress]
        );
        let xml = mspdi::export(saved_plan).unwrap();
        assert_eq!(
            mspdi::parse(&xml).unwrap().network_layout,
            saved_plan.network_layout
        );

        assert!(app.command(Command::Remove(task)));
        assert!(
            !app.session
                .plan()
                .network_layout
                .card_templates
                .overrides
                .contains_key(&task)
        );
    }

    #[test]
    fn moved_cards_route_to_unobstructed_sides_of_each_endpoint() {
        use eframe::egui::{pos2, vec2};
        let from = Rect::from_min_size(pos2(200.0, 200.0), vec2(100.0, 50.0));
        for offset in [vec2(-140.0, 20.0), vec2(20.0, -100.0), vec2(20.0, 100.0)] {
            let to = from.translate(offset);
            let route = placed_link_route(from, to);
            assert!(route.windows(2).all(|segment| {
                let area = Rect::from_two_pos(segment[0], segment[1]);
                !area.intersects(from.shrink(1.0)) && !area.intersects(to.shrink(1.0))
            }));
        }
    }

    #[test]
    fn network_delete_uses_the_keyboard_selection() {
        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        app.view = crate::ScheduleView::Network;
        app.network.focus_selection();
        let original = app.session.plan().clone();
        frame(&mut app, &ctx, vec![]);
        frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::SHIFT)]);
        frame(&mut app, &ctx, vec![]);
        assert!(ctx.memory(|memory| memory.has_focus(card_id(TaskId(3)))));

        frame(&mut app, &ctx, vec![key(Key::Delete, Modifiers::NONE)]);
        crate::tests::click_label(&mut app, &ctx, "Delete");
        assert!(app.session.plan().index(TaskId(2)).is_none());
        assert!(app.session.plan().index(TaskId(3)).is_none());
        assert!(app.session.plan().index(TaskId(4)).is_some());
        frame(&mut app, &ctx, vec![key(Key::Z, Modifiers::COMMAND)]);
        assert_eq!(app.session.plan(), &original);

        crate::tests::right_click_label(&mut app, &ctx, "Task B · Validate kit");
        crate::tests::click_label(&mut app, &ctx, "Delete");
        crate::tests::click_label(&mut app, &ctx, "Delete");
        assert!(app.session.plan().index(TaskId(2)).is_some());
        assert!(app.session.plan().index(TaskId(3)).is_none());
    }

    #[test]
    fn network_navigation_moves_focus_and_updates_task_details() {
        let ctx = Context::default();
        configure(&ctx);
        let mut app = crate::tests::example_app();
        app.select(TaskId(2), false);
        let original = app.session.plan().clone();
        let before = frame(&mut app, &ctx, vec![]);
        let tab = before
            .shapes
            .iter()
            .find_map(|item| match &item.shape {
                Shape::Text(text) if text.galley.job.text == "Network" => {
                    Some(text.pos + text.galley.size() / 2.0)
                }
                _ => None,
            })
            .expect("network view selector is visible");
        let pointer = |pressed| Event::PointerButton {
            pos: tab,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(
            &mut app,
            &ctx,
            vec![Event::PointerMoved(tab), pointer(true)],
        );
        frame(&mut app, &ctx, vec![pointer(false)]);
        assert!(ctx.memory(|memory| memory.has_focus(card_id(TaskId(2)))));

        frame(&mut app, &ctx, vec![key(Key::ArrowRight, Modifiers::NONE)]);
        frame(&mut app, &ctx, vec![]);
        assert!(
            ctx.memory(|memory| memory.has_focus(card_id(TaskId(3)))),
            "arrow focus is {:?}, selected task is {:?}",
            ctx.memory(|memory| memory.focused()),
            app.selected,
        );
        assert_eq!(app.selected, Some(TaskId(3)));
        frame(&mut app, &ctx, vec![key(Key::Enter, Modifiers::ALT)]);
        let after = frame(&mut app, &ctx, vec![]);
        assert!(
            after
                .shapes
                .iter()
                .any(|item| matches!(&item.shape, Shape::Text(text)
            if text.galley.job.text.contains("Driven by Task A")))
        );
        assert_eq!(app.session.plan(), &original);
    }
}
