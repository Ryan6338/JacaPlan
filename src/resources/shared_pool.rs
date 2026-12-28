use std::{collections::BTreeMap, sync::mpsc};

use eframe::egui::Ui;
use jacaplan_core::{
    Resource, ResourceKind,
    server_api::{PoolResourceKey, PoolResourceOption},
};

use crate::{
    server_client::{METHOD_UNAVAILABLE, PROJECT_UNAVAILABLE},
    workspace::{Workspace, poll},
};

#[derive(Default)]
pub(super) struct Picker {
    request: Option<mpsc::Receiver<Result<Vec<PoolResourceOption>, String>>>,
    catalog: Option<Result<Vec<PoolResourceOption>, String>>,
    selected: BTreeMap<PoolResourceKey, PoolResourceOption>,
    pub(super) saving: bool,
    pub(super) save_error: Option<String>,
}

impl Picker {
    pub(super) fn update(&mut self, ui: &Ui, workspace: &Workspace) {
        if let Some(result) = poll(&mut self.request) {
            self.catalog = Some(match result {
                Err(error)
                    if matches!(error.as_str(), PROJECT_UNAVAILABLE | METHOD_UNAVAILABLE) =>
                {
                    Ok(Vec::new())
                }
                result => result,
            });
        }
        if self.request.is_none() && self.catalog.is_none() {
            self.request = Some(workspace.load_pool_resources(ui.ctx()));
        }
    }

    pub(super) fn has_selected_work(&self) -> bool {
        self.selected
            .values()
            .any(|resource| resource.kind == ResourceKind::Work && !resource.facility)
    }

    pub(super) fn has_selection(&self) -> bool {
        !self.selected.is_empty()
    }

    pub(super) fn selection(&self) -> Vec<PoolResourceKey> {
        self.selected.keys().cloned().collect()
    }

    pub(super) fn catalog_empty(&self) -> bool {
        matches!(&self.catalog, Some(Ok(resources)) if resources.is_empty())
    }

    pub(super) fn choices<'a>(
        &mut self,
        ui: &mut Ui,
        local: &[&'a Resource],
    ) -> Option<&'a Resource> {
        use crate::table::resource_picker::{Choice, search};
        enum Source<'a, 'b> {
            Local(&'a Resource),
            Shared(&'b PoolResourceOption),
        }
        let mut options: Vec<_> = local
            .iter()
            .map(|&r| Choice::resource(r, Source::Local(r)))
            .collect();
        match &self.catalog {
            Some(Ok(resources)) => {
                let candidates = resources
                    .iter()
                    .filter(|resource| !self.selected.contains_key(&resource.key));
                if resources.is_empty() {
                    ui.weak("No shared resources available.");
                }
                options
                    .extend(candidates.map(|r| Choice::new(resource_label(r), Source::Shared(r))));
            }
            Some(Err(error)) => {
                ui.label("Shared resources could not be loaded.");
                ui.weak(error);
                if ui.button("Retry loading shared resources").clicked() {
                    self.catalog = None;
                    return None;
                }
            }
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Loading shared resources");
                });
            }
        }
        match search(ui, options)? {
            Source::Local(resource) => Some(resource),
            Source::Shared(resource) => {
                self.selected.insert(resource.key.clone(), resource.clone());
                self.save_error = None;
                None
            }
        }
    }

    pub(super) fn show_selections(&mut self, ui: &mut Ui) {
        if self.has_selection() {
            ui.strong("Pending shared resource changes");
        }
        self.selected.retain(|key, resource| {
            ui.push_id(key, |ui| {
                ui.horizontal(|ui| {
                    ui.label(resource_label(resource));
                    !ui.button("Remove")
                        .on_hover_text(format!("Remove {}", resource.name))
                        .clicked()
                })
                .inner
            })
            .inner
        });
    }
}

