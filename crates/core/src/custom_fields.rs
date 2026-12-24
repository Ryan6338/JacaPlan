mod formula;
pub use formula::FieldFormula;
pub(crate) use formula::Formulas;
mod indicators;
pub use indicators::{
    FieldIndicators, IndicatorField, IndicatorIcon, IndicatorOperand, IndicatorRule, IndicatorTest,
};
mod rollup;
pub use rollup::{CalculatedField, FieldRollup};

use crate::{MAX_MONEY, Plan, PlanError, ResourceId, TaskDuration, TaskId};
use chrono::{NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt,
};

mod slots;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(transparent)]
pub struct CustomFieldId(pub u32);

impl fmt::Display for CustomFieldId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldScope {
    #[default]
    Task,
    Resource,
}

impl FieldScope {
    pub fn label(self) -> &'static str {
        match self {
            Self::Task => "Task",
            Self::Resource => "Resource",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    #[default]
    Text,
    Number,
    Flag,
    Date,
    Duration,
    Cost,
    Start,
    Finish,
}

impl FieldKind {
    pub const ALL: [Self; 8] = [
        Self::Text,
        Self::Number,
        Self::Flag,
        Self::Date,
        Self::Duration,
        Self::Cost,
        Self::Start,
        Self::Finish,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Number => "Number",
            Self::Flag => "Flag",
            Self::Date => "Date",
            Self::Duration => "Duration",
            Self::Cost => "Cost",
            Self::Start => "Start",
            Self::Finish => "Finish",
        }
    }

    /// Parse a cell's editable representation. A blank cell uses the field's default.
    pub fn parse(self, text: &str) -> Result<Option<CustomValue>, String> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let value = match self {
            Self::Text => CustomValue::Text(text.to_owned()),
            Self::Number => {
                let value = trimmed
                    .parse::<f64>()
                    .ok()
                    .filter(|number| number.is_finite())
                    .ok_or("Enter a finite number.")?;
                CustomValue::Number(value.to_string())
            }
            Self::Flag => CustomValue::Flag(match trimmed.to_ascii_lowercase().as_str() {
                "yes" | "true" | "1" => true,
                "no" | "false" | "0" => false,
                _ => return Err("Enter Yes or No.".into()),
            }),
            Self::Date | Self::Start | Self::Finish => {
                let at = parse_date(trimmed)
                    .ok_or("Enter a date or date and time in YYYY-MM-DD format.")?;
                CustomValue::Date(at)
            }
            Self::Duration => CustomValue::Duration(
                trimmed
                    .parse()
                    .map_err(|_| "Enter a duration such as 2h, 3d, or 1ed.")?,
            ),
            Self::Cost => CustomValue::Cost(
                cost_cents(trimmed).ok_or("Enter a cost with at most two decimal places.")?,
            ),
        };
        if !value.valid_for(self) {
            return Err(format!("{} is outside the supported range.", self.label()));
        }
        Ok(Some(value))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FieldSpec {
    pub scope: FieldScope,
    pub kind: FieldKind,
    pub slot: u8,
}

impl FieldSpec {
    pub fn name(self) -> String {
        format!("{}{}", self.kind.label(), self.slot)
    }
}

impl CustomFieldId {
    pub fn spec(self) -> Option<FieldSpec> {
        slots::spec(self)
    }

