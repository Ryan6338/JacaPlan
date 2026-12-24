use super::routes::LinkKey;
use crate::{menu, theme::Palette};
use eframe::egui::{self, Context, Id, Ui};
use jacaplan_core::{Command, Dependency, Link, LinkType, Plan, TaskId};

#[derive(Default)]
pub(super) struct Editor {
    pub linking: bool,
    pub source: Option<TaskId>,
    pub dragging: bool,
    draft: Option<Draft>,
}

struct Draft {
    key: LinkKey,
    original: Link,
    kind: LinkType,
    offset: String,
    error: Option<String>,
    focus: bool,
}

impl Editor {
    pub fn cancel(&mut self) -> bool {
        let active = self.linking;
        self.linking = false;
        self.clear_source();
        active
    }

    pub fn clear_source(&mut self) {
        self.source = None;
        self.dragging = false;
    }

    pub fn dialog_open(&self) -> bool {
        self.draft.is_some()
    }

    pub fn close_dialog(&mut self) {
        self.draft = None;
    }

    pub fn tools(&mut self, ui: &mut Ui, plan: &Plan, selected: Option<TaskId>, can_edit: bool) {
        if !can_edit {
            self.cancel();
            self.close_dialog();
        }
        if ui
            .add_enabled_ui(can_edit, |ui| {
                menu::check(ui, &mut self.linking, "Link tasks")
            })
            .inner
            .changed()
        {
            self.clear_source();
            ui.close();
        }
        let Some(task) = selected.filter(|_| can_edit) else {
            return;
        };
        let Some(index) = plan.index(task) else {
            return;
        };
        let incoming = plan.tasks[index]
            .predecessors
            .iter()
            .copied()
            .map(|source| (source, task));
        let outgoing = plan.tasks.iter().filter_map(|other| {
            other
                .predecessors
                .contains(&task)
                .then_some((task, other.id))
        });
        ui.collapsing("Edit dependencies for selected task", |ui| {
            egui::ScrollArea::vertical()
                .max_height(144.0)
                .show(ui, |ui| {
                    let mut any = false;
                    for key @ (source, target) in incoming.chain(outgoing) {
                        any = true;
                        let label = format!(
                            "#{source} to #{target} · {}",
                            plan.link(target, source)
                                .display_with_units(plan.work_time_units)
                        );
                        if menu::command(ui, &label, true).clicked() {
                            self.open(plan, key);
                            ui.close();
                        }
                    }
                    if !any {
                        ui.weak("This task has no dependencies.");
                    }
                });
        });
    }

    pub fn activate(&mut self, plan: &Plan, task: TaskId) -> Option<Command> {
        if let Some(source) = self.source {
            if source != task {
                self.clear_source();
                let key = (source, task);
                if current(plan, key).is_some() {
                    self.open(plan, key);
                } else {
                    return update_dependency(plan, key, Some(Link::default()));
                }
            }
        } else {
            self.source = Some(task);
        }
        None
    }

    pub fn open(&mut self, plan: &Plan, key: LinkKey) {
        let Some(link) = current(plan, key) else {
            return;
        };
        self.clear_source();
        self.draft = Some(Draft {
            key,
            original: link,
            kind: link.kind,
            offset: link
                .display_with_units(plan.work_time_units)
                .to_string()
                .chars()
                .skip(2)
                .collect(),
            error: None,
            focus: true,
        });
    }

