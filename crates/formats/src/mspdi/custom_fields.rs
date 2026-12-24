use super::{
    Element, child, children, duration_basis, duration_seconds, element, interim, name, planning,
    resources, value, xml_text,
};
use anyhow::{Context, Result, ensure};
use jacaplan_core::{
    CustomField, CustomFieldId, CustomValue, DurationBasis, FieldDefinition, FieldFormula,
    FieldKind, FieldRollup, FieldScope, Plan, ResourceId, Schedule, TaskDuration, WorkDuration,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

const DORMANT_VALUE: &str = "jacaplan-summary-input";
const INDICATORS: &str = "jacaplan-field-indicators";

fn id(node: Element<'_, '_>) -> Option<CustomFieldId> {
    value(node, "FieldID")?.parse().ok().map(CustomFieldId)
}

fn parse(node: Element<'_, '_>, kind: FieldKind, lookup: bool) -> Result<Option<CustomValue>> {
    let Some(text) = name(node, "Value") else {
        return Ok(None);
    };
    let parsed = match kind {
        FieldKind::Start | FieldKind::Finish | FieldKind::Date
            if text.trim().eq_ignore_ascii_case("NA") =>
        {
            None
        }
        FieldKind::Cost => {
            let text = text.trim();
            let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
            ensure!(
                fraction.bytes().all(|digit| digit == b'0'),
                "Expected whole custom cost cents"
            );
            Some(CustomValue::Cost(
                whole.parse().context("Expected custom cost in cents")?,
            ))
        }
        FieldKind::Duration => {
            let basis = value(node, "DurationFormat")
                .map(|format| duration_basis(format).context("Unsupported custom duration format"))
                .transpose()?
                .unwrap_or(DurationBasis::Working);
            let minutes = if let Some(seconds) = duration_seconds(text.trim()) {
                super::whole_minutes(seconds).context("Expected whole custom duration minutes")?
            } else {
                let tenths: u64 = text.trim().parse().context("Invalid custom duration")?;
                ensure!(
                    tenths.is_multiple_of(10),
                    "Expected whole custom duration minutes"
                );
                tenths / 10
            };
            Some(CustomValue::Duration(TaskDuration {
                estimated: None,
                length: WorkDuration::from_minutes(minutes),
                basis,
            }))
        }
        FieldKind::Date | FieldKind::Start | FieldKind::Finish
            if lookup && text.trim().bytes().all(|b| b.is_ascii_digit()) =>
        {
            // Date entries in Project lookup tables use days and six-second ticks.
            let value: u32 = text.trim().parse().context("Invalid packed custom date")?;
            ensure!(value & 0xffff < 14_400, "Invalid packed custom date time");
            let date = chrono::NaiveDate::from_ymd_opt(1983, 12, 31).unwrap();
            let date = date.and_hms_opt(0, 0, 0).unwrap()
                + chrono::TimeDelta::days(i64::from(value >> 16))
                + chrono::TimeDelta::seconds(i64::from(value & 0xffff) * 6);
            Some(CustomValue::Date(date))
        }
        _ => kind.parse(text).map_err(anyhow::Error::msg)?,
    };
    ensure!(
        parsed.as_ref().is_none_or(|value| value.valid_for(kind)),
        "Invalid custom field value"
    );
    Ok(parsed)
}

fn present_guid<'a>(node: Element<'a, '_>, tag: &'static str) -> Option<&'a str> {
    value(node, tag).filter(|guid| *guid != "00000000-0000-0000-0000-000000000000")
}

