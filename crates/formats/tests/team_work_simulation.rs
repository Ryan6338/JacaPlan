use std::{collections::BTreeMap, path::Path};

use chrono::NaiveDate;
use jacaplan_core::{
    ActualWork, AssignmentAmount, Command, ConstraintKind, DateConstraint, Dependency, FULL_UNITS,
    NetworkDiagram, Plan, Resource, ResourceId, ResourceKind, Schedule, Session, StatusReschedule,
    TaskId, TaskProgressEdit, TaskResources, TimesheetPosting, WorkDuration,
    backlog::{Details, Edit, ItemId, Status},
    project_records::{
        AcceptanceCriterion, AcceptanceEvidence, AcceptanceOutcome, CloseoutDisposition,
        ProjectClosure, closeout_items,
    },
    report::ReportTemplate,
    server_api::TeamResource,
    team_capacity::{TeamProject, calculate_team_capacity},
};
use jacaplan_formats::{open_native, parse_native, reports::save_designed_report_pdf, save_native};

const ENGINEER: ResourceId = ResourceId(1001);
const RIG: ResourceId = ResourceId(1002);

#[test]
fn robotics_projects_from_planning_to_closeout_share_team_capacity() {
    let temporary = tempfile::tempdir().unwrap();
    let output = std::env::var_os("JACAPLAN_TEAM_SIM_OUTPUT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| temporary.path().to_owned());
    std::fs::create_dir_all(&output).unwrap();
    let atlas = Simulation::new("atlas", "Atlas mobile robot", "Integrate drive controls");
    let beacon = Simulation::new(
        "beacon",
        "Beacon inspection rover",
        "Calibrate inspection sensors",
    );
    let local = parse_native(include_bytes!("../../../examples/parallel-tracks.jplan")).unwrap();
    let bookings = |atlas: &Simulation, beacon: &Simulation| {
        calculate_team_capacity(
            vec![
                team_resource(ENGINEER, "Controls engineer"),
                team_resource(RIG, "Integration test rig"),
            ],
            vec![
                atlas.capacity_inputs(),
                beacon.capacity_inputs(),
                TeamProject {
                    id: "standalone".into(),
                    plan: local.clone(),
                    bindings: BTreeMap::new(),
                    details: true,
                },
            ],
        )
        .unwrap()
    };
    let conflict = bookings(&atlas, &beacon);
    for usage in &conflict {
        assert_eq!(usage.bookings.len(), 4);
        assert!(usage.overallocations.iter().any(|row| row.units == 20_000));
        assert!(
            usage
                .bookings
                .iter()
                .all(|row| row.project.as_deref() != Some("standalone"))
        );
    }
    let mut atlas = atlas;
    let mut beacon = beacon;
    for project in [&mut atlas, &mut beacon] {
        project.report(
            &output,
            "01-planning",
            "Planning and staffing",
            ReportTemplate::Overview,
        );
    }

    let saved_baseline = beacon.session.plan().baseline.clone();
    beacon
        .session
        .execute(Command::SetTaskRules {
            id: beacon.integration,
            constraint: Some(DateConstraint {
                kind: ConstraintKind::StartNoEarlier,
                at: date(14).and_hms_opt(8, 0, 0).unwrap(),
            }),
            deadline: None,
        })
        .unwrap();
    assert_eq!(beacon.timing(beacon.integration).start.date, date(14));
    assert_eq!(beacon.session.plan().baseline, saved_baseline);
    assert!(
        bookings(&atlas, &beacon)
            .iter()
            .all(|usage| usage.overallocations.is_empty())
    );

    for project in [&mut atlas, &mut beacon] {
        project.progress_and_carryover();
    }
    let forecast = bookings(&atlas, &beacon);
    let engineer = &forecast[0];
    assert_eq!(engineer.resource.resource.id, ENGINEER);
    assert_eq!(engineer.overallocations.len(), 2);
    for conflict in &engineer.overallocations {
        assert_eq!(conflict.start.date(), date(14));
        assert_eq!((conflict.units, conflict.capacity), (18_750, FULL_UNITS));
    }
    let atlas_actuals = atlas.session.plan().assignment_settings(atlas.integration);
    let atlas_baseline = atlas.session.plan().baseline.clone();
    atlas
        .session
        .execute(Command::SetTaskRules {
            id: atlas.retest,
            constraint: Some(DateConstraint {
                kind: ConstraintKind::StartNoEarlier,
                at: date(23).and_hms_opt(8, 0, 0).unwrap(),
            }),
            deadline: None,
        })
        .unwrap();
    assert_eq!(
        atlas.session.plan().assignment_settings(atlas.integration),
        atlas_actuals
    );
    assert_eq!(atlas.session.plan().baseline, atlas_baseline);
    assert!(
        bookings(&atlas, &beacon)
            .iter()
            .all(|usage| usage.overallocations.is_empty())
    );

    for project in [&mut atlas, &mut beacon] {
        project.report(
            &output,
            "02-progress",
            "Progress and recovery",
            ReportTemplate::WorkOverview,
        );
        project.close();
        project.report(
            &output,
            "03-closeout",
            "Acceptance closeout",
            ReportTemplate::Milestones,
        );
        let file = temporary.path().join(format!("{}.jplan", project.id));
        save_native(&file, project.session.plan()).unwrap();
        let reopened = open_native(&file).unwrap();
        assert_eq!(&reopened, project.session.plan());
        assert_eq!(
            &Schedule::calculate(&reopened).unwrap(),
            project.session.schedule()
        );
    }
}

struct Simulation {
    id: &'static str,
    session: Session,
    review: TaskId,
    integration: TaskId,
    retest: TaskId,
    acceptance: TaskId,
    aliases: BTreeMap<ResourceId, ResourceId>,
}

impl Simulation {
    fn new(id: &'static str, project: &str, integration: &str) -> Self {
        let mut session = Session::new(Plan::new(project, date(7))).unwrap();
        if id == "beacon" {
            session
                .execute(Command::SaveResource(Resource::new(
                    ResourceId(0),
                    "Local optics reviewer",
                    ResourceKind::Work,
                )))
                .unwrap();
        }
        let mut aliases = BTreeMap::new();
        for (shared, name) in [
            (ENGINEER, "Controls engineer"),
            (RIG, "Integration test rig"),
        ] {
            aliases.insert(session.next_resource_id(), shared);
            session
                .execute(Command::SaveResource(Resource::new(
                    ResourceId(0),
                    name,
                    ResourceKind::Work,
                )))
                .unwrap();
        }
        let review = session
            .execute(Command::AddLinked {
                after: None,
                name: "Readiness review".into(),
                duration: "1d".parse().unwrap(),
                predecessors: Vec::new(),
            })
            .unwrap()
            .unwrap();
        let integration = add_block(&mut session, integration, review);
        let retest = add_block(&mut session, "Retest and handoff", integration);
        let acceptance = session
            .execute(Command::AddLinked {
                after: Some(retest),
                name: "Acceptance gate".into(),
                duration: "0d".parse().unwrap(),
                predecessors: vec![dependency(retest)],
            })
            .unwrap()
            .unwrap();
        for id in [integration, retest] {
            session
                .execute(Command::SetTaskResources {
                    id,
                    settings: TaskResources {
                        assignments: aliases
                            .keys()
                            .map(|&id| (id, AssignmentAmount::WorkUnits(FULL_UNITS)))
                            .collect(),
                        ..Default::default()
                    },
                })
                .unwrap();
        }
        let engineer = aliases
            .iter()
            .find_map(|(&local, &shared)| (shared == ENGINEER).then_some(local))
            .unwrap();
        for (title, effort) in [("Run calibration sweep", 18), ("Review acceptance log", 4)] {
            session
                .execute(Command::Backlog(Edit::Add {
                    details: Details {
                        title: title.into(),
                        owner: Some(engineer),
                        remaining: Some(hours(effort)),
                        ..Default::default()
                    },
                    block: None,
                }))
                .unwrap();
        }
        session
            .execute(Command::Backlog(Edit::Reorder {
                id: ItemId(2),
                anchor: ItemId(1),
                after: false,
            }))
            .unwrap();
        session
            .execute(Command::Backlog(Edit::Assign {
                items: [ItemId(1), ItemId(2)].into(),
                block: Some(integration),
            }))
            .unwrap();
        let balance = session
            .plan()
            .backlog
            .capacity(session.plan(), session.schedule(), integration)
            .unwrap();
        assert_eq!(balance.resources[&engineer].shortfall(), hours(6).minutes());
        assert_eq!(session.plan().backlog.items()[0].id, ItemId(2));
        let network = NetworkDiagram::new(
            session.plan(),
            session.schedule(),
            &session.plan().network_layout,
        );
        assert_eq!(
            network.incoming[network.indices[&retest]][0].source,
            network.indices[&integration]
        );
        assert_eq!(
            session.schedule().rows[session.plan().index(integration).unwrap()]
                .start
                .date,
            date(8)
        );
        session
            .execute(Command::SetStatus {
                date: Some(date(7)),
                reschedule: StatusReschedule::KeepSchedule,
            })
            .unwrap();
        session.execute(Command::CaptureBaseline(date(4))).unwrap();
        Self {
            id,
            session,
            review,
            integration,
            retest,
            acceptance,
            aliases,
        }
    }

    fn timing(&self, task: TaskId) -> &jacaplan_core::Timing {
        &self.session.schedule().rows[self.session.plan().index(task).unwrap()]
    }

    fn capacity_inputs(&self) -> TeamProject {
        TeamProject {
            id: self.id.into(),
            plan: self.session.plan().clone(),
            bindings: self.aliases.clone(),
            details: true,
        }
    }

    fn progress_and_carryover(&mut self) {
        self.finish(self.review);
        let start = self.timing(self.integration).start.date;
        self.post_engineering_hours(self.integration, &[(start, 7)]);
        self.session
            .execute(Command::SetStatus {
                date: Some(start),
                reschedule: StatusReschedule::KeepSchedule,
            })
            .unwrap();
        self.session
            .execute(Command::SetTaskProgress {
                id: self.integration,
                edit: TaskProgressEdit::Percent(Some(20)),
            })
            .unwrap();
        assert_eq!(self.timing(self.integration).percent_complete, 20);
        self.update_backlog(ItemId(1), Status::Blocked, 15, 3);
        self.update_backlog(ItemId(2), Status::Done, 0, 4);
        self.session
            .execute(Command::Backlog(Edit::CarryOver {
                items: [ItemId(1)].into(),
                from: self.integration,
                to: Some(self.retest),
            }))
            .unwrap();
        let carried = self.session.plan().backlog.item(ItemId(1)).unwrap();
        assert_eq!(carried.block, Some(self.retest));
        assert_eq!(carried.history[0].completed, hours(3));
        assert_eq!(carried.history[0].source_actual, hours(7));
        assert_eq!(carried.details.remaining, Some(hours(15)));
        let completed = self.session.plan().backlog.item(ItemId(2)).unwrap();
        assert_eq!(completed.block, Some(self.integration));
    }

    fn post_engineering_hours(&mut self, task: TaskId, postings: &[(NaiveDate, u64)]) {
        let engineer = self
            .aliases
            .iter()
            .find_map(|(&local, &shared)| (shared == ENGINEER).then_some(local))
            .unwrap();
        let postings = postings
            .iter()
            .map(|&(date, worked)| TimesheetPosting {
                task,
                resource: engineer,
                date,
                work: ActualWork {
                    regular: hours(worked),
                    overtime: WorkDuration::ZERO,
                },
            })
            .collect();
        self.session
            .execute(Command::PostTimesheet(postings))
            .unwrap();
    }

    fn update_backlog(&mut self, id: ItemId, status: Status, remaining: u64, completed: u64) {
        let mut details = self
            .session
            .plan()
            .backlog
            .item(id)
            .unwrap()
            .details
            .clone();
        details.status = status;
        details.remaining = Some(hours(remaining));
        details.completed = hours(completed);
        self.session
            .execute(Command::Backlog(Edit::Update { id, details }))
            .unwrap();
    }

    fn close(&mut self) {
        self.finish(self.integration);
        let first_retest_day = self.timing(self.retest).start.date;
        let last_retest_day = self.timing(self.retest).finish.date;
        self.post_engineering_hours(self.retest, &[(first_retest_day, 8), (last_retest_day, 7)]);
        self.update_backlog(ItemId(1), Status::Done, 0, 15);
        self.finish(self.retest);
        self.finish(self.acceptance);
        let closure = ProjectClosure {
            closed_on: self.timing(self.acceptance).actual_finish.unwrap().date,
            approvers: vec!["Verification lead".into()],
            exceptions: Vec::new(),
            dispositions: closeout_items(self.session.plan(), self.session.schedule())
                .into_iter()
                .map(|(category, items)| {
                    (
                        category,
                        CloseoutDisposition {
                            owner: "Verification lead".into(),
                            rationale: "Track the remaining simulation work at handover.".into(),
                            items,
                        },
                    )
                })
                .collect(),
        };
        let mut criterion = AcceptanceCriterion {
            title: "Run-off and release checklist".into(),
            tasks: [self.acceptance].into(),
            evidence: vec![AcceptanceEvidence {
                label: "Simulated acceptance checklist".into(),
                location: "evidence/acceptance-checklist.pdf".into(),
            }],
            outcome: AcceptanceOutcome::Pending,
        };
        self.session
            .execute(Command::SaveAcceptanceCriteria(vec![criterion.clone()]))
            .unwrap();
        let close = Command::SetProjectClosure(Some(closure.clone()));
        assert!(self.session.execute(close.clone()).is_err());
        criterion.outcome = AcceptanceOutcome::Accepted;
        self.session
            .execute(Command::SaveAcceptanceCriteria(vec![criterion]))
            .unwrap();
        self.session.execute(close).unwrap();
        self.session
            .execute(Command::SetStatus {
                date: Some(closure.closed_on),
                reschedule: StatusReschedule::KeepSchedule,
            })
            .unwrap();
        assert_eq!(
            self.session.plan().project_records.closure.as_ref(),
            Some(&closure)
        );
    }

    fn finish(&mut self, task: TaskId) {
        let finish = self.timing(task).finish.datetime();
        self.session
            .execute(Command::SetTaskProgress {
                id: task,
                edit: TaskProgressEdit::FinishAndClearForecast(Some(finish)),
            })
            .unwrap();
    }

    fn report(&mut self, path: &Path, filename: &str, title: &str, template: ReportTemplate) {
        let report = template.create(format!("{} - {title}", self.session.plan().name));
        self.session
            .execute(Command::SaveReport {
                index: None,
                report,
            })
            .unwrap();
        let plan = self.session.plan();
        let path = path.join(format!("{}-{filename}.pdf", self.id));
        save_designed_report_pdf(
            &path,
            plan,
            self.session.schedule(),
            plan.reports.last().unwrap(),
        )
        .unwrap();
        assert!(std::fs::read(path).unwrap().starts_with(b"%PDF-"));
    }
}

fn add_block(session: &mut Session, title: &str, predecessor: TaskId) -> TaskId {
    session
        .execute(Command::AddTimeBlock {
            after: Some(predecessor),
            name: title.into(),
            duration: "2d".parse().unwrap(),
            predecessors: vec![dependency(predecessor)],
            start: None,
        })
        .unwrap()
        .unwrap()
}

fn dependency(predecessor: TaskId) -> Dependency {
    Dependency {
        predecessor,
        link: Default::default(),
    }
}

fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
}

fn hours(hours: u64) -> WorkDuration {
    WorkDuration::from_minutes(hours * 60)
}

fn team_resource(id: ResourceId, name: &str) -> TeamResource {
    TeamResource {
        revision: 0,
        resource: Resource::new(id, name, ResourceKind::Work),
        member: (id == ENGINEER).then_some(1),
        active: true,
        calendar: None,
    }
}
