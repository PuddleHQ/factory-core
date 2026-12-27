//! The rules of the skeleton. Each rule reads the state and returns one
//! batch of decisions for the first subject it finds, or nothing. `decide`
//! applies the batch and asks again, until no rule has anything to add.

use crate::event::EventBody;
use crate::ids::{AttemptRef, Timestamp};
use crate::knobs;
use crate::model::{
    Alert, AlertKind, AttestedBy, BlockedReason, Cause, JobOutcome, JobState, KillReason,
    ReleaseCause, Subject, TaskState, TransitionCause,
};
use crate::payload::{
    AttemptKillOrdered, DeathClassified, JobFinished, ReservationReleased, TaskStateChanged,
};
use crate::state::{Attempt, AttemptState, Job, Owner, State, Task};
use serde::Serialize;

pub(crate) mod ahead;
pub(crate) mod alerts;
pub(crate) mod attempts;
pub(crate) mod carry;
pub(crate) mod dispatch;
pub(crate) mod drafts;
pub(crate) mod drops;
mod duplicates;
pub(crate) mod edges;
pub(crate) mod effects;
pub(crate) mod fill;
mod fixer;
pub(crate) mod fixes;
pub(crate) mod gate;
pub(crate) mod holds;
pub(crate) mod hosts;
pub(crate) mod investigator;
pub(crate) mod judges;
pub(crate) mod landing;
mod milestones;
pub(crate) mod old_rulings;
mod raise;
pub(crate) mod redesign;
pub(crate) mod repair_holds;
mod replace;
mod research;
pub(crate) mod reviews;
pub(crate) mod rounds;
pub(crate) mod surgeries;
mod undo;

pub(crate) type Batch = Vec<EventBody>;

pub(crate) type Rule = fn(&State) -> Batch;

/// The version of what the rules decide (F5-J38). `core.booted` records it,
/// and `replay` recomputes only what this version decided.
///
/// Raising it is the duty of the author of a change. Raise it by one with
/// any change after which an input that a log can already hold gives other
/// decisions: a rule, the order of `RULES`, a knob, the placement, a stored
/// text, or what `State::apply` keeps for a rule. Leave it for a change that
/// decides the same, and for a new event type that no log holds yet.
///
/// No test proves that a raise is not needed. There is a tripwire:
/// `tests/replay.rs` replays a log that this version recorded, and fails on
/// a change that decides otherwise somewhere in that log. It does not cover
/// every knob or the whole order of `RULES`: the second backoff is one that
/// it misses.
///
/// After a raise the same test asks for a new recording.
pub const RULES_VERSION: u32 = 40;

/// The whole command, because a person copies it out of an alert.
const ADD_A_TASK: &str = "`core task add --repo <repo> --title <title> --maintenance --priority \
                          <priority> --footprint-area <area> --text-file <file>`";

