use anyhow::{Context, Result, ensure};
use jacaplan_core::{
    ActualWork, Command, ResourceId, Session, TaskId, TimesheetPosting, WorkDuration,
};
use std::{collections::HashMap, path::Path};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowStatus {
    Ready,
    Duplicate(&'static str),
    Invalid(String),
}

#[derive(PartialEq, Eq)]
pub struct TimesheetRow {
    pub line: usize,
    pub task: String,
    pub resource: String,
    pub date: String,
    pub regular: String,
    pub overtime: String,
    pub status: RowStatus,
}

pub struct TimesheetPreview {
    pub rows: Vec<TimesheetRow>,
    pub schedule_error: Option<String>,
    postings: Vec<TimesheetPosting>,
    source: String,
}

impl TimesheetPreview {
    pub fn refresh(&mut self, session: &Session) -> Result<bool> {
        let updated = preview_timesheet(&self.source, session)?;
        let changed = self.rows != updated.rows
            || self.postings != updated.postings
            || self.schedule_error != updated.schedule_error;
        *self = updated;
        Ok(changed)
    }

    pub fn ready_count(&self) -> usize {
        self.postings.len()
    }

    pub fn command(&self) -> Option<Command> {
        (self.schedule_error.is_none() && !self.postings.is_empty())
            .then(|| Command::PostTimesheet(self.postings.clone()))
    }
}

pub fn open_timesheet(path: &Path, session: &Session) -> Result<TimesheetPreview> {
    let bytes = super::read_file(path)?;
    let text = std::str::from_utf8(&bytes).context("Save the timesheet as UTF-8 CSV or TSV.")?;
    preview_timesheet(text, session)
}

pub fn preview_timesheet(text: &str, session: &Session) -> Result<TimesheetPreview> {
    let text = text.trim_start_matches('\u{feff}');
    let separator = if text
        .lines()
        .find(|line| !line.trim().is_empty())
        .is_some_and(|line| line.contains('\t'))
    {
        '\t'
    } else {
        ','
    };
    let mut records = records(text, separator).into_iter();
    let header = records.next().context("The timesheet is empty.")?;
    ensure!(
        !header.malformed,
        "The timesheet header has invalid quoting."
    );
    let header_names: Vec<_> = header
        .fields
        .iter()
        .map(|field| field.trim().to_ascii_lowercase())
        .collect();
    let column = |name| {
        let mut indices = header_names
            .iter()
            .enumerate()
            .filter(|(_, field)| field.as_str() == name)
            .map(|(index, _)| index);
        let first = indices.next();
        ensure!(
            indices.next().is_none(),
            "The timesheet contains two {name} columns."
        );
        Ok(first)
    };
    let required = |name| {
        column(name)?.with_context(|| format!("The timesheet is missing the {name} column."))
    };
    let task_index = required("task")?;
    let resource_index = required("resource")?;
    let date_index = required("date")?;
    let regular_index = required("regular_minutes")?;
    let overtime_index = column("overtime_minutes")?;

    let plan = session.plan();
    let tasks = match_names(
        plan.tasks
            .iter()
            .map(|task| (task.id.0, task.name.as_str())),
    );
    let resources = match_names(
        plan.resources
            .pool
            .values()
            .map(|resource| (resource.id.0, resource.name.as_str())),
    );
    let mut entries = Vec::new();
    let mut counts = HashMap::new();
    for record in records {
        let field = |index| {
            record
                .fields
                .get(index)
                .map_or("", |value: &String| value.trim())
        };
        let mut row = TimesheetRow {
            line: record.line,
            task: field(task_index).into(),
            resource: field(resource_index).into(),
            date: field(date_index).into(),
            regular: field(regular_index).into(),
            overtime: overtime_index.map_or("", field).into(),
            status: RowStatus::Ready,
        };
        let candidate = (|| -> Result<_> {
            ensure!(!record.malformed, "Invalid quoting in this row.");
            ensure!(
                record.fields.len() == header_names.len(),
                "Column count differs from the header."
            );
            let (task, task_name) = tasks.resolve(&row.task, "task")?;
            row.task = format!("{task_name} · #{task}");
            let (resource, resource_name) = resources.resolve(&row.resource, "resource")?;
            row.resource = format!("{resource_name} · #{resource}");
            let minutes = |value: &str, name| {
                value
                    .parse::<u64>()
                    .with_context(|| format!("Enter {name} as whole minutes."))
                    .map(WorkDuration::from_minutes)
            };
            let posting = TimesheetPosting {
                task: TaskId(task),
                resource: ResourceId(resource),
                date: row
                    .date
                    .parse()
                    .context("Use YYYY-MM-DD for the work date.")?,
                work: ActualWork {
                    regular: minutes(&row.regular, "regular work")?,
                    overtime: if row.overtime.is_empty() {
                        WorkDuration::ZERO
                    } else {
                        minutes(&row.overtime, "overtime")?
                    },
                },
            };
            let exists = posting.already_posted(plan, session.schedule())?;
            Ok((posting, exists))
        })();
        let posting = match candidate {
            Ok((posting, exists)) => {
                if exists {
                    row.status = RowStatus::Duplicate("Actual work already posted");
                }
                *counts.entry(key(posting)).or_insert(0usize) += 1;
                Some(posting)
            }
            Err(error) => {
                row.status = RowStatus::Invalid(error.to_string());
                None
            }
        };
        entries.push((row, posting));
    }
    let mut postings = Vec::new();
    let rows = entries
        .into_iter()
        .map(|(mut row, posting)| {
            if let Some(posting) = posting
                && row.status == RowStatus::Ready
            {
                if counts[&key(posting)] > 1 {
                    row.status = RowStatus::Duplicate("Repeated assignment and date in this file");
                } else {
                    postings.push(posting);
                }
            }
            row
        })
        .collect();
    let mut preview = TimesheetPreview {
        rows,
        postings,
        schedule_error: None,
        source: text.to_owned(),
    };
    if let Some(command) = preview.command() {
        preview.schedule_error = session
            .preview(command)
            .err()
            .map(|error| error.to_string());
    }
    Ok(preview)
}

fn key(posting: TimesheetPosting) -> (TaskId, ResourceId, chrono::NaiveDate) {
    (posting.task, posting.resource, posting.date)
}

struct Names<'a> {
    names: HashMap<String, Option<(u32, &'a str)>>,
    ids: HashMap<u32, &'a str>,
}

fn match_names<'a>(entries: impl Iterator<Item = (u32, &'a str)>) -> Names<'a> {
    let mut names = Names {
        names: HashMap::new(),
        ids: HashMap::new(),
    };
    for (id, name) in entries {
        names.ids.insert(id, name);
        names
            .names
            .entry(name.trim().to_lowercase())
            .and_modify(|entry| *entry = None)
            .or_insert(Some((id, name)));
    }
    names
}

