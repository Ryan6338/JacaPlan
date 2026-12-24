use super::{Binary, Expression, Function, Reference, Unary};
use crate::{
    CalculatedField, CustomValue, DurationBasis, FieldKind, FieldScope, Plan, ResourceId, Schedule,
    TaskDuration, TaskId, TaskResources, WorkDuration, timetable::Timetable,
};
use chrono::{Datelike, Months, NaiveDate, NaiveDateTime, TimeDelta};
use std::{borrow::Cow, cmp::Ordering};

type Result<T> = std::result::Result<T, ()>;

enum Value {
    Text(String),
    Number(f64),
    Flag(bool),
    Date(NaiveDateTime),
    Duration(f64, DurationBasis),
    Cost(i64),
}

impl Value {
    fn from_custom(value: CustomValue) -> Result<Self> {
        Ok(match value {
            CustomValue::Text(text) => Self::Text(text),
            CustomValue::Number(text) => Self::Number(text.parse().map_err(|_| ())?),
            CustomValue::Flag(flag) => Self::Flag(flag),
            CustomValue::Date(date) => Self::Date(date),
            CustomValue::Duration(duration) => {
                Self::Duration(duration.length.minutes() as f64, duration.basis)
            }
            CustomValue::Cost(cents) => Self::Cost(cents),
        })
    }
}

pub(super) struct Cell<'a> {
    pub plan: &'a Plan,
    pub schedule: &'a Schedule,
    pub now: Option<NaiveDateTime>,
    pub scope: FieldScope,
    pub row: u32,
    pub task_index: Option<usize>,
    pub default_task: &'a TaskResources,
}