    pub fn show_dialog(&mut self, ctx: &Context, plan: &Plan) -> Option<Command> {
        let draft = self.draft.as_mut()?;
        let (source, target) = draft.key;
        let Some(previous) = current(plan, draft.key) else {
            self.close_dialog();
            return None;
        };
        let names = |task| {
            plan.index(task)
                .map_or(String::new(), |index| plan.tasks[index].name.clone())
        };
        let unchanged = previous == draft.original;
        let mut command = None;
        let mut close = false;
        let modal = egui::Modal::new(Id::new("network-dependency")).show(ctx, |ui| {
            ui.set_min_width(340.0);
            ui.heading("Edit dependency");
            ui.label(format!("Predecessor · #{source} {}", names(source)));
            ui.label(format!("Successor · #{target} {}", names(target)));
            let label = ui.label("Dependency type");
            let choices = [
                (LinkType::FinishStart, "Finish to start"),
                (LinkType::StartStart, "Start to start"),
                (LinkType::FinishFinish, "Finish to finish"),
                (LinkType::StartFinish, "Start to finish"),
            ];
            let selected = choices
                .iter()
                .find(|&&(kind, _)| kind == draft.kind)
                .map_or("", |&(_, label)| label);
            let kind = menu::combo("network-dependency-type")
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    for (kind, label) in choices {
                        ui.selectable_value(&mut draft.kind, kind, label);
                    }
                })
                .response
                .labelled_by(label.id);
            if std::mem::take(&mut draft.focus) {
                kind.request_focus();
            }
            let offset = ui.label("Lead or lag");
            ui.add(
                egui::TextEdit::singleline(&mut draft.offset)
                    .hint_text("0")
                    .char_limit(40),
            )
            .labelled_by(offset.id);
            ui.weak("Use +2h to delay, -1d for a lead, or +50% for a percentage.");
            if !unchanged {
                ui.colored_label(
                    Palette::ui(ui).critical_text,
                    "The dependency has changed. Close and reopen it to see the latest settings.",
                );
            } else if let Some(error) = &draft.error {
                ui.colored_label(Palette::ui(ui).critical_text, error);
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui
                    .add_enabled_ui(unchanged, |ui| menu::primary(ui, "Save dependency"))
                    .inner
                    .clicked()
                {
                    match parse_link(source, draft.kind, &draft.offset, plan.work_time_units) {
                        Ok(link) if link == previous => close = true,
                        Ok(link) => command = update_dependency(plan, draft.key, Some(link)),
                        Err(error) => draft.error = Some(error),
                    }
                }
                if menu::command(ui, "Remove dependency", unchanged).clicked() {
                    command = update_dependency(plan, draft.key, None);
                }
                if menu::command(ui, "Cancel", true).clicked() {
                    close = true;
                }
            });
        });
        if close || modal.should_close() {
            self.close_dialog();
            return None;
        }
        command
    }
}

fn current(plan: &Plan, (source, target): LinkKey) -> Option<Link> {
    let task = &plan.tasks[plan.index(target)?];
    task.predecessors
        .contains(&source)
        .then(|| plan.link(target, source))
}

fn parse_link(
    source: TaskId,
    kind: LinkType,
    offset: &str,
    units: jacaplan_core::WorkTimeUnits,
) -> Result<Link, String> {
    let offset = offset.trim();
    let mut entry = format!("{source}{kind}");
    if !offset.is_empty() && offset != "0" {
        if !offset.starts_with(['+', '-']) {
            entry.push('+');
        }
        entry.push_str(offset);
    }
    Dependency::parse_with_units(&entry, units)
        .map(|dependency| dependency.link)
        .map_err(|_| "Use a duration or percentage such as +2h, -1d, or +50%.".into())
}

fn update_dependency(
    plan: &Plan,
    (source, target): LinkKey,
    link: Option<Link>,
) -> Option<Command> {
    if source == target || plan.index(source).is_none() {
        return None;
    }
    let task = &plan.tasks[plan.index(target)?];
    let mut predecessors: Vec<_> = plan.dependencies(task).collect();
    match (
        predecessors
            .iter()
            .position(|entry| entry.predecessor == source),
        link,
    ) {
        (Some(index), Some(link)) => predecessors[index].link = link,
        (Some(index), None) => {
            predecessors.remove(index);
        }
        (None, Some(link)) => predecessors.push(Dependency {
            predecessor: source,
            link,
        }),
        (None, None) => return None,
    }
    Some(Command::EditLinked {
        id: target,
        name: task.name.clone(),
        duration: None,
        predecessors,
        dates: None,
    })
}
