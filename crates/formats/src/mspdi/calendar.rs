use super::{
    Element, calendar_rules as rules, child, children, element, flag, is_project_date, name, value,
    work_hours, xml_text,
};
use anyhow::{Context, Result, ensure};
use chrono::{Datelike, Days, NaiveDate, NaiveTime, Timelike, Weekday};
use jacaplan_core::{
    Calendar, CalendarException, MonthItem, Plan, Repeat, RepeatUnit, Resource, ResourceId,
    ResourceKind, Shift, WORK_PERIODS, WorkingCalendar,
};
use std::collections::{BTreeMap, BTreeSet};

const DEFAULT_NAME: &str = "JacaPlan calendar";
const PROJECT_UID: u32 = 1;

fn read_conversion(
    root: Element<'_, '_>,
    field: &'static str,
    default: u32,
    maximum: u32,
    issues: &mut BTreeSet<String>,
) -> u32 {
    let Some(input) = value(root, field) else {
        return default;
    };
    match input.parse::<u32>() {
        Ok(number) if (1..=maximum).contains(&number) => number,
        _ => {
            issues.insert(format!(
                "Invalid {field}={input}. Enter a value from 1 through {maximum}"
            ));
            default
        }
    }
}

struct Entry {
    name: String,
    parent: Option<u32>,
    base: bool,
    profile: WorkingCalendar,
}

#[derive(Default)]
pub(super) struct Imported {
    entries: BTreeMap<u32, Entry>,
    project: Option<u32>,
    named: BTreeMap<u32, String>,
}

fn uid(node: Element<'_, '_>, field: &'static str) -> Result<Option<u32>> {
    value(node, field)
        .filter(|&value| value != "-1")
        .map(str::parse::<u32>)
        .transpose()
        .with_context(|| format!("Invalid calendar reference {field}"))
}

impl Imported {
    pub fn read(
        root: Element<'_, '_>,
        plan: &mut Plan,
        issues: &mut BTreeSet<String>,
    ) -> Result<Self> {
        let mut catalog = Self::default();
        let week_start: u8 = value(root, "WeekStartDay")
            .unwrap_or("0")
            .parse()
            .context("Invalid WeekStartDay")?;
        ensure!(week_start < 7, "Invalid WeekStartDay");
        if value(root, "WeekStartDay").is_some() {
            plan.report_week_start = [
                chrono::Weekday::Sun,
                chrono::Weekday::Mon,
                chrono::Weekday::Tue,
                chrono::Weekday::Wed,
                chrono::Weekday::Thu,
                chrono::Weekday::Fri,
                chrono::Weekday::Sat,
            ][usize::from(week_start)];
        }
        for node in child(root, "Calendars")
            .into_iter()
            .flat_map(|calendars| children(calendars, "Calendar"))
        {
            let id = uid(node, "UID")?.context("Calendar is missing a UID")?;
            let title = name(node, "Name").map_or_else(|| format!("Calendar {id}"), str::to_owned);
            let parent = uid(node, "BaseCalendarUID")?;
            let base = value(node, "IsBaseCalendar")
                .map_or(parent.is_none(), |_| flag(node, "IsBaseCalendar"));
            let parent = parent.filter(|&parent| !(base && parent == 0));
            let profile =
                read_profile(node, week_start).with_context(|| format!("Calendar {title}"))?;
            ensure!(
                catalog
                    .entries
                    .insert(
                        id,
                        Entry {
                            name: title,
                            parent,
                            base,
                            profile
                        }
                    )
                    .is_none(),
                "Duplicate calendar UID {id}"
            );
        }
        let requested = uid(root, "CalendarUID")?;
        let project = requested.or_else(|| {
            let mut bases = catalog.entries.iter().filter(|(_, entry)| entry.base);
            let (&first_id, _) = bases.next()?;
            if bases.next().is_none() {
                Some(first_id)
            } else {
                let mut standard = catalog
                    .entries
                    .iter()
                    .filter(|(_, entry)| entry.base && entry.name.eq_ignore_ascii_case("Standard"));
                let (&id, _) = standard.next()?;
                standard.next().is_none().then_some(id)
            }
        });
        catalog.project = project;
        ensure!(
            project.is_some() || catalog.entries.is_empty(),
            "The project base calendar is ambiguous or missing"
        );
        for (&id, entry) in &catalog.entries {
            if let Some(parent) = entry.parent {
                ensure!(
                    !entry.base
                        && id != parent
                        && catalog
                            .entries
                            .get(&parent)
                            .is_some_and(|parent| parent.base),
                    "Calendar {} must inherit from an existing base calendar",
                    entry.name
                );
            }
        }
        let project_entry = project.map(|id| catalog.entry(id)).transpose()?;
        ensure!(
            project_entry.is_none_or(|entry| entry.base),
            "The project CalendarUID must reference a base calendar"
        );
        let task_calendars: BTreeSet<_> = child(root, "Tasks")
            .into_iter()
            .flat_map(|tasks| children(tasks, "Task"))
            .map(|task| uid(task, "CalendarUID"))
            .collect::<Result<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect();
        let project_basic = project_entry.and_then(|entry| basic(&entry.profile));
        let app_default = project_entry.is_some_and(|entry| entry.name == DEFAULT_NAME);
        let simple_project = project.is_some_and(|id| !task_calendars.contains(&id))
            && project_entry.is_some_and(|entry| {
                app_default
                    || entry.name.eq_ignore_ascii_case("Standard")
                        && catalog.entries.values().filter(|entry| entry.base).count() == 1
            })
            && project_basic.is_some();
        if simple_project {
            plan.calendar = project_basic.unwrap();
        }
        for (&id, entry) in &catalog.entries {
            if !entry.base || simple_project && Some(id) == project {
                continue;
            }
            let key = unique_name(&plan.resources.calendars, &entry.name);
            plan.resources
                .calendars
                .insert(key.clone(), entry.profile.clone());
            catalog.named.insert(id, key);
        }
        plan.resources.project_calendar = project.and_then(|id| catalog.named.get(&id).cloned());
        let work_hours = work_hours();
        let units = &mut plan.work_time_units;
        units.minutes_per_day =
            read_conversion(root, "MinutesPerDay", units.minutes_per_day, 1440, issues);
        units.minutes_per_week = read_conversion(
            root,
            "MinutesPerWeek",
            units.minutes_per_week,
            10080,
            issues,
        );
        units.days_per_month = read_conversion(
            root,
            "DaysPerMonth",
            u32::from(units.days_per_month),
            31,
            issues,
        ) as u16;
        for (field, standard) in [
            ("DefaultStartTime", work_hours[0].0),
            ("DefaultFinishTime", work_hours[1].1),
        ] {
            if let Some(time) = value(root, field) {
                let time: NaiveTime = time.parse().context("Invalid default work hours")?;
                ensure!(
                    time.second() == 0 && time.nanosecond() == 0,
                    "Invalid default work hours"
                );
                if project.is_none() && time != standard {
                    issues.insert("Nonstandard day length or default work hours".into());
                }
            }
        }
        Ok(catalog)
    }

