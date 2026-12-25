//! The desktop Schedule XML interchange subset.
mod actual_costs;
mod assignment_progress;
mod baseline;
mod baseline_usage;
mod budget;
mod calendar;
mod calendar_rules;
mod custom_fields;
mod date_pins;
mod earned_value;
mod external_links;
mod fixed_cost;
mod interim;
mod leveling;
mod network_layout;
mod planned_work;
mod planning;
mod procurement;
mod rates;
mod recurrence;
mod resources;
mod timephased;
use anyhow::{Context, Result, bail, ensure};
use chrono::{Datelike, NaiveDate, NaiveDateTime, NaiveTime, Timelike};
use jacaplan_core::{
    DurationBasis, MAX_TASKS, MINUTES_PER_HOUR, ManualSchedule, Plan, Schedule, SchedulePoint,
    Session, Task, TaskDuration, TaskId, WORK_PERIODS, WorkDuration,
};
use roxmltree::{Document, Node, ParsingOptions};
use std::{collections::BTreeSet, fmt::Write, path::Path};

const NS: &str = "http://schemas.microsoft.com/project";
mod wbs;

pub fn open(path: &Path) -> Result<Plan> {
    review_file(path)?
        .require_lossless("import")
        .with_context(|| format!("Importing {}", path.display()))
}

/// A conversion that completed with any known presentation losses identified separately.
pub struct Review<T> {
    pub value: T,
    pub omissions: BTreeSet<String>,
}

impl<T> Review<T> {
    pub fn require_lossless(self, operation: &str) -> Result<T> {
        if !self.omissions.is_empty() {
            bail!(
                "Schedule XML {operation} would omit fields\n{}",
                issue_list(&self.omissions)
            );
        }
        Ok(self.value)
    }
}

impl Review<Session> {
    pub(crate) fn into_plan(self) -> Review<Plan> {
        Review {
            value: self.value.into_plan(),
            omissions: self.omissions,
        }
    }
}

pub fn review_file(path: &Path) -> Result<Review<Plan>> {
    Ok(review_session_file(path)?.into_plan())
}

pub fn review_session_file(path: &Path) -> Result<Review<Session>> {
    review_session_bytes(&super::read_file(path)?)
        .with_context(|| format!("Importing {}", path.display()))
}

pub fn check_destination(path: &Path) -> Result<()> {
    ensure!(
        path.extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("xml")),
        "Schedule XML export requires an .xml destination."
    );
    Ok(())
}

pub fn save(path: &Path, plan: &Plan) -> Result<()> {
    write_reviewed(path, &review_export(plan)?.require_lossless("export")?)
}

pub fn write_reviewed(path: &Path, xml: &str) -> Result<()> {
    write_reviewed_export(path, xml, None)
}

/// Publish reviewed XML without replacing the document it was exported from.
pub fn write_reviewed_export(path: &Path, xml: &str, source: Option<&Path>) -> Result<()> {
    check_destination(path)?;
    let destination = super::atomic::save_destination(path)?;
    if let Some(source) = source {
        super::check_export_target(source, &destination)?;
    }
    // Do not resolve the user-selected link a second time after checking it.
    super::write_locked(&destination, xml.as_bytes())
}

pub fn parse_bytes(bytes: &[u8]) -> Result<Plan> {
    review_bytes(bytes)?.require_lossless("import")
}

pub fn review_bytes(bytes: &[u8]) -> Result<Review<Plan>> {
    Ok(review_session_bytes(bytes)?.into_plan())
}

fn review_session_bytes(bytes: &[u8]) -> Result<Review<Session>> {
    let encoding = match bytes {
        [0xff, 0xfe, ..] => Some((true, 2)),
        [0xfe, 0xff, ..] => Some((false, 2)),
        [b'<', 0, ..] => Some((true, 0)),
        [0, b'<', ..] => Some((false, 0)),
        _ => None,
    };
    if let Some((little_endian, offset)) = encoding {
        let body = &bytes[offset..];
        ensure!(body.len().is_multiple_of(2), "Truncated UTF-16 XML");
        let units: Vec<_> = body
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&pair| {
                if little_endian {
                    u16::from_le_bytes(pair)
                } else {
                    u16::from_be_bytes(pair)
                }
            })
            .collect();
        review_session(&String::from_utf16(&units).context("Invalid UTF-16 XML")?)
    } else {
        let xml = std::str::from_utf8(bytes).context("Expected UTF-8 or UTF-16 Schedule XML")?;
        review_session(xml.trim_start_matches('\u{feff}'))
    }
}

type Element<'a, 'input> = Node<'a, 'input>;

fn instructions<'a, 'input>(
    root: Element<'a, 'input>,
    target: &'static str,
) -> impl Iterator<Item = roxmltree::PI<'input>> {
    root.document()
        .root()
        .children()
        .filter_map(|node| node.pi())
        .filter(move |pi| pi.target == target)
}

fn singleton_instruction<'input>(
    root: Element<'_, 'input>,
    target: &'static str,
    duplicate: &'static str,
) -> Result<Option<roxmltree::PI<'input>>> {
    let mut matches = instructions(root, target);
    let first = matches.next();
    ensure!(matches.next().is_none(), "{duplicate}");
    Ok(first)
}

fn children<'a, 'input>(
    node: Element<'a, 'input>,
    tag: &'static str,
) -> impl Iterator<Item = Element<'a, 'input>> {
    node.children().filter(move |child| {
        child.has_tag_name(tag) && child.tag_name().namespace() == node.tag_name().namespace()
    })
}

fn child<'a, 'input>(node: Element<'a, 'input>, tag: &'static str) -> Option<Element<'a, 'input>> {
    children(node, tag).next()
}

fn value<'a>(node: Element<'a, '_>, tag: &'static str) -> Option<&'a str> {
    child(node, tag)
        .and_then(|item| item.text())
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

fn name<'a>(node: Element<'a, '_>, tag: &'static str) -> Option<&'a str> {
    child(node, tag)
        .and_then(|item| item.text())
        .filter(|text| !text.trim().is_empty())
}

fn flag(node: Element<'_, '_>, tag: &'static str) -> bool {
    matches!(value(node, tag), Some("1" | "true"))
}

fn has_nonzero(node: Element<'_, '_>, tag: &'static str) -> bool {
    value(node, tag).is_some_and(|v| v.parse::<i64>() != Ok(0))
}

fn is_project_date(date: NaiveDate) -> bool {
    (1984..=2149).contains(&date.year())
}

fn parse_datetime(text: &str) -> Option<NaiveDateTime> {
    text.parse::<NaiveDateTime>()
        .ok()
        .or_else(|| text.parse::<NaiveDate>().ok()?.and_hms_opt(0, 0, 0))
}

