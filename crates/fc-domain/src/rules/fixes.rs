//! A fix row, which repairs the pull request of another row: what the gates
//! treat as a repair (flow 4 §4), and its end (flow 1 §4, flow 6 §7). Its runs
//! end like those of any row.

use super::{Batch, cancelled_jobs, duplicates, repair_holds, reviews, stopped};
use crate::binding::Waiter;
use crate::event::EventBody;
use crate::ids::PrRef;
use crate::model::{
    DropReason, FixOf, JobState, KillReason, LandingState, TaskState, TransitionCause,
};
use crate::payload::TaskStateChanged;
use crate::state::{BranchRun, Job, LandingRecord, State, Task};

impl State {
    /// Whether what waits is a repair: a fix row, the review of a head that one
    /// pushed, or the investigator of its deaths. No pace, no file and no area holds
    /// it, and of the STOPs only a hard one and the one on the repairs (F4-J7, F4-J84,
    /// F4-J86).
    pub(crate) fn is_repair(&self, waiter: Waiter) -> bool {
        let row = match waiter {
            Waiter::Task { task_id } => self.tasks.get(&task_id),
            Waiter::Job { job_id } => {
                let own = self.jobs.get(&job_id).and_then(Job::own);
                own.and_then(|(taskless, _)| self.row_behind(taskless))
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
/// | is closed, or merged into another branch, or its owner ended | `dropped: pr-closed` |
/// | is open, and another row writes its branch next | `done`, with `finished_by` that row |
/// | is open, and needs no repair any more | `done`, when the row waits for its launch |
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
            if rests && state.waits_after_merge(record).is_some() {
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
            let next = next_writer(state, owner).filter(|next| next.task_id != row.task_id);
            let finished_by = next.map(|next| next.task_id);
            let cause = if finished_by.is_some() {
                TransitionCause::FinishedBy
            } else if repair_holds::is_not_needed(state, record?, row, fix) {
                TransitionCause::NotNeeded
            } else {
                return None;
            };
            (TaskState::Done { finished_by }, cause)
        }
    };
    let live = state.current_attempt(row);
    if let Some((job, attempt)) = live.filter(|(_, attempt)| attempt.state.is_live()) {
        return stopped(state, job, attempt, KillReason::Cancelled);
    }
    let is_dropped = matches!(to, TaskState::Dropped { .. });
    let told = is_dropped.then(|| duplicates::told_of_the_drop(state, row));
    let ended = EventBody::TaskStateChanged(TaskStateChanged {
        task_id: row.task_id,
        from: row.state.clone(),
        to,
        cause,
    });
    let ended = std::iter::once(ended).chain(cancelled_jobs(state, row));
    Some(ended.chain(told.flatten()).collect())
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

/// What a fix row at rest waits for. The core cannot start it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FixWait {
    /// The merge of the pull request that it repaired.
    Merge { pr: PrRef },
    /// The first new run on the integration branch after the merge.
    NewRun { branch: String },
    /// A new run of this workflow that passes. The last one, `run_id`, failed.
    Green {
        branch: String,
        workflow: String,
        run_id: u64,
    },
}

impl std::fmt::Display for FixWait {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Merge { pr } => write!(f, "waits for the merge of {pr}"),
            Self::NewRun { branch } => write!(f, "waits for the first new run on {branch}"),
            Self::Green {
                branch,
                workflow,
                run_id,
            } => write!(
                f,
                "waits for {workflow} to pass on {branch}, where its run {run_id} failed"
            ),
        }
    }
}

impl State {
    /// What `row` waits for, when it is a fix row at rest. `None` for any other
    /// row.
    #[must_use]
    pub fn fix_waits_for(&self, row: &Task) -> Option<FixWait> {
        let rests = row.state == TaskState::Running && !self.has_live_attempt(row);
        let fix = row.fix_of.as_ref().filter(|_| rests)?;
        let record = self.landing(&fix.pr_ref())?;
        if record.state == LandingState::Merged {
            return self.waits_after_merge(record);
        }
        let pr = fix.pr_ref();
        Some(FixWait::Merge { pr })
    }

    /// What is missing until the integration branch is green by what ran on it
    /// since the merge. A workflow whose newest run is the one of the merge says
    /// nothing of it, green or red (F6-J165).
    fn waits_after_merge(&self, record: &LandingRecord) -> Option<FixWait> {
        let repo = self.repos.get(&record.pr.repo)?;
        let branch = repo.integration_branch.clone();
        let is_news = |(workflow, run): &(&String, &BranchRun)| {
            record.runs_at_merge.get(*workflow) != Some(&run.head_sha)
        };
        let mut news = repo.branch_runs.iter().filter(is_news).peekable();
        if news.peek().is_none() {
            return Some(FixWait::NewRun { branch });
        }
        let (workflow, run) = news.find(|(_, run)| !run.conclusion.passes())?;
        Some(FixWait::Green {
            branch,
            workflow: workflow.clone(),
            run_id: run.run_id,
        })
    }
}
