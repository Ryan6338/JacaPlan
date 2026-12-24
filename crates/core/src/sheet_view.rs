use crate::{CustomFieldId, CustomValue, Plan, ResourceId, Schedule};
use chrono::{NaiveDate, TimeDelta};
use serde::{Deserialize, Serialize};
use std::{cmp::Ordering, collections::BTreeSet};

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SheetField {
    #[default]
    Name,
    Start,
    Finish,
    FinishVariance,
    Due,
    PercentComplete,
    Resources,
    Phase,
    ResourceType,
    ResourceGroup,
    Work,
    Custom(CustomFieldId),
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SheetComparison {
    #[default]
    Is,
    IsNot,
    Contains,
    AtLeast,
    AtMost,
    InNextDays,
    IsBlank,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct SheetCondition {
    pub field: SheetField,
    pub comparison: SheetComparison,
    pub operand: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SheetSort {
    pub field: SheetField,
    pub descending: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct SheetView {
    pub conditions: Vec<SheetCondition>,
    pub match_any: bool,
    pub sort: Vec<SheetSort>,
    pub group: Option<SheetField>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub then_group: Option<SheetField>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date_prompt: Option<SheetField>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub resource_order: Vec<ResourceId>,
}

enum Value {
    Text(String),
    Number(f64),
    Date(NaiveDate),
    Flag(bool),
}

impl Value {
    fn compare(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Text(left), Self::Text(right)) => left.to_lowercase().cmp(&right.to_lowercase()),
            (Self::Number(left), Self::Number(right)) => left.total_cmp(right),
            (Self::Date(left), Self::Date(right)) => left.cmp(right),
            (Self::Flag(left), Self::Flag(right)) => left.cmp(right),
            _ => Ordering::Equal,
        }
    }

    fn matches(&self, condition: &SheetCondition, today: NaiveDate) -> bool {
        let operand = condition.operand.trim();
        match condition.comparison {
            SheetComparison::Contains => {
                return matches!(self, Self::Text(value) if value.to_lowercase().contains(&operand.to_lowercase()));
            }
            SheetComparison::InNextDays => {
                return matches!(self, Self::Date(date) if operand.parse::<i64>().ok()
                    .and_then(TimeDelta::try_days)
                    .and_then(|interval| today.checked_add_signed(interval))
                    .is_some_and(|through| (today..=through).contains(date)));
            }
            SheetComparison::IsBlank => return false,
            _ => {}
        }
        let other = match self {
            Self::Text(_) => Some(Self::Text(operand.into())),
            Self::Number(_) => operand
                .parse::<f64>()
                .ok()
                .filter(|value| value.is_finite())
                .map(Self::Number),
            Self::Date(_) => NaiveDate::parse_from_str(operand, "%Y-%m-%d")
                .ok()
                .map(Self::Date),
            Self::Flag(_) => match operand.to_ascii_lowercase().as_str() {
                "true" | "yes" => Some(Self::Flag(true)),
                "false" | "no" => Some(Self::Flag(false)),
                _ => None,
            },
        };
        other.is_some_and(|other| {
            let order = self.compare(&other);
            match condition.comparison {
                SheetComparison::Is => order.is_eq(),
                SheetComparison::IsNot => order.is_ne(),
                SheetComparison::AtLeast => order.is_ge(),
                SheetComparison::AtMost => order.is_le(),
                _ => false,
            }
        })
    }

    fn label(&self) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Number(number) => number.to_string(),
            Self::Date(date) => date.to_string(),
            Self::Flag(flag) => if *flag { "Yes" } else { "No" }.into(),
        }
    }
}

impl From<&CustomValue> for Value {
    fn from(value: &CustomValue) -> Self {
        match value {
            CustomValue::Text(value) => Self::Text(value.clone()),
            CustomValue::Number(value) => Self::Number(value.parse().unwrap_or_default()),
            CustomValue::Flag(value) => Self::Flag(*value),
            CustomValue::Date(value) => Self::Date(value.date()),
            CustomValue::Duration(value) => Self::Number(value.length.minutes() as f64),
            CustomValue::Cost(value) => Self::Number(*value as f64),
        }
    }
}

impl SheetView {
    pub fn is_empty(&self) -> bool {
        !self.has_rules() && self.resource_order.is_empty()
    }

    pub fn has_rules(&self) -> bool {
        !self.conditions.is_empty()
            || !self.sort.is_empty()
            || self.group.is_some()
            || self.date_prompt.is_some()
    }

    pub fn grouping_fields(&self) -> impl Iterator<Item = SheetField> {
        self.group.into_iter().chain(
            self.then_group
                .filter(|field| self.group.is_some() && self.group != Some(*field)),
        )
    }

