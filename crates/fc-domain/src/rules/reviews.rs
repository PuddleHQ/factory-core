//! The life of a review: when a head needs one, the end of one that nobody
//! needs any more (flow 6 §3.1), and its verdict as the commit status `review`
//! (§3.3).
//!
//! The last two share no state. A status rests on the recorded verdict and never
//! on the job, so a cancel neither asks for one nor takes one back.

use super::dispatch::job_created;
use super::{Batch, at, death, finished, name};
use crate::event::EventBody;
use crate::ids::{JobId, JudgmentId, PrRef, Timestamp};
use crate::knobs;
use crate::landing::{REVIEW, others_pass, precheck};
use crate::model::{
    AttestedBy, Cause, JobOutcome, JobState, KillReason, Mergeable, PrecheckRule, ReviewSubject,
    ReviewVerdict, StatusState, StopScope, Taskless, TasklessWork, Work,
};
use crate::payload::{AttemptKillOrdered, Judged, JudgmentRecorded, ReviewStatus};
use crate::state::{AttemptState, Job, LandingRecord, Owner, Repo, State, Task};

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

/// Every review of the PR, in the order in which they were created.
fn reviews_of<'s>(
    state: &'s State,
    pr: &PrRef,
) -> impl DoubleEndedIterator<Item = (&'s ReviewSubject, &'s Job)> {
    state
        .jobs
        .values()
        .filter_map(|job| Some((subject(job)?, job)))
        .filter(|(subject, _)| subject.repo == pr.repo && subject.pr == pr.number)
}

/// Why the current head of a PR needs no new review now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoReview {
    NotRequired,
    /// The PR merged or closed.
    Ended,
    /// The core has its verdict on the head.
    Judged,
    /// The failed reviews of the head had so many counted deaths that it gets
    /// no more.
    Spent,
    /// The PR has an active review of the head.
    Active {
        job_id: JobId,
    },
    /// The PR has an active review of the head, which came back after the order
    /// to cancel it. The order is final (F6-J51).
    Cancelled {
        job_id: JobId,
    },
    /// The PR has an active review of another head.
    OtherHead {
        job_id: JobId,
    },
    LiveAttempt,
    UnstickWaits,
    Precheck(PrecheckRule),
    /// The PR was not observed yet, another required check does not pass, or
    /// the PR has a conflict or is in the merge queue.
    NotReady,
    /// The last review of the head failed. The next one may start at `until`.
    Failed {
        job_id: JobId,
        until: Timestamp,
    },
}

/// Whether the current head of the PR needs a review now: the conditions of
/// flow 6 §3.1 (F6-J26). Everything that says so reads this. `Spent` comes
/// before what may change while the head stays, so that its alert stands.
pub(crate) fn due(state: &State, record: &LandingRecord) -> Result<ReviewSubject, NoReview> {
    let (repo, required) = reviewed_repo(state, &record.pr).ok_or(NoReview::NotRequired)?;
    if !record.is_open() {
        return Err(NoReview::Ended);
    }
    let task = holder(state, record).ok_or(NoReview::Precheck(PrecheckRule::P4))?;
    if verdict(state, record).is_some() {
        return Err(NoReview::Judged);
    }
    let failed: Vec<&Job> = reviews_of(state, &record.pr)
        .filter(|(subject, job)| {
            subject.head_sha == record.head_sha && job.state == JobState::Failed
        })
        .map(|(_, job)| job)
        .collect();
    let deaths: u32 = failed.iter().map(|job| job.counted_deaths).sum();
    if deaths >= knobs::REVIEW_DEATHS_MAX {
        return Err(NoReview::Spent);
    }
    if let Some((subject, job)) =
        reviews_of(state, &record.pr).find(|(_, job)| job.state == JobState::Active)
    {
        let job_id = job.job_id;
        return Err(if subject.head_sha != record.head_sha {
            NoReview::OtherHead { job_id }
        } else if cancel_ordered(job) {
            NoReview::Cancelled { job_id }
        } else {
            NoReview::Active { job_id }
        });
    }
    if state.has_live_attempt(task) {
        return Err(NoReview::LiveAttempt);
    }
    if task.unstick.is_some() {
        return Err(NoReview::UnstickWaits);
    }
    precheck(state, record, task, repo).map_err(|(rule, _)| NoReview::Precheck(rule))?;
    let ready = record.observation.as_ref().is_some_and(|seen| {
        seen.mergeable != Mergeable::Conflicting
            && seen.queue_entry.is_none()
            && others_pass(seen, required)
    });
    if !ready {
        return Err(NoReview::NotReady);
    }
    let last = failed.last().and_then(|job| {
        let until = job.finished_at? + knobs::TASKLESS_RETRY;
        (state.now < until).then_some((job.job_id, until))
    });
    last.map_or_else(
        || Ok(head(record)),
        |(job_id, until)| Err(NoReview::Failed { job_id, until }),
    )
}

