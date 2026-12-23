//! Placing work: the launch queue and the driver's `unstick` (flow 5 §2).

use super::Batch;
use crate::event::EventBody;
use crate::ids::{AttemptRef, JobId, RepoName};
use crate::knobs;
use crate::model::{AttemptReason, Cause, JobState, TaskState, Taskless, TransitionCause, Work};
use crate::payload::{
    AttemptCreated, JobAssignPending, JobCreated, QueueHeld, ReservationCharged, TaskStateChanged,
    TaskUnstickCancelled, TokenMintOrdered,
};
use crate::placement::{Board, Candidate, Placement};
use crate::state::{AttemptState, Job, Owner, Refused, State, Task};

/// Decision D: `contents:write`, plus `workflows` only when the declared
/// footprint includes `.github/workflows`.
pub(crate) fn token_permissions(task: &Task) -> Vec<String> {
    let workflows = task
        .footprint
        .files
        .iter()
        .any(|f| f.starts_with(".github/workflows"));
    let mut permissions = vec!["contents:write".to_owned()];
    if workflows {
        permissions.push("workflows".to_owned());
    }
    permissions
}

/// §3.9, F5-J15: a job that writes no branch only reads its repo.
fn read_only(job: &Taskless) -> Option<(RepoName, Vec<String>)> {
    let repo = job.work.repo()?.clone();
    Some((repo, vec![knobs::READ_PERMISSION.to_owned()]))
}

/// The repo and the permissions of a job's GitHub token. `None` for the
/// job of a task the state does not hold, and for a job that reads no repo.
pub(crate) fn token_scope(state: &State, job: &Job) -> Option<(RepoName, Vec<String>)> {
    match &job.owner {
        Owner::Task { task_id, .. } => {
            let task = state.tasks.get(task_id)?;
            Some((task.repo.clone(), token_permissions(task)))
        }
        Owner::Own { job, .. } => read_only(job),
    }
}

/// A new job for `work`. Its id is the sequence number its `job.created`
/// gets as the next event (F5-J1).
fn job_created(state: &State, work: Work) -> (JobId, EventBody) {
    let job_id = JobId(state.last_seq + 1);
    let kind = work.kind();
    let created = EventBody::JobCreated(JobCreated {
        job_id,
        tier: work.tier(),
        work,
        limits: kind.limits(),
        schema: kind.schema().to_owned(),
    });
    (job_id, created)
}

/// The next attempt of a job that exists.
fn next_attempt(job: &Job) -> Option<(AttemptRef, AttemptReason)> {
    // A job past `u32::MAX` attempts has no next attempt to number.
    let attempt = u32::try_from(job.attempts.len() + 1).ok()?;
    let at = AttemptRef {
        job_id: job.job_id,
        attempt,
    };
    Some((at, relaunch_reason(job)))
}

/// Why the job's next attempt exists, from how its last one ended.
fn relaunch_reason(job: &Job) -> AttemptReason {
    match job.attempts.last().map(|attempt| &attempt.state) {
        Some(AttemptState::Dead {
            cause: Cause::Checkpoint,
            ..
        }) => AttemptReason::Checkpoint,
        Some(AttemptState::Dead {
            cause: Cause::CoreRestart,
            ..
        }) => AttemptReason::CoreRestart,
        Some(AttemptState::Dead { cause, .. }) if cause.is_infrastructure() => AttemptReason::Infra,
        Some(AttemptState::Rejected { .. }) => AttemptReason::Rejected,
        Some(_) => AttemptReason::Relaunch,
        None => AttemptReason::First,
    }
}

