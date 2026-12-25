use super::{
    Element, duration_minutes, element, is_project_date, parse_datetime, resources, value,
};
use anyhow::{Context, Result, bail, ensure};
use chrono::{NaiveDateTime, Timelike};
use jacaplan_core::{
    ConstraintKind, DateConstraint, DurationBasis, LagKind, Link, LinkType, ManualSchedule, Plan,
    ProgressTotals, SchedulePlacement, Task, TaskDuration, TaskPlanning, TaskRules, Timing,
    WorkDuration,
};
use std::collections::BTreeSet;

pub(super) fn date(node: Element<'_, '_>, name: &'static str) -> Result<Option<NaiveDateTime>> {
    value(node, name)
        .filter(|text| !text.eq_ignore_ascii_case("NA"))
        .map(|text| {
            parse_datetime(text)
                .filter(|at| in_range(*at))
                .with_context(|| format!("Invalid {name} date {text}"))
        })
        .transpose()
}

pub(super) fn in_range(at: NaiveDateTime) -> bool {
    is_project_date(at.date()) && at.second() == 0 && at.nanosecond() == 0
}

pub(super) fn read_link(node: Element<'_, '_>) -> Result<Link> {
    let kind = match value(node, "Type").unwrap_or("1") {
        "0" => LinkType::FinishFinish,
        "1" => LinkType::FinishStart,
        "2" => LinkType::StartFinish,
        "3" => LinkType::StartStart,
        other => bail!("Unknown dependency type {other}"),
    };
    let tenths: i32 = value(node, "LinkLag")
        .unwrap_or("0")
        .parse()
        .context("Invalid dependency lag")?;
    let lag_kind = if tenths == 0 {
        LagKind::Working
    } else {
        match value(node, "LagFormat") {
            None | Some("3" | "5" | "7" | "9" | "11" | "35" | "37" | "39" | "41" | "43") => {
                LagKind::Working
            }
            Some("4" | "6" | "8" | "10" | "12" | "36" | "38" | "40" | "42" | "44") => {
                LagKind::Elapsed
            }
            Some("19" | "51") => LagKind::Percent,
            Some("20" | "52") => LagKind::ElapsedPercent,
            Some(other) => bail!("Unsupported dependency lag format {other}"),
        }
    };
    let lag = if matches!(lag_kind, LagKind::Percent | LagKind::ElapsedPercent) {
        tenths
    } else {
        ensure!(tenths % 10 == 0, "Dependency lag must be a whole minute");
        tenths / 10
    };
    Ok(Link {
        kind,
        lag: i64::from(lag),
        lag_kind,
    })
}

pub(super) fn read_dates(
    node: Element<'_, '_>,
    from_finish: bool,
    summary: bool,
) -> Result<TaskRules> {
    let code = value(node, "ConstraintType");
    let kind = match code.unwrap_or("0") {
        "0" | "1" => None,
        "2" => Some(ConstraintKind::MustStart),
        "3" => Some(ConstraintKind::MustFinish),
        "4" => Some(ConstraintKind::StartNoEarlier),
        "5" => Some(ConstraintKind::StartNoLater),
        "6" => Some(ConstraintKind::FinishNoEarlier),
        "7" => Some(ConstraintKind::FinishNoLater),
        other => bail!("Unsupported date constraint type {other}"),
    };
    let constraint = kind
        .map(|kind| {
            Ok::<_, anyhow::Error>(DateConstraint {
                kind,
                at: date(node, "ConstraintDate")?.context("The date constraint has no date")?,
            })
        })
        .transpose()?;
    Ok(TaskRules {
        constraint,
        placement: match code.filter(|_| !summary) {
            Some("0") if from_finish => SchedulePlacement::AsSoonAsPossible,
            Some("1") if !from_finish => SchedulePlacement::AsLateAsPossible,
            _ => SchedulePlacement::ProjectDefault,
        },
        deadline: date(node, "Deadline")?,
        ..TaskRules::default()
    })
}

pub(super) fn read_manual(
    node: Element<'_, '_>,
    basis: DurationBasis,
) -> Result<Option<ManualSchedule>> {
    if !super::flag(node, "Manual") && !super::flag(node, "TaskMode") {
        return Ok(None);
    }
    let modern = [
        "StartText",
        "FinishText",
        "DurationText",
        "ManualStart",
        "ManualFinish",
        "ManualDuration",
    ]
    .into_iter()
    .any(|field| value(node, field).is_some());
    let mut input = ManualSchedule {
        start: value(node, "StartText").unwrap_or_default().to_owned(),
        finish: value(node, "FinishText").unwrap_or_default().to_owned(),
        duration: value(node, "DurationText").unwrap_or_default().to_owned(),
    };
    for (finish, explicit, fallback) in [
        (false, "ManualStart", "Start"),
        (true, "ManualFinish", "Finish"),
    ] {
        if let Some(at) = date(node, if modern { explicit } else { fallback })?
            && input.date(finish) != Some(at)
        {
            input.set_date(finish, Some(at));
        }
    }
    if let Some(text) = value(node, if modern { "ManualDuration" } else { "Duration" }) {
        let length = progress_duration(text, "ManualDuration")?;
        let entered = input.task_duration();
        let duration = TaskDuration {
            estimated: None,
            length,
            basis: entered.map_or(basis, |input| input.basis),
        };
        if entered != Some(duration) {
            input.duration = duration.to_string();
        }
    }
    Ok(Some(input))
}

