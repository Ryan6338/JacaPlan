use anyhow::{Context, Result, bail};
use jacaplan_core::{Command, Session, TaskId};
use jacaplan_formats::{
    NativeSnapshot, check_export, master, mspdi, open_native, open_native_session,
    open_native_session_snapshot, reports,
};
use std::{env, path::Path};

#[cfg(feature = "external-refresh")]
#[path = "jacaplan-cli/external_work.rs"]
mod external_work;

const USAGE: &str = "Usage:
  jacaplan-cli inspect <plan.jplan|plan.xml|master.jmaster>
  jacaplan-cli resources <plan.jplan|plan.xml>
  jacaplan-cli export <plan.jplan|plan.xml> <output.xml> [--no-procurement-as-tasks | --procurement-as-tasks]
  jacaplan-cli pdf <plan.jplan|plan.xml> <output.pdf> <start-YYYY-MM-DD> <end-YYYY-MM-DD> [baseline-slot ...]
  jacaplan-cli reports <plan.jplan>
  jacaplan-cli report-pdf <plan.jplan> <output.pdf> <report-name>
  jacaplan-cli timeline-pdf <plan.jplan> <output.pdf>
  jacaplan-cli network-pdf <plan.jplan|plan.xml> <output.pdf> [first|every|separate|none] [a4-landscape|a4-portrait|letter-landscape|letter-portrait] [keep|split|single] [path-task-id]
  jacaplan-cli master-network-pdf <master.jmaster> <project-id> <output.pdf>
  jacaplan-cli calendar-pdf <plan.jplan|plan.xml> <output.pdf> <start-YYYY-MM-DD> <end-YYYY-MM-DD>
  jacaplan-cli csv <plan.jplan|plan.xml> <output.csv> <tasks|milestones|resource-usage>
  jacaplan-cli html <plan.jplan|plan.xml> <output.html>
  jacaplan-cli import <plan.xml> <output.jplan>
  jacaplan-cli usage-xlsx <plan.jplan|plan.xml> <usage.xlsx>
  jacaplan-cli risk <plan.jplan> [--iterations N] [--seed N] [--json] [--save]
  jacaplan-cli duration <plan.jplan> <task-id> <duration (e.g. \"1d 3h 30m\" or 2ed)>";

#[cfg(feature = "external-refresh")]
const EXTERNAL_USAGE: &str = "
  jacaplan-cli external-work <plan.jplan>
  jacaplan-cli external-repo <plan.jplan> <owner/name>
  jacaplan-cli external-link <plan.jplan> <issue:N|pull:N|commit:SHA> <task:N|backlog:N|artefact:N> [--propose-done]
  jacaplan-cli external-unlink <plan.jplan> <issue:N|pull:N|commit:SHA>
  jacaplan-cli external-preview <plan.jplan> <new-review.json>
  jacaplan-cli external-apply <plan.jplan> <review.json> [issue:N|pull:N ...]";
#[cfg(not(feature = "external-refresh"))]
const EXTERNAL_USAGE: &str = "";

fn main() {
    if let Err(error) = run() {
        eprintln!("{error:#}");
        std::process::exit(1);
    }
}

fn parse_date(value: &Path) -> Result<chrono::NaiveDate> {
    value
        .to_str()
        .context("Use YYYY-MM-DD for the date range")?
        .parse()
        .context("Use YYYY-MM-DD for the date range")
}

fn run() -> Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let words: Vec<_> = args.iter().map(Path::new).collect();
    let (command, inputs) = match words.split_first() {
        None => {
            println!("{USAGE}{EXTERNAL_USAGE}");
            return Ok(());
        }
        Some((command, _)) if *command == Path::new("--help") => {
            println!("{USAGE}{EXTERNAL_USAGE}");
            return Ok(());
        }
        Some((command, inputs)) => (command.to_str(), inputs),
    };
    match (command, inputs) {
        (Some("risk"), [source, options @ ..]) => schedule_risk(source, options)?,
        #[cfg(feature = "external-refresh")]
        (Some(command), inputs) if command.starts_with("external-") => {
            external_work::run(command, inputs)?
        }
        #[cfg(not(feature = "external-refresh"))]
        (Some(command), _) if command.starts_with("external-") => {
            bail!("External work commands require the external-refresh feature.")
        }
        (Some("reports"), [source]) => {
            let plan = open_native(source)?;
            for report in &plan.reports {
                println!("{}", report.name);
            }
        }
        (Some("report-pdf"), [source, destination, name]) => {
            check_export(source, destination)?;
            let session = open_native_session(source)?;
            let plan = session.plan();
            let name = name.to_str().context("Use a valid report name")?;
            let report = plan.reports.iter()
                .find(|report| report.name == name)
                .with_context(|| {
                    format!("No saved report named {name:?}. Use jacaplan-cli reports to list report names.")
                })?;
            reports::save_designed_report_pdf(destination, plan, session.schedule(), report)?;
        }
        (Some("pdf"), [source, destination, from, through, slots @ ..]) => {
            check_export(source, destination)?;
            let session = load(source)?;
            let mut slots = slots
                .iter()
                .map(|value| {
                    value
                        .to_str()
                        .and_then(|value| value.parse::<u8>().ok())
                        .context("Use a baseline slot from 0 to 10")
                })
                .collect::<Result<Vec<_>>>()?;
            if slots.is_empty() {
                slots.push(0);
            }
            reports::save_pdf_for_baselines(
                destination,
                session.plan(),
                session.schedule(),
                reports::GanttPdf {
                    from: parse_date(from)?,
                    through: parse_date(through)?,
                    baseline: true,
                },
                &slots,
            )?;
        }
        (Some("calendar-pdf"), [source, destination, from, through]) => {
            check_export(source, destination)?;
            let session = load(source)?;
            reports::save_calendar_pdf(
                destination,
                session.plan(),
                session.schedule(),
                reports::CalendarPdf {
                    from: parse_date(from)?,
                    through: parse_date(through)?,
                    weeks_per_page: 6,
                    resource: None,
                },
                None,
            )?;
        }
        (Some("network-pdf"), [source, destination, options @ ..]) if options.len() <= 4 => {
            check_export(source, destination)?;
            let session = load(source)?;
            let plan = session.plan();
            let legend = match options.first().map(|value| value.to_str()) {
                None => plan.network_layout.print_legend,
                Some(Some("first")) => reports::NetworkLegend::FirstPage,
                Some(Some("every")) => reports::NetworkLegend::EveryPage,
                Some(Some("separate")) => reports::NetworkLegend::SeparatePage,
                Some(Some("none")) => reports::NetworkLegend::None,
                _ => bail!("Choose first, every, separate, or none for the Network legend"),
            };
            let paper = match options.get(1).map(|value| value.to_str()) {
                None => plan.network_layout.print_paper,
                Some(Some("a4-landscape")) => reports::NetworkPaper::A4Landscape,
                Some(Some("a4-portrait")) => reports::NetworkPaper::A4Portrait,
                Some(Some("letter-landscape")) => reports::NetworkPaper::LetterLandscape,
                Some(Some("letter-portrait")) => reports::NetworkPaper::LetterPortrait,
                _ => {
                    bail!("Choose a4-landscape, a4-portrait, letter-landscape, or letter-portrait")
                }
            };
            let keep_cards_together = match options.get(2).map(|value| value.to_str()) {
                None => plan.network_layout.keep_cards_together,
                Some(Some("keep" | "single")) => true,
                Some(Some("split")) => false,
                _ => bail!("Choose keep, split, or single for the Network export layout"),
            };
            let path_task = options
                .get(3)
                .map(|value| -> Result<TaskId> {
                    Ok(TaskId(
                        value
                            .to_str()
                            .context("Expected a numeric path task ID")?
                            .parse()
                            .context("Expected a numeric path task ID")?,
                    ))
                })
                .transpose()?;
            reports::save_network_pdf(
                destination,
                plan,
                session.schedule(),
                &plan.network_layout,
                reports::NetworkPdf {
                    legend,
                    paper,
                    keep_cards_together,
                    single_sheet: options
                        .get(2)
                        .is_some_and(|value| value.to_str() == Some("single")),
                    path_task,
                },
            )?;
        }
        (Some("master-network-pdf"), [source, project, destination]) => {
            check_export(source, destination)?;
            if !destination
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"))
            {
                bail!("Choose a .pdf output path for the linked project diagram.");
            }
            let project = project.to_str().context("Expected a linked project ID")?;
            let (file, _) = master::open(source)?;
            let view = master::MasterView::refresh(source, &file);
            view.check_export(None, destination)?;
            let schedule = view
                .schedule
                .as_ref()
                .context("The master schedule could not be resolved.")?;
            let id = schedule
                .projects
                .keys()
                .find(|id| id.to_string() == project)
                .with_context(|| format!("Linked project {project} is unavailable."))?;
            let snapshot = schedule
                .linked_network(id)
                .context("The linked project diagram is unavailable.")?;
            let layout = &snapshot.plan.network_layout;
            reports::save_network_pdf(
                destination,
                &snapshot.plan,
                &snapshot.schedule,
                layout,
                reports::NetworkPdf {
                    legend: layout.print_legend,
                    paper: layout.print_paper,
                    keep_cards_together: layout.keep_cards_together,
                    ..Default::default()
                },
            )?;
        }
        (Some("timeline-pdf"), [source, destination]) => {
            check_export(source, destination)?;
            let session = load(source)?;
            reports::save_timeline_pdf(destination, session.plan(), session.schedule())?;
        }
        (Some("html"), [source, destination]) => {
            check_export(source, destination)?;
            let session = load(source)?;
            jacaplan_formats::html::save_html(
                destination,
                session.plan(),
                session.schedule(),
                chrono::Local::now().naive_local(),
            )?;
        }
        (Some("csv"), [source, destination, kind]) => {
            check_export(source, destination)?;
            use reports::CsvReport;
            let kind = match kind.to_str() {
                Some("tasks") => CsvReport::Tasks,
                Some("milestones") => CsvReport::Milestones,
                Some("resource-usage") => CsvReport::ResourceUsage,
                _ => bail!("Choose tasks, milestones, or resource-usage"),
            };
            let session = load(source)?;
            reports::save_csv(destination, session.plan(), session.schedule(), kind)?;
        }
        (Some("inspect"), [source]) if jacaplan_formats::master::is_master(source) => {
            inspect_master(source)?;
        }
        (Some("inspect"), [source]) => {
            let session = load(source)?;
            let (plan, schedule) = (session.plan(), session.schedule());
            let start = if plan.finish_anchor.is_some() {
                schedule.start.map_or("—".into(), |point| {
                    point.datetime().format("%Y-%m-%d %H:%M").to_string()
                })
            } else {
                plan.start.to_string()
            };
            println!(
                "{} | Start {} | Finish {}",
                plan.name,
                start,
                schedule.finish.map_or("—".into(), |point| point
                    .datetime()
                    .format("%Y-%m-%d %H:%M")
                    .to_string())
            );
            if let Some(target) = plan.finish_anchor {
                println!("Scheduled from finish {}", target.format("%Y-%m-%d %H:%M"));
            }
            for (task, timing) in plan.tasks.iter().zip(&schedule.rows) {
                if !timing.scheduled {
                    let status = if timing.active {
                        "Unscheduled"
                    } else {
                        "Inactive"
                    };
                    println!("#{}  {}  | {status}", task.id, task.name);
                    continue;
                }
                let slack = timing.slack_duration().map_or("—".into(), |work| {
                    let work = work.display_with_units(plan.work_time_units);
                    if timing.negative_slack {
                        format!("-{work}")
                    } else {
                        work.to_string()
                    }
                });
                let links = plan
                    .dependencies(task)
                    .map(|link| link.display_with_units(plan.work_time_units).to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                let name = format!(
                    "{}{}{}",
                    "  ".repeat(task.depth),
                    task.name,
                    if timing.critical() { " *" } else { "" }
                );
                println!(
                    "#{}  {name}  | {}  {} → {}  | slack {slack} | predecessors [{}]",
                    task.id,
                    timing
                        .duration_input()
                        .display_with_units(plan.work_time_units),
                    timing.start.datetime().format("%Y-%m-%d %H:%M"),
                    timing.finish.datetime().format("%Y-%m-%d %H:%M"),
                    links
                );
                println!("    {}", plan.explain_start(timing));
            }
        }
        (Some("resources"), [source]) => {
            let session = load(source)?;
            let plan = session.plan();
            let schedule = &session.schedule().resources;
            let money = |cents: u128| {
                format!(
                    "{} {}",
                    plan.resources.currency,
                    jacaplan_core::display_minor_units(cents)
                )
            };
            println!(
                "{} | Forecast cost {} | Actual cost {}",
                plan.name,
                money(session.schedule().project_cost()),
                money(session.schedule().project_actual_cost())
            );
            for (&id, resource) in &plan.resources.pool {
                println!("#{id} {} | {}", resource.name, resource.kind);
                if let Some(assignments) = schedule.assignments.get(&id) {
                    for row in assignments {
                        println!(
                            "  Task #{} | {} → {} | {} actual + {} remaining | {} overtime | {} forecast · {} actual",
                            row.task,
                            row.start.datetime(),
                            row.finish.datetime(),
                            row.actual_work,
                            row.remaining_work,
                            row.overtime_work,
                            money(row.cost),
                            money(row.actual_cost)
                        );
                    }
                }
                if let Some(overallocations) = schedule.overallocations.get(&id) {
                    for interval in overallocations {
                        println!(
                            "  Overallocated {} → {} at {:.2}%",
                            interval.start.datetime(),
                            interval.finish.datetime(),
                            interval.peak_units as f64 / 100.0
                        );
                    }
                }
            }
        }
        (Some("export"), [source, destination, flags @ ..]) => {
            let mut options = mspdi::ExportOptions::default();
            for flag in flags {
                match flag.to_str() {
                    Some("--procurement-as-tasks") => options.procurement_as_tasks = true,
                    Some("--no-procurement-as-tasks") => options.procurement_as_tasks = false,
                    _ => bail!("Unknown XML export option {}", flag.display()),
                }
            }
            check_export(source, destination)?;
            mspdi::check_destination(destination)?;
            let session = load(source)?;
            let xml = report_omissions(mspdi::review_export_with_options(session.plan(), options)?);
            mspdi::write_reviewed_export(destination, &xml, Some(source))?;
        }
        (Some("import"), [source, destination]) => {
            check_export(source, destination)?;
            let session = report_omissions(mspdi::review_session_file(source)?);
            NativeSnapshot::from_session(&session)?.save(destination, None)?;
        }
        (Some("usage-xlsx"), [source, destination]) => {
            check_export(source, destination)?;
            let session = load(source)?;
            jacaplan_formats::usage_workbook::save(
                destination,
                session.plan(),
                session.schedule(),
            )?;
        }
        (Some("duration"), [source, id, work]) => {
            let (mut session, revision) = open_native_session_snapshot(source)?;
            let id = TaskId(
                id.to_str()
                    .context("Invalid task ID")?
                    .parse()
                    .context("Invalid task ID")?,
            );
            let index = session.plan().index(id).context("Task ID does not exist")?;
            if session.plan().is_summary(index) {
                bail!("Summary durations are calculated from their children");
            }
            let task = &session.plan().tasks[index];
            session.execute(Command::EditLinked {
                id,
                name: task.name.clone(),
                predecessors: session.plan().dependencies(task).collect(),
                duration: Some(jacaplan_core::TaskDuration::parse_with_units(
                    work.to_str().context("Invalid duration")?,
                    session.plan().work_time_units,
                )?),
                dates: None,
            })?;
            NativeSnapshot::from_session(&session)?.save(source, Some(&revision))?;
        }
        _ => bail!("{USAGE}{EXTERNAL_USAGE}"),
    }
    Ok(())
}

fn schedule_risk(source: &Path, options: &[&Path]) -> Result<()> {
    use jacaplan_core::schedule_risk::{self, Edit, Options, SavedRun};

    let mut settings = Options::default();
    let mut json = false;
    let mut save = false;
    let mut options = options.iter().copied();
    while let Some(option) = options.next() {
        match option.to_str() {
            Some("--iterations") => {
                settings.iterations = options
                    .next()
                    .and_then(Path::to_str)
                    .context("Specify an iteration count.")?
                    .parse()?;
            }
            Some("--seed") => {
                settings.seed = options
                    .next()
                    .and_then(Path::to_str)
                    .context("Specify a numeric seed.")?
                    .parse()?;
            }
            Some("--json") => json = true,
            Some("--save") => save = true,
            _ => bail!("Use --iterations, --seed, --json or --save with risk."),
        }
    }
    let (mut session, revision) = open_native_session_snapshot(source)?;
    let simulation = schedule_risk::simulate(session.plan(), settings, |_| true)?;
    if json {
        println!("{}", serde_json::to_string_pretty(&simulation)?);
    } else {
        let finish = &simulation.finish;
        println!(
            "P50 {}  P80 {}  P90 {}",
            finish.percentiles.p50, finish.percentiles.p80, finish.percentiles.p90
        );
        println!(
            "Deterministic finish {}. {} of {} completed, {} with scheduling conflicts. Seed {}.",
            finish.deterministic,
            finish.completed,
            settings.iterations,
            simulation.constraint_conflicts,
            settings.seed
        );
    }
    if save {
        session.execute(Command::ScheduleRisk(Edit::Save(Box::new(SavedRun {
            recorded: chrono::Utc::now(),
            simulation,
        }))))?;
        NativeSnapshot::from_session(&session)?.save(source, Some(&revision))?;
    }
    Ok(())
}

fn report_omissions<T>(review: mspdi::Review<T>) -> T {
    for omission in &review.omissions {
        eprintln!("Omitted during Project exchange: {omission}");
    }
    review.value
}

fn load(path: &Path) -> Result<Session> {
    if path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("xml"))
    {
        Ok(report_omissions(mspdi::review_session_file(path)?))
    } else {
        open_native_session(path)
    }
}

