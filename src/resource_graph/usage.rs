use chrono::NaiveDate;
use jacaplan_core::{PlanError, ResourceId, ResourcePeriod, ResourceUsagePeriod, Session};
use std::{collections::BTreeSet, ops::RangeInclusive};

#[derive(PartialEq)]
struct Query {
    revision: u64,
    resources: BTreeSet<ResourceId>,
    dates: RangeInclusive<NaiveDate>,
    period: ResourcePeriod,
}

#[derive(Default)]
pub(super) struct UsageCache {
    entry: Option<(Query, Vec<ResourceUsagePeriod>)>,
}

impl UsageCache {
    pub(super) fn periods(
        &mut self,
        session: &Session,
        resources: BTreeSet<ResourceId>,
        dates: RangeInclusive<NaiveDate>,
        period: ResourcePeriod,
    ) -> Result<&[ResourceUsagePeriod], PlanError> {
        let query = Query {
            revision: session.revision(),
            resources,
            dates,
            period,
        };
        if self.entry.as_ref().is_none_or(|(key, _)| *key != query) {
            let periods = session.schedule().resources.resource_usage(
                session.plan(),
                &query.resources,
                query.dates.clone(),
                period,
            )?;
            self.entry = Some((query, periods));
        }
        Ok(&self.entry.as_ref().unwrap().1)
    }
}