/// The dispatch transaction of flow 5 §2.2, in its order. A row's relaunch
/// reuses the task's active job, and a row with none starts a new job. A
/// job that waited in the queue has its `job.created` already.
fn dispatch(state: &State, candidate: Candidate<'_>, placement: Placement, unstick: bool) -> Batch {
    let mut out = Vec::new();
    // The job the attempt belongs to, or the row that needs a new job.
    let (job, task, token) = match candidate {
        Candidate::Row(task) => {
            let active = task
                .current_job
                .and_then(|id| state.jobs.get(&id))
                .filter(|job| job.state == JobState::Active && !unstick);
            let token = (task.repo.clone(), token_permissions(task));
            (active.ok_or(task), Some(task), Some(token))
        }
        Candidate::Job(job, taskless) => (Ok(job), None, read_only(taskless)),
    };
    let (at, reason) = match job {
        Ok(job) => {
            let Some(next) = next_attempt(job) else {
                return out;
            };
            next
        }
        Err(row) => {
            let (job_id, created) = job_created(
                state,
                Work::Task {
                    kind: row.kind,
                    task_id: row.task_id,
                },
            );
            out.push(created);
            let reason = if unstick {
                AttemptReason::Unstick
            } else {
                AttemptReason::First
            };
            (AttemptRef { job_id, attempt: 1 }, reason)
        }
    };
    out.push(EventBody::AttemptCreated(AttemptCreated {
        at,
        host_id: placement.host_id.clone(),
        runtime: placement.runtime,
        model: placement.model,
        reason,
    }));
    out.push(EventBody::ReservationCharged(ReservationCharged {
        at,
        task_id: task.map(|task| task.task_id),
        host_id: placement.host_id.clone(),
        class: placement.class,
        size: placement.size,
    }));
    if let Some(task) = task.filter(|task| task.state != TaskState::Running) {
        out.push(EventBody::TaskStateChanged(TaskStateChanged {
            task_id: task.task_id,
            from: task.state.clone(),
            to: TaskState::Running,
            cause: if unstick {
                TransitionCause::Unstick
            } else {
                TransitionCause::Dispatch
            },
        }));
    }
    out.push(EventBody::JobAssignPending(JobAssignPending {
        at,
        host_id: placement.host_id,
    }));
    // A job that reads no repo gets no token.
    out.extend(token.map(|(repo, permissions)| {
        EventBody::TokenMintOrdered(TokenMintOrdered {
            at,
            repo,
            permissions,
        })
    }));
    out
}

/// A requested job without a task is created, and then waits in the launch
/// queue for a host like a row (flow 5 §1.1).
pub(crate) fn requests(state: &State) -> Batch {
    state
        .job_requests
        .first()
        .map(|job| job_created(state, Work::Taskless(job.clone())).1)
        .into_iter()
        .collect()
}

/// J98: the driver's `unstick` creates a new worker job on the task's
/// branch. It is placed outside the launch queue: no filter and no queue
/// order. The gates hold it as they hold a launch of its row (F4-J33).
///
/// An unstick that waits is cancelled once its task leaves the condition it
/// clears, for example when the red PR merges while no host fits.
pub(crate) fn unstick(state: &State) -> Batch {
    if let Some((task, Refused(reason))) = state
        .unsticks()
        .find_map(|task| Some((task, state.unstick_applies(task).err()?)))
    {
        return vec![EventBody::TaskUnstickCancelled(TaskUnstickCancelled {
            task_id: task.task_id,
            reason,
        })];
    }
    let mut waiting = state.unsticks().map(Candidate::Row).peekable();
    if waiting.peek().is_none() {
        return Vec::new();
    }
    let board = Board::of(state);
    waiting
        .find_map(|row| Some(dispatch(state, row, board.place(&row).ok()?, true)))
        .unwrap_or_default()
}

/// Walks the launch queue in order and places the first candidate that every
/// gate passes. One that is held does not block a smaller one behind it (J56).
pub(crate) fn launch(state: &State) -> Batch {
    let board = Board::of(state);
    board
        .queue()
        .into_iter()
        .find_map(|c| Some(dispatch(state, c, board.place(&c).ok()?, false)))
        .unwrap_or_default()
}

/// Flow 4 §6 step 3: records what holds each row, job and `unstick` that did
/// not launch, once it is another reason than the one on record.
///
/// It runs after `launch` finds nothing more to place, so a wait that ends in
/// the pass that began it records nothing.
pub(crate) fn held(state: &State) -> Batch {
    Board::of(state)
        .held()
        .filter(|held| {
            !held
                .recorded
                .is_some_and(|last| last.same_subject(&held.binding))
        })
        .map(|held| {
            EventBody::QueueHeld(QueueHeld {
                subject: held.waiter,
                binding: held.binding,
            })
        })
        .collect()
}