fn duration_seconds(text: &str) -> Option<u64> {
    let mut rest = text.strip_prefix("PT")?;
    if rest.is_empty() {
        return None;
    }
    let mut seconds = 0u64;
    for (suffix, factor) in [('H', 3600), ('M', 60), ('S', 1)] {
        if let Some((number, tail)) = rest.split_once(suffix) {
            if !number.bytes().all(|digit| digit.is_ascii_digit()) {
                return None;
            }
            seconds = seconds.checked_add(number.parse::<u64>().ok()?.checked_mul(factor)?)?;
            rest = tail;
        }
    }
    rest.is_empty().then_some(seconds)
}

fn whole_minutes(seconds: u64) -> Option<u64> {
    seconds.is_multiple_of(60).then_some(seconds / 60)
}

fn duration_minutes(text: &str) -> Option<u64> {
    duration_seconds(text).and_then(whole_minutes)
}

fn issue_list(issues: &BTreeSet<String>) -> String {
    issues
        .iter()
        .map(|item| format!("• {item}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn unsupported(operation: &str, issues: &BTreeSet<String>) -> Result<()> {
    if !issues.is_empty() {
        bail!(
            "Schedule XML {operation} blocked by unsupported schedule data\n{}",
            issue_list(issues)
        );
    }
    Ok(())
}

pub fn parse(xml: &str) -> Result<Plan> {
    review(xml)?.require_lossless("import")
}

pub fn review(xml: &str) -> Result<Review<Plan>> {
    Ok(review_session(xml)?.into_plan())
}

pub fn review_session(xml: &str) -> Result<Review<Session>> {
    let document = Document::parse_with_options(
        xml,
        ParsingOptions {
            // Baseline records and interim date fields add element and text nodes to each task.
            nodes_limit: 500_000
                + 30 * (MAX_TASKS as u32 + 1) * (u32::from(jacaplan_core::MAX_BASELINE_SLOT) + 1),
            ..ParsingOptions::default()
        },
    )
    .context("Invalid Schedule XML")?;
    let root = document.root_element();
    ensure!(
        root.has_tag_name("Project")
            && matches!(
                root.tag_name().namespace(),
                Some(NS | "http://schemas.microsoft.com/project/2007") | None
            ),
        "Expected an MSPDI Project element"
    );
    let mut issues = BTreeSet::new();
    let mut omissions = BTreeSet::new();
    let default_basis = value(root, "DurationFormat")
        .and_then(duration_basis)
        .unwrap_or_default();
    let from_finish = matches!(value(root, "ScheduleFromStart"), Some("0" | "false"));
    let start_text = value(root, "StartDate");
    let start = start_text.and_then(parse_datetime);
    let anchor = from_finish
        .then(|| {
            value(root, "FinishDate").and_then(|text| {
                let at = parse_datetime(text)?;
                Some(if text.contains('T') {
                    at
                } else {
                    at.date().and_time(work_hours()[1].1)
                })
            })
        })
        .flatten();
    if start.is_none() && (!from_finish || start_text.is_some()) {
        issues.insert("Project StartDate is missing or has an unsupported format".into());
    }
    if from_finish && !anchor.is_some_and(|at| is_project_date(at.date()) && at.second() == 0) {
        issues.insert("Finish-based projects require a valid Project FinishDate".into());
    }
    let mut plan = Plan::new(
        name(root, "Title")
            .or_else(|| name(root, "Name"))
            .unwrap_or("Imported project"),
        start.or(anchor).map(|date| date.date()).unwrap_or_default(),
    );
    plan.finish_anchor = anchor;
    plan.wbs_scheme = wbs::read(root)?;
    plan.earned_value = earned_value::read_project(root)?;
    if let Some(limit) = value(root, "CriticalSlackLimit") {
        match limit.parse() {
            Ok(days) => plan.critical_path.slack_days = days,
            Err(_) => {
                issues.insert(
                    "CriticalSlackLimit must be a nonnegative number of working days".into(),
                );
            }
        }
    }
    plan.critical_path.multiple = flag(root, "MultipleCriticalPaths");
    if let Some(text) = value(root, "StatusDate").filter(|text| !text.eq_ignore_ascii_case("NA")) {
        if let Some(at) = parse_datetime(text).filter(|at| is_project_date(at.date())) {
            plan.resources.status_date = Some(at.date());
        } else {
            issues.insert("StatusDate is invalid or outside the Schedule XML date range".into());
        }
    }
    if [
        "MoveCompletedEndsBack",
        "MoveRemainingStartsBack",
        "MoveRemainingStartsForward",
        "MoveCompletedEndsForward",
    ]
    .into_iter()
    .any(|field| flag(root, field))
    {
        issues.insert("Automatic status-date rescheduling settings".into());
    }
    plan.resources.manual_actual_costs = flag(root, "EditableActualCosts");
    plan.resources.default_fixed_cost_accrual =
        fixed_cost::accrual(root, "DefaultFixedCostAccrual")?.unwrap_or_default();
    let calendars = calendar::Imported::read(root, &mut plan, &mut issues)?;
    if start.is_some_and(|start| {
        let opening = plan
            .resources
            .project_calendar
            .as_ref()
            .and_then(|name| plan.resources.calendars.get(name))
            .and_then(|profile| profile.shifts(start.date()))
            .and_then(|slots| slots.first())
            .and_then(|slot| {
                NaiveTime::from_num_seconds_from_midnight_opt(u32::from(slot.start) * 60, 0)
            })
            .unwrap_or_else(|| work_hours()[0].0);
        !is_project_date(start.date())
            || (!from_finish
                && start_text.is_some_and(|text| text.contains('T'))
                && start.time() != opening
                && value(root, "DefaultStartTime").and_then(|time| time.parse().ok())
                    != Some(start.time())
                && start.time() != NaiveTime::default())
    }) {
        issues.insert("Project start date or start time is outside the supported range".into());
    }
    let mut expected_dates = Vec::new();
    let mut task_nodes = Vec::new();
    let mut summary_uids = BTreeSet::new();
    let mut project_summary = None;
    let pins = date_pins::read(root)?;
    let mut restored_pins = BTreeSet::new();
    let mut externals = external_links::Imported::read(root)?;
    if let Some(tasks) = child(root, "Tasks") {
        for node in children(tasks, "Task") {
            if flag(node, "IsNull") || flag(node, "ExternalTask") {
                continue;
            }
            let uid = value(node, "UID")
                .context("A task has no UID")?
                .parse::<u32>()
                .context("Invalid task UID")?;
            if uid == 0 {
                if !flag(node, "Summary") || children(node, "PredecessorLink").next().is_some() {
                    issues.insert("Task UID 0 is reserved for the project summary".into());
                }
                if has_nonzero(node, "LevelingDelay") {
                    issues.insert("Leveling delay on the project summary".into());
                }
                project_summary = Some(node);
                plan.resources.project_fixed_cost = fixed_cost::read(node, Default::default())?;
                continue;
            }
            let name = name(node, "Name").unwrap_or("Untitled task").to_owned();
            let label = format!("{name} (#{uid})");
            if flag(node, "HideBar") {
                omissions.insert(format!("{label}: HideBar"));
            }
            let marked_summary = flag(node, "Summary");
            if marked_summary {
                summary_uids.insert(TaskId(uid));
            }
            let level = value(node, "OutlineLevel")
                .unwrap_or("1")
                .parse::<usize>()
                .context("Invalid OutlineLevel")?;
            ensure!(level > 0, "{label} has an invalid outline level");
            let basis = value(node, "DurationFormat")
                .filter(|code| !matches!(*code, "21" | "53"))
                .map_or(default_basis, |code| {
                    duration_basis(code).unwrap_or_else(|| {
                        issues.insert(format!("{label}: percentage or unknown duration format"));
                        default_basis
                    })
                });
            let manual = planning::read_manual(node, basis)
                .with_context(|| format!("{label}: invalid manual scheduling fields"))?;
            let duration =
                read_task_duration(node, &label, marked_summary, manual.is_some(), &mut issues);
            check_task_features(node, &label, &mut issues);
            let mut rules = match planning::read_dates(node, from_finish, marked_summary) {
                Ok(rules) => rules,
                Err(error) => {
                    issues.insert(format!("{label}: {error}"));
                    Default::default()
                }
            };
            rules.fixed_cost = fixed_cost::read(node, plan.resources.default_fixed_cost_accrual)
                .with_context(|| format!("{label}: invalid fixed cost"))?;
            earned_value::read_task(node, &mut rules)
                .with_context(|| format!("{label}: invalid earned value fields"))?;
            rules.manual = manual;
            rules.rollup_milestone = flag(node, "Rollup");
            rules.prevent_leveling_split = match value(node, "LevelingCanSplit") {
                None | Some("1" | "true") => false,
                Some("0" | "false") => true,
                Some(other) => {
                    issues.insert(format!("{label}: invalid LevelingCanSplit value {other}"));
                    false
                }
            };
            rules.hyperlink = jacaplan_core::TaskHyperlink {
                title: self::name(node, "Hyperlink").unwrap_or_default().into(),
                address: self::name(node, "HyperlinkAddress")
                    .unwrap_or_default()
                    .into(),
                subaddress: self::name(node, "HyperlinkSubAddress")
                    .unwrap_or_default()
                    .into(),
            };
            rules.milestone = flag(node, "Milestone") && !duration.is_zero();
            rules.estimated = if value(node, "Estimated").is_some() {
                flag(node, "Estimated")
            } else {
                value(node, "DurationFormat")
                    .and_then(|code| code.parse::<u8>().ok())
                    .is_some_and(|code| (35..=44).contains(&code))
            };
            rules.inactive = matches!(value(node, "Active"), Some("0" | "false"));
            let duration = TaskDuration {
                estimated: None,
                length: duration,
                basis: if marked_summary {
                    DurationBasis::Working
                } else {
                    basis
                },
            };
            let duration = if let Some(pin) = pins.get(&TaskId(uid)) {
                ensure!(!marked_summary, "{label}: date pins apply to leaf tasks");
                restored_pins.insert(TaskId(uid));
                pin.restore_task(node, TaskId(uid), &mut rules, duration, &mut plan)?
            } else {
                duration
            };
            match leveling::read_delay(node, from_finish) {
                Ok(delay) => rules.leveling_delay_minutes = delay,
                Err(error) => {
                    issues.insert(format!("{label}: {error}"));
                }
            }
            if marked_summary
                && rules
                    .constraint
                    .is_some_and(|rule| rule.kind != jacaplan_core::ConstraintKind::StartNoEarlier)
            {
                issues.insert(format!("{label}: unsupported summary date constraint"));
            }
            let mut predecessors = Vec::new();
            for link in children(node, "PredecessorLink") {
                if flag(link, "CrossProject") || value(link, "CrossProjectName").is_some() {
                    match externals.predecessor(link, TaskId(uid)) {
                        Ok(row) => plan.external_links.entries.push(row),
                        Err(error) => {
                            issues
                                .insert(format!("{label}: link to an external project: {error:#}"));
                        }
                    }
                    continue;
                }
                let from = value(link, "PredecessorUID")
                    .context("Missing PredecessorUID")?
                    .parse::<u32>()
                    .context("Invalid PredecessorUID")?;
                let from = TaskId(from);
                predecessors.push(from);
                match planning::read_link(link) {
                    Ok(link) if link != jacaplan_core::Link::default() => {
                        rules.links.insert(from, link);
                    }
                    Ok(_) => {}
                    Err(error) => {
                        issues.insert(format!("{label}, predecessor #{from}: {error}"));
                    }
                }
            }
            if rules != jacaplan_core::TaskRules::default() {
                plan.task_rules.insert(TaskId(uid), rules);
            }
            ensure!(
                plan.tasks.len() < MAX_TASKS,
                "Plan exceeds {MAX_TASKS} tasks"
            );
            plan.next_id = plan
                .next_id
                .max(uid.checked_add(1).context("Task UID is too large")?);
            if let Some(notes) = self::name(node, "Notes") {
                if notes.trim().chars().count() > jacaplan_core::MAX_COMMENT_CHARS {
                    omissions.insert(format!("{label}: Notes exceeds the maximum comment length"));
                }
                let text: String = notes
                    .trim()
                    .chars()
                    .take(jacaplan_core::MAX_COMMENT_CHARS)
                    .collect();
                plan.comments.insert(
                    TaskId(uid),
                    jacaplan_core::TaskComment {
                        text,
                        images: Vec::new(),
                    },
                );
            }
            plan.tasks.push(Task {
                id: TaskId(uid),
                name,
                depth: level - 1,
                duration: duration.length,
                duration_basis: duration.basis,
                predecessors,
            });
            expected_dates.push((value(node, "Start"), value(node, "Finish")));
            task_nodes.push(node);
        }
    }
    externals.check(&plan, &mut issues);
    ensure!(
        restored_pins.len() == pins.len(),
        "JacaPlan date pins reference missing tasks"
    );
    let outlines = plan.outline_numbers();
    for (index, &node) in task_nodes.iter().enumerate() {
        if let Some(code) = value(node, "WBS").filter(|code| !code.trim().is_empty())
            && (!plan.wbs_scheme.is_default() || code != outlines[index])
        {
            plan.task_rules
                .entry(plan.tasks[index].id)
                .or_default()
                .wbs_code = Some(code.into());
        }
    }
    for (index, task) in plan.tasks.iter().enumerate() {
        let summary = plan.is_summary(index);
        if summary_uids.contains(&task.id) && !summary {
            issues.insert(format!(
                "{} (#{}) is marked as a summary without children",
                task.name, task.id
            ));
        }
        if summary && task.duration.is_zero() {
            issues.insert(format!(
                "{} (#{}) is a summary marked as a milestone",
                task.name, task.id
            ));
        }
        for predecessor in &task.predecessors {
            if *predecessor == TaskId(0) {
                issues.insert(format!(
                    "{} (#{}): link from the project summary task #{predecessor}",
                    task.name, task.id
                ));
            }
        }
    }
    let mut assignments = resources::read(root, &calendars, &mut plan, &task_nodes, &mut issues)?;
    for (&id, pin) in &pins {
        pin.restore_units(id, &mut plan)?;
    }
    recurrence::read(root, &mut plan, &task_nodes)?;
    for (index, (&node, task)) in task_nodes.iter().zip(&plan.tasks).enumerate() {
        match planning::read_progress(node, task, plan.is_summary(index)) {
            Ok(Some(progress)) => {
                let planning = &mut plan.resources.tasks.entry(task.id).or_default().planning;
                planning.actual_start = progress.actual_start;
                planning.actual_finish = progress.actual_finish;
                planning.remaining_duration = progress.remaining_duration;
                planning.percent_complete = progress.percent_complete;
            }
            Ok(None) => {}
            Err(error) => {
                issues.insert(format!("{} (#{}): {error}", task.name, task.id));
            }
        }
    }
    match baseline::read(
        root,
        &plan,
        project_summary,
        &task_nodes,
        &assignments.nodes,
    ) {
        Ok(mut baselines) => {
            plan.baseline = baselines.remove(&0);
            plan.numbered_baselines = baselines;
        }
        Err(error) => {
            issues.insert(format!("Baseline: {error:#}"));
        }
    }
    budget::read_metadata(root, &mut plan)?;
    network_layout::read(root, &mut plan)?;
    custom_fields::read(root, &mut plan, project_summary, &task_nodes).context("Custom fields")?;
    match interim::read(root, &plan, project_summary, &task_nodes) {
        Ok(interim_plans) => plan.interim_plans = interim_plans,
        Err(error) => {
            issues.insert(format!("Interim plans: {error:#}"));
        }
    }
    unsupported("import", &issues)?;
    assignment_progress::apply(&mut plan, &assignments.nodes)?;
    actual_costs::apply(root, &mut plan, &assignments.nodes)?;
    let restored_splits = leveling::restore_split_sources(root, &mut plan, &assignments.profiles)?;
    timephased::apply_splits(
        &mut plan,
        &mut assignments.profiles,
        &restored_splits,
        &restored_pins,
    )?;
    planned_work::restore(
        root,
        &mut plan,
        &assignments.nodes,
        &assignments.profiles,
        &restored_splits,
    )?;
    assignment_progress::retain_work_for_assignment_timing(
        &mut plan,
        &assignments.nodes,
        &assignments.profiles,
    )?;
    let session = resources::read_work(Session::new(plan)?, &task_nodes)?;
    let session = actual_costs::apply_completed(session, &assignments.nodes)?;
    let plan = session.plan();
    let schedule = session.schedule();
    resources::verify(plan, schedule, &assignments.nodes, &mut issues)?;
    timephased::verify(plan, schedule, &assignments.profiles, &mut issues)?;
    let working_time = task_nodes
        .iter()
        .any(|&node| {
            children(node, "TimephasedData").any(|period| value(period, "Type") == Some("11"))
        })
        .then(|| jacaplan_core::WorkingTime::new(plan))
        .transpose()?;
    for (((task, timing), (start, finish)), node) in plan
        .tasks
        .iter()
        .zip(&schedule.rows)
        .zip(expected_dates)
        .zip(task_nodes)
    {
        if let Err(error) = planning::verify_progress(node, timing) {
            issues.insert(format!("{} (#{}): {error}", task.name, task.id));
        }
        if let Some(calendar) = &working_time
            && let Err(error) = timephased::verify_task_progress(node, timing, calendar)
        {
            issues.insert(format!("{} (#{}): {error}", task.name, task.id));
        }
        assignment_progress::verify_task(node, timing, schedule, &mut issues)?;
        if !schedule.resources.fixed_costs.is_empty() {
            let (_, cost) = schedule
                .resources
                .task_totals
                .get(&task.id)
                .copied()
                .unwrap_or_default();
            let progress = schedule
                .resources
                .task_progress
                .get(&task.id)
                .copied()
                .unwrap_or_default();
            fixed_cost::verify(
                node,
                &format!("Task #{}", task.id),
                cost,
                progress.actual_cost,
                &mut issues,
            )?;
        }
        if !timing.scheduled {
            continue;
        }
        if pins.contains_key(&task.id)
            && (value(node, "Duration").and_then(duration_seconds)
                != Some(timing.duration.minutes() * 60)
                || value(node, "DurationFormat")
                    .and_then(duration_basis)
                    .unwrap_or(default_basis)
                    != timing.duration_basis)
        {
            issues.insert(format!(
                "{} (#{}): source duration differs from the pinned schedule",
                task.name, task.id
            ));
        }
        for (field, source, calculated) in [
            ("start", start, timing.start),
            ("finish", finish, timing.finish),
        ] {
            if let Some(source) = source
                && !matches_timestamp(source, calculated)
            {
                issues.insert(format!(
                    "{} (#{}): source {field} {source} differs from recalculated {}",
                    task.name,
                    task.id,
                    timestamp(calculated)
                ));
            }
        }
    }
    if let Some(summary) = project_summary
        && !schedule.resources.fixed_costs.is_empty()
    {
        fixed_cost::verify(
            summary,
            "Project summary",
            schedule.resources.total_cost,
            schedule.resources.actual_cost,
            &mut issues,
        )?;
    }
    let (field, source, calculated) = if from_finish {
        ("start", start_text, schedule.start)
    } else {
        ("finish", value(root, "FinishDate"), schedule.finish)
    };
    if let (Some(source), Some(calculated)) = (source, calculated)
        && !matches_timestamp(source, calculated)
    {
        issues.insert(format!(
            "Project {field} {source} differs from recalculated {}",
            timestamp(calculated)
        ));
    }
    unsupported("import", &issues)?;
    Ok(Review {
        value: session,
        omissions,
    })
}

fn duration_basis(format: &str) -> Option<DurationBasis> {
    match format {
        "3" | "5" | "7" | "9" | "11" | "35" | "37" | "39" | "41" | "43" => {
            Some(DurationBasis::Working)
        }
        "4" | "6" | "8" | "10" | "12" | "36" | "38" | "40" | "42" | "44" => {
            Some(DurationBasis::Elapsed)
        }
        _ => None,
    }
}

fn read_task_duration(
    node: Element<'_, '_>,
    label: &str,
    summary: bool,
    manual: bool,
    issues: &mut BTreeSet<String>,
) -> WorkDuration {
    if summary {
        if flag(node, "Milestone") {
            issues.insert(format!("{label}: a summary is marked as a milestone"));
        }
        return WorkDuration::DAY;
    }
    let duration = value(node, "Duration")
        .and_then(duration_minutes)
        .map(WorkDuration::from_minutes);
    match duration {
        Some(duration) => duration,
        None if flag(node, "Milestone") && value(node, "Duration").is_none() => WorkDuration::ZERO,
        None if manual && value(node, "Duration").is_none() => WorkDuration::DAY,
        _ => {
            issues.insert(format!(
                "{label}: duration is missing, invalid or below minute precision"
            ));
            WorkDuration::DAY
        }
    }
}

fn check_task_features(node: Element<'_, '_>, label: &str, issues: &mut BTreeSet<String>) {
    let features = [
        (
            flag(node, "ExternalTask")
                || flag(node, "IsSubproject")
                || flag(node, "IsSubprojectReadOnly"),
            "external task or subproject",
        ),
        (
            flag(node, "ResumeValid")
                || resources::has_stop_resume_gap(node) && !assignment_progress::tracked(node)
                || children(node, "TimephasedData").any(|period| {
                    value(period, "Type") != Some("11")
                        && baseline_usage::task_period_slot(period).is_none()
                }),
            "tracked pauses or task-level timephased data",
        ),
    ];
    for (present, feature) in features {
        if present {
            issues.insert(format!("{label}: {feature}"));
        }
    }
}

fn work_hours() -> [(NaiveTime, NaiveTime); 2] {
    let clock = |minute: u32| {
        NaiveTime::from_num_seconds_from_midnight_opt(minute * 60, 0)
            .expect("fixed project work hours")
    };
    WORK_PERIODS.map(|(from, to)| (clock(from), clock(to)))
}

fn matches_timestamp(source: &str, point: SchedulePoint) -> bool {
    parse_datetime(source).is_some_and(|parsed| {
        parsed.date() == point.date && (!source.contains('T') || parsed.time() == point.time)
    })
}

fn timestamp(point: SchedulePoint) -> String {
    point.datetime().format("%Y-%m-%dT%H:%M:%S").to_string()
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\r', "&#13;")
}

fn xml_text(text: &str) -> bool {
    text.chars().all(|c| matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}'))
}

fn element(xml: &mut String, indent: usize, tag: &str, content: impl std::fmt::Display) {
    writeln!(
        xml,
        "{:indent$}<{tag}>{}</{tag}>",
        "",
        escaped(&content.to_string())
    )
    .unwrap();
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExportOptions {
    /// Export purchases as linked tasks with their costs and dates in every saved baseline.
    pub procurement_as_tasks: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            procurement_as_tasks: true,
        }
    }
}

pub fn export(plan: &Plan) -> Result<String> {
    Ok(review_export(plan)?.value)
}

pub fn review_export(plan: &Plan) -> Result<Review<String>> {
    review_export_with_options(plan, ExportOptions::default())
}

pub fn review_export_with_options(plan: &Plan, options: ExportOptions) -> Result<Review<String>> {
    let mut omissions: BTreeSet<String> = plan
        .comments
        .iter()
        .filter(|(_, comment)| !comment.images.is_empty())
        .map(|(task, _)| format!("Task #{task}: attached comment pictures"))
        .collect();
    let has_items = !plan.procurement.is_empty();
    let has_budgets = plan
        .baselines()
        .any(|(_, saved)| saved.procurement.is_some());
    let value = if !has_items && !has_budgets {
        export_plan(plan, None)?
    } else if !options.procurement_as_tasks {
        // Recalculate the exchange copy without purchase links. Otherwise the
        // XML can retain task dates that depend on predecessors we omitted.
        let mut copy = plan.clone();
        if has_items {
            copy.procurement = Default::default();
            omissions.insert("Procurement items and automatic lead-time links are omitted. Dependent task dates may change.".into());
        }
        if has_budgets {
            procurement::baselines::omit(&mut copy)?;
            omissions.insert("Procurement baselines are omitted from this export.".into());
        }
        export_plan(&copy, None)?
    } else if has_items {
        let original = Schedule::calculate(plan)?;
        let mut copy = procurement::project(plan, &original)?;
        procurement::baselines::merge(plan, &mut copy, &mut omissions)?;
        omissions.insert("The editable bill of materials stays in the native file. Purchases import as ordinary tasks.".into());
        export_plan(&copy, Some((plan, &original)))?
    } else {
        // Deleted purchases still contribute to the historical project budget.
        let mut copy = plan.clone();
        procurement::baselines::merge(plan, &mut copy, &mut omissions)?;
        export_plan(&copy, None)?
    };
    Ok(Review { value, omissions })
}

fn export_plan(plan: &Plan, source: Option<(&Plan, &Schedule)>) -> Result<String> {
    let mut exchange_issues = BTreeSet::new();
    for (&task, row) in &plan.resources.tasks {
        for (&resource, assignment) in &row.planning.assignments {
            if assignment.proposed {
                exchange_issues.insert(format!("Task #{task}, resource #{resource}: assignment-specific proposed bookings (BookingType) have no equivalent in Schedule XML"));
            }
            if !assignment.actual_hours.is_empty() {
                exchange_issues.insert(format!("Task #{task}, resource #{resource}: hourly actuals require a native JacaPlan plan to preserve their precision"));
            }
        }
    }
    let external_tasks = external_links::exportable(plan, &mut exchange_issues);
    unsupported("export", &exchange_issues)?;
    anyhow::ensure!(
        plan.task_rules
            .values()
            .all(|rules| rules.remaining_not_before.is_none()),
        "Task-specific remaining work dates require a native JacaPlan plan"
    );
    anyhow::ensure!(
        plan.engineering.learning_questions().is_empty(),
        "Schedule XML cannot store engineering learning history. Save the plan as a native .jplan file."
    );
    anyhow::ensure!(
        plan.engineering.github().is_none(),
        "Schedule XML cannot store external work links. Save the plan as a native .jplan file."
    );
    anyhow::ensure!(
        !plan.has_schedule_risk_details(),
        "Schedule XML cannot store schedule risk settings and results. Save the plan as a native .jplan file."
    );
    anyhow::ensure!(
        plan.engineering.handovers().is_empty(),
        "Schedule XML cannot store manufacturing handover and review history. Save the plan as a native .jplan file."
    );
    anyhow::ensure!(
        !plan.has_build_cost_details(),
        "Schedule XML cannot store build cost attribution and estimate approvals. Save the plan as a native .jplan file."
    );
    anyhow::ensure!(
        !plan.resources.has_facility_details(),
        "Schedule XML cannot store facility reservations or capability requirements. Save the plan as a native .jplan file."
    );
    anyhow::ensure!(
        !plan.project_records.has_change_impact(),
        "Schedule XML cannot store engineering change impact. Save the plan as a native .jplan file."
    );
    anyhow::ensure!(
        plan.engineering.verification_activities().is_empty(),
        "Schedule XML cannot store verification results and applicability reviews. Save the plan as a native .jplan file."
    );
    anyhow::ensure!(
        plan.engineering.requirements().is_empty(),
        "Schedule XML cannot store requirement revisions and coverage links. Save the plan as a native .jplan file."
    );
    anyhow::ensure!(
        plan.engineering.builds().is_empty(),
        "Schedule XML cannot store prototype builds. Save the plan as a native .jplan file."
    );
    anyhow::ensure!(
        plan.engineering.configurations().is_empty(),
        "Schedule XML cannot store prototype configurations. Save the plan as a native .jplan file."
    );
    anyhow::ensure!(
        !plan.project_records.has_supplier_flow(),
        "Schedule XML cannot store supplier lifecycle stages or material quantities. Save the plan as a native .jplan file."
    );
    anyhow::ensure!(
        plan.engineering.gates().is_empty(),
        "Schedule XML cannot store stage gates or their decisions. Save the plan as a native .jplan file."
    );
    anyhow::ensure!(
        plan.engineering.is_default(),
        "Schedule XML cannot store engineering artefacts or relationships. Save the plan as a native .jplan file."
    );
    anyhow::ensure!(
        plan.scenarios.is_empty(),
        "Schedule XML cannot store recovery scenarios. Save the plan as a native .jplan file."
    );
    let schedule = Schedule::calculate(plan)?;
    if let Some((original, before)) = source {
        procurement::verify(original, before, &schedule)?;
    }
    let pins = date_pins::collect(plan, &schedule);
    let split_sources = leveling::split_sources(plan, &schedule);
    let mut issues = BTreeSet::new();
    planning::check_export(plan, &mut issues);
    baseline::check_export(plan, &mut issues);
    interim::check_export(plan, &mut issues);
    custom_fields::check_export(plan, &mut issues);
    let calendars = calendar::Exported::new(plan, &mut issues);
    let anchored_date = plan.finish_anchor.map_or(plan.start, |at| at.date());
    if !is_project_date(anchored_date)
        || [schedule.start, schedule.finish]
            .into_iter()
            .flatten()
            .any(|point| !is_project_date(point.date))
    {
        issues.insert("Scheduled dates outside the supported 1984–2149 interchange range".into());
    }
    if !xml_text(&plan.name) || plan.name.chars().count() > 512 {
        issues.insert(
            "Project name exceeds 512 characters or contains a character XML cannot represent"
                .into(),
        );
    }
    for (&date, name) in &plan.calendar.holidays {
        if !is_project_date(date) || !xml_text(name) || name.chars().count() > 512 {
            issues.insert(format!("Holiday on {date} has an unsupported date or name"));
        }
    }
    for task in &plan.tasks {
        if task.id.0 > i32::MAX as u32 || !xml_text(&task.name) || task.name.chars().count() > 255 {
            issues.insert(format!("Task #{} has an unsupported UID or name", task.id));
        }
    }
    resources::check_export(plan, &schedule, &split_sources, &pins, &mut issues);
    unsupported("export", &issues)?;

    let work_hours = work_hours();
    let mut xml = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n".to_owned();
    leveling::write_split_sources(&mut xml, &split_sources)?;
    date_pins::write(&mut xml, &pins)?;
    network_layout::write(&mut xml, &plan.network_layout)?;
    actual_costs::write_metadata(&mut xml, plan, &schedule)?;
    planned_work::write(&mut xml, plan)?;
    baseline::write_capture_dates(&mut xml, plan);
    baseline::write_cost_curves(&mut xml, plan)?;
    budget::write_metadata(&mut xml, plan)?;
    interim::write_capture_dates(&mut xml, plan);
    let recurring = recurrence::write(&mut xml, plan)?;
    writeln!(xml, "<Project xmlns=\"{NS}\">").unwrap();
    let modern = plan
        .task_rules
        .values()
        .any(|rules| rules.inactive || rules.manual.is_some())
        || pins.values().any(date_pins::Pins::needs_manual);
    element(&mut xml, 2, "SaveVersion", if modern { 14 } else { 12 });
    element(&mut xml, 2, "Title", &plan.name);
    element(
        &mut xml,
        2,
        "ScheduleFromStart",
        u8::from(plan.finish_anchor.is_none()),
    );
    if let Some(finish) = plan.finish_anchor {
        if let Some(start) = schedule.start {
            element(&mut xml, 2, "StartDate", timestamp(start));
        }
        element(
            &mut xml,
            2,
            "FinishDate",
            finish.format("%Y-%m-%dT%H:%M:%S"),
        );
    } else {
        let time = if !plan.resources.calendars.is_empty()
            || plan.resources.pool.values().any(|resource| {
                resource.planning.calendar != jacaplan_core::WorkingCalendar::default()
            }) {
            NaiveTime::MIN
        } else {
            work_hours[0].0
        };
        element(&mut xml, 2, "StartDate", format!("{}T{time}", plan.start));
        if let Some(finish) = schedule.finish {
            element(&mut xml, 2, "FinishDate", timestamp(finish));
        }
    }
    if plan.critical_path.slack_days != 0 {
        element(
            &mut xml,
            2,
            "CriticalSlackLimit",
            plan.critical_path.slack_days,
        );
    }
    let has_fixed_cost = !plan.resources.project_fixed_cost.is_default()
        || !plan.resources.default_fixed_cost_accrual.is_default()
        || plan
            .task_rules
            .values()
            .any(|rules| !rules.fixed_cost.is_default());
    if !plan.resources.pool.is_empty() || plan.baselines().next().is_some() || has_fixed_cost {
        element(&mut xml, 2, "CurrencyDigits", 2);
    }
    element(&mut xml, 2, "CurrencyCode", &plan.resources.currency);
    element(&mut xml, 2, "CalendarUID", 1);
    element(&mut xml, 2, "DefaultStartTime", work_hours[0].0);
    element(&mut xml, 2, "DefaultFinishTime", work_hours[1].1);
    let units = plan.work_time_units;
    element(&mut xml, 2, "MinutesPerDay", units.minutes_per_day);
    element(&mut xml, 2, "MinutesPerWeek", units.minutes_per_week);
    if units.days_per_month != jacaplan_core::WorkTimeUnits::default().days_per_month {
        element(&mut xml, 2, "DaysPerMonth", units.days_per_month);
    }
    if !plan.resources.default_fixed_cost_accrual.is_default() {
        element(
            &mut xml,
            2,
            "DefaultFixedCostAccrual",
            fixed_cost::code(plan.resources.default_fixed_cost_accrual),
        );
    }
    element(&mut xml, 2, "DurationFormat", 7);
    if plan.resources.manual_actual_costs {
        element(&mut xml, 2, "EditableActualCosts", 1);
    }
    if pins.values().any(date_pins::Pins::has_constraint) {
        element(&mut xml, 2, "HonorConstraints", 1);
    }
    if plan.critical_path.multiple {
        element(&mut xml, 2, "MultipleCriticalPaths", 1);
    }
    element(
        &mut xml,
        2,
        "WeekStartDay",
        plan.report_week_start.num_days_from_sunday(),
    );
    if plan.earned_value.baseline_slot != 0 {
        element(
            &mut xml,
            2,
            "BaselineForEarnedValue",
            plan.earned_value.baseline_slot,
        );
    }
    if let Some(status) = plan.resources.status_date {
        element(&mut xml, 2, "StatusDate", format!("{status}T00:00:00"));
    }
    if !plan.earned_value.default_method.is_default() {
        element(
            &mut xml,
            2,
            "DefaultTaskEVMethod",
            earned_value::code(plan.earned_value.default_method),
        );
    }
    wbs::write(&mut xml, &plan.wbs_scheme);
    custom_fields::write_definitions(&mut xml, plan);
    calendars.write(&mut xml);
    xml.push_str("  <Tasks>\n");
    baseline::write_summary(&mut xml, plan, &schedule);
    for (index, ((task, timing), outline)) in plan
        .tasks
        .iter()
        .zip(&schedule.rows)
        .zip(plan.outline_numbers())
        .enumerate()
    {
        let summary = plan.is_summary(index);
        xml.push_str("    <Task>\n");
        element(&mut xml, 6, "UID", task.id);
        element(&mut xml, 6, "ID", index + 1);
        element(&mut xml, 6, "Name", &task.name);
        let settings = plan.resources.tasks.get(&task.id);
        let progress = schedule
            .resources
            .task_progress
            .get(&task.id)
            .copied()
            .unwrap_or_default();
        let pin = pins.get(&task.id);
        let projected_manual = pin
            .filter(|pin| pin.needs_manual())
            .map(|_| ManualSchedule::from_timing(timing));
        let manual = plan.manual_schedule(task.id).or(projected_manual.as_ref());
        if plan.explicitly_inactive(task.id) {
            element(&mut xml, 6, "Active", 0);
        }
        if manual.is_some() {
            element(&mut xml, 6, "Manual", 1);
        }
        element(
            &mut xml,
            6,
            "Type",
            settings.map_or(1, |settings| resources::task_type(settings.task_type)),
        );
        if let Some(code) = plan.wbs_code(task.id) {
            element(&mut xml, 6, "WBS", code);
        }
        element(&mut xml, 6, "OutlineNumber", outline);
        element(&mut xml, 6, "OutlineLevel", task.depth + 1);
        if let Some(priority) = plan
            .task_priority(index)
            .filter(|&priority| priority != jacaplan_core::TaskPlanning::DEFAULT_PRIORITY)
        {
            element(&mut xml, 6, "Priority", priority);
        }
        if timing.scheduled {
            element(&mut xml, 6, "Start", timestamp(timing.start));
            element(&mut xml, 6, "Finish", timestamp(timing.finish));
        }
        let duration = if timing.scheduled {
            Some(timing.duration_input())
        } else if let Some(manual) = manual {
            manual.task_duration()
        } else {
            Some(task.duration_input())
        };
        if let Some(TaskDuration { length, basis, .. }) = duration {
            element(&mut xml, 6, "Duration", resources::xml_duration(length));
            let day = basis.minutes_per_day();
            let minutes = length.minutes();
            let format = if minutes.is_multiple_of(day) {
                7
            } else if minutes.is_multiple_of(MINUTES_PER_HOUR) {
                5
            } else {
                3
            };
            element(
                &mut xml,
                6,
                "DurationFormat",
                format + u8::from(!basis.is_working()),
            );
        }
        if let Some((work, _)) = schedule.resources.task_totals.get(&task.id) {
            element(&mut xml, 6, "Work", resources::xml_duration(*work));
        }
        if !summary && let Some(stop) = progress.actual_stop {
            element(&mut xml, 6, "Stop", timestamp(stop));
            if let Some(resume) = timing.remaining_start.or(timing.actual_finish) {
                element(&mut xml, 6, "Resume", timestamp(resume));
            }
        }
        element(
            &mut xml,
            6,
            "EffortDriven",
            u8::from(settings.is_some_and(|settings| {
                settings.effort_driven || settings.task_type == jacaplan_core::TaskType::FixedWork
            })),
        );
        if recurring.contains(&task.id) {
            element(&mut xml, 6, "Recurring", 1);
        }
        if timing.estimated {
            element(&mut xml, 6, "Estimated", 1);
        }
        element(&mut xml, 6, "Milestone", u8::from(timing.milestone));
        element(&mut xml, 6, "Summary", u8::from(summary));
        element(&mut xml, 6, "Critical", u8::from(timing.critical()));
        if let Some(slack) = timing.slack {
            element(
                &mut xml,
                6,
                "TotalSlack",
                i64::try_from(slack.minutes()).unwrap()
                    * if timing.negative_slack { -10 } else { 10 },
            );
        }
        fixed_cost::write(
            &mut xml,
            plan.fixed_cost(task.id),
            plan.resources.default_fixed_cost_accrual,
        );
        let cost = schedule
            .resources
            .task_totals
            .get(&task.id)
            .filter(|_| !schedule.resources.fixed_costs.is_empty())
            .map(|&(_, cost)| cost);
        if let Some(settings) = settings {
            planning::write_progress(&mut xml, &settings.planning, timing, progress, cost);
        } else if let Some(cost) = cost {
            element(&mut xml, 6, "Cost", cost);
            if progress.actual_cost != 0 {
                element(&mut xml, 6, "ActualCost", progress.actual_cost);
            }
            element(&mut xml, 6, "RemainingCost", cost - progress.actual_cost);
        }
        let calendar_uid =
            calendars.task_uid(settings.and_then(|settings| settings.planning.calendar.as_deref()));
        let ignore_resources =
            settings.is_some_and(|settings| settings.planning.ignore_resource_calendar);
        planning::write_dates(
            &mut xml,
            plan,
            summary,
            calendar_uid,
            ignore_resources,
            timing,
            pin.and_then(|pin| pin.constraint(timing)),
        );
        if let Some(comment) = plan
            .comments
            .get(&task.id)
            .filter(|comment| !comment.text.trim().is_empty())
        {
            element(&mut xml, 6, "Notes", &comment.text);
        }
        earned_value::write_task(&mut xml, plan, task.id, summary);
        planning::write_links(&mut xml, plan, task);
        interim::write_task(&mut xml, plan, task.id);
        custom_fields::write_values(
            &mut xml,
            plan,
            &schedule,
            jacaplan_core::FieldScope::Task,
            task.id.0,
        );
        for (number, baseline) in plan.baselines() {
            if let Some(row) = baseline.tasks.get(&task.id) {
                baseline::write_task(&mut xml, number, row, baseline.fixed_costs.get(&task.id));
            }
        }
        for (number, baseline) in plan.baselines() {
            if let Some(row) = baseline.tasks.get(&task.id) {
                baseline_usage::write_task_periods(&mut xml, task.id, number, &row.usage);
            }
        }
        if let Some(input) = manual {
            planning::write_manual(&mut xml, input);
        }
        if let Some(rules) = plan.task_rules.get(&task.id) {
            if rules.prevent_leveling_split {
                element(&mut xml, 6, "LevelingCanSplit", 0);
            }
            if rules.rollup_milestone {
                element(&mut xml, 6, "Rollup", 1);
            }
            let link = &rules.hyperlink;
            for (field, text) in [
                ("Hyperlink", &link.title),
                ("HyperlinkAddress", &link.address),
                ("HyperlinkSubAddress", &link.subaddress),
            ] {
                if !text.is_empty() {
                    element(&mut xml, 6, field, text);
                }
            }
        }
        xml.push_str("    </Task>\n");
    }
    external_links::write_tasks(&mut xml, plan.tasks.len() + 1, external_tasks);
    xml.push_str("  </Tasks>\n");
    resources::write(&mut xml, plan, &schedule, &calendars, &split_sources, &pins);
    xml.push_str("</Project>\n");
    if plan.resources.manual_actual_costs
        || !plan.resources.calendars.is_empty()
        || !plan.resources.tasks.is_empty()
        || !plan.task_rules.is_empty()
        || plan.baselines().next().is_some()
        || !plan.earned_value.is_default()
        || has_fixed_cost
        || !plan.custom_fields.is_empty()
    {
        let imported =
            parse(&xml).context("Schedule XML could not preserve the current schedule")?;
        ensure!(
            plan.baselines().count() == imported.baselines().count()
                && plan.baselines().all(|(slot, saved)| {
                    let mut expected = saved.clone();
                    expected.procurement = None;
                    imported.baseline_at(slot) == Some(&expected)
                }),
            "Schedule XML could not preserve the saved baselines"
        );
        ensure!(
            plan.earned_value == imported.earned_value
                && plan.tasks.iter().all(|task| {
                    plan.task_earned_value(task.id) == imported.task_earned_value(task.id)
                }),
            "Schedule XML could not preserve the earned value settings"
        );
        actual_costs::verify_export(plan, &imported)?;
        ensure!(
            plan.custom_fields == imported.custom_fields,
            "Schedule XML could not preserve the custom fields"
        );
        ensure!(
            plan.resources.default_fixed_cost_accrual
                == imported.resources.default_fixed_cost_accrual
                && plan.fixed_cost(TaskId(0)) == imported.fixed_cost(TaskId(0))
                && plan
                    .tasks
                    .iter()
                    .all(|task| plan.fixed_cost(task.id) == imported.fixed_cost(task.id)),
            "Schedule XML could not preserve fixed costs"
        );
        if plan.has_leveling() || !pins.is_empty() {
            let reopened = Schedule::calculate(&imported)?;
            if !pins.is_empty() {
                ensure!(
                    date_pins::collect(&imported, &reopened) == pins,
                    "Schedule XML could not preserve the editable date pins"
                );
            }
            if plan.has_leveling() {
                leveling::verify_export(&schedule, &reopened)?;
            }
        }
    }
    Ok(xml)
}

#[cfg(test)]
mod reader_tests {
    use super::*;

    #[test]
    fn resource_scaling_preserves_xml_decimal_spellings_and_range() {
        assert_eq!(resources::scaled(".0", 2), None);
        assert_eq!(resources::scaled("+1", 2), Some(100));
        assert_eq!(resources::scaled("1.250", 2), Some(125));
        assert_eq!(
            resources::scaled("18446744073709551616", 0),
            Some(1u128 << 64)
        );
        assert_eq!(resources::scaled(&u128::MAX.to_string(), 1), None);
    }

    #[test]
    fn whole_minute_durations_require_an_exact_representable_value() {
        assert_eq!(duration_minutes("PT0S"), Some(0));
        assert_eq!(duration_minutes("PT1H120S"), Some(62));
        assert_eq!(duration_minutes("PT59S"), None);
        assert_eq!(duration_minutes("PT18446744073709551615H"), None);
        assert_eq!(duration_minutes(""), None);
    }

    #[test]
    fn singleton_metadata_counts_only_matching_document_instructions() {
        let doc =
            Document::parse("<?row first?><Project><?single nested?></Project><?row second?>")
                .unwrap();
        let root = doc.root_element();
        assert!(
            singleton_instruction(root, "single", "duplicate")
                .unwrap()
                .is_none()
        );
        let rows: Vec<_> = instructions(root, "row").map(|row| row.value).collect();
        assert_eq!(rows, [Some("first"), Some("second")]);
        assert_eq!(
            singleton_instruction(root, "row", "duplicate row")
                .unwrap_err()
                .to_string(),
            "duplicate row"
        );
    }
}