pub(super) fn write_manual(xml: &mut String, input: &ManualSchedule) {
    for (field, text) in [
        ("StartText", &input.start),
        ("FinishText", &input.finish),
        ("DurationText", &input.duration),
    ] {
        if !text.is_empty() {
            element(xml, 6, field, text);
        }
    }
    for (field, finish) in [("ManualStart", false), ("ManualFinish", true)] {
        if let Some(at) = input.date(finish) {
            element(xml, 6, field, at.format("%Y-%m-%dT%H:%M:%S"));
        }
    }
    if let Some(duration) = input.task_duration() {
        element(
            xml,
            6,
            "ManualDuration",
            resources::xml_duration(duration.length),
        );
    }
}

pub(super) fn read_progress(
    node: Element<'_, '_>,
    task: &Task,
    summary: bool,
) -> Result<Option<TaskPlanning>> {
    let actual_start = date(node, "ActualStart")?;
    let actual_finish = date(node, "ActualFinish")?;
    let percent = value(node, "PercentComplete")
        .map(|text| text.parse::<u8>().context("Invalid PercentComplete"))
        .transpose()?;
    let remaining = value(node, "RemainingDuration")
        .map(|text| progress_duration(text, "RemainingDuration"))
        .transpose()?;
    let actual = value(node, "ActualDuration")
        .map(|text| progress_duration(text, "ActualDuration"))
        .transpose()?;
    if summary {
        ensure!(
            actual_start.is_none()
                && actual_finish.is_none()
                && actual.is_none_or(WorkDuration::is_zero),
            "summary actuals require a native JacaPlan plan"
        );
        return Ok(None);
    }
    let tracked =
        actual_start.is_some() || actual_finish.is_some() || percent.is_some_and(|pct| pct != 0);
    ensure!(
        tracked || actual.is_none_or(WorkDuration::is_zero),
        "ActualDuration requires actual dates or progress"
    );
    if !tracked && remaining.is_none_or(|remaining| remaining == task.duration) {
        return Ok(None);
    }
    ensure!(
        percent.is_none_or(|percent| percent <= 100),
        "PercentComplete must be between 0 and 100"
    );
    Ok(Some(TaskPlanning {
        actual_start,
        actual_finish,
        remaining_duration: remaining,
        percent_complete: percent,
        ..Default::default()
    }))
}

pub(super) fn verify_progress(node: Element<'_, '_>, timing: &Timing) -> Result<()> {
    if let Some(text) = value(node, "PercentComplete") {
        ensure!(
            text.parse::<u8>().ok() == Some(timing.percent_complete),
            "source PercentComplete differs from recalculated {}%",
            timing.percent_complete
        );
    }
    if let Some(text) = value(node, "ActualDuration") {
        ensure!(
            progress_duration(text, "ActualDuration")? == timing.actual_duration,
            "source ActualDuration differs from recalculated {}",
            timing.actual_duration
        );
    }
    Ok(())
}

fn progress_duration(text: &str, field: &str) -> Result<WorkDuration> {
    duration_minutes(text)
        .map(WorkDuration::from_minutes)
        .with_context(|| format!("{field} must be a whole working minute"))
}

pub(super) fn write_progress(
    xml: &mut String,
    planning: &TaskPlanning,
    timing: &Timing,
    progress: ProgressTotals,
    cost: Option<u128>,
) {
    if let Some(percent) = planning.percent_complete {
        element(xml, 6, "PercentComplete", percent);
    }
    if !progress.actual_work.is_zero() {
        let total = WorkDuration::from_minutes(
            progress.actual_work.minutes() + progress.remaining_work.minutes(),
        );
        element(
            xml,
            6,
            "PercentWorkComplete",
            super::assignment_progress::percentage(progress.actual_work, total),
        );
    }
    if let Some(cost) = cost {
        element(xml, 6, "Cost", cost);
    }
    if !progress.overtime_work.is_zero() {
        element(
            xml,
            6,
            "OvertimeWork",
            resources::xml_duration(progress.overtime_work),
        );
    }
    for (field, value) in [
        ("ActualStart", timing.actual_start),
        ("ActualFinish", timing.actual_finish),
    ] {
        if let Some(at) = value {
            element(xml, 6, field, super::timestamp(at));
        }
    }
    if !timing.actual_duration.is_zero() {
        element(
            xml,
            6,
            "ActualDuration",
            resources::xml_duration(timing.actual_duration),
        );
    }
    if progress.actual_cost != 0 {
        element(xml, 6, "ActualCost", progress.actual_cost);
    }
    if !progress.actual_work.is_zero() {
        element(
            xml,
            6,
            "ActualWork",
            resources::xml_duration(progress.actual_work),
        );
    }
    if !progress.actual_overtime_work.is_zero() {
        element(
            xml,
            6,
            "ActualOvertimeWork",
            resources::xml_duration(progress.actual_overtime_work),
        );
    }
    if let Some(remaining) = planning.remaining_duration {
        element(
            xml,
            6,
            "RemainingDuration",
            resources::xml_duration(remaining),
        );
    }
    if let Some(cost) = cost {
        element(xml, 6, "RemainingCost", cost - progress.actual_cost);
    }
    if !progress.actual_work.is_zero() {
        element(
            xml,
            6,
            "RemainingWork",
            resources::xml_duration(progress.remaining_work),
        );
    }
}

