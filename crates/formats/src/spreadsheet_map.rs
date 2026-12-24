//! Preview and apply typed project field maps against the normal planning commands.

use std::{collections::BTreeSet, path::Path};

use anyhow::{Context, Result, bail, ensure};
use chrono::{NaiveDate, NaiveDateTime};
use jacaplan_core::{
    AssignmentAmount, Command, CustomFieldId, Dependency, FieldScope, Plan, Resource, ResourceId,
    ResourceKind, Session, TaskDuration, TaskId,
};
use serde::{Deserialize, Serialize};

use crate::spreadsheet::Table;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub enum Dataset {
    #[default]
    Tasks,
    Resources,
    Assignments,
}

impl Dataset {
    pub const ALL: [Self; 3] = [Self::Tasks, Self::Resources, Self::Assignments];

    pub fn label(self) -> &'static str {
        match self {
            Self::Tasks => "Tasks",
            Self::Resources => "Resources",
            Self::Assignments => "Assignments",
        }
    }

    pub fn fields(self, plan: &Plan) -> Vec<Field> {
        let (mut fields, scope) = match self {
            Self::Tasks => (
                vec![
                    Field::TaskId,
                    Field::Name,
                    Field::Duration,
                    Field::Predecessors,
                    Field::Deadline,
                    Field::Start,
                    Field::Finish,
                ],
                Some(FieldScope::Task),
            ),
            Self::Resources => (
                vec![
                    Field::ResourceId,
                    Field::Name,
                    Field::Kind,
                    Field::Group,
                    Field::MaxUnits,
                ],
                Some(FieldScope::Resource),
            ),
            Self::Assignments => (vec![Field::TaskId, Field::ResourceId, Field::Amount], None),
        };
        if let Some(scope) = scope {
            fields.extend(
                plan.custom_fields_for(scope)
                    .map(|(id, _)| Field::Custom(id)),
            );
        }
        fields
    }

    fn default_key(self) -> Field {
        match self {
            Self::Resources => Field::ResourceId,
            _ => Field::TaskId,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
pub enum Mode {
    Create,
    #[default]
    Append,
    Update,
}

impl Mode {
    pub const ALL: [Self; 3] = [Self::Create, Self::Append, Self::Update];

    pub fn label(self) -> &'static str {
        match self {
            Self::Create => "Create project",
            Self::Append => "Append",
            Self::Update => "Update by key",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Ord, PartialOrd, PartialEq, Eq, Serialize)]
pub enum Field {
    TaskId,
    ResourceId,
    Name,
    Duration,
    Predecessors,
    Deadline,
    Start,
    Finish,
    Kind,
    Group,
    MaxUnits,
    Amount,
    Custom(CustomFieldId),
}

impl Field {
    pub fn label(self, plan: &Plan) -> &str {
        match self {
            Self::TaskId => "Task ID",
            Self::ResourceId => "Resource ID",
            Self::Name => "Name",
            Self::Duration => "Duration",
            Self::Predecessors => "Predecessors",
            Self::Deadline => "Deadline",
            Self::Start => "Start",
            Self::Finish => "Finish",
            Self::Kind => "Type",
            Self::Group => "Group",
            Self::MaxUnits => "Max units",
            Self::Amount => "Assignment amount",
            Self::Custom(id) => plan
                .custom_fields
                .get(&id)
                .map_or("Unavailable custom field", |field| {
                    field.definition.name.as_str()
                }),
        }
    }

    pub fn can_match(self) -> bool {
        matches!(
            self,
            Self::TaskId | Self::ResourceId | Self::Name | Self::Custom(_)
        )
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct Column {
    pub heading: String,
    pub field: Field,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, Serialize)]
pub struct Mapping {
    pub dataset: Dataset,
    pub key: Field,
    pub columns: Vec<Column>,
}

const MAPPING_VERSION: u32 = 1;

#[derive(Deserialize, Serialize)]
struct MappingFile<T> {
    version: u32,
    #[serde(flatten)]
    mapping: T,
}

impl Mapping {
    pub fn new(dataset: Dataset, plan: &Plan) -> Self {
        Self {
            dataset,
            key: dataset.default_key(),
            columns: dataset
                .fields(plan)
                .into_iter()
                .filter(|field| !matches!(field, Field::Custom(_) | Field::Start | Field::Finish))
                .map(|field| Column {
                    heading: field.label(plan).to_owned(),
                    field,
                })
                .collect(),
        }
    }

    pub fn load(path: &Path) -> Result<Self> {
        let file: MappingFile<Self> = serde_json::from_slice(&super::read_file(path)?)
            .context("Reading a JacaPlan column mapping")?;
        ensure!(
            file.version == MAPPING_VERSION,
            "Unsupported column mapping version {}",
            file.version
        );
        Ok(file.mapping)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let file = MappingFile {
            version: MAPPING_VERSION,
            mapping: self,
        };
        super::write_file(path, &serde_json::to_vec_pretty(&file)?)
    }

    fn validate(&self, plan: &Plan) -> Result<()> {
        let available = self.dataset.fields(plan);
        let mut names = BTreeSet::new();
        let mut used = BTreeSet::new();
        for column in &self.columns {
            ensure!(
                !column.heading.trim().is_empty(),
                "Enter every mapped column heading"
            );
            ensure!(
                names.insert(column.heading.trim().to_lowercase()),
                "Duplicate mapped heading {}",
                column.heading
            );
            ensure!(
                available.contains(&column.field),
                "Field unavailable in this plan: {}",
                column.field.label(plan)
            );
            ensure!(
                used.insert(column.field),
                "A project field was mapped twice: {}",
                column.field.label(plan)
            );
        }
        ensure!(!self.columns.is_empty(), "Map at least one column");
        Ok(())
    }

    pub fn preview(&self, table: &Table, session: &Session, mode: Mode) -> Result<Preview> {
        self.validate(session.plan())?;
        let mut headings = std::collections::BTreeMap::new();
        for (index, heading) in table.headings.iter().enumerate() {
            let heading = heading.trim().to_lowercase();
            if !heading.is_empty() {
                ensure!(
                    headings.insert(heading, index).is_none(),
                    "Duplicate sheet heading on column {}",
                    index + 1
                );
            }
        }
        let mut columns = Vec::new();
        for column in &self.columns {
            let index = headings
                .get(&column.heading.trim().to_lowercase())
                .with_context(|| {
                    format!("Column '{}' is missing from the sheet", column.heading)
                })?;
            columns.push((column, *index));
        }
        let mut stage = session.draft();
        let mut issues = Vec::new();
        let mut applied = Vec::new();
        let mut commands = Vec::new();
        let mut seen = BTreeSet::new();
        let mut imported_tasks = std::collections::BTreeMap::new();
        for (index, values) in table.rows.iter().enumerate() {
            if values.iter().all(|value| value.trim().is_empty()) {
                continue;
            }
            let row = InputRow {
                values,
                columns: &columns,
            };
            let key = if mode == Mode::Update && self.dataset != Dataset::Assignments {
                self.match_id(&row, stage.session())
                    .map(|id| Some(id.to_string()))
            } else {
                row.assignment_key(self.dataset)
            };
            let result = key.and_then(|key| {
                if let Some(key) = key {
                    ensure!(seen.insert(key), "Repeated key in the input");
                }
                let before = stage.session().plan().clone();
                let source_id = if self.dataset == Dataset::Tasks
                    && mode != Mode::Update
                    && row
                        .get(Field::TaskId)
                        .is_some_and(|text| !text.trim().is_empty())
                {
                    let id = TaskId(row.id(Field::TaskId)?);
                    ensure!(
                        !imported_tasks.contains_key(&id),
                        "The source Task ID is repeated"
                    );
                    Some(id)
                } else {
                    None
                };
                let next = stage.session().next_task_id();
                let (label, edits) =
                    self.row_commands(&row, stage.session(), mode, &imported_tasks)?;
                stage.execute(Command::Batch(edits.clone()))?;
                if let Some(source) = source_id {
                    imported_tasks.insert(source, next);
                }
                if stage.session().plan() != &before {
                    commands.extend(edits);
                    applied.push(format!("Row {} · {label}", index + 2));
                }
                Ok(())
            });
            if let Err(error) = result {
                issues.push(format!("Row {} · {error:#}", index + 2));
            }
        }
        Ok(Preview {
            command: Command::Batch(commands),
            changes: applied,
            issues,
        })
    }

    fn row_commands(
        &self,
        row: &InputRow<'_>,
        session: &Session,
        mode: Mode,
        imported_tasks: &std::collections::BTreeMap<TaskId, TaskId>,
    ) -> Result<(String, Vec<Command>)> {
        let plan = session.plan();
        let mut edits = Vec::new();
        let (id, label) = match self.dataset {
            Dataset::Tasks => {
                let id = if mode == Mode::Update {
                    TaskId(self.match_id(row, session)?)
                } else {
                    session.next_task_id()
                };
                let existing = plan.index(id).map(|index| &plan.tasks[index]);
                let name = row
                    .get(Field::Name)
                    .map(str::trim)
                    .or(existing.map(|task| task.name.as_str()))
                    .filter(|name| !name.is_empty())
                    .context("Name is required")?
                    .to_owned();
                let duration = row
                    .get(Field::Duration)
                    .filter(|value| !value.trim().is_empty())
                    .map(|value| TaskDuration::parse_with_units(value, plan.work_time_units))
                    .transpose()
                    .context("Duration is invalid")?
                    .filter(|duration| {
                        existing.is_none_or(|task| task.duration_input() != *duration)
                    });
                let mut predecessors: Vec<Dependency> =
                    if let Some(value) = row.get(Field::Predecessors) {
                        value
                            .split(|c: char| c == ',' || c.is_whitespace())
                            .filter(|value| !value.is_empty())
                            .map(|value| Dependency::parse_with_units(value, plan.work_time_units))
                            .collect::<std::result::Result<_, _>>()
                            .map_err(anyhow::Error::msg)
                            .context("Predecessors are invalid")?
                    } else {
                        existing.map_or_else(Vec::new, |task| plan.dependencies(task).collect())
                    };
                if mode != Mode::Update && row.get(Field::TaskId).is_some() {
                    for dependency in &mut predecessors {
                        dependency.predecessor = *imported_tasks
                            .get(&dependency.predecessor)
                            .with_context(|| {
                                format!(
                                    "Predecessors: source task {} must precede this row",
                                    dependency.predecessor
                                )
                            })?;
                    }
                }
                if existing.is_some() {
                    edits.push(Command::EditLinked {
                        id,
                        name: name.clone(),
                        duration,
                        predecessors,
                        dates: None,
                    });
                } else {
                    edits.push(Command::AddLinked {
                        after: None,
                        name: name.clone(),
                        duration: duration.unwrap_or_else(|| {
                            jacaplan_core::WorkDuration::from_minutes(u64::from(
                                plan.work_time_units.minutes_per_day,
                            ))
                            .into()
                        }),
                        predecessors,
                    });
                }
                if let Some(input) = row.get(Field::Deadline) {
                    let deadline = (!input.trim().is_empty())
                        .then(|| parse_date(input))
                        .transpose()
                        .context("Deadline is invalid")?;
                    edits.push(Command::SetTaskRules {
                        id,
                        constraint: plan.constraint(id),
                        deadline,
                    });
                }
                for (field, finish) in [(Field::Start, false), (Field::Finish, true)] {
                    if let Some(value) = row.get(field).filter(|value| !value.trim().is_empty()) {
                        let at = parse_date(value)
                            .with_context(|| format!("{} is invalid", field.label(plan)))?;
                        let unchanged =
                            existing.and_then(|_| plan.index(id)).is_some_and(|index| {
                                let timing = &session.schedule().rows[index];
                                (if finish { timing.finish } else { timing.start }).datetime() == at
                            });
                        if !unchanged {
                            edits.push(Command::SetGanttDate {
                                id,
                                finish,
                                at: Some(at),
                            });
                        }
                    }
                }
                (id.0, format!("{name} (task {id})"))
            }
            Dataset::Resources => {
                let id = if mode == Mode::Update {
                    ResourceId(self.match_id(row, session)?)
                } else {
                    session.next_resource_id()
                };
                let existing = plan.resources.pool.get(&id);
                let kind = row
                    .get(Field::Kind)
                    .filter(|value| !value.trim().is_empty())
                    .map(|value| {
                        ResourceKind::ALL
                            .into_iter()
                            .find(|kind| kind.to_string().eq_ignore_ascii_case(value.trim()))
                            .context("Type must be Work, Material or Cost")
                    })
                    .transpose()?
                    .or_else(|| existing.map(|resource| resource.kind))
                    .unwrap_or_default();
                let mut resource = existing
                    .cloned()
                    .unwrap_or_else(|| Resource::new(ResourceId(0), "", kind));
                ensure!(
                    resource.kind == kind,
                    "Type cannot change in a mapped update"
                );
                if let Some(value) = row.get(Field::Name) {
                    resource.name = value.trim().into();
                }
                if let Some(value) = row.get(Field::Group) {
                    resource.group = value.trim().into();
                }
                if let Some(value) = row
                    .get(Field::MaxUnits)
                    .filter(|value| !value.trim().is_empty())
                {
                    resource.max_units = percentage(value).context("Max units are invalid")?;
                }
                let label = format!("{} (resource {id})", resource.name);
                edits.push(Command::SaveResource(resource));
                (id.0, label)
            }
            Dataset::Assignments => {
                let task = TaskId(row.id(Field::TaskId)?);
                let resource = ResourceId(row.id(Field::ResourceId)?);
                let task_index = plan.index(task).context("Task ID does not match a task")?;
                let resource_row = plan
                    .resources
                    .pool
                    .get(&resource)
                    .context("Resource ID does not match a resource")?;
                let mut settings = plan.assignment_settings(task);
                let exists = settings.assignments.contains_key(&resource);
                ensure!(
                    mode != Mode::Update || exists,
                    "The assignment does not exist"
                );
                ensure!(
                    mode == Mode::Update || !exists,
                    "This task and resource already have an assignment"
                );
                let amount = row
                    .get(Field::Amount)
                    .filter(|text| !text.trim().is_empty());
                let amount = match (amount, &resource_row.kind) {
                    (None, _) => settings
                        .assignments
                        .get(&resource)
                        .copied()
                        .unwrap_or_else(|| AssignmentAmount::for_resource(resource_row)),
                    (Some(value), ResourceKind::Work) => {
                        AssignmentAmount::WorkUnits(percentage(value)?)
                    }
                    (Some(value), ResourceKind::Material) => {
                        match value.trim().strip_suffix("/d") {
                            Some(rate) => {
                                AssignmentAmount::MaterialPerDay(decimal(rate, 3)?.try_into()?)
                            }
                            None => {
                                AssignmentAmount::MaterialQuantity(decimal(value, 3)?.try_into()?)
                            }
                        }
                    }
                    (Some(value), ResourceKind::Cost) => AssignmentAmount::Cost(decimal(value, 2)?),
                };
                settings.assignments.insert(resource, amount);
                edits.push(Command::SetTaskResources { id: task, settings });
                (
                    task.0,
                    format!("{} → {}", plan.tasks[task_index].name, resource_row.name),
                )
            }
        };
        for (column, _) in row.columns {
            if let Field::Custom(field) = column.field {
                let text = row.get(column.field).unwrap_or_default();
                let value = plan
                    .parse_custom_value(field, text)
                    .map_err(anyhow::Error::msg)
                    .with_context(|| format!("Column '{}'", column.heading))?;
                edits.push(Command::SetCustomFieldValue {
                    field,
                    row: id,
                    value,
                });
            }
        }
        Ok((label, edits))
    }

    fn match_id(&self, row: &InputRow<'_>, session: &Session) -> Result<u32> {
        let plan = session.plan();
        match self.key {
            Field::TaskId if self.dataset == Dataset::Tasks => {
                let id = row.id(Field::TaskId)?;
                ensure!(
                    plan.index(TaskId(id)).is_some(),
                    "Task ID {id} did not match"
                );
                Ok(id)
            }
            Field::ResourceId if self.dataset == Dataset::Resources => {
                let id = row.id(Field::ResourceId)?;
                ensure!(
                    plan.resources.pool.contains_key(&ResourceId(id)),
                    "Resource ID {id} did not match"
                );
                Ok(id)
            }
            Field::Name | Field::Custom(_) => {
                let value = row
                    .get(self.key)
                    .filter(|value| !value.trim().is_empty())
                    .context("Enter the matching key")?;
                let matches: Vec<_> = match self.dataset {
                    Dataset::Tasks => plan
                        .tasks
                        .iter()
                        .filter_map(|task| {
                            self.matches_value(session, task.id.0, &task.name, value)
                                .then_some(task.id.0)
                        })
                        .collect(),
                    Dataset::Resources => plan
                        .resources
                        .pool
                        .values()
                        .filter_map(|resource| {
                            self.matches_value(session, resource.id.0, &resource.name, value)
                                .then_some(resource.id.0)
                        })
                        .collect(),
                    Dataset::Assignments => unreachable!("assignments use a pair of IDs"),
                };
                match matches.as_slice() {
                    &[id] => Ok(id),
                    [] => bail!("Key '{value}' did not match"),
                    _ => bail!("Key '{value}' is ambiguous"),
                }
            }
            _ => bail!("Choose a valid matching key"),
        }
    }

    fn matches_value(&self, session: &Session, row: u32, name: &str, value: &str) -> bool {
        match self.key {
            Field::Name => name.eq_ignore_ascii_case(value.trim()),
            Field::Custom(id) => session
                .plan()
                .parse_custom_value(id, value)
                .ok()
                .flatten()
                .is_some_and(|value| {
                    session.schedule().custom_value(session.plan(), id, row) == Some(&value)
                }),
            _ => false,
        }
    }

    pub fn export(&self, path: &Path, session: &Session) -> Result<()> {
        let plan = session.plan();
        self.validate(plan)?;
        let headings: Vec<_> = self
            .columns
            .iter()
            .map(|column| column.heading.clone())
            .collect();
        let mut rows = Vec::new();
        match self.dataset {
            Dataset::Tasks => {
                for (index, task) in plan.tasks.iter().enumerate() {
                    let timing = &session.schedule().rows[index];
                    rows.push(
                        self.columns
                            .iter()
                            .map(|column| match column.field {
                                Field::TaskId => task.id.to_string(),
                                Field::Name => task.name.clone(),
                                Field::Duration => timing
                                    .duration_input()
                                    .display_with_units(plan.work_time_units)
                                    .to_string(),
                                Field::Predecessors => plan
                                    .dependencies(task)
                                    .map(|link| {
                                        link.display_with_units(plan.work_time_units).to_string()
                                    })
                                    .collect::<Vec<_>>()
                                    .join(", "),
                                Field::Deadline => timing
                                    .deadline
                                    .map(|date| date.format("%Y-%m-%d %H:%M").to_string())
                                    .unwrap_or_default(),
                                Field::Start if timing.scheduled => {
                                    timing.start.datetime().format("%Y-%m-%d %H:%M").to_string()
                                }
                                Field::Finish if timing.scheduled => timing
                                    .finish
                                    .datetime()
                                    .format("%Y-%m-%d %H:%M")
                                    .to_string(),
                                Field::Custom(id) => custom_text(session, id, task.id.0),
                                _ => String::new(),
                            })
                            .collect(),
                    );
                }
            }
            Dataset::Resources => {
                for resource in plan.resources.pool.values() {
                    rows.push(
                        self.columns
                            .iter()
                            .map(|column| match column.field {
                                Field::ResourceId => resource.id.to_string(),
                                Field::Name => resource.name.clone(),
                                Field::Kind => resource.kind.to_string(),
                                Field::Group => resource.group.clone(),
                                Field::MaxUnits => format_u64(u64::from(resource.max_units), 2),
                                Field::Custom(id) => custom_text(session, id, resource.id.0),
                                _ => String::new(),
                            })
                            .collect(),
                    );
                }
            }
            Dataset::Assignments => {
                for (&task, settings) in &plan.resources.tasks {
                    for (&resource, &amount) in &settings.assignments {
                        rows.push(
                            self.columns
                                .iter()
                                .map(|column| match column.field {
                                    Field::TaskId => task.to_string(),
                                    Field::ResourceId => resource.to_string(),
                                    Field::Amount => match amount {
                                        AssignmentAmount::WorkUnits(units) => {
                                            format_u64(u64::from(units), 2)
                                        }
                                        AssignmentAmount::MaterialQuantity(quantity) => {
                                            format_u64(u64::from(quantity), 3)
                                        }
                                        AssignmentAmount::MaterialPerDay(quantity) => {
                                            format!("{}/d", format_u64(u64::from(quantity), 3))
                                        }
                                        AssignmentAmount::Cost(cost) => format_u64(cost, 2),
                                    },
                                    _ => String::new(),
                                })
                                .collect(),
                        );
                    }
                }
            }
        }
        crate::spreadsheet::save(path, &headings, &rows)
    }
}

fn custom_text(session: &Session, field: CustomFieldId, row: u32) -> String {
    session
        .schedule()
        .custom_value(session.plan(), field, row)
        .map(ToString::to_string)
        .unwrap_or_default()
}

fn format_u64(amount: u64, digits: usize) -> String {
    let scale = 10_u64.pow(digits as u32);
    format!(
        "{}.{:0width$}",
        amount / scale,
        amount % scale,
        width = digits
    )
}

pub struct Preview {
    pub command: Command,
    pub changes: Vec<String>,
    pub issues: Vec<String>,
}

struct InputRow<'a> {
    values: &'a [String],
    columns: &'a [(&'a Column, usize)],
}

