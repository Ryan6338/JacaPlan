//! A disposable document in the normal planner. The host keeps its own session,
//! drafts, recovery journal, server connection and window-close decisions.
mod demo;
mod exercises;
mod guidance;
mod instruction;
mod lessons;
mod script;
mod spotlight;
mod target;
#[cfg(test)]
mod tests;

use crate::{
    App, Column, ScheduleView, locale, menu, resources::ResourcePage, table, theme::Palette,
    titlebar,
};
use eframe::egui::{self, Align, Context, Layout, RichText, Ui};
use exercises::Exercise;
use lessons::STEPS;

pub(super) fn invite(ctx: &Context, open: &mut bool) -> bool {
    let palette = Palette::current(ctx);
    let frame = egui::Frame::popup(&ctx.style())
        .fill(palette.panel)
        .inner_margin(20)
        .corner_radius(12);
    let modal = egui::Modal::new(egui::Id::new("welcome"))
        .frame(frame)
        .show(ctx, |ui| {
            ui.set_width(390.0);
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.label(table::bold(RichText::new("Welcome to JacaPlan").size(20.0)));
            ui.label("Want to try the walkthrough? Learn to add tasks, link them and build a report in a separate practice plan.");
            ui.weak("You can start it anytime from ? → Walkthrough.");
            ui.add_space(4.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let start = menu::primary(ui, "Start walkthrough").clicked();
                if menu::command(ui, "Skip", true).clicked() {
                    ui.close();
                }
                start
            }).inner
        });
    if modal.should_close() {
        *open = false;
        ctx.request_repaint();
    }
    modal.inner
}

pub(super) struct Walkthrough {
    pub(super) editor: App,
    guide: Guide,
    widgets: egui::util::IdTypeMap,
    // Some table cells and dialog fields only expose their names to AccessKit.
    // Leave an already active screen reader or live desktop session alone.
    enabled_accesskit: Option<Context>,
}

impl Drop for Walkthrough {
    fn drop(&mut self) {
        if let Some(ctx) = &self.enabled_accesskit {
            ctx.disable_accesskit();
        }
    }
}

impl Walkthrough {
    pub(super) fn new(ctx: &Context) -> Self {
        let enabled_accesskit = ctx
            .viewport(|vp| vp.this_pass.accesskit_state.is_none())
            .then(|| {
                ctx.enable_accesskit();
                ctx.clone()
            });
        let mut plan = crate::untitled_plan();
        plan.name = "Practice plan".into();
        let mut editor = App::from_session(crate::Session::new(plan).expect("blank plan is valid"));
        Exercise::FirstTask.reveal(&mut editor);
        Self {
            editor,
            guide: Guide::default(),
            widgets: Default::default(),
            enabled_accesskit,
        }
    }

    pub(super) fn show(&mut self, ctx: &Context, frame: Option<&eframe::Frame>) -> bool {
        locale::set(self.editor.session.plan());
        // The two documents use the same widget IDs. Keep scroll positions,
        // collapsed rows, cell selections and disk-backed column orders separate.
        ctx.data_mut(|data| std::mem::swap(data, &mut self.widgets));
        self.editor.draw_planner(ctx, frame, Some(&mut self.guide));
        if let Some(demo) = &mut self.guide.demo {
            self.guide.turn.advance_at = None;
            let step = &STEPS[self.guide.step];
            let (playing, card) = demo.draw(ctx, step, None);
            if card.is_positive() {
                let painter = ctx.layer_painter(demo::Demo::layer());
                let mut ui = instruction::controls(&painter, card);
                self.guide.navigation(&mut ui, &mut self.editor);
            }
            // Keep the click target behind the floating buttons. Finish this
            // frame in the demo so the click cannot also edit the practice plan.
            let mut surface = Ui::new(
                ctx.clone(),
                egui::Id::new("walkthrough-demo-surface"),
                egui::UiBuilder::new(),
            );
            if surface
                .allocate_rect(ctx.available_rect(), egui::Sense::CLICK)
                .clicked()
            {
                self.guide.demo = None;
                ctx.request_repaint();
            } else if !playing && let Some(demo) = self.guide.demo.take() {
                self.guide.turn.preview = demo::Preview::capture(ctx, &self.editor, step, demo);
                ctx.request_repaint();
            }
        } else {
            self.guide.show_instructions(&mut self.editor, ctx);
        }
        if crate::about::show(ctx, &mut self.editor.help) {
            self.guide.hidden = false;
        }
        ctx.data_mut(|data| std::mem::swap(data, &mut self.widgets));
        self.guide.exit
    }
}