fn inspect_master(path: &Path) -> Result<()> {
    use jacaplan_core::master::ExternalLinkStatus;
    use jacaplan_formats::master;
    let (file, _) = master::open(path)?;
    let view = master::MasterView::refresh(path, &file);
    println!("{}", file.name);
    for problem in &view.problems {
        eprintln!("{problem}");
    }
    if let Some(schedule) = &view.schedule {
        for entry in &view.entries {
            let id = &entry.project;
            let name = if let Some(project) = schedule.projects.get(id) {
                &project.plan().name
            } else if let Some(nested) = view.masters.get(id) {
                &nested.name
            } else {
                continue;
            };
            let span = schedule.span(id);
            let indent = "  ".repeat(id.ids().len() - 1);
            println!(
                "{indent}#{id} {name} | {} → {}",
                span.start.map_or_else(|| "—".into(), |at| at.to_string()),
                span.finish.map_or_else(|| "—".into(), |at| at.to_string()),
            );
        }
        for (link, status) in &schedule.links {
            let result = match status {
                ExternalLinkStatus::Inactive => "inactive".to_owned(),
                ExternalLinkStatus::Unscheduled => "unscheduled".to_owned(),
                ExternalLinkStatus::Satisfied { scheduled, .. } => format!("scheduled {scheduled}"),
                ExternalLinkStatus::Conflict {
                    required,
                    scheduled,
                } => format!("requires {required} · scheduled {scheduled}"),
            };
            println!(
                "{} → {} ({}) | {result}",
                link.predecessor, link.successor, link.link.kind
            );
        }
        for resource in &schedule.shared_resources {
            println!(
                "{} / {} | {} bookings | {} allocation conflicts",
                view.pools[&resource.pool].plan.name,
                resource.name,
                resource.bookings.len(),
                resource.overallocations.len()
            );
        }
    }
    if !view.is_complete() {
        bail!("The master schedule has unresolved items.");
    }
    Ok(())
}
