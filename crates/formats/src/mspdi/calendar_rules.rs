use super::{
    Element, child, children, element, flag, is_project_date, name, parse_datetime, value,
    work_hours,
};
use anyhow::{Context, Result, ensure};
use chrono::{Datelike, Days, NaiveDate, NaiveTime, Timelike};
use jacaplan_core::{CalendarException, MonthItem, MonthPosition, Repeat, RepeatUnit, Shift};

pub(super) fn shifts(node: Element<'_, '_>) -> Result<Option<Vec<Shift>>> {
    match value(node, "DayWorking") {
        None | Some("2") => return Ok(None),
        Some("0" | "false") => return Ok(Some(Vec::new())),
        Some("1" | "true") => {}
        Some(other) => anyhow::bail!("Invalid DayWorking value {other}"),
    }
    let hours =
        child(node, "WorkingTimes").context("A working calendar day has no working times")?;
    let slots = children(hours, "WorkingTime")
        .map(|slot| {
            let from = value(slot, "FromTime").context("A working period has no start time")?;
            let to = value(slot, "ToTime").context("A working period has no finish time")?;
            let start = minute(from)?;
            let finish = if matches!(to, "24:00:00" | "00:00:00") {
                1440
            } else {
                minute(to)?
            };
            ensure!(
                start < finish,
                "Working periods must fit within one calendar day"
            );
            Ok(Shift { start, finish })
        })
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        !slots.is_empty(),
        "A working calendar day has no working periods"
    );
    ensure!(
        slots.windows(2).all(|pair| pair[0].finish <= pair[1].start),
        "Calendar shifts overlap or are out of order"
    );
    Ok(Some(slots))
}

fn minute(text: &str) -> Result<u16> {
    let time: NaiveTime = text.parse().context("Invalid working time")?;
    ensure!(
        time.second() == 0 && time.nanosecond() == 0,
        "Calendar shifts must use whole minutes"
    );
    Ok((time.num_seconds_from_midnight() / 60) as u16)
}

fn dates(node: Element<'_, '_>, counted: bool) -> Result<(NaiveDate, NaiveDate)> {
    let period = child(node, "TimePeriod").context("Calendar rule has no date range")?;
    let from = value(period, "FromDate")
        .and_then(parse_datetime)
        .context("Invalid calendar rule start")?;
    let through = match value(period, "ToDate") {
        Some(date) => parse_datetime(date).context("Invalid calendar rule finish")?,
        None if counted => NaiveDate::from_ymd_opt(2149, 12, 31)
            .unwrap()
            .and_time(NaiveTime::MIN),
        None => anyhow::bail!("Calendar rule has no finish date"),
    };
    let standard = work_hours();
    let full_day_start = from.time() == NaiveTime::MIN || from.time() == standard[0].0;
    let full_day_finish = through.time() == NaiveTime::MIN
        || through.time() == standard[1].1
        || (through.hour() == 23 && through.minute() == 59 && through.nanosecond() == 0);
    ensure!(
        from <= through
            && is_project_date(from.date())
            && is_project_date(through.date())
            && full_day_start
            && full_day_finish,
        "Calendar rules must use full dates with separate working shifts"
    );
    Ok((from.date(), through.date()))
}

/// The first date for a weekday in the marked week, or in the next occurrence of that week.
fn first_weekday(from: NaiveDate, day: u8, week_start: u8, every: u16) -> Option<NaiveDate> {
    let position = (day + 7 - week_start) % 7;
    let start = (from.weekday().num_days_from_sunday() as u8 + 7 - week_start) % 7;
    let delta = i64::from(position) - i64::from(start);
    let delta = if delta < 0 {
        delta + 7 * i64::from(every)
    } else {
        delta
    };
    from.checked_add_days(Days::new(delta as u64))
}

