use eframe::egui::{self, Ui};
use jacaplan_core::{
    Plan, ResourceKind,
    master::{PoolLeveling, PoolPrecedence},
    server_api::{SharedMaster, SharedPoolChange, SharedPoolEdit},
    shared_master::SharedMasterSchedule,
};

use super::{LevelingControls, format_date, precedence_label};
use crate::{menu, resource_cells::decimal_text, table, theme::Palette};

#[derive(Default)]
pub(super) struct PoolEditor {
    leveling: Option<LevelingControls>,
    baseline: Option<(String, Option<PoolLeveling>)>,
}

impl PoolEditor {
    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        master: &SharedMaster,
        schedule: Option<&SharedMasterSchedule>,
        writable: bool,
    ) -> Option<Result<SharedPoolEdit, String>> {
        ui.heading("Resource pool");
        let selected = master.pool.as_ref().map(|pool| pool.project.as_str());
        let provider = master
            .sources
            .iter()
            .find(|source| Some(source.project.as_str()) == selected);

        let mut selected = selected.map(str::to_owned);
        ui.add_enabled_ui(writable, |ui| {
            menu::combo("Shared pool project")
                .selected_text(provider.map_or("Choose a shared pool project", |entry| {
                    &entry.editor.plan.name
                }))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut selected, None, "No shared pool");
                    for entry in master
                        .sources
                        .iter()
                        .filter(|source| source.shared_resources)
                    {
                        ui.selectable_value(
                            &mut selected,
                            Some(entry.project.clone()),
                            &entry.editor.plan.name,
                        );
                    }
                });
        });

        if writable && selected.as_deref() != provider.map(|provider| provider.project.as_str()) {
            return Some(Ok(SharedPoolEdit {
                expected_revision: master.revision,
                change: SharedPoolChange::Choose { project: selected },
            }));
        }
        let Some((pool, provider)) = master.pool.as_ref().zip(provider) else {
            self.leveling = None;
            self.baseline = None;
            ui.weak("Enable Share resource pool on a linked project to make it available here.");
            return None;
        };

        let new_baseline = Some((pool.project.clone(), pool.leveling.clone()));
        if self.baseline != new_baseline {
            self.leveling = Some(LevelingControls::new(pool.leveling.as_ref()));
            self.baseline = new_baseline;
        }
        if let Some(leveling) = &mut self.leveling
            && let Some(change) =
                leveling_controls(ui, leveling, pool.leveling.is_some(), schedule, writable)
        {
            return Some(change.map(|change| SharedPoolEdit {
                expected_revision: master.revision,
                change,
            }));
        }
        let mut change = None;
        egui::ScrollArea::both()
            .id_salt("hosted-master-pool")
            .show(ui, |ui| {
                resource_table(ui, &provider.editor.plan);
                ui.separator();
                let own_project = master
                    .own_editor
                    .as_ref()
                    .map(|editor| (&master.project.id, editor));
                let linked_projects = master
                    .sources
                    .iter()
                    .filter(|source| source.project != pool.project)
                    .map(|source| (&source.project, &source.editor));
                for (project, editor) in own_project
                    .into_iter()
                    .chain(linked_projects)
                    .filter(|(_, editor)| editor.access.resources.read)
                {
                    let current = pool.sources.get(project).cloned().unwrap_or_default();
                    let mut edited = current.clone();
                    egui::CollapsingHeader::new(&editor.plan.name)
                        .id_salt(project)
                        .show(ui, |ui| {
                            ui.add_enabled_ui(writable, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label("Leveling priority");
                                    ui.add(
                                        egui::DragValue::new(&mut edited.priority).range(0..=1000),
                                    );
                                    menu::combo("Resource settings")
                                        .selected_text(precedence_label(edited.sharing.precedence))
                                        .show_ui(ui, |ui| {
                                            for value in
                                                [PoolPrecedence::Pool, PoolPrecedence::Sharer]
                                            {
                                                ui.selectable_value(
                                                    &mut edited.sharing.precedence,
                                                    value,
                                                    precedence_label(value),
                                                );
                                            }
                                        });
                                });
                                bindings(
                                    ui,
                                    project,
                                    &editor.plan,
                                    &provider.editor.plan,
                                    &mut edited.sharing.bindings,
                                );
                            });
                        });
                    if edited != current {
                        change = Some(SharedPoolChange::Configure {
                            project: project.clone(),
                            source: edited,
                        });
                    }
                }
                if let Some(schedule) = schedule {
                    bookings(ui, master, schedule);
                }
            });
        change.map(|change| {
            Ok(SharedPoolEdit {
                expected_revision: master.revision,
                change,
            })
        })
    }
}