    pub fn slot(scope: FieldScope, kind: FieldKind, slot: u8) -> Option<Self> {
        slots::ids(scope, kind)
            .get(usize::from(slot.checked_sub(1)?))
            .copied()
            .map(Self)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum CustomValue {
    Text(String),
    Number(String),
    Flag(bool),
    Date(NaiveDateTime),
    Duration(TaskDuration),
    /// Signed minor currency units.
    Cost(i64),
}

impl CustomValue {
    pub fn valid_for(&self, kind: FieldKind) -> bool {
        match (self, kind) {
            (Self::Text(value), FieldKind::Text) => {
                !value.trim().is_empty() && value.chars().count() <= 255
            }
            (Self::Number(value), FieldKind::Number) => value
                .parse::<f64>()
                .ok()
                .is_some_and(|number| number.is_finite() && number.to_string() == *value),
            (Self::Flag(_), FieldKind::Flag) => true,
            (Self::Date(at), FieldKind::Date | FieldKind::Start | FieldKind::Finish) => {
                crate::rules::valid_minute(*at)
            }
            (Self::Duration(value), FieldKind::Duration) => {
                value.length.minutes() <= crate::work::MAX_WORK_DAYS * crate::MINUTES_PER_DAY
            }
            (Self::Cost(value), FieldKind::Cost) => value.unsigned_abs() <= MAX_MONEY,
            _ => false,
        }
    }
}

impl fmt::Display for CustomValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(value) | Self::Number(value) => f.write_str(value),
            Self::Flag(value) => f.write_str(if *value { "Yes" } else { "No" }),
            Self::Date(value) => value.format("%Y-%m-%d %H:%M").fmt(f),
            Self::Duration(value) => value.fmt(f),
            Self::Cost(cents) => {
                let sign = if *cents < 0 { "-" } else { "" };
                let amount = cents.unsigned_abs();
                write!(f, "{sign}{}", crate::display_minor_units(amount.into()))
            }
        }
    }
}

