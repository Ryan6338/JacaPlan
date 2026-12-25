use anyhow::{Context, Result, ensure};
use chrono::{Datelike, Days, NaiveDate};
use jacaplan_core::{
    BaselineAmount, BaselinePeriod, DailyUsage, Plan, ResourceId, Schedule, TaskId,
};
use rust_xlsxwriter::{ExcelDateTime, Format, Worksheet};
use std::{collections::BTreeMap, path::Path};

const COLUMNS: [&str; 19] = [
    "Series",
    "Task ID",
    "Task",
    "Phase",
    "Resource ID",
    "Resource",
    "Baseline slot",
    "Currency",
    "Period start",
    "Period finish",
    "Week starting",
    "Resolution",
    "Scheduled minutes",
    "Actual minutes",
    "Remaining minutes",
    "Overtime minutes",
    "Forecast cost (cents)",
    "Actual cost (cents)",
    "Baseline cost (cents)",
];

#[derive(Clone, Copy)]
struct Source<'a> {
    kind: &'a str,
    task: TaskId,
    resource: Option<ResourceId>,
    baseline: Option<u8>,
    currency: &'a str,
}

type Metrics = [Option<u128>; 7];

struct Table<'a> {
    sheet: &'a mut Worksheet,
    plan: &'a Plan,
    tasks: BTreeMap<TaskId, (&'a str, &'a str)>,
    date_format: Format,
    next: u32,
}

/// Export one fact table. Baseline work occupies the scheduled-minutes column on baseline rows.
pub fn save(path: &Path, plan: &Plan, schedule: &Schedule) -> Result<()> {
    ensure!(
        path.extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("xlsx")),
        "Use the .xlsx extension for the usage workbook."
    );
    let mut workbook = super::workbook::new()?;
    let sheet = workbook.add_worksheet().set_name("Usage")?;
    let mut table = Table::new(sheet, plan)?;
    for (&resource, assignments) in &schedule.resources.assignments {
        for assignment in assignments {
            let source = Source {
                kind: "Current assignment",
                task: assignment.task,
                resource: Some(resource),
                baseline: None,
                currency: &plan.resources.currency,
            };
            let mut measured = [0; 6];
            for (&date, day) in &assignment.daily {
                let values = daily(*day);
                for (total, value) in measured.iter_mut().zip(values) {
                    *total += value.unwrap_or_default();
                }
                table.row(source, Some((date, date)), "Day", values)?;
            }
            let total = [
                u128::from(assignment.work.minutes()),
                u128::from(assignment.actual_work.minutes()),
                u128::from(assignment.remaining_work.minutes()),
                u128::from(assignment.overtime_work.minutes()),
                assignment.cost,
                assignment.actual_cost,
            ];
            table.residual(source, total, measured)?;
        }
    }
    for (&task, fixed) in &schedule.resources.fixed_costs {
        let source = Source {
            kind: "Current fixed cost",
            task,
            resource: None,
            baseline: None,
            currency: &plan.resources.currency,
        };
        let mut measured = [0; 6];
        for (&date, day) in &fixed.daily {
            measured[4] += day.cost;
            measured[5] += day.actual_cost;
            table.row(
                source,
                Some((date, date)),
                "Day",
                [
                    None,
                    None,
                    None,
                    None,
                    Some(day.cost),
                    Some(day.actual_cost),
                    None,
                ],
            )?;
        }
        table.residual(
            source,
            [
                0,
                0,
                0,
                0,
                u128::from(fixed.total),
                u128::from(fixed.actual),
            ],
            measured,
        )?;
    }
    for (&date, costs) in &schedule.procurement.daily {
        table.row(
            Source {
                kind: "Current procurement",
                task: TaskId(0),
                resource: None,
                baseline: None,
                currency: &plan.resources.currency,
            },
            Some((date, date)),
            "Day",
            [
                None,
                None,
                None,
                None,
                Some(costs.forecast().cents),
                Some(costs.actual.cents),
                None,
            ],
        )?;
    }
    for (slot, saved) in plan.baselines() {
        let source = Source {
            kind: "Baseline assignment",
            task: TaskId(0),
            resource: None,
            baseline: Some(slot),
            currency: &saved.currency,
        };
        let mut represented = (0u128, 0u128);
        for (&task, assignments) in &saved.assignments {
            for (&resource, row) in assignments {
                let work = u128::from(row.usage.work.minutes());
                table.baseline(
                    Source {
                        task,
                        resource: Some(resource),
                        ..source
                    },
                    &row.usage.periods,
                    work,
                    row.usage.cost,
                )?;
                represented.0 += work;
                represented.1 += row.usage.cost;
            }
        }
        for (&task, row) in &saved.fixed_costs {
            let cost = u128::from(row.cents);
            table.baseline(
                Source {
                    task,
                    kind: "Baseline fixed cost",
                    ..source
                },
                &row.periods,
                0,
                cost,
            )?;
            represented.1 += cost;
        }
        if let Some(budget) = &saved.procurement {
            for (&date, price) in &budget.daily {
                table.row(
                    Source {
                        kind: "Baseline procurement",
                        ..source
                    },
                    Some((date, date)),
                    "Day",
                    [None, None, None, None, None, None, Some(price.cents)],
                )?;
                represented.1 += price.cents;
            }
        }
        let work = u128::from(saved.usage.work.minutes()).saturating_sub(represented.0);
        let cost = saved.usage.cost.saturating_sub(represented.1);
        if work != 0 || cost != 0 {
            table.row(
                Source {
                    kind: "Baseline undated project total",
                    ..source
                },
                None,
                "Undated",
                [Some(work), None, None, None, None, None, Some(cost)],
            )?;
        }
    }
    table
        .sheet
        .autofilter(0, 0, table.next.saturating_sub(1), COLUMNS.len() as u16 - 1)?;
    let guide = workbook.add_worksheet().set_name("Guide")?;
    guide.set_column_width(0, 110)?;
    for (row, instruction) in [
        "Insert a PivotTable from the Usage sheet. Use Phase and Week starting as rows and sum Scheduled minutes.",
        "Filter Series to Current assignment for hours, or include Current fixed cost and Current procurement for total project cost.",
        "For a baseline comparison, filter to one Baseline slot. Scheduled minutes contains saved work on baseline rows.",
        "Currency values are integer cents. A blank value is unavailable or inapplicable. Zero records a measured zero.",
        "An undated row holds a recorded amount without period detail. A saved period across weeks keeps its original bounds and no week label.",
    ].into_iter().enumerate() {
        guide.write_string(row as u32, 0, instruction)?;
    }
    super::write_file(path, &super::workbook::encode(&mut workbook)?)
}

