use super::*;

/// Each line contributes to exactly one stage until it is rolled up.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Costs {
    pub scheduled: Price,
    pub committed: Price,
    pub actual: Price,
}

impl Costs {
    pub(super) fn leaf(status: Status, price: Price) -> Self {
        let mut costs = Self::default();
        *match status {
            Status::ToOrder => &mut costs.scheduled,
            Status::Ordered => &mut costs.committed,
            Status::Received => &mut costs.actual,
        } = price;
        costs
    }

    pub(super) fn add(&mut self, other: Self, quantity: u32) -> Result<(), PlanError> {
        for (dest, part) in [
            (&mut self.scheduled, other.scheduled),
            (&mut self.committed, other.committed),
            (&mut self.actual, other.actual),
        ] {
            dest.cents = part
                .cents
                .checked_mul(quantity.into())
                .and_then(|cost| dest.cents.checked_add(cost))
                .ok_or_else(overflow)?;
            dest.estimated |= part.estimated;
        }
        self.scheduled
            .cents
            .checked_add(self.committed.cents)
            .and_then(|sum| sum.checked_add(self.actual.cents))
            .ok_or_else(overflow)?;
        Ok(())
    }

    pub fn forecast(self) -> Price {
        Price {
            cents: self.scheduled.cents + self.committed.cents + self.actual.cents,
            estimated: self.scheduled.estimated
                || self.committed.estimated
                || self.actual.estimated,
        }
    }

    /// By value. A zero-value BOM has no percentage denominator.
    pub fn progress(self, received_only: bool) -> String {
        let total = self.forecast().cents;
        let value = self.actual.cents
            + if received_only {
                0
            } else {
                self.committed.cents
            };
        if total == 0 {
            return "—".into();
        }
        if value == total {
            return "100%".into();
        }
        if value == 0 {
            return "0%".into();
        }
        let percent = 100.0 * value as f64 / total as f64;
        if percent >= 99.95 {
            return ">99.9%".into();
        }
        if percent < 0.05 {
            return "<0.1%".into();
        }
        let text = format!("{percent:.1}");
        format!("{}%", text.trim_end_matches(".0"))
    }
}

fn overflow() -> PlanError {
    invalid("The assembly price exceeds the supported range.")
}

/// Per-line budgets are keyed by stable IDs. The dated project budget includes
/// ancestor quantities and survives reordering, removal and price changes.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Budget {
    pub lines: BTreeMap<ItemId, Price>,
    pub total: Price,
    pub daily: BTreeMap<NaiveDate, Price>,
    /// Older budgets have only line prices and aggregate cash flow. Keep the
    /// original leaf allocations independent of later changes to the BOM.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub purchases: BTreeMap<ItemId, SavedPurchase>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SavedPurchase {
    #[serde(with = "crate::rules::decimal")]
    pub cost: u128,
    pub cost_date: NaiveDate,
    pub start: chrono::NaiveDateTime,
    pub finish: chrono::NaiveDateTime,
    pub duration: TaskDuration,
}

impl Budget {
    pub(crate) fn capture(plan: &crate::Plan, forecast: &Forecast) -> Result<Self, PlanError> {
        let calendar = Timetable::from_epoch(plan, NaiveDate::from_ymd_opt(1, 1, 1).unwrap());
        let mut purchases = BTreeMap::new();
        plan.procurement.visit_project_costs(|item, price| {
            let d = &item.details;
            let finish = forecast.available[&item.id].datetime();
            // Back up from the scheduled arrival to the first minute of
            // the wait, skipping non-working time for working durations.
            let (start, duration) = if let Some(received) = d.received_date {
                let start = d.ordered_date.unwrap_or(received).and_time(NaiveTime::MIN);
                (
                    start,
                    TaskDuration {
                        length: crate::WorkDuration::from_minutes(
                            (finish - start).num_minutes() as u64
                        ),
                        basis: crate::DurationBasis::Elapsed,
                        estimated: None,
                    },
                )
            } else {
                let end = calendar.minute(finish);
                let minutes = d.lead_time.length.minutes();
                let start = if d.lead_time.basis.is_working() {
                    calendar.shift(end, -(minutes as i64))?
                } else {
                    end.checked_sub(minutes).ok_or(PlanError::DateRange)?
                };
                (calendar.point(start)?.datetime(), d.lead_time)
            };
            purchases.insert(
                item.id,
                SavedPurchase {
                    cost: price.cents,
                    cost_date: forecast.cost_dates[&item.id],
                    start,
                    finish,
                    duration,
                },
            );
            Ok(())
        })?;
        Ok(Self {
            purchases,
            lines: forecast
                .costs
                .iter()
                .map(|(&id, cost)| (id, cost.forecast()))
                .collect(),
            total: forecast.total_price,
            daily: forecast
                .daily
                .iter()
                .map(|(&date, cost)| (date, cost.forecast()))
                .collect(),
        })
    }