/// Creates the review of the first head that needs one. It cannot repeat: the
/// job is active, then its verdict stands, or its failure holds back the next
/// one. Only a head that left its PR has a cancelled one.
pub(crate) fn create(state: &State) -> Batch {
    state
        .landings
        .iter()
        .find_map(|record| due(state, record).ok())
        .map(|subject| {
            let review = Taskless {
                work: TasklessWork::Review { subject },
                priority: None,
            };
            job_created(state, Work::Taskless(review)).1
        })
        .into_iter()
        .collect()
}

/// Whether the last review of the open PR's head failed and left it without
/// a verdict, so that only a new head is a sure way on (F6-J34).
pub(crate) fn has_failed(state: &State, record: &LandingRecord) -> bool {
    let last = || {
        reviews_of(state, &record.pr)
            .rev()
            .find(|(subject, _)| subject.head_sha == record.head_sha)
    };
    record.is_open()
        && requires_review(state, &record.pr)
        && last().is_some_and(|(_, job)| job.state == JobState::Failed)
        && verdict(state, record).is_none()
}

/// Whether the end of a review's run, whatever it is, ends the job too
/// (F6-J51). An order to cancel stands, also when the head comes back.
pub(super) fn is_cancelled(state: &State, job: &Job) -> bool {
    subject(job).is_some_and(|subject| cancel_ordered(job) || is_obsolete(state, job, subject))
}

fn cancel_ordered(job: &Job) -> bool {
    job.attempts
        .last()
        .is_some_and(|attempt| attempt.kill_ordered == Some(KillReason::Cancelled))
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
    moved || !record.is_open() || holder(state, record).is_none()
}

/// The row that the PR belongs to, while it has not ended and holds the PR.
fn holder<'s>(state: &'s State, record: &LandingRecord) -> Option<&'s Task> {
    state
        .tasks
        .get(&record.task_id)
        .filter(|task| !task.state.is_terminal() && task.prs.contains(&record.pr))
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

/// The statuses that the core may post for the PR as things stand: which
/// commit gets one, and which. A status is requested once it is in this
/// list, and carried out only while it is, so that no request outlives what
/// allowed it (F6-J42). A wrong one would let GitHub merge unreviewed code.
///
/// | commit | status | when |
/// |---|---|---|
/// | the current head | `failure` | the verdict on it is `block` |
/// | the current head | `success` | the verdict is `pass` or `notes`, and `block` for no other open PR of that head |
/// | the queue's commit | `success` | as for the head, `LandingRecord::was_armed`, no disarm is asked for, and no landing STOP is on |
///
/// All of it on an open PR of a repo that requires `review`.
pub(crate) fn allowed(state: &State, record: &LandingRecord) -> Vec<ReviewStatus> {
    if !record.is_open() || !requires_review(state, &record.pr) {
        return Vec::new();
    }
    let Some(judgment) = verdict(state, record) else {
        return Vec::new();
    };
    let on = |sha: &str, status| ReviewStatus {
        repo: record.pr.repo.clone(),
        pr: record.pr.number,
        sha: sha.to_owned(),
        head_sha: record.head_sha.clone(),
        state: status,
        judgment_id: judgment.judgment_id,
    };
    let Judged::Review { verdict, .. } = &judgment.judged;
    match verdict {
        ReviewVerdict::Block => vec![on(&record.head_sha, StatusState::Failure)],
        ReviewVerdict::Pass | ReviewVerdict::Notes if held_by(state, record).is_some() => {
            Vec::new()
        }
        ReviewVerdict::Pass | ReviewVerdict::Notes => {
            [Some(record.head_sha.as_str()), queue_commit(state, record)]
                .into_iter()
                .flatten()
                .map(|sha| on(sha, StatusState::Success))
                .collect()
        }
    }
}