    fn entry(&self, id: u32) -> Result<&Entry> {
        self.entries
            .get(&id)
            .with_context(|| format!("Missing calendar #{id}"))
    }

    pub fn task_calendar(&self, node: Element<'_, '_>) -> Result<Option<String>> {
        let Some(id) = uid(node, "CalendarUID")? else {
            return Ok(None);
        };
        self.named
            .get(&id)
            .cloned()
            .map(Some)
            .with_context(|| format!("Task calendar #{id} is missing or is not a base calendar"))
    }

    pub fn set_resource_calendar(
        &self,
        node: Element<'_, '_>,
        resource: &mut Resource,
    ) -> Result<()> {
        let Some(id) = uid(node, "CalendarUID")? else {
            return Ok(());
        };
        if Some(id) == self.project {
            return Ok(());
        }
        let entry = self.entry(id)?;
        if entry.base {
            resource.planning.base_calendar = self.named.get(&id).cloned();
        } else if entry.parent == self.project
            && self.project.is_some_and(|id| !self.named.contains_key(&id))
            && let Some(days) = day_availability(&entry.profile)
        {
            resource.calendar = Some(days);
        } else {
            resource.planning.base_calendar = entry
                .parent
                .and_then(|parent| self.named.get(&parent).cloned());
            resource.planning.calendar = entry.profile.clone();
        }
        Ok(())
    }
}

fn unique_name(profiles: &BTreeMap<String, WorkingCalendar>, name: &str) -> String {
    if !profiles.contains_key(name) {
        return name.to_owned();
    }
    (2..)
        .map(|index| format!("{name} ({index})"))
        .find(|name| !profiles.contains_key(name))
        .unwrap()
}

