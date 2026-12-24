mod support;
use support::sample;

use jacaplan_core::{
    AssignmentAmount, Command, CustomColumn, CustomFieldId, CustomValue, FieldDefinition,
    FieldKind, FieldScope, GanttView, Resource, ResourceId, ResourceKind, Session, TaskId,
};
use jacaplan_formats::{mspdi, open_native, reports, save_native};
use std::{collections::BTreeSet, fs};

fn save_field(
    session: &mut Session,
    scope: FieldScope,
    kind: FieldKind,
    name: &str,
    lookup: &[&str],
    default: Option<&str>,
) -> CustomFieldId {
    let field = session.plan().available_custom_field(scope, kind).unwrap();
    session
        .execute(Command::SaveCustomField {
            field,
            definition: Some(FieldDefinition {
                name: name.into(),
                restricted: !lookup.is_empty(),
                lookup: lookup
                    .iter()
                    .map(|text| kind.parse(text).unwrap().unwrap())
                    .collect(),
                default: default.and_then(|text| kind.parse(text).unwrap()),
                ..Default::default()
            }),
        })
        .unwrap();
    field
}

fn set_value(session: &mut Session, field: CustomFieldId, row: u32, text: &str) {
    let value = session.plan().parse_custom_value(field, text).unwrap();
    session
        .execute(Command::SetCustomFieldValue { field, row, value })
        .unwrap();
}

#[test]
fn typed_task_and_resource_fields_round_trip_in_native_and_project_xml() {
    let mut session = sample();
    let id = session.next_resource_id();
    session
        .execute(Command::SaveResource(Resource::new(
            jacaplan_core::ResourceId(0),
            "Assembly crew",
            ResourceKind::Work,
        )))
        .unwrap();
    let values = [
        (FieldKind::Text, "Gate", "  R&D <pending>  "),
        (FieldKind::Number, "Score", "1.75"),
        (FieldKind::Flag, "Approved", "No"),
        (FieldKind::Date, "Review by", "2026-02-03 14:30"),
        (FieldKind::Start, "Proposed start", "2026-02-04 09:30"),
        (FieldKind::Finish, "Proposed finish", "2026-02-05"),
        (FieldKind::Duration, "Time to allow", "12eh"),
        (FieldKind::Cost, "Adjustment", "-12.34"),
    ];
    for (kind, name, value) in values {
        let field = save_field(&mut session, FieldScope::Task, kind, name, &[], None);
        set_value(&mut session, field, 2, value);
    }
    let date_list = save_field(
        &mut session,
        FieldScope::Task,
        FieldKind::Date,
        "Acceptable dates",
        &["2026-02-07 08:00", "2026-02-10 14:30"],
        Some("2026-02-10 14:30"),
    );
    set_value(&mut session, date_list, 2, "2026-02-07 08:00");
    let gate = CustomFieldId(188743731);
    set_value(&mut session, gate, 0, "Project summary tag");
    let location = save_field(
        &mut session,
        FieldScope::Resource,
        FieldKind::Text,
        "Location",
        &["Adelaide", "Brisbane"],
        Some("Brisbane"),
    );
    set_value(&mut session, location, id.0, "Adelaide");
    assert_eq!(location, CustomFieldId(205520904));
    assert_eq!(
        session.plan().custom_value(location, id.0),
        Some(&CustomValue::Text("Adelaide".into()))
    );
    session
        .execute(Command::SaveGanttView {
            name: "Delivery".into(),
            view: Some(GanttView {
                search: "R&D".into(),
                custom_columns: vec![CustomColumn {
                    field: gate,
                    width: 188,
                }],
                ..Default::default()
            }),
        })
        .unwrap();
    let plan = session.plan();
    assert_eq!(
        plan.gantt_views["Delivery"].rows(plan, session.schedule(), &BTreeSet::new(), plan.start),
        [0, 1]
    );

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("custom.jplan");
    save_native(&path, plan).unwrap();
    let native: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(native["version"], jacaplan_formats::NATIVE_VERSION);
    assert_eq!(open_native(&path).unwrap(), *plan);
    let xml = mspdi::export(plan).unwrap();
    assert!(xml.contains("<FieldName>Text1</FieldName>\n      <Alias>Gate</Alias>"));
    assert!(xml.contains("<Value>  R&amp;D &lt;pending&gt;  </Value>"));
    assert_eq!(
        mspdi::parse(&xml).unwrap().custom_fields,
        plan.custom_fields
    );
}

