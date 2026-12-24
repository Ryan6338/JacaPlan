//! Reusable native project copies and cross-plan schedule settings.

use anyhow::{Context, Result, ensure};
use chrono::{NaiveDate, NaiveDateTime, TimeDelta};
use jacaplan_core::{
    Command, CustomFieldId, Plan, RecurrenceEnd, Schedule, SheetField, TaskSplit, TaskType,
};
use std::{collections::BTreeMap, path::Path};

pub const EXTENSION: &str = "jtemplate";

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub actuals: bool,
    pub baselines: bool,
    pub rates: bool,
    pub assignments: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            actuals: false,
            baselines: false,
            rates: false,
            assignments: true,
        }
    }
}

pub fn open(path: &Path) -> Result<Plan> {
    super::parse_native(&super::read_file(path)?).context("Reading a project template")
}

pub fn save(path: &Path, plan: &Plan) -> Result<()> {
    ensure!(
        path.extension()
            .is_some_and(|value| value.eq_ignore_ascii_case(EXTENSION)),
        "Use the .{EXTENSION} extension for a project template"
    );
    super::write_file(path, &super::encode_native(plan)?)
}

pub fn make_plan(source: &Plan, name: &str, start: NaiveDate, options: Options) -> Result<Plan> {
    ensure!(!name.trim().is_empty(), "Enter a new project name");
    ensure!(
        !options.actuals || options.assignments && options.rates,
        "Keep assignments and rates to retain posted actuals and their costs"
    );
    let mut plan = source.clone();
    let original_start = if source.finish_anchor.is_some() {
        Schedule::calculate(source)?
            .start
            .map_or(source.start, |point| point.date)
    } else {
        source.start
    };
    let delta = start - original_start;
    let date = |date: NaiveDate| {
        date.checked_add_signed(delta)
            .context("A template date falls outside the calendar range")
    };
    let time = |time: NaiveDateTime| {
        time.checked_add_signed(delta)
            .context("A template time falls outside the calendar range")
    };
    plan.name = name.trim().to_owned();
    plan.external_links = Default::default();
    plan.start = start;
    plan.finish_anchor = source.finish_anchor.map(time).transpose()?;
    plan.scenarios.clear();
    if !options.baselines {
        plan.baseline = None;
        plan.numbered_baselines.clear();
        plan.interim_plans.clear();
    }
    if !options.actuals {
        plan.resources.status_date = None;
        plan.resources.reschedule_remaining = false;
        plan.resources.reschedule_after_status_date = false;
    }
    plan.resources.leveled = false;
    for rules in plan.task_rules.values_mut() {
        if let Some(rule) = &mut rules.constraint {
            rule.at = time(rule.at)?;
        }
        rules.deadline = rules.deadline.map(time).transpose()?;
        rules.leveling_delay_minutes = 0;
        if let Some(manual) = &mut rules.manual {
            for finish in [false, true] {
                if let Some(value) = manual.date(finish) {
                    manual.set_date(finish, Some(time(value)?));
                }
            }
        }
        if !options.actuals {
            rules.physical_percent_complete = None;
            rules.remaining_not_before = None;
        }
    }
    for resource in plan.resources.pool.values_mut() {
        if !options.rates {
            resource.standard_rate = 0;
            resource.cost_per_use = 0;
            resource.planning.overtime_rate = 0;
            resource.planning.standard_rate_detail = Default::default();
            resource.planning.overtime_rate_detail = Default::default();
            resource.planning.rates.clear();
        }
    }
    for task in plan.resources.tasks.values_mut() {
        let planning = &mut task.planning;
        planning.manual_start = planning.manual_start.map(time).transpose()?;
        planning.manual_finish = planning.manual_finish.map(time).transpose()?;
        shift_splits(&mut planning.splits, delta)?;
        planning.leveling_splits.clear();
        if !options.actuals {
            planning.actual_start = None;
            planning.actual_finish = None;
            planning.remaining_duration = None;
            planning.percent_complete = None;
        }
        if !options.assignments {
            task.assignments.clear();
            task.work = None;
            task.task_type = TaskType::FixedUnits;
            task.effort_driven = false;
            planning.assignments.clear();
            planning.facility_reservations.clear();
        } else {
            for assignment in planning.assignments.values_mut() {
                assignment.leveling_delay_minutes = 0;
                assignment.leveling_splits.clear();
                shift_splits(&mut assignment.splits, delta)?;
                if !options.actuals {
                    assignment.confirmed_zero_work = false;
                    assignment.actual.clear();
                    assignment.actual_hours.clear();
                    assignment.actual_costs = None;
                    assignment.completed_actual_cost = None;
                    assignment.actual_start = None;
                    assignment.actual_stop = None;
                    assignment.actual_finish = None;
                    assignment.resume = None;
                    assignment.remaining = None;
                    assignment.overtime = Default::default();
                }
            }
        }
    }
    for series in plan.recurring_tasks.values_mut() {
        series.recurrence.start = date(series.recurrence.start)?;
        if let RecurrenceEnd::Date { through } = &mut series.recurrence.end {
            *through = date(*through)?;
        }
        series.occurrences = series
            .occurrences
            .iter()
            .map(|(&day, &task)| Ok((date(day)?, task)))
            .collect::<Result<_>>()?;
        series.skipped = series
            .skipped
            .iter()
            .map(|&day| date(day))
            .collect::<Result<_>>()?;
        if !options.assignments {
            series.assignments.clear();
        }
    }
    Schedule::calculate(&plan).context("Recalculating the template copy")?;
    Ok(plan)
}

