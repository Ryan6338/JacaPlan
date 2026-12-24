use super::{ReportData, ResourceRow};
use chrono::{NaiveDate, NaiveDateTime};
use jacaplan_core::{
    CalculatedField, CustomFieldId, CustomValue, FieldScope, ResourceKind, TaskDuration, Timing,
    report::{
        ReportComparison, ReportField as Field, ReportMatch, ReportOrder, ReportOutline,
        ReportQuery, ReportRule, ReportSeries, ReportSource,
    },
};
use std::{borrow::Cow, cmp::Ordering};

#[derive(Clone, Copy)]
pub(super) enum Row<'a> {
    Task(usize, &'a Timing),
    Resource(&'a ResourceRow<'a>),
}

impl<'a> ReportData<'a> {
    pub(super) fn rows(&self, source: ReportSource, query: &ReportQuery) -> Vec<Row<'_>> {
        let baseline = self.plan.baseline_at(query.baseline);
        let same_currency =
            baseline.is_some_and(|saved| saved.currency == self.plan.resources.currency);
        let status = self.status_date;
        let mut rows: Vec<_> = match source.scope() {
            FieldScope::Task => self
                .schedule
                .rows
                .iter()
                .enumerate()
                .filter_map(|(index, timing)| {
                    let task = &self.plan.tasks[index];
                    let summary = self.plan.is_summary(index);
                    if source != ReportSource::AllTasks && (!timing.active || !timing.scheduled) {
                        return None;
                    }
                    let outline = match query.outline {
                        ReportOutline::Detail => !summary,
                        ReportOutline::All => true,
                        ReportOutline::ThroughLevel(level) => task.depth < usize::from(level),
                    };
                    if !outline {
                        return None;
                    }
                    let saved = || baseline.and_then(|baseline| baseline.tasks.get(&task.id));
                    let show = match source {
                        ReportSource::Critical => timing.critical(),
                        ReportSource::CriticalTasks => {
                            timing.percent_complete < 100 && timing.critical()
                        }
                        ReportSource::Milestones => timing.milestone,
                        ReportSource::OpenMilestones => {
                            timing.milestone && timing.percent_complete < 100
                        }
                        ReportSource::UpcomingMilestones => {
                            timing.milestone
                                && timing.percent_complete < 100
                                && timing.finish.date >= status
                        }
                        ReportSource::LateTasks => task_status(timing, status) == TaskStatus::Late,
                        ReportSource::SlippingTasks => saved()
                            .and_then(|saved| saved.finish)
                            .is_some_and(|finish| timing.finish.datetime() > finish),
                        ReportSource::CurrentWeek => {
                            timing.start.date <= self.week.finish
                                && timing.finish.date >= self.week.start
                        }
                        ReportSource::ActualWorkThisWeek => self.weekly_work(index).actual > 0,
                        ReportSource::OpenDueTasks => {
                            timing.percent_complete < 100 && timing.finish.date <= status
                        }
                        ReportSource::NextWeek => {
                            timing.percent_complete < 100
                                && timing.actual_start.is_none_or(|start| start.date > status)
                                && self.week.contains_next_start(timing.start.date)
                        }
                        ReportSource::TaskOverruns => {
                            same_currency
                                && saved().is_some_and(|saved| {
                                    self.schedule
                                        .resources
                                        .task_progress
                                        .get(&task.id)
                                        .is_some_and(|current| {
                                            current.actual_cost > saved.usage.cost
                                        })
                                })
                        }
                        _ => true,
                    };
                    show.then_some(Row::Task(index, timing))
                })
                .collect(),
            FieldScope::Resource => self
                .resources
                .iter()
                .filter(|row| match source {
                    ReportSource::WorkResources => row.kind == ResourceKind::Work,
                    ReportSource::AssignedWorkResources => {
                        row.kind == ResourceKind::Work && row.assigned
                    }
                    ReportSource::WorkAndMaterialResources => row.kind != ResourceKind::Cost,
                    ReportSource::Overallocated => row.overallocated,
                    ReportSource::ResourceOverruns => {
                        same_currency
                            && baseline
                                .and_then(|saved| saved.resources.get(&row.id))
                                .is_some_and(|saved| row.actual_cost > saved.cost)
                    }
                    _ => true,
                })
                .map(Row::Resource)
                .collect(),
        };
        if !query.filter.rules.is_empty() {
            let rules: Vec<_> = query.filter.rules.iter().map(Condition::new).collect();
            rows.retain(|&row| {
                let mut outcomes = rules
                    .iter()
                    .map(|rule| rule.matches(self.cell(row, rule.field, query.baseline)));
                match query.filter.mode {
                    ReportMatch::All => outcomes.all(|matches| matches),
                    ReportMatch::Any => outcomes.any(|matches| matches),
                }
            });
        }
        if query.sort.is_some() || query.group.is_some() {
            rows.sort_by_cached_key(|&row| {
                let group = query
                    .group
                    .map(|field| self.cell(row, field, query.baseline).sort_value(false));
                let order = query.sort.map(|ReportOrder { field, descending }| {
                    self.cell(row, field, query.baseline).sort_value(descending)
                });
                (group, order)
            });
        }
        rows
    }

    pub(super) fn cell<'b>(&'b self, row: Row<'b>, field: Field, slot: u8) -> Cell<'b> {
        let (field, slot) = match field {
            Field::BaselineStartAt(saved) => (Field::BaselineStart, saved),
            Field::BaselineFinishAt(saved) => (Field::BaselineFinish, saved),
            _ => (field, slot),
        };
        match row {
            Row::Task(index, timing) => self.task_cell(index, timing, field, slot),
            Row::Resource(row) => self.resource_cell(row, field, slot),
        }
    }

    fn task_cell(&self, index: usize, timing: &Timing, field: Field, slot: u8) -> Cell<'_> {
        let task = &self.plan.tasks[index];
        let resources = &self.schedule.resources;
        let baseline = self.plan.baseline_at(slot);
        let saved = || baseline.and_then(|baseline| baseline.tasks.get(&task.id));
        let work = || {
            resources
                .task_totals
                .get(&task.id)
                .map_or(0, |totals| i128::from(totals.0.minutes()))
        };
        let cost = || {
            resources
                .task_totals
                .get(&task.id)
                .map_or(0, |totals| totals.1)
        };
        let progress = || {
            resources
                .task_progress
                .get(&task.id)
                .copied()
                .unwrap_or_default()
        };
        let currency = &self.plan.resources.currency;
        let date = |point: Option<jacaplan_core::SchedulePoint>| {
            point.map_or(Cell::Blank, |at| Cell::Date(at.datetime()))
        };
        match field {
            Field::Name => Cell::Text(Cow::Borrowed(&task.name)),
            Field::Id => Cell::Integer(i64::from(task.id.0)),
            Field::Start => date(timing.scheduled.then_some(timing.start)),
            Field::Finish => date(timing.scheduled.then_some(timing.finish)),
            Field::Duration if timing.scheduled => Cell::Duration(timing.duration_input()),
            Field::ActualDuration if timing.scheduled => Cell::Duration(TaskDuration {
                estimated: None,
                length: timing.actual_duration,
                basis: timing.duration_basis,
            }),
            Field::RemainingDuration if timing.scheduled => Cell::Duration(TaskDuration {
                estimated: None,
                length: timing.remaining_duration,
                basis: timing.duration_basis,
            }),
            Field::Progress if timing.scheduled => Cell::Percent(timing.percent_complete),
            Field::Status => {
                Cell::Text(Cow::Borrowed(task_status(timing, self.status_date).label()))
            }
            Field::MilestoneStatus if timing.active && timing.scheduled && timing.milestone => {
                Cell::Text(Cow::Borrowed(
                    ReportSeries::MilestoneStatus.summary_categories()
                        [milestone_status(timing, self.status_date)],
                ))
            }
            Field::ActualStart => date(timing.actual_start),
            Field::ActualFinish => date(timing.actual_finish),
            Field::Deadline => timing.deadline.map_or(Cell::Blank, Cell::Date),
            Field::Slack => timing.slack.map_or(Cell::Blank, |slack| {
                let minutes = i128::from(slack.minutes());
                Cell::Work(if timing.negative_slack {
                    -minutes
                } else {
                    minutes
                })
            }),
            Field::Work => Cell::Work(work()),
            Field::ActualWork => Cell::Work(i128::from(progress().actual_work.minutes())),
            Field::WorkThisWeek if timing.scheduled => {
                Cell::Work(self.weekly_work(index).scheduled as i128)
            }
            Field::ActualWorkThisWeek if timing.scheduled => {
                Cell::Work(self.weekly_work(index).actual as i128)
            }
            Field::WorkCompletion if timing.scheduled => Cell::Percent(work_completion(
                u128::from(progress().actual_work.minutes()),
                work() as u128,
            )),
            Field::RemainingWork => Cell::Work(i128::from(progress().remaining_work.minutes())),
            Field::Cost => Cell::money(cost(), currency),
            Field::ActualCost => Cell::money(progress().actual_cost, currency),
            Field::RemainingCost => {
                Cell::money(cost().saturating_sub(progress().actual_cost), currency)
            }
            Field::BaselineStart => saved()
                .and_then(|saved| saved.start)
                .map_or(Cell::Blank, Cell::Date),
            Field::BaselineFinish => saved()
                .and_then(|saved| saved.finish)
                .map_or(Cell::Blank, Cell::Date),
            Field::BaselineDuration => saved().map_or(Cell::Blank, |saved| {
                Cell::Duration(TaskDuration {
                    estimated: None,
                    length: saved.duration,
                    basis: saved.duration_basis,
                })
            }),
            Field::BaselineWork => saved().map_or(Cell::Blank, |saved| {
                Cell::Work(i128::from(saved.usage.work.minutes()))
            }),
            Field::BaselineCost => baseline
                .zip(saved())
                .map_or(Cell::Blank, |(baseline, saved)| {
                    Cell::money(saved.usage.cost, &baseline.currency)
                }),
            Field::WorkVariance => saved().map_or(Cell::Blank, |saved| {
                Cell::Work(work() - i128::from(saved.usage.work.minutes()))
            }),
            Field::CostVariance | Field::ActualCostVariance => baseline
                .zip(saved())
                .filter(|(baseline, _)| baseline.currency == *currency)
                .map_or(Cell::Blank, |(_, saved)| {
                    let current = if field == Field::ActualCostVariance {
                        progress().actual_cost
                    } else {
                        cost()
                    };
                    Cell::difference(current, saved.usage.cost, currency)
                }),
            Field::Critical if timing.scheduled => Cell::Flag(timing.critical()),
            Field::ResourceNames => {
                let names = self
                    .plan
                    .resources
                    .tasks
                    .get(&task.id)
                    .into_iter()
                    .flat_map(|settings| settings.assignments.keys())
                    .filter_map(|id| self.plan.resources.pool.get(id))
                    .map(|resource| resource.name.as_str())
                    .collect::<Vec<_>>();
                Cell::Text(Cow::Owned(names.join(", ")))
            }
            Field::Custom(id) => self.custom(id, task.id.0),
            _ => Cell::Blank,
        }
    }

    fn resource_cell<'b>(&'b self, row: &'b ResourceRow<'b>, field: Field, slot: u8) -> Cell<'b> {
        let currency = &self.plan.resources.currency;
        let baseline = self.plan.baseline_at(slot);
        let saved = || baseline.and_then(|baseline| baseline.resources.get(&row.id));
        match field {
            Field::Name => Cell::Text(Cow::Borrowed(row.name)),
            Field::Id => Cell::Integer(i64::from(row.id.0)),
            Field::Kind => Cell::Text(Cow::Owned(row.kind.to_string())),
            Field::Group => Cell::Text(Cow::Borrowed(row.group)),
            Field::Work => Cell::Work(row.work as i128),
            Field::ActualWork => Cell::Work(row.actual_work as i128),
            Field::WorkCompletion => Cell::Percent(work_completion(row.actual_work, row.work)),
            Field::RemainingWork => Cell::Work(row.remaining_work as i128),
            Field::Cost => Cell::money(row.cost, currency),
            Field::ActualCost => Cell::money(row.actual_cost, currency),
            Field::RemainingCost => Cell::money(row.cost.saturating_sub(row.actual_cost), currency),
            Field::BaselineWork => saved().map_or(Cell::Blank, |saved| {
                Cell::Work(i128::from(saved.work.minutes()))
            }),
            Field::BaselineCost => baseline
                .zip(saved())
                .map_or(Cell::Blank, |(baseline, saved)| {
                    Cell::money(saved.cost, &baseline.currency)
                }),
            Field::WorkVariance => saved().map_or(Cell::Blank, |saved| {
                Cell::Work(row.work as i128 - i128::from(saved.work.minutes()))
            }),
            Field::CostVariance | Field::ActualCostVariance => baseline
                .zip(saved())
                .filter(|(baseline, _)| baseline.currency == *currency)
                .map_or(Cell::Blank, |(_, saved)| {
                    let current = if field == Field::ActualCostVariance {
                        row.actual_cost
                    } else {
                        row.cost
                    };
                    Cell::difference(current, saved.cost, currency)
                }),
            Field::Overallocated => Cell::Flag(row.overallocated),
            Field::Custom(id) => self.custom(id, row.id.0),
            _ => Cell::Blank,
        }
    }

    fn custom(&self, id: CustomFieldId, row: u32) -> Cell<'_> {
        match self.schedule.custom_value(self.plan, id, row) {
            Some(CustomValue::Text(text)) => Cell::Text(Cow::Borrowed(text)),
            Some(CustomValue::Number(value)) => value.parse().map_or(Cell::Blank, Cell::Decimal),
            Some(CustomValue::Flag(value)) => Cell::Flag(*value),
            Some(CustomValue::Date(at)) => Cell::CustomDate(*at),
            Some(CustomValue::Duration(duration)) => Cell::Duration(*duration),
            Some(CustomValue::Cost(cents)) => Cell::Money(
                *cents < 0,
                u128::from(cents.unsigned_abs()),
                &self.plan.resources.currency,
            ),
            None if matches!(
                self.schedule.calculated_custom_value(id, row),
                Some(CalculatedField::OutOfRange)
            ) =>
            {
                Cell::Error
            }
            None => Cell::Blank,
        }
    }
}

