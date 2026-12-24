use chrono::{Datelike, Month, NaiveDate, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};

/// How a date is written on screen.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DateFormat {
    /// 09 Jan 2026.
    #[default]
    DayMonthName,
    /// Jan 09, 2026.
    MonthNameDay,
    /// 09/01/2026
    DayMonthYear,
    /// 01/09/2026
    MonthDayYear,
    /// 09.01.2026
    DayMonthYearDots,
    /// 2026-01-09
    Iso,
}

impl DateFormat {
    pub const ALL: [Self; 6] = [
        Self::DayMonthName,
        Self::MonthNameDay,
        Self::DayMonthYear,
        Self::MonthDayYear,
        Self::DayMonthYearDots,
        Self::Iso,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::DayMonthName => "Day month name (09 Jan 2026)",
            Self::MonthNameDay => "Month name day (Jan 09, 2026)",
            Self::DayMonthYear => "Day/month/year (09/01/2026)",
            Self::MonthDayYear => "Month/day/year (01/09/2026)",
            Self::DayMonthYearDots => "Day.month.year (09.01.2026)",
            Self::Iso => "ISO 8601 (2026-01-09)",
        }
    }

    fn full(self) -> &'static str {
        match self {
            Self::DayMonthName => "%d %b %Y",
            Self::MonthNameDay => "%b %d, %Y",
            Self::DayMonthYear => "%d/%m/%Y",
            Self::MonthDayYear => "%m/%d/%Y",
            Self::DayMonthYearDots => "%d.%m.%Y",
            Self::Iso => "%Y-%m-%d",
        }
    }

    fn short(self) -> &'static str {
        match self {
            Self::DayMonthName => "%d %b",
            Self::MonthNameDay => "%b %d",
            Self::DayMonthYear => "%d/%m",
            Self::MonthDayYear => "%m/%d",
            Self::DayMonthYearDots => "%d.%m.",
            Self::Iso => "%m-%d",
        }
    }

    fn long(self) -> &'static str {
        match self {
            Self::DayMonthName => "%A, %d %B %Y",
            Self::MonthNameDay => "%A, %B %d, %Y",
            Self::DayMonthYear => "%A %d/%m/%Y",
            Self::MonthDayYear => "%A %m/%d/%Y",
            Self::DayMonthYearDots => "%A %d.%m.%Y",
            Self::Iso => "%A %Y-%m-%d",
        }
    }

    /// The numeric pattern used for typed dates.
    fn input(self) -> &'static str {
        match self {
            Self::DayMonthName | Self::MonthNameDay | Self::Iso => "%Y-%m-%d",
            Self::DayMonthYear => "%d/%m/%Y",
            Self::MonthDayYear => "%m/%d/%Y",
            Self::DayMonthYearDots => "%d.%m.%Y",
        }
    }

    /// The typed date pattern, for hints such as "Enter DD/MM/YYYY".
    pub fn pattern(self) -> &'static str {
        match self {
            Self::DayMonthName | Self::MonthNameDay | Self::Iso => "YYYY-MM-DD",
            Self::DayMonthYear => "DD/MM/YYYY",
            Self::MonthDayYear => "MM/DD/YYYY",
            Self::DayMonthYearDots => "DD.MM.YYYY",
        }
    }
}

/// How a time of day is written on screen.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeFormat {
    /// 17:00
    #[default]
    TwentyFourHour,
    /// 5:00 PM
    TwelveHour,
}

impl TimeFormat {
    pub const ALL: [Self; 2] = [Self::TwentyFourHour, Self::TwelveHour];

    pub fn label(self) -> &'static str {
        match self {
            Self::TwentyFourHour => "24-hour (17:00)",
            Self::TwelveHour => "12-hour (5:00 PM)",
        }
    }

    fn format(self) -> &'static str {
        match self {
            Self::TwentyFourHour => "%H:%M",
            Self::TwelveHour => "%-I:%M %p",
        }
    }

    pub fn pattern(self) -> &'static str {
        match self {
            Self::TwentyFourHour => "HH:MM",
            Self::TwelveHour => "H:MM AM",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShortDateOrder {
    DayMonth,
    MonthDay,
}

/// Project-wide date and time display and input settings.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Localisation {
    pub date_format: DateFormat,
    pub time_format: TimeFormat,
    /// When absent, use the order of the project's display format.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub short_date_order: Option<ShortDateOrder>,
}

