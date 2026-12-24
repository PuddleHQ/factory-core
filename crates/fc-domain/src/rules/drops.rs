//! `core task drop` (flow 4 §2, F4-J24): which row it takes, and the end of
//! that row.

use super::{Batch, finished};
use crate::event::EventBody;
use crate::ids::{PrRef, TaskId};
use crate::model::{DropReason, Effect, JobOutcome, JobState, TaskState, TransitionCause};
use crate::payload::TaskStateChanged;
use crate::state::{LandingRecord, Refused, State, Task};

impl State {
    /// The checks of a drop: an unstarted row with no open pull request, also
    /// none that it lost at a close and that somebody opened again (F4-J45).
    /// A refusal says what to do first.
    pub(crate) fn can_drop(&self, task_id: TaskId) -> Result<(), Refused> {
        let Some(task) = self.tasks.get(&task_id) else {
            return Err(Refused(format!("{task_id} is not a task")));
        };
        if self.has_live_attempt(task) {
            return Err(Refused(format!(
                "{task_id} has a live attempt: wait for the end of its run"
            )));
        }
        let is_open = |pr| self.landing(pr).is_some_and(LandingRecord::is_open);
        let open = task.prs.iter().find(|pr| is_open(pr));
        let why = match (&task.state, open) {
            (TaskState::Done { .. }, _) => format!("{task_id} is done already"),
            (TaskState::Dropped { .. }, _) => format!("{task_id} is dropped already"),
            _ if task.pr_intent.is_some() && self.gave_up_opening(task_id) => format!(
                "the core gave up opening the pull request of {task_id}: `core effect retry \
                 --reason <text>` tries it again. {task_id} cannot be dropped before that pull \
                 request is closed"
            ),
            _ if task.pr_intent.is_some() => format!(
                "the core still opens the pull request of {task_id}, which cannot be dropped \
                 before that pull request is closed"
            ),
            (TaskState::Running, Some(pr)) => format!(
                "{task_id} is running, with the open pull request {pr}: it cannot be dropped until \
                 the core can close its pull request. A close on GitHub does not help, because \
                 {task_id} then launches again as soon as a host has room"
            ),
            (TaskState::Running, None) => format!(
                "{task_id} is running: only a queued, paused or blocked task can be dropped"
            ),
            (_, Some(pr)) => format!(
                "{task_id} has the open pull request {pr}: close it on GitHub, and drop the task \
                 once `core status` no longer shows it"
            ),
            (
                TaskState::Queued { .. } | TaskState::Paused { .. } | TaskState::Blocked { .. },
                None,
            ) => match self.reopened_pr(task_id) {
                Some(pr) => format!(
                    "{pr}, which {task_id} lost when it was closed, is open again, and \
                     `core status` does not show it: close it on GitHub, and drop the task after \
                     the next poll"
                ),
                None => return Ok(()),
            },
        };
        Err(Refused(why))
    }

    /// An open pull request of the row that is not in its `prs`: a close ended
    /// that link, and no rule links it again.
    fn reopened_pr(&self, task_id: TaskId) -> Option<&PrRef> {
        self.landings
            .iter()
            .find(|record| record.task_id == task_id && record.is_open())
            .map(|record| &record.pr)
    }

    pub(crate) fn gave_up_opening(&self, task_id: TaskId) -> bool {
        self.failing_effects.iter().any(|failing| {
            failing.is_given_up()
                && matches!(failing.effect, Effect::OpenPr { task_id: of, .. } if of == task_id)
        })
    }
}

/// Ends each row whose drop was recorded, and every job that it still has.
/// The rules after it clean up, as for any row that ends.
pub(crate) fn drops(state: &State) -> Batch {
    let asked = |task: &&Task| task.drop.is_some() && task.state.is_unstarted();
    let Some(task) = state.tasks.values().find(asked) else {
        return Batch::new();
    };
    let ended = EventBody::TaskStateChanged(TaskStateChanged {
        task_id: task.task_id,
        from: task.state.clone(),
        to: TaskState::Dropped {
            reason: DropReason::User,
        },
        cause: TransitionCause::Dropped,
    });
    let active = task
        .jobs
        .iter()
        .filter_map(|id| state.jobs.get(id))
        .filter(|job| job.state == JobState::Active)
        .map(|job| finished(job, JobOutcome::Cancelled));
    std::iter::once(ended).chain(active).collect()
}
