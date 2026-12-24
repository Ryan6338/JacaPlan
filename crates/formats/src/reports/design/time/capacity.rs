use super::{ReportData, TimeSeries, buckets, charts, label};
use chrono::Datelike;
use jacaplan_core::{
    FULL_UNITS, MINUTES_PER_HOUR, ResourceKind, ResourceUsagePeriod,
    report::{
        ReportPointKey, ReportSeriesKey, ReportTimeChart, ReportTimeMeasure, ReportTimeScope,
    },
};
use std::collections::BTreeSet;

impl ReportData<'_> {
    pub(super) fn capacity_series(
        &self,
        chart: &ReportTimeChart,
        limit: usize,
    ) -> Option<TimeSeries> {
        let work_resource = |resource: &jacaplan_core::Resource| {
            resource.kind == ResourceKind::Work && !resource.budget
        };
        let (resources, caption) = match chart.scope {
            ReportTimeScope::Project => (
                self.plan
                    .resources
                    .pool
                    .values()
                    .filter(|resource| work_resource(resource))
                    .map(|resource| resource.id)
                    .collect(),
                "All work resources".into(),
            ),
            ReportTimeScope::Resource(id) => (
                BTreeSet::from([id]),
                self.plan
                    .resources
                    .pool
                    .get(&id)
                    .filter(|resource| work_resource(resource))?
                    .name
                    .clone(),
            ),
            _ => return None,
        };
        if resources.is_empty() {
            return None;
        }
        let scheduled_from = self
            .schedule
            .start
            .map_or(self.plan.start, |start| start.date);
        let scheduled_through = self
            .schedule
            .finish
            .map_or(scheduled_from, |finish| finish.date);
        let from = chart.from.unwrap_or_else(|| {
            chart
                .through
                .map_or(scheduled_from, |through| through.min(scheduled_from))
        });
        let through = chart.through.unwrap_or(scheduled_through.max(from));
        let (buckets, grouped) = buckets(
            chart.period,
            from,
            through,
            limit,
            self.plan.report_week_start,
        )?;
        let usage = self
            .schedule
            .resources
            .resource_usage_for_periods(
                self.plan,
                &resources,
                buckets.iter().map(|bucket| bucket.from..=bucket.through),
            )
            .ok()?;
        let measures = chart.measures();
        let points = usage
            .iter()
            .map(|row| charts::Point {
                label: label(
                    chart.period,
                    row.from,
                    row.through,
                    grouped,
                    from.year() != through.year(),
                ),
                values: measures
                    .iter()
                    .map(|&measure| capacity_measure(measure, row))
                    .collect(),
                date: Some(row.through),
                key: Some(ReportPointKey::Period {
                    from: row.from,
                    through: row.through,
                }),
            })
            .collect();
        Some(TimeSeries {
            legend: measures
                .iter()
                .map(|measure| measure.label().into())
                .collect(),
            unit: "hours".into(),
            points,
            grouped,
            estimated: false,
            notes: if measures.contains(&ReportTimeMeasure::PeakBooking)
                || measures.contains(&ReportTimeMeasure::PeakCapacity)
            {
                vec!["Peak units use 100% per full-time resource"]
            } else {
                Vec::new()
            },
            caption: Some(caption),
            keys: measures
                .iter()
                .copied()
                .map(ReportSeriesKey::Measure)
                .collect(),
        })
    }
}

fn capacity_measure(measure: ReportTimeMeasure, row: &ResourceUsagePeriod) -> Option<f64> {
    let hours = MINUTES_PER_HOUR as f64;
    let hour_units = hours * f64::from(FULL_UNITS);
    let percent = 100.0 / f64::from(FULL_UNITS);
    Some(match measure {
        ReportTimeMeasure::WorkDemand => row.work_minutes as f64 / hours,
        ReportTimeMeasure::WorkCapacity => row.capacity as f64 / hour_units,
        ReportTimeMeasure::OverallocatedWork => row.excess as f64 / hour_units,
        ReportTimeMeasure::PeakBooking => row.peak_units as f64 * percent,
        ReportTimeMeasure::PeakCapacity => row.available_units as f64 * percent,
        _ => return None,
    })
}