impl Localisation {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// 09 Jan 2026
    pub fn date(&self, date: NaiveDate) -> String {
        date.format(self.date_format.full()).to_string()
    }

    /// 09 Jan, for compact layouts where the year is clear from context.
    pub fn short_date(&self, date: NaiveDate) -> String {
        date.format(self.date_format.short()).to_string()
    }

    /// Fri, 09 Jan 2026
    pub fn weekday_date(&self, date: NaiveDate) -> String {
        format!("{}, {}", date.format("%a"), self.date(date))
    }

    /// Fri, 09 Jan
    pub fn short_weekday_date(&self, date: NaiveDate) -> String {
        format!("{}, {}", date.format("%a"), self.short_date(date))
    }

    /// Friday, 09 January 2026
    pub fn long_date(&self, date: NaiveDate) -> String {
        date.format(self.date_format.long()).to_string()
    }

    /// 17:00 or 5:00 PM
    pub fn time(&self, time: NaiveTime) -> String {
        time.format(self.time_format.format()).to_string()
    }

    /// 09 Jan 2026 17:00
    pub fn date_time(&self, at: NaiveDateTime) -> String {
        format!("{} {}", self.date(at.date()), self.time(at.time()))
    }

    /// 09 Jan 17:00
    pub fn short_date_time(&self, at: NaiveDateTime) -> String {
        format!("{} {}", self.short_date(at.date()), self.time(at.time()))
    }

    /// Fri, 09 Jan 2026 17:00
    pub fn weekday_date_time(&self, at: NaiveDateTime) -> String {
        format!("{} {}", self.weekday_date(at.date()), self.time(at.time()))
    }

    /// Fri, 09 Jan 17:00
    pub fn short_weekday_date_time(&self, at: NaiveDateTime) -> String {
        format!(
            "{} {}",
            self.short_weekday_date(at.date()),
            self.time(at.time())
        )
    }

    /// A date written so that [`Self::parse_date`] reads it back.
    pub fn input_date(&self, date: NaiveDate) -> String {
        date.format(self.date_format.input()).to_string()
    }

    /// A date and time written so that [`Self::parse_date_time`] reads it back.
    pub fn input_date_time(&self, at: NaiveDateTime) -> String {
        format!("{} {}", self.input_date(at.date()), self.time(at.time()))
    }