#[test]
fn lookup_validation_bulk_edits_and_row_deletion_preserve_plan_consistency() {
    let mut session = sample();
    let field = save_field(
        &mut session,
        FieldScope::Task,
        FieldKind::Text,
        "Review state",
        &["Ready", "Pending"],
        Some("Pending"),
    );
    let before = session.plan().clone();
    let ready = CustomValue::Text("Ready".into());
    let batch = [
        Command::SetCustomFieldValue {
            field,
            row: 2,
            value: Some(ready.clone()),
        },
        Command::SetCustomFieldValue {
            field,
            row: 3,
            value: Some(CustomValue::Text("Pending review".into())),
        },
    ];
    assert!(session.execute(Command::Batch(batch.to_vec())).is_err());
    assert_eq!(session.plan(), &before);
    assert_eq!(
        session.plan().custom_value(field, 2).unwrap().to_string(),
        "Pending"
    );
    session.execute(batch[0].clone()).unwrap();
    assert_eq!(session.plan().custom_value(field, 2), Some(&ready));
    session.execute(Command::Remove(TaskId(2))).unwrap();
    assert!(!session.plan().custom_fields[&field].values.contains_key(&2));
    session.execute(Command::Undo).unwrap();
    assert_eq!(session.plan().custom_value(field, 2), Some(&ready));
}

#[test]
fn csv_reports_include_custom_values_and_keep_user_text_inert() {
    let mut session = sample();
    let id = session.next_resource_id();
    session
        .execute(Command::SaveResource(Resource::new(
            jacaplan_core::ResourceId(0),
            "Assembly crew",
            ResourceKind::Work,
        )))
        .unwrap();
    let mut settings = session.plan().assignment_settings(TaskId(2));
    settings
        .assignments
        .insert(id, AssignmentAmount::WorkUnits(10000));
    session
        .execute(Command::SetTaskResources {
            id: TaskId(2),
            settings,
        })
        .unwrap();

    let field = save_field(
        &mut session,
        FieldScope::Task,
        FieldKind::Text,
        "Gate",
        &[],
        None,
    );
    set_value(&mut session, field, 2, "=1+2");
    let field = save_field(
        &mut session,
        FieldScope::Resource,
        FieldKind::Text,
        "Location",
        &[],
        Some("Brisbane"),
    );
    assert_eq!(
        session
            .plan()
            .custom_value(field, id.0)
            .unwrap()
            .to_string(),
        "Brisbane"
    );
    let tasks = reports::csv(
        session.plan(),
        session.schedule(),
        reports::CsvReport::Tasks,
    );
    assert!(tasks.lines().next().unwrap().ends_with(",Gate"));
    assert!(tasks.contains(",'=1+2"));
    let usage = reports::csv(
        session.plan(),
        session.schedule(),
        reports::CsvReport::ResourceUsage,
    );
    assert!(usage.lines().next().unwrap().ends_with(",Location"));
    assert!(
        usage
            .lines()
            .skip(1)
            .all(|line| line.ends_with(",Brisbane"))
    );
    assert!(usage.lines().count() > 1);
}

#[test]
fn project_xml_imports_flat_lookup_values_referenced_by_guid() {
    use std::fmt::Write;
    let mut source = include_str!("../../../examples/parallel-tracks.xml").to_owned();
    let project_fields = r#"
  <OutlineCodes>
    <OutlineCode>
      <Guid>AA000000-0000-0000-0000-000000000000</Guid>
      <Values>
        <Value>
          <ValueID>1</ValueID><FieldGUID>AA000000-0000-0000-0000-000000000001</FieldGUID>
          <ParentValueID>0</ParentValueID><Type>21</Type><Value>Pending</Value>
        </Value>
        <Value>
          <ValueID>2</ValueID><FieldGUID>AA000000-0000-0000-0000-000000000002</FieldGUID>
          <ParentValueID>0</ParentValueID><Type>21</Type><Value>Ready</Value>
        </Value>
      </Values>
      <OnlyTableValuesAllowed>1</OnlyTableValuesAllowed>
    </OutlineCode>
  </OutlineCodes>
  <ExtendedAttributes>
    <ExtendedAttribute>
      <FieldID>188743731</FieldID><FieldName>Text1</FieldName><Alias>Gate</Alias>
      <Ltuid>aa000000-0000-0000-0000-000000000000</Ltuid>
      <DefaultGuid>AA000000-0000-0000-0000-000000000001</DefaultGuid>
    </ExtendedAttribute>
  </ExtendedAttributes>
"#;
    source.insert_str(source.find("  <Calendars>").unwrap(), project_fields);
    let task = source.find("<UID>2</UID>").unwrap();
    let end = task + source[task..].find("</Task>").unwrap();
    let mut attribute = String::new();
    writeln!(attribute, "<ExtendedAttribute><FieldID>188743731</FieldID><ValueGUID>aa000000-0000-0000-0000-000000000002</ValueGUID></ExtendedAttribute>").unwrap();
    source.insert_str(end, &attribute);
    let project = mspdi::parse(&source).unwrap();
    let field = CustomFieldId(188743731);
    assert!(project.custom_fields[&field].definition.restricted);
    assert_eq!(project.custom_value(field, 2).unwrap().to_string(), "Ready");
    assert_eq!(
        project.custom_value(field, 3).unwrap().to_string(),
        "Pending"
    );
    let xml = mspdi::export(&project).unwrap();
    assert_eq!(
        mspdi::parse(&xml).unwrap().custom_fields,
        project.custom_fields
    );
}