#[derive(Default)]
pub(super) struct Guide {
    step: usize,
    exit: bool,
    hidden: bool,
    demonstrated: bool,
    show_answer: bool,
    demo: Option<demo::Demo>,
    turn: Turn,
}

#[derive(Default)]
struct Turn {
    preview: Option<Box<demo::Preview>>,
    next_tab: Option<Page>,
    anchor: Option<egui::Rect>,
    continue_visible: bool,
    advance_at: Option<f64>,
    reviewing: bool,
    suggest_replay: bool,
    last_edit: Option<(u64, u8)>,
    clicks: u8,
    progress: guidance::Progress,
}

impl Turn {
    fn observe(&mut self, app: &App, exercise: Exercise) {
        if matches!(exercise, Exercise::Explore([])) {
            return;
        }

        // Judge committed edits, not individual keystrokes. A correct first
        // field in a multi-field exercise counts as progress.
        let revision = app.session.revision();
        let fields = exercise.completed_fields(app);
        if let Some((previous, completed)) = self.last_edit.replace((revision, fields))
            && previous != revision
        {
            // Adding a page on the way to inserting a chart is an edit too.
            self.suggest_replay = !matches!(exercise, Exercise::Explore(_)) && fields <= completed;
            self.clicks = 0;
        }
        if app.error.is_some() || self.clicks >= 5 {
            self.suggest_replay = true;
        }
    }
}

// Consume repeats too, so holding a guide key never activates the planner.
fn pressed_once(ctx: &Context, key: egui::Key) -> bool {
    ctx.input_mut(|input| {
        let mut pressed = false;
        input.events.retain(|event| {
            if let egui::Event::Key {
                key: event_key,
                modifiers,
                pressed: true,
                repeat,
                ..
            } = event
                && *event_key == key
                && modifiers.is_none()
            {
                pressed |= !repeat;
                return false;
            }
            true
        });
        pressed
    })
}

fn guide_button(ui: &mut Ui, label: &str, highlighted: bool) -> egui::Response {
    if !highlighted {
        return menu::tinted_command(ui, label, true);
    }
    let button = menu::primary(ui, label);
    spotlight::ring(ui.painter(), button.rect.expand(1.5), 1.0);
    button
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Gantt,
    Network,
    Backlog,
    Timeline,
    Calendar,
    Sheet,
    TaskUsage,
    Usage,
    Graph,
    Team,
    Procurement,
    Reports,
}

impl Page {
    fn current(app: &App) -> Self {
        match app.view {
            ScheduleView::Gantt => Self::Gantt,
            ScheduleView::Network => Self::Network,
            ScheduleView::Backlog => Self::Backlog,
            ScheduleView::Timeline => Self::Timeline,
            ScheduleView::Calendar => Self::Calendar,
            ScheduleView::Resources => match app.resource_view.page {
                ResourcePage::Sheet => Self::Sheet,
                ResourcePage::Usage => Self::Usage,
                ResourcePage::Graph => Self::Graph,
            },
            ScheduleView::TaskUsage => Self::TaskUsage,
            ScheduleView::TeamPlanner => Self::Team,
            ScheduleView::Procurement => Self::Procurement,
            ScheduleView::Reports => Self::Reports,
        }
    }

