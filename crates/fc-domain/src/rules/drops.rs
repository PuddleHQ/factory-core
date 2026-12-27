//! `core task drop` (flow 4 §2, F4-J24): which row it takes, and the end of
//! that row.

use super::{Batch, cancelled_jobs, duplicates, landing, reviews};
use crate::event::EventBody;
use crate::ids::{PrRef, TaskId};
use crate::model::{CloseReason, DropReason, Effect, TaskState, TransitionCause};
use crate::payload::TaskStateChanged;
use crate::state::{LandingRecord, Refused, State, Task};

fn close_first(pr: &PrRef, task_id: TaskId) -> String {
    format!(
        "{pr}, which {task_id} lost when it was closed, is open again, and `core status` does not \
         show it: close it on GitHub, and drop the task after the next poll"
    )
}

impl State {
    /// The checks of a drop: a row that is not running, one whose pull request
    /// somebody merged into another branch (F6-J186), or one that waits for
    /// a pull request of which a review failed (F6-J34), also while the next
    /// one waits or runs: the tick of the drop can create that one. It has no
    /// live attempt, no pull request that the core still opens, and none that it
    /// lost at a close and that somebody opened again (F4-J45): the core closes
    /// neither. For a row of a replaced ruling or a withdrawn goal it closes both, so that row
    /// is taken once there is no pull request that a person can close. One that undoes an
    /// option is taken when no poll can read what it has open, because others wait for its
    /// end. A refusal says what to do first.
    pub(crate) fn can_drop(&self, task_id: TaskId) -> Result<(), Refused> {
        let Some(task) = self.tasks.get(&task_id) else {
            return Err(Refused(format!("{task_id} is not a task")));
        };
        if let Some(writer) = self.writer_of(task) {
            let why = writer.is_at_work_on(task_id);
            return Err(Refused(format!("{why}: wait for the end of its run")));
        }
        let open = || {
            let records = task.prs.iter().filter_map(|pr| self.landing(pr));
            records.filter(|record| record.is_open())
        };
        let why = match (&task.state, open().next()) {
            (TaskState::Done { .. }, _) => format!("{task_id} is done already"),
            (TaskState::Dropped { .. }, _) => format!("{task_id} is dropped already"),
            // Nobody needs its work, so no retry has to come first (F2-J164).
            _ if self.unwanted(task).is_some() && self.has_no_pr_to_close(task) => {
                return Ok(());
            }
            _ if self.has_only_unreadable_prs(task) && self.undoes(task_id).is_some() => {
                match self.reopened_pr(task, |record| record.unreadable.is_none()) {
                    Some(pr) => close_first(pr, task_id),
                    None => return Ok(()),
                }
            }
            _ if self.is_to_open(task) && self.gave_up_opening(task_id) => format!(
                "the core gave up opening the pull request of {task_id}: `core effect retry \
                 --reason <text>` tries it again. {task_id} cannot be dropped before `core \
                 status` shows that pull request"
            ),
            _ if self.is_to_open(task) => match self.starts_no_new_run(task) {
                Some(way_out) => format!("{task_id} cannot be dropped yet. {way_out}"),
                None => format!(
                    "the core still opens the pull request of {task_id}, which cannot be dropped \
                     before `core status` shows that pull request"
                ),
            },
            (TaskState::Running, Some(first))
                if !open().any(|pr| reviews::has_failed_before(self, pr)) =>
            {
                let after_a_close = self.starts_no_new_run(task).unwrap_or_else(|| {
                    format!(
                        "A close on GitHub does not help, because {task_id} then launches again as \
                         soon as a host has room"
                    )
                });
                format!(
                    "{task_id} is running, with the open pull request {}: a running task is \
                     dropped only when a review of the current head of its pull request failed \
                     and none has given a verdict on that head. {after_a_close}",
                    first.pr
                )
            }
            // A fix row at rest waits for its pull request or for a run of the
            // integration branch, and holds nothing (F6-J164).
            (TaskState::Running, None) if task.fix_of.is_some() => return Ok(()),
            // Whoever merged the work into another branch can want it only there
            // (F6-J186).
            (TaskState::Running, None) if self.waits_after_merge_elsewhere(task) => return Ok(()),
            (TaskState::Running, None) => format!(
                "{task_id} is running: only a queued, paused or blocked task can be dropped"
            ),
            (
                TaskState::Queued { .. }
                | TaskState::Paused { .. }
                | TaskState::Blocked { .. }
                | TaskState::Running,
                _,
            ) => match self.reopened_pr(task, |_| true) {
                Some(pr) => close_first(pr, task_id),
                None => return Ok(()),
            },
        };
        Err(Refused(why))
    }

    /// An open pull request of the row that is not in its `prs`: a close ended
    /// that link, and no rule links it again.
    fn reopened_pr<'a>(
        &'a self,
        task: &'a Task,
        is_one: impl Fn(&LandingRecord) -> bool,
    ) -> Option<&'a PrRef> {
        let mut open = self.prs_of(task).filter(|record| record.is_open());
        let found = open.find(|record| !task.prs.contains(&record.pr) && is_one(record));
        found.map(|record| &record.pr)
    }

    /// Whether the row waits for a pull request that the core is to open. One that the
    /// core gave up holds it only until another job of the row starts, whose result
    /// says what is to be opened (F6-J189). The request stays on record, because a
    /// pull request can be there all the same (F6-J140).
    pub(crate) fn is_to_open(&self, task: &Task) -> bool {
        task.pr_intent.as_ref().is_some_and(|intent| {
            task.current_job == Some(intent.at.job_id) || !self.gave_up_opening(task.task_id)
        })
    }

    /// Whether no close on GitHub can end the row: the core gave up opening its pull
    /// request, or cannot read any that is open.
    pub(crate) fn has_no_pr_to_close(&self, row: &Task) -> bool {
        self.gave_up_opening(row.task_id) || self.has_only_unreadable_prs(row)
    }

    /// Whether pull requests of the row are open and no poll can read one of them, as when
    /// they were deleted.
    pub(crate) fn has_only_unreadable_prs(&self, row: &Task) -> bool {
        let linked = row.prs.iter().filter_map(|pr| self.landing(pr));
        let mut open = linked.filter(|record| record.is_open()).peekable();
        open.peek().is_some() && open.all(|record| record.unreadable.is_some())
    }

    pub(crate) fn gave_up_opening(&self, task_id: TaskId) -> bool {
        self.failing_effects.iter().any(|failing| {
            failing.is_given_up()
                && matches!(failing.effect, Effect::OpenPr { task_id: of, .. } if of == task_id)
        })
    }
}

/// Ends each row whose drop was recorded, and every job that it still has, and
/// closes its open pull requests. The rules after it clean up, as for any row
/// that ends.
pub(crate) fn drops(state: &State) -> Batch {
    let asked = |task: &&Task| task.drop.is_some() && !task.state.is_terminal();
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
    std::iter::once(ended)
        .chain(cancelled_jobs(state, task))
        .chain(landing::closes(state, task, CloseReason::Dropped))
        .chain(duplicates::told_of_the_drop(state, task))
        .collect()
}