#[test]
fn summary_rollups_recalculate_nested_values_and_round_trip_the_inputs() {
    use jacaplan_core::{FieldRollup, Plan, Schedule};

    let mut session =
        Session::new(Plan::new("Nested work", "2026-01-05".parse().unwrap())).unwrap();
    for name in [
        "Phase",
        "Preparation",
        "Design",
        "Build",
        "Deliver",
        "Inactive work",
    ] {
        session
            .execute(Command::Add {
                after: None,
                name: name.into(),
                duration: "1d".parse().unwrap(),
                predecessors: Vec::new(),
            })
            .unwrap();
    }
    for id in [
        TaskId(2),
        TaskId(3),
        TaskId(4),
        TaskId(5),
        TaskId(3),
        TaskId(4),
    ] {
        session.execute(Command::Indent(id)).unwrap();
    }
    assert_eq!(
        session
            .plan()
            .tasks
            .iter()
            .map(|row| row.depth)
            .collect::<Vec<_>>(),
        [0, 1, 2, 2, 1, 0]
    );
    session
        .execute(Command::SetTaskActive {
            id: TaskId(6),
            active: false,
        })
        .unwrap();
    let field = save_field(
        &mut session,
        FieldScope::Task,
        FieldKind::Number,
        "Score",
        &[],
        None,
    );
    for (row, value) in [(1, "999"), (3, "10"), (4, "20"), (5, "40"), (6, "90")] {
        set_value(&mut session, field, row, value);
    }
    let value = |session: &Session, row| {
        session
            .schedule()
            .custom_value(session.plan(), field, row)
            .unwrap_or_else(|| panic!("Expected value on row #{row}"))
            .to_string()
    };
    let mode = |session: &mut Session, rollup| {
        let mut definition = session.plan().custom_fields[&field].definition.clone();
        definition.rollup = rollup;
        session
            .execute(Command::SaveCustomField {
                field,
                definition: Some(definition),
            })
            .unwrap();
    };
    mode(&mut session, FieldRollup::Sum);
    assert_eq!(value(&session, 0), "70");
    assert_eq!(value(&session, 1), "70");
    assert_eq!(value(&session, 2), "30");
    assert_eq!(value(&session, 6), "90");
    assert!(
        session
            .execute(Command::SetCustomFieldValue {
                field,
                row: 1,
                value: Some(CustomValue::Number("111".into())),
            })
            .is_err()
    );
    assert!(
        reports::csv(
            session.plan(),
            session.schedule(),
            reports::CsvReport::Tasks
        )
        .lines()
        .find(|row| row.contains("Phase"))
        .unwrap()
        .ends_with(",70")
    );
    let filtered = GanttView {
        search: "70".into(),
        ..Default::default()
    };
    assert_eq!(
        filtered.rows(
            session.plan(),
            session.schedule(),
            &BTreeSet::new(),
            session.plan().start
        ),
        [0]
    );

    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("rollups.jplan");
    save_native(&file, session.plan()).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&fs::read(&file).unwrap()).unwrap()["version"],
        jacaplan_formats::NATIVE_VERSION
    );
    assert_eq!(open_native(&file).unwrap(), *session.plan());
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<RollupType>3</RollupType>"));
    assert!(xml.contains("<CalculationType>1</CalculationType>"));
    assert!(xml.contains("<Value>70</Value>"));
    let imported = mspdi::parse(&xml).unwrap();
    assert_eq!(imported.custom_fields, session.plan().custom_fields);
    assert_eq!(Schedule::calculate(&imported).unwrap(), *session.schedule());
    let external = xml
        .lines()
        .filter(|line| !line.contains("<?jacaplan-summary-input"))
        .collect::<Vec<_>>()
        .join("\n");
    let imported = Session::new(mspdi::parse(&external).unwrap()).unwrap();
    assert_eq!(value(&imported, 1), "70");
    assert!(
        !imported.plan().custom_fields[&field]
            .values
            .contains_key(&1)
    );

    for (rollup, expected) in [
        (FieldRollup::Maximum, "40"),
        (FieldRollup::Minimum, "10"),
        (FieldRollup::CountAll, "4"),
        (FieldRollup::CountFirstLevel, "2"),
        (FieldRollup::CountNonSummaries, "3"),
        (FieldRollup::AverageFirstLevel, "27.5"),
    ] {
        mode(&mut session, rollup);
        assert_eq!(value(&session, 1), expected);
    }
    mode(&mut session, FieldRollup::Average);
    assert!((value(&session, 1).parse::<f64>().unwrap() - 70.0 / 3.0).abs() < 1e-12);
    set_value(&mut session, field, 5, "60");
    assert!((value(&session, 1).parse::<f64>().unwrap() - 30.0).abs() < 1e-12);
    session.execute(Command::Undo).unwrap();
    assert!((value(&session, 1).parse::<f64>().unwrap() - 70.0 / 3.0).abs() < 1e-12);
    mode(&mut session, FieldRollup::None);
    assert_eq!(value(&session, 1), "999");
}