fn shift_splits(splits: &mut [TaskSplit], delta: TimeDelta) -> Result<()> {
    for split in splits {
        split.pause = split
            .pause
            .checked_add_signed(delta)
            .context("A split start falls outside the calendar range")?;
        split.resume = split
            .resume
            .checked_add_signed(delta)
            .context("A split end falls outside the calendar range")?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Conflict {
    #[default]
    Skip,
    Rename,
    Replace,
}

impl Conflict {
    pub const ALL: [Self; 3] = [Self::Skip, Self::Rename, Self::Replace];

    pub fn label(self) -> &'static str {
        match self {
            Self::Skip => "Skip",
            Self::Rename => "Rename the incoming item",
            Self::Replace => "Replace",
        }
    }
}

#[derive(Clone, Default, Eq, PartialEq)]
pub struct Selection {
    pub calendar: Option<String>,
    pub view: Option<String>,
    pub columns: Option<String>,
    pub field: Option<CustomFieldId>,
    pub conflict: Conflict,
}

pub fn organize(
    source: &Plan,
    destination: &Plan,
    selection: &Selection,
) -> Result<(Command, Vec<String>)> {
    let mut edits = Vec::new();
    let mut messages = Vec::new();
    let mut target = destination.clone();
    let mut fields = BTreeMap::new();
    if let Some(name) = &selection.calendar {
        let calendar = source
            .resources
            .calendars
            .get(name)
            .context("Source calendar is unavailable")?;
        if let Some(name) = destination_name(name, selection.conflict, |name| {
            target.resources.calendars.contains_key(name)
        }) {
            let mut calendars = target.resources.calendars.clone();
            calendars.insert(name.clone(), calendar.clone());
            edits.push(Command::SetCalendars {
                calendars,
                active: target.resources.project_calendar.clone(),
            });
            messages.push(format!("Calendar · {name}"));
        }
    }
    let view = selection
        .view
        .as_ref()
        .filter(|name| {
            selection.conflict != Conflict::Skip || !destination.gantt_views.contains_key(*name)
        })
        .and_then(|name| source.gantt_views.get(name))
        .cloned();
    let columns = selection
        .columns
        .as_ref()
        .filter(|name| {
            selection.conflict != Conflict::Skip
                || destination
                    .gantt_column_presets
                    .as_ref()
                    .is_none_or(|layouts| !layouts.contains_key(*name))
        })
        .and_then(|name| source.gantt_column_presets.as_ref()?.get(name))
        .cloned();
    let referenced = view
        .iter()
        .flat_map(|view| view.custom_columns.iter().map(|column| column.field))
        .chain(
            columns
                .iter()
                .flat_map(|columns| columns.custom_columns.iter().map(|column| column.field)),
        )
        .chain(view.iter().flat_map(|view| {
            view.sheet
                .conditions
                .iter()
                .map(|condition| condition.field)
                .chain(view.sheet.sort.iter().map(|sort| sort.field))
                .chain(view.sheet.group)
                .chain(view.sheet.then_group)
                .filter_map(|field| {
                    if let SheetField::Custom(id) = field {
                        Some(id)
                    } else {
                        None
                    }
                })
        }))
        .chain(selection.field)
        .collect::<std::collections::BTreeSet<_>>();
    for id in referenced {
        let input = source
            .custom_fields
            .get(&id)
            .context("A view references a missing custom field")?;
        let spec = id.spec().context("Invalid source field")?;
        let existing = target
            .custom_fields_for(spec.scope)
            .find(|(_, value)| {
                value
                    .definition
                    .name
                    .eq_ignore_ascii_case(&input.definition.name)
            })
            .map(|(id, _)| id);
        if let Some(existing) = existing
            && selection.conflict == Conflict::Skip
        {
            ensure!(
                existing.spec().is_some_and(|slot| slot.kind == spec.kind),
                "An existing custom field has the same name and a different type"
            );
            fields.insert(id, existing);
            continue;
        }
        let mut definition = input.definition.clone();
        let new_id = match (existing, selection.conflict) {
            (Some(existing), Conflict::Replace) => {
                ensure!(
                    existing.spec().is_some_and(|slot| slot.kind == spec.kind),
                    "Cannot replace a custom field with a different field type"
                );
                existing
            }
            _ => {
                if existing.is_some() {
                    definition.name =
                        destination_name(&definition.name, Conflict::Rename, |name| {
                            target
                                .custom_fields_for(spec.scope)
                                .any(|(_, field)| field.definition.name.eq_ignore_ascii_case(name))
                        })
                        .unwrap();
                }
                target
                    .available_custom_field(spec.scope, spec.kind)
                    .context("No destination slot is available for a custom field")?
            }
        };
        target.custom_fields.entry(new_id).or_default().definition = definition.clone();
        edits.push(Command::SaveCustomField {
            field: new_id,
            definition: Some(definition.clone()),
        });
        messages.push(format!("Custom field · {}", definition.name));
        fields.insert(id, new_id);
    }
    if let Some((name, mut view)) = selection.view.as_ref().zip(view)
        && let Some(name) = destination_name(name, selection.conflict, |name| {
            target.gantt_views.contains_key(name)
        })
    {
        for column in &mut view.custom_columns {
            column.field = fields[&column.field];
        }
        let remap = |field: &mut SheetField| {
            if let SheetField::Custom(id) = field {
                *id = fields[id];
            }
        };
        for condition in &mut view.sheet.conditions {
            remap(&mut condition.field);
        }
        for sort in &mut view.sheet.sort {
            remap(&mut sort.field);
        }
        if let Some(group) = &mut view.sheet.group {
            remap(group);
        }
        if let Some(group) = &mut view.sheet.then_group {
            remap(group);
        }
        edits.push(Command::SaveGanttView {
            name: name.clone(),
            view: Some(view),
        });
        messages.push(format!("Gantt view · {name}"));
    }
    if let Some((name, mut columns)) = selection.columns.as_ref().zip(columns) {
        let mut layouts = target.gantt_column_presets.take().unwrap_or_default();
        if let Some(name) =
            destination_name(name, selection.conflict, |name| layouts.contains_key(name))
        {
            for column in &mut columns.custom_columns {
                column.field = fields[&column.field];
            }
            layouts.insert(name.clone(), columns);
            edits.push(Command::SetGanttColumnPresets(layouts));
            messages.push(format!("Table layout · {name}"));
        }
    }
    Ok((Command::Batch(edits), messages))
}

fn destination_name(
    name: &str,
    conflict: Conflict,
    exists: impl Fn(&str) -> bool,
) -> Option<String> {
    if !exists(name) || conflict == Conflict::Replace {
        return Some(name.to_owned());
    }
    if conflict == Conflict::Skip {
        return None;
    }
    (2..)
        .map(|number| format!("{name} ({number})"))
        .find(|candidate| !exists(candidate))
}

#[cfg(test)]
mod tests {
    use super::*;
    use jacaplan_core::{
        AssignmentAmount, CustomValue, FieldDefinition, FieldKind, FieldScope, GanttColumns,
        GanttView, Resource, ResourceId, ResourceKind, Session, TaskId, TaskProgressEdit,
        TaskResources, WorkingCalendar,
    };

    fn date(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 1, day).unwrap()
    }

    #[test]
    fn a_template_produces_independent_copies_without_hidden_progress() {
        let mut session = Session::new(Plan::new("Original project", date(5))).unwrap();
        session
            .execute(Command::Add {
                after: None,
                name: "Prepare".into(),
                duration: "2d".parse().unwrap(),
                predecessors: vec![],
            })
            .unwrap();
        let mut resource = Resource::new(ResourceId(0), "Engineer", ResourceKind::Work);
        resource.standard_rate = 12500;
        session.execute(Command::SaveResource(resource)).unwrap();
        let mut settings = TaskResources::default();
        settings
            .assignments
            .insert(ResourceId(1), AssignmentAmount::WorkUnits(10_000));
        session
            .execute(Command::SetTaskResources {
                id: TaskId(1),
                settings,
            })
            .unwrap();
        session.execute(Command::CaptureBaseline(date(5))).unwrap();
        session
            .execute(Command::SetTaskProgress {
                id: TaskId(1),
                edit: TaskProgressEdit::Percent(Some(50)),
            })
            .unwrap();
        let original = session.plan().clone();
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("standard.jtemplate");
        let template = make_plan(&original, "Standard", date(5), Options::default()).unwrap();
        save(&path, &template).unwrap();
        let source = open(&path).unwrap();
        assert!(source.baseline_at(0).is_none());
        assert_eq!(source.resources.pool[&ResourceId(1)].standard_rate, 0);
        assert_eq!(
            Schedule::calculate(&source).unwrap().rows[0].percent_complete,
            0
        );
        let options = Options {
            assignments: false,
            ..Options::default()
        };
        let mut a = make_plan(&source, "First", date(12), options).unwrap();
        let b = make_plan(&source, "Second", date(19), options).unwrap();
        assert!(a.assignment_settings(TaskId(1)).assignments.is_empty());
        assert_eq!(
            Schedule::calculate(&a).unwrap().rows[0].start.date,
            date(12)
        );
        assert_eq!(
            Schedule::calculate(&b).unwrap().rows[0].start.date,
            date(19)
        );
        a.tasks[0].name = "Changed first copy".into();
        let saved = folder.path().join("first.jplan");
        super::super::save_native(&saved, &a).unwrap();
        assert_eq!(super::super::open_native(&saved).unwrap(), a);
        assert_eq!(open(&path).unwrap(), source);
        assert_eq!(b.tasks[0].name, "Prepare");
        assert_eq!(session.plan(), &original);
        let all = Options {
            actuals: true,
            baselines: true,
            rates: true,
            assignments: true,
        };
        let retained = make_plan(&original, "Retained", date(5), all).unwrap();
        assert_eq!(retained.baseline_at(0), original.baseline_at(0));
        assert_eq!(retained.resources, original.resources);
    }

    #[test]
    fn organizer_renames_conflicts_and_rebinds_the_copied_view() {
        let id = CustomFieldId::slot(FieldScope::Task, FieldKind::Text, 1).unwrap();
        let definition = FieldDefinition {
            name: "Region".into(),
            lookup: vec![],
            restricted: false,
            default: None,
            rollup: Default::default(),
            indicators: None,
            formula: None,
        };
        let mut source = Plan::new("Source", date(5));
        source.custom_fields.entry(id).or_default().definition = definition.clone();
        source
            .custom_fields
            .get_mut(&id)
            .unwrap()
            .values
            .insert(0, CustomValue::Text("Source".into()));
        source
            .resources
            .calendars
            .insert("Shift".into(), WorkingCalendar::default());
        let mut view = GanttView::default();
        view.custom_columns
            .push(jacaplan_core::CustomColumn::new(id));
        source.gantt_views.insert("Review".into(), view.clone());
        source.gantt_column_presets = Some(BTreeMap::from([(
            "Delivery".into(),
            GanttColumns::from(&view),
        )]));
        let mut destination = source.clone();
        destination.name = "Destination".into();
        let mut session = Session::new(destination.clone()).unwrap();
        let selection = Selection {
            calendar: Some("Shift".into()),
            view: Some("Review".into()),
            columns: Some("Delivery".into()),
            field: Some(id),
            conflict: Conflict::Rename,
        };
        let (command, messages) = organize(&source, session.plan(), &selection).unwrap();
        assert_eq!(messages.len(), 4);
        assert_eq!(session.plan(), &destination);
        session.execute(command).unwrap();
        let merged = session.plan();
        assert!(merged.resources.calendars.contains_key("Shift (2)"));
        let mapped = merged.gantt_views["Review (2)"].custom_columns[0].field;
        assert_ne!(mapped, id);
        assert_eq!(merged.custom_fields[&mapped].definition.name, "Region (2)");
        assert!(merged.custom_fields[&mapped].values.is_empty());
        assert_eq!(
            merged.gantt_column_presets.as_ref().unwrap()["Delivery (2)"].custom_columns[0].field,
            mapped
        );
        session.execute(Command::Undo).unwrap();
        assert_eq!(session.plan(), &destination);
    }
}