/// The open PR whose `block` holds back the `success` of this one, since both
/// have the same head. GitHub keeps a status per commit and not per PR
/// (F6-J43).
pub(crate) fn held_by<'s>(
    state: &'s State,
    record: &LandingRecord,
) -> Option<(&'s PrRef, JudgmentId)> {
    if !record.is_open() || !requires_review(state, &record.pr) {
        return None;
    }
    verdict(state, record).filter(|own| !is_block(own))?;
    state
        .landings
        .iter()
        .filter(|other| other.is_open())
        .filter(|other| other.pr.repo == record.pr.repo && other.head_sha == record.head_sha)
        .find_map(|other| {
            let block = verdict(state, other).filter(|of_other| is_block(of_other))?;
            Some((&other.pr, block.judgment_id))
        })
}

/// The required checks of a repo whose ruleset has `review` among them.
pub(crate) fn required_with_review(repo: &Repo) -> Option<&[String]> {
    let required = repo.settings.as_ref()?.required_checks.as_slice();
    required
        .iter()
        .any(|name| name == REVIEW)
        .then_some(required)
}

fn reviewed_repo<'s>(state: &'s State, pr: &PrRef) -> Option<(&'s Repo, &'s [String])> {
    let repo = state.repos.get(&pr.repo)?;
    Some((repo, required_with_review(repo)?))
}

fn requires_review(state: &State, pr: &PrRef) -> bool {
    reviewed_repo(state, pr).is_some()
}

/// The PR's current head, as the subject of a review.
fn head(record: &LandingRecord) -> ReviewSubject {
    ReviewSubject {
        repo: record.pr.repo.clone(),
        pr: record.pr.number,
        head_sha: record.head_sha.clone(),
    }
}

fn verdict<'s>(state: &'s State, record: &LandingRecord) -> Option<&'s JudgmentRecorded> {
    state.verdict_on(&head(record))
}

fn is_block(judgment: &JudgmentRecorded) -> bool {
    let Judged::Review { verdict, .. } = &judgment.judged;
    *verdict == ReviewVerdict::Block
}

/// The commit of the PR's queue entry, if the core itself put the head there.
/// The observation that shows the entry also shows the record's head.
fn queue_commit<'r>(state: &State, record: &'r LandingRecord) -> Option<&'r str> {
    if !record.was_armed
        || record.disarm_requested.is_some()
        || state.stop_is_on(StopScope::Landing)
    {
        return None;
    }
    let entry = record.observation.as_ref()?.queue_entry.as_ref()?;
    entry.commit_sha.as_deref()
}

/// Requests each allowed status once per commit and verdict. It is due again
/// only when the opposite status of another PR covered it.
pub(crate) fn statuses(state: &State) -> Batch {
    state
        .landings
        .iter()
        .flat_map(|record| {
            allowed(state, record)
                .into_iter()
                .filter(|status| record.review_post(status).is_none())
        })
        .next()
        .map(EventBody::ReviewStatusRequested)
        .into_iter()
        .collect()
}

/// What the status says, in the core's own words. No word of the reviewer is
/// in it, since the reviewer read text of the author (F6-J28).
pub(crate) fn description(judgment: &JudgmentRecorded) -> String {
    let Judged::Review {
        verdict, evidence, ..
    } = &judgment.judged;
    let blocking = evidence.iter().filter(|finding| finding.blocking).count();
    let findings = match evidence.len() {
        1 => "1 finding".to_owned(),
        n => format!("{n} findings"),
    };
    format!(
        "{} {} by {}: {findings}, {blocking} blocking",
        judgment.judgment_id,
        name(*verdict),
        judgment.job_id
    )
}
