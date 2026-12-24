use super::{Element, element, rates, value};
use anyhow::{Context, Result, bail};
use jacaplan_core::{Accrual, FixedCost};
use std::collections::BTreeSet;

pub(super) fn accrual(node: Element<'_, '_>, field: &'static str) -> Result<Option<Accrual>> {
    match value(node, field) {
        None => Ok(None),
        Some("1") => Ok(Some(Accrual::Start)),
        Some("2") => Ok(Some(Accrual::Prorated)),
        Some("3") => Ok(Some(Accrual::Finish)),
        Some(code) => bail!("Invalid {field}: {code}"),
    }
}

pub(super) fn code(accrual: Accrual) -> u8 {
    match accrual {
        Accrual::Start => 1,
        Accrual::Prorated => 2,
        Accrual::Finish => 3,
    }
}

pub(super) fn read(node: Element<'_, '_>, default: Accrual) -> Result<FixedCost> {
    Ok(FixedCost {
        cents: amount(node)?,
        accrual: accrual(node, "FixedCostAccrual")?.unwrap_or(default),
    })
}

pub(super) fn amount(node: Element<'_, '_>) -> Result<u64> {
    u64::try_from(rates::cost(node, "FixedCost")?.unwrap_or_default())
        .context("FixedCost exceeds the supported amount")
}

pub(super) fn write(xml: &mut String, input: FixedCost, default: Accrual) {
    if input.cents != 0 {
        element(xml, 6, "FixedCost", input.cents);
    }
    if input.cents != 0 || input.accrual != default {
        element(xml, 6, "FixedCostAccrual", code(input.accrual));
    }
}

pub(super) fn verify(
    node: Element<'_, '_>,
    label: &str,
    total: u128,
    actual: u128,
    issues: &mut BTreeSet<String>,
) -> Result<()> {
    for (field, cost) in [
        ("Cost", total),
        ("ActualCost", actual),
        ("RemainingCost", total - actual),
    ] {
        if rates::cost(node, field)?.is_some_and(|amount| amount != cost) {
            issues.insert(format!(
                "{label}: source {field} differs from recalculated cost"
            ));
        }
    }
    Ok(())
}