pub(super) fn exceptions(node: Element<'_, '_>, week_start: u8) -> Result<Vec<CalendarException>> {
    let label = name(node, "Name").unwrap_or("Calendar exception");
    let every: u16 = value(node, "Period")
        .unwrap_or("1")
        .parse()
        .context("Invalid calendar recurrence interval")?;
    let kind = value(node, "Type").unwrap_or("9");
    let count = if flag(node, "EnteredByOccurrences") && kind != "9" {
        let occurrences = value(node, "Occurrences")
            .context("Calendar exception is missing its occurrence count")?
            .parse::<u32>()
            .context("Invalid calendar exception occurrence count")?;
        ensure!(
            occurrences > 0,
            "Calendar recurrence must have at least one occurrence"
        );
        Some(occurrences)
    } else {
        None
    };
    let (from, through) = dates(node, count.is_some())?;
    ensure!(
        every > 0 || kind == "9",
        "Calendar recurrence interval must be greater than zero"
    );
    let shifts = shifts(node)?.unwrap_or_default();
    let make = |from, repeat| CalendarException {
        name: label.into(),
        from,
        through,
        repeat,
        shifts: shifts.clone(),
    };
    let make_series = |from, unit| {
        make(
            from,
            Some(Repeat {
                every,
                unit,
                occurrences: None,
            }),
        )
    };
    let mut entries: Vec<_> = match kind {
        "9" => vec![make(from, None)],
        "1" | "7" if every == 1 && count.is_none() => vec![make(from, None)],
        "1" | "7" => vec![make_series(from, RepeatUnit::Days)],
        "8" => vec![make_series(from, RepeatUnit::Weekdays)],
        "6" => {
            let mask = value(node, "DaysOfWeek")
                .map(str::parse::<u8>)
                .transpose()
                .context("Invalid weekday mask")?
                .unwrap_or(1 << from.weekday().num_days_from_sunday());
            ensure!(
                (1..=127).contains(&mask),
                "Weekly exceptions require at least one valid weekday"
            );
            (0..7)
                .filter(|day| mask & (1 << day) != 0)
                .filter_map(|day| first_weekday(from, day, week_start, every))
                .filter(|&date| date <= through)
                .map(|date| make_series(date, RepeatUnit::Weeks))
                .collect()
        }
        "2" | "4" => {
            let day: u32 = value(node, "MonthDay")
                .map(str::parse)
                .transpose()
                .context("Invalid exception month day")?
                .unwrap_or(from.day());
            let month: Option<u32> = if kind == "2" {
                Some(
                    value(node, "Month")
                        .map(str::parse::<u32>)
                        .transpose()
                        .context("Invalid exception month")?
                        .map_or(from.month(), |month| month.saturating_add(1)),
                )
            } else {
                None
            };
            ensure!(
                (1..=31).contains(&day) && month.is_none_or(|month| (1..=12).contains(&month)),
                "Invalid date for recurring exception {label}"
            );
            let first = from
                .iter_days()
                .take_while(|&date| date <= through)
                .find(|&date| {
                    if date.day() != day {
                        return false;
                    }
                    let years = date.year() - from.year();
                    if let Some(month) = month {
                        date.month() == month && years % i32::from(every) == 0
                    } else {
                        let months = years * 12 + date.month() as i32 - from.month() as i32;
                        months % i32::from(every) == 0
                    }
                });
            first
                .map(|date| {
                    make_series(
                        date,
                        if kind == "2" {
                            RepeatUnit::Years
                        } else {
                            RepeatUnit::Months
                        },
                    )
                })
                .into_iter()
                .collect()
        }
        "3" | "5" => {
            let item = value(node, "MonthItem")
                .context("Positional exception is missing MonthItem")?
                .parse::<usize>()
                .ok()
                .and_then(|index| MonthItem::ALL.get(index).copied())
                .context("Invalid calendar MonthItem")?;
            let position = value(node, "MonthPosition")
                .context("Positional exception is missing MonthPosition")?
                .parse::<usize>()
                .ok()
                .and_then(|index| MonthPosition::ALL.get(index).copied())
                .context("Invalid calendar MonthPosition")?;
            let unit = if kind == "3" {
                let month = value(node, "Month")
                    .map(str::parse::<u8>)
                    .transpose()
                    .context("Invalid exception month")?
                    .unwrap_or(from.month0() as u8);
                ensure!(month < 12, "Invalid exception month");
                RepeatUnit::YearlyPosition {
                    month: month + 1,
                    position,
                    item,
                }
            } else {
                RepeatUnit::MonthlyPosition { position, item }
            };
            vec![make_series(from, unit)]
        }
        _ => anyhow::bail!("{label}: unsupported calendar recurrence type {kind}"),
    };
    if let Some(count) = count {
        let missing = || {
            format!(
                "Calendar exception {label} cannot reach {count} occurrences within its date range"
            )
        };
        if let [rule] = entries.as_mut_slice() {
            let repeat = rule.repeat.as_mut().unwrap();
            rule.through = repeat
                .occurrence_date(rule.from, count)
                .filter(|&date| date <= through)
                .with_context(missing)?;
            repeat.occurrences = Some(count);
        } else {
            let finish = from
                .iter_days()
                .take_while(|&date| date <= through)
                .filter(|&date| entries.iter().any(|rule| rule.applies(date)))
                .nth((count - 1) as usize)
                .with_context(missing)?;
            entries.retain(|rule| rule.from <= finish);
            for rule in &mut entries {
                rule.through = finish;
            }
        }
    }
    Ok(entries)
}

