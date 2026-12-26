//! Flow 4 §2, the waiting filters: which rows and jobs are candidates, and
//! what holds the others.

use super::{Board, Candidate, Waiting};
use crate::binding::Binding;
use crate::ids::Timestamp;
use crate::model::{JobState, TaskState};
use crate::rules::repair_holds;
use crate::state::{Job, Owner, State, Task};

impl<'a> Board<'a> {
    /// Every candidate, unordered: the rows, then the jobs without a task.
    pub fn candidates(&self) -> impl Iterator<Item = Candidate<'a>> {
        self.waiting()
            .filter(|waiting| waiting.filter.is_none())
            .map(|waiting| waiting.candidate)
    }

    /// Whether nothing is a candidate (flow 4 §2, *dry*). A queue that only a
    /// gate holds is not dry (F4-J2).
    #[must_use]
    pub fn queue_is_dry(&self) -> bool {
        self.candidates().next().is_none()
    }

    /// Everything that waits for an attempt.
    pub(super) fn waiting(&self) -> impl Iterator<Item = Waiting<'a>> {
        let state = self.state;
        let rows = state
            .tasks
            .values()
            .filter_map(|task| waiting_row(state, task));
        let jobs = state
            .jobs
            .values()
            .filter_map(|job| waiting_job(state, job));
        rows.chain(jobs)
    }
}

/// A `queued` row.
fn waiting_row<'a>(state: &State, task: &'a Task) -> Option<Waiting<'a>> {
    let TaskState::Queued { not_before } = task.state else {
        return None;
    };
    let filter = backoff(state, not_before)
        .or_else(|| unmet_deps(state, task))
        .or_else(|| unmet_needs(state, task))
        .or_else(|| state.milestone_hold(task))
        .or_else(|| repair_holds::hold(state, task));
    Some(Waiting {
        candidate: Candidate::Row(task),
        filter,
        recorded: task.held.as_ref(),
    })
}

/// A job without a task that is `active` and has no live attempt.
fn waiting_job<'a>(state: &State, job: &'a Job) -> Option<Waiting<'a>> {
    let Owner::Own {
        job: taskless,
        wait,
        ..
    } = &job.owner
    else {
        return None;
    };
    let idle = job.attempts.last().is_none_or(|a| !a.state.is_live());
    (job.state == JobState::Active && idle).then(|| Waiting {
        candidate: Candidate::Job(job, taskless),
        filter: backoff(state, wait.not_before),
        recorded: wait.held.as_ref(),
    })
}

fn backoff(state: &State, not_before: Option<Timestamp>) -> Option<Binding> {
    not_before
        .filter(|until| state.now < *until)
        .map(|until| Binding::Backoff { until })
}

fn unmet_deps(state: &State, task: &Task) -> Option<Binding> {
    let tasks = state.unmet_deps(task);
    (!tasks.is_empty()).then_some(Binding::Deps { tasks })
}

fn unmet_needs(state: &State, task: &Task) -> Option<Binding> {
    let decisions = state.unmet_needs(task);
    (!decisions.is_empty()).then_some(Binding::Needs { decisions })
}