    fn includes(&self, today: NaiveDate, value: impl Fn(SheetField) -> Option<Value>) -> bool {
        let matches = |condition: &SheetCondition| {
            value(condition.field)
                .map_or(condition.comparison == SheetComparison::IsBlank, |value| {
                    value.matches(condition, today)
                })
        };
        if self.match_any && !self.conditions.is_empty() {
            self.conditions.iter().any(matches)
        } else {
            self.conditions.iter().all(matches)
        }
    }

    fn order<T: Copy>(&self, rows: &mut [T], value: impl Fn(T, SheetField) -> Option<Value>) {
        if self.group.is_none() && self.sort.is_empty() {
            return;
        }
        let keys: Vec<_> = self
            .grouping_fields()
            .map(|field| SheetSort {
                field,
                descending: false,
            })
            .chain(self.sort.iter().copied())
            .collect();
        let mut decorated: Vec<_> = rows
            .iter()
            .copied()
            .map(|row| {
                let values: Vec<_> = keys.iter().map(|sort| value(row, sort.field)).collect();
                (row, values)
            })
            .collect();
        decorated.sort_by(|(_, left), (_, right)| {
            left.iter()
                .zip(right)
                .zip(&keys)
                .map(|((left, right), sort)| match (left, right) {
                    (Some(left), Some(right)) if sort.descending => right.compare(left),
                    (Some(left), Some(right)) => left.compare(right),
                    (Some(_), None) => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    (None, None) => Ordering::Equal,
                })
                .find(|order| !order.is_eq())
                .unwrap_or(Ordering::Equal)
        });
        for (slot, (row, _)) in rows.iter_mut().zip(decorated) {
            *slot = row;
        }
    }

    pub(crate) fn includes_task(
        &self,
        plan: &Plan,
        schedule: &Schedule,
        index: usize,
        today: NaiveDate,
        baseline_slot: u8,
    ) -> bool {
        self.includes(today, |field| {
            task_value(plan, schedule, index, field, baseline_slot)
        })
    }

    pub(crate) fn order_tasks(
        &self,
        plan: &Plan,
        schedule: &Schedule,
        rows: &mut [usize],
        baseline_slot: u8,
    ) {
        self.order(rows, |index, field| {
            task_value(plan, schedule, index, field, baseline_slot)
        });
    }

    pub fn task_group(
        &self,
        plan: &Plan,
        schedule: &Schedule,
        index: usize,
        baseline_slot: u8,
    ) -> Option<String> {
        self.task_groups(plan, schedule, index, baseline_slot)
            .into_iter()
            .next()
    }

    pub fn task_groups(
        &self,
        plan: &Plan,
        schedule: &Schedule,
        index: usize,
        baseline_slot: u8,
    ) -> Vec<String> {
        self.grouping_fields()
            .map(|field| {
                task_value(plan, schedule, index, field, baseline_slot)
                    .map_or_else(|| "Unassigned".into(), |value| value.label())
            })
            .collect()
    }

    pub(crate) fn inside_prompt(
        &self,
        plan: &Plan,
        schedule: &Schedule,
        index: usize,
        baseline_slot: u8,
        range: Option<(NaiveDate, NaiveDate)>,
    ) -> bool {
        self.date_prompt.zip(range).is_none_or(|(field, (from, through))| {
            matches!(task_value(plan, schedule, index, field, baseline_slot), Some(Value::Date(date)) if (from..=through).contains(&date))
        })
    }

    pub fn resource_ids(&self, plan: &Plan) -> Vec<ResourceId> {
        if self.resource_order.is_empty() {
            return plan.resources.pool.keys().copied().collect();
        }
        let mut seen = BTreeSet::new();
        self.resource_order
            .iter()
            .copied()
            .filter(|id| plan.resources.pool.contains_key(id))
            .chain(plan.resources.pool.keys().copied())
            .filter(|id| seen.insert(*id))
            .collect()
    }

    pub fn resource_rows(
        &self,
        plan: &Plan,
        schedule: &Schedule,
        today: NaiveDate,
    ) -> Vec<ResourceId> {
        let mut rows: Vec<_> = self
            .resource_ids(plan)
            .into_iter()
            .filter(|&id| {
                self.includes(plan.resources.status_date.unwrap_or(today), |field| {
                    resource_value(plan, schedule, id, field)
                })
            })
            .collect();
        self.order(&mut rows, |id, field| {
            resource_value(plan, schedule, id, field)
        });
        rows
    }

    pub fn resource_group(
        &self,
        plan: &Plan,
        schedule: &Schedule,
        id: ResourceId,
    ) -> Option<String> {
        self.resource_groups(plan, schedule, id).into_iter().next()
    }