impl Cell<'_> {
    pub fn result(&self, expression: &Expression, kind: FieldKind) -> CalculatedField {
        let result = self.eval(expression).and_then(|value| match value {
            Some(Value::Text(text)) if kind == FieldKind::Text && text.trim().is_empty() => {
                Ok(None)
            }
            value => value.map(|value| convert(value, kind)).transpose(),
        });
        match result {
            Ok(Some(value)) => CalculatedField::Value(value),
            Ok(None) => CalculatedField::Empty,
            Err(()) => CalculatedField::OutOfRange,
        }
    }

    fn eval(&self, expression: &Expression) -> Result<Option<Value>> {
        Ok(Some(match expression {
            Expression::Value(value) => Value::from_custom(value.clone())?,
            Expression::Field(Reference::Schedule(field)) => {
                return field
                    .value_at(
                        self.plan,
                        self.schedule,
                        self.scope,
                        self.row,
                        self.task_index,
                    )
                    .map(Value::from_custom)
                    .transpose();
            }
            Expression::Field(Reference::Custom(field)) => {
                return match self.schedule.calculated_custom_value(*field, self.row) {
                    Some(CalculatedField::OutOfRange) => Err(()),
                    _ => self
                        .schedule
                        .custom_value(self.plan, *field, self.row)
                        .cloned()
                        .map(Value::from_custom)
                        .transpose(),
                };
            }
            Expression::Unary(operator, value) => {
                let value = self.eval(value)?.ok_or(())?;
                match operator {
                    Unary::Plus => numeric(number(&value)?)?,
                    Unary::Negate => numeric(-number(&value)?)?,
                    Unary::Not => Value::Flag(!flag(&value)?),
                }
            }
            Expression::Binary(operator, left, right) => {
                let left = self.eval(left)?;
                let right = self.eval(right)?;
                match (*operator, left, right) {
                    (Binary::Concat, left, right) => Value::Text(format!(
                        "{}{}",
                        left.as_ref().map_or_else(String::new, string),
                        right.as_ref().map_or_else(String::new, string)
                    )),
                    (operator, Some(left), Some(right)) => binary(operator, &left, &right)?,
                    _ => return Ok(None),
                }
            }
            Expression::Call(function, arguments) => return self.call(*function, arguments),
        }))
    }

    fn call(&self, function: Function, args: &[Expression]) -> Result<Option<Value>> {
        // Only a selected branch supplies the result, including its error or missing value.
        let condition = |expr| self.eval(expr)?.as_ref().map_or(Ok(false), flag);
        let argument = |index: usize| self.eval(&args[index])?.ok_or(());
        let numeric_arg = |index| number(&argument(index)?);
        let whole_arg = |index| whole(numeric_arg(index)?);
        let text_arg = |index| Ok::<_, ()>(string(&argument(index)?));
        let date_arg = |index| date(&argument(index)?);
        let value = match function {
            Function::IIf => return self.eval(&args[if condition(&args[0])? { 1 } else { 2 }]),
            Function::Switch => {
                for [test, value] in args.as_chunks::<2>().0 {
                    if condition(test)? {
                        return self.eval(value);
                    }
                }
                return Ok(None);
            }
            Function::Choose => {
                let index = usize::try_from(whole_arg(0)?)
                    .ok()
                    .filter(|&index| index > 0);
                return index
                    .and_then(|index| args.get(index))
                    .map(|expr| self.eval(expr))
                    .transpose()
                    .map(Option::flatten);
            }
            Function::IsNull => Value::Flag(self.eval(&args[0])?.is_none()),
            Function::IsNumeric => Value::Flag(
                self.eval(&args[0])?
                    .is_some_and(|value| number(&value).is_ok()),
            ),
            Function::CStr => Value::Text(
                self.eval(&args[0])?
                    .as_ref()
                    .map_or_else(String::new, string),
            ),
            Function::CBool => Value::Flag(flag(&argument(0)?)?),
            Function::CDbl => numeric(numeric_arg(0)?)?,
            Function::CInt | Function::CLng => {
                let n = whole_arg(0)?;
                let n = if function == Function::CInt {
                    i32::from(i16::try_from(n).map_err(|_| ())?)
                } else {
                    i32::try_from(n).map_err(|_| ())?
                };
                numeric(f64::from(n))?
            }
            Function::CDate => Value::Date(date_arg(0)?),
            Function::Abs => numeric(numeric_arg(0)?.abs())?,
            Function::Int => numeric(numeric_arg(0)?.floor())?,
            Function::Fix => numeric(numeric_arg(0)?.trunc())?,
            Function::Round => {
                let places = if args.len() == 2 { whole_arg(1)? } else { 0 };
                if !(0..=15).contains(&places) {
                    return Err(());
                }
                let scale = 10_f64.powi(places as i32);
                numeric((numeric_arg(0)? * scale).round_ties_even() / scale)?
            }
            Function::Sgn => {
                numeric(f64::from(numeric_arg(0)?.partial_cmp(&0.0).ok_or(())? as i8))?
            }
            Function::Sqr => numeric(numeric_arg(0)?.sqrt())?,
            Function::Len => numeric(text_arg(0)?.chars().count() as f64)?,
            Function::LCase => Value::Text(text_arg(0)?.to_lowercase()),
            Function::UCase => Value::Text(text_arg(0)?.to_uppercase()),
            Function::Trim => Value::Text(text_arg(0)?.trim().to_owned()),
            Function::Left | Function::Right | Function::Mid => {
                let text = text_arg(0)?;
                let count = text.chars().count();
                let offset = usize::try_from(whole_arg(1)?).map_err(|_| ())?;
                let (skip, take) = match function {
                    Function::Left => (0, offset),
                    Function::Right => (count.saturating_sub(offset), offset),
                    _ if offset == 0 => return Err(()),
                    _ => (
                        offset - 1,
                        if args.len() == 3 {
                            usize::try_from(whole_arg(2)?).map_err(|_| ())?
                        } else {
                            count
                        },
                    ),
                };
                Value::Text(text.chars().skip(skip).take(take).collect())
            }
            Function::Date => {
                Value::Date(self.now.ok_or(())?.date().and_hms_opt(0, 0, 0).ok_or(())?)
            }
            Function::Now => Value::Date(self.now.ok_or(())?),
            Function::DateAdd => Value::Date(add_date(&text_arg(0)?, whole_arg(1)?, date_arg(2)?)?),
            Function::DateDiff => {
                numeric(date_diff(&text_arg(0)?, date_arg(1)?, date_arg(2)?)? as f64)?
            }
            Function::DateSerial => {
                let first =
                    NaiveDate::from_ymd_opt(i32::try_from(whole_arg(0)?).map_err(|_| ())?, 1, 1)
                        .and_then(|day| day.and_hms_opt(0, 0, 0))
                        .ok_or(())?;
                let month = whole_arg(1)?.checked_sub(1).ok_or(())?;
                let day = whole_arg(2)?.checked_sub(1).ok_or(())?;
                Value::Date(add_date("d", day, add_date("m", month, first)?)?)
            }
            Function::Day => numeric(f64::from(date_arg(0)?.day()))?,
            Function::Month => numeric(f64::from(date_arg(0)?.month()))?,
            Function::Year => numeric(f64::from(date_arg(0)?.year()))?,
            Function::ProjDurValue => numeric(duration_input(&argument(0)?)?.0)?,
            Function::ProjDurConv => {
                let (minutes, basis) = duration_input(&argument(0)?)?;
                let basis = if args.len() == 2 {
                    match whole_arg(1)? {
                        unit @ (3..=12 | 35..=44) if unit % 2 == 0 => DurationBasis::Elapsed,
                        3..=12 | 35..=44 => DurationBasis::Working,
                        _ => return Err(()),
                    }
                } else {
                    basis
                };
                Value::Duration(minutes, basis)
            }
            Function::ProjDateDiff | Function::ProjDateAdd | Function::ProjDateSub => {
                let calendar = (args.len() == 3).then(|| text_arg(2)).transpose()?;
                self.calendar_date(function, date_arg(0)?, &argument(1)?, calendar.as_deref())?
            }
        };
        Ok(Some(value))
    }

    fn calendar_date(
        &self,
        function: Function,
        first: NaiveDateTime,
        second: &Value,
        named: Option<&str>,
    ) -> Result<Value> {
        if !crate::rules::valid_minute(first) {
            return Err(());
        }
        let (task, resource) = if let Some(name) = named.filter(|name| !name.trim().is_empty()) {
            let name = self
                .plan
                .resources
                .calendars
                .keys()
                .find(|key| key.eq_ignore_ascii_case(name))
                .cloned();
            let mut task = TaskResources::default();
            task.planning.calendar = Some(name.ok_or(())?);
            (Cow::Owned(task), None)
        } else {
            match self.scope {
                FieldScope::Task => {
                    let mut task = TaskResources::default();
                    task.planning.calendar = self
                        .plan
                        .resources
                        .tasks
                        .get(&TaskId(self.row))
                        .and_then(|settings| settings.planning.calendar.clone());
                    (Cow::Owned(task), None)
                }
                FieldScope::Resource => (
                    Cow::Borrowed(self.default_task),
                    self.plan.resources.pool.get(&ResourceId(self.row)),
                ),
            }
        };
        if function == Function::ProjDateDiff {
            let second = date(second)?;
            if !crate::rules::valid_minute(second) {
                return Err(());
            }
            let calendar = Timetable::from_epoch(self.plan, first.min(second).date());
            let start = calendar.minute(first);
            let end = calendar.minute(second);
            let minutes = calendar
                .work_between_on(start.min(end), start.max(end), Some(&task), resource)
                .map_err(|_| ())? as f64;
            return numeric(if start <= end { minutes } else { -minutes });
        }
        let (minutes, basis) = duration_input(second)?;
        let minutes = whole(minutes)?;
        if minutes.unsigned_abs() > crate::work::MAX_WORK_DAYS * crate::MINUTES_PER_DAY {
            return Err(());
        }
        let minutes = if function == Function::ProjDateAdd {
            minutes
        } else {
            -minutes
        };
        let finish = if basis == DurationBasis::Elapsed {
            add_date("n", minutes, first)?
        } else {
            let epoch = if minutes < 0 {
                NaiveDate::from_ymd_opt(1, 1, 1).ok_or(())?
            } else {
                first.date()
            };
            let calendar = Timetable::from_epoch(self.plan, epoch);
            let finish = calendar
                .shift_on(calendar.minute(first), minutes, Some(&task), resource)
                .map_err(|_| ())?;
            calendar.point(finish).map_err(|_| ())?.datetime()
        };
        Ok(Value::Date(finish))
    }
}

