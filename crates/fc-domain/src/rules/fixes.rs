//! A fix row, which repairs the pull request of another row: what the gates
//! treat as a repair (flow 4 §4), and its end (flow 1 §4, flow 6 §7). Its runs
//! end like those of any row.

use super::{Batch, cancelled_jobs, reviews, stopped};
use crate::binding::Waiter;
use crate::event::EventBody;
use crate::model::{
    DropReason, FixOf, JobState, KillReason, LandingState, TaskState, TransitionCause,
};
use crate::payload::TaskStateChanged;
use crate::state::{LandingRecord, State, Task};

impl State {
    /// Whether what waits is a repair: a fix row, or the review of a head that
    /// one pushed. No STOP on launches, no pace, no file and no area holds it
    /// (F4-J7).
    pub(crate) fn is_repair(&self, waiter: Waiter) -> bool {
        let row = match waiter {
            Waiter::Task { task_id } => self.tasks.get(&task_id),
            Waiter::Job { job_id } => {
                let head = self.jobs.get(&job_id).and_then(reviews::subject);
                head.and_then(|head| reviews::row_of_head(self, head))
            }
        };
        row.is_some_and(|row| row.fix_of.is_some())
    }
}

/// Ends the first fix row that is over. A live attempt is stopped first, so the
/// row keeps the branch until its run has ended.
///
/// | the pull request | the fix row |
/// |---|---|
/// | is merged | `done` once the integration branch is green after it, or at once when the row would launch again |
/// | is closed, or its owner ended | `dropped: pr-closed` |
/// | is open, and another row writes its branch next | `done`, with `finished_by` that row |
pub(crate) fn ends(state: &State) -> Batch {
    state
        .tasks
        .values()
        .filter(|row| !row.state.is_terminal())
        .find_map(|row| end(state, row, row.fix_of.as_ref()?))
        .unwrap_or_default()
}

fn end(state: &State, row: &Task, fix: &FixOf) -> Option<Batch> {
    let record = state.landing(&fix.pr_ref());
    let merged = record.filter(|record| record.state == LandingState::Merged);
    let owner = record
        .filter(|record| record.is_open())
        .and_then(|record| reviews::row(state, record))
        .filter(|owner| owner.task_id == fix.task_id && !was_stopped(state, row));
    let (to, cause) = match (merged, owner) {
        (Some(record), _) => {
            let rests = row.state == TaskState::Running && !state.has_live_attempt(row);
            if rests && !is_green_since(state, record) {
                return None;
            }
            let done = TaskState::Done { finished_by: None };
            (done, TransitionCause::PrsMerged)
        }
        (None, None) => {
            let reason = DropReason::PrClosed;
            (TaskState::Dropped { reason }, TransitionCause::PrClosed)
        }
        (None, Some(owner)) => {
            let next = next_writer(state, owner).filter(|next| next.task_id != row.task_id)?;
            let finished_by = Some(next.task_id);
            (TaskState::Done { finished_by }, TransitionCause::FinishedBy)
        }
    };
    let live = state.current_attempt(row);
    if let Some((job, attempt)) = live.filter(|(_, attempt)| attempt.state.is_live()) {
        return stopped(state, job, attempt, KillReason::Cancelled);
    }
    let ended = EventBody::TaskStateChanged(TaskStateChanged {
        task_id: row.task_id,
        from: row.state.clone(),
        to,
        cause,
    });
    let jobs = cancelled_jobs(state, row);
    Some(std::iter::once(ended).chain(jobs).collect())
}

/// Whether the core stopped the last run of the row. Only the end of its pull
/// request does that, and the order is final, also when somebody opens the pull
/// request again (F6-J162).
fn was_stopped(state: &State, row: &Task) -> bool {
    let last = row.jobs.last().and_then(|id| state.jobs.get(id));
    last.is_some_and(|job| job.state == JobState::Cancelled)
}

/// The one row that may write the branch of `owner` next (F6-J161): the fix row
/// that runs, then `owner` when it runs or is to launch, then the newest fix row.
fn next_writer<'a>(state: &'a State, owner: &'a Task) -> Option<&'a Task> {
    let launches = matches!(owner.state, TaskState::Queued { .. }) || owner.unstick.is_some();
    state
        .live_fix_of(owner)
        .or_else(|| (launches || state.has_live_attempt(owner)).then_some(owner))
        .or_else(|| state.fixes_of(owner.task_id).next_back())
}

/// Whether the integration branch is green by what ran on it since the merge.
/// A workflow whose newest run is the one of the merge says nothing of it, green
/// or red (F6-J165).
fn is_green_since(state: &State, record: &LandingRecord) -> bool {
    let repo = state.repos.get(&record.pr.repo);
    let runs = repo.into_iter().flat_map(|repo| &repo.branch_runs);
    let mut news = runs
        .filter(|(workflow, run)| record.runs_at_merge.get(*workflow) != Some(&run.head_sha))
        .map(|(_, run)| run.conclusion.passes())
        .peekable();
    news.peek().is_some() && news.all(|passes| passes)
}
