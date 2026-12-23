//! The core's own verdict as the commit status `review` (flow 6 §3.3).

use super::{Batch, name};
use crate::event::EventBody;
use crate::ids::PrRef;
use crate::landing::REVIEW;
use crate::model::{ReviewSubject, ReviewVerdict, StatusState, StopScope};
use crate::payload::{Judged, JudgmentRecorded, ReviewStatus};
use crate::state::{LandingRecord, State};

/// The statuses that the core may post for the PR as things stand: which
/// commit gets one, and which. A status is requested once it is in this
/// list, and carried out only while it is, so that no request outlives what
/// allowed it (F6-J42). A wrong one would let GitHub merge unreviewed code.
///
/// | commit | status | when |
/// |---|---|---|
/// | the current head | `failure` | the verdict on it is `block` |
/// | the current head | `success` | the verdict is `pass` or `notes`, and `block` for no other open PR of that head |
/// | the queue's commit | `success` | as for the head, the core armed that head and took it back in no disarm, and no landing STOP is on |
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
    if is_block(judgment) {
        return vec![on(&record.head_sha, StatusState::Failure)];
    }
    // GitHub keeps a status per commit and not per PR (F6-J43).
    let blocked_elsewhere = state.landings.iter().any(|other| {
        other.is_open()
            && other.pr.repo == record.pr.repo
            && other.head_sha == record.head_sha
            && verdict(state, other).is_some_and(is_block)
    });
    if blocked_elsewhere {
        return Vec::new();
    }
    [Some(record.head_sha.as_str()), queue_commit(state, record)]
        .into_iter()
        .flatten()
        .map(|sha| on(sha, StatusState::Success))
        .collect()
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

/// Requests each allowed status once per commit and verdict, for ever.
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