fn work_completion(actual: u128, total: u128) -> u8 {
    (actual * 100).checked_div(total).unwrap_or(0).min(100) as u8
}

pub(super) fn milestone_status(timing: &Timing, status: NaiveDate) -> usize {
    if timing.percent_complete == 100 {
        return 0;
    }
    match timing.finish.date.cmp(&status) {
        Ordering::Less => 1,
        Ordering::Equal => 2,
        Ordering::Greater => 3,
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum TaskStatus {
    Inactive,
    Unscheduled,
    Complete,
    Future,
    OnSchedule,
    Late,
}

impl TaskStatus {
    fn label(self) -> &'static str {
        match self {
            Self::Inactive => "Inactive",
            Self::Unscheduled => "Unscheduled",
            Self::Complete => "Complete",
            Self::Future => "Future task",
            Self::OnSchedule => "On schedule",
            Self::Late => "Late",
        }
    }
}

/// Compare progress against the scheduled working portion through the end of
/// the previous day. Calendar gaps and splits add no expected progress.
fn task_status(timing: &Timing, status: NaiveDate) -> TaskStatus {
    use TaskStatus::*;
    if !timing.active {
        return Inactive;
    }
    if !timing.scheduled {
        return Unscheduled;
    }
    if timing.percent_complete == 100 {
        return Complete;
    }
    if timing.start.date > status {
        return Future;
    }
    if timing.duration.is_zero() {
        return if timing.finish.date < status {
            Late
        } else {
            OnSchedule
        };
    }
    let cutoff = status.and_hms_opt(0, 0, 0).unwrap();
    // The scheduler omits display segments for ordinary calendar tasks.
    if timing.work_segments.is_empty() {
        let remaining = timing.remaining_start.unwrap_or(timing.start).datetime();
        return if remaining < cutoff { Late } else { OnSchedule };
    }
    let expected = timing
        .work_segments
        .iter()
        .filter(|(start, _)| start.datetime() < cutoff)
        .map(|(_, finish)| finish.datetime().min(cutoff))
        .max();
    if expected.is_some_and(|expected| timing.progress_edge().is_none_or(|edge| edge < expected)) {
        Late
    } else {
        OnSchedule
    }
}

pub(super) enum Cell<'a> {
    Blank,
    Error,
    Text(Cow<'a, str>),
    Integer(i64),
    Decimal(f64),
    Date(NaiveDateTime),
    CustomDate(NaiveDateTime),
    Percent(u8),
    Duration(TaskDuration),
    Work(i128),
    Money(bool, u128, &'a str),
    Flag(bool),
}

impl Cell<'_> {
    pub(super) fn date(&self) -> Option<NaiveDate> {
        match self {
            Self::Date(value) | Self::CustomDate(value) => Some(value.date()),
            _ => None,
        }
    }

    fn money(cents: u128, currency: &str) -> Cell<'_> {
        Cell::Money(false, cents, currency)
    }

    fn difference(current: u128, baseline: u128, currency: &str) -> Cell<'_> {
        Cell::Money(current < baseline, current.abs_diff(baseline), currency)
    }

    pub(super) fn text(self) -> String {
        match self {
            Self::Blank => String::new(),
            Self::Error => "#Error".into(),
            Self::Text(text) => text.into_owned(),
            Self::Integer(value) => value.to_string(),
            Self::Decimal(value) => value.to_string(),
            Self::Date(at) => at.date().to_string(),
            Self::CustomDate(at) => at.format("%Y-%m-%d %H:%M").to_string(),
            Self::Percent(value) => format!("{value}%"),
            Self::Duration(value) => value.to_string(),
            Self::Work(minutes) => format!("{:.1} h", minutes as f64 / 60.0),
            Self::Money(negative, cents, currency) => {
                let sign = if negative { "-" } else { "" };
                format!(
                    "{currency} {sign}{}",
                    jacaplan_core::display_minor_units(cents)
                )
            }
            Self::Flag(value) => if value { "Yes" } else { "No" }.into(),
        }
    }

    pub(super) fn measure(&self, currency: &str) -> Option<f64> {
        Some(match self {
            Self::Decimal(value) => *value,
            Self::Percent(value) => f64::from(*value),
            Self::Duration(value) => value.length.minutes() as f64 / 60.0,
            Self::Work(value) => *value as f64 / 60.0,
            Self::Money(negative, cents, unit) if *unit == currency => {
                let value = *cents as f64 / 100.0;
                if *negative { -value } else { value }
            }
            _ => return None,
        })
    }

    fn sort_value(self, descending: bool) -> SortValue {
        let value = match self {
            Self::Blank | Self::Error => None,
            Self::Text(text) if text.is_empty() => None,
            Self::Text(text) => Some(OrderValue::Text(text.to_lowercase())),
            Self::Integer(value) => Some(OrderValue::Integer(i128::from(value))),
            Self::Decimal(value) => Some(OrderValue::Number(value)),
            Self::Date(at) | Self::CustomDate(at) => Some(OrderValue::Date(at)),
            Self::Percent(value) => Some(OrderValue::Integer(i128::from(value))),
            Self::Duration(value) => Some(OrderValue::Integer(i128::from(value.length.minutes()))),
            Self::Work(value) => Some(OrderValue::Integer(value)),
            Self::Money(negative, magnitude, _) => Some(OrderValue::Money(negative, magnitude)),
            Self::Flag(value) => Some(OrderValue::Integer(i128::from(value))),
        };
        SortValue { value, descending }
    }
}