pub(super) fn work_weeks(node: Element<'_, '_>, week_start: u8) -> Result<Vec<CalendarException>> {
    let mut result = Vec::new();
    for week in child(node, "WorkWeeks")
        .into_iter()
        .flat_map(|group| children(group, "WorkWeek"))
    {
        let (from, through) = dates(week, false)?;
        let label = name(week, "Name").unwrap_or("Work week");
        let days = child(week, "WeekDays").unwrap_or(week);
        let mut seen = [false; 7];
        for day in children(days, "WeekDay") {
            let kind: u8 = value(day, "DayType")
                .context("Work week day has no type")?
                .parse()?;
            ensure!((1..=7).contains(&kind), "Invalid weekday in {label}");
            ensure!(
                !std::mem::replace(&mut seen[usize::from(kind - 1)], true),
                "Duplicate weekday in {label}"
            );
            // A work-week window applies every week, including an initial partial week.
            if let Some(start) =
                first_weekday(from, kind - 1, week_start, 1).filter(|&start| start <= through)
                && let Some(shifts) = shifts(day)?
            {
                result.push(CalendarException {
                    name: label.into(),
                    from: start,
                    through,
                    repeat: Some(Repeat {
                        every: 1,
                        unit: RepeatUnit::Weeks,
                        occurrences: None,
                    }),
                    shifts,
                });
            }
        }
    }
    Ok(result)
}

pub(super) fn write_exception(xml: &mut String, entry: &CalendarException) {
    xml.push_str("        <Exception>\n");
    let count = entry.repeat.and_then(|repeat| repeat.occurrences);
    element(xml, 10, "EnteredByOccurrences", u8::from(count.is_some()));
    xml.push_str("          <TimePeriod>\n");
    element(xml, 12, "FromDate", format!("{}T00:00:00", entry.from));
    element(xml, 12, "ToDate", format!("{}T23:59:00", entry.through));
    xml.push_str("          </TimePeriod>\n");
    let occurrences = count.map_or_else(
        || {
            if entry.repeat.is_some() {
                occurrence_dates(entry).count()
            } else {
                1
            }
        },
        |count| count as usize,
    );
    element(xml, 10, "Occurrences", occurrences);
    element(xml, 10, "Name", &entry.name);
    let (code, every) = entry.repeat.map_or((1, 1), |repeat| {
        let code = match repeat.unit {
            RepeatUnit::Days => 7,
            RepeatUnit::Weekdays => 8,
            RepeatUnit::Weeks => 6,
            RepeatUnit::Months => 4,
            RepeatUnit::Years => 2,
            RepeatUnit::MonthlyPosition { .. } => 5,
            RepeatUnit::YearlyPosition { .. } => 3,
        };
        (code, repeat.every)
    });
    element(xml, 10, "Type", code);
    element(xml, 10, "Period", every);
    if code == 6 {
        element(
            xml,
            10,
            "DaysOfWeek",
            1 << entry.from.weekday().num_days_from_sunday(),
        );
    }
    if let Some(repeat) = entry.repeat {
        match repeat.unit {
            RepeatUnit::MonthlyPosition { position, item }
            | RepeatUnit::YearlyPosition { position, item, .. } => {
                element(xml, 10, "MonthItem", item as u8);
                element(xml, 10, "MonthPosition", position as u8);
                if let RepeatUnit::YearlyPosition { month, .. } = repeat.unit {
                    element(xml, 10, "Month", month - 1);
                }
            }
            _ => {}
        }
    }
    if code == 2 {
        element(xml, 10, "Month", entry.from.month0());
    }
    if matches!(code, 2 | 4) {
        element(xml, 10, "MonthDay", entry.from.day());
    }
    write_shifts(xml, &entry.shifts);
    xml.push_str("        </Exception>\n");
}

pub(super) fn occurrence_dates(rule: &CalendarException) -> impl Iterator<Item = NaiveDate> + '_ {
    rule.from
        .iter_days()
        .take_while(|&date| date <= rule.through)
        .filter(|&date| rule.applies(date))
}

pub(super) fn write_shifts(xml: &mut String, shifts: &[Shift]) {
    element(xml, 10, "DayWorking", u8::from(!shifts.is_empty()));
    if shifts.is_empty() {
        return;
    }
    let hhmm = |minutes: u16| format!("{:02}:{:02}:00", minutes / 60 % 24, minutes % 60);
    xml.push_str("          <WorkingTimes>\n");
    for slot in shifts {
        xml.push_str("            <WorkingTime>\n");
        element(xml, 14, "FromTime", hhmm(slot.start));
        element(xml, 14, "ToTime", hhmm(slot.finish));
        xml.push_str("            </WorkingTime>\n");
    }
    xml.push_str("          </WorkingTimes>\n");
}