impl<'a> Table<'a> {
    fn new(sheet: &'a mut Worksheet, plan: &'a Plan) -> Result<Self> {
        let heading = super::workbook::format().set_bold();
        for (index, title) in COLUMNS.iter().enumerate() {
            sheet.write_string_with_format(0, index as u16, *title, &heading)?;
            sheet.set_column_width(index as u16, (title.len() + 2).max(13) as f64)?;
        }
        sheet.set_freeze_panes(1, 0)?;
        let mut phase = "";
        let tasks = plan
            .tasks
            .iter()
            .map(|task| {
                if task.depth == 0 {
                    phase = &task.name;
                }
                (task.id, (task.name.as_str(), phase))
            })
            .collect();
        Ok(Self {
            sheet,
            plan,
            tasks,
            date_format: super::workbook::format().set_num_format("yyyy-mm-dd"),
            next: 1,
        })
    }

    fn residual(&mut self, source: Source<'_>, total: [u128; 6], dated: [u128; 6]) -> Result<()> {
        let mut values = [None; 7];
        for (index, (total, dated)) in total.into_iter().zip(dated).enumerate() {
            let value = total.checked_sub(dated).with_context(|| {
                format!(
                    "Task #{} has dated usage exceeding its total in {}.",
                    source.task,
                    COLUMNS[index + 12]
                )
            })?;
            if value != 0 {
                values[index] = Some(value);
            }
        }
        if values.iter().any(Option::is_some) {
            self.row(source, None, "Undated", values)?;
        }
        Ok(())
    }