fn read_profile(calendar: Element<'_, '_>, week_start: u8) -> Result<WorkingCalendar> {
    let mut profile = WorkingCalendar {
        exceptions: rules::work_weeks(calendar, week_start)?,
        ..Default::default()
    };
    let modern_exceptions = child(calendar, "Exceptions");
    let has_modern_exceptions = modern_exceptions
        .and_then(|group| child(group, "Exception"))
        .is_some();
    let mut seen = [false; 7];
    for day in child(calendar, "WeekDays")
        .into_iter()
        .flat_map(|week| children(week, "WeekDay"))
    {
        let kind: usize = value(day, "DayType")
            .context("Calendar day has no type")?
            .parse()?;
        if kind == 0 {
            if !has_modern_exceptions {
                profile
                    .exceptions
                    .extend(rules::exceptions(day, week_start)?);
            }
        } else {
            ensure!(
                (1..=7).contains(&kind),
                "Invalid calendar weekday type {kind}"
            );
            let index = (kind + 5) % 7;
            ensure!(
                !std::mem::replace(&mut seen[index], true),
                "Duplicate weekday {kind}"
            );
            profile.week[index] = rules::shifts(day)?;
        }
    }
    for entry in modern_exceptions
        .into_iter()
        .flat_map(|group| children(group, "Exception"))
    {
        profile
            .exceptions
            .extend(rules::exceptions(entry, week_start)?);
    }
    Ok(profile)
}

fn standard_shifts(working: bool) -> Vec<Shift> {
    if working {
        WORK_PERIODS
            .iter()
            .map(|&(start, finish)| Shift {
                start: start as u16,
                finish: finish as u16,
            })
            .collect()
    } else {
        Vec::new()
    }
}

fn basic(profile: &WorkingCalendar) -> Option<Calendar> {
    let standard = standard_shifts(true);
    let mut calendar = Calendar::default();
    for (index, shifts) in profile.week.iter().enumerate() {
        let slots = shifts.as_ref()?;
        if !slots.is_empty() && *slots != standard {
            return None;
        }
        calendar.working_week[index] = !slots.is_empty();
    }
    for rule in &profile.exceptions {
        if rule.repeat.is_some() || !rule.shifts.is_empty() {
            return None;
        }
        for date in rule
            .from
            .iter_days()
            .take_while(|&date| date <= rule.through)
        {
            calendar.holidays.insert(date, rule.name.clone());
        }
    }
    Some(calendar)
}

fn holiday(date: NaiveDate, name: &str) -> CalendarException {
    CalendarException {
        name: name.to_owned(),
        from: date,
        through: date,
        repeat: None,
        shifts: Vec::new(),
    }
}

fn simple(calendar: &Calendar) -> WorkingCalendar {
    WorkingCalendar {
        week: calendar
            .working_week
            .map(|working| Some(standard_shifts(working))),
        exceptions: calendar
            .holidays
            .iter()
            .map(|(&date, name)| holiday(date, name))
            .collect(),
    }
}

/// Restrict inherited exceptions to weekdays whose regular hours still come from the parent.
fn weekday_subset(
    rule: &CalendarException,
    allowed: [bool; 7],
    output: &mut Vec<CalendarException>,
) {
    if !allowed.iter().any(|&day| day) {
        return;
    }
    let item = match rule.repeat.map(|repeat| repeat.unit) {
        Some(RepeatUnit::Weekdays) => MonthItem::Weekday,
        Some(
            RepeatUnit::MonthlyPosition { item, .. } | RepeatUnit::YearlyPosition { item, .. },
        ) => item,
        _ => MonthItem::Day,
    };
    if [
        Weekday::Mon,
        Weekday::Tue,
        Weekday::Wed,
        Weekday::Thu,
        Weekday::Fri,
        Weekday::Sat,
        Weekday::Sun,
    ]
    .into_iter()
    .zip(allowed)
    .all(|(day, keep)| keep || !item.matches(day))
    {
        output.push(rule.clone());
    } else if rule.from == rule.through
        || rule
            .repeat
            .is_some_and(|repeat| repeat.unit == RepeatUnit::Weeks)
    {
        if allowed[rule.from.weekday().num_days_from_monday() as usize] {
            output.push(rule.clone());
        }
    } else if rule
        .repeat
        .is_none_or(|repeat| repeat.unit == RepeatUnit::Days)
    {
        let stride = rule.repeat.map_or(1, |repeat| repeat.every);
        let occurrences = if stride.is_multiple_of(7) { 1 } else { 7 };
        for index in 0..occurrences {
            if let Some(from) = rule
                .from
                .checked_add_days(Days::new(index * u64::from(stride)))
                && from <= rule.through
                && allowed[from.weekday().num_days_from_monday() as usize]
            {
                let every = if occurrences == 1 { stride / 7 } else { stride };
                output.push(CalendarException {
                    from,
                    repeat: Some(Repeat {
                        every,
                        unit: RepeatUnit::Weeks,
                        occurrences: None,
                    }),
                    ..rule.clone()
                });
            }
        }
    } else {
        for date in rules::occurrence_dates(rule) {
            if allowed[date.weekday().num_days_from_monday() as usize] {
                output.push(CalendarException {
                    from: date,
                    through: date,
                    repeat: None,
                    ..rule.clone()
                });
            }
        }
    }
}