#[test]
fn typed_rollups_use_boolean_logic_exact_costs_and_date_order() {
    use jacaplan_core::{CalculatedField, FieldRollup};
    let mut session = sample();
    for (kind, rollup, first, second, summary) in [
        (FieldKind::Flag, FieldRollup::Minimum, "Yes", "No", "No"),
        (FieldKind::Flag, FieldRollup::Maximum, "No", "Yes", "Yes"),
        (
            FieldKind::Cost,
            FieldRollup::Average,
            "1.01",
            "1.02",
            "1.02",
        ),
        (
            FieldKind::Date,
            FieldRollup::Maximum,
            "2026-01-05",
            "2026-01-04",
            "2026-01-05 00:00",
        ),
        (FieldKind::Duration, FieldRollup::Sum, "1h", "45m", "105m"),
    ] {
        let field = save_field(&mut session, FieldScope::Task, kind, "Rollup", &[], None);
        set_value(&mut session, field, 2, first);
        set_value(&mut session, field, 3, second);
        let mut definition = session.plan().custom_fields[&field].definition.clone();
        definition.rollup = rollup;
        session
            .execute(Command::SaveCustomField {
                field,
                definition: Some(definition),
            })
            .unwrap();
        let value = session
            .schedule()
            .custom_value(session.plan(), field, 1)
            .unwrap();
        assert_eq!(value, &kind.parse(summary).unwrap().unwrap(), "{kind:?}");
    }
    let overflow = save_field(
        &mut session,
        FieldScope::Task,
        FieldKind::Cost,
        "Excess",
        &[],
        None,
    );
    set_value(&mut session, overflow, 2, "10000000000.00");
    set_value(&mut session, overflow, 3, "0.01");
    let mut definition = session.plan().custom_fields[&overflow].definition.clone();
    definition.rollup = FieldRollup::Sum;
    session
        .execute(Command::SaveCustomField {
            field: overflow,
            definition: Some(definition),
        })
        .unwrap();
    assert_eq!(
        session.schedule().calculated_custom_value(overflow, 1),
        Some(&CalculatedField::OutOfRange)
    );
}

