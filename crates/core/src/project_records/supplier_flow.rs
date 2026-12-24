use std::collections::{BTreeMap, BTreeSet};

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::{PlanError, TaskDuration, TaskId, planning::valid_date};

use super::{ensure, nonblank};

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct SupplierFlow {
    pub required: u32,
    pub ordered: u32,
    pub released_on: Option<NaiveDate>,
    pub ordered_on: Option<NaiveDate>,
    pub fabrication_on: Option<NaiveDate>,
    pub shipped_on: Option<NaiveDate>,
    pub quoted_lead_time: Option<TaskDuration>,
    pub forecast_delivery: Option<NaiveDate>,
    pub alternative: String,
    pub anchors: BTreeMap<SupplierStage, TaskId>,
    pub events: Vec<MaterialEvent>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SupplierStage {
    Release,
    Order,
    Fabrication,
    Shipping,
    Delivery,
    Inspection,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct MaterialEvent {
    pub date: NaiveDate,
    pub lot: String,
    pub result: MaterialEventKind,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MaterialEventKind {
    Receipt {
        quantity: u32,
    },
    Inspection {
        accepted: u32,
        rejected: u32,
        inspector: String,
    },
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
pub struct MaterialAvailability {
    pub received: u32,
    pub accepted: u32,
    pub rejected: u32,
    pub awaiting_inspection: u32,
}

impl SupplierFlow {
    pub fn status(&self) -> &'static str {
        let Ok(quantity) = self.availability() else {
            return "Material quantities need review";
        };
        if self.required > 0 && quantity.accepted >= self.required {
            "Required quantity accepted"
        } else if quantity.accepted > 0 {
            "Partly accepted"
        } else if quantity.awaiting_inspection > 0 {
            "Received for inspection"
        } else if quantity.rejected > 0 {
            "Inspection rejected"
        } else if self.shipped_on.is_some() {
            "Shipped"
        } else if self.fabrication_on.is_some() {
            "In fabrication"
        } else if self.ordered_on.is_some() {
            "Ordered"
        } else if self.released_on.is_some() {
            "Released for order"
        } else {
            "Awaiting release"
        }
    }

    pub fn availability(&self) -> Result<MaterialAvailability, PlanError> {
        let mut available = MaterialAvailability::default();
        let mut open_lots = BTreeMap::new();
        let mut last = self.ordered_on;
        for event in &self.events {
            ensure(
                valid_date(event.date) && last.is_none_or(|date| event.date >= date),
                "Record receipt and inspection events in date order, after placing the order.",
            )?;
            let lot = event.lot.trim();
            ensure(nonblank(lot), "Enter the delivery lot for each event.")?;
            match &event.result {
                MaterialEventKind::Receipt { quantity } => {
                    ensure(
                        *quantity > 0 && *quantity <= self.ordered - available.received,
                        "Receipt quantities must be positive and cannot exceed the outstanding ordered quantity.",
                    )?;
                    ensure(
                        open_lots.insert(lot, *quantity).is_none(),
                        "Use a distinct lot for each receipt.",
                    )?;
                    available.received += quantity;
                }
                MaterialEventKind::Inspection {
                    accepted,
                    rejected,
                    inspector,
                } => {
                    let Some(remaining) = open_lots.get_mut(lot) else {
                        return Err(PlanError::Invalid(
                            "Record the lot receipt before inspecting it.".into(),
                        ));
                    };
                    let inspected = accepted
                        .checked_add(*rejected)
                        .filter(|quantity| *quantity > 0 && *quantity <= *remaining);
                    let Some(inspected) = inspected else {
                        return Err(PlanError::Invalid(
              "Inspect a positive quantity within the lot's remaining uninspected quantity.".into(),
            ));
                    };
                    ensure(nonblank(inspector), "Enter the inspector's name.")?;
                    *remaining -= inspected;
                    available.accepted += accepted;
                    available.rejected += rejected;
                }
            }
            last = Some(event.date);
        }
        available.awaiting_inspection =
            available.received - available.accepted - available.rejected;
        Ok(available)
    }

    pub(super) fn validate(&self, linked: &BTreeSet<TaskId>) -> Result<(), PlanError> {
        ensure(
            self.required > 0,
            "Enter a positive required material quantity.",
        )?;
        ensure(
            (self.ordered > 0) == self.ordered_on.is_some(),
            "Record the order date and ordered quantity together.",
        )?;
        let stage_dates = [
            self.released_on,
            self.ordered_on,
            self.fabrication_on,
            self.shipped_on,
        ];
        ensure(
            stage_dates.into_iter().flatten().all(valid_date)
                && stage_dates.into_iter().flatten().is_sorted(),
            "Record lifecycle dates in stage order.",
        )?;
        ensure(
            self.ordered_on.is_some()
                || (self.events.is_empty()
                    && self.fabrication_on.is_none()
                    && self.shipped_on.is_none()),
            "Record the order before fabrication, shipment or receipts.",
        )?;
        ensure(
            self.forecast_delivery.is_none_or(valid_date),
            "Enter a valid delivery forecast date.",
        )?;
        ensure(
            self.quoted_lead_time
                .is_none_or(|duration| !duration.length.is_zero()),
            "Enter a positive quoted lead time.",
        )?;
        ensure(
            self.anchors.values().all(|task| linked.contains(task)),
            "Choose a linked task for each supplier stage anchor.",
        )?;
        self.availability()?;
        Ok(())
    }
}