enum OrderValue {
    Text(String),
    Integer(i128),
    Number(f64),
    Date(NaiveDateTime),
    Money(bool, u128),
}

struct Condition {
    field: Field,
    comparison: ReportComparison,
    text: String,
    number: Option<f64>,
    date: Option<NaiveDate>,
    flag: Option<bool>,
}

impl Condition {
    fn new(rule: &ReportRule) -> Self {
        let text = rule.value.trim().to_lowercase();
        let flag = match text.as_str() {
            "yes" | "true" | "1" => Some(true),
            "no" | "false" | "0" => Some(false),
            _ => None,
        };
        let number = text
            .trim_end_matches('%')
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite());
        Self {
            field: rule.field,
            comparison: rule.comparison,
            date: text.parse().ok(),
            text,
            flag,
            number,
        }
    }

    fn matches(&self, cell: Cell<'_>) -> bool {
        use ReportComparison::*;
        let blank =
            matches!(cell, Cell::Blank) || matches!(&cell, Cell::Text(text) if text.is_empty());
        match self.comparison {
            Blank => return blank,
            NotBlank => return !blank,
            _ if blank => return false,
            Contains | NotContains => {
                return cell.text().to_lowercase().contains(&self.text)
                    == (self.comparison == Contains);
            }
            _ => {}
        }
        let comparison = match &cell {
            Cell::Date(value) | Cell::CustomDate(value) => {
                self.date.map(|date| value.date().cmp(&date))
            }
            Cell::Flag(value) => self.flag.map(|flag| value.cmp(&flag)),
            Cell::Integer(value) => self
                .number
                .and_then(|number| (*value as f64).partial_cmp(&number)),
            Cell::Money(_, _, currency) => cell
                .measure(currency)
                .zip(self.number)
                .and_then(|(actual, target)| actual.partial_cmp(&target)),
            _ if self.field.unit().is_some() => cell
                .measure("")
                .zip(self.number)
                .and_then(|(actual, target)| actual.partial_cmp(&target)),
            _ => Some(cell.text().to_lowercase().cmp(&self.text)),
        };
        comparison.is_some_and(|order| match self.comparison {
            Equals => order.is_eq(),
            NotEqual => !order.is_eq(),
            Greater => order.is_gt(),
            AtLeast => !order.is_lt(),
            Less => order.is_lt(),
            AtMost => !order.is_gt(),
            _ => false,
        })
    }
}

struct SortValue {
    value: Option<OrderValue>,
    descending: bool,
}

impl Ord for SortValue {
    fn cmp(&self, other: &Self) -> Ordering {
        let order = match (&self.value, &other.value) {
            (Some(OrderValue::Text(a)), Some(OrderValue::Text(b))) => a.cmp(b),
            (Some(OrderValue::Integer(a)), Some(OrderValue::Integer(b))) => a.cmp(b),
            (Some(OrderValue::Number(a)), Some(OrderValue::Number(b))) => a.total_cmp(b),
            (Some(OrderValue::Date(a)), Some(OrderValue::Date(b))) => a.cmp(b),
            (Some(OrderValue::Money(true, a)), Some(OrderValue::Money(true, b))) => b.cmp(a),
            (Some(OrderValue::Money(a, x)), Some(OrderValue::Money(b, y))) => {
                b.cmp(a).then_with(|| x.cmp(y))
            }
            (None, Some(_)) => return Ordering::Greater,
            (Some(_), None) => return Ordering::Less,
            _ => Ordering::Equal,
        };
        if self.descending {
            order.reverse()
        } else {
            order
        }
    }
}

impl PartialOrd for SortValue {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for SortValue {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for SortValue {}