pub(super) fn resource_table(ui: &mut Ui, plan: &Plan) {
    if plan.resources.pool.is_empty() {
        ui.label("No resources in this pool.");
        return;
    }
    let columns = [
        ("Resource", 230.0),
        ("Type", 88.0),
        ("Group", 144.0),
        ("Max units", 88.0),
    ];
    let rows: Vec<_> = plan.resources.pool.values().collect();
    table::show(
        ui,
        "shared-pool-resources",
        &columns,
        &rows,
        |resource| resource.id,
        f32::INFINITY,
        |row, resource| {
            row.text(&resource.name);
            row.text(resource.kind.to_string());
            row.text(&resource.group);
            row.text(if resource.kind == ResourceKind::Work {
                format!("{}%", decimal_text(resource.max_units.into(), 2))
            } else {
                "—".into()
            });
        },
    );
}

fn bindings(
    ui: &mut Ui,
    project: &str,
    source: &Plan,
    provider: &Plan,
    bindings: &mut std::collections::BTreeMap<jacaplan_core::ResourceId, jacaplan_core::ResourceId>,
) {
    let local = &source.resources.pool;
    let shared = &provider.resources.pool;
    if !local.is_empty() {
        let columns = [
            ("Project resource", 230.0),
            ("Type", 88.0),
            ("Pool resource", 230.0),
        ];
        let rows: Vec<_> = local.values().collect();
        let paste = table::show(
            ui,
            ("pool-bindings", project),
            &columns,
            &rows,
            |resource| resource.id,
            f32::INFINITY,
            |row, resource| {
                let id = resource.id;
                let mut selected = bindings.get(&id).copied();
                let resource_label = row.text(&resource.name);
                row.text(resource.kind.to_string());
                let value = selected
                    .and_then(|id| shared.get(&id))
                    .map_or("Local resource", |resource| &resource.name);
                row.control(value, |ui, cell| {
                    menu::combo(("bind-resource", project, id.0))
                        .width(ui.available_width())
                        .truncate()
                        .selected_text(
                            selected
                                .and_then(|id| shared.get(&id))
                                .map_or("Local resource", |resource| &resource.name),
                        )
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut selected, None, "Local resource");
                            for (&shared_id, shared_resource) in
                                shared.iter().filter(|(shared_id, shared_resource)| {
                                    shared_resource.kind == resource.kind
                                        && !bindings.iter().any(|(local_id, mapped)| {
                                            *local_id != id && *mapped == **shared_id
                                        })
                                })
                            {
                                ui.selectable_value(
                                    &mut selected,
                                    Some(shared_id),
                                    &shared_resource.name,
                                );
                            }
                        })
                        .response
                        .labelled_by(cell.id)
                        .labelled_by(resource_label.id)
                });
                match selected {
                    Some(shared) => {
                        bindings.insert(id, shared);
                    }
                    None => {
                        bindings.remove(&id);
                    }
                }
            },
        );
        if ui.is_enabled() {
            table::apply_paste(ui, ("pool-bindings", project), paste, |paste| {
                let mut proposed = bindings.clone();
                for (position @ (row, column), text) in paste.cells() {
                    let locate = |error| crate::table_keys::location(position, error);
                    let resource = rows
                        .get(row)
                        .ok_or_else(|| locate("The paste exceeds this table."))?;
                    match column {
                        0 if text.is_empty() || text == resource.name => {}
                        1 if text.is_empty() || text == resource.kind.to_string() => {}
                        2 if text.trim().is_empty()
                            || text.eq_ignore_ascii_case("Local resource") =>
                        {
                            proposed.remove(&resource.id);
                        }
                        2 => {
                            let mut matches = shared.values().filter(|shared| {
                                shared.kind == resource.kind
                                    && (shared.name.eq_ignore_ascii_case(text.trim())
                                        || text.trim().strip_prefix('#').is_some_and(|value| {
                                            value.parse::<u32>().ok() == Some(shared.id.0)
                                        }))
                            });
                            let mapped = matches.next().ok_or_else(|| {
                                locate("Choose a pool resource of the same type.")
                            })?;
                            if matches.next().is_some() {
                                return Err(locate(
                                    "This pool resource name is ambiguous. Use its #ID.",
                                ));
                            }
                            proposed.insert(resource.id, mapped.id);
                        }
                        _ => return Err(locate("This cell is read-only.")),
                    }
                }
                let mut seen = std::collections::BTreeSet::new();
                if proposed.values().any(|id| !seen.insert(id)) {
                    return Err(
                        "Each pool resource can be mapped only once in this project.".into(),
                    );
                }
                *bindings = proposed;
                Ok(())
            });
        }
    } else {
        ui.weak("No resources in this project.");
    }
    bindings.retain(|local_id, shared_id| {
        if local.contains_key(local_id) && shared.contains_key(shared_id) {
            return true;
        }
        !menu::command(
            ui,
            &format!(
                "Remove unavailable mapping · #{} → #{}",
                local_id.0, shared_id.0
            ),
            true,
        )
        .clicked()
    });
}