pub(super) fn read(
    root: Element<'_, '_>,
    plan: &mut Plan,
    project: Option<Element<'_, '_>>,
    task_nodes: &[Element<'_, '_>],
) -> Result<()> {
    let lookup_tables: BTreeMap<_, _> = child(root, "OutlineCodes")
        .into_iter()
        .flat_map(|section| children(section, "OutlineCode"))
        .filter_map(|table| Some((present_guid(table, "Guid")?.to_ascii_lowercase(), table)))
        .collect();
    let mut guids = BTreeMap::new();
    if let Some(section) = child(root, "ExtendedAttributes") {
        for node in children(section, "ExtendedAttribute") {
            let Some((id, spec)) = id(node).and_then(|id| Some((id, id.spec()?))) else {
                continue;
            };
            let alias = name(node, "Alias");
            let table_id = present_guid(node, "Ltuid");
            if spec.scope == FieldScope::Task
                && matches!(spec.kind, FieldKind::Start | FieldKind::Finish)
                && alias.is_none()
                && table_id.is_none()
                && child(node, "ValueList").is_none()
                && value(node, "Formula").is_none()
                && value(node, "CalculationType").is_none_or(|value| value == "0")
            {
                continue;
            }
            let label = alias.map(str::to_owned).unwrap_or_else(|| spec.name());
            let calculation = value(node, "CalculationType");
            let formula = name(node, "Formula")
                .filter(|expression| !expression.trim().is_empty())
                .map(|expression| FieldFormula {
                    expression: expression.to_owned(),
                    summary: calculation == Some("2"),
                });
            let rollup = match calculation {
                None | Some("0") => FieldRollup::None,
                Some("2") if formula.is_some() => FieldRollup::None,
                Some("1") => read_rollup(value(node, "RollupType"))
                    .with_context(|| format!("Summary rollup for {label}"))?,
                _ => anyhow::bail!("Unsupported summary calculation in custom field {label}"),
            };
            let indicators = node
                .children()
                .find_map(|child| child.pi().filter(|pi| pi.target == INDICATORS))
                .and_then(|pi| pi.value)
                .map(serde_json::from_str)
                .transpose()
                .with_context(|| format!("Graphical indicators for {label}"))?;
            let default_id = value(node, "Default")
                .filter(|&id| id != "0" && id != "-1")
                .or_else(|| present_guid(node, "DefaultGuid"));
            let table = table_id
                .map(|guid| {
                    lookup_tables
                        .get(&guid.to_ascii_lowercase())
                        .copied()
                        .with_context(|| format!("Missing lookup table for {label}"))
                })
                .transpose()?;
            let list =
                child(node, "ValueList").or_else(|| table.and_then(|table| child(table, "Values")));
            let mut definition = FieldDefinition {
                name: label.clone(),
                rollup,
                indicators,
                formula,
                restricted: super::flag(node, "RestrictValues")
                    || table.is_some_and(|table| super::flag(table, "OnlyTableValuesAllowed")),
                ..Default::default()
            };
            if let Some(list) = list {
                for item in children(list, "Value") {
                    ensure!(
                        value(item, "ParentValueID").is_none_or(|parent| parent == "0"),
                        "Hierarchical lookup for {label}"
                    );
                    let option = parse(item, spec.kind, true)
                        .with_context(|| format!("Lookup for {label}"))?
                        .context("Lookup item has no value")?;
                    let guid = present_guid(item, "FieldGUID");
                    if let Some(guid) = guid {
                        guids.insert((id, guid.to_ascii_lowercase()), option.clone());
                    }
                    if default_id.is_some_and(|key| {
                        Some(key) == value(item, "ID").or_else(|| value(item, "ValueID"))
                            || guid.is_some_and(|guid| guid.eq_ignore_ascii_case(key))
                    }) {
                        definition.default = Some(option.clone());
                    }
                    definition.lookup.push(option);
                }
            }
            ensure!(
                default_id.is_none() || definition.default.is_some(),
                "Missing default lookup item for {label}"
            );
            ensure!(
                plan.custom_fields
                    .insert(
                        id,
                        CustomField {
                            definition,
                            ..Default::default()
                        }
                    )
                    .is_none(),
                "Duplicate definition for {label}"
            );
        }
    }

    let tasks = plan
        .tasks
        .iter()
        .map(|task| task.id.0)
        .zip(task_nodes.iter().copied());
    let resources = child(root, "Resources")
        .into_iter()
        .flat_map(|set| children(set, "Resource"))
        .filter_map(|node| {
            let uid: u32 = value(node, "UID")?.parse().ok()?;
            plan.resources
                .pool
                .contains_key(&ResourceId(uid))
                .then_some((uid, node))
        });
    let rows = tasks
        .chain(project.map(|node| (0, node)))
        .map(|row| (FieldScope::Task, row))
        .chain(resources.map(|row| (FieldScope::Resource, row)));
    for (scope, (row, node)) in rows {
        for attribute in children(node, "ExtendedAttribute") {
            let Some((id, spec)) = id(attribute).and_then(|id| Some((id, id.spec()?))) else {
                continue;
            };
            if spec.scope != scope
                || !plan.custom_fields.contains_key(&id)
                    && scope == FieldScope::Task
                    && matches!(spec.kind, FieldKind::Start | FieldKind::Finish)
            {
                continue;
            }
            let calculated = plan.is_calculated_custom_value(id, row);
            let field = plan.custom_fields.entry(id).or_insert_with(|| CustomField {
                definition: FieldDefinition {
                    name: spec.name(),
                    ..Default::default()
                },
                ..Default::default()
            });
            let label = &field.definition.name;
            let mut parsed = if calculated {
                attribute
                    .children()
                    .find_map(|child| child.pi().filter(|pi| pi.target == DORMANT_VALUE))
                    .and_then(|pi| pi.value)
                    .map(serde_json::from_str)
                    .transpose()
                    .with_context(|| {
                        format!("Stored input for {label} on {} #{row}", scope.label())
                    })?
            } else {
                parse(attribute, spec.kind, false)
                    .with_context(|| format!("{label} on {} #{row}", scope.label()))?
            };
            if !calculated
                && parsed.is_none()
                && let Some(guid) = present_guid(attribute, "ValueGUID")
            {
                parsed = Some(
                    guids
                        .get(&(id, guid.to_ascii_lowercase()))
                        .with_context(|| format!("Unknown lookup value for {label}"))?
                        .clone(),
                );
            }
            if let Some(parsed) = parsed {
                ensure!(
                    field.values.insert(row, parsed).is_none(),
                    "Duplicate {label} on {} #{row}",
                    scope.label()
                );
            }
        }
    }
    let formulas: Vec<_> = plan
        .custom_fields
        .iter()
        .filter_map(|(&id, field)| {
            field
                .definition
                .formula
                .as_ref()
                .map(|formula| (id, formula.clone()))
        })
        .collect();
    for (id, mut formula) in formulas {
        formula
            .bind(plan, id)
            .map_err(anyhow::Error::msg)
            .with_context(|| format!("Formula for {}", plan.custom_fields[&id].definition.name))?;
        plan.custom_fields.get_mut(&id).unwrap().definition.formula = Some(formula);
    }
    Ok(())
}

