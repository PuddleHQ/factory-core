//! The landing record's state, computed from the latest recorded GitHub
//! observation plus the core's own arm and pre-check events (flow 6 §1, §10).

use crate::model::{Check, Conclusion, LandingState, Mergeable, PrState, PrecheckRule, TaskState};
use crate::payload::PrObserved;
use crate::state::{AutoMerge, LandingRecord, Repo, State, Task};

/// The required check that no workflow reports: it is the core's verdict.
pub(crate) const REVIEW: &str = "review";

/// Folds one observation, the event `seq`, into the record.
///
/// `required` is the repo's required checks as read from its ruleset, or
/// `None` while the repo settings are not applied yet.
pub(crate) fn observe(
    record: &mut LandingRecord,
    seq: u64,
    seen: &PrObserved,
    required: Option<&[String]>,
) {
    if seen.head_sha != record.head_sha || record.observation.is_none() {
        record.head_seq = Some(seq);
    }
    if seen.head_sha != record.head_sha {
        // A new head is checked and pre-checked afresh (F6-J7). The head the
        // core armed stays on the record: auto-merge may still be on, and
        // `rules::landing::disarm` turns it off before the new head is armed.
        record.head_sha.clone_from(&seen.head_sha);
        record.arm_requested = false;
        record.was_queued = false;
        record.was_armed = false;
        record.refusal = None;
    }
    match (seen.auto_merge, &record.auto_merge) {
        (false, AutoMerge::Off) | (true, AutoMerge::Unarmed | AutoMerge::Armed { .. }) => {}
        (true, AutoMerge::Off) => record.auto_merge = AutoMerge::Unarmed,
        (false, AutoMerge::Unarmed | AutoMerge::Armed { .. }) => {
            // Auto-merge is off again on GitHub: the head is armed afresh.
            if record.is_armed() {
                record.arm_requested = false;
            }
            record.auto_merge = AutoMerge::Off;
        }
    }
    record.was_queued |= seen.queue_entry.is_some();

    record.state = match seen.state {
        PrState::Merged => LandingState::Merged,
        PrState::Closed => LandingState::Closed,
        PrState::Open if seen.mergeable == Mergeable::Conflicting => LandingState::Conflict,
        PrState::Open if seen.queue_entry.is_some() => LandingState::Queued,
        // A head the core's own pending disarm dequeued did not fail there.
        PrState::Open if record.was_queued && record.disarm_requested.is_none() => {
            LandingState::QueueFailed
        }
        PrState::Open if required_check_failed(seen, required) => LandingState::Red,
        PrState::Open if record.refusal.is_some() => LandingState::Refused,
        PrState::Open if record.is_armed() => LandingState::Armed,
        PrState::Open if is_green(seen, required) => LandingState::Green,
        PrState::Open => LandingState::Open,
    };
    // Whoever opens the PR or queues the head again is not the core. Nothing
    // resets `was_queued` at a new arm, since no rule arms a head that the
    // queue took out. A rule that does so must reset `was_queued` as well, or
    // the first observation outside the queue forgets that arm here.
    if matches!(
        record.state,
        LandingState::Merged | LandingState::Closed | LandingState::QueueFailed
    ) {
        record.was_armed = false;
    }
    record.observation = Some(seen.clone());
    record.unreadable = None;
}

fn is_required(check: &Check, required: Option<&[String]>) -> bool {
    check.required || required.is_some_and(|names| names.contains(&check.name))
}

fn required_check_failed(seen: &PrObserved, required: Option<&[String]>) -> bool {
    seen.checks
        .iter()
        .any(|c| is_required(c, required) && c.conclusion.is_some_and(|done| !done.passes()))
}

/// Green: every check the ruleset requires has a passing conclusion on the
/// head. A required check that has not reported yet is not in GitHub's
/// rollup, so the ruleset's list is what makes "every" checkable. A ruleset
/// that requires no check makes no head green: "every" would hold for a
/// head with no check at all (F6-J18).
fn is_green(seen: &PrObserved, required: Option<&[String]>) -> bool {
    required
        .filter(|names| !names.is_empty())
        .is_some_and(|required| all_pass(seen, required, |_| true))
}

/// Whether every required check passes but the core's own verdict. It holds
/// at once when that is the only one.
pub(crate) fn others_pass(seen: &PrObserved, required: &[String]) -> bool {
    all_pass(seen, required, |name| name != REVIEW)
}

/// Whether each required check that `counts` has a passing conclusion.
fn all_pass(seen: &PrObserved, required: &[String], counts: impl Fn(&str) -> bool) -> bool {
    let passed = |name: &String| {
        seen.checks
            .iter()
            .any(|c| c.name == *name && passes(c.conclusion))
    };
    required.iter().filter(|name| counts(name)).all(passed)
        && seen
            .checks
            .iter()
            .filter(|c| c.required && counts(&c.name))
            .all(|c| passes(c.conclusion))
}

fn passes(conclusion: Option<Conclusion>) -> bool {
    conclusion.is_some_and(Conclusion::passes)
}

/// The lander pre-check of flow 6 §4, run on a green head before arming.
/// Returns the first rule that refuses, with its binding fact.
///
/// P3 (spec-id deletion) passes: the skeleton has no goals. P5 (the landing
/// hold) is not a refusal here: a held head must arm when the STOP ends, and
/// a refusal holds until the head changes, so the caller waits instead.
pub(crate) fn precheck(
    state: &State,
    record: &LandingRecord,
    task: &Task,
    repo: &Repo,
) -> Result<(), (PrecheckRule, String)> {
    // Ownership before the fence: for a row that is not running, "not ours to
    // land" is the binding fact, whatever its last attempt attested.
    if task.state != TaskState::Running || !task.prs.contains(&record.pr) {
        return Err((PrecheckRule::P4, format!("{} is not running", task.task_id)));
    }
    let attested = state
        .current_attempt(task)
        .and_then(|(_, attempt)| attempt.reported_head_sha.as_deref());
    if attested != Some(record.head_sha.as_str()) {
        let fact = format!(
            "the current attempt attested {}",
            attested.unwrap_or("no head")
        );
        return Err((PrecheckRule::P1, fact));
    }
    let seen = record.observation.as_ref();
    if let Some(base) = seen
        .map(|s| &s.base)
        .filter(|base| **base != repo.integration_branch)
    {
        let fact = format!(
            "base {base}, integration branch {}",
            repo.integration_branch
        );
        return Err((PrecheckRule::P2, fact));
    }
    if seen.is_some_and(|s| s.draft) {
        return Err((PrecheckRule::P6, "the PR is a draft".into()));
    }
    if !repo.own {
        return Err((
            PrecheckRule::P7,
            format!("{} is not an own repo", repo.repo),
        ));
    }
    Ok(())
}
