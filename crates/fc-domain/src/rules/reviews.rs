//! The life of a review: when a head needs one, the end of one that nobody
//! needs any more (flow 6 §3.1), and its verdict as the commit status `review`
//! (§3.3).
//!
//! The last two share no state. A status rests on the recorded verdict and never
//! on the job, so a cancel neither asks for one nor takes one back.

use super::dispatch::job_created;
use super::{Batch, cancel_first, drafts, investigator, judges, name};
use crate::binding::Waiter;
use crate::event::EventBody;
use crate::ids::{JobId, JudgmentId, PrRef, Timestamp};
use crate::knobs;
use crate::landing::{
    OwnVerdict, is_review, lacks_only_the_verdict, last_attested, own_verdict,
    precheck_before_review, requires_review,
};
use crate::model::{
    Conclusion, JobState, KillReason, PrecheckRule, Priority, ReviewSubject, StatusState,
    StopScope, Taskless, TasklessWork, Work,
};
use crate::payload::{JudgmentRecorded, ReviewStatus};
use crate::state::{Hold, Job, LandingRecord, Repo, State, Task};
use std::collections::BTreeMap;

/// The subject of a review. `None` for the job of a task's row.
pub(super) fn subject(job: &Job) -> Option<&ReviewSubject> {
    job.own()?.0.work.review()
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
    /// The PR was not observed yet, or a pass would not make the head green:
    /// another required check does not pass, or the PR has a conflict, or is or
    /// failed in the merge queue. A refused head has the rule as `Precheck`,
    /// since its refusal stands only while that rule does (F6-J71).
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
    let repo = state.repos.get(&record.pr.repo);
    let repo = repo
        .filter(|repo| requires_review(state, &repo.repo))
        .ok_or(NoReview::NotRequired)?;
    if !record.is_open() {
        return Err(NoReview::Ended);
    }
    let task = row(state, record).ok_or(NoReview::Precheck(PrecheckRule::P4))?;
    if !is_unjudged(state, record) {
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
    if state.writer_of(task).is_some() {
        return Err(NoReview::LiveAttempt);
    }
    if task.unstick.is_some() {
        return Err(NoReview::UnstickWaits);
    }
    is_ready(state, record, task, repo)?;
    let last = failed.last().and_then(|job| {
        let until = job.finished_at? + knobs::TASKLESS_RETRY;
        (state.now < until).then_some((job.job_id, until))
    });
    last.map_or_else(
        || Ok(head(record)),
        |(job_id, until)| Err(NoReview::Failed { job_id, until }),
    )
}

/// Whether a pass would let the head land.
fn is_ready(
    state: &State,
    record: &LandingRecord,
    task: &Task,
    repo: &Repo,
) -> Result<(), NoReview> {
    precheck_before_review(state, record, task, repo)
        .map_err(|(rule, _)| NoReview::Precheck(rule))?;
    lacks_only_the_verdict(state, record)
        .then_some(())
        .ok_or(NoReview::NotReady)
}

/// What holds the review that is all the head waits for. `None` when none
/// waits, or when the head needs more than its verdict by now.
pub(super) fn hold_of_next<'s>(state: &'s State, record: &LandingRecord) -> Option<&'s Hold> {
    let Err(NoReview::Active { job_id }) = due(state, record) else {
        return None;
    };
    let repo = state.repos.get(&record.pr.repo)?;
    is_ready(state, record, row(state, record)?, repo).ok()?;
    let review = Waiter::Job { job_id };
    let mut waits = state.waits();
    waits.find(|(waiter, _)| *waiter == review)?.1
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
        && is_unjudged(state, record)
        && last().is_some_and(|(_, job)| job.state == JobState::Failed)
}

/// Whether a review of the open PR's head failed and none gave a verdict yet.
/// Another one may run by now.
pub(crate) fn has_failed_before(state: &State, record: &LandingRecord) -> bool {
    let mut of_the_head =
        reviews_of(state, &record.pr).filter(|(subject, _)| subject.head_sha == record.head_sha);
    record.is_open()
        && is_unjudged(state, record)
        && of_the_head.any(|(_, job)| job.state == JobState::Failed)
}

/// Whether the job is a review of a PR whose row has ended.
pub(super) fn has_no_row(state: &State, job: &Job) -> bool {
    let record = subject(job).and_then(|subject| state.landing(&subject.pr_ref()));
    let task = record.and_then(|record| state.tasks.get(&record.task_id));
    task.is_some_and(|task| task.state.is_terminal())
}

/// Whether the repo requires `review` and the core has no verdict on the head.
fn is_unjudged(state: &State, record: &LandingRecord) -> bool {
    let own = own_verdict(state, &record.pr, &record.head_sha);
    matches!(own, OwnVerdict::Missing)
}