#[test]
fn graphical_indicators_follow_rollups_field_references_and_rule_order() {
    use jacaplan_core::{
        FieldIndicators, FieldRollup, IndicatorIcon, IndicatorOperand, IndicatorRule, IndicatorTest,
    };

    let mut session = sample();
    let score = save_field(
        &mut session,
        FieldScope::Task,
        FieldKind::Number,
        "Points",
        &[],
        None,
    );
    let limit = save_field(
        &mut session,
        FieldScope::Task,
        FieldKind::Number,
        "Target",
        &[],
        None,
    );
    for (row, value) in [(2, "6"), (3, "4")] {
        set_value(&mut session, score, row, value);
    }
    for (row, value) in [(2, "5"), (3, "5")] {
        set_value(&mut session, limit, row, value);
    }
    let mut definition = session.plan().custom_fields[&limit].definition.clone();
    definition.rollup = FieldRollup::Sum;
    session
        .execute(Command::SaveCustomField {
            field: limit,
            definition: Some(definition),
        })
        .unwrap();

    let operand = |str| {
        IndicatorOperand::parse(session.plan(), FieldScope::Task, FieldKind::Number, str).unwrap()
    };
    let threshold = operand("[Target]");
    assert_eq!(threshold, IndicatorOperand::CustomField(limit));
    let literal = |number: &str| IndicatorOperand::Literal(CustomValue::Number(number.into()));
    let rules = FieldIndicators {
        tasks: vec![
            IndicatorRule {
                test: IndicatorTest::GreaterOrEqual,
                values: vec![threshold],
                icon: IndicatorIcon::RedSquare,
            },
            IndicatorRule {
                test: IndicatorTest::AnyValue,
                values: vec![],
                icon: IndicatorIcon::GreenCircle,
            },
        ],
        project: Some(vec![IndicatorRule {
            test: IndicatorTest::Within,
            values: vec![literal("9"), literal("10")],
            icon: IndicatorIcon::BlueDiamond,
        }]),
        ..Default::default()
    };
    let apply = |session: &mut Session, rules| {
        let mut definition = session.plan().custom_fields[&score].definition.clone();
        definition.rollup = FieldRollup::Sum;
        definition.indicators = Some(rules);
        session.execute(Command::SaveCustomField {
            field: score,
            definition: Some(definition),
        })
    };
    let indicator = |session: &Session, row| {
        session
            .schedule()
            .custom_indicator(session.plan(), score, row)
    };
    apply(&mut session, rules.clone()).unwrap();
    assert_eq!(indicator(&session, 2), Some(IndicatorIcon::RedSquare));
    assert_eq!(indicator(&session, 3), Some(IndicatorIcon::GreenCircle));
    assert_eq!(indicator(&session, 1), Some(IndicatorIcon::RedSquare));
    assert_eq!(indicator(&session, 0), Some(IndicatorIcon::BlueDiamond));
    set_value(&mut session, score, 2, "3");
    assert_eq!(indicator(&session, 1), Some(IndicatorIcon::GreenCircle));
    assert_eq!(indicator(&session, 0), None);
    session.execute(Command::Undo).unwrap();
    let mut swapped = rules.clone();
    swapped.tasks.swap(0, 1);
    apply(&mut session, swapped).unwrap();
    assert_eq!(indicator(&session, 2), Some(IndicatorIcon::GreenCircle));
    assert_eq!(indicator(&session, 0), Some(IndicatorIcon::BlueDiamond));

    let mut invalid = rules.clone();
    invalid.project.as_mut().unwrap()[0].values.swap(0, 1);
    let unchanged = session.plan().clone();
    assert!(apply(&mut session, invalid).is_err());
    assert_eq!(*session.plan(), unchanged);

    let native = tempfile::tempdir().unwrap();
    let path = native.path().join("indicators.jplan");
    save_native(&path, session.plan()).unwrap();
    let raw: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(raw["version"], jacaplan_formats::NATIVE_VERSION);
    assert_eq!(open_native(&path).unwrap(), *session.plan());
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<?jacaplan-field-indicators"));
    let imported = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(imported.plan().custom_fields, session.plan().custom_fields);
    assert_eq!(indicator(&imported, 0), indicator(&session, 0));
}