fn leveling_controls(
    ui: &mut Ui,
    input: &mut LevelingControls,
    active: bool,
    schedule: Option<&SharedMasterSchedule>,
    writable: bool,
) -> Option<Result<SharedPoolChange, String>> {
    let mut change = None;
    ui.horizontal_wrapped(|ui| {
        ui.label("Level shared resources");
        ui.add_enabled_ui(writable, |ui| {
            ui.checkbox(&mut input.options.within_slack, "Within slack");
            ui.checkbox(&mut input.options.split, "Allow splits");
            ui.checkbox(
                &mut input.options.independent,
                "Adjust assignments independently",
            );
            for (label, date) in [("From", &mut input.from), ("Through", &mut input.through)] {
                ui.label(label);
                ui.add(
                    egui::TextEdit::singleline(date)
                        .desired_width(90.0)
                        .hint_text("YYYY-MM-DD"),
                );
            }
        });
        let has_resources = schedule.is_some_and(|schedule| !schedule.shared_resources.is_empty());
        if menu::command(ui, "Level pool", writable && has_resources).clicked() {
            change = Some(
                input
                    .parse()
                    .map(|options| SharedPoolChange::Level {
                        options: Some(options),
                    })
                    .map_err(str::to_owned),
            );
        }
        if menu::command(ui, "Clear leveling", writable && active).clicked() {
            change = Some(Ok(SharedPoolChange::Level { options: None }));
        }
    });
    change
}

fn bookings(ui: &mut Ui, master: &SharedMaster, schedule: &SharedMasterSchedule) {
    ui.separator();
    ui.heading("Shared bookings");
    ui.weak("Bookings from projects whose schedules you can read");
    for resource in &schedule.shared_resources {
        ui.collapsing(
            format!("{} · {} bookings", resource.name, resource.bookings.len()),
            |ui| {
                for conflict in &resource.overallocations {
                    ui.colored_label(
                        Palette::ui(ui).critical_text,
                        format!(
                            "{} → {} · {:.2}% assigned / {:.2}% available",
                            format_date(Some(conflict.start)),
                            format_date(Some(conflict.finish)),
                            conflict.units as f64 / 100.0,
                            f64::from(conflict.capacity) / 100.0,
                        ),
                    );
                }
                for booking in &resource.bookings {
                    let label = schedule
                        .project_ids
                        .get(&booking.task.project)
                        .and_then(|id| {
                            if id == &master.project.id {
                                master.own_editor.as_ref()
                            } else {
                                master
                                    .sources
                                    .iter()
                                    .find(|source| source.project == *id)
                                    .map(|source| &source.editor)
                            }
                        })
                        .and_then(|editor| {
                            let plan = &editor.plan;
                            let task = plan.tasks.get(plan.index(booking.task.task)?)?;
                            Some(format!("{} · {}", plan.name, task.name))
                        })
                        .unwrap_or_else(|| format!("Task #{}", booking.task.task));
                    ui.label(format!(
                        "{label} · {} → {} · {}",
                        format_date(Some(booking.start)),
                        format_date(Some(booking.finish)),
                        booking.work,
                    ));
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::{CentralPanel, Context, RawInput, Rect, Shape, pos2};
    use jacaplan_core::{Resource, ResourceId};

    #[test]
    fn shared_pool_resources_line_up_under_their_column_headers() {
        let mut plan = Plan::new("Resource pool", Default::default());
        let mut resource = Resource::new(ResourceId(1), "Planner", ResourceKind::Work);
        resource.group = "Delivery".into();
        plan.resources.pool.insert(resource.id, resource);
        let output = Context::default().run(
            RawInput {
                screen_rect: Some(Rect::from_min_max(pos2(0.0, 0.0), pos2(800.0, 600.0))),
                ..Default::default()
            },
            |ctx| {
                CentralPanel::default().show(ctx, |ui| resource_table(ui, &plan));
            },
        );
        let position = |label| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    Shape::Text(text) if text.galley.job.text == label => Some(text.pos),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("Missing table cell {label}"))
        };
        for (header, value) in [
            ("Resource", "Planner"),
            ("Type", "Work"),
            ("Group", "Delivery"),
            ("Max units", "100.00%"),
        ] {
            let header = position(header);
            let value = position(value);
            assert!((header.x - value.x).abs() < 1.0);
            assert!(header.y < value.y);
        }
    }
}