/// The version that brought `BRIEF_MAX_BYTES`. What an older core accepted
/// stays in its brief. It stands here because a branch that moves to another
/// `RULES_VERSION` before it lands must move this number too. After that it
/// never changes: a later raise leaves it.
pub(crate) const BRIEF_MAX_BYTES_SINCE: u32 = 27;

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
    // After every rule that reads how a run ended by itself.
    attempts::surgical_kills,
    attempts::hung,
    attempts::budgets,
    attempts::unanswered_kills,
    attempts::released_late,
    attempts::not_started,
    attempts::token_requests,
    drops::drops,
    // As soon as a row is unstarted, whatever made it so, and before anything reads what
    // it waits for.
    old_rulings::drops,
    landing::duplicates,
    landing::pr_links,
    // Before the owner of a closed pull request goes back to the queue, and
    // before anything that launches a row.
    fixes::ends,
    landing::closed_prs,
    landing::disarm,
    landing::lander,
    reviews::statuses,
    landing::done,
    landing::cleanup,
    // After every rule that ends a row or takes a head on, and before everything
    // that reads whether a row or a decision is over: the drafter of the decision
    // starts in this pass, and the one of a decision that closes here ends in it.
    redesign::raise,
    redesign::close,
    // After `done`, which can end the row of a review, and before the cleanup
    // of the job that it ends.
    reviews::cancel,
    drafts::cancel,
    judges::cancel,
    investigator::cancel,
    landing::job_cleanup,
    attempts::token_revokes,
    // After every rule that ends a review, so the next one starts in that pass.
    reviews::create,
    // After every rule that ends a row or posts a draft, so that a hold begins, moves
    // or ends in that pass.
    holds::step,
    // After every rule that changes a decision, its drafts or their verdicts, and
    // directly before the rule that carries a ruling out.
    gate::defaults,
    // After every rule that ends a row, which then no longer waits for the
    // decision, and before the launch, so that the rows of an option compete.
    carry::rulings,
    // After every rule that drops a row, and after the copies of what a replacement drops.
    undo::left_over,
    // After every rule that raises a decision, ends one or orders a draft, and
    // after the rows of an option, which can wait for the decision too.
    drafts::create,
    judges::create,
    // After every rule that blocks a task at its relaunch cap or takes it away
    // from there, and after the cancel, so that a task has one at a time.
    investigator::create,
    // Before anything that launches a row.
    milestones::start,
    // Before the launch, so that the bug of a surgery competes in the pass.
    surgeries::bugs,
    // After everything that ends a row, and before anything that launches one.
    edges::moves,
    // After every rule that ends a row or takes a head on, and before the
    // launch, so that a round runs in the pass that asked for it.
    rounds::start,
    dispatch::unstick,
    dispatch::launch,
    fill::record,
    effects::give_up,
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
pub(crate) fn name<T: Serialize>(value: T) -> String {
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

/// When the next attempt may start after a death of `cause` (§7.1).
/// `step` indexes the network schedule, and `id_no` gives its jitter.
fn backoff_end(
    state: &State,
    cause: Cause,
    usage_reset: Option<Timestamp>,
    step: u32,
    id_no: u64,
) -> Option<Timestamp> {
    match cause {
        Cause::Usage => usage_reset,
        Cause::Network | Cause::Unknown => Some(state.now + knobs::backoff(step, id_no)),
        Cause::HostLost
        | Cause::RuntimeDropped
        | Cause::CoreRestart
        | Cause::Cancelled
        | Cause::Checkpoint
        | Cause::InvalidResult
        | Cause::BudgetExceeded
        | Cause::Surgery => None,
    }
}

fn finished(job: &Job, outcome: JobOutcome) -> EventBody {
    EventBody::JobFinished(JobFinished {
        job_id: job.job_id,
        outcome,
    })
}

/// The end of each job that the row still has, when the row ends first.
fn cancelled_jobs(state: &State, task: &Task) -> impl Iterator<Item = EventBody> {
    task.jobs
        .iter()
        .filter_map(|id| state.jobs.get(id))
        .filter(|job| job.state == JobState::Active)
        .map(|job| finished(job, JobOutcome::Cancelled))
}

/// What ends a live attempt before its time. `None` when its end is under way.
fn stopped(state: &State, job: &Job, attempt: &Attempt, reason: KillReason) -> Option<Batch> {
    // No `Assign` goes out before the token, so no host knows the attempt, and
    // a `Kill` would overtake the `Assign` (F6-J52).
    if attempt.state == AttemptState::Assigned && attempt.tokens.is_empty() {
        let by = AttestedBy::Core;
        return Some(death(state, job, attempt, reason.cause(), by, None));
    }
    let is_ending = attempt.kill_ordered.is_some() || attempt.end_received();
    (!is_ending).then(|| {
        vec![EventBody::AttemptKillOrdered(AttemptKillOrdered {
            at: at(job, attempt),
            host_id: attempt.host_id.clone(),
            reason,
        })]
    })
}

/// Ends the first active job that `is_over`: nobody needs its work any more. It
/// stands after the results of the pass, so what is here by now is kept.
fn cancel_first(
    state: &State,
    reason: KillReason,
    is_over: impl Fn(&State, &Job) -> bool,
) -> Batch {
    let active = state.jobs.values();
    let mut over = active.filter(|job| job.state == JobState::Active && is_over(state, job));
    let batch = over.find_map(
        |job| match job.attempts.last().filter(|a| a.state.is_live()) {
            Some(attempt) => stopped(state, job, attempt, reason),
            None => Some(vec![finished(job, JobOutcome::Cancelled)]),
        },
    );
    batch.unwrap_or_default()
}

/// A job without a task has no row to block: it fails (F5-J1).
fn subject_job_failed(state: &State, job: &Job, why: String) -> Batch {
    let mut out = vec![finished(job, JobOutcome::Failed)];
    if let Some(failed) = judges::failure(state, job, &why) {
        out.extend(failed);
        return out;
    }
    let alert = drafts::failure(state, job, &why)
        .or_else(|| investigator::failure(state, job, &why))
        .unwrap_or(Alert {
            kind: AlertKind::SubjectJobFailed,
            subject: Subject::Job { job_id: job.job_id },
            detail: why,
        });
    out.push(EventBody::AlertRaised(alert));
    out
}

fn infra_requeues(subject: Subject) -> EventBody {
    EventBody::AlertRaised(Alert {
        kind: AlertKind::InfraRequeues,
        subject,
        detail: format!(
            "{} infrastructure requeues in a row",
            knobs::INFRA_REQUEUE_ALERT
        ),
    })
}

/// Ends an attempt as dead and decides what waits for the job's next
/// attempt (flow 5 §7.1–7.3): the task's row, or the job itself when it has
/// no task. `usage_reset` is the reset time of a `usage` death.
fn death(
    state: &State,
    job: &Job,
    attempt: &Attempt,
    cause: Cause,
    attested_by: AttestedBy,
    usage_reset: Option<Timestamp>,
) -> Batch {
    let counted = cause.counts();
    death_that(
        counted,
        state,
        job,
        attempt,
        cause,
        attested_by,
        usage_reset,
    )
}

/// [`death`], for a caller that knows better than the cause whether it counts.
fn death_that(
    counted: bool,
    state: &State,
    job: &Job,
    attempt: &Attempt,
    cause: Cause,
    attested_by: AttestedBy,
    usage_reset: Option<Timestamp>,
) -> Batch {
    let classified = |next_attempt_at| {
        EventBody::DeathClassified(DeathClassified {
            at: at(job, attempt),
            cause,
            attested_by,
            counted,
            next_attempt_at,
        })
    };
    let released = release(job, attempt, ReleaseCause::Dead);
    if cause == Cause::Cancelled || reviews::is_cancelled(state, job) {
        let mut out = vec![classified(None)];
        out.extend(released);
        out.push(finished(job, JobOutcome::Cancelled));
        return out;
    }
    let capped = cap_reached(job, attempt, cause, counted);
    let wait = match &job.owner {
        Owner::Task { .. } => {
            let mut out = vec![classified(None)];
            out.extend(released);
            out.extend(row_after_death(
                state,
                job,
                cause,
                usage_reset,
                capped.is_some(),
            ));
            return out;
        }
        Owner::Own { wait, .. } => wait,
    };
    if let Some(why) = capped {
        let mut out = vec![classified(None)];
        out.extend(released);
        out.extend(subject_job_failed(state, job, why));
        return out;
    }
    let next_attempt_at = if attempt.is_missed_by(cause) {
        // As a reject that counts waits (F5-J42), so that a host that is stuck
        // for an hour fails no job.
        Some(state.now + knobs::backoff(job.missed_starts(), job.job_id.0))
    } else {
        backoff_end(state, cause, usage_reset, wait.backoff_step, job.job_id.0)
    };
    let mut out = vec![classified(next_attempt_at)];
    out.extend(released);
    if cause.is_infrastructure() && wait.infra_streak + 1 == knobs::INFRA_REQUEUE_ALERT {
        out.push(infra_requeues(Subject::Job { job_id: job.job_id }));
    }
    out
}

/// Why the job gets no further attempt after this death, if it gets none: the
/// third counted death, when two relaunches are spent (§7.3), or, for a job
/// without a task, the fifth start in a row that its hosts missed (F5-J62).
fn cap_reached(job: &Job, attempt: &Attempt, cause: Cause, counted: bool) -> Option<String> {
    let deaths = job.counted_deaths + 1;
    if counted && deaths > knobs::RELAUNCH_MAX {
        return Some(format!("{deaths} counted deaths"));
    }
    let Owner::Own { .. } = job.owner else {
        return None;
    };
    let missed = job.missed_starts() + 1;
    (attempt.is_missed_by(cause) && missed >= knobs::REJECTS_MAX)
        .then(|| format!("{missed} missed starts in a row"))
}

/// What the row of a task's job does after a death of its attempt: it
/// queues for the relaunch, or blocks at the cap. `investigator::create` then
/// starts the job that looks into the deaths.
fn row_after_death(
    state: &State,
    job: &Job,
    cause: Cause,
    usage_reset: Option<Timestamp>,
    capped: bool,
) -> Batch {
    let Some(task) = state.task_of(job).filter(|t| t.state == TaskState::Running) else {
        return Vec::new();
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
    if capped {
        return vec![
            transition(
                TaskState::Blocked {
                    reason: BlockedReason::RelaunchCap,
                },
                TransitionCause::RelaunchCap,
            ),
            finished(job, JobOutcome::Failed),
        ];
    }
    let not_before = backoff_end(state, cause, usage_reset, task.backoff_step, task.task_id.0);
    let mut out = vec![transition(
        TaskState::Queued { not_before },
        TransitionCause::Relaunch,
    )];
    if cause.is_infrastructure() && task.infra_streak + 1 == knobs::INFRA_REQUEUE_ALERT {
        out.push(infra_requeues(subject));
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
