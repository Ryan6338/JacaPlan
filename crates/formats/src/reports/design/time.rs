mod capacity;
mod history;

use super::{BoxRect, Drawing, MUTED, ReportData, Rgb, charts};
use chrono::{Datelike, Days, Months, NaiveDate, Weekday};
use history::{History, Subject, Window};
use jacaplan_core::{
    EarnedValue, EarnedValueReport,
    report::{
        ReportAppearance, ReportChart, ReportChartCategoryKey, ReportPeriod, ReportPointKey,
        ReportSeriesKey, ReportTimeChart, ReportTimeData, ReportTimeMeasure, ReportTimeScope,
    },
};
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
pub(super) struct Bucket {
    pub from: NaiveDate,
    pub through: NaiveDate,
}

pub(super) struct TimeSeries {
    pub legend: Vec<String>,
    pub unit: String,
    pub points: Vec<charts::Point>,
    pub grouped: usize,
    estimated: bool,
    notes: Vec<&'static str>,
    caption: Option<String>,
    pub keys: Vec<ReportSeriesKey>,
}

pub(super) fn chart_limit(style: ReportChart, body: BoxRect) -> usize {
    if style.horizontal() {
        (body.height - 60.0) / 23.0
    } else {
        body.width / 46.0
    }
    .floor()
    .max(1.0) as usize
}

