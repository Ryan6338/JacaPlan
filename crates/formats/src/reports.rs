pub mod design;
mod manufacturing;
mod pdf;
pub use pdf::{
    GanttPrintColumn, GanttPrintDocument, GanttPrintOptions, GanttPrintPage, GanttPrintRow,
    PrintMark, gantt_print_document,
};

pub use pdf::{
    CalendarPdf, GanttPdf, NetworkLegend, NetworkPaper, NetworkPdf, NetworkPdfPreview,
    NetworkPrintDocument, calendar_pdf, designed_report_pdf, gantt_pdf, gantt_pdf_for_baseline,
    gantt_pdf_for_baselines, gantt_pdf_for_comparisons, network_pdf, network_pdf_preview,
    network_print_document, timeline_pdf,
};

use anyhow::Result;
use jacaplan_core::{CustomValue, FieldScope, Plan, Schedule, TaskId};
use std::{collections::BTreeSet, path::Path};

pub const BASELINE_COLORS: [(u8, u8, u8); jacaplan_core::MAX_BASELINE_SLOT as usize + 1] = [
    (122, 116, 152),
    (38, 113, 187),
    (187, 90, 20),
    (29, 127, 68),
    (168, 61, 125),
    (23, 128, 140),
    (147, 106, 30),
    (94, 65, 166),
    (159, 57, 59),
    (77, 112, 43),
    (59, 99, 127),
];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CsvReport {
    Tasks,
    Milestones,
    ResourceUsage,
    EngineeringReadiness,
    BuildCosts,
    ManufacturingHandover,
}

pub fn save_csv(path: &Path, plan: &Plan, schedule: &Schedule, report: CsvReport) -> Result<()> {
    super::write_file(path, csv(plan, schedule, report).as_bytes())
}

pub fn save_pdf(path: &Path, plan: &Plan, schedule: &Schedule, options: GanttPdf) -> Result<()> {
    super::write_file(path, &gantt_pdf(plan, schedule, options)?)
}

pub fn save_calendar_pdf(
    path: &Path,
    plan: &Plan,
    schedule: &Schedule,
    options: CalendarPdf,
    tasks: Option<&BTreeSet<TaskId>>,
) -> Result<()> {
    super::write_file(path, &calendar_pdf(plan, schedule, options, tasks)?)
}

pub fn save_network_pdf(
    path: &Path,
    plan: &Plan,
    schedule: &Schedule,
    layout: &jacaplan_core::NetworkLayout,
    options: NetworkPdf,
) -> Result<()> {
    super::write_file(path, &network_pdf(plan, schedule, layout, options)?)
}

pub fn save_timeline_pdf(path: &Path, plan: &Plan, schedule: &Schedule) -> Result<()> {
    super::write_file(path, &timeline_pdf(plan, schedule)?)
}

pub fn save_designed_report_pdf(
    path: &Path,
    plan: &Plan,
    schedule: &Schedule,
    report: &jacaplan_core::report::Report,
) -> Result<()> {
    super::write_file(path, &designed_report_pdf(plan, schedule, report)?)
}

pub fn save_pdf_for_baseline(
    path: &Path,
    plan: &Plan,
    schedule: &Schedule,
    options: GanttPdf,
    slot: u8,
) -> Result<()> {
    save_pdf_for_baselines(path, plan, schedule, options, &[slot])
}

pub fn save_pdf_for_baselines(
    path: &Path,
    plan: &Plan,
    schedule: &Schedule,
    options: GanttPdf,
    slots: &[u8],
) -> Result<()> {
    save_pdf_for_comparisons(path, plan, schedule, options, slots, None)
}

pub fn save_pdf_for_comparisons(
    path: &Path,
    plan: &Plan,
    schedule: &Schedule,
    options: GanttPdf,
    baselines: &[u8],
    interim: Option<u8>,
) -> Result<()> {
    super::write_file(
        path,
        &gantt_pdf_for_comparisons(plan, schedule, options, baselines, interim)?,
    )
}