    fn open(self, app: &mut App) -> bool {
        app.show_schedule_view(match self {
            Self::Gantt => ScheduleView::Gantt,
            Self::Network => ScheduleView::Network,
            Self::Backlog => ScheduleView::Backlog,
            Self::Timeline => ScheduleView::Timeline,
            Self::Calendar => ScheduleView::Calendar,
            Self::Sheet => return app.show_resource_page(ResourcePage::Sheet),
            Self::Usage => return app.show_resource_page(ResourcePage::Usage),
            Self::Graph => return app.show_resource_page(ResourcePage::Graph),
            Self::TaskUsage => ScheduleView::TaskUsage,
            Self::Team => ScheduleView::TeamPlanner,
            Self::Procurement => ScheduleView::Procurement,
            Self::Reports => ScheduleView::Reports,
        })
    }

    fn tab_label(self, current: Self) -> &'static str {
        if self == Self::Sheet && current == Self::Calendar {
            "Resources"
        } else {
            self.label()
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Gantt => "Gantt",
            Self::Network => "Network",
            Self::Backlog => "Backlog",
            Self::Timeline => "Timeline",
            Self::Calendar => "Calendar",
            Self::Sheet => "Resource sheet",
            Self::TaskUsage => "Task Usage",
            Self::Usage => "Resource usage",
            Self::Graph => "Resource graph",
            Self::Team => "Team Planner",
            Self::Procurement => "Procurement",
            Self::Reports => "Reports",
        }
    }
}

struct Step {
    page: Page,
    title: &'static str,
    instruction: &'static str,
    exercise: Exercise,
    result: &'static str,
}

impl Guide {
    fn enter(&mut self, app: &mut App, step: usize) {
        self.step = step;
        self.demo = None;
        self.turn = Turn::default();
        self.demonstrated = false;
        self.show_answer = false;
        if STEPS[step].page == Page::Reports
            && matches!(STEPS[step].exercise, Exercise::Explore([_, ..]))
        {
            app.report_designer.preview = false;
        }
        STEPS[step].exercise.reveal(app);
    }

    fn next(&mut self, app: &mut App) {
        let next = self.step + 1;
        if let Some(step) = STEPS.get(next)
            && step.page != Page::current(app)
        {
            // Leave the planner in place until the learner chooses a tab.
            self.demo = None;
            self.demonstrated = true;
            self.turn = Turn {
                next_tab: Some(step.page),
                ..Turn::default()
            };
        } else {
            self.go_to(app, next);
        }
    }

    fn go_to(&mut self, app: &mut App, step: usize) {
        let Some(next) = STEPS.get(step) else {
            self.exit = true;
            return;
        };
        if app.finish_edit() && next.page.open(app) {
            app.status = None;
            let backwards = step < self.step;
            self.enter(app, step);
            // Let Back stay on a previously completed lesson for review.
            self.turn.reviewing = backwards;
        }
    }

    /// Returns true when the demonstration will supply the planner for this frame.
    pub(super) fn show(&mut self, app: &mut App, ctx: &Context) -> bool {
        let page = Page::current(app);
        if STEPS[self.step].page != page
            && !(self.turn.next_tab == Some(Page::Sheet)
                && matches!(page, Page::Graph | Page::Usage))
        {
            // A direct tab change is also a way to jump to a chapter.
            let step = STEPS
                .iter()
                .position(|s| s.page == page)
                .expect("chapter for every view");
            self.enter(app, step);
        }

        // Only a button shown on the previous frame can accept Enter. The
        // press that finishes an edit must leave its explanation on screen.
        if std::mem::take(&mut self.turn.continue_visible)
            && Self::can_advance(app, ctx)
            && pressed_once(ctx, egui::Key::Enter)
        {
            self.next(app);
            ctx.request_repaint();
        }

        titlebar::show(ctx, &app.session.plan().name, &app.updates, |ui| {
            if menu::command(ui, "Exit walkthrough", true)
                .on_hover_text("Discard the practice plan and return to your project")
                .clicked()
            {
                self.exit = true;
            }
            let toggle = if self.hidden {
                "Show guide"
            } else {
                "Hide guide"
            };
            if menu::command(ui, toggle, true).clicked() {
                self.hidden = !self.hidden;
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.weak(if ui.available_width() > 410.0 {
                    "Practice edits are discarded on exit"
                } else {
                    "Discarded on exit"
                });
                ui.available_rect_before_wrap()
            })
            .inner
        });