    fn baseline(
        &mut self,
        source: Source<'_>,
        periods: &[BaselinePeriod],
        work: u128,
        cost: u128,
    ) -> Result<()> {
        let mut by_period: BTreeMap<_, (Option<u128>, Option<u128>)> = BTreeMap::new();
        let mut remaining = (work, cost);
        for period in periods {
            let totals = by_period
                .entry((period.start, period.finish, period.unit))
                .or_default();
            match period.amount {
                BaselineAmount::Work(work) => {
                    let amount = u128::from(work.minutes());
                    *totals.0.get_or_insert(0) += amount;
                    remaining.0 = remaining.0.saturating_sub(amount);
                }
                BaselineAmount::Cost(cost) => {
                    *totals.1.get_or_insert(0) += cost;
                    remaining.1 = remaining.1.saturating_sub(cost);
                }
            }
        }
        for ((start, finish, unit), (work, cost)) in by_period {
            let last = if finish.time() == chrono::NaiveTime::MIN && finish > start {
                finish.date().pred_opt().unwrap_or(finish.date())
            } else {
                finish.date()
            };
            let resolution = if start.date() == last {
                "Day".into()
            } else {
                unit.map_or_else(
                    || "Saved period".into(),
                    |unit| format!("Saved unit {unit}"),
                )
            };
            self.row(
                source,
                Some((start.date(), last)),
                &resolution,
                [work, None, None, None, None, None, cost],
            )?;
        }
        if remaining != (0, 0) {
            self.row(
                source,
                None,
                "Undated",
                [
                    Some(remaining.0),
                    None,
                    None,
                    None,
                    None,
                    None,
                    Some(remaining.1),
                ],
            )?;
        }
        Ok(())
    }

    fn row(
        &mut self,
        source: Source<'_>,
        dates: Option<(NaiveDate, NaiveDate)>,
        resolution: &str,
        values: Metrics,
    ) -> Result<()> {
        let row = self.next;
        self.next += 1;
        self.sheet
            .write_string(row, 0, source.kind)?
            .write_number(row, 1, source.task.0)?;
        let (name, phase) = self.tasks.get(&source.task).copied().unwrap_or(("", ""));
        if !name.is_empty() {
            self.sheet
                .write_string(row, 2, name)?
                .write_string(row, 3, phase)?;
        }
        if let Some(resource) = source.resource {
            self.sheet.write_number(row, 4, resource.0)?;
            if let Some(resource) = self.plan.resources.pool.get(&resource) {
                self.sheet.write_string(row, 5, &resource.name)?;
            }
        }
        if let Some(slot) = source.baseline {
            self.sheet.write_number(row, 6, slot)?;
        }
        self.sheet
            .write_string(row, 7, source.currency)?
            .write_string(row, 11, resolution)?;
        if let Some((start, finish)) = dates {
            self.date(row, 8, start)?;
            self.date(row, 9, finish)?;
            let week_start = self.plan.report_week_start.num_days_from_monday();
            let week = |date: NaiveDate| {
                date.checked_sub_days(Days::new(u64::from(
                    (date.weekday().num_days_from_monday() + 7 - week_start) % 7,
                )))
            };
            if let Some(week) = week(start).filter(|&beginning| Some(beginning) == week(finish)) {
                self.date(row, 10, week)?;
            }
        }
        for (index, amount) in values.into_iter().enumerate() {
            if let Some(amount) = amount {
                ensure!(
                    amount <= 999_999_999_999_999,
                    "A usage value exceeds the workbook's exact decimal precision."
                );
                self.sheet
                    .write_number(row, (12 + index) as u16, amount as f64)?;
            }
        }
        Ok(())
    }

    fn date(&mut self, row: u32, column: u16, date: NaiveDate) -> Result<()> {
        let value = ExcelDateTime::from_ymd(
            date.year().try_into()?,
            date.month() as u8,
            date.day() as u8,
        )?;
        self.sheet
            .write_datetime_with_format(row, column, &value, &self.date_format)?;
        Ok(())
    }
}

fn daily(day: DailyUsage) -> Metrics {
    [
        Some(u128::from(day.work.minutes())),
        Some(u128::from(day.actual.minutes())),
        Some(u128::from(
            day.work.minutes().saturating_sub(day.actual.minutes()),
        )),
        Some(u128::from(day.overtime.minutes())),
        Some(day.cost),
        Some(day.actual_cost),
        None,
    ]
}