#[test]
fn resource_indicators_compare_scheduled_units_and_preserve_literal_text() {
    use jacaplan_core::{
        FieldIndicators, IndicatorIcon, IndicatorOperand, IndicatorRule, IndicatorTest,
    };
    let mut session = sample();
    session
        .execute(Command::SaveResource(Resource::new(
            ResourceId(0),
            "Crew",
            ResourceKind::Work,
        )))
        .unwrap();
    let field = save_field(
        &mut session,
        FieldScope::Resource,
        FieldKind::Text,
        "Risk",
        &[],
        None,
    );
    let literal = IndicatorOperand::parse(
        session.plan(),
        FieldScope::Resource,
        FieldKind::Text,
        "\"[Hold?>]\"",
    )
    .unwrap();
    let mut definition = session.plan().custom_fields[&field].definition.clone();
    definition.indicators = Some(FieldIndicators {
        tasks: vec![
            IndicatorRule {
                test: IndicatorTest::Blank,
                values: vec![],
                icon: IndicatorIcon::GrayDash,
            },
            IndicatorRule {
                test: IndicatorTest::Contains,
                values: vec![literal],
                icon: IndicatorIcon::AmberTriangle,
            },
        ],
        show_values: false,
        ..Default::default()
    });
    session
        .execute(Command::SaveCustomField {
            field,
            definition: Some(definition),
        })
        .unwrap();
    assert_eq!(
        session
            .schedule()
            .custom_indicator(session.plan(), field, 1),
        Some(IndicatorIcon::GrayDash)
    );
    set_value(&mut session, field, 1, "Check [HOLD?>]");
    assert_eq!(
        session
            .schedule()
            .custom_indicator(session.plan(), field, 1),
        Some(IndicatorIcon::AmberTriangle)
    );

    let limit = save_field(
        &mut session,
        FieldScope::Resource,
        FieldKind::Number,
        "Limit",
        &[],
        None,
    );
    set_value(&mut session, limit, 1, "50");
    let reference = IndicatorOperand::parse(
        session.plan(),
        FieldScope::Resource,
        FieldKind::Number,
        "[Max Units]",
    )
    .unwrap();
    let mut definition = session.plan().custom_fields[&limit].definition.clone();
    definition.indicators = Some(FieldIndicators {
        tasks: vec![IndicatorRule {
            test: IndicatorTest::LessThan,
            values: vec![reference],
            icon: IndicatorIcon::GreenCheck,
        }],
        ..Default::default()
    });
    session
        .execute(Command::SaveCustomField {
            field: limit,
            definition: Some(definition),
        })
        .unwrap();
    assert_eq!(
        session
            .schedule()
            .custom_indicator(session.plan(), limit, 1),
        Some(IndicatorIcon::GreenCheck)
    );
    let mut resource = session.plan().resources.pool[&ResourceId(1)].clone();
    resource.max_units = 5_000;
    session.execute(Command::SaveResource(resource)).unwrap();
    assert_eq!(
        session
            .schedule()
            .custom_indicator(session.plan(), limit, 1),
        None
    );
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains(r"\u003f>"));
    let reopened = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(
        reopened
            .schedule()
            .custom_indicator(reopened.plan(), field, 1),
        Some(IndicatorIcon::AmberTriangle)
    );
}

fn set_formula(
    session: &mut Session,
    field: CustomFieldId,
    expression: &str,
    summary: bool,
    rollup: jacaplan_core::FieldRollup,
) -> Result<Option<TaskId>, jacaplan_core::PlanError> {
    let mut definition = session.plan().custom_fields[&field].definition.clone();
    definition.formula = Some(jacaplan_core::FieldFormula {
        expression: expression.into(),
        summary,
    });
    definition.rollup = rollup;
    session.execute(Command::SaveCustomField {
        field,
        definition: Some(definition),
    })
}

fn calculated_text(session: &Session, field: CustomFieldId, row: u32) -> Option<String> {
    session
        .schedule()
        .custom_value(session.plan(), field, row)
        .map(ToString::to_string)
}

#[test]
fn chained_formulas_follow_inputs_summaries_and_undo() {
    use jacaplan_core::{CalculatedField, FieldRollup};
    let mut session = sample();
    let result = save_field(
        &mut session,
        FieldScope::Task,
        FieldKind::Number,
        "Score",
        &[],
        None,
    );
    let source = save_field(
        &mut session,
        FieldScope::Task,
        FieldKind::Number,
        "Estimate",
        &[],
        None,
    );
    let label = save_field(
        &mut session,
        FieldScope::Task,
        FieldKind::Text,
        "Band",
        &[],
        None,
    );
    set_value(&mut session, source, 2, "3");
    set_value(&mut session, source, 3, "5");
    set_value(&mut session, result, 2, "17");

    set_formula(
        &mut session,
        result,
        "=[Estimate] * (2+1) ^ 2",
        false,
        FieldRollup::Sum,
    )
    .unwrap();
    set_formula(
        &mut session,
        label,
        r#"IIf(IsNull([Score]), "", IIf([Score] >= 50 And Not [Score] = 54, "High", "Low"))"#,
        true,
        FieldRollup::None,
    )
    .unwrap();

    assert_eq!(calculated_text(&session, result, 0).as_deref(), Some("72"));
    assert_eq!(calculated_text(&session, result, 1).as_deref(), Some("72"));
    assert_eq!(calculated_text(&session, result, 2).as_deref(), Some("27"));
    assert_eq!(calculated_text(&session, label, 1).as_deref(), Some("High"));
    assert_eq!(calculated_text(&session, label, 2).as_deref(), Some("Low"));
    assert_eq!(
        session.schedule().calculated_custom_value(label, 5),
        Some(&CalculatedField::Empty)
    );
    assert_eq!(
        session.plan().custom_fields[&result]
            .definition
            .formula
            .as_ref()
            .unwrap()
            .expression,
        "[Number2] * (2+1) ^ 2",
    );
    assert!(
        session
            .execute(Command::SetCustomFieldValue {
                field: result,
                row: 2,
                value: None
            })
            .is_err()
    );

    let mut definition = session.plan().custom_fields[&source].definition.clone();
    definition.name = "Revised estimate".into();
    session
        .execute(Command::SaveCustomField {
            field: source,
            definition: Some(definition),
        })
        .unwrap();
    set_value(&mut session, source, 2, "1");
    assert_eq!(calculated_text(&session, result, 1).as_deref(), Some("54"));
    assert_eq!(calculated_text(&session, label, 1).as_deref(), Some("Low"));
    let unchanged = session.plan().clone();
    let cycle = set_formula(&mut session, source, "[Score]", true, FieldRollup::None).unwrap_err();
    assert!(cycle.to_string().contains("Circular custom field formulas"));
    assert_eq!(session.plan(), &unchanged);
    session.execute(Command::Undo).unwrap();
    assert_eq!(calculated_text(&session, result, 1).as_deref(), Some("72"));
    session.execute(Command::Redo).unwrap();
    assert_eq!(calculated_text(&session, result, 1).as_deref(), Some("54"));

    let mut definition = session.plan().custom_fields[&result].definition.clone();
    definition.formula = None;
    session
        .execute(Command::SaveCustomField {
            field: result,
            definition: Some(definition),
        })
        .unwrap();
    assert_eq!(calculated_text(&session, result, 2).as_deref(), Some("17"));
}