fn number(value: &Value) -> Result<f64> {
    match value {
        Value::Text(text) => text
            .trim()
            .parse()
            .ok()
            .filter(|n: &f64| n.is_finite())
            .ok_or(()),
        Value::Number(number) | Value::Duration(number, _) => Ok(*number),
        Value::Flag(flag) => Ok(if *flag { -1.0 } else { 0.0 }),
        Value::Cost(cents) => Ok(*cents as f64 / 100.0),
        Value::Date(_) => Err(()),
    }
}

fn numeric(value: f64) -> Result<Value> {
    value.is_finite().then_some(Value::Number(value)).ok_or(())
}

fn whole(value: f64) -> Result<i64> {
    let value = value.round_ties_even();
    if value >= i64::MIN as f64 && value < -(i64::MIN as f64) {
        Ok(value as i64)
    } else {
        Err(())
    }
}

fn string(value: &Value) -> String {
    match value {
        Value::Text(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Flag(flag) => if *flag { "True" } else { "False" }.into(),
        Value::Date(at) => CustomValue::Date(*at).to_string(),
        Value::Cost(cents) => CustomValue::Cost(*cents).to_string(),
        Value::Duration(minutes, basis) => whole(*minutes)
            .and_then(|minutes| duration(minutes, *basis))
            .map_or_else(|_| minutes.to_string(), |duration| duration.to_string()),
    }
}

fn flag(value: &Value) -> Result<bool> {
    match value {
        Value::Flag(value) => Ok(*value),
        Value::Text(text) if text.eq_ignore_ascii_case("true") => Ok(true),
        Value::Text(text) if text.eq_ignore_ascii_case("false") => Ok(false),
        _ => Ok(number(value)? != 0.0),
    }
}

fn date(value: &Value) -> Result<NaiveDateTime> {
    match value {
        Value::Date(at) => Ok(*at),
        Value::Text(text) => super::super::parse_date(text).ok_or(()),
        _ => Err(()),
    }
}

fn duration(minutes: i64, basis: DurationBasis) -> Result<TaskDuration> {
    Ok(TaskDuration {
        estimated: None,
        basis,
        length: WorkDuration::from_minutes(u64::try_from(minutes).map_err(|_| ())?),
    })
}

fn duration_input(value: &Value) -> Result<(f64, DurationBasis)> {
    match value {
        Value::Duration(minutes, basis) => Ok((*minutes, *basis)),
        Value::Text(text) => {
            let (sign, text) = match text.trim().strip_prefix('-') {
                Some(text) => (-1.0, text),
                None => (1.0, text.as_str()),
            };
            let duration: TaskDuration = text.parse().map_err(|_| ())?;
            Ok((sign * duration.length.minutes() as f64, duration.basis))
        }
        _ => Ok((number(value)?, DurationBasis::Working)),
    }
}

fn convert(value: Value, kind: FieldKind) -> Result<CustomValue> {
    let converted = match kind {
        FieldKind::Text => CustomValue::Text(string(&value)),
        FieldKind::Number => CustomValue::Number(number(&value)?.to_string()),
        FieldKind::Cost => CustomValue::Cost(match value {
            Value::Cost(cents) => cents,
            value => whole(number(&value)? * 100.0)?,
        }),
        FieldKind::Flag => CustomValue::Flag(flag(&value)?),
        FieldKind::Date | FieldKind::Start | FieldKind::Finish => CustomValue::Date(date(&value)?),
        FieldKind::Duration => {
            let (minutes, basis) = duration_input(&value)?;
            CustomValue::Duration(duration(whole(minutes)?, basis)?)
        }
    };
    converted.valid_for(kind).then_some(converted).ok_or(())
}

fn binary(operator: Binary, left: &Value, right: &Value) -> Result<Value> {
    Ok(match operator {
        Binary::Equal
        | Binary::NotEqual
        | Binary::Less
        | Binary::LessEqual
        | Binary::Greater
        | Binary::GreaterEqual => {
            let comparison = match (left, right) {
                (Value::Text(left), Value::Text(right)) => {
                    left.to_lowercase().cmp(&right.to_lowercase())
                }
                (Value::Flag(left), Value::Flag(right)) => left.cmp(right),
                (Value::Cost(left), Value::Cost(right)) => left.cmp(right),
                (Value::Date(left), right) => left.cmp(&date(right)?),
                (left, Value::Date(right)) => date(left)?.cmp(right),
                _ => number(left)?.partial_cmp(&number(right)?).ok_or(())?,
            };
            Value::Flag(match operator {
                Binary::Equal => comparison == Ordering::Equal,
                Binary::NotEqual => comparison != Ordering::Equal,
                Binary::Less => comparison == Ordering::Less,
                Binary::LessEqual => comparison != Ordering::Greater,
                Binary::Greater => comparison == Ordering::Greater,
                _ => comparison != Ordering::Less,
            })
        }
        Binary::And => Value::Flag(flag(left)? & flag(right)?),
        Binary::Or => Value::Flag(flag(left)? | flag(right)?),
        Binary::Xor => Value::Flag(flag(left)? ^ flag(right)?),
        Binary::Subtract if matches!((left, right), (Value::Date(_), Value::Date(_))) => {
            numeric((date(left)? - date(right)?).num_minutes() as f64 / 1440.0)?
        }
        Binary::Add | Binary::Subtract if matches!(left, Value::Date(_)) => {
            let minutes = number(right)?
                * if operator == Binary::Add {
                    1440.0
                } else {
                    -1440.0
                };
            Value::Date(add_date("n", whole(minutes)?, date(left)?)?)
        }
        Binary::Add if matches!(right, Value::Date(_)) => {
            Value::Date(add_date("n", whole(number(left)? * 1440.0)?, date(right)?)?)
        }
        Binary::Add if matches!((left, right), (Value::Text(_), Value::Text(_))) => {
            Value::Text(format!("{}{}", string(left), string(right)))
        }
        _ => {
            let l = number(left)?;
            let r = number(right)?;
            let result = match operator {
                Binary::Add => l + r,
                Binary::Subtract => l - r,
                Binary::Multiply => l * r,
                Binary::Divide => l / r,
                Binary::Mod => (whole(l)? as f64) % (whole(r)? as f64),
                Binary::Power => l.powf(r),
                _ => return Err(()),
            };
            let duration_basis = match (operator, left, right) {
                (Binary::Add | Binary::Subtract, Value::Duration(_, a), Value::Duration(_, b))
                    if a == b =>
                {
                    Some(*a)
                }
                (Binary::Multiply | Binary::Divide, Value::Duration(_, a), Value::Number(_))
                | (Binary::Multiply, Value::Number(_), Value::Duration(_, a)) => Some(*a),
                _ => None,
            };
            if let Some(basis) = duration_basis {
                if !result.is_finite() {
                    return Err(());
                }
                Value::Duration(result, basis)
            } else {
                numeric(result)?
            }
        }
    })
}

fn add_date(interval: &str, count: i64, date: NaiveDateTime) -> Result<NaiveDateTime> {
    let months = match interval.to_ascii_lowercase().as_str() {
        "m" => count,
        "q" => count.checked_mul(3).ok_or(())?,
        "yyyy" => count.checked_mul(12).ok_or(())?,
        unit => {
            let scale = match unit {
                "n" => 1,
                "h" => 60,
                "d" | "y" | "w" => 1440,
                "ww" => 10_080,
                _ => return Err(()),
            };
            return date
                .checked_add_signed(
                    TimeDelta::try_minutes(count.checked_mul(scale).ok_or(())?).ok_or(())?,
                )
                .ok_or(());
        }
    };
    let amount = Months::new(u32::try_from(months.unsigned_abs()).map_err(|_| ())?);
    if months < 0 {
        date.checked_sub_months(amount).ok_or(())
    } else {
        date.checked_add_months(amount).ok_or(())
    }
}

fn date_diff(interval: &str, from: NaiveDateTime, to: NaiveDateTime) -> Result<i64> {
    let elapsed = |seconds: i64| {
        to.and_utc().timestamp().div_euclid(seconds)
            - from.and_utc().timestamp().div_euclid(seconds)
    };
    let year = |date: NaiveDateTime| i64::from(date.year());
    let month = |date: NaiveDateTime| i64::from(date.month0());
    let week = |date: NaiveDateTime| i64::from(date.date().num_days_from_ce()).div_euclid(7);
    Ok(match interval.to_ascii_lowercase().as_str() {
        "n" => elapsed(60),
        "h" => elapsed(3600),
        "d" | "y" => elapsed(86_400),
        "w" => (to.date() - from.date()).num_days() / 7,
        "ww" => week(to) - week(from),
        "m" => (year(to) - year(from)) * 12 + month(to) - month(from),
        "q" => (year(to) - year(from)) * 4 + month(to) / 3 - month(from) / 3,
        "yyyy" => year(to) - year(from),
        _ => return Err(()),
    })
}