pub(super) fn check_export(plan: &Plan, issues: &mut BTreeSet<String>) {
    let interim: BTreeSet<_> = interim::fields(plan).map(|(id, _)| id).collect();
    for (&id, field) in &plan.custom_fields {
        let definition = &field.definition;
        let label = &definition.name;
        if interim.contains(&id.0) {
            issues.insert(format!(
                "Custom field {label} shares its Schedule XML slot with an interim plan"
            ));
        }
        if !xml_text(label)
            || definition
                .formula
                .as_ref()
                .is_some_and(|formula| !xml_text(&formula.expression))
            || definition
                .lookup
                .iter()
                .chain(field.values.values())
                .any(|value| match value {
                    CustomValue::Text(text) => !xml_text(text),
                    CustomValue::Date(at) => !planning::in_range(*at),
                    _ => false,
                })
        {
            issues.insert(format!(
                "Custom field {label} contains an unsupported date or text value"
            ));
        }
        if definition
            .default
            .as_ref()
            .is_some_and(|value| !definition.lookup.contains(value))
        {
            issues.insert(format!(
                "The default for custom field {label} must be a lookup item in Schedule XML"
            ));
        }
        if definition.lookup.iter().any(|value| matches!(value, CustomValue::Duration(duration) if duration.basis == DurationBasis::Elapsed)) {
            issues.insert(format!("Schedule XML cannot retain elapsed duration lookup items for {label}"));
        }
    }
}

fn write_value(xml: &mut String, spaces: usize, value: &CustomValue, lookup: bool) {
    match value {
        CustomValue::Cost(cents) => element(xml, spaces, "Value", cents),
        CustomValue::Date(at) if lookup => {
            use chrono::Timelike;
            let epoch = chrono::NaiveDate::from_ymd_opt(1983, 12, 31).unwrap();
            let days = (at.date() - epoch).num_days();
            element(
                xml,
                spaces,
                "Value",
                days * 65536 + i64::from(at.num_seconds_from_midnight() / 6),
            );
        }
        CustomValue::Date(at) => element(xml, spaces, "Value", at.format("%Y-%m-%dT%H:%M:%S")),
        CustomValue::Flag(flag) => element(xml, spaces, "Value", u8::from(*flag)),
        CustomValue::Duration(duration) if lookup => {
            element(xml, spaces, "Value", duration.length.minutes() * 10)
        }
        CustomValue::Duration(duration) => {
            element(
                xml,
                spaces,
                "Value",
                resources::xml_duration(duration.length),
            );
            let format = match duration.basis {
                DurationBasis::Working => 3,
                DurationBasis::Elapsed => 4,
            };
            element(xml, spaces, "DurationFormat", format);
        }
        value => element(xml, spaces, "Value", value),
    }
}