impl InputRow<'_> {
    fn get(&self, field: Field) -> Option<&str> {
        self.columns
            .iter()
            .find(|(column, _)| column.field == field)
            .map(|(_, index)| self.values.get(*index).map_or("", String::as_str))
    }

    fn id(&self, field: Field) -> Result<u32> {
        let label = if field == Field::TaskId {
            "Task ID"
        } else {
            "Resource ID"
        };
        self.get(field)
            .unwrap_or_default()
            .trim()
            .parse()
            .with_context(|| format!("Enter a valid {label}"))
    }

    fn assignment_key(&self, dataset: Dataset) -> Result<Option<String>> {
        if dataset == Dataset::Assignments {
            return Ok(Some(format!(
                "{}:{}",
                self.id(Field::TaskId)?,
                self.id(Field::ResourceId)?
            )));
        }
        Ok(None)
    }
}

fn parse_date(text: &str) -> Result<NaiveDateTime> {
    let text = text.trim();
    for format in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M", "%Y-%m-%dT%H:%M:%S"] {
        if let Ok(value) = NaiveDateTime::parse_from_str(text, format) {
            return Ok(value);
        }
    }
    Ok(NaiveDate::parse_from_str(text, "%Y-%m-%d")?
        .and_hms_opt(17, 0, 0)
        .unwrap())
}