impl<'a> Names<'a> {
    fn resolve(&self, label: &str, kind: &str) -> Result<(u32, &'a str)> {
        if let Some(id) = label
            .strip_prefix('#')
            .and_then(|id| id.parse::<u32>().ok())
        {
            return self
                .ids
                .get(&id)
                .map(|&name| (id, name))
                .with_context(|| format!("No {kind} with ID #{id}."));
        }
        match self.names.get(&label.to_lowercase()) {
            Some(Some(value)) => Ok(*value),
            Some(None) => anyhow::bail!("More than one {kind} matches. Use its #ID."),
            None => anyhow::bail!("No {kind} matches this name."),
        }
    }
}

struct Record {
    line: usize,
    fields: Vec<String>,
    malformed: bool,
}

// Read delimited records, keeping quoted separators and physical line numbers for the preview.
fn records(text: &str, separator: char) -> Vec<Record> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Field {
        Start,
        Plain,
        Quoted,
        Closed,
    }
    let mut items = Vec::new();
    let mut chars = text.chars().peekable();
    let mut state = Field::Start;
    let mut record = Record {
        line: 1,
        fields: Vec::new(),
        malformed: false,
    };
    let mut field = String::new();
    let mut line = 1;
    while let Some(mut ch) = chars.next() {
        if ch == '\r' && chars.peek() == Some(&'\n') {
            chars.next();
            ch = '\n';
        }
        if ch == '\n' {
            line += 1;
        }
        match (state, ch) {
            (Field::Start, '"') => state = Field::Quoted,
            (Field::Quoted, '"') if chars.peek() == Some(&'"') => {
                chars.next();
                field.push('"');
            }
            (Field::Quoted, '"') => state = Field::Closed,
            (Field::Quoted, _) => field.push(ch),
            (_, ch) if ch == separator => {
                record.fields.push(std::mem::take(&mut field));
                state = Field::Start;
            }
            (_, '\n') => {
                finish_record(&mut items, record, std::mem::take(&mut field));
                record = Record {
                    line,
                    fields: Vec::new(),
                    malformed: false,
                };
                state = Field::Start;
            }
            (_, ch) => {
                record.malformed |= ch == '"' || state == Field::Closed;
                field.push(ch);
                state = Field::Plain;
            }
        }
    }
    record.malformed |= state == Field::Quoted;
    finish_record(&mut items, record, field);
    items
}

fn finish_record(items: &mut Vec<Record>, mut record: Record, field: String) {
    if record.malformed || !record.fields.is_empty() || !field.trim().is_empty() {
        record.fields.push(field);
        items.push(record);
    }
}