    pub fn resource_groups(&self, plan: &Plan, schedule: &Schedule, id: ResourceId) -> Vec<String> {
        self.grouping_fields()
            .map(|field| {
                resource_value(plan, schedule, id, field)
                    .map_or_else(|| "Ungrouped".into(), |value| value.label())
            })
            .collect()
    }
}

fn task_value(
    plan: &Plan,
    schedule: &Schedule,
    index: usize,
    field: SheetField,
    baseline_slot: u8,
) -> Option<Value> {
    let task = &plan.tasks[index];
    let timing = &schedule.rows[index];
    match field {
        SheetField::Name => Some(Value::Text(task.name.clone())),
        SheetField::Phase => plan.is_summary(timing.outline_root).then(|| {
            let task = &plan.tasks[timing.outline_root];
            Value::Text(format!("{} (#{})", task.name, task.id))
        }),
        SheetField::Start if timing.scheduled => Some(Value::Date(timing.start.date)),
        SheetField::Finish if timing.scheduled => Some(Value::Date(timing.finish.date)),
        SheetField::FinishVariance if timing.scheduled => {
            let baseline = plan
                .baseline_at(baseline_slot)?
                .tasks
                .get(&task.id)?
                .finish?;
            Some(Value::Number(
                (timing.finish.datetime() - baseline).num_minutes() as f64,
            ))
        }
        SheetField::Due if timing.scheduled => Some(Value::Date(
            timing.deadline.map_or(timing.finish.date, |at| at.date()),
        )),
        SheetField::PercentComplete => Some(Value::Number(f64::from(timing.percent_complete))),
        SheetField::Resources => {
            let settings = plan.resources.tasks.get(&task.id)?;
            let names: Vec<_> = settings
                .assignments
                .keys()
                .filter_map(|id| {
                    plan.resources
                        .pool
                        .get(id)
                        .map(|resource| resource.name.as_str())
                })
                .collect();
            (!names.is_empty()).then(|| Value::Text(names.join(", ")))
        }
        SheetField::ResourceGroup => {
            let settings = plan.resources.tasks.get(&task.id)?;
            let groups: std::collections::BTreeSet<_> = settings
                .assignments
                .keys()
                .filter_map(|id| plan.resources.pool.get(id))
                .map(|resource| resource.group.trim())
                .filter(|group| !group.is_empty())
                .collect();
            (!groups.is_empty())
                .then(|| Value::Text(groups.into_iter().collect::<Vec<_>>().join(", ")))
        }
        SheetField::Work => schedule
            .resources
            .task_totals
            .get(&task.id)
            .map(|total| Value::Number(total.0.minutes() as f64)),
        SheetField::Custom(field) => schedule
            .custom_value(plan, field, task.id.0)
            .map(Value::from),
        _ => None,
    }
}

fn resource_value(
    plan: &Plan,
    schedule: &Schedule,
    id: ResourceId,
    field: SheetField,
) -> Option<Value> {
    let resource = plan.resources.pool.get(&id)?;
    match field {
        SheetField::Name => Some(Value::Text(resource.name.clone())),
        SheetField::ResourceType => Some(Value::Text(resource.kind.to_string())),
        SheetField::ResourceGroup if !resource.group.trim().is_empty() => {
            Some(Value::Text(resource.group.clone()))
        }
        SheetField::Work => Some(Value::Number(
            schedule
                .resources
                .assignments
                .get(&id)
                .into_iter()
                .flatten()
                .map(|row| row.work.minutes())
                .sum::<u64>() as f64,
        )),
        SheetField::Custom(field) => schedule.custom_value(plan, field, id.0).map(Value::from),
        _ => None,
    }
}

#[test]
fn phase_labels_follow_roots_and_distinguish_duplicate_names() {
    use crate::{Task, TaskId, WorkDuration};
    let mut plan = Plan::new("Phases", "2026-01-05".parse().unwrap());
    for (index, depth) in [0, 1, 2, 0, 0, 1].into_iter().enumerate() {
        plan.tasks.push(Task {
            id: TaskId(index as u32 + 1),
            name: "Phase".into(),
            depth,
            predecessors: vec![],
            duration: WorkDuration::DAY,
            duration_basis: Default::default(),
        });
    }
    plan.next_id = 7;
    let sheet = SheetView {
        group: Some(SheetField::Phase),
        ..Default::default()
    };
    let schedule = Schedule::calculate(&plan).unwrap();
    let labels = (0..plan.tasks.len())
        .map(|i| sheet.task_group(&plan, &schedule, i, 0).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        labels,
        [
            "Phase (#1)",
            "Phase (#1)",
            "Phase (#1)",
            "Unassigned",
            "Phase (#5)",
            "Phase (#5)"
        ]
    );
}