#[test]
fn formula_calendars_and_repeated_check_duration_exchange_with_project_xml() {
    use jacaplan_core::FieldRollup;
    let mut session = sample();
    let duration = save_field(
        &mut session,
        FieldScope::Task,
        FieldKind::Duration,
        "Two checks with setup time",
        &[],
        None,
    );
    let working = save_field(
        &mut session,
        FieldScope::Task,
        FieldKind::Date,
        "Work plus two days",
        &[],
        None,
    );
    let elapsed = save_field(
        &mut session,
        FieldScope::Task,
        FieldKind::Date,
        "Calendar plus two days",
        &[],
        None,
    );
    let check = save_field(
        &mut session,
        FieldScope::Task,
        FieldKind::Number,
        "Span minutes",
        &[],
        None,
    );
    set_formula(
        &mut session,
        duration,
        "([Duration] + 240) * 2",
        false,
        FieldRollup::Sum,
    )
    .unwrap();
    set_formula(
        &mut session,
        working,
        r#"ProjDateAdd([Start], "2d")"#,
        true,
        FieldRollup::None,
    )
    .unwrap();
    set_formula(
        &mut session,
        elapsed,
        r#"DateAdd("d", 2, [Start])"#,
        true,
        FieldRollup::None,
    )
    .unwrap();
    set_formula(
        &mut session,
        check,
        "ProjDateDiff([Start], [Finish])",
        false,
        FieldRollup::None,
    )
    .unwrap();
    assert_eq!(
        calculated_text(&session, duration, 0).as_deref(),
        Some("17d")
    );
    assert_eq!(
        calculated_text(&session, duration, 1).as_deref(),
        Some("10d")
    );
    assert_eq!(
        calculated_text(&session, duration, 2).as_deref(),
        Some("3d")
    );
    assert_eq!(
        calculated_text(&session, working, 2).as_deref(),
        Some("2026-01-13 17:00")
    );
    assert_eq!(
        calculated_text(&session, elapsed, 2).as_deref(),
        Some("2026-01-11 08:00")
    );
    assert_eq!(calculated_text(&session, check, 3).as_deref(), Some("1440"));

    let temp = tempfile::tempdir().unwrap();
    let native = temp.path().join("formulas.jplan");
    save_native(&native, session.plan()).unwrap();
    let raw: serde_json::Value = serde_json::from_slice(&fs::read(&native).unwrap()).unwrap();
    assert_eq!(raw["version"], jacaplan_formats::NATIVE_VERSION);
    assert_eq!(open_native(&native).unwrap(), *session.plan());
    let xml = mspdi::export(session.plan()).unwrap();
    assert!(xml.contains("<Formula>([Duration] + 240) * 2</Formula>"));
    assert!(xml.contains("<RollupType>3</RollupType>"));
    assert!(xml.contains("<CalculationType>1</CalculationType>"));
    assert!(xml.contains("<CalculationType>2</CalculationType>"));
    assert!(xml.contains("<ValueGUID>00000000-0000-0000-0000-000000000000</ValueGUID>"));

    let reopened = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(reopened.plan().custom_fields, session.plan().custom_fields);
    assert_eq!(reopened.schedule(), session.schedule());
    let external = xml.replace("<Value>1440</Value>", "<Value>999</Value>");
    let external = Session::new(mspdi::parse(&external).unwrap()).unwrap();
    assert_eq!(
        calculated_text(&external, check, 3).as_deref(),
        Some("1440")
    );
}