impl ReportData<'_> {
    pub(super) fn time_chart(
        &self,
        out: &mut Drawing,
        body: BoxRect,
        accent: Rgb,
        options: &ReportTimeChart,
        appearance: &ReportAppearance,
    ) {
        let elements = appearance.chart;
        if body.height < 72.0 {
            out.text(
                body.x,
                body.y,
                body.width,
                11.0,
                MUTED,
                "Chart needs more height",
            );
            return;
        }
        let Some(mut series) = self.time_series(options, chart_limit(options.style, body)) else {
            out.text(
                body.x,
                body.y,
                body.width,
                11.0,
                MUTED,
                "No data for the selected scope or dates",
            );
            return;
        };
        let filter = &appearance.chart_filter;
        let visible = charts::visible_indices(series.keys.iter().copied(), filter);
        if visible.is_empty() {
            out.text(
                body.x,
                body.y,
                body.width,
                11.0,
                MUTED,
                "All chart series are hidden",
            );
            return;
        }
        if !filter.hidden_categories.is_empty() {
            series.points.retain(|point| {
                point.key.as_ref().is_none_or(|key| {
                    !filter
                        .hidden_categories
                        .contains(&ReportChartCategoryKey::Point(key.clone()))
                })
            });
            if series.points.is_empty() {
                out.text(
                    body.x,
                    body.y,
                    body.width,
                    11.0,
                    MUTED,
                    "All chart categories are hidden",
                );
                return;
            }
        }
        let combination = (options.style == ReportChart::Combination).then(|| {
            let values: Vec<_> = series
                .keys
                .iter()
                .map(|&key| (key, key.time_unit(&series.unit)))
                .collect();
            charts::visible_combo(&values, appearance, &visible)
        });
        if visible.len() != series.keys.len() {
            series.keys = visible.iter().map(|&index| series.keys[index]).collect();
            series.legend = visible
                .iter()
                .map(|&index| std::mem::take(&mut series.legend[index]))
                .collect();
            for point in &mut series.points {
                point.values = visible.iter().map(|&index| point.values[index]).collect();
            }
        }
        let formats: Vec<_> = series
            .keys
            .iter()
            .map(|&key| appearance.series_format(key))
            .collect();
        let colors = charts::style::series_colors(accent, elements.palette, &formats, &visible);
        let columns = ((body.width / 106.0) as usize)
            .max(1)
            .min(series.legend.len());
        let legend_height = if elements.legend {
            series.legend.len().div_ceil(columns) as f32 * 14.0
        } else {
            0.0
        };
        if legend_height + 52.0 > body.height {
            out.text(
                body.x,
                body.y,
                body.width,
                11.0,
                MUTED,
                "Use fewer series or enlarge the chart",
            );
            return;
        }
        let names: Vec<_> = series.legend.iter().map(String::as_str).collect();
        let plotted = charts::CartesianChart {
            points: &series.points,
            colors: &colors,
            formats: &formats,
            names: &names,
            keys: &series.keys,
            percentage_source: false,
            style: options.style,
            elements,
            axis_titles: &appearance.axis_titles,
            combo: combination.as_deref(),
        };
        plotted.legend(out, body, columns, 14.0);
        let mut values = series
            .points
            .iter()
            .flat_map(|point| point.values.iter().flatten())
            .peekable();
        if values.peek().is_none() {
            out.text(
                body.x,
                body.y + legend_height + 3.0,
                body.width,
                11.0,
                MUTED,
                series
                    .notes
                    .first()
                    .copied()
                    .unwrap_or("No data for this range"),
            );
            return;
        }
        let unit = combination.as_deref().map_or_else(
            || charts::unit_caption(&series.unit, options.style, elements.data_table),
            |series| std::borrow::Cow::Owned(charts::combo::axis_caption(series)),
        );
        let caption = match series.caption {
            Some(caption) if !unit.is_empty() => format!("{caption}  ·  {unit}"),
            Some(caption) => caption,
            None => unit.into_owned(),
        };
        if elements.axes && !caption.is_empty() {
            out.text(
                body.x,
                body.y + legend_height + 2.0,
                body.width,
                9.0,
                MUTED,
                caption,
            );
        }
        let mut notes: Vec<_> = series.notes.into_iter().map(str::to_owned).collect();
        if series.estimated {
            notes.push("Includes estimated earned value".into());
        }
        if series.grouped > 1 {
            notes.push(format!("Each point spans up to {} periods", series.grouped));
        }
        let footer = if notes.is_empty() { 0.0 } else { 13.0 };
        let heading = legend_height + 15.0;
        let plot = BoxRect {
            y: body.y + heading,
            height: body.height - heading - footer,
            ..body
        };
        charts::cartesian_chart(out, plot, plotted);
        if !notes.is_empty() {
            out.text(
                body.x,
                body.y + body.height - 11.0,
                body.width,
                9.0,
                MUTED,
                notes.join(" · "),
            );
        }
    }

    pub(super) fn time_series(
        &self,
        options: &ReportTimeChart,
        limit: usize,
    ) -> Option<TimeSeries> {
        if !options.valid() {
            return None;
        }
        if options.data == ReportTimeData::ResourceCapacity {
            return self.capacity_series(options, limit);
        }
        let (subjects, missing) = self.time_subjects(&options.scope);
        if subjects.is_empty() {
            return None;
        }
        let measures = options.measures();
        let earned_report = matches!(
            options.data,
            ReportTimeData::EarnedValue
                | ReportTimeData::EarnedVariance
                | ReportTimeData::EarnedIndices
        );
        let saved = self
            .plan
            .baseline_at(options.baseline)
            .filter(|_| earned_report || measures.iter().copied().any(needs_baseline));
        let mut histories: Vec<_> = subjects
            .iter()
            .map(|&subject| History::new(subject, self, saved, options.data, options.costs))
            .collect();
        let automatic_from = histories
            .iter()
            .filter_map(|row| row.first)
            .min()
            .unwrap_or(self.plan.start);
        let automatic_through = histories
            .iter()
            .filter_map(|row| row.last)
            .max()
            .unwrap_or(automatic_from);
        let (buckets, grouped) = buckets(
            options.period,
            options.from.unwrap_or(automatic_from),
            options.through.unwrap_or(automatic_through),
            limit,
            self.plan.report_week_start,
        )?;
        let include_year = buckets.first()?.from.year() != buckets.last()?.through.year();
        let (legend, caption) = if options.scope.compares() {
            (
                self.comparison_labels(&subjects),
                Some(measures[0].label().to_owned()),
            )
        } else {
            let caption = if !matches!(options.scope, ReportTimeScope::Project) {
                Some(subjects[0].name(self.plan).to_owned())
            } else if options.data == ReportTimeData::CashFlow
                && options.costs != Default::default()
            {
                Some(options.costs.label().to_owned())
            } else {
                None
            };
            (
                measures
                    .iter()
                    .map(|measure| measure.label().to_owned())
                    .collect(),
                caption,
            )
        };
        let currency = self.plan.resources.currency.as_str();
        let same_currency = saved.is_none_or(|baseline| baseline.currency == currency);
        let baseline_only = measures.iter().all(|measure| is_baseline_cost(*measure));
        let display_currency = match options.data {
            ReportTimeData::EarnedValue | ReportTimeData::EarnedVariance => {
                saved.map_or(currency, |baseline| &baseline.currency)
            }
            ReportTimeData::CashFlow if baseline_only => {
                saved.map_or(currency, |baseline| &baseline.currency)
            }
            _ => currency,
        };
        let unit = options.data.unit_label(display_currency);
        let mut notes = Vec::new();
        if missing {
            notes.push("Some selected tasks or resources are unavailable");
        }
        if measures.iter().any(|measure| needs_baseline(*measure))
            && histories.iter().any(|row| row.baseline.is_none())
        {
            notes.push("Some selected series have no baseline in this slot");
        }
        if histories.iter().any(|row| row.undated)
            && options.data == ReportTimeData::CashFlow
            && !baseline_only
        {
            notes.push("Some costs are undated");
        }
        if !same_currency
            && !baseline_only
            && (earned_report || measures.iter().copied().any(is_baseline_cost))
        {
            notes.push("Actual and baseline currencies differ");
        }

        let mut estimated = false;
        let mut baseline_periods_missing = false;
        let mut points = Vec::with_capacity(buckets.len());
        for bucket in buckets {
            let as_of = bucket.through.min(self.status_date);
            let historic = bucket.from <= self.status_date;
            let scheduled_ev = earned_report.then(|| {
                EarnedValueReport::calculate(
                    self.plan,
                    self.schedule,
                    bucket.through,
                    options.baseline,
                )
            });
            let partial_ev = (earned_report && historic && as_of != bucket.through).then(|| {
                EarnedValueReport::calculate(self.plan, self.schedule, as_of, options.baseline)
            });
            let historic_ev = if historic {
                partial_ev.as_ref().or(scheduled_ev.as_ref())
            } else {
                None
            };
            let mut values = Vec::with_capacity(histories.len() * measures.len());
            for row in &mut histories {
                let actual_ev = historic_ev
                    .map(|report| row.subject.earned(report))
                    .unwrap_or_default();
                estimated |= actual_ev.earned_is_estimate;
                let window = row.read(bucket, self.status_date);
                let sample = Sample {
                    bucket,
                    as_of,
                    historic,
                    row,
                    window,
                    earned_report,
                    baseline_cost_comparable: baseline_only || same_currency,
                    same_currency,
                    planned_ev: scheduled_ev
                        .as_ref()
                        .and_then(|report| row.subject.earned(report).planned),
                    actual_ev,
                };
                for &measure in measures {
                    let value = sample.value(measure);
                    baseline_periods_missing |= value.is_none()
                        && row.baseline.is_some()
                        && (measure == ReportTimeMeasure::BaselineWorkRemaining
                            || (sample.baseline_cost_comparable && is_baseline_cost(measure)));
                    values.push(value);
                }
            }
            points.push(charts::Point {
                label: label(
                    options.period,
                    bucket.from,
                    bucket.through,
                    grouped,
                    include_year,
                ),
                values,
                date: Some(bucket.through),
                key: Some(ReportPointKey::Period {
                    from: bucket.from,
                    through: bucket.through,
                }),
            });
        }
        if baseline_periods_missing {
            notes.push("Some periods have insufficient dated baseline detail");
        }
        let keys = if options.scope.compares() {
            subjects
                .iter()
                .filter_map(|subject| match *subject {
                    Subject::Task(index) => Some(ReportSeriesKey::Task(self.plan.tasks[index].id)),
                    Subject::Resource(id) => Some(ReportSeriesKey::Resource(id)),
                    Subject::Project => None,
                })
                .collect()
        } else {
            measures
                .iter()
                .copied()
                .map(ReportSeriesKey::Measure)
                .collect()
        };
        Some(TimeSeries {
            legend,
            unit: unit.into(),
            points,
            grouped,
            estimated,
            notes,
            caption,
            keys,
        })
    }

    fn comparison_labels(&self, subjects: &[Subject]) -> Vec<String> {
        let mut occurrences = BTreeMap::new();
        for subject in subjects {
            *occurrences.entry(subject.name(self.plan)).or_insert(0) += 1;
        }
        let mut outlines = None;
        subjects
            .iter()
            .map(|subject| {
                let name = subject.name(self.plan);
                if occurrences[name] == 1 {
                    return name.to_owned();
                }
                match subject {
                    Subject::Task(index) => {
                        let numbers = outlines.get_or_insert_with(|| self.plan.outline_numbers());
                        format!("{} {name}", numbers[*index])
                    }
                    Subject::Resource(id) => format!("{name} ({})", id.0),
                    Subject::Project => name.to_owned(),
                }
            })
            .collect()
    }

    fn time_subjects(&self, scope: &ReportTimeScope) -> (Vec<Subject>, bool) {
        let mut missing = false;
        let tasks = |ids: &[jacaplan_core::TaskId], missing: &mut bool| {
            let mut rows = std::collections::BTreeSet::new();
            ids.iter()
                .filter_map(|&id| match self.plan.index(id) {
                    Some(index) => rows.insert(index).then_some(Subject::Task(index)),
                    None => {
                        *missing = true;
                        None
                    }
                })
                .collect()
        };
        let resources = |ids: &[jacaplan_core::ResourceId], missing: &mut bool| {
            let mut rows = std::collections::BTreeSet::new();
            ids.iter()
                .filter_map(|&id| {
                    if self.plan.resources.pool.contains_key(&id) {
                        rows.insert(id).then_some(Subject::Resource(id))
                    } else {
                        *missing = true;
                        None
                    }
                })
                .collect()
        };
        let subjects = match scope {
            ReportTimeScope::Project => vec![Subject::Project],
            ReportTimeScope::Task(id) => tasks(&[*id], &mut missing),
            ReportTimeScope::CompareTasks(ids) => tasks(ids, &mut missing),
            ReportTimeScope::Resource(id) => resources(&[*id], &mut missing),
            ReportTimeScope::CompareResources(ids) => resources(ids, &mut missing),
            ReportTimeScope::TopLevelTasks => self
                .plan
                .tasks
                .iter()
                .enumerate()
                .filter(|(index, task)| task.depth == 0 && self.schedule.rows[*index].active)
                .map(|(index, _)| Subject::Task(index))
                .collect(),
        };
        (subjects, missing)
    }
}

