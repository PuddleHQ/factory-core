//! What becomes of a review: the end of one that nobody needs any more
//! (flow 6 §3.1), and its verdict as the commit status `review` (§3.3).
//!
//! The two share no state. A status rests on the recorded verdict and never
//! on the job, so a cancel neither asks for one nor takes one back.

use super::{Batch, at, death, finished, name};
use crate::event::EventBody;
use crate::ids::{JudgmentId, PrRef};
use crate::landing::REVIEW;
use crate::model::{
    AttestedBy, Cause, JobOutcome, JobState, KillReason, ReviewSubject, ReviewVerdict, StatusState,
    StopScope, TasklessWork,
};
use crate::payload::{AttemptKillOrdered, Judged, JudgmentRecorded, ReviewStatus};
use crate::state::{AttemptState, Job, LandingRecord, Owner, State};
use std::collections::BTreeMap;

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
    let held = state
        .tasks
        .get(&record.task_id)
        .is_some_and(|task| !task.state.is_terminal() && task.prs.contains(&pr));
    moved || !record.is_open() || !held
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

/// A PR whose `block` holds back the `success` of another, with that verdict.
type Holder<'s> = (&'s PrRef, JudgmentId);

/// The open PR whose `block` holds back the `success` of this one, since both
/// have the same head. GitHub keeps a status per commit and not per PR
/// (F6-J43).
fn held_by<'s>(state: &'s State, record: &LandingRecord) -> Option<Holder<'s>> {
    holder(state, record, &state.landings, |of| verdict(state, of))
}

/// `held_by` of every PR that is held, without a walk per PR.
pub(crate) fn held(state: &State) -> BTreeMap<&PrRef, Holder<'_>> {
    // A head has one verdict at most (F6-J24).
    let verdicts: BTreeMap<_, _> = state
        .judgments
        .values()
        .map(|judgment| {
            let Judged::Review { subject: of, .. } = &judgment.judged;
            ((&of.repo, of.pr, of.head_sha.as_str()), judgment)
        })
        .collect();
    let mut heads: BTreeMap<_, Vec<&LandingRecord>> = BTreeMap::new();
    for record in &state.landings {
        let head = (&record.pr.repo, record.head_sha.as_str());
        heads.entry(head).or_default().push(record);
    }
    let verdict = |of: &LandingRecord| {
        let head = (&of.pr.repo, of.pr.number, of.head_sha.as_str());
        verdicts.get(&head).copied()
    };
    let of_one_head = heads.values().flat_map(|records| {
        records.iter().filter_map(|record| {
            let holder = holder(state, record, records.iter().copied(), verdict)?;
            Some((&record.pr, holder))
        })
    });
    of_one_head.collect()
}

fn holder<'s>(
    state: &State,
    record: &LandingRecord,
    among: impl IntoIterator<Item = &'s LandingRecord>,
    verdict: impl Fn(&LandingRecord) -> Option<&'s JudgmentRecorded>,
) -> Option<Holder<'s>> {
    if !record.is_open() || !requires_review(state, &record.pr) {
        return None;
    }
    verdict(record).filter(|own| !is_block(own))?;
    among
        .into_iter()
        .filter(|other| other.is_open())
        .filter(|other| other.pr.repo == record.pr.repo && other.head_sha == record.head_sha)
        .find_map(|other| {
            let block = verdict(other).filter(|of_other| is_block(of_other))?;
            Some((&other.pr, block.judgment_id))
        })
}

fn requires_review(state: &State, pr: &PrRef) -> bool {
    let settings = state.repos.get(&pr.repo).and_then(|r| r.settings.as_ref());
    settings.is_some_and(|s| s.required_checks.iter().any(|name| name == REVIEW))
}

fn verdict<'s>(state: &'s State, record: &LandingRecord) -> Option<&'s JudgmentRecorded> {
    state.verdict_on(&ReviewSubject {
        repo: record.pr.repo.clone(),
        pr: record.pr.number,
        head_sha: record.head_sha.clone(),
    })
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
