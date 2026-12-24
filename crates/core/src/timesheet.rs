use crate::{ActualWork, AssignmentAmount, Plan, PlanError, ResourceId, Schedule, TaskId};
use chrono::NaiveDate;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TimesheetPosting {
    pub task: TaskId,
    pub resource: ResourceId,
    pub date: NaiveDate,
    pub work: ActualWork,
}

impl TimesheetPosting {
    /// Validate against the current plan and check for an existing posting for this date.
    pub fn already_posted(&self, plan: &Plan, schedule: &Schedule) -> Result<bool, PlanError> {
        let index = plan
            .index(self.task)
            .ok_or(PlanError::MissingTask(self.task))?;
        if plan.is_summary(index)
            || !schedule
                .rows
                .get(index)
                .is_some_and(|row| row.active && row.scheduled)
        {
            return Err(PlanError::Invalid(
                "Choose an active, scheduled detail task.".into(),
            ));
        }
        let settings = plan
            .resources
            .tasks
            .get(&self.task)
            .filter(|settings| {
                matches!(
                    settings.assignments.get(&self.resource),
                    Some(AssignmentAmount::WorkUnits(_))
                )
            })
            .ok_or_else(|| {
                PlanError::Invalid("The resource has no work assignment on this task.".into())
            })?;
        let progress = settings.planning.assignments.get(&self.resource);
        if self.work.regular.is_zero() && self.work.overtime.is_zero() {
            return Err(PlanError::Invalid(
                "Enter regular or overtime minutes greater than zero.".into(),
            ));
        }
        if !settings
            .planning
            .valid_dated_work(progress, self.date, self.work)
        {
            return Err(PlanError::Invalid("The posting must fit the task and assignment's actual dates and the supported work range.".into()));
        }
        Ok(progress.is_some_and(|progress| progress.actual.contains_key(&self.date)))
    }
}

pub(crate) fn post(
    plan: &mut Plan,
    schedule: &Schedule,
    postings: Vec<TimesheetPosting>,
) -> Result<(), PlanError> {
    for posting in postings {
        if posting.already_posted(plan, schedule)? {
            return Err(PlanError::Invalid(format!(
                "Task #{}, resource #{} already has actual work on {}.",
                posting.task, posting.resource, posting.date,
            )));
        }
        plan.resources
            .tasks
            .get_mut(&posting.task)
            .expect("validated work assignment")
            .planning
            .assignments
            .entry(posting.resource)
            .or_default()
            .actual
            .insert(posting.date, posting.work);
    }
    Ok(())
}