        if self.hidden {
            self.demo = None;
            self.turn.preview = None;
            return false;
        }
        let step = &STEPS[self.step];
        if !self.demonstrated
            && !matches!(step.exercise, Exercise::Explore([]))
            && step.exercise.ready(app)
            && !app.modal_open()
        {
            self.demonstrated = true;
            if step.exercise == Exercise::SelectCard {
                // Include the handover card and both arrows even on a laptop.
                app.network.fit_example(
                    app.session.plan(),
                    app.session.schedule(),
                    ctx.available_rect().width() - 48.,
                );
            }
            if !step.exercise.done(app) {
                self.demo = demo::Demo::new(app, step, ctx);
            }
        }
        if self.demo.is_some()
            && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.demo = None;
        }
        if let Some(demo) = &mut self.demo
            && pressed_once(ctx, egui::Key::Space)
        {
            demo.paused = !demo.paused;
        }
        let palette = Palette::current(ctx);
        egui::TopBottomPanel::top("walkthrough")
            .frame(
                egui::Frame::new()
                    .fill(palette.panel)
                    .inner_margin(egui::Margin::symmetric(20, 8)),
            )
            .show(ctx, |ui| {
                ui.style_mut().interaction.selectable_labels = false;
                ui.spacing_mut().interact_size.y = 30.0;
                ui.spacing_mut().item_spacing.y = 4.0;
                self.panel(ui, app, palette);
            });
        if self.demo.is_some() {
            return true;
        }
        // View-only exercises may never change the plan revision. Count only
        // clicks in the planner, allowing several clicks for menus and selection.
        let planner = ctx.available_rect();
        if self.turn.last_edit.is_some()
            && !app.modal_open()
            && ctx.input(|i| {
                i.pointer.any_click()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|p| planner.contains(p))
            })
        {
            self.turn.clicks = self.turn.clicks.saturating_add(1);
            ctx.request_repaint();
        }
        false
    }

    fn panel(&mut self, ui: &mut Ui, app: &mut App, palette: &Palette) {
        let number = self.step;
        let step = &STEPS[number];
        if let Some(target) = self.turn.next_tab {
            ui.horizontal(|ui| {
                ui.label(table::bold(
                    RichText::new("Walkthrough").color(palette.accent),
                ));
                ui.separator();
                ui.label(format!(
                    "Click the {} tab",
                    target.tab_label(Page::current(app))
                ));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if menu::command(ui, "Back", true).clicked() {
                        self.go_to(app, number);
                        self.turn.reviewing = true;
                    }
                });
            });
            return;
        }
        let exercise = step.exercise;
        let setup = !exercise.ready(app);
        let done = !setup && self.completed(app, ui.ctx());
        let last = self.step + 1 == STEPS.len();
        if setup || last {
            self.turn = Turn::default();
        } else if self.demo.is_some() || done {
            // A replay leaves the learner's editor and observed actions intact.
            // Only clear the transient prompts for the previous attempt.
            self.turn.suggest_replay = false;
            self.turn.clicks = 0;
            self.turn.last_edit = None;
        } else {
            self.turn.observe(app, exercise);
        }
        ui.horizontal(|ui| {
            ui.label(table::bold(
                RichText::new("Walkthrough").color(palette.accent),
            ));
            ui.weak(format!("{} / {}", self.step + 1, STEPS.len()));
            ui.separator();
            if (self.demo.is_none() && self.turn.preview.is_none()) || ui.available_width() > 540.0
            {
                ui.label(table::bold(RichText::new(step.page.label())));
            }
            if let Some(demo) = &self.demo {
                let mode = if demo.paused {
                    "Paused"
                } else {
                    "Watch the demo"
                };
                ui.label(table::bold(RichText::new(mode).color(palette.accent)));
            } else if !last && !setup {
                ui.add_space(8.0);
                if done {
                    let status = if let Some(deadline) = self.turn.advance_at {
                        let seconds = (deadline - ui.input(|i| i.time)).ceil().max(1.);
                        format!("Done · Next in {seconds}s")
                    } else {
                        "Done".into()
                    };
                    ui.label(table::bold(RichText::new(status).color(palette.accent)));
                } else {
                    ui.label("Your turn");
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let watching = self.demo.is_some();
                self.navigation(ui, app);
                if watching || self.step != number || self.turn.next_tab.is_some() {
                    return;
                }
                if setup {
                    let setup_button = guide_button(ui, "Set up", true).on_hover_text(
                        "Add missing examples from earlier steps to this practice plan",
                    );
                    self.turn.anchor = Some(setup_button.rect);
                    if setup_button.clicked() && app.finish_edit() {
                        exercise.prepare(app);
                        exercise.reveal(app);
                        self.demonstrated = false;
                    }
                } else if !last {
                    if guide_button(ui, "Replay", self.turn.suggest_replay)
                        .on_hover_text("Watch this step again without changing your practice plan")
                        .clicked()
                    {
                        self.turn.preview = None;
                        self.demo = demo::Demo::new(app, step, ui.ctx());
                    }
                    if self.turn.preview.is_some() && menu::command(ui, "Hide demo", true).clicked()
                    {
                        self.turn.preview = None;
                    }
                } else {
                    let label = if self.show_answer {
                        "Hide answer"
                    } else {
                        "Show answer"
                    };
                    if menu::tinted_command(ui, label, true).clicked() {
                        self.show_answer = !self.show_answer;
                    }
                }
            });
        });
        let (track, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 3.0), egui::Sense::hover());
        ui.painter().rect_filled(track, 2, palette.line);
        let fraction = (self.step + 1) as f32 / STEPS.len() as f32;
        ui.painter().rect_filled(
            track.with_max_x(track.left() + track.width() * fraction),
            2,
            palette.accent,
        );
    }

    // Both the toolbar and the demo card drive the same playback and lesson.
    fn navigation(&mut self, ui: &mut Ui, app: &mut App) {
        let number = self.step;
        let last = number + 1 == STEPS.len();
        let next = if last {
            let finish = menu::primary(ui, "Finish")
                .on_hover_text("Discard practice edits and return to your project");
            self.turn.anchor = Some(finish.rect);
            finish
        } else {
            menu::command(ui, "Next step", true).on_hover_text(format!(
                "{} · {}",
                STEPS[number + 1].page.label(),
                STEPS[number + 1].title
            ))
        };
        if next.clicked() {
            self.next(app);
            ui.ctx().request_repaint();
            return;
        }
        if menu::command(ui, "Back", self.step > 0)
            .on_hover_text("Review the previous instruction and keep your edits")
            .clicked()
        {
            self.go_to(app, self.step - 1);
            ui.ctx().request_repaint();
            return;
        }
        if let Some(demo) = &mut self.demo {
            if menu::tinted_command(ui, "Skip demo", true)
                .on_hover_text("Click anywhere in the demo to try it yourself")
                .clicked()
            {
                self.demo = None;
                ui.ctx().request_repaint();
            } else if menu::command(ui, if demo.paused { "Resume" } else { "Pause" }, true)
                .on_hover_text("Pause or resume this demonstration")
                .clicked()
            {
                demo.paused = !demo.paused;
                ui.ctx().request_repaint();
            }
        }
    }
}
