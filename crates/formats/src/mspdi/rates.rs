use super::{Element, child, children, element, is_project_date, parse_datetime, resources, value};
use anyhow::{Context, Result, ensure};
use chrono::{Datelike, NaiveDate, NaiveDateTime, TimeDelta, Timelike};
use jacaplan_core::{Plan, RateTable, RateUnit, Rates, Resource, ResourceId, ResourceKind};
use std::collections::{BTreeMap, BTreeSet};

fn first_date() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(1984, 1, 1)
        .unwrap()
        .and_hms_opt(0, 0, 0)
        .unwrap()
}

fn last_date() -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2149, 12, 31)
        .unwrap()
        .and_hms_opt(23, 59, 59)
        .unwrap()
}

// XML amounts are in cents. Hourly and material rates use major currency units.
pub(super) fn cents(text: &str) -> Option<u128> {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    if !fraction.bytes().all(|byte| byte.is_ascii_digit()) || text == "." {
        return None;
    }
    let whole = if whole.is_empty() && !fraction.is_empty() {
        0
    } else {
        whole.parse::<u128>().ok()?
    };
    whole.checked_add(u128::from(
        fraction
            .as_bytes()
            .first()
            .is_some_and(|&digit| digit >= b'5'),
    ))
}

pub(super) fn cost(node: Element<'_, '_>, field: &'static str) -> Result<Option<u128>> {
    value(node, field)
        .map(|text| cents(text).with_context(|| format!("Invalid {field} amount {text}")))
        .transpose()
}

pub(super) fn table(node: Element<'_, '_>, field: &'static str) -> Result<RateTable> {
    match value(node, field) {
        None | Some("0") => Ok(RateTable::A),
        Some("1") => Ok(RateTable::B),
        Some("2") => Ok(RateTable::C),
        Some("3") => Ok(RateTable::D),
        Some("4") => Ok(RateTable::E),
        _ => anyhow::bail!("{field} must select rate table A through E"),
    }
}

pub(super) fn code(table: RateTable) -> u8 {
    match table {
        RateTable::A => 0,
        RateTable::B => 1,
        RateTable::C => 2,
        RateTable::D => 3,
        RateTable::E => 4,
    }
}

fn unit(
    node: Element<'_, '_>,
    field: &'static str,
    material: bool,
    default: RateUnit,
) -> Result<RateUnit> {
    match value(node, field) {
        None => Ok(default),
        Some("2") => Ok(RateUnit::Hour),
        Some("8") if material => Ok(RateUnit::Hour),
        Some("1") if !material => Ok(RateUnit::Minute),
        Some("3") if !material => Ok(RateUnit::Day),
        Some("4") if !material => Ok(RateUnit::Week),
        Some("5") if !material => Ok(RateUnit::Month),
        Some("7") if !material => Ok(RateUnit::Year),
        _ => anyhow::bail!("Invalid {field} for this resource type"),
    }
}

fn unit_code(value: RateUnit) -> u8 {
    match value {
        RateUnit::Minute => 1,
        RateUnit::Hour => 2,
        RateUnit::Day => 3,
        RateUnit::Week => 4,
        RateUnit::Month => 5,
        RateUnit::Year => 7,
    }
}

fn amount(node: Element<'_, '_>, field: &'static str) -> Result<Option<u64>> {
    // Project stores work rates per hour even when the rate is displayed in another time unit.
    value(node, field)
        .map(|text| {
            resources::scaled(text, 5)
                .and_then(|n| n.try_into().ok())
                .with_context(|| format!("{field} exceeds supported rate precision or range"))
        })
        .transpose()
}

fn entry(node: Element<'_, '_>, kind: ResourceKind, mut rate: Rates) -> Result<Rates> {
    let material = kind == ResourceKind::Material;
    if let Some(standard) = amount(node, "StandardRate")? {
        rate.standard_detail
            .set_amount(standard, &mut rate.standard);
    }
    rate.standard_detail.display_unit = unit(
        node,
        "StandardRateFormat",
        material,
        rate.standard_detail.display_unit,
    )?;
    if kind == ResourceKind::Work {
        if let Some(overtime) = amount(node, "OvertimeRate")? {
            rate.overtime_detail
                .set_amount(overtime, &mut rate.overtime);
        }
        rate.overtime_detail.display_unit = unit(
            node,
            "OvertimeRateFormat",
            false,
            rate.overtime_detail.display_unit,
        )?;
    } else {
        ensure!(
            amount(node, "OvertimeRate")?.unwrap_or(0) == 0,
            "Only work resources can have an overtime rate"
        );
    }
    if let Some(fee) = cost(node, "CostPerUse")? {
        rate.per_use = fee.try_into()?;
    }
    Ok(rate)
}