#[test]
fn resource_formula_values_feed_indicators_and_exports_and_calculation_errors_are_local() {
    use jacaplan_core::{
        CalculatedField, FieldIndicators, FieldRollup, IndicatorIcon, IndicatorOperand,
        IndicatorRule, IndicatorTest,
    };
    let mut session = sample();
    let crew = session.next_resource_id();
    session
        .execute(Command::SaveResource(Resource::new(
            ResourceId(0),
            "Assembly",
            ResourceKind::Work,
        )))
        .unwrap();
    let field = save_field(
        &mut session,
        FieldScope::Resource,
        FieldKind::Number,
        "Capacity factor",
        &[],
        None,
    );
    set_formula(
        &mut session,
        field,
        "[Max Units] / 100",
        false,
        FieldRollup::None,
    )
    .unwrap();
    let mut definition = session.plan().custom_fields[&field].definition.clone();
    definition.indicators = Some(FieldIndicators {
        tasks: vec![IndicatorRule {
            test: IndicatorTest::Equals,
            values: vec![IndicatorOperand::Literal(CustomValue::Number("1".into()))],
            icon: IndicatorIcon::GreenCheck,
        }],
        ..Default::default()
    });
    session
        .execute(Command::SaveCustomField {
            field,
            definition: Some(definition),
        })
        .unwrap();
    assert_eq!(
        calculated_text(&session, field, crew.0).as_deref(),
        Some("1")
    );
    assert_eq!(
        session
            .schedule()
            .custom_indicator(session.plan(), field, crew.0),
        Some(IndicatorIcon::GreenCheck)
    );
    let failed = save_field(
        &mut session,
        FieldScope::Task,
        FieldKind::Number,
        "Ratio",
        &[],
        None,
    );
    set_formula(
        &mut session,
        failed,
        "1 / (3 - [Priority])",
        false,
        FieldRollup::Sum,
    )
    .unwrap();
    assert!(calculated_text(&session, failed, 2).is_some());
    set_formula(
        &mut session,
        failed,
        "IIf(1=1, 1/(3-3), 0)",
        false,
        FieldRollup::Sum,
    )
    .unwrap();
    assert_eq!(
        session.schedule().calculated_custom_value(failed, 2),
        Some(&CalculatedField::OutOfRange)
    );
    assert_eq!(
        session.schedule().calculated_custom_value(failed, 1),
        Some(&CalculatedField::OutOfRange)
    );
    let csv = reports::csv(
        session.plan(),
        session.schedule(),
        reports::CsvReport::Tasks,
    );
    assert!(csv.contains("#Error"));
    let xml = mspdi::export(session.plan()).unwrap();
    let imported = Session::new(mspdi::parse(&xml).unwrap()).unwrap();
    assert_eq!(
        calculated_text(&imported, field, crew.0).as_deref(),
        Some("1")
    );
    assert_eq!(
        imported.schedule().calculated_custom_value(failed, 0),
        Some(&CalculatedField::OutOfRange)
    );
}

#[test]
fn status_formulas_can_compare_a_task_to_its_saved_baseline() {
    use jacaplan_core::FieldRollup;
    let mut session = sample();
    let field = save_field(
        &mut session,
        FieldScope::Task,
        FieldKind::Text,
        "Baseline report",
        &[],
        None,
    );
    set_formula(
        &mut session, field,
        r#"Switch(Len(CStr([Baseline Finish])) < 3, "No baseline", [Finish] > [Baseline Finish], "Late", True, "On track")"#,
        true, FieldRollup::None,
    ).unwrap();
    assert_eq!(
        calculated_text(&session, field, 2).as_deref(),
        Some("No baseline")
    );
    let start = session.plan().start;
    session.execute(Command::CaptureBaseline(start)).unwrap();
    assert_eq!(
        calculated_text(&session, field, 2).as_deref(),
        Some("On track")
    );
    assert_eq!(
        calculated_text(&session, field, 0).as_deref(),
        Some("On track")
    );
    session
        .execute(Command::SetTaskDate {
            id: TaskId(2),
            finish: false,
            at: Some("2026-01-13T08:00:00".parse().unwrap()),
        })
        .unwrap();
    assert_eq!(calculated_text(&session, field, 2).as_deref(), Some("Late"));
}