    /// A short hint for a date field, such as `DD/MM/YYYY`.
    pub fn date_hint(&self) -> &'static str {
        self.date_format.pattern()
    }

    /// A short hint for a date and time field, such as `DD/MM/YYYY HH:MM`.
    pub fn date_time_hint(&self) -> String {
        format!(
            "{} {}",
            self.date_format.pattern(),
            self.time_format.pattern()
        )
    }

    /// The typed form, such as `DD/MM/YYYY`.
    pub fn date_pattern(&self) -> String {
        if self.date_format.pattern() == "YYYY-MM-DD" {
            "YYYY-MM-DD".into()
        } else {
            format!("{} or YYYY-MM-DD", self.date_format.pattern())
        }
    }

    /// The typed form with a time, such as `DD/MM/YYYY HH:MM`.
    pub fn date_time_pattern(&self) -> String {
        let time = self.time_format.pattern();
        if self.date_format.pattern() == "YYYY-MM-DD" {
            format!("YYYY-MM-DD {time}")
        } else {
            format!("{} {time} or YYYY-MM-DD HH:MM", self.date_format.pattern())
        }
    }

    /// Read a typed date in this format, ISO 8601, or the displayed form.
    pub fn parse_date(&self, text: &str) -> Option<NaiveDate> {
        let text = text.trim();
        [
            self.date_format.input(),
            "%Y-%m-%d",
            self.date_format.full(),
        ]
        .into_iter()
        .find_map(|format| NaiveDate::parse_from_str(text, format).ok())
        .or_else(|| named_date(text, None))
    }

    pub fn short_date_order(&self) -> ShortDateOrder {
        self.short_date_order.unwrap_or(match self.date_format {
            DateFormat::MonthNameDay | DateFormat::MonthDayYear | DateFormat::Iso => {
                ShortDateOrder::MonthDay
            }
            _ => ShortDateOrder::DayMonth,
        })
    }

    pub fn short_date_example(&self) -> &'static str {
        match self.short_date_order() {
            ShortDateOrder::DayMonth => "25-01",
            ShortDateOrder::MonthDay => "01-25",
        }
    }

    /// Keep an explicit year. For a day and month, choose the closest occurrence
    /// on either side of the reference date, preferring the future on a tie.
    pub fn parse_date_near(&self, text: &str, reference: NaiveDate) -> Option<NaiveDate> {
        let text = text.trim();
        if let Some(date) = self.parse_date(text) {
            return Some(date);
        }
        let year = reference.year();
        (year - 1..=year + 1)
            .filter(|year| (1..=9999).contains(year))
            .filter_map(|year| {
                named_date(text, Some(year)).or_else(|| {
                    let (a, b) = text.split_once(['-', '/', '.'])?;
                    let (day, month) = match self.short_date_order() {
                        ShortDateOrder::DayMonth => (a, b),
                        ShortDateOrder::MonthDay => (b, a),
                    };
                    NaiveDate::from_ymd_opt(year, date_part(month)?, date_part(day)?)
                })
            })
            .min_by_key(|date| ((*date - reference).num_days().abs(), *date < reference))
    }

    /// Read a typed time in either 24-hour or 12-hour form.
    pub fn parse_time(&self, text: &str) -> Option<NaiveTime> {
        let text = text.trim().to_ascii_uppercase().replace('.', "");
        if !text.contains(':')
            && let Some(hour) = text.strip_suffix("AM").or_else(|| text.strip_suffix("PM"))
        {
            let hour = date_part(hour)?;
            if !(1..=12).contains(&hour) {
                return None;
            }
            return NaiveTime::from_hms_opt(
                hour % 12 + if text.ends_with("PM") { 12 } else { 0 },
                0,
                0,
            );
        }
        ["%H:%M", "%I:%M %p", "%I:%M%p"]
            .into_iter()
            .find_map(|format| NaiveTime::parse_from_str(&text, format).ok())
    }

    /// Read a typed date and time. The time can use either clock, and
    /// ISO `YYYY-MM-DDTHH:MM` is always accepted.
    pub fn parse_date_time(&self, text: &str) -> Option<NaiveDateTime> {
        self.parse_with_time(text, |date| self.parse_date(date))
    }

    pub fn parse_date_time_near(&self, text: &str, reference: NaiveDate) -> Option<NaiveDateTime> {
        self.parse_with_time(text, |date| self.parse_date_near(date, reference))
    }

    fn parse_with_time(
        &self,
        text: &str,
        date: impl Fn(&str) -> Option<NaiveDate>,
    ) -> Option<NaiveDateTime> {
        let text = text.trim();
        if let Ok(at) = NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M") {
            return Some(at);
        }
        // Month names and AM/PM can both contain spaces.
        text.match_indices(' ').find_map(|(split, _)| {
            let time = self.parse_time(&text[split + 1..])?;
            Some(date(&text[..split])?.and_time(time))
        })
    }
}