pub(super) fn write_dates(
    xml: &mut String,
    plan: &Plan,
    summary: bool,
    calendar_uid: i64,
    ignore_resources: bool,
    timing: &Timing,
    pin_constraint: Option<DateConstraint>,
) {
    let task = timing.task;
    let constraint = pin_constraint.or_else(|| plan.constraint(task));
    let placement = match plan.placement(task) {
        SchedulePlacement::ProjectDefault => !summary && plan.finish_anchor.is_some(),
        SchedulePlacement::AsSoonAsPossible => false,
        SchedulePlacement::AsLateAsPossible => true,
    };
    let code = constraint.map_or(u8::from(placement), |rule| match rule.kind {
        ConstraintKind::MustStart => 2,
        ConstraintKind::MustFinish => 3,
        ConstraintKind::StartNoEarlier => 4,
        ConstraintKind::StartNoLater => 5,
        ConstraintKind::FinishNoEarlier => 6,
        ConstraintKind::FinishNoLater => 7,
    });
    element(xml, 6, "ConstraintType", code);
    element(xml, 6, "CalendarUID", calendar_uid);
    if let Some(rule) = constraint {
        element(
            xml,
            6,
            "ConstraintDate",
            rule.at.format("%Y-%m-%dT%H:%M:%S"),
        );
    }
    if let Some(deadline) = plan.deadline(task) {
        element(xml, 6, "Deadline", deadline.format("%Y-%m-%dT%H:%M:%S"));
    }
    super::leveling::write_task(xml, plan, timing);
    if ignore_resources {
        element(xml, 6, "IgnoreResourceCalendar", 1);
    }
}

pub(super) fn write_links(xml: &mut String, plan: &Plan, task: &Task) {
    for dependency in plan.dependencies(task) {
        write_link(xml, dependency.predecessor, dependency.link, None);
    }
    for external in plan
        .external_links
        .entries
        .iter()
        .filter(|row| row.link.successor.task == task.id)
    {
        write_link(
            xml,
            external.link.predecessor.task,
            external.link.link,
            Some(&external.source_name),
        );
    }
}

fn write_link(
    xml: &mut String,
    predecessor: jacaplan_core::TaskId,
    link: Link,
    source: Option<&str>,
) {
    let code = match link.kind {
        LinkType::FinishFinish => 0,
        LinkType::FinishStart => 1,
        LinkType::StartFinish => 2,
        LinkType::StartStart => 3,
    };
    xml.push_str("      <PredecessorLink>\n");
    element(xml, 8, "PredecessorUID", predecessor);
    element(xml, 8, "Type", code);
    element(xml, 8, "CrossProject", u8::from(source.is_some()));
    if let Some(source) = source {
        element(xml, 8, "CrossProjectName", source);
    }
    let lag = link.lag;
    let (format, encoded) = match link.lag_kind {
        LagKind::Working => (if lag == 0 { 7 } else { 3 }, lag * 10),
        LagKind::Elapsed => (4, lag * 10),
        LagKind::Percent => (19, lag),
        LagKind::ElapsedPercent => (20, lag),
    };
    element(xml, 8, "LinkLag", encoded);
    element(xml, 8, "LagFormat", format);
    xml.push_str("      </PredecessorLink>\n");
}

pub(super) fn check_export(plan: &Plan, issues: &mut BTreeSet<String>) {
    for (&id, rules) in &plan.task_rules {
        let link = &rules.hyperlink;
        for (field, text) in [
            ("Hyperlink", &link.title),
            ("HyperlinkAddress", &link.address),
            ("HyperlinkSubAddress", &link.subaddress),
        ] {
            if !super::xml_text(text) {
                issues.insert(format!(
                    "Task #{id}: {field} contains invalid XML characters"
                ));
            }
        }
        if let Some(input) = &rules.manual
            && ([&input.start, &input.finish, &input.duration]
                .into_iter()
                .any(|text| !super::xml_text(text))
                || [input.date(false), input.date(true)]
                    .into_iter()
                    .flatten()
                    .any(|at| !in_range(at)))
        {
            issues.insert(format!(
                "Task #{id}: invalid manual dates or text for Schedule XML"
            ));
        }
        if rules.constraint.is_some_and(|rule| !in_range(rule.at))
            || rules.deadline.is_some_and(|due| !in_range(due))
        {
            issues.insert(format!(
                "Task #{id}: a constraint date or deadline is outside the Schedule XML date range"
            ));
        }
    }
}