    /// Saved, quantity-adjusted costs by purchase. No summary or consumer
    /// is charged for the same purchase a second time.
    pub fn project_costs(&self, book: &Book) -> BTreeMap<ItemId, u128> {
        if self.purchases.is_empty() {
            legacy_costs(book, self)
        } else {
            self.purchases.iter().map(|(&id, p)| (id, p.cost)).collect()
        }
    }

    pub(crate) fn valid(&self, book: &Book, project_cost: u128) -> bool {
        self.lines.len() <= MAX_TASKS
            && self.valid_purchases()
            && self.lines.iter().all(|(id, line)| {
                (1..=book.last_id).contains(&id.0) && line.cents <= self.total.cents
            })
            && self.daily.keys().copied().all(valid_date)
            && self
                .daily
                .values()
                .try_fold(0_u128, |sum, price| sum.checked_add(price.cents))
                == Some(self.total.cents)
            && self.total.cents <= project_cost
    }

    fn valid_purchases(&self) -> bool {
        if self.purchases.is_empty() {
            return true;
        }
        let mut daily = BTreeMap::<NaiveDate, u128>::new();
        for (id, purchase) in &self.purchases {
            if !self.lines.contains_key(id)
                || !crate::rules::valid_minute(purchase.start)
                || !crate::rules::valid_minute(purchase.finish)
                || purchase.finish < purchase.start
                || purchase.duration.length.minutes()
                    > (purchase.finish - purchase.start).num_minutes() as u64
            {
                return false;
            }
            let amount = daily.entry(purchase.cost_date).or_default();
            let Some(total) = amount.checked_add(purchase.cost) else {
                return false;
            };
            *amount = total;
        }
        daily.len() == self.daily.len()
            && daily.iter().all(|(date, &cost)| {
                self.daily
                    .get(date)
                    .is_some_and(|price| price.cents == cost)
            })
    }
}

impl Book {
    /// Visit each purchase once with all assembly quantities included, as in project cash flow.
    pub fn visit_project_costs(
        &self,
        mut visit: impl FnMut(&Item, Price) -> Result<(), PlanError>,
    ) -> Result<(), PlanError> {
        let mut parents = Vec::new();
        for (index, item) in self.items().iter().enumerate() {
            parents.truncate(item.depth);
            if self.is_summary(index) {
                parents.push(item.details.quantity);
                continue;
            }
            let d = &item.details;
            let mut price = Price {
                cents: u128::from(d.price_cents) * u128::from(d.quantity),
                estimated: d.price_estimated,
            };
            for &qty in &parents {
                price.cents = price
                    .cents
                    .checked_mul(u128::from(qty))
                    .ok_or_else(overflow)?;
            }
            visit(item, price)?;
        }
        Ok(())
    }
}

impl Forecast {
    pub(super) fn distribute(&mut self, book: &Book) -> Result<(), PlanError> {
        book.visit_project_costs(|item, price| {
            let day = self.cost_dates[&item.id];
            self.daily
                .entry(day)
                .or_default()
                .add(Costs::leaf(item.details.status(), price), 1)
        })
    }
}

// In older plans an assembly's line total includes its quantity, but each
// child's line is for one parent. Recover those multipliers from saved totals
// only when the hierarchy still reconciles to the saved project budget.
fn legacy_costs(book: &Book, budget: &Budget) -> BTreeMap<ItemId, u128> {
    let mut children = BTreeMap::<ItemId, u128>::new();
    let mut parents = Vec::new();
    let mut matched = 0;
    let mut root_cost = 0u128;
    for item in book.items() {
        parents.truncate(item.depth);
        if let Some(price) = budget.lines.get(&item.id) {
            matched += 1;
            let sum = if let Some(&parent) = parents.last() {
                children.entry(parent).or_default()
            } else {
                &mut root_cost
            };
            let Some(amount) = sum.checked_add(price.cents) else {
                return BTreeMap::new();
            };
            *sum = amount;
        }
        parents.push(item.id);
    }
    if matched != budget.lines.len() || root_cost != budget.total.cents {
        return BTreeMap::new();
    }
    let mut factors = vec![1u128];
    let mut costs = BTreeMap::new();
    for (index, item) in book.items().iter().enumerate() {
        factors.truncate(item.depth + 1);
        let factor = factors[item.depth];
        let amount = budget.lines.get(&item.id).map_or(0, |p| p.cents);
        if book.is_summary(index) {
            let sum = children.get(&item.id).copied().unwrap_or(0);
            if amount == 0 && sum == 0 {
                factors.push(0);
            } else if sum > 0 && amount >= sum && amount.is_multiple_of(sum) {
                factors.push(factor * (amount / sum));
            } else {
                return BTreeMap::new();
            }
        } else if amount > 0 {
            costs.insert(item.id, amount * factor);
        }
    }
    costs
}
