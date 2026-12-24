use crate::{
    CustomFieldId, CustomValue, DurationBasis, FieldKind, FieldScope, Plan, Schedule, TaskDuration,
    TaskId, Timing, WorkDuration,
};
use serde::{Deserialize, Serialize};
use std::{cmp::Ordering, collections::BTreeMap};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldRollup {
    #[default]
    None,
    Maximum,
    Minimum,
    CountAll,
    Sum,
    Average,
    AverageFirstLevel,
    CountFirstLevel,
    CountNonSummaries,
}

impl FieldRollup {
    pub fn is_none(&self) -> bool {
        *self == Self::None
    }

    pub fn supports(self, kind: FieldKind) -> bool {
        match self {
            Self::None => true,
            Self::Maximum | Self::Minimum => kind != FieldKind::Text,
            Self::Sum | Self::Average | Self::AverageFirstLevel => {
                matches!(
                    kind,
                    FieldKind::Number | FieldKind::Cost | FieldKind::Duration
                )
            }
            Self::CountAll | Self::CountFirstLevel | Self::CountNonSummaries => {
                kind == FieldKind::Number
            }
        }
    }

    pub fn label(self, kind: FieldKind) -> &'static str {
        match self {
            Self::None => "None",
            Self::Maximum if kind == FieldKind::Flag => "Or",
            Self::Minimum if kind == FieldKind::Flag => "And",
            Self::Maximum => "Maximum",
            Self::Minimum => "Minimum",
            Self::CountAll => "Count all",
            Self::Sum => "Sum",
            Self::Average => "Average",
            Self::AverageFirstLevel => "Average, first sublevel",
            Self::CountFirstLevel => "Count, first sublevel",
            Self::CountNonSummaries => "Count, non-summaries",
        }
    }

    pub const ALL: [Self; 9] = [
        Self::None,
        Self::Maximum,
        Self::Minimum,
        Self::CountAll,
        Self::Sum,
        Self::Average,
        Self::AverageFirstLevel,
        Self::CountFirstLevel,
        Self::CountNonSummaries,
    ];
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CalculatedField {
    Empty,
    Value(CustomValue),
    OutOfRange,
}

impl Plan {
    pub fn is_calculated_custom_value(&self, field: CustomFieldId, row: u32) -> bool {
        let Some(entry) = self.custom_fields.get(&field) else {
            return false;
        };
        let definition = &entry.definition;
        if field
            .spec()
            .is_some_and(|spec| spec.scope == FieldScope::Resource)
        {
            return definition.formula.is_some();
        }
        let summary = row == 0
            || self
                .index(TaskId(row))
                .is_some_and(|index| self.is_summary(index));
        if summary {
            !definition.rollup.is_none()
                || definition
                    .formula
                    .as_ref()
                    .is_some_and(|formula| formula.summary)
        } else {
            definition.formula.is_some()
        }
    }
}

impl Schedule {
    pub fn calculated_custom_value(
        &self,
        field: CustomFieldId,
        row: u32,
    ) -> Option<&CalculatedField> {
        self.custom_calculations.get(&field)?.get(&row)
    }

    pub fn custom_value<'a>(
        &'a self,
        plan: &'a Plan,
        field: CustomFieldId,
        row: u32,
    ) -> Option<&'a CustomValue> {
        match self.calculated_custom_value(field, row) {
            Some(CalculatedField::Value(value)) => Some(value),
            Some(CalculatedField::Empty | CalculatedField::OutOfRange) => None,
            None => plan.custom_value(field, row),
        }
    }
}

#[derive(Default)]
struct Numbers {
    count: u32,
    sum: f64,
    mean: f64,
    integers: i128,
    duration_basis: Option<DurationBasis>,
    mixed_basis: bool,
}

impl Numbers {
    fn from_value(value: &CustomValue) -> Self {
        match *value {
            CustomValue::Number(ref value) => {
                let number: f64 = value.parse().expect("validated custom number");
                Self {
                    count: 1,
                    sum: number,
                    mean: number,
                    ..Self::default()
                }
            }
            CustomValue::Cost(value) => Self {
                count: 1,
                integers: i128::from(value),
                ..Self::default()
            },
            CustomValue::Duration(duration) => Self {
                count: 1,
                integers: i128::from(duration.length.minutes()),
                duration_basis: Some(duration.basis),
                ..Self::default()
            },
            _ => Self::default(),
        }
    }

    fn merge(&mut self, other: Self) {
        if other.count == 0 {
            return;
        }
        if self.count == 0 {
            *self = other;
            return;
        }
        let total = self.count + other.count;
        let portion = f64::from(other.count) / f64::from(total);
        self.mean = self.mean * (1.0 - portion) + other.mean * portion;
        self.count = total;
        self.integers += other.integers;
        self.sum += other.sum;
        self.mixed_basis |= other.mixed_basis || self.duration_basis != other.duration_basis;
    }

