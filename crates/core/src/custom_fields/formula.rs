mod evaluator;
mod parser;

use super::rollup;
use crate::{
    CustomFieldId, CustomValue, FieldScope, IndicatorField, Plan, PlanError, Schedule,
    TaskResources,
};
use chrono::{Local, Timelike};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FieldFormula {
    pub expression: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub summary: bool,
}

impl FieldFormula {
    pub fn functions() -> impl Iterator<Item = &'static str> {
        Function::NAMES.iter().map(|&(label, _)| label)
    }

    /// Bind aliases to numbered field names so renaming a column preserves its references.
    pub fn bind(&mut self, plan: &Plan, field: CustomFieldId) -> Result<(), String> {
        let scope = field.spec().ok_or("Unknown custom field.")?.scope;
        let (_, expression) = parser::parse(plan, scope, &self.expression)?;
        self.expression = expression;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug)]
enum Reference {
    Custom(CustomFieldId),
    Schedule(IndicatorField),
}

impl Reference {
    fn name(self) -> String {
        match self {
            Self::Custom(id) => id.spec().expect("resolved field").name(),
            Self::Schedule(field) => field.label().to_owned(),
        }
    }
}

#[derive(Debug)]
enum Expression {
    Value(CustomValue),
    Field(Reference),
    Unary(Unary, Box<Self>),
    Binary(Binary, Box<Self>, Box<Self>),
    Call(Function, Vec<Self>),
}