struct Sample<'a> {
    bucket: Bucket,
    as_of: NaiveDate,
    historic: bool,
    row: &'a History,
    window: Window,
    earned_report: bool,
    baseline_cost_comparable: bool,
    same_currency: bool,
    planned_ev: Option<u128>,
    actual_ev: EarnedValue,
}

impl Sample<'_> {
    fn value(&self, measure: ReportTimeMeasure) -> Option<f64> {
        use ReportTimeMeasure::*;
        let through = self.bucket.through;
        let saved = self.row.baseline.as_ref();
        let baseline_cost = || {
            saved
                .filter(|_| self.baseline_cost_comparable)
                .map(|history| &history.cost)
        };
        let hours = |minutes: u128| minutes as f64 / 60.0;
        let money = |cents: u128| cents as f64 / 100.0;
        let historic_cost = self.historic && !self.row.undated;
        match measure {
            ScheduledWorkRemaining => Some(hours(
                self.row.work.saturating_sub(self.window.cumulative.work),
            )),
            ActualWorkRemaining => self.historic.then(|| {
                hours(
                    self.row
                        .work
                        .saturating_sub(self.window.actual_cumulative.actual_work),
                )
            }),
            BaselineWorkRemaining => saved.and_then(|row| {
                row.work
                    .through(through)
                    .map(|done| hours(row.work.total.saturating_sub(done)))
            }),
            ScheduledTasksRemaining => Some(remaining(&self.row.task_finishes, through)),
            ActualTasksRemaining => self.historic.then(|| {
                self.row.task_finishes.len().saturating_sub(
                    self.row
                        .actual_task_finishes
                        .partition_point(|&day| day <= self.as_of),
                ) as f64
            }),
            BaselineTasksRemaining => (!self.row.baseline_task_finishes.is_empty())
                .then(|| remaining(&self.row.baseline_task_finishes, through)),
            ScheduledCost => Some(money(self.window.period.cost)),
            ActualCost if self.earned_report => self
                .actual_ev
                .actual
                .filter(|_| self.same_currency)
                .map(money),
            ActualCost => historic_cost.then(|| money(self.window.actual_cost)),
            RemainingCost => Some(money(
                self.window
                    .period
                    .cost
                    .saturating_sub(self.window.period.actual_cost),
            )),
            BaselineCost => baseline_cost()
                .and_then(|curve| curve.within(self.bucket))
                .map(money),
            CumulativeCost => Some(money(self.window.cumulative.cost)),
            CumulativeActualCost => {
                historic_cost.then(|| money(self.window.actual_cumulative.actual_cost))
            }
            CumulativeBaselineCost => baseline_cost()
                .and_then(|curve| curve.through(through))
                .map(money),
            PlannedValue => self.planned_ev.map(money),
            EarnedValue => self.actual_ev.earned.map(money),
            ScheduleVariance => self
                .actual_ev
                .schedule_variance
                .map(|value| value as f64 / 100.0),
            CostVariance => self
                .actual_ev
                .cost_variance
                .map(|value| value as f64 / 100.0),
            SchedulePerformance => self.actual_ev.schedule_index,
            CostPerformance => self.actual_ev.cost_index,
            WorkDemand | WorkCapacity | OverallocatedWork | PeakBooking | PeakCapacity => None,
        }
    }
}