fn ordered_exceptions(
    exceptions: &[CalendarException],
) -> Vec<std::borrow::Cow<'_, CalendarException>> {
    use std::borrow::Cow;

    // Keep recurring rules intact when possible. Project expects chronological rules,
    // and a later JacaPlan rule can replace an occurrence of an earlier one.
    let mut ordered: Vec<_> = exceptions.iter().map(Cow::Borrowed).collect();
    ordered.sort_by_key(|entry| entry.from);
    if ordered
        .windows(2)
        .all(|pair| pair[0].through < pair[1].from)
    {
        return ordered;
    }

    let mut dates = BTreeMap::new();
    let mut displaced = BTreeSet::new();
    for (index, rule) in exceptions.iter().enumerate() {
        for date in rules::occurrence_dates(rule) {
            if let Some(previous) = dates.insert(date, index) {
                displaced.insert(previous);
            }
        }
    }
    ordered.clear();
    for (index, rule) in exceptions.iter().enumerate() {
        if !displaced.contains(&index) {
            ordered.push(Cow::Borrowed(rule));
            continue;
        }
        let mut range: Option<(NaiveDate, NaiveDate)> = None;
        let mut push = |(from, through)| {
            ordered.push(Cow::Owned(CalendarException {
                from,
                through,
                repeat: rule.repeat.map(|repeat| Repeat {
                    occurrences: None,
                    ..repeat
                }),
                ..rule.clone()
            }))
        };
        for date in rules::occurrence_dates(rule) {
            if dates[&date] == index {
                range = Some((range.map_or(date, |(first, _)| first), date));
            } else if let Some(series) = range.take() {
                push(series);
            }
        }
        if let Some(series) = range {
            push(series);
        }
    }
    ordered.sort_by_key(|entry| entry.from);
    ordered
}

fn inherit(profile: &WorkingCalendar, base: &WorkingCalendar) -> WorkingCalendar {
    let allowed = std::array::from_fn(|day| profile.week[day].is_none());
    let mut exceptions = Vec::new();
    for rule in &base.exceptions {
        weekday_subset(rule, allowed, &mut exceptions);
    }
    exceptions.extend_from_slice(&profile.exceptions);
    WorkingCalendar {
        week: std::array::from_fn(|day| {
            profile.week[day]
                .as_ref()
                .or(base.week[day].as_ref())
                .cloned()
        }),
        exceptions,
    }
}

#[derive(Default)]
pub(super) struct Exported {
    entries: BTreeMap<u32, Entry>,
    named: BTreeMap<String, u32>,
    resources: BTreeMap<ResourceId, u32>,
}

impl Exported {
    pub fn new(plan: &Plan, issues: &mut BTreeSet<String>) -> Self {
        let mut catalog = Self::default();
        let basic_project = simple(&plan.calendar);
        let selected = plan.resources.project_calendar.as_deref();
        let project = selected.map_or_else(
            || basic_project.clone(),
            |id| inherit(&plan.resources.calendars[id], &basic_project),
        );
        catalog.entries.insert(
            PROJECT_UID,
            Entry {
                name: selected.unwrap_or(DEFAULT_NAME).to_owned(),
                parent: None,
                base: true,
                profile: project.clone(),
            },
        );
        if let Some(selected) = selected {
            catalog.named.insert(selected.to_owned(), PROJECT_UID);
        }
        for (name, profile) in &plan.resources.calendars {
            if selected == Some(name.as_str()) {
                continue;
            }
            let id = catalog.add(Entry {
                name: name.clone(),
                parent: None,
                base: true,
                profile: inherit(profile, &project),
            });
            catalog.named.insert(name.clone(), id);
        }
        for (&id, resource) in &plan.resources.pool {
            if resource.kind != ResourceKind::Work {
                continue;
            }
            let base = resource
                .planning
                .base_calendar
                .as_ref()
                .map_or(PROJECT_UID, |name| catalog.named[name]);
            let override_calendar = &resource.planning.calendar;
            let next = if let Some(days) = &resource.calendar {
                let raw_base = resource
                    .planning
                    .base_calendar
                    .as_ref()
                    .map(|name| &plan.resources.calendars[name]);
                let restrictions = day_restrictions(days, raw_base);
                catalog.add(Entry {
                    name: resource.name.clone(),
                    parent: Some(base),
                    base: false,
                    profile: inherit(override_calendar, &restrictions),
                })
            } else if *override_calendar != WorkingCalendar::default()
                || resource.planning.base_calendar.is_some()
            {
                catalog.add(Entry {
                    name: resource.name.clone(),
                    parent: Some(base),
                    base: false,
                    profile: override_calendar.clone(),
                })
            } else {
                base
            };
            catalog.resources.insert(id, next);
        }
        for entry in catalog.entries.values() {
            if !xml_text(&entry.name) || entry.name.chars().count() > 255 {
                issues.insert(format!(
                    "Calendar {} has an invalid Schedule XML name",
                    entry.name
                ));
            }
            for rule in &entry.profile.exceptions {
                if !is_project_date(rule.from)
                    || !is_project_date(rule.through)
                    || !xml_text(&rule.name)
                    || rule.name.chars().count() > 512
                {
                    issues.insert(format!(
                        "Calendar exception {} has dates or a name outside the Schedule XML range",
                        rule.name
                    ));
                }
            }
            if entry
                .profile
                .week
                .iter()
                .flatten()
                .chain(entry.profile.exceptions.iter().map(|rule| &rule.shifts))
                .any(|shifts| shifts.len() > 5)
            {
                issues.insert(format!(
                    "Calendar {} has a day with more than five working periods",
                    entry.name
                ));
            }
        }
        catalog
    }