fn percentage(text: &str) -> Result<u32> {
    decimal(text.trim().trim_end_matches('%'), 2)?
        .try_into()
        .context("Percentage is too large")
}

fn decimal(text: &str, digits: usize) -> Result<u64> {
    let (whole, fraction) = text.trim().split_once('.').unwrap_or((text.trim(), ""));
    ensure!(
        fraction.len() <= digits && fraction.bytes().all(|byte| byte.is_ascii_digit()),
        "Enter a nonnegative amount with at most {digits} decimal places"
    );
    let scale = 10_u64.pow(digits as u32);
    let whole: u64 = if whole.is_empty() { 0 } else { whole.parse()? };
    let fraction = if fraction.is_empty() {
        0
    } else {
        fraction.parse::<u64>()? * 10_u64.pow((digits - fraction.len()) as u32)
    };
    whole
        .checked_mul(scale)
        .and_then(|amount| amount.checked_add(fraction))
        .context("Amount is too large")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        Session::new(Plan::new(
            "Map",
            NaiveDate::from_ymd_opt(2026, 1, 5).unwrap(),
        ))
        .unwrap()
    }

    fn mapping(dataset: Dataset, key: Field, columns: &[(&str, Field)]) -> Mapping {
        Mapping {
            dataset,
            key,
            columns: columns
                .iter()
                .map(|&(heading, field)| Column {
                    heading: heading.into(),
                    field,
                })
                .collect(),
        }
    }

    #[test]
    fn saved_map_previews_workbook_and_csv_updates_by_id() {
        let mut session = session();
        let map = mapping(
            Dataset::Tasks,
            Field::TaskId,
            &[
                ("Number", Field::TaskId),
                ("Activity", Field::Name),
                ("Length", Field::Duration),
                ("Due", Field::Deadline),
            ],
        );
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("review.jmap");
        map.save(&path).unwrap();
        assert_eq!(Mapping::load(&path).unwrap(), map);
        let headings: Vec<_> = map
            .columns
            .iter()
            .map(|column| column.heading.clone())
            .collect();
        let base = folder.path().join("incoming.xlsx");
        crate::spreadsheet::save(
            &base,
            &headings,
            &[vec![
                "44".into(),
                "Design".into(),
                "2d".into(),
                "2026-01-09".into(),
            ]],
        )
        .unwrap();
        let incoming = crate::spreadsheet::open(&base, Some("Sheet1")).unwrap();
        let preview = map.preview(&incoming, &session, Mode::Create).unwrap();
        assert!(preview.issues.is_empty(), "{:?}", preview.issues);
        assert!(session.plan().tasks.is_empty());
        session.execute(preview.command).unwrap();
        assert_eq!(session.plan().tasks.len(), 1);
        assert_eq!(session.plan().tasks[0].id, TaskId(1));
        for extension in ["csv", "xlsx"] {
            let path = folder.path().join(format!("review.{extension}"));
            map.export(&path, &session).unwrap();
            let mut table = crate::spreadsheet::open(&path, None).unwrap();
            assert_eq!(table.headings, headings);
            assert_eq!(table.rows[0][0], "1");
            table.rows[0][1] = "Review".into();
            table
                .rows
                .push(vec!["2".into(), "Unknown".into(), "1d".into(), "".into()]);
            let preview = map.preview(&table, &session, Mode::Update).unwrap();
            assert_eq!(preview.changes.len(), 1);
            assert!(preview.issues[0].contains("Task ID 2 did not match"));
            session.execute(preview.command).unwrap();
            assert!(
                map.preview(&table, &session, Mode::Update)
                    .unwrap()
                    .changes
                    .is_empty()
            );
            assert_eq!(session.plan().tasks[0].name, "Review");
            session.execute(Command::Undo).unwrap();
            assert_eq!(session.plan().tasks[0].name, "Design");
        }
    }

    #[test]
    fn assignment_import_does_not_resolve_duplicate_resource_names() {
        let mut session = session();
        session
            .execute(Command::Add {
                after: None,
                name: "Fit".into(),
                duration: "1d".parse().unwrap(),
                predecessors: vec![],
            })
            .unwrap();
        for _ in 0..2 {
            session
                .execute(Command::SaveResource(Resource::new(
                    ResourceId(0),
                    "Technician",
                    ResourceKind::Work,
                )))
                .unwrap();
        }
        let map = mapping(
            Dataset::Assignments,
            Field::TaskId,
            &[
                ("Task", Field::TaskId),
                ("Person", Field::ResourceId),
                ("Allocation", Field::Amount),
            ],
        );
        let table = Table {
            headings: vec!["Task".into(), "Person".into(), "Allocation".into()],
            rows: vec![vec!["1".into(), "2".into(), "50%".into()]],
        };
        let first = map.preview(&table, &session, Mode::Append).unwrap();
        assert!(first.issues.is_empty(), "{:?}", first.issues);
        session.execute(first.command).unwrap();
        let settings = session.plan().assignment_settings(TaskId(1));
        assert_eq!(
            settings.assignments.get(&ResourceId(2)),
            Some(&AssignmentAmount::WorkUnits(5000))
        );
        assert!(!settings.assignments.contains_key(&ResourceId(1)));
        assert!(
            map.preview(&table, &session, Mode::Update)
                .unwrap()
                .changes
                .is_empty()
        );
    }
}