fn read_rollup(code: Option<&str>) -> Option<FieldRollup> {
    Some(match code? {
        "0" => FieldRollup::Maximum,
        "1" => FieldRollup::Minimum,
        "2" => FieldRollup::CountAll,
        "3" => FieldRollup::Sum,
        "4" => FieldRollup::Average,
        "5" => FieldRollup::AverageFirstLevel,
        "6" => FieldRollup::CountFirstLevel,
        "7" => FieldRollup::CountNonSummaries,
        _ => return None,
    })
}

fn rollup_code(rollup: FieldRollup) -> Option<u8> {
    Some(match rollup {
        FieldRollup::None => return None,
        FieldRollup::Maximum => 0,
        FieldRollup::Minimum => 1,
        FieldRollup::CountAll => 2,
        FieldRollup::Sum => 3,
        FieldRollup::Average => 4,
        FieldRollup::AverageFirstLevel => 5,
        FieldRollup::CountFirstLevel => 6,
        FieldRollup::CountNonSummaries => 7,
    })
}

pub(super) fn write_definitions(xml: &mut String, plan: &Plan) {
    let mut interim = interim::fields(plan).peekable();
    if interim.peek().is_none() && plan.custom_fields.is_empty() {
        return;
    }
    xml.push_str("  <ExtendedAttributes>\n");
    for (id, name) in interim {
        xml.push_str("    <ExtendedAttribute>\n");
        element(xml, 6, "FieldID", id);
        element(xml, 6, "FieldName", name);
        xml.push_str("    </ExtendedAttribute>\n");
    }
    for (&id, field) in &plan.custom_fields {
        let definition = &field.definition;
        xml.push_str("    <ExtendedAttribute>\n");
        element(xml, 6, "FieldID", id);
        element(xml, 6, "FieldName", id.spec().unwrap().name());
        element(xml, 6, "Alias", &definition.name);
        if let Some(indicators) = &definition.indicators {
            let data = serde_json::to_string(indicators)
                .expect("indicator rules serialize")
                .replace('?', "\\u003f")
                .replace('\u{fffe}', "\\ufffe")
                .replace('\u{ffff}', "\\uffff");
            writeln!(xml, "      <?{INDICATORS} {data}?>").unwrap();
        }
        if let Some(code) = rollup_code(definition.rollup) {
            element(xml, 6, "RollupType", code);
            element(xml, 6, "CalculationType", 1);
        } else if definition
            .formula
            .as_ref()
            .is_some_and(|formula| formula.summary)
        {
            element(xml, 6, "CalculationType", 2);
        }
        if let Some(formula) = &definition.formula {
            element(xml, 6, "Formula", &formula.expression);
        }
        if !definition.lookup.is_empty() {
            element(xml, 6, "RestrictValues", u8::from(definition.restricted));
            if let Some(index) = definition
                .default
                .as_ref()
                .and_then(|default| definition.lookup.iter().position(|value| value == default))
            {
                element(xml, 6, "Default", index + 1);
            }
            xml.push_str("      <ValueList>\n");
            for (index, value) in definition.lookup.iter().enumerate() {
                xml.push_str("        <Value>\n");
                element(xml, 10, "ID", index + 1);
                write_value(xml, 10, value, true);
                xml.push_str("        </Value>\n");
            }
            xml.push_str("      </ValueList>\n");
        }
        xml.push_str("    </ExtendedAttribute>\n");
    }
    xml.push_str("  </ExtendedAttributes>\n");
}

pub(super) fn write_values(
    xml: &mut String,
    plan: &Plan,
    schedule: &Schedule,
    scope: FieldScope,
    row: u32,
) {
    for (id, field) in plan.custom_fields_for(scope) {
        let input = field.values.get(&row);
        let calculated = schedule.calculated_custom_value(id, row).is_some();
        let display = if calculated {
            schedule.custom_value(plan, id, row)
        } else {
            input
        };
        if display.is_some() || input.is_some() {
            xml.push_str("      <ExtendedAttribute>\n");
            element(xml, 8, "FieldID", id);
            if let Some(value) = display {
                write_value(xml, 8, value, false);
                if calculated && field.definition.formula.is_some() {
                    element(xml, 8, "ValueGUID", "00000000-0000-0000-0000-000000000000");
                }
            }
            if calculated && let Some(input) = input {
                let data = serde_json::to_string(input)
                    .expect("custom field inputs serialize")
                    .replace('?', "\\u003f");
                writeln!(xml, "        <?{DORMANT_VALUE} {data}?>").unwrap();
            }
            xml.push_str("      </ExtendedAttribute>\n");
        }
    }
}