    fn add(&mut self, entry: Entry) -> u32 {
        let id = self.entries.len() as u32 + 1;
        self.entries.insert(id, entry);
        id
    }

    pub fn task_uid(&self, name: Option<&str>) -> i64 {
        name.map_or(-1, |name| i64::from(self.named[name]))
    }

    pub fn resource_uid(&self, id: ResourceId) -> u32 {
        self.resources[&id]
    }

    pub fn write(&self, xml: &mut String) {
        xml.push_str("  <Calendars>\n");
        for (&id, entry) in &self.entries {
            xml.push_str("    <Calendar>\n");
            element(xml, 6, "UID", id);
            element(xml, 6, "Name", &entry.name);
            element(xml, 6, "IsBaseCalendar", u8::from(entry.base));
            element(
                xml,
                6,
                "BaseCalendarUID",
                entry.parent.map_or(-1, i64::from),
            );
            if entry.profile.week.iter().any(Option::is_some) {
                xml.push_str("      <WeekDays>\n");
                for kind in 1..=7 {
                    if let Some(shifts) = &entry.profile.week[(kind + 5) % 7] {
                        xml.push_str("        <WeekDay>\n");
                        element(xml, 10, "DayType", kind);
                        rules::write_shifts(xml, shifts);
                        xml.push_str("        </WeekDay>\n");
                    }
                }
                xml.push_str("      </WeekDays>\n");
            }
            if !entry.profile.exceptions.is_empty() {
                xml.push_str("      <Exceptions>\n");
                for rule in ordered_exceptions(&entry.profile.exceptions) {
                    rules::write_exception(xml, &rule);
                }
                xml.push_str("      </Exceptions>\n");
            }
            xml.push_str("    </Calendar>\n");
        }
        xml.push_str("  </Calendars>\n");
    }
}

// A resource that only closes days inherits its working hours from the project.
// Keep it in Custom availability so it does not introduce shift-level scheduling.
fn day_availability(profile: &WorkingCalendar) -> Option<Calendar> {
    if profile == &WorkingCalendar::default()
        || profile
            .week
            .iter()
            .flatten()
            .any(|shifts| !shifts.is_empty())
        || profile.exceptions.iter().any(|rule| {
            rule.repeat.is_some() || rule.from != rule.through || !rule.shifts.is_empty()
        })
    {
        return None;
    }
    Some(Calendar {
        working_week: std::array::from_fn(|i| profile.week[i].is_none()),
        holidays: profile
            .exceptions
            .iter()
            .map(|rule| (rule.from, rule.name.clone()))
            .collect(),
    })
}

fn day_restrictions(days: &Calendar, base: Option<&WorkingCalendar>) -> WorkingCalendar {
    let limited = std::array::from_fn(|index| {
        !days.working_week[index] && base.is_none_or(|base| base.week[index].is_none())
    });
    let mut exceptions: Vec<_> = days
        .holidays
        .iter()
        .filter(|(date, _)| base.is_none_or(|base| base.shifts(**date).is_none()))
        .map(|(&date, name)| holiday(date, name))
        .collect();
    if let Some(base) = base {
        for rule in &base.exceptions {
            weekday_subset(rule, limited, &mut exceptions);
        }
    }
    WorkingCalendar {
        week: limited.map(|limited| limited.then(Vec::new)),
        exceptions,
    }
}