pub(super) fn read(node: Element<'_, '_>, resource: &mut Resource) -> Result<()> {
    let base = entry(node, resource.kind, Rates::default())?;
    resource.standard_rate = base.standard;
    resource.cost_per_use = base.per_use;
    resource.planning.overtime_rate = base.overtime;
    resource.planning.standard_rate_detail = base.standard_detail;
    resource.planning.overtime_rate_detail = base.overtime_detail;
    let Some(entries) = child(node, "Rates") else {
        return Ok(());
    };

    let mut tables = BTreeMap::<_, Vec<_>>::new();
    for row in children(entries, "Rate") {
        let at = |field| {
            value(row, field)
                .and_then(parse_datetime)
                .filter(|at| is_project_date(at.date()))
                .with_context(|| format!("Invalid {field} date"))
        };
        let from = at("RatesFrom")?;
        let to = at("RatesTo")?;
        ensure!(
            from.second() == 0 && from.nanosecond() == 0 && to > from,
            "Rate changes must use whole minutes and have an end after their start"
        );
        tables
            .entry(table(row, "RateTable")?)
            .or_default()
            .push((from, to, row));
    }
    for (table, mut rows) in tables {
        ensure!(
            resource.kind != ResourceKind::Cost,
            "Cost resources use assignment amounts instead of rate tables"
        );
        rows.sort_unstable_by_key(|row| row.0);
        let mut previous: Option<NaiveDateTime> = None;
        let mut rate = if table == RateTable::A {
            base
        } else {
            Rates::default()
        };
        let mut rates = BTreeMap::new();
        if table != RateTable::A && rows[0].0 > first_date() {
            rates.insert(first_date(), rate);
        }
        for (from, to, row) in rows {
            ensure!(
                previous.is_none_or(|end| end <= from && from - end <= TimeDelta::minutes(1)),
                "Rate table {table:?} has overlapping periods or an interval with no rate"
            );
            rate = entry(row, resource.kind, rate)?;
            if !(table == RateTable::A && from == first_date() && rate == base) {
                rates.insert(from, rate);
            }
            previous = Some(to);
        }
        let end = previous.unwrap();
        ensure!(
            matches!(end.year(), 2049 | 2149)
                && end.month() == 12
                && end.day() == 31
                && end.hour() == 23
                && end.minute() == 59,
            "Rate table {table:?} needs a final open-ended period"
        );
        if !rates.is_empty() {
            resource.planning.rates.insert(table, rates);
        }
    }
    Ok(())
}

pub(super) fn write_fields(xml: &mut String, indent: usize, kind: ResourceKind, rate: Rates) {
    element(
        xml,
        indent,
        "StandardRate",
        resources::decimal(rate.standard_amount().into(), 5),
    );
    let format = if kind == ResourceKind::Material {
        8
    } else {
        unit_code(rate.standard_detail.display_unit)
    };
    element(xml, indent, "StandardRateFormat", format);
    if kind == ResourceKind::Work {
        element(
            xml,
            indent,
            "OvertimeRate",
            resources::decimal(rate.overtime_amount().into(), 5),
        );
        element(
            xml,
            indent,
            "OvertimeRateFormat",
            unit_code(rate.overtime_detail.display_unit),
        );
    }
    element(xml, indent, "CostPerUse", rate.per_use);
}

pub(super) fn selections(plan: &Plan) -> BTreeMap<ResourceId, BTreeSet<RateTable>> {
    let mut selected = BTreeMap::<_, BTreeSet<_>>::new();
    for task in plan.resources.tasks.values() {
        for (&resource, progress) in &task.planning.assignments {
            if progress.rate_table != RateTable::A {
                selected
                    .entry(resource)
                    .or_default()
                    .insert(progress.rate_table);
            }
        }
    }
    selected
}

pub(super) fn blank_alternate(resource: &mut Resource, table: RateTable) {
    if table != RateTable::A {
        resource
            .planning
            .rates
            .entry(table)
            .or_insert_with(|| BTreeMap::from([(first_date(), Rates::default())]));
    }
}

fn export_tables(resource: &Resource, selected: &BTreeSet<RateTable>) -> BTreeSet<RateTable> {
    resource
        .planning
        .rates
        .keys()
        .chain(selected)
        .copied()
        .chain([RateTable::A])
        .collect()
}

pub(super) fn check(
    resource: &Resource,
    selected: &BTreeSet<RateTable>,
    issues: &mut BTreeSet<String>,
) {
    if resource.planning.rates.is_empty() && selected.is_empty() {
        return;
    }
    if resource
        .planning
        .rates
        .values()
        .flat_map(BTreeMap::keys)
        .any(|&at| at < first_date() || at >= last_date())
    {
        issues.insert(format!(
            "Resource #{} has a rate change outside the Schedule XML date range",
            resource.id
        ));
    }
    let count = export_tables(resource, selected)
        .into_iter()
        .map(|table| {
            1 + resource
                .rate_changes(table, first_date(), last_date())
                .count()
        })
        .sum::<usize>();
    if count > 25 {
        issues.insert(format!(
            "Resource #{} exceeds the 25 rate periods in the Schedule XML schema",
            resource.id
        ));
    }
}

pub(super) fn write(xml: &mut String, resource: &Resource, selected: &BTreeSet<RateTable>) {
    if resource.planning.rates.is_empty() && selected.is_empty() {
        return;
    }
    xml.push_str("      <Rates>\n");
    for table in export_tables(resource, selected) {
        let mut from = first_date();
        for to in resource
            .rate_changes(table, from, last_date())
            .chain([last_date()])
        {
            xml.push_str("        <Rate>\n");
            element(xml, 10, "RatesFrom", from.format("%Y-%m-%dT%H:%M:%S"));
            element(xml, 10, "RatesTo", to.format("%Y-%m-%dT%H:%M:%S"));
            element(xml, 10, "RateTable", code(table));
            write_fields(xml, 10, resource.kind, resource.rates_at(table, from));
            xml.push_str("        </Rate>\n");
            from = to;
        }
    }
    xml.push_str("      </Rates>\n");
}
