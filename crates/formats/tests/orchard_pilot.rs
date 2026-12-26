use jacaplan_core::{TaskId, backlog::Status, procurement::ItemId};
use jacaplan_formats::{parse_native_session, reports::designed_report_pdf};

const SAMPLE: &[u8] = include_bytes!("../../../examples/orchard-pilot.jplan");

#[test]
fn the_camera_purchase_explains_the_delayed_integration_start() {
    use jacaplan_core::{Command, TaskDuration, procurement::Edit};

    let mut session = parse_native_session(SAMPLE).unwrap();
    let camera = ItemId(10);
    let integration = session.plan().index(TaskId(19)).unwrap();
    let original_start = session.schedule().rows[integration].start;
    let item = session.plan().procurement.index(camera).unwrap();
    let mut details = session.plan().procurement.items()[item].details.clone();
    details.lead_time =
        TaskDuration::parse_task_entry("47ed?", session.plan().work_time_units).unwrap();
    session
        .execute(Command::Procurement(Edit::Update {
            id: camera,
            details,
        }))
        .unwrap();

    let timing = &session.schedule().rows[integration];
    assert!(timing.start > original_start);
    let explanation = session.plan().explain_start(timing);
    assert!(explanation.contains("Survey camera"), "{explanation}");
    assert!(
        explanation.contains("purchase availability"),
        "{explanation}"
    );
    assert!(!explanation.contains("Sprint 2"), "{explanation}");
}

#[test]
fn orchard_pilot_opens_at_the_mid_project_review() {
    assert_eq!(
        SAMPLE,
        include_bytes!("../../../manual/src/samples/orchard-pilot.jplan")
    );
    let session = parse_native_session(SAMPLE).unwrap();
    let plan = session.plan();
    let schedule = session.schedule();
    let status = plan.resources.status_date.unwrap();
    assert_eq!(status.to_string(), "2026-12-16");
    let baseline = plan.baseline.as_ref().unwrap();
    assert!(baseline.saved_on.unwrap() < plan.start && plan.start < status);
    assert!(baseline.finish.unwrap() < schedule.finish.unwrap().datetime());
    assert_eq!(plan.resources.pool.len(), 4);
    assert!(schedule.resources.overallocations.is_empty());
    assert!(
        schedule.resources.actual_cost > 0
            && schedule.resources.actual_cost < schedule.resources.total_cost
    );

    let purchases = &schedule.procurement;
    assert_eq!(plan.procurement.items().len(), 26);
    let costs = purchases.total_costs;
    assert!(costs.scheduled.cents > 0 && costs.committed.cents > 0 && costs.actual.cents > 0);
    assert!(costs.forecast().cents > baseline.procurement.as_ref().unwrap().total.cents);
    let camera = ItemId(10);
    let integration = TaskId(19);
    assert!(plan.procurement.required_for(integration).contains(&camera));
    assert!(
        purchases.available[&camera].datetime()
            <= schedule.rows[plan.index(integration).unwrap()]
                .start
                .datetime()
    );
    let risk = &plan.schedule_risk;
    assert!(risk.purchases.contains_key(&camera) && !risk.prices.is_empty());
    let run = &risk
        .current(plan)
        .expect("saved forecast must match the example")
        .simulation;
    assert!(run.task_finishes.contains_key(&integration));
    assert!(run.purchases.contains_key(&camera));
    assert_eq!(run.finish.completed, 500);

    assert_eq!(plan.backlog.blocks().len(), 3);
    for state in Status::ALL {
        assert!(
            plan.backlog
                .items()
                .iter()
                .any(|item| item.details.status == *state)
        );
    }
    let sprint = plan.backlog.capacity(plan, schedule, TaskId(18)).unwrap();
    assert_eq!(sprint.total.actual_minutes, 88 * 60);
    assert_eq!(sprint.total.demand_minutes, 24 * 60);
    assert_eq!(sprint.total.shortfall(), 0);
    assert_eq!(plan.reports.len(), 7);
    for report in &plan.reports {
        let pdf = designed_report_pdf(plan, schedule, report).unwrap();
        assert!(pdf.starts_with(b"%PDF-"));
    }
}