fn date_part(text: &str) -> Option<u32> {
    let text = text.trim();
    if text.len() > 2 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn named_date(text: &str, year: Option<i32>) -> Option<NaiveDate> {
    let mut parts = text.split_whitespace();
    let first = parts.next()?;
    let second = parts.next()?;
    let second = second.strip_suffix(',').unwrap_or(second);
    let (day, month) = if let Ok(month) = first.parse::<Month>() {
        (date_part(second)?, month)
    } else {
        (date_part(first)?, second.parse::<Month>().ok()?)
    };
    let year = match parts.next() {
        Some(token) if token.len() == 4 && parts.next().is_none() => token.parse().ok()?,
        Some(_) => return None,
        None => year?,
    };
    NaiveDate::from_ymd_opt(year, month.number_from_month(), day)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").unwrap()
    }

    #[test]
    fn short_dates_use_the_project_order_and_validate_the_inferred_year() {
        let mut locale = Localisation::default();
        let reference = at("2026-02-15 00:00").date();
        let expected = Some(at("2026-01-25 00:00").date());
        for text in ["25 Jan", "Jan 25", "25-01", "25/1", "January 25", "25 jan"] {
            assert_eq!(locale.parse_date_near(text, reference), expected, "{text}");
        }
        for text in ["25 Jan 2026", "Jan 25, 2026", "Jan 25 2026", "2026-01-25"] {
            assert_eq!(
                locale.parse_date_near(text, at("2031-01-01 00:00").date()),
                expected,
                "{text}"
            );
        }
        for text in ["25 Jan 5 PM", "Jan 25 17:00", "25-01 5:00 pm"] {
            assert_eq!(
                locale.parse_date_time_near(text, reference),
                Some(at("2026-01-25 17:00")),
                "{text}"
            );
        }
        assert_eq!(
            locale.parse_date_near("03-04", reference),
            Some(at("2026-04-03 00:00").date())
        );
        assert!(locale.parse_date_near("29 Feb", reference).is_none());
        assert!(
            locale
                .parse_date_near("29 Feb", at("2028-01-01 00:00").date())
                .is_some()
        );
        assert!(locale.parse_date_near("31-04", reference).is_none());
        assert_eq!(
            locale.parse_date_near("1 Jan", at("2026-12-01 00:00").date()),
            Some(at("2027-01-01 00:00").date())
        );
        assert_eq!(
            locale.parse_date_near("31 Dec", reference),
            Some(at("2025-12-31 00:00").date())
        );
        locale.short_date_order = Some(ShortDateOrder::MonthDay);
        assert_eq!(locale.parse_date_near("01-25", reference), expected);
        assert_eq!(
            locale.parse_date_near("03-04", reference),
            Some(at("2026-03-04 00:00").date())
        );
        assert!(locale.parse_date_near("25-01", reference).is_none());
        assert_eq!(locale.parse_date_near("25 Jan", reference), expected);
    }

    #[test]
    fn default_reproduces_the_original_formats() {
        let locale = Localisation::default();
        let date = "2026-01-09".parse().unwrap();
        assert_eq!(locale.date(date), "09 Jan 2026");
        assert_eq!(locale.short_date(date), "09 Jan");
        assert_eq!(locale.weekday_date(date), "Fri, 09 Jan 2026");
        assert_eq!(locale.long_date(date), "Friday, 09 January 2026");
        assert_eq!(
            locale.weekday_date_time(at("2026-01-09 17:00")),
            "Fri, 09 Jan 2026 17:00"
        );
        assert_eq!(
            locale.input_date_time(at("2026-01-09 08:00")),
            "2026-01-09 08:00"
        );
    }

    #[test]
    fn every_format_reads_back_what_it_writes() {
        for date_format in DateFormat::ALL {
            for time_format in TimeFormat::ALL {
                let locale = Localisation {
                    date_format,
                    time_format,
                    ..Default::default()
                };
                for text in ["2026-01-09 17:30", "2026-12-31 00:05", "2026-02-03 12:00"] {
                    let value = at(text);
                    for written in [locale.input_date_time(value), locale.date_time(value)] {
                        assert_eq!(
                            locale.parse_date_time(&written),
                            Some(value),
                            "{date_format:?} {time_format:?} {written}"
                        );
                    }
                    assert_eq!(
                        locale.parse_date(&locale.date(value.date())),
                        Some(value.date())
                    );
                    // ISO input always works.
                    assert_eq!(locale.parse_date_time(text), Some(value));
                }
            }
        }
    }

    #[test]
    fn numeric_formats_follow_the_chosen_order() {
        let date: NaiveDate = "2026-01-09".parse().unwrap();
        let day_first = Localisation {
            date_format: DateFormat::DayMonthYear,
            time_format: TimeFormat::TwelveHour,
            ..Default::default()
        };
        let month_first = Localisation {
            date_format: DateFormat::MonthDayYear,
            ..day_first
        };
        assert_eq!(day_first.date(date), "09/01/2026");
        assert_eq!(month_first.date(date), "01/09/2026");
        assert_eq!(
            day_first.parse_date("03/04/2026"),
            "2026-04-03".parse().ok()
        );
        assert_eq!(
            month_first.parse_date("03/04/2026"),
            "2026-03-04".parse().ok()
        );
        assert_eq!(
            day_first.date_time(at("2026-01-09 17:00")),
            "09/01/2026 5:00 PM"
        );
        assert_eq!(
            day_first.parse_date_time("09/01/2026 5:00 pm"),
            Some(at("2026-01-09 17:00"))
        );
        assert_eq!(
            day_first.parse_date_time("09/01/2026 17:00"),
            Some(at("2026-01-09 17:00"))
        );
        assert_eq!(
            day_first.date_time_pattern(),
            "DD/MM/YYYY H:MM AM or YYYY-MM-DD HH:MM"
        );
    }
}
