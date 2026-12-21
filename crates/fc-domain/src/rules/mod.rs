//! The rules of the skeleton. Each rule reads the state and returns one
//! batch of decisions for the first subject it finds, or nothing. `decide`
//! applies the batch and asks again, until no rule has anything to add.

use crate::event::EventBody;
use crate::ids::{AttemptRef, Span, TaskId, Timestamp};
use crate::knobs;
use crate::model::{
    Alert, AlertKind, AttestedBy, BlockedReason, Cause, JobOutcome, ReleaseCause, Subject,
    TaskState, TransitionCause,
};
use crate::payload::{DeathClassified, JobFinished, ReservationReleased, TaskStateChanged};
use crate::state::{Attempt, Job, State};
use serde::Serialize;

pub(crate) mod alerts;
pub(crate) mod attempts;
pub(crate) mod dispatch;
pub(crate) mod hosts;
pub(crate) mod landing;

pub(crate) type Batch = Vec<EventBody>;

pub(crate) type Rule = fn(&State) -> Batch;

/// In evaluation order. A rule earlier in the list settles before a later
/// one reads its outcome: a death is classified before the queue is placed.
pub(crate) const RULES: &[Rule] = &[
    hosts::sessions,
    hosts::orphans,
    hosts::undelivered,
    hosts::strays,
    attempts::brief_refusals,
    hosts::liveness,
    attempts::limit_signals,
    attempts::rejects,
    attempts::results,
    attempts::deaths,
    attempts::hung,
    attempts::not_started,
    attempts::token_requests,
    landing::duplicates,
    landing::pr_links,
    landing::closed_prs,
    landing::disarm,
    landing::lander,
    landing::done,
    landing::cleanup,
    attempts::token_revokes,
    dispatch::unstick,
    dispatch::launch,
    alerts::raise,
    alerts::refused_input,
];

fn at(job: &Job, attempt: &Attempt) -> AttemptRef {
    AttemptRef {
        job_id: job.job_id,
        attempt: attempt.no,
    }
}

/// The wire name of a closed-set value, for an alert's detail.
fn name<T: Serialize>(value: T) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(name)) => name,
        _ => String::new(),
    }
}

/// Releases the attempt's reservation with its measured peaks, if it is
/// still charged.
fn release(job: &Job, attempt: &Attempt, cause: ReleaseCause) -> Option<EventBody> {
    let charged = attempt
        .reservation
        .as_ref()
        .is_some_and(|r| r.released.is_none());
    charged.then(|| {
        EventBody::ReservationReleased(ReservationReleased {
            at: at(job, attempt),
            cause,
            peaks: attempt.peaks,
        })
    })
}

/// Jitter from the task id, so a replay gives the same time (G12).
fn jitter(task_id: TaskId) -> Span {
    Span::secs((task_id.0 % 60).cast_signed())
}

/// Ends an attempt as dead and decides what its task does next (flow 5
/// §7.1–7.3). `usage_reset` is the reset time of a `usage` death.
fn death(
    state: &State,
    job: &Job,
    attempt: &Attempt,
    cause: Cause,
    attested_by: AttestedBy,
    usage_reset: Option<Timestamp>,
) -> Batch {
    let counted = cause.counts();
    let mut out = vec![EventBody::DeathClassified(DeathClassified {
        at: at(job, attempt),
        cause,
        attested_by,
        counted,
    })];
    out.extend(release(job, attempt, ReleaseCause::Dead));
    if cause == Cause::Cancelled {
        out.push(EventBody::JobFinished(JobFinished {
            job_id: job.job_id,
            outcome: JobOutcome::Cancelled,
        }));
        return out;
    }
    let Some(task) = state
        .tasks
        .get(&job.task_id)
        .filter(|t| t.state == TaskState::Running)
    else {
        return out;
    };
    let transition = |to, cause| {
        EventBody::TaskStateChanged(TaskStateChanged {
            task_id: task.task_id,
            from: TaskState::Running,
            to,
            cause,
        })
    };
    let subject = Subject::Task {
        task_id: task.task_id,
    };

    // The third counted death: two relaunches are spent (§7.3). The skeleton
    // has no investigator, so the row blocks and alerts (J98).
    if counted && job.counted_deaths >= knobs::RELAUNCH_MAX {
        out.push(transition(
            TaskState::Blocked {
                reason: BlockedReason::RelaunchCap,
            },
            TransitionCause::RelaunchCap,
        ));
        out.push(EventBody::JobFinished(JobFinished {
            job_id: job.job_id,
            outcome: JobOutcome::Failed,
        }));
        out.push(EventBody::AlertRaised(Alert {
            kind: AlertKind::RelaunchCap,
            subject,
            detail: format!("{}: {} counted deaths", job.job_id, job.counted_deaths + 1),
        }));
        return out;
    }

    let not_before = match cause {
        Cause::Usage => usage_reset,
        Cause::Network | Cause::Unknown => {
            let [.., longest] = knobs::BACKOFF;
            let backoff = usize::try_from(task.backoff_step)
                .ok()
                .and_then(|step| knobs::BACKOFF.get(step).copied())
                .unwrap_or(longest);
            Some(state.now + backoff + jitter(task.task_id))
        }
        Cause::HostLost
        | Cause::RuntimeDropped
        | Cause::CoreRestart
        | Cause::Cancelled
        | Cause::Checkpoint
        | Cause::InvalidResult
        | Cause::BudgetExceeded => None,
    };
    out.push(transition(
        TaskState::Queued { not_before },
        TransitionCause::Relaunch,
    ));
    if cause.is_infrastructure() && task.infra_streak + 1 == knobs::INFRA_REQUEUE_ALERT {
        out.push(EventBody::AlertRaised(Alert {
            kind: AlertKind::InfraRequeues,
            subject,
            detail: format!(
                "{} infrastructure requeues in a row",
                knobs::INFRA_REQUEUE_ALERT
            ),
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wire_name_of_a_value_that_is_not_a_string_is_empty() {
        assert_eq!(name(Cause::HostLost), "host-lost");
        assert_eq!(name(42), "");
    }
}
