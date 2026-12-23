//! The end of a review that nobody needs any more (flow 6 §3.1).

use super::{Batch, at, death, finished};
use crate::event::EventBody;
use crate::ids::PrRef;
use crate::model::{
    AttestedBy, Cause, JobOutcome, JobState, KillReason, LandingState, ReviewSubject, TasklessWork,
};
use crate::payload::AttemptKillOrdered;
use crate::state::{AttemptState, Job, Owner, State};

/// The subject of a review. `None` for the job of a task's row.
fn subject(job: &Job) -> Option<&ReviewSubject> {
    match &job.owner {
        Owner::Own { job: taskless, .. } => {
            let TasklessWork::Review { subject } = &taskless.work;
            Some(subject)
        }
        Owner::Task { .. } => None,
    }
}

/// Whether the end of a review's run, whatever it is, ends the job too
/// (F6-J51). An order to cancel stands, also when the head comes back.
pub(super) fn is_cancelled(state: &State, job: &Job) -> bool {
    let ordered = job
        .attempts
        .last()
        .is_some_and(|attempt| attempt.kill_ordered == Some(KillReason::Cancelled));
    subject(job).is_some_and(|subject| ordered || is_obsolete(state, job, subject))
}

/// Whether the pull request has left the head that the job reviews (F6-J30).
/// One that the core does not track says nothing about its reviews.
fn is_obsolete(state: &State, job: &Job, subject: &ReviewSubject) -> bool {
    let pr = PrRef {
        repo: subject.repo.clone(),
        number: subject.pr,
    };
    let Some(record) = state.landing(&pr) else {
        return false;
    };
    // A job's id is the place of its `job.created` in the log (F5-J1). A head
    // that was on record before the job may be older than the one it reviews
    // (F6-J50).
    let moved = record.head_sha != subject.head_sha
        && record.head_seq.is_some_and(|seq| seq > job.job_id.0);
    let ended = matches!(record.state, LandingState::Merged | LandingState::Closed);
    let held = state
        .tasks
        .get(&record.task_id)
        .is_some_and(|task| !task.state.is_terminal() && task.prs.contains(&pr));
    moved || ended || !held
}

/// Cancels each obsolete review. It runs after the results of the pass are
/// applied, so a verdict that is here is kept.
pub(crate) fn cancel(state: &State) -> Batch {
    state
        .jobs
        .values()
        .filter(|job| job.state == JobState::Active)
        .filter(|job| subject(job).is_some_and(|subject| is_obsolete(state, job, subject)))
        .find_map(|job| {
            let Some(attempt) = job.attempts.last().filter(|a| a.state.is_live()) else {
                return Some(vec![finished(job, JobOutcome::Cancelled)]);
            };
            // No `Assign` goes out before the token, so no host knows the
            // attempt, and a `Kill` would overtake the `Assign` (F6-J52).
            if attempt.state == AttemptState::Assigned && attempt.tokens.is_empty() {
                let by = AttestedBy::Core;
                return Some(death(state, job, attempt, Cause::Cancelled, by, None));
            }
            let ending = attempt.kill_ordered.is_some() || attempt.end_received();
            (!ending).then(|| {
                vec![EventBody::AttemptKillOrdered(AttemptKillOrdered {
                    at: at(job, attempt),
                    host_id: attempt.host_id.clone(),
                    reason: KillReason::Cancelled,
                })]
            })
        })
        .unwrap_or_default()
}
