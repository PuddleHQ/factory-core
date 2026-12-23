//! Flow 4 §2, the waiting filters: which rows and jobs are candidates.

use super::{Board, Candidate};
use crate::ids::TaskId;
use crate::model::{JobState, TaskState};
use crate::state::{Job, Owner, State, Task};

impl<'a> Board<'a> {
    /// Every candidate, unordered: the eligible rows, then the jobs that
    /// wait for an attempt themselves.
    pub fn candidates(&self) -> impl Iterator<Item = Candidate<'a>> {
        let state = self.state;
        let rows = state
            .tasks
            .values()
            .filter(|task| is_eligible(state, task))
            .map(Candidate::Row);
        let jobs = state
            .jobs
            .values()
            .filter_map(|job| waiting_job(state, job));
        rows.chain(jobs)
    }
}

/// §1.2, cut to the skeleton: `queued`, out of backoff, every dep `done`, no
/// decision awaited. A decision cannot be answered in the skeleton, so a row
/// with `needs` waits.
fn is_eligible(state: &State, task: &Task) -> bool {
    let TaskState::Queued { not_before } = task.state else {
        return false;
    };
    let done = |dep: &TaskId| {
        state
            .tasks
            .get(dep)
            .is_some_and(|t| matches!(t.state, TaskState::Done { .. }))
    };
    not_before.is_none_or(|t| state.now >= t) && task.needs.is_empty() && task.deps.iter().all(done)
}

/// Flow 4 §2 for a job without a task: `active`, no live attempt, and out
/// of backoff.
fn waiting_job<'a>(state: &State, job: &'a Job) -> Option<Candidate<'a>> {
    let Owner::Own {
        job: taskless,
        wait,
        ..
    } = &job.owner
    else {
        return None;
    };
    let idle = job.attempts.last().is_none_or(|a| !a.state.is_live());
    let due = wait.not_before.is_none_or(|t| state.now >= t);
    (job.state == JobState::Active && idle && due).then_some(Candidate::Job(job, taskless))
}
