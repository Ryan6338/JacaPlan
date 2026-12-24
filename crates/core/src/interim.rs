use crate::{
    BaselineRollup, Plan, PlanError, Schedule, TaskId,
    baseline::{include_ancestors, parents, selected_indices},
    planning::valid_date,
    rules::valid_minute,
};
use chrono::{NaiveDate, NaiveDateTime};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_INTERIM_SLOT: u8 = 10;

pub fn interim_name(slot: u8) -> String {
    format!("Start{slot} / Finish{slot}")
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct InterimDates {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<NaiveDateTime>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finish: Option<NaiveDateTime>,
}

impl InterimDates {
    pub fn is_empty(&self) -> bool {
        self.start.is_none() && self.finish.is_none()
    }

    pub fn range(self) -> Option<(NaiveDateTime, NaiveDateTime)> {
        self.start
            .zip(self.finish)
            .filter(|(start, finish)| start <= finish)
    }

    fn include(&mut self, other: Self) {
        if let Some(start) = other.start {
            self.start = Some(self.start.map_or(start, |previous| previous.min(start)));
        }
        self.finish = self.finish.max(other.finish);
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct InterimPlan {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub saved_on: Option<NaiveDate>,
    #[serde(skip_serializing_if = "InterimDates::is_empty")]
    pub project: InterimDates,
    pub tasks: BTreeMap<TaskId, InterimDates>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum InterimSource {
    #[default]
    Current,
    Baseline(u8),
    Interim(u8),
}

fn validate_slot(slot: u8) -> Result<(), PlanError> {
    if !(1..=MAX_INTERIM_SLOT).contains(&slot) {
        return Err(PlanError::Invalid(format!(
            "Choose an interim plan slot from 1 to {MAX_INTERIM_SLOT}"
        )));
    }
    Ok(())
}

pub(crate) fn validate(plan: &Plan) -> Result<(), PlanError> {
    for (&slot, interim) in &plan.interim_plans {
        validate_slot(slot)?;
        if interim.saved_on.is_some_and(|date| !valid_date(date))
            || interim
                .tasks
                .values()
                .chain([&interim.project])
                .any(|dates| {
                    [dates.start, dates.finish]
                        .into_iter()
                        .flatten()
                        .any(|at| !valid_minute(at))
                })
        {
            return Err(PlanError::DateRange);
        }
        for (&id, dates) in &interim.tasks {
            if id.0 == 0 || id.0 >= plan.next_id || dates.is_empty() {
                return Err(PlanError::Invalid(format!(
                    "Invalid interim plan record for task #{id}"
                )));
            }
        }
    }
    Ok(())
}

pub(crate) fn save(
    plan: &mut Plan,
    schedule: &Schedule,
    slot: u8,
    source: InterimSource,
    saved_on: NaiveDate,
    tasks: Option<&BTreeSet<TaskId>>,
    rollup: BaselineRollup,
) -> Result<(), PlanError> {
    validate_slot(slot)?;
    if !valid_date(saved_on) {
        return Err(PlanError::DateRange);
    }
    if source == InterimSource::Interim(slot) {
        return Err(PlanError::Invalid(
            "Choose a different source and destination".into(),
        ));
    }
    if tasks.is_none() && rollup != BaselineRollup::default() {
        return Err(PlanError::Invalid(
            "Rollup options require a task selection".into(),
        ));
    }
    let previous = plan.interim_plans.get(&slot);
    let mut saved = tasks.and(previous).cloned().unwrap_or_default();
    let selected = match tasks {
        Some(tasks) => selected_indices(plan, tasks)?,
        None => (0..plan.tasks.len()).collect(),
    };
    let (source_project, source_tasks) = date_source(plan, schedule, source)?;
    let mut summaries = BTreeSet::new();
    let mut copied = BTreeSet::new();
    for &index in &selected {
        let id = plan.tasks[index].id;
        if tasks.is_some() && rollup.from_subtasks && plan.is_summary(index) {
            summaries.insert(index);
        } else {
            replace(
                &mut saved.tasks,
                id,
                source_tasks.get(&id).copied().unwrap_or_default(),
            );
            copied.insert(index);
        }
    }
    if tasks.is_none() {
        saved.project = source_project;
    } else if !summaries.is_empty() || previous.is_none() || rollup.to_all_summaries {
        let parents = parents(plan);
        if rollup.to_all_summaries {
            include_ancestors(&parents, selected, &mut summaries);
        }
        let project = roll_up(plan, &mut saved, &parents, &summaries, &copied);
        if rollup.to_all_summaries || previous.is_none() {
            saved.project = project;
        }
    }
    if saved.tasks.is_empty() && saved.project.is_empty() && previous.is_none() {
        return Err(PlanError::Invalid(
            "There are no dates to copy for this selection".into(),
        ));
    }
    if saved.tasks.is_empty()
        && (saved.project.is_empty()
            || tasks.is_some() && previous.is_some_and(|previous| !previous.tasks.is_empty()))
    {
        plan.interim_plans.remove(&slot);
    } else {
        saved.saved_on = Some(saved_on);
        plan.interim_plans.insert(slot, saved);
    }
    Ok(())
}

fn date_source(
    plan: &Plan,
    schedule: &Schedule,
    source: InterimSource,
) -> Result<(InterimDates, BTreeMap<TaskId, InterimDates>), PlanError> {
    let values = match source {
        InterimSource::Current => (
            InterimDates {
                start: schedule.start.map(|point| point.datetime()),
                finish: schedule.finish.map(|point| point.datetime()),
            },
            schedule
                .rows
                .iter()
                .filter_map(|row| {
                    let dates = if row.scheduled {
                        InterimDates {
                            start: Some(row.start.datetime()),
                            finish: Some(row.finish.datetime()),
                        }
                    } else {
                        let manual = plan.manual_schedule(row.task).filter(|_| row.active)?;
                        InterimDates {
                            start: manual.date(false),
                            finish: manual.date(true),
                        }
                    };
                    (!dates.is_empty()).then_some((row.task, dates))
                })
                .collect(),
        ),
        InterimSource::Baseline(slot) => {
            let baseline = plan.baseline_at(slot).ok_or_else(|| {
                PlanError::Invalid(format!("{} has no saved data", crate::baseline_name(slot)))
            })?;
            (
                InterimDates {
                    start: baseline.tasks.values().filter_map(|row| row.start).min(),
                    finish: baseline.finish,
                },
                baseline
                    .tasks
                    .iter()
                    .map(|(&id, row)| {
                        (
                            id,
                            InterimDates {
                                start: row.start,
                                finish: row.finish,
                            },
                        )
                    })
                    .collect(),
            )
        }
        InterimSource::Interim(slot) => {
            validate_slot(slot)?;
            let interim = plan.interim_plans.get(&slot).ok_or_else(|| {
                PlanError::Invalid(format!("{} has no saved dates", interim_name(slot)))
            })?;
            (interim.project, interim.tasks.clone())
        }
    };
    Ok(values)
}

pub(crate) fn clear(
    plan: &mut Plan,
    slot: u8,
    tasks: Option<&BTreeSet<TaskId>>,
) -> Result<(), PlanError> {
    validate_slot(slot)?;
    let Some(tasks) = tasks else {
        plan.interim_plans.remove(&slot);
        return Ok(());
    };
    selected_indices(plan, tasks)?;
    if let Some(saved) = plan.interim_plans.get_mut(&slot) {
        let size = saved.tasks.len();
        saved.tasks.retain(|id, _| !tasks.contains(id));
        if size != 0 && saved.tasks.is_empty() {
            plan.interim_plans.remove(&slot);
        }
    }
    Ok(())
}

fn replace(rows: &mut BTreeMap<TaskId, InterimDates>, id: TaskId, dates: InterimDates) {
    if dates.is_empty() {
        rows.remove(&id);
    } else {
        rows.insert(id, dates);
    }
}

fn roll_up(
    plan: &Plan,
    saved: &mut InterimPlan,
    parents: &[usize],
    summaries: &BTreeSet<usize>,
    copied: &BTreeSet<usize>,
) -> InterimDates {
    let root = plan.tasks.len();
    let mut descendants = vec![InterimDates::default(); root + 1];
    for index in (0..root).rev() {
        let id = plan.tasks[index].id;
        let mut dates = descendants[index];
        if summaries.contains(&index) {
            replace(&mut saved.tasks, id, dates);
        } else if dates.is_empty() || copied.contains(&index) {
            dates = saved.tasks.get(&id).copied().unwrap_or(dates);
        }
        descendants[parents[index]].include(dates);
    }
    descendants[root]
}