fn parse_date(text: &str) -> Option<NaiveDateTime> {
    text.parse()
        .ok()
        .or_else(|| NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").ok())
        .or_else(|| NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M").ok())
        .or_else(|| text.parse::<NaiveDate>().ok()?.and_hms_opt(0, 0, 0))
}

fn cost_cents(text: &str) -> Option<i64> {
    let (negative, text) = if let Some(text) = text.strip_prefix('-') {
        (true, text)
    } else {
        (false, text.strip_prefix('+').unwrap_or(text))
    };
    let (whole, part) = text.split_once('.').unwrap_or((text, ""));
    if (whole.is_empty() && part.is_empty())
        || part.len() > 2
        || !whole
            .bytes()
            .chain(part.bytes())
            .all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let whole = if whole.is_empty() {
        0
    } else {
        whole.parse::<i64>().ok()?
    };
    let part = match part.len() {
        0 => 0,
        1 => part.parse::<i64>().ok()? * 10,
        _ => part.parse().ok()?,
    };
    let cents = whole.checked_mul(100)?.checked_add(part)?;
    Some(if negative { -cents } else { cents })
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct FieldDefinition {
    pub name: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lookup: Vec<CustomValue>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub restricted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<CustomValue>,
    #[serde(skip_serializing_if = "FieldRollup::is_none")]
    pub rollup: FieldRollup,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub indicators: Option<FieldIndicators>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formula: Option<FieldFormula>,
}

impl FieldDefinition {
    pub fn allows(&self, value: &CustomValue) -> bool {
        !self.restricted || self.lookup.contains(value)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct CustomField {
    pub definition: FieldDefinition,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<u32, CustomValue>,
}

impl CustomField {
    pub fn value(&self, row: u32) -> Option<&CustomValue> {
        self.values.get(&row).or(self.definition.default.as_ref())
    }
}

impl Plan {
    pub fn available_custom_field(
        &self,
        scope: FieldScope,
        kind: FieldKind,
    ) -> Option<CustomFieldId> {
        slots::ids(scope, kind)
            .iter()
            .copied()
            .map(CustomFieldId)
            .find(|id| !self.custom_fields.contains_key(id))
    }

    pub fn custom_fields_for(
        &self,
        scope: FieldScope,
    ) -> impl Iterator<Item = (CustomFieldId, &CustomField)> {
        self.custom_fields.iter().filter_map(move |(&id, field)| {
            id.spec()
                .is_some_and(|spec| spec.scope == scope)
                .then_some((id, field))
        })
    }

    pub fn custom_value(&self, id: CustomFieldId, row: u32) -> Option<&CustomValue> {
        self.custom_fields.get(&id)?.value(row)
    }

    pub fn parse_custom_value(
        &self,
        id: CustomFieldId,
        text: &str,
    ) -> Result<Option<CustomValue>, String> {
        let field = self
            .custom_fields
            .get(&id)
            .ok_or("The custom field no longer exists.")?;
        let kind = id.spec().ok_or("Unknown custom field.")?.kind;
        let value = kind.parse(text)?;
        if value
            .as_ref()
            .is_some_and(|value| !field.definition.allows(value))
        {
            return Err(format!(
                "Choose one of the lookup values for {}.",
                field.definition.name
            ));
        }
        Ok(value)
    }

    pub(crate) fn remove_custom_values(
        &mut self,
        scope: FieldScope,
        mut remove: impl FnMut(u32) -> bool,
    ) {
        for (&id, field) in &mut self.custom_fields {
            if id.spec().is_some_and(|spec| spec.scope == scope) {
                field.values.retain(|&row, _| !remove(row));
            }
        }
    }
}

pub(crate) fn validate(plan: &Plan, tasks: &HashMap<TaskId, usize>) -> Result<(), PlanError> {
    for (&id, field) in &plan.custom_fields {
        let spec = id
            .spec()
            .ok_or_else(|| PlanError::Invalid(format!("Unknown custom field #{id}")))?;
        let def = &field.definition;
        if let Some(indicators) = &def.indicators {
            indicators.validate(spec.scope, spec.kind, &def.name)?;
        }
        if let Some(formula) = &def.formula {
            if !def.lookup.is_empty() || def.default.is_some() || def.restricted {
                return Err(PlanError::Invalid(format!(
                    "{} must use either a formula or lookup values and defaults.",
                    def.name
                )));
            }
            if formula.summary && (spec.scope == FieldScope::Resource || !def.rollup.is_none()) {
                return Err(PlanError::Invalid(format!(
                    "{} must use a single summary calculation.",
                    def.name
                )));
            }
        }
        if !def.rollup.supports(spec.kind)
            || spec.scope == FieldScope::Resource && !def.rollup.is_none()
        {
            return Err(PlanError::Invalid(format!(
                "{} does not support that summary calculation.",
                def.name
            )));
        }
        let valid_row = |row| match spec.scope {
            FieldScope::Task => row == 0 || tasks.contains_key(&TaskId(row)),
            FieldScope::Resource => plan.resources.pool.contains_key(&ResourceId(row)),
        };
        let mut unique = BTreeSet::new();
        if def.name.trim().is_empty() || def.name.chars().count() > 255 {
            return Err(PlanError::Invalid(
                "Enter a custom field name of 1 to 255 characters.".into(),
            ));
        }
        if (def.restricted && def.lookup.is_empty())
            || def
                .lookup
                .iter()
                .any(|value| !value.valid_for(spec.kind) || !unique.insert(value.to_string()))
            || def
                .default
                .as_ref()
                .is_some_and(|value| !value.valid_for(spec.kind) || !def.allows(value))
            || field.values.iter().any(|(&row, value)| {
                !valid_row(row) || !value.valid_for(spec.kind) || !def.allows(value)
            })
        {
            return Err(PlanError::Invalid(format!(
                "{} has a duplicate lookup entry, invalid default, or unsupported value.",
                def.name
            )));
        }
    }
    let views = plan
        .gantt_views
        .values()
        .map(|view| (&view.custom_columns, &view.task_columns));
    let presets = plan
        .gantt_column_presets
        .iter()
        .flat_map(|presets| presets.values())
        .map(|preset| (&preset.custom_columns, &preset.task_columns));
    for (custom_columns, task_columns) in views.chain(presets) {
        let mut fields = BTreeSet::new();
        if custom_columns.iter().any(|column| {
            !fields.insert(column.field)
                || !plan.custom_fields.contains_key(&column.field)
                || column
                    .field
                    .spec()
                    .is_none_or(|spec| spec.scope != FieldScope::Task)
                || !(64..=1200).contains(&column.width)
        }) {
            return Err(PlanError::Invalid(
                "A saved view has an invalid custom column.".into(),
            ));
        }
        let mut task_fields = BTreeSet::new();
        if task_columns
            .iter()
            .any(|column| !task_fields.insert(column.field) || !(64..=1200).contains(&column.width))
        {
            return Err(PlanError::Invalid(
                "A saved view has an invalid task column.".into(),
            ));
        }
    }
    Ok(())
}