impl Expression {
    fn dependencies(&self, fields: &mut BTreeSet<CustomFieldId>) {
        match self {
            Self::Field(Reference::Custom(id)) => {
                fields.insert(*id);
            }
            Self::Unary(_, value) => value.dependencies(fields),
            Self::Binary(_, left, right) => {
                left.dependencies(fields);
                right.dependencies(fields);
            }
            Self::Call(_, values) => {
                for value in values {
                    value.dependencies(fields);
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Unary {
    Plus,
    Negate,
    Not,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Binary {
    Add,
    Subtract,
    Multiply,
    Divide,
    Mod,
    Power,
    Concat,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    And,
    Or,
    Xor,
}

impl Binary {
    fn precedence(self) -> (u8, u8) {
        let left = match self {
            Self::Xor => 1,
            Self::Or => 2,
            Self::And => 3,
            Self::Equal
            | Self::NotEqual
            | Self::Less
            | Self::LessEqual
            | Self::Greater
            | Self::GreaterEqual => 5,
            Self::Concat => 6,
            Self::Add | Self::Subtract => 7,
            Self::Mod => 8,
            Self::Multiply | Self::Divide => 9,
            Self::Power => 11,
        };
        (left, left + u8::from(self != Self::Power))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Function {
    IIf,
    Switch,
    Choose,
    IsNull,
    IsNumeric,
    CStr,
    CBool,
    CDbl,
    CInt,
    CLng,
    CDate,
    Abs,
    Int,
    Fix,
    Round,
    Sgn,
    Sqr,
    Len,
    LCase,
    UCase,
    Trim,
    Left,
    Right,
    Mid,
    Date,
    Now,
    DateAdd,
    DateDiff,
    DateSerial,
    Day,
    Month,
    Year,
    ProjDateDiff,
    ProjDateAdd,
    ProjDateSub,
    ProjDurValue,
    ProjDurConv,
}

impl Function {
    const NAMES: &'static [(&'static str, Self)] = &[
        ("Abs", Self::Abs),
        ("CBool", Self::CBool),
        ("CDate", Self::CDate),
        ("CDbl", Self::CDbl),
        ("CInt", Self::CInt),
        ("CLng", Self::CLng),
        ("CStr", Self::CStr),
        ("Choose", Self::Choose),
        ("Date", Self::Date),
        ("DateAdd", Self::DateAdd),
        ("DateDiff", Self::DateDiff),
        ("DateSerial", Self::DateSerial),
        ("Day", Self::Day),
        ("Fix", Self::Fix),
        ("IIf", Self::IIf),
        ("Int", Self::Int),
        ("IsNull", Self::IsNull),
        ("IsNumeric", Self::IsNumeric),
        ("LCase", Self::LCase),
        ("Left", Self::Left),
        ("Len", Self::Len),
        ("Mid", Self::Mid),
        ("Month", Self::Month),
        ("Now", Self::Now),
        ("ProjDateAdd", Self::ProjDateAdd),
        ("ProjDateDiff", Self::ProjDateDiff),
        ("ProjDateSub", Self::ProjDateSub),
        ("ProjDateValue", Self::CDate),
        ("ProjDurConv", Self::ProjDurConv),
        ("ProjDurValue", Self::ProjDurValue),
        ("Right", Self::Right),
        ("Round", Self::Round),
        ("Sgn", Self::Sgn),
        ("Sqr", Self::Sqr),
        ("Switch", Self::Switch),
        ("Trim", Self::Trim),
        ("UCase", Self::UCase),
        ("Year", Self::Year),
    ];

    fn named(name: &str) -> Option<Self> {
        Self::NAMES
            .iter()
            .find_map(|&(label, function)| label.eq_ignore_ascii_case(name).then_some(function))
    }

    fn accepts(self, args: usize) -> bool {
        match self {
            Self::IIf | Self::DateAdd | Self::DateDiff | Self::DateSerial => args == 3,
            Self::Switch => args > 0 && args.is_multiple_of(2),
            Self::Choose => args >= 2,
            Self::Left | Self::Right => args == 2,
            Self::Mid | Self::ProjDateDiff | Self::ProjDateAdd | Self::ProjDateSub => {
                (2..=3).contains(&args)
            }
            Self::Round | Self::ProjDurConv => (1..=2).contains(&args),
            Self::Date | Self::Now => args == 0,
            _ => args == 1,
        }
    }
}

pub(crate) struct Formulas {
    // Each expression follows any calculated fields it references.
    ordered: Vec<(CustomFieldId, Option<Expression>)>,
}

impl Formulas {
    pub(crate) fn compile(plan: &Plan) -> Result<Self, PlanError> {
        let mut pending = BTreeMap::new();
        for (&id, field) in &plan.custom_fields {
            let expr = field
                .definition
                .formula
                .as_ref()
                .map(|formula| {
                    let spec = id.spec().expect("validated field ID");
                    parser::parse(plan, spec.scope, &formula.expression)
                        .map(|(expression, _)| expression)
                        .map_err(|error| {
                            PlanError::Invalid(format!(
                                "{} formula. {error}",
                                field.definition.name
                            ))
                        })
                })
                .transpose()?;
            if expr.is_some() || !field.definition.rollup.is_none() {
                let mut dependencies = BTreeSet::new();
                if let Some(expr) = &expr {
                    expr.dependencies(&mut dependencies);
                }
                pending.insert(id, (expr, dependencies));
            }
        }
        let mut ordered = Vec::with_capacity(pending.len());
        while !pending.is_empty() {
            let ready: Vec<_> = pending
                .iter()
                .filter(|(_, (_, dependencies))| {
                    dependencies.iter().all(|id| !pending.contains_key(id))
                })
                .map(|(&id, _)| id)
                .collect();
            if ready.is_empty() {
                let names = pending
                    .keys()
                    .map(|id| plan.custom_fields[id].definition.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(PlanError::Invalid(format!(
                    "Circular custom field formulas: {names}."
                )));
            }
            for id in ready {
                let (expr, _) = pending.remove(&id).expect("ready field");
                ordered.push((id, expr));
            }
        }
        Ok(Self { ordered })
    }

    pub(crate) fn calculate(self, plan: &Plan, schedule: &mut Schedule, parents: &[Option<usize>]) {
        let now = Local::now()
            .naive_local()
            .with_second(0)
            .and_then(|time| time.with_nanosecond(0));
        let default_task = TaskResources::default();
        for (id, expression) in self.ordered {
            let spec = id.spec().expect("validated field ID");
            let definition = &plan.custom_fields[&id].definition;
            let mut values = BTreeMap::new();
            if let Some(expression) = expression {
                let summary = definition
                    .formula
                    .as_ref()
                    .is_some_and(|formula| formula.summary);
                let evaluate = |row, task_index| {
                    evaluator::Cell {
                        plan,
                        schedule,
                        now,
                        scope: spec.scope,
                        row,
                        task_index,
                        default_task: &default_task,
                    }
                    .result(&expression, spec.kind)
                };
                match spec.scope {
                    FieldScope::Task => {
                        if summary {
                            values.insert(0, evaluate(0, None));
                        }
                        for (index, task) in plan.tasks.iter().enumerate() {
                            if summary || !plan.is_summary(index) {
                                values.insert(task.id.0, evaluate(task.id.0, Some(index)));
                            }
                        }
                    }
                    FieldScope::Resource => {
                        for id in plan.resources.pool.keys() {
                            values.insert(id.0, evaluate(id.0, None));
                        }
                    }
                }
            }
            if !definition.rollup.is_none() {
                rollup::calculate(plan, &schedule.rows, parents, id, &mut values);
            }
            schedule.custom_calculations.insert(id, values);
        }
    }
}