fn remaining(dates: &[NaiveDate], through: NaiveDate) -> f64 {
    (dates.len() - dates.partition_point(|date| *date <= through)) as f64
}

fn is_baseline_cost(measure: ReportTimeMeasure) -> bool {
    matches!(
        measure,
        ReportTimeMeasure::BaselineCost | ReportTimeMeasure::CumulativeBaselineCost
    )
}

fn needs_baseline(measure: ReportTimeMeasure) -> bool {
    use ReportTimeMeasure::*;
    matches!(
        measure,
        BaselineCost
            | CumulativeBaselineCost
            | BaselineWorkRemaining
            | BaselineTasksRemaining
            | PlannedValue
            | EarnedValue
            | ScheduleVariance
            | CostVariance
            | SchedulePerformance
            | CostPerformance
    )
}

pub(super) fn buckets(
    period: ReportPeriod,
    from: NaiveDate,
    through: NaiveDate,
    limit: usize,
    week_start: Weekday,
) -> Option<(Vec<Bucket>, usize)> {
    if from > through {
        return None;
    }
    let origin = beginning(period, from, week_start)?;
    let last = beginning(period, through, week_start)?;
    let count = match period {
        ReportPeriod::Day => (last - origin).num_days(),
        ReportPeriod::Week => (last - origin).num_weeks(),
        ReportPeriod::Month | ReportPeriod::Quarter | ReportPeriod::Year => {
            let months =
                (last.year() - origin.year()) * 12 + last.month0() as i32 - origin.month0() as i32;
            i64::from(months / months_per(period) as i32)
        }
    } as usize
        + 1;
    let grouped = count.div_ceil(limit.max(1));
    let mut buckets = Vec::with_capacity(count.div_ceil(grouped));
    let mut cursor = origin;
    for index in (0..count).step_by(grouped) {
        let end = if index + grouped >= count {
            through
        } else {
            advance(period, cursor, grouped as u32)?.pred_opt()?
        };
        buckets.push(Bucket {
            from: cursor.max(from),
            through: end,
        });
        if index + grouped < count {
            cursor = end.succ_opt()?;
        }
    }
    Some((buckets, grouped))
}

