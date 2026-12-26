//! Single-file, read-only interactive HTML view of a schedule.
//!
//! The page embeds the plan as JSON and renders it with inline script. It loads nothing over the
//! network, and its content security policy blocks any attempt to.

use anyhow::Result;
use chrono::{Datelike, Days, NaiveDateTime};
use jacaplan_core::{Plan, Schedule, TaskMode};
use serde_json::{Value, json};
use std::path::Path;

const TEMPLATE: &str = include_str!("html/viewer.html");
const SCRIPT: &str = include_str!("html/viewer.js");
const SCRIPT_SLOT: &str = "/*VIEWER_SCRIPT*/";
const DATA_SLOT: &str = "\"__JACAPLAN_DATA__\"";
const TITLE_SLOT: &str = "__JACAPLAN_TITLE__";

pub fn save_html(
    path: &Path,
    plan: &Plan,
    schedule: &Schedule,
    exported: NaiveDateTime,
) -> Result<()> {
    super::write_file(path, html(plan, schedule, exported).as_bytes())
}

pub fn html(plan: &Plan, schedule: &Schedule, exported: NaiveDateTime) -> String {
    let data = script_safe(&data(plan, schedule, exported).to_string());
    TEMPLATE
        .replacen(SCRIPT_SLOT, SCRIPT, 1)
        .replacen(TITLE_SLOT, &escape_html(&plan.name), 1)
        .replacen(DATA_SLOT, &data, 1)
}

fn data(plan: &Plan, schedule: &Schedule, exported: NaiveDateTime) -> Value {
    let stamp = |point: NaiveDateTime| point.format("%Y-%m-%dT%H:%M").to_string();
    let tasks: Vec<Value> = plan
        .tasks
        .iter()
        .zip(&schedule.rows)
        .zip(plan.outline_numbers())
        .zip(plan.outline_parents())
        .enumerate()
        .map(|(index, (((task, timing), outline), parent))| {
            let summary = plan.is_summary(index);
            let kind = if summary {
                "summary"
            } else if timing.milestone {
                "milestone"
            } else {
                "task"
            };
            let resources: Vec<&str> = plan
                .resources
                .tasks
                .get(&task.id)
                .into_iter()
                .flat_map(|settings| settings.assignments.keys())
                .map(|id| plan.resources.pool[id].name.as_str())
                .collect();
            let slack = timing.slack_duration().map(|value| {
                format!("{}{}", if timing.negative_slack { "-" } else { "" }, value.display_with_units(plan.work_time_units))
            });
            json!({
                "id": task.id.0,
                "outline": outline,
                "name": task.name,
                "depth": task.depth,
                "parent": parent,
                "kind": kind,
                "active": timing.active,
                "mode": match timing.mode {
                    TaskMode::Automatic => "Auto",
                    TaskMode::Manual => "Manual",
                    TaskMode::Placeholder => "Placeholder",
                },
                "start": timing.scheduled.then(|| stamp(timing.start.datetime())),
                "finish": timing.scheduled.then(|| stamp(timing.finish.datetime())),
                "duration": timing.duration_input().display_with_units(plan.work_time_units).to_string(),
                "percent": timing.percent_complete,
                "critical": timing.scheduled && timing.critical(),
                "slack": slack,
                "predecessors": plan.dependencies(task).map(|dependency| json!({
                    "id": dependency.predecessor.0,
                    "fromFinish": dependency.link.kind.from_finish(),
                    "toFinish": dependency.link.kind.to_finish(),
                })).collect::<Vec<_>>(),
                "links": plan.dependencies(task).map(|link| link.display_with_units(plan.work_time_units).to_string()).collect::<Vec<_>>().join(", "),
                "resources": resources.join(", "),
                "deadline": timing.deadline.map(stamp),
            })
        })
        .collect();
    // Match the viewer's two leading and five trailing days. Only store
    // exceptions to the recurring week, including openings on days off.
    let mut week = plan.calendar.working_week;
    if let Some(named) = plan
        .resources
        .project_calendar
        .as_ref()
        .and_then(|key| plan.resources.calendars.get(key))
    {
        for (working, shifts) in week.iter_mut().zip(&named.week) {
            if let Some(shifts) = shifts {
                *working = !shifts.is_empty();
            }
        }
    }
    let mut holidays = Vec::new();
    let mut openings = Vec::new();
    let scheduled = || schedule.rows.iter().filter(|row| row.scheduled);
    let start = scheduled()
        .map(|row| row.start.date)
        .min()
        .unwrap_or(exported.date());
    let finish = scheduled()
        .map(|row| row.finish.date)
        .max()
        .unwrap_or(exported.date());
    let first = start.checked_sub_days(Days::new(2)).unwrap_or(start);
    let last = finish.checked_add_days(Days::new(4)).unwrap_or(finish);
    for date in first.iter_days().take_while(|date| *date <= last) {
        let working = plan.project_is_working(date);
        let usual = week[date.weekday().num_days_from_monday() as usize];
        if working && !usual {
            openings.push(date);
        } else if !working && (usual || plan.calendar.holidays.contains_key(&date)) {
            holidays.push(date);
        }
    }
    json!({
        "name": plan.name,
        "exported": stamp(exported),
        "start": schedule.start.map(|point| stamp(point.datetime())),
        "finish": schedule.finish.map(|point| stamp(point.datetime())),
        "workingWeek": week,
        "holidays": holidays,
        "openings": openings,
        "tasks": tasks,
    })
}