/// Whether the end of the run, whatever it is, ends the job too: that of a
/// review (F6-J51), of a fix row (F6-J162), of a drafter whose draft nobody waits
/// for (F2-J83), of a judge whose decision is closed (F2-J92), or of an investigator
/// whose verdict nobody waits for. An order to cancel stands, also when the head comes
/// back or somebody opens the pull request again.
pub(super) fn is_cancelled(state: &State, job: &Job) -> bool {
    let is_fix = || state.task_of(job).is_some_and(|row| row.fix_of.is_some());
    let is_over = cancel_ordered(job) || has_left_its_head(state, job);
    drafts::is_over(state, job)
        || judges::is_over(state, job)
        || investigator::is_over(state, job)
        || (is_over && (subject(job).is_some() || is_fix()))
}

fn cancel_ordered(job: &Job) -> bool {
    job.attempts
        .last()
        .is_some_and(|attempt| attempt.kill_ordered_for(KillReason::Cancelled))
}

/// Whether the job is a review that nobody needs any more.
pub(super) fn has_left_its_head(state: &State, job: &Job) -> bool {
    subject(job).is_some_and(|subject| is_obsolete(state, job, subject))
}

/// Whether the pull request has left the head that the job reviews (F6-J30).
/// One that the core does not track says nothing about its reviews.
fn is_obsolete(state: &State, job: &Job, subject: &ReviewSubject) -> bool {
    let pr = subject.pr_ref();
    let Some(record) = state.landing(&pr) else {
        return false;
    };
    // A job's id is the place of its `job.created` in the log (F5-J1). A head
    // that was on record before the job may be older than the one it reviews
    // (F6-J50).
    let moved = record.head_sha != subject.head_sha
        && record.head_seq.is_some_and(|seq| seq > job.job_id.0);
    moved || !record.is_open() || row(state, record).is_none()
}

/// The row that the PR belongs to, while it has not ended and holds the PR.
pub(crate) fn row<'s>(state: &'s State, record: &LandingRecord) -> Option<&'s Task> {
    state
        .tasks
        .get(&record.task_id)
        .filter(|task| !task.state.is_terminal() && task.prs.contains(&record.pr))
}

/// The fix row that pushed the head, also when it has ended (F4-J81), or else
/// the row of the pull request. `None` once that one has ended or lost the pull
/// request.
pub(super) fn row_of_head<'s>(state: &'s State, head: &ReviewSubject) -> Option<&'s Task> {
    let record = state.landing(&head.pr_ref())?;
    let owner = row(state, record)?;
    let fix_row = last_attested(state, record, owner)
        .filter(|last| last.head == Some(head.head_sha.as_str()))
        .and_then(|last| state.tasks.get(&last.fix_row?));
    Some(fix_row.unwrap_or(owner))
}

impl State {
    /// The row whose place in the launch queue a review takes (F4-J1): the one
    /// that pushed the head. `None` once the row of the pull request has ended or
    /// lost it.
    #[must_use]
    pub fn reviewed_row(&self, taskless: &Taskless) -> Option<&Task> {
        row_of_head(self, taskless.work.review()?)
    }

    /// The row whose place in the launch queue the job takes (F4-J1): that of its
    /// review, or the task whose deaths it looks into.
    #[must_use]
    pub fn row_behind(&self, taskless: &Taskless) -> Option<&Task> {
        match taskless.work.deaths() {
            Some(deaths) => self.tasks.get(&deaths.task_id),
            None => self.reviewed_row(taskless),
        }
    }

    /// The priority that a job without a task counts with now.
    #[must_use]
    pub fn priority_of(&self, taskless: &Taskless) -> Priority {
        let work = &taskless.work;
        if let Some(draft) = work.draft().or_else(|| work.judged_draft()) {
            return self.priority_of_decision(&draft.decision_id);
        }
        self.row_behind(taskless)
            .map_or_else(|| taskless.priority(), |row| row.priority)
    }
}

/// Cancels each obsolete review.
pub(crate) fn cancel(state: &State) -> Batch {
    cancel_first(state, KillReason::Cancelled, has_left_its_head)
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
    if !record.is_open() {
        return Vec::new();
    }
    let on = |judgment: &JudgmentRecorded, sha: &str, status| ReviewStatus {
        repo: record.pr.repo.clone(),
        pr: record.pr.number,
        sha: sha.to_owned(),
        head_sha: record.head_sha.clone(),
        state: status,
        judgment_id: judgment.judgment_id,
    };
    match own_verdict(state, &record.pr, &record.head_sha) {
        OwnVerdict::NotRequired | OwnVerdict::Missing => Vec::new(),
        OwnVerdict::Blocks(block) => vec![on(block, &record.head_sha, StatusState::Failure)],
        OwnVerdict::Passes(_) if held_by(state, record).is_some() => Vec::new(),
        OwnVerdict::Passes(pass) => [Some(record.head_sha.as_str()), queue_commit(state, record)]
            .into_iter()
            .flatten()
            .map(|sha| on(pass, sha, StatusState::Success))
            .collect(),
    }
}