    fn result(&self, kind: FieldKind, mode: FieldRollup) -> CalculatedField {
        if self.count == 0 {
            return CalculatedField::Empty;
        }
        let sum = mode == FieldRollup::Sum;
        let whole = if sum {
            self.integers
        } else {
            let scale = i128::from(self.count);
            let absolute = self.integers.abs();
            ((absolute + scale / 2) / scale) * self.integers.signum()
        };
        let value = match kind {
            FieldKind::Number => Some(CustomValue::Number(
                if sum { self.sum } else { self.mean }.to_string(),
            )),
            FieldKind::Cost => i64::try_from(whole).ok().map(CustomValue::Cost),
            FieldKind::Duration => u64::try_from(whole).ok().map(|minutes| {
                CustomValue::Duration(TaskDuration {
                    estimated: None,
                    length: WorkDuration::from_minutes(minutes),
                    basis: if self.mixed_basis {
                        DurationBasis::Working
                    } else {
                        self.duration_basis.unwrap_or_default()
                    },
                })
            }),
            _ => None,
        };
        value
            .filter(|value| value.valid_for(kind))
            .map_or(CalculatedField::OutOfRange, CalculatedField::Value)
    }
}

impl CustomValue {
    pub fn compare(&self, other: &Self) -> Option<Ordering> {
        match (self, other) {
            (Self::Text(left), Self::Text(right)) => {
                Some(left.to_lowercase().cmp(&right.to_lowercase()))
            }
            (Self::Number(left), Self::Number(right)) => left
                .parse::<f64>()
                .ok()?
                .partial_cmp(&right.parse::<f64>().ok()?),
            (Self::Flag(left), Self::Flag(right)) => Some(left.cmp(right)),
            (Self::Date(left), Self::Date(right)) => Some(left.cmp(right)),
            (Self::Cost(left), Self::Cost(right)) => Some(left.cmp(right)),
            (Self::Duration(left), Self::Duration(right)) => Some(left.length.cmp(&right.length)),
            _ => None,
        }
    }
}

#[derive(Default)]
struct Bucket {
    children: u32,
    leaves: u32,
    descendants: u32,
    extreme: Option<CustomValue>,
    numbers: Numbers,
    overflow: bool,
}

impl Bucket {
    fn pick(&mut self, value: CustomValue, rollup: FieldRollup) {
        let wins = |current: &CustomValue| {
            let order = value.compare(current);
            match rollup {
                FieldRollup::Maximum => order == Some(Ordering::Greater),
                FieldRollup::Minimum => order == Some(Ordering::Less),
                _ => false,
            }
        };
        if self.extreme.as_ref().is_none_or(wins) {
            self.extreme = Some(value);
        }
    }

    fn contribute(
        &mut self,
        child: Self,
        value: &CalculatedField,
        summary: bool,
        rollup: FieldRollup,
    ) {
        self.children += 1;
        self.descendants += child.descendants + 1;
        self.leaves += if summary { child.leaves } else { 1 };
        match rollup {
            FieldRollup::Maximum | FieldRollup::Minimum => match value {
                CalculatedField::Value(value) => self.pick(value.clone(), rollup),
                CalculatedField::OutOfRange => self.overflow = true,
                CalculatedField::Empty => {}
            },
            FieldRollup::Sum | FieldRollup::Average if summary => {
                self.overflow |= child.overflow;
                self.numbers.merge(child.numbers);
            }
            FieldRollup::Sum | FieldRollup::Average | FieldRollup::AverageFirstLevel => match value
            {
                CalculatedField::Value(value) => self.numbers.merge(Numbers::from_value(value)),
                CalculatedField::OutOfRange => self.overflow = true,
                CalculatedField::Empty => {}
            },
            _ => {}
        }
    }

    fn result(&self, kind: FieldKind, rollup: FieldRollup) -> CalculatedField {
        match rollup {
            FieldRollup::None => CalculatedField::Empty,
            _ if self.overflow => CalculatedField::OutOfRange,
            FieldRollup::Maximum | FieldRollup::Minimum => self
                .extreme
                .clone()
                .map_or(CalculatedField::Empty, CalculatedField::Value),
            FieldRollup::CountAll => {
                CalculatedField::Value(CustomValue::Number(self.descendants.to_string()))
            }
            FieldRollup::CountFirstLevel => {
                CalculatedField::Value(CustomValue::Number(self.children.to_string()))
            }
            FieldRollup::CountNonSummaries => {
                CalculatedField::Value(CustomValue::Number(self.leaves.to_string()))
            }
            FieldRollup::Sum | FieldRollup::Average | FieldRollup::AverageFirstLevel => {
                self.numbers.result(kind, rollup)
            }
        }
    }
}

pub(crate) fn calculate(
    plan: &Plan,
    rows: &[Timing],
    parents: &[Option<usize>],
    id: CustomFieldId,
    values: &mut BTreeMap<u32, CalculatedField>,
) {
    let kind = id.spec().expect("validated custom field").kind;
    let field = &plan.custom_fields[&id];
    let rollup = field.definition.rollup;
    let mut buckets: Vec<Bucket> = (0..=rows.len()).map(|_| Bucket::default()).collect();
    for (index, timing) in rows.iter().enumerate().rev() {
        let summary = plan.is_summary(index);
        let row = timing.task.0;
        let bucket = std::mem::take(&mut buckets[index + 1]);
        let value = if summary {
            let result = bucket.result(kind, rollup);
            values.insert(row, result.clone());
            result
        } else {
            values.get(&row).cloned().unwrap_or_else(|| {
                field
                    .value(row)
                    .cloned()
                    .map_or(CalculatedField::Empty, CalculatedField::Value)
            })
        };
        if timing.active {
            let parent = parents[index].map_or(0, |parent| parent + 1);
            buckets[parent].contribute(bucket, &value, summary, rollup);
        }
    }
    values.insert(0, buckets[0].result(kind, rollup));
}