pub fn csv(plan: &Plan, schedule: &Schedule, report: CsvReport) -> String {
    if report == CsvReport::EngineeringReadiness {
        return engineering_readiness_csv(plan, schedule);
    }
    if report == CsvReport::BuildCosts {
        return build_cost_csv(plan, schedule);
    }
    if report == CsvReport::ManufacturingHandover {
        return manufacturing::csv(plan);
    }
    let mut out = String::new();
    let money = |cents: u128| jacaplan_core::display_minor_units(cents).to_string();
    if report == CsvReport::ResourceUsage {
        row(
            &mut out,
            [
                "Resource ID",
                "Resource",
                "Task ID",
                "Task",
                "Date",
                "Scheduled work (minutes)",
                "Actual work (minutes)",
                "Remaining work (minutes)",
                "Overtime (minutes)",
                "Accrued cost",
                "Currency",
            ]
            .map(str::to_owned)
            .into_iter()
            .chain(custom_headers(plan, FieldScope::Resource)),
        );
        for (&resource, assignments) in &schedule.resources.assignments {
            for item in assignments {
                let task = plan
                    .index(item.task)
                    .map_or("", |index| plan.tasks[index].name.as_str());
                for (&date, daily) in &item.daily {
                    row(
                        &mut out,
                        [
                            resource.to_string(),
                            spreadsheet_text(&plan.resources.pool[&resource].name),
                            item.task.to_string(),
                            spreadsheet_text(task),
                            date.to_string(),
                            daily.work.minutes().to_string(),
                            daily.actual.minutes().to_string(),
                            daily
                                .work
                                .minutes()
                                .saturating_sub(daily.actual.minutes())
                                .to_string(),
                            daily.overtime.minutes().to_string(),
                            money(daily.cost),
                            plan.resources.currency.clone(),
                        ]
                        .into_iter()
                        .chain(custom_cells(
                            plan,
                            schedule,
                            FieldScope::Resource,
                            resource.0,
                        )),
                    );
                }
            }
        }
    } else {
        row(
            &mut out,
            [
                "ID",
                "Outline",
                "Task",
                "Type",
                "Start",
                "Finish",
                "Duration (minutes)",
                "Percent complete",
                "Predecessors",
                "Resources",
                "Slack (minutes)",
                "Cost",
                "Currency",
                "Actual start",
                "Actual finish",
                "Remaining duration (minutes)",
            ]
            .map(str::to_owned)
            .into_iter()
            .chain(custom_headers(plan, FieldScope::Task)),
        );
        for (index, ((task, timing), outline)) in plan
            .tasks
            .iter()
            .zip(&schedule.rows)
            .zip(plan.outline_numbers())
            .enumerate()
        {
            let kind = if plan.is_summary(index) {
                "Summary"
            } else if timing.milestone {
                "Milestone"
            } else {
                "Task"
            };
            if report == CsvReport::Milestones && (kind != "Milestone" || !timing.scheduled) {
                continue;
            }
            let names = plan
                .resources
                .tasks
                .get(&task.id)
                .into_iter()
                .flat_map(|settings| settings.assignments.keys())
                .map(|id| plan.resources.pool[id].name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let actual = |point: Option<jacaplan_core::SchedulePoint>| {
                point.map_or_else(String::new, |point| point.datetime().to_string())
            };
            let slack = timing.slack.map_or_else(String::new, |value| {
                format!(
                    "{}{}",
                    if timing.negative_slack { "-" } else { "" },
                    value.minutes()
                )
            });
            row(
                &mut out,
                [
                    task.id.to_string(),
                    outline,
                    spreadsheet_text(&task.name),
                    if !timing.active {
                        "Inactive"
                    } else if timing.mode == jacaplan_core::TaskMode::Placeholder {
                        "Placeholder"
                    } else {
                        kind
                    }
                    .into(),
                    actual(timing.scheduled.then_some(timing.start)),
                    actual(timing.scheduled.then_some(timing.finish)),
                    if timing.scheduled {
                        timing.duration.minutes().to_string()
                    } else if let Some(manual) = plan.manual_schedule(task.id) {
                        manual.task_duration().map_or_else(String::new, |duration| {
                            duration.length.minutes().to_string()
                        })
                    } else {
                        task.duration.minutes().to_string()
                    },
                    if timing.scheduled {
                        timing.percent_complete.to_string()
                    } else {
                        String::new()
                    },
                    plan.dependencies(task)
                        .map(|dependency| {
                            dependency
                                .display_with_units(plan.work_time_units)
                                .to_string()
                        })
                        .collect::<Vec<_>>()
                        .join(", "),
                    spreadsheet_text(&names),
                    slack,
                    money(
                        schedule
                            .resources
                            .task_totals
                            .get(&task.id)
                            .map_or(0, |total| total.1),
                    ),
                    plan.resources.currency.clone(),
                    actual(timing.actual_start),
                    actual(timing.actual_finish),
                    timing.remaining_duration.minutes().to_string(),
                ]
                .into_iter()
                .chain(custom_cells(plan, schedule, FieldScope::Task, task.id.0)),
            );
        }
    }
    out
}

fn build_cost_csv(plan: &Plan, schedule: &Schedule) -> String {
    use jacaplan_core::build_costs;

    let mut out = String::new();
    match build_costs::report(plan, schedule) {
        Ok(report) => {
            row(&mut out, build_costs::REPORT_COLUMNS);
            for values in report.rows(plan) {
                row(&mut out, values.iter().map(|field| spreadsheet_text(field)));
            }
        }
        Err(error) => row(&mut out, [error.to_string()]),
    }
    out
}

fn engineering_readiness_csv(plan: &Plan, schedule: &Schedule) -> String {
    use jacaplan_core::engineering::readiness;

    let mut out = String::new();
    let date =
        |at: Option<chrono::NaiveDate>| at.map_or_else(String::new, |value| value.to_string());
    let Ok(report) = readiness::calculate(plan, schedule, chrono::Utc::now()) else {
        row(&mut out, ["Readiness unavailable".to_owned()]);
        return out;
    };
    row(
        &mut out,
        ["Source revision", "Generated UTC", "Project status date"].map(str::to_owned),
    );
    row(
        &mut out,
        [
            report.revision.as_str().into(),
            report.generated.to_rfc3339(),
            date(report.status_date),
        ],
    );
    row(
        &mut out,
        [
            "Destination",
            "State",
            "Owner",
            "Configuration",
            "Release",
            "Target date",
            "Current forecast",
            "Milestone confidence",
            "Domain",
            "Fact",
            "Fact state",
            "Evidence state",
            "Reason",
            "Source",
            "Observed",
            "Source forecast",
            "Evidence links",
        ]
        .map(str::to_owned),
    );
    for (target, fact) in report.rows() {
        let config = target
            .configuration
            .as_ref()
            .map_or_else(String::new, |config| {
                format!("{} · {}", config.title, config.revision)
            });
        let mut fields = vec![
            target.title.clone(),
            target.state.label().into(),
            target.owner.clone(),
            config,
            target
                .releases
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join(", "),
            date(target.target_date),
            date(target.current_forecast),
            target.confidence.summary(),
        ];
        if let Some(fact) = fact {
            fields.extend([
                fact.domain.label().into(),
                fact.title.clone(),
                fact.state.label().into(),
                fact.evidence.label().into(),
                fact.reason.clone(),
                fact.source.label(),
                date(fact.observed),
                date(fact.forecast),
                fact.links.join(" "),
            ]);
        } else {
            fields.extend(std::iter::repeat_n(String::new(), 9));
        }
        row(&mut out, fields.iter().map(|field| spreadsheet_text(field)));
    }
    out
}

fn custom_headers(plan: &Plan, scope: FieldScope) -> impl Iterator<Item = String> {
    plan.custom_fields_for(scope)
        .map(|(_, field)| spreadsheet_text(&field.definition.name))
}

fn custom_cells<'a>(
    plan: &'a Plan,
    schedule: &'a Schedule,
    scope: FieldScope,
    row: u32,
) -> impl Iterator<Item = String> + 'a {
    plan.custom_fields_for(scope)
        .map(move |(id, _)| match schedule.custom_value(plan, id, row) {
            Some(CustomValue::Text(text)) => spreadsheet_text(text),
            Some(value) => value.to_string(),
            None if matches!(
                schedule.calculated_custom_value(id, row),
                Some(jacaplan_core::CalculatedField::OutOfRange)
            ) =>
            {
                "#Error".to_owned()
            }
            None => String::new(),
        })
}

/// Text fields are inert when a report is opened in a spreadsheet.
fn spreadsheet_text(value: &str) -> String {
    if value.starts_with(['\t', '\r', '\n']) || value.trim_start().starts_with(['=', '+', '-', '@'])
    {
        format!("'{value}")
    } else {
        value.to_owned()
    }
}

fn row(out: &mut String, fields: impl IntoIterator<Item = impl AsRef<str>>) {
    for (index, field) in fields.into_iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        let text = field.as_ref();
        if text.contains([',', '"', '\r', '\n']) {
            out.push('"');
            out.push_str(&text.replace('"', "\"\""));
            out.push('"');
        } else {
            out.push_str(text);
        }
    }
    out.push_str("\r\n");
}