fn beginning(period: ReportPeriod, date: NaiveDate, week_start: Weekday) -> Option<NaiveDate> {
    match period {
        ReportPeriod::Day => Some(date),
        ReportPeriod::Week => {
            date.checked_sub_days(Days::new(u64::from(date.weekday().days_since(week_start))))
        }
        ReportPeriod::Month | ReportPeriod::Quarter | ReportPeriod::Year => {
            let size = months_per(period);
            NaiveDate::from_ymd_opt(date.year(), date.month0() / size * size + 1, 1)
        }
    }
}

fn months_per(period: ReportPeriod) -> u32 {
    match period {
        ReportPeriod::Quarter => 3,
        ReportPeriod::Year => 12,
        _ => 1,
    }
}

fn advance(period: ReportPeriod, date: NaiveDate, count: u32) -> Option<NaiveDate> {
    match period {
        ReportPeriod::Day => date.checked_add_days(Days::new(u64::from(count))),
        ReportPeriod::Week => date.checked_add_days(Days::new(u64::from(count) * 7)),
        _ => date.checked_add_months(Months::new(count.checked_mul(months_per(period))?)),
    }
}

fn label(
    period: ReportPeriod,
    from: NaiveDate,
    through: NaiveDate,
    grouped: usize,
    include_year: bool,
) -> String {
    if grouped > 1 {
        return through.format("%d %b '%y").to_string();
    }
    match period {
        ReportPeriod::Day | ReportPeriod::Week => through
            .format(if include_year { "%d %b '%y" } else { "%d %b" })
            .to_string(),
        ReportPeriod::Month => from.format("%b '%y").to_string(),
        ReportPeriod::Quarter => format!("Q{} {}", from.month0() / 3 + 1, from.year()),
        ReportPeriod::Year => from.year().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jacaplan_core::{
        Accrual, AssignmentAmount, Command, FULL_UNITS, FixedCost, Resource, ResourceId,
        ResourceKind, Session, TaskId, TaskProgressEdit, TaskResources,
        report::{ReportChart, ReportTemplate},
    };

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 1, day).unwrap()
    }

    #[test]
    fn capacity_chart_uses_live_bookings_and_calendars_after_leveling() {
        use jacaplan_core::{LevelOptions, Plan};

        let mut session = Session::new(Plan::new("Motor controls", date(5))).unwrap();
        session
            .execute(Command::SaveResource(Resource::new(
                ResourceId(0),
                "Controls engineer",
                ResourceKind::Work,
            )))
            .unwrap();
        let resource = *session.plan().resources.pool.keys().next().unwrap();
        for name in ["Drive tuning", "Aisle navigation"] {
            let id = session
                .execute(Command::Add {
                    after: None,
                    name: name.into(),
                    duration: "1d".parse().unwrap(),
                    predecessors: Vec::new(),
                })
                .unwrap()
                .unwrap();
            let mut settings = TaskResources::default();
            settings
                .assignments
                .insert(resource, AssignmentAmount::WorkUnits(FULL_UNITS));
            session
                .execute(Command::SetTaskResources { id, settings })
                .unwrap();
        }

        let mut chart = ReportTimeChart::new(ReportTimeData::ResourceCapacity);
        chart.scope = ReportTimeScope::Resource(resource);
        chart.from = Some(date(5));
        chart.through = Some(date(9));
        let plotted = |session: &Session| {
            ReportData::at(session.plan(), session.schedule(), date(5))
                .time_series(&chart, 10)
                .unwrap()
                .points
                .pop()
                .unwrap()
                .values
        };
        assert_eq!(
            plotted(&session),
            [Some(16.0), Some(40.0), Some(8.0), Some(200.0), Some(100.0)]
        );
        session
            .execute(Command::ApplyLeveling(LevelOptions::default()))
            .unwrap();
        assert_eq!(
            plotted(&session),
            [Some(16.0), Some(40.0), Some(0.0), Some(100.0), Some(100.0)]
        );
    }

    #[test]
    fn time_charts_keep_the_status_cutoff_and_count_fixed_cost_once() {
        let mut plan = crate::parse_native(include_bytes!(
            "../../../../../examples/parallel-tracks.jplan"
        ))
        .unwrap();
        plan.resources.status_date = Some(date(10));
        let mut session = Session::new(plan).unwrap();
        for (id, cents, accrual) in [(2, 800, Accrual::Start), (3, 3000, Accrual::Finish)] {
            session
                .execute(Command::SetFixedCost {
                    task: TaskId(id),
                    cost: FixedCost { cents, accrual },
                })
                .unwrap();
        }
        session
            .execute(Command::CaptureBaselineSlot {
                slot: 4,
                saved_on: date(9),
            })
            .unwrap();
        session
            .execute(Command::SetTaskProgress {
                id: TaskId(2),
                edit: TaskProgressEdit::Percent(Some(100)),
            })
            .unwrap();
        let data = ReportData::at(session.plan(), session.schedule(), date(15));
        let mut options = ReportTimeChart {
            data: ReportTimeData::CashFlow,
            costs: Default::default(),
            period: ReportPeriod::Week,
            baseline: 4,
            style: ReportChart::Line,
            scope: ReportTimeScope::Project,
            measures: Vec::new(),
            from: Some(date(9)),
            through: Some(date(15)),
        };
        let cash = data.time_series(&options, 10).unwrap();
        assert!(data.assignments_by_task.get().is_none());
        assert_eq!(cash.points[0].values, [Some(8.0), Some(8.0), Some(8.0)]);
        assert_eq!(cash.points[1].values, [Some(30.0), None, Some(38.0)]);
        options.scope = ReportTimeScope::Task(TaskId(2));
        let scoped = data.time_series(&options, 10).unwrap();
        assert!(data.assignments_by_task.get().is_some());
        assert_eq!(scoped.points[0].values, [Some(8.0), Some(8.0), Some(8.0)]);
        assert_eq!(scoped.points[1].values, [Some(0.0), None, Some(8.0)]);
        options.scope = ReportTimeScope::Project;
        options.from = Some(date(10));
        let clipped = data.time_series(&options, 10).unwrap();
        assert_eq!(clipped.points[0].values, [Some(0.0), Some(0.0), Some(8.0)]);

        options.from = Some(date(9));
        options.data = ReportTimeData::EarnedValue;
        let earned = data.time_series(&options, 10).unwrap();
        assert_eq!(earned.points[0].values, [Some(8.0), Some(8.0), Some(8.0)]);
        assert_eq!(earned.points[1].values, [Some(38.0), None, None]);

        options.data = ReportTimeData::TaskBurndown;
        let tasks = data.time_series(&options, 10).unwrap();
        assert_eq!(tasks.points[0].values, [Some(3.0), Some(4.0), Some(3.0)]);
        assert_eq!(tasks.points[1].values, [Some(0.0), None, Some(0.0)]);
    }

    #[test]
    fn project_cash_flow_separates_purchases_and_keeps_the_original_spend_dates() {
        use ReportTimeMeasure::*;
        use jacaplan_core::{
            Plan, WorkDuration,
            procurement::{Details, Edit, ItemId},
            report::ReportCostScope,
        };
        let mut s = Session::new(Plan::new("Budget", date(5))).unwrap();
        s.execute(Command::Add {
            name: "Build".into(),
            after: None,
            duration: WorkDuration::DAY,
            predecessors: vec![],
        })
        .unwrap();
        s.execute(Command::SetFixedCost {
            task: TaskId(1),
            cost: FixedCost {
                cents: 2000,
                accrual: Accrual::Start,
            },
        })
        .unwrap();
        let mut d = Details {
            name: "Pump".into(),
            quantity: 2,
            price_cents: 1500,
            price_estimated: true,
            supplier: String::new(),
            part_number: String::new(),
            planned_date: Some(date(6)),
            ordered_date: None,
            received_date: None,
            lead_time: "1d".parse().unwrap(),
            predecessors: Default::default(),
            required_by: Default::default(),
        };
        s.execute(Command::Procurement(Edit::Add {
            after: None,
            details: d.clone(),
        }))
        .unwrap();
        s.execute(Command::CaptureBaselineSlot {
            slot: 2,
            saved_on: date(5),
        })
        .unwrap();
        let mut chart = ReportTimeChart {
            measures: vec![
                ScheduledCost,
                ActualCost,
                BaselineCost,
                CumulativeCost,
                CumulativeBaselineCost,
            ],
            period: ReportPeriod::Day,
            from: Some(date(5)),
            through: Some(date(8)),
            baseline: 2,
            ..ReportTimeChart::new(ReportTimeData::CashFlow)
        };
        let values = |s: &Session, chart: &ReportTimeChart, index: usize| {
            let data = ReportData::at(s.plan(), s.schedule(), date(9));
            data.time_series(chart, 10).unwrap().points[index]
                .values
                .clone()
        };
        assert_eq!(
            values(&s, &chart, 1),
            [Some(30.), Some(0.), Some(30.), Some(50.), Some(50.)]
        );
        d.ordered_date = Some(date(7));
        d.price_cents = 1800;
        s.execute(Command::Procurement(Edit::Update {
            id: ItemId(1),
            details: d.clone(),
        }))
        .unwrap();
        assert_eq!(
            values(&s, &chart, 2),
            [Some(36.), Some(0.), Some(0.), Some(56.), Some(50.)]
        );
        d.received_date = Some(date(8));
        s.execute(Command::Procurement(Edit::Update {
            id: ItemId(1),
            details: d,
        }))
        .unwrap();
        chart.costs = ReportCostScope::Procurement;
        assert_eq!(
            values(&s, &chart, 1),
            [Some(0.), Some(0.), Some(30.), Some(0.), Some(30.)]
        );
        assert_eq!(
            values(&s, &chart, 3),
            [Some(36.), Some(36.), Some(0.), Some(36.), Some(30.)]
        );
        chart.costs = ReportCostScope::ExcludingProcurement;
        assert_eq!(
            values(&s, &chart, 3),
            [Some(0.), Some(0.), Some(0.), Some(20.), Some(20.)]
        );
        chart.scope = ReportTimeScope::Task(TaskId(1));
        chart.costs = ReportCostScope::Combined;
        assert_eq!(values(&s, &chart, 3)[3], Some(20.));
    }

    #[test]
    fn timeline_groups_adjacent_periods_and_preserves_partial_range_edges() {
        let first = NaiveDate::from_ymd_opt(2025, 11, 27).unwrap();
        let last = NaiveDate::from_ymd_opt(2026, 7, 3).unwrap();
        let (quarters, stride) =
            buckets(ReportPeriod::Quarter, first, last, 2, Weekday::Mon).unwrap();
        assert_eq!(stride, 2);
        assert_eq!(quarters.len(), 2);
        assert_eq!(quarters[0].from, first);
        assert_eq!(
            quarters[0].through,
            NaiveDate::from_ymd_opt(2026, 3, 31).unwrap()
        );
        assert_eq!(quarters[1].from, quarters[0].through.succ_opt().unwrap());
        assert_eq!(quarters[1].through, last);
    }

    #[test]
    fn cash_flow_compares_phases_and_resources_on_the_same_periods() {
        let mut plan = crate::parse_native(include_bytes!(
            "../../../../../examples/parallel-tracks.jplan"
        ))
        .unwrap();
        plan.resources.status_date = Some(date(15));
        let mut session = Session::new(plan).unwrap();
        for (name, task, rate) in [
            ("Bench crew", TaskId(2), 1000),
            ("Field crew", TaskId(6), 2000),
        ] {
            let mut resource = Resource::new(ResourceId(0), name, ResourceKind::Work);
            resource.standard_rate = rate;
            session.execute(Command::SaveResource(resource)).unwrap();
            let resource = *session.plan().resources.pool.keys().next_back().unwrap();
            let mut settings = TaskResources::default();
            settings
                .assignments
                .insert(resource, AssignmentAmount::WorkUnits(FULL_UNITS));
            session
                .execute(Command::SetTaskResources { id: task, settings })
                .unwrap();
        }
        session
            .execute(Command::SetFixedCost {
                task: TaskId(2),
                cost: FixedCost {
                    cents: 800,
                    accrual: Accrual::Start,
                },
            })
            .unwrap();
        session
            .execute(Command::CaptureBaselineSlot {
                slot: 4,
                saved_on: date(9),
            })
            .unwrap();

        let data = ReportData::at(session.plan(), session.schedule(), date(15));
        let report = ReportTemplate::CashFlow.create("Cash flow".into());
        let mut charts = report.pages[0]
            .blocks
            .iter()
            .map(|block| match &block.content {
                jacaplan_core::report::ReportContent::TimeChart { chart } => chart.clone(),
                _ => panic!("cash flow chart"),
            });
        let mut chart = charts.next().unwrap();
        assert_eq!(chart.style, ReportChart::Column);
        assert_eq!(chart.period, ReportPeriod::Quarter);
        let quarters = data.time_series(&chart, 10).unwrap();
        assert_eq!(
            quarters.legend,
            ["Hardware", "Field readiness", "Release to field"]
        );
        assert_eq!(
            quarters.points[0].values,
            [Some(88.0), Some(160.0), Some(0.0)]
        );
        assert_eq!(quarters.points[0].label, "Q1 2026");
        assert!(quarters.points[0].date.is_some());
        let mut block = report.pages[0].blocks[0].clone();
        block.appearance.chart.data_table = true;
        let drawing = data.block(&block);
        for text in ["88", "160", "Q1 2026"] {
            assert!(drawing.0.iter().any(|mark| {
                matches!(mark, super::super::Mark::Text { text: drawn, .. } if drawn == text)
            }));
        }
        assert_eq!(
            charts.next().unwrap().measures(),
            &[ReportTimeMeasure::CumulativeCost]
        );

        chart.period = ReportPeriod::Week;
        chart.scope = ReportTimeScope::CompareTasks(vec![TaskId(4), TaskId(1), TaskId(999)]);
        chart.measures = vec![ReportTimeMeasure::CumulativeCost];
        chart.from = Some(date(10));
        chart.through = Some(date(15));
        let phases = data.time_series(&chart, 10).unwrap();
        assert_eq!(phases.legend, ["Field readiness", "Hardware"]);
        assert_eq!(phases.points[0].values, [Some(0.0), Some(88.0)]);
        assert_eq!(phases.points[1].values, [Some(160.0), Some(88.0)]);
        assert!(
            phases
                .notes
                .contains(&"Some selected tasks or resources are unavailable")
        );

        chart.baseline = 4;
        chart.scope = ReportTimeScope::Resource(ResourceId(1));
        chart.from = Some(date(9));
        chart.measures = vec![
            ReportTimeMeasure::ScheduledCost,
            ReportTimeMeasure::BaselineCost,
        ];
        let resource = data.time_series(&chart, 10).unwrap();
        assert_eq!(resource.points[0].values, [Some(80.0), Some(80.0)]);
        assert_eq!(resource.points[1].values, [Some(0.0), Some(0.0)]);

        let mut changed_currency = session.plan().clone();
        changed_currency.resources.currency = "AUD".into();
        let changed = ReportData::at(&changed_currency, session.schedule(), date(15));
        let mixed = changed.time_series(&chart, 10).unwrap();
        assert_eq!(mixed.unit, "AUD");
        assert_eq!(mixed.points[0].values, [Some(80.0), None]);
        assert!(
            mixed
                .notes
                .contains(&"Actual and baseline currencies differ")
        );
        chart.measures = vec![ReportTimeMeasure::BaselineCost];
        let saved = changed.time_series(&chart, 10).unwrap();
        assert_eq!(saved.unit, "USD");
        assert_eq!(saved.points[0].values, [Some(80.0)]);

        chart.scope = ReportTimeScope::CompareResources(vec![ResourceId(1), ResourceId(2)]);
        chart.data = ReportTimeData::WorkBurndown;
        chart.measures = vec![ReportTimeMeasure::ScheduledWorkRemaining];
        let resources = data.time_series(&chart, 10).unwrap();
        assert_eq!(resources.legend, ["Bench crew", "Field crew"]);
        assert_eq!(resources.points[0].values, [Some(0.0), Some(8.0)]);
        assert_eq!(resources.points[1].values, [Some(0.0), Some(0.0)]);
    }
}