/// JSON inside `<script>` must not contain `</script>` or `<!--`; escaping every `<` covers both.
fn script_safe(json: &str) -> String {
    json.replace('<', "\\u003c")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use jacaplan_core::Session;

    fn exported() -> NaiveDateTime {
        "2026-12-08T09:30:00".parse().unwrap()
    }

    fn sample() -> Session {
        let bytes = include_bytes!("../../../examples/parallel-tracks.jplan");
        Session::new(crate::parse_native(bytes).unwrap()).unwrap()
    }

    fn embedded(page: &str) -> Value {
        let start = page.find("id=\"plan-data\">").unwrap() + "id=\"plan-data\">".len();
        let end = start + page[start..].find("</script>").unwrap();
        serde_json::from_str(&page[start..end]).unwrap()
    }

    #[test]
    fn page_embeds_schedule_and_is_marked_read_only() {
        let session = sample();
        let page = html(session.plan(), session.schedule(), exported());
        assert!(page.contains("Read-only"));
        assert!(page.contains("default-src 'none'"), "no network access");
        let data = embedded(&page);
        assert_eq!(data["name"], "Field Kit Launch");
        assert_eq!(data["exported"], "2026-12-08T09:30");
        let tasks = data["tasks"].as_array().unwrap();
        assert_eq!(tasks.len(), session.plan().tasks.len());
        assert_eq!(tasks[0].get("parent"), Some(&Value::Null));
        assert_eq!(tasks[1]["parent"], json!(0));
        assert_eq!(tasks[0]["kind"], "summary");
        assert_eq!(
            tasks[2]["predecessors"],
            json!([{ "id": 2, "fromFinish": true, "toFinish": false }])
        );
        assert_eq!(tasks[1]["start"], "2026-01-09T08:00");
        assert!(tasks.iter().any(|task| task["kind"] == "milestone"));
    }

    #[test]
    fn export_uses_project_units_milestones_and_effective_calendar() {
        use jacaplan_core::{CalendarException, Shift, TaskId, WorkingCalendar};
        let mut plan = sample().plan().clone();
        plan.work_time_units.minutes_per_day = 450;
        plan.task_rules.entry(TaskId(2)).or_default().milestone = true;
        let mut calendar = WorkingCalendar::default();
        calendar.week[4] = Some(vec![]);
        for day in ["2026-01-10", "2026-01-12"] {
            let date = day.parse().unwrap();
            calendar.exceptions.push(CalendarException {
                name: "Open".into(),
                from: date,
                through: date,
                repeat: None,
                shifts: vec![Shift {
                    start: 480,
                    finish: 960,
                }],
            });
        }
        plan.resources.calendars.insert("Site".into(), calendar);
        plan.resources.project_calendar = Some("Site".into());
        let schedule = Schedule::calculate(&plan).unwrap();
        let data = embedded(&html(&plan, &schedule, exported()));
        assert_eq!(data["tasks"][1]["duration"], "1d 30m");
        assert_eq!(data["tasks"][1]["kind"], "milestone");
        assert_ne!(data["tasks"][1]["start"], data["tasks"][1]["finish"]);
        assert_eq!(data["workingWeek"][4], false);
        assert_eq!(data["workingWeek"][1], true);
        assert_eq!(data["openings"], json!(["2026-01-10"]));
        assert!(
            !data["holidays"]
                .as_array()
                .unwrap()
                .contains(&json!("2026-01-12"))
        );
    }

    #[test]
    fn exported_parents_follow_nested_rows_siblings_and_separate_roots() {
        let mut plan = sample().plan().clone();
        plan.tasks.truncate(7);
        for (task, depth) in plan.tasks.iter_mut().zip([0, 1, 2, 1, 0, 0, 1]) {
            task.depth = depth;
            task.predecessors.clear();
        }
        plan.task_rules.clear();
        let schedule = Schedule::calculate(&plan).unwrap();
        let data = data(&plan, &schedule, exported());
        let parents: Vec<_> = data["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|task| task.get("parent").unwrap())
            .collect();
        assert_eq!(json!(parents), json!([null, 0, 1, 0, null, null, 5]));
    }

    #[test]
    fn hostile_names_cannot_break_out_of_the_page() {
        let mut session = sample();
        let mut plan = session.plan().clone();
        plan.name = "</script><script>alert(1)</script>".into();
        plan.tasks[1].name = "<!-- </script> <img src=x onerror=alert(1)>".into();
        session = Session::new(plan).unwrap();
        let page = html(session.plan(), session.schedule(), exported());
        assert_eq!(
            page.matches("</script>").count(),
            TEMPLATE.matches("</script>").count()
        );
        assert!(!page.contains("<img src=x"));
        let data = embedded(&page);
        assert_eq!(
            data["tasks"][1]["name"],
            "<!-- </script> <img src=x onerror=alert(1)>"
        );
        assert!(page.contains("<title>&lt;/script&gt;&lt;script&gt;alert(1)&lt;/script&gt;"));
    }
}