fn resource_label(resource: &PoolResourceOption) -> String {
    if resource.facility {
        format!(
            "{} · {} · Link for reservations",
            resource.name, resource.pool_name
        )
    } else {
        format!("{} · {}", resource.name, resource.pool_name)
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::{Context, FullOutput, Shape};
    use jacaplan_core::{
        AssignmentAmount, Command, Resource, ResourceId, ResourceKind, Session, TaskId,
        server_api::{
            EditorSnapshot, PoolAssignmentEdit, PoolResourceKey, PoolResourceOption, ProjectAccess,
        },
    };

    use crate::{
        App,
        tests::{click_label, frame, json_body, workspace_http_fixture},
    };

    #[test]
    fn pool_assignments_stage_and_retry_in_the_ordinary_assignment_dialog() {
        exercise_pool_assignment("1", "3", "Team Resource Pool", ProjectAccess::OWNER);
    }

    #[test]
    fn workspace_team_assignments_are_available_without_project_links_access() {
        exercise_pool_assignment(
            "team",
            "team",
            "Team pool",
            ProjectAccess {
                links: Default::default(),
                ..ProjectAccess::OWNER
            },
        );
    }

    #[test]
    fn empty_shared_catalog_points_to_the_team_pool() {
        let ctx = Context::default();
        crate::configure(&ctx);
        let mut app = crate::tests::example_app();
        let snapshot = EditorSnapshot {
            revision: 1,
            access: ProjectAccess::OWNER,
            plan: app.session.plan().clone(),
        };
        let (connection, server) = workspace_http_fixture([(
            "GET",
            "/v1/projects/1/pool-resources",
            "200 OK",
            json_body(&Vec::<PoolResourceOption>::new()),
        )]);
        app.open_workspace(&ctx, connection, snapshot);
        app.workspace.as_mut().unwrap().defer_test_heartbeat();
        app.open_assignments(TaskId(2));
        frame(&mut app, &ctx, vec![]);
        click_label(&mut app, &ctx, "+ Assign resource");
        server.join().unwrap();
        let message =
            "No resources are available. Ask an administrator to add a resource to the team pool.";
        let renders_guidance = (0..150).any(|_| {
            let output = frame(&mut app, &ctx, vec![]);
            let visible = output.shapes.iter().any(
                |item| matches!(&item.shape, Shape::Text(shape) if shape.galley.job.text == message),
            );
            if !visible {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            visible
        });
        assert!(renders_guidance);
    }

    fn exercise_pool_assignment(
        master: &str,
        provider: &str,
        pool_name: &str,
        access: ProjectAccess,
    ) {
        let ctx = Context::default();
        crate::configure(&ctx);
        let mut app = crate::tests::example_app();
        assert!(app.command(Command::SaveResource(Resource::new(
            ResourceId(0),
            "Local operator",
            ResourceKind::Work,
        ))));
        let base = app.session.plan().clone();
        app.saved = base.clone();
        let local = *base.resources.pool.keys().next().unwrap();
        let task = TaskId(2);
        let option = PoolResourceOption {
            facility: false,
            key: PoolResourceKey {
                master: master.into(),
                provider: provider.into(),
                resource: ResourceId(7),
            },
            pool_name: pool_name.into(),
            name: "Casey".into(),
            kind: ResourceKind::Work,
        };

        let mut expected = Session::new(base.clone()).unwrap();
        expected
            .execute(Command::SaveResource(Resource::new(
                ResourceId(0),
                &option.name,
                option.kind,
            )))
            .unwrap();
        let pooled = *expected.plan().resources.pool.keys().next_back().unwrap();
        let mut settings = base.assignment_settings(task);
        for resource in [local, pooled] {
            settings
                .assignments
                .insert(resource, AssignmentAmount::WorkUnits(10_000));
        }
        expected
            .execute(Command::SetTaskResources { id: task, settings })
            .unwrap();
        let initial = EditorSnapshot {
            revision: 1,
            access,
            plan: base.clone(),
        };
        let saved = EditorSnapshot {
            revision: 2,
            plan: expected.plan().clone(),
            ..initial.clone()
        };
        let (connection, server) = workspace_http_fixture([
            (
                "GET",
                "/v1/projects/1/pool-resources",
                "200 OK",
                json_body(&vec![option.clone()]),
            ),
            (
                "PUT",
                "/v1/projects/1/pool-resources",
                "503 Service Unavailable",
                vec![],
            ),
            (
                "PUT",
                "/v1/projects/1/pool-resources",
                "200 OK",
                json_body(&saved),
            ),
        ]);
        app.open_workspace(&ctx, connection, initial);
        app.workspace.as_mut().unwrap().defer_test_heartbeat();
        app.open_assignments(task);

        let has_text = |output: &FullOutput, text| {
            output.shapes.iter().any(
                |item| matches!(&item.shape, Shape::Text(shape) if shape.galley.job.text == text),
            )
        };
        let wait_for = |app: &mut App, condition: &dyn Fn(&App, &FullOutput) -> bool| {
            for _ in 0..150 {
                let output = frame(app, &ctx, vec![]);
                if condition(app, &output) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("the shared assignment dialog did not reach the expected state");
        };
        wait_for(&mut app, &|_, output| has_text(output, "+ Assign resource"));
        click_label(&mut app, &ctx, "+ Assign resource");
        click_label(&mut app, &ctx, "Local operator");
        click_label(&mut app, &ctx, "+ Assign resource");
        let option_label = format!("Casey · {pool_name}");
        wait_for(&mut app, &|_, output| has_text(output, &option_label));
        click_label(&mut app, &ctx, &option_label);
        assert_eq!(app.session.plan(), &base);
        click_label(&mut app, &ctx, "Save changes");
        wait_for(&mut app, &|_, output| {
            has_text(output, crate::server_client::SERVER_TEMPORARILY_UNAVAILABLE)
        });
        assert_eq!(app.session.plan(), &base);
        click_label(&mut app, &ctx, "Save changes");
        wait_for(&mut app, &|app, _| app.resource_view.dialog.is_none());
        assert_eq!(app.session.plan(), &saved.plan);
        let requests = server.join().unwrap();
        assert_eq!(requests[1], requests[2]);
        let mut local_edit = Session::new(base.clone()).unwrap();
        let mut settings = base.assignment_settings(task);
        settings
            .assignments
            .insert(local, AssignmentAmount::WorkUnits(10_000));
        local_edit
            .execute(Command::SetTaskResources { id: task, settings })
            .unwrap();
        assert_eq!(
            requests[1],
            json_body(&PoolAssignmentEdit {
                edit: jacaplan_core::server_api::EditorEdit {
                    base,
                    edited: local_edit.plan().clone()
                },
                task,
                resources: vec![option.key],
            })
        );
    }
}
