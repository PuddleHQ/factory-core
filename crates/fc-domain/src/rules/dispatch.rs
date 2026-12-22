//! Placing work: the launch queue and the driver's `unstick` (flow 5 §2).

use super::Batch;
use crate::event::EventBody;
use crate::ids::{AttemptRef, JobId};
use crate::knobs;
use crate::model::{AttemptReason, Cause, JobState, StopScope, TaskState, TransitionCause};
use crate::payload::{
    AttemptCreated, JobAssignPending, JobCreated, ReservationCharged, TaskStateChanged,
    TaskUnstickCancelled, TokenMintOrdered,
};
use crate::placement::{Placement, launch_queue, place};
use crate::state::{AttemptState, Job, Refused, State, Task};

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

/// The dispatch transaction of flow 5 §2.2, in its order. A relaunch reuses
/// the task's active job; anything else starts a new job, whose id is the
/// sequence number its `job.created` gets.
fn dispatch(state: &State, task: &Task, placement: Placement, unstick: bool) -> Batch {
    let active = task
        .current_job
        .and_then(|id| state.jobs.get(&id))
        .filter(|job| job.state == JobState::Active && !unstick);
    let mut out = Vec::new();
    let (at, reason) = if let Some(job) = active {
        // A job past `u32::MAX` attempts has no next attempt to number.
        let Ok(attempt) = u32::try_from(job.attempts.len() + 1) else {
            return out;
        };
        (
            AttemptRef {
                job_id: job.job_id,
                attempt,
            },
            relaunch_reason(job),
        )
    } else {
        let job_id = JobId(state.last_seq + 1);
        out.push(EventBody::JobCreated(JobCreated {
            job_id,
            kind: task.kind,
            tier: task.kind.tier(),
            task_id: task.task_id,
            limits: knobs::WORKER_LIMITS,
            schema: knobs::WORKER_SCHEMA.to_owned(),
        }));
        let reason = if unstick {
            AttemptReason::Unstick
        } else {
            AttemptReason::First
        };
        (AttemptRef { job_id, attempt: 1 }, reason)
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
        task_id: task.task_id,
        host_id: placement.host_id.clone(),
        class: placement.class,
        size: placement.size,
    }));
    if task.state != TaskState::Running {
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
    out.push(EventBody::TokenMintOrdered(TokenMintOrdered {
        at,
        repo: task.repo.clone(),
        permissions: token_permissions(task),
    }));
    out
}

/// J98: the driver's `unstick` creates a new worker job on the task's
/// branch. It is placed outside the launch queue: no eligibility check and
/// no queue order. A hard STOP, host placement and pool admission still
/// apply (flow 1 refusal 3).
///
/// An unstick that waits is cancelled once its task leaves the condition it
/// clears, for example when the red PR merges while no host fits.
pub(crate) fn unstick(state: &State) -> Batch {
    let waiting = || state.tasks.values().filter(|task| task.unstick.is_some());
    if let Some((task, Refused(reason))) =
        waiting().find_map(|task| Some((task, state.unstick_applies(task).err()?)))
    {
        return vec![EventBody::TaskUnstickCancelled(TaskUnstickCancelled {
            task_id: task.task_id,
            reason,
        })];
    }
    if state.stop_is_on(StopScope::Hard) {
        return Vec::new();
    }
    waiting()
        .find_map(|task| Some(dispatch(state, task, place(state, task).ok()?, true)))
        .unwrap_or_default()
}

/// Walks the launch queue in order and places the first row that fits. A
/// row that does not fit does not block a smaller row behind it (J56).
pub(crate) fn launch(state: &State) -> Batch {
    if state.stop_is_on(StopScope::Hard) {
        return Vec::new();
    }
    launch_queue(state)
        .into_iter()
        .find_map(|task| Some(dispatch(state, task, place(state, task).ok()?, false)))
        .unwrap_or_default()
}