/// A PR whose `block` holds back the `success` of another, with that verdict.
type Holder<'s> = (&'s PrRef, JudgmentId);

/// The open PR whose `block` holds back the `success` of this one, since both
/// have the same head. GitHub keeps a status per commit and not per PR
/// (F6-J43).
fn held_by<'s>(state: &'s State, record: &LandingRecord) -> Option<Holder<'s>> {
    holder(record, &state.landings, |of| {
        own_verdict(state, &of.pr, &of.head_sha)
    })
}

/// `held_by` of every PR that is held, without a walk per PR.
pub(crate) fn held(state: &State) -> BTreeMap<&PrRef, Holder<'_>> {
    // A head has one verdict at most (F6-J24).
    let verdicts: BTreeMap<_, _> = state
        .judgments
        .values()
        .filter_map(|judgment| {
            let of = judgment.judged.review()?.subject;
            Some(((&of.repo, of.pr, of.head_sha.as_str()), judgment))
        })
        .collect();
    let mut heads: BTreeMap<_, Vec<&LandingRecord>> = BTreeMap::new();
    for record in &state.landings {
        let head = (&record.pr.repo, record.head_sha.as_str());
        heads.entry(head).or_default().push(record);
    }
    let own = |of: &LandingRecord| {
        let head = (&of.pr.repo, of.pr.number, of.head_sha.as_str());
        OwnVerdict::of(state, &of.pr.repo, || verdicts.get(&head).copied())
    };
    let of_one_head = heads.values().flat_map(|records| {
        records.iter().filter_map(|record| {
            let holder = holder(record, records.iter().copied(), own)?;
            Some((&record.pr, holder))
        })
    });
    of_one_head.collect()
}

fn holder<'s>(
    record: &LandingRecord,
    among: impl IntoIterator<Item = &'s LandingRecord>,
    own: impl Fn(&LandingRecord) -> OwnVerdict<'s>,
) -> Option<Holder<'s>> {
    if !record.is_open() || !matches!(own(record), OwnVerdict::Passes(_)) {
        return None;
    }
    among
        .into_iter()
        .filter(|other| other.is_open())
        .filter(|other| other.pr.repo == record.pr.repo && other.head_sha == record.head_sha)
        .find_map(|other| {
            let OwnVerdict::Blocks(block) = own(other) else {
                return None;
            };
            Some((&other.pr, block.judgment_id))
        })
}

/// The PR's current head, as the subject of a review.
fn head(record: &LandingRecord) -> ReviewSubject {
    ReviewSubject {
        repo: record.pr.repo.clone(),
        pr: record.pr.number,
        head_sha: record.head_sha.clone(),
    }
}

/// GitHub shows the opposite of a verdict whose status the core posted.
pub(crate) struct Contradiction<'s> {
    pub(crate) judgment: &'s JudgmentRecorded,
    /// Whether the core asked GitHub after it read the status back. If not,
    /// the answer may be from before the post.
    pub(crate) is_later: bool,
}

/// Any check or status that GitHub may take for `review` counts, whoever made
/// it and in any case. One that has not concluded contradicts nothing.
pub(crate) fn contradiction<'s>(
    state: &'s State,
    record: &LandingRecord,
) -> Option<Contradiction<'s>> {
    if !record.is_open() {
        return None;
    }
    let (judgment, passes) = match own_verdict(state, &record.pr, &record.head_sha) {
        OwnVerdict::NotRequired | OwnVerdict::Missing => return None,
        OwnVerdict::Passes(judgment) => (judgment, true),
        OwnVerdict::Blocks(judgment) => (judgment, false),
    };
    // A head has one verdict, so its commit has one post of this PR.
    let mut posts = record.review_posts.iter();
    let post = posts.find(|post| post.sha == record.head_sha)?;
    let (posted_at, seen) = (post.posted_at?, record.observation.as_ref()?);
    let is_opposite = |done: Conclusion| done.passes() != passes;
    seen.checks
        .iter()
        .any(|check| is_review(&check.name) && check.conclusion.is_some_and(is_opposite))
        .then_some(Contradiction {
            judgment,
            is_later: seen.observed_at > posted_at,
        })
}

/// The commit of the PR's queue entry, if the core itself put the head there.
/// The observation that shows the entry also shows the record's head.
fn queue_commit<'r>(state: &State, record: &'r LandingRecord) -> Option<&'r str> {
    if !record.was_armed
        || record.disarm_requested.is_some()
        || state.stop_is_on(&StopScope::Landing)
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
pub(crate) fn description(judgment: &JudgmentRecorded) -> Option<String> {
    let review = judgment.judged.review()?;
    let blocking = review.evidence.iter().filter(|finding| finding.blocking);
    let findings = match review.evidence.len() {
        1 => "1 finding".to_owned(),
        n => format!("{n} findings"),
    };
    Some(format!(
        "{} {} by {}: {findings}, {} blocking",
        judgment.judgment_id,
        name(review.verdict),
        judgment.job_id,
        blocking.count()
    ))
}
