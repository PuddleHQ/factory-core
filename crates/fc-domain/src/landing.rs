//! The landing record's state, computed from the latest recorded GitHub
//! observation, the core's own arm and pre-check events, and on a repo that
//! requires `review` the core's own verdict (flow 6 §1, §10).

use crate::ids::{JobId, PrRef, RepoName, TaskId, Timestamp};
use crate::knobs;
use crate::model::{
    Check, Conclusion, DisarmReason, FailedCheck, FixOf, FixReason, LandingState, LastRemoval,
    Mergeable, PrState, PrecheckRule, ReviewSubject, ReviewVerdict, StopScope, TaskState,
};
use crate::payload::{
    EntryAtDisarm, JudgmentRecorded, LanderDisarm, PrClosed, PrHeadAttested, PrObserved,
};
use crate::state::{
    Attempt, AttemptState, AutoMerge, Close, LandingRecord, NextRemoval, Refusal, Repo,
    RepoSettings, State, Stop, Task, Unqueued,
};

/// The required check that no workflow reports: it is the core's verdict.
pub(crate) const REVIEW: &str = "review";

/// Whether GitHub may take the check or status `name` for `review`: it
/// ignores the case (F6-J60).
pub(crate) fn is_review(name: &str) -> bool {
    name.eq_ignore_ascii_case(REVIEW)
}

/// The required checks of the repo as read from its ruleset, or `None` while
/// its settings are not applied yet.
fn required_checks<'s>(state: &'s State, repo: &RepoName) -> Option<&'s [String]> {
    let settings = state.repos.get(repo)?.settings.as_ref()?;
    Some(&settings.required_checks)
}

/// The required checks of a repo whose ruleset has `review` among them.
pub(crate) fn required_with_review<'s>(state: &'s State, repo: &RepoName) -> Option<&'s [String]> {
    required_checks(state, repo).filter(|names| names.iter().any(|name| name == REVIEW))
}

pub(crate) fn requires_review(state: &State, repo: &RepoName) -> bool {
    required_with_review(state, repo).is_some()
}

/// Folds one whole read of the rules in force into what the core holds for
/// required. A check that the read names is required from now on, and one
/// that it leaves out is not. Two things are not believed of a poll, because
/// a read that lost a rule looks the same: that `review` is gone, and that
/// nothing is required. The checks that are held on to are `lapsed` (F6-J65).
pub(crate) fn observe_rules(settings: &mut RepoSettings, seen: &[String]) {
    let names = |checks: &[String], name: &str| checks.iter().any(|check| check == name);
    if seen.is_empty() {
        settings.lapsed.clone_from(&settings.required_checks);
        return;
    }
    let keeps_review = names(&settings.required_checks, REVIEW) && !names(seen, REVIEW);
    settings.required_checks = seen.to_vec();
    settings.lapsed.clear();
    if keeps_review {
        settings.required_checks.push(REVIEW.to_owned());
        settings.lapsed.push(REVIEW.to_owned());
    }
}

/// What the core's own review says of a head. Whoever can post a status can
/// forge the one on GitHub, so nothing else counts as `review` (F6-J16).
#[derive(Debug, Clone, Copy)]
pub(crate) enum OwnVerdict<'s> {
    /// The repo does not require `review`: the checks on GitHub decide alone.
    NotRequired,
    Missing,
    Passes(&'s JudgmentRecorded),
    Blocks(&'s JudgmentRecorded),
}

impl<'s> OwnVerdict<'s> {
    /// `judgment` finds the core's judgment of the head.
    pub(crate) fn of(
        state: &State,
        repo: &RepoName,
        judgment: impl FnOnce() -> Option<&'s JudgmentRecorded>,
    ) -> Self {
        if !requires_review(state, repo) {
            return Self::NotRequired;
        }
        let judged = judgment().and_then(|judgment| Some((judgment, judgment.judged.review()?)));
        let Some((judgment, review)) = judged else {
            return Self::Missing;
        };
        match review.verdict {
            ReviewVerdict::Pass | ReviewVerdict::Notes => Self::Passes(judgment),
            ReviewVerdict::Block => Self::Blocks(judgment),
        }
    }

    pub(crate) fn lets_land(self) -> bool {
        matches!(self, Self::NotRequired | Self::Passes(_))
    }
}

pub(crate) fn own_verdict<'s>(state: &'s State, pr: &PrRef, head_sha: &str) -> OwnVerdict<'s> {
    OwnVerdict::of(state, &pr.repo, || {
        state.verdict_on(&ReviewSubject {
            repo: pr.repo.clone(),
            pr: pr.number,
            head_sha: head_sha.to_owned(),
        })
    })
}

/// Folds the read-back of the core's own close, the event `seq`, into the
/// record: it is a later word of GitHub than the last observation.
pub(crate) fn closed(state: &State, record: &mut LandingRecord, seq: u64, e: &PrClosed) {
    let merged = e.merge_commit_sha.is_some();
    record.closed_at = Some(state.now);
    record.close = merged.then_some(Close::MergedFirst);
    let shown = if merged {
        PrState::Merged
    } else {
        PrState::Closed
    };
    let Some(last) = &record.observation else {
        record.head_sha.clone_from(&e.close.head_sha);
        record.unreadable = None;
        record.state = LandingState::Closed;
        if merged {
            record.state = LandingState::Merged;
            note_merge(state, record, e.merge_commit_sha.as_deref());
        }
        return;
    };
    let seen = PrObserved {
        head_sha: e.close.head_sha.clone(),
        state: shown,
        auto_merge: false,
        queue_entry: None,
        merge_commit_sha: e.merge_commit_sha.clone(),
        observed_at: state.now,
        ..last.clone()
    };
    observe(state, record, seq, &seen);
}

/// A poll can bring the run of the merge commit before it brings the merge, so
/// a run of that commit is no run from before it.
fn note_merge(state: &State, record: &mut LandingRecord, merge_commit: Option<&str>) {
    let own = own_verdict(state, &record.pr, &record.head_sha);
    record.merged_unreviewed = (!own.lets_land()).then(|| record.head_sha.clone());
    let task = state.tasks.get(&record.task_id);
    let is_late = task.is_some_and(|task| state.comes_after_the_undo(task));
    record.merged_after_the_undo = is_late.then(|| record.head_sha.clone());
    let runs = state.repos.get(&record.pr.repo).map(|r| &r.branch_runs);
    record.runs_at_merge = runs
        .into_iter()
        .flatten()
        .filter(|(_, run)| Some(run.head_sha.as_str()) != merge_commit)
        .map(|(workflow, run)| (workflow.clone(), run.head_sha.clone()))
        .collect();
}

/// Folds one observation, the event `seq`, into the record.
pub(crate) fn observe(state: &State, record: &mut LandingRecord, seq: u64, seen: &PrObserved) {
    // The poll asked before the core closed the PR, and its answer came after.
    let is_older = record.closed_at.is_some_and(|at| seen.observed_at < at);
    if !record.is_open() && seen.state == PrState::Open && is_older {
        return;
    }
    if seen.head_sha != record.head_sha || record.observation.is_none() {
        record.head_seq = Some(seq);
    }
    if seen.head_sha != record.head_sha {
        // A new head is checked and pre-checked afresh (F6-J7). The head the
        // core armed stays on the record: auto-merge may still be on, and
        // `rules::landing::disarm` turns it off before the new head is armed.
        record.head_sha.clone_from(&seen.head_sha);
        record.withdraw_arm(state.now);
        record.was_queued = false;
        record.was_armed = false;
        record.unqueued_arms = 0;
        record.removals.start_again();
        record.refusal = None;
    }
    let removal = note_removal(record, seen);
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
    let is_queued = record.removals.holds(seen.queue_entry.as_ref());
    // GitHub can still show the entry of the arm that ended, also in an answer
    // from after that end. The queue did not fail that one (F6-J111).
    let is_settled = |at| at + knobs::QUEUE_WAIT <= seen.observed_at;
    if removal == Removal::OfTheHead {
        // What the last arm made is out. A later entry is another one.
        record.was_queued = true;
        record.arm_ended = None;
    } else if record.arm_ended.is_none_or(is_settled) {
        if is_queued {
            record.was_queued = true;
        } else {
            record.arm_ended = None;
        }
    }
    let removals = &mut record.removals;
    if is_queued {
        removals.is_named = false;
        removals.is_in_doubt = false;
        // The core's own removal was before this entry, so it cannot count any more.
        if record.was_queued && matches!(removals.next, NextRemoval::TheCores { .. }) {
            removals.next = NextRemoval::OfTheHead;
        }
    } else if record.was_queued && record.disarm_requested.is_none() {
        removals.is_named |= matches!(removal, Removal::OfTheHead | Removal::Later);
    }
    record.observation = Some(seen.clone());
    let gone_at = record.removals.gone_at.unwrap_or(seen.observed_at);
    record.removals.gone_at = record.left_without_a_word().then_some(gone_at);
    record.unreadable = None;
    record.files_unknown_since = match seen.changed_files {
        Some(_) => None,
        None => record.files_unknown_since.or(Some(state.now)),
    };

    let known_merged = record.state == LandingState::Merged;
    settle(state, record);
    if record.state == LandingState::Merged && !known_merged {
        note_merge(state, record, seen.merge_commit_sha.as_deref());
    }
    // Whoever opens the PR or queues the head again is not the core. An arm of
    // the core after this resets `was_queued` (`arm_requested`).
    let is_out = !record.is_open() || record.state == LandingState::QueueFailed;
    if is_out || record.removals.is_named {
        record.was_armed = false;
    }
    // The entry that ended was that of the request, read back or not.
    if record.removals.is_named {
        record.arm_requested = false;
    }
    // The close took the head out of the queue: the queue did not fail it.
    if record.state == LandingState::Closed {
        record.was_queued = false;
        record.removals.start_again();
    }
}

/// Folds the core's request to arm the record's head. After a removal from the
/// queue it is counted, and the head starts afresh: the next answer without an
/// entry would otherwise read as that removal again (F6-J180).
pub(crate) fn arm_requested(state: &State, record: &mut LandingRecord) {
    record.arm_requested = true;
    record.removals.is_in_doubt = false;
    if record.state != LandingState::QueueFailed {
        return;
    }
    if let Some((reason, _)) = record.removals.named() {
        let reason = reason.to_owned();
        record.removals.rearmed.push(reason);
    }
    record.removals.is_named = false;
    record.was_queued = false;
    settle(state, record);
}

/// Folds the core's request to take the head out: until its read-back nobody can
/// tell whose a removal is (F6-J185).
pub(crate) fn disarm_requested(record: &mut LandingRecord, asked: &LanderDisarm) {
    record.disarm_requested = Some(asked.clone());
    record.removals.next = NextRemoval::Asked {
        came: false,
        owed: matches!(record.removals.next, NextRemoval::TheCores { .. }),
    };
}

/// Folds the read-back of a disarm. The head is armed afresh, after its own
/// pre-check, once it is green: a required check can run again by now (F6-J188).
/// One that the core took out of the queue did not fail there. One that was out
/// already left it for a reason that GitHub names (F6-J185).
pub(crate) fn disarmed(state: &State, record: &mut LandingRecord, entry: EntryAtDisarm) {
    let took_out = entry == EntryAtDisarm::TakenOut;
    let (came, owed) = match record.removals.next {
        NextRemoval::Asked { came, owed } => (came, owed),
        NextRemoval::FromBefore | NextRemoval::OfTheHead | NextRemoval::TheCores { .. } => {
            (false, false)
        }
    };
    let by_the_core = u8::from(took_out) + u8::from(owed);
    record.removals.next = if by_the_core > u8::from(came) {
        let removals = &mut record.removals;
        if took_out {
            removals.taken_out_from.clone_from(&removals.entered_at);
        }
        NextRemoval::TheCores { armed_at: None }
    } else {
        NextRemoval::OfTheHead
    };
    let had_entry = record.was_queued || record.was_armed;
    let is_of_the_head = had_entry || record.removals.latest.is_by_a_person();
    let is_named = came && by_the_core == 0 && is_of_the_head;
    if is_named {
        record.was_queued = true;
        record.removals.is_named = true;
    }
    record.removals.is_in_doubt = entry == EntryAtDisarm::NotKnown;
    record.auto_merge = AutoMerge::Off;
    record.disarm_requested = None;
    record.arm_ended = (!is_named).then_some(state.now);
    record.arm_requested = false;
    // A removal that GitHub had named before is none of the core's.
    if took_out && !record.removals.is_named {
        record.was_queued = false;
    }
    record.was_armed = false;
    settle(state, record);
}

/// What an answer says of the last removal from the merge queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Removal {
    /// The one that is known, an older one, a merge, one that is not the head's, or
    /// nothing.
    NoNews,
    /// A later one, by the queue, while no arm of the core stands. It counts only if
    /// a poll showed the entry.
    Later,
    /// A later one, of an entry of the head: by the core's standing arm (F6-J120),
    /// or one that a person took out, whoever made it.
    OfTheHead,
}

/// Notes the last removal that GitHub names. The entry of the head's standing arm
/// can have come and gone between two polls (F6-J120).
///
/// Only a later removal than the known one is new, because an answer can be
/// older than the one before. One from before the last entry is not new either: it
/// ended another one (F6-J193). `NextRemoval` says whose it is.
fn note_removal(record: &mut LandingRecord, seen: &PrObserved) -> Removal {
    let removals = &mut record.removals;
    let entered_at = seen.queue_entry.as_ref();
    let entered_at = entered_at.and_then(|entry| entry.enqueued_at.clone());
    removals.entered_at = entered_at.max(removals.entered_at.take());
    let last = &seen.last_removal;
    if *last == LastRemoval::Unknown {
        return Removal::NoNews;
    }
    let known = removals.latest.at().map(str::to_owned);
    if last.at() < known.as_deref() {
        return Removal::NoNews;
    }
    // With nothing known, the one that GitHub names can be of any time, unless it is
    // later than an entry of the head.
    let is_after_an_entry = record.was_queued && removals.entered_at.is_some();
    let is_after = |entry: &Option<String>| {
        last.at() > known.as_deref().max(entry.as_deref()) && !last.is_merge()
    };
    let is_later = (known.is_some() || is_after_an_entry) && is_after(&removals.entered_at);
    let is_the_cores = known.is_some() && is_after(&removals.taken_out_from);
    let mut latest = last.clone();
    latest.fill_from(&removals.latest);
    removals.latest = latest;
    let next = removals.next;
    removals.next = match next {
        NextRemoval::Asked { came, owed } => NextRemoval::Asked {
            came: came || is_later,
            owed: owed && (is_later || !is_the_cores),
        },
        NextRemoval::TheCores { .. } if !is_the_cores => next,
        NextRemoval::FromBefore | NextRemoval::TheCores { .. } | NextRemoval::OfTheHead => {
            NextRemoval::OfTheHead
        }
    };
    let is_of_the_head = match next {
        NextRemoval::FromBefore => is_after_an_entry,
        NextRemoval::Asked { .. } => false,
        // An entry that came after the core's removal can be gone as well. GitHub
        // names only the last one, which is then of that entry.
        NextRemoval::TheCores { armed_at } => {
            let is_armed_again = armed_at.is_some_and(|at| at < seen.observed_at);
            let had_entry = record.was_queued || is_armed_again && !seen.auto_merge;
            seen.queue_entry.is_none() && had_entry
        }
        NextRemoval::OfTheHead => true,
    };
    if !is_later || !is_of_the_head {
        return Removal::NoNews;
    }
    if record.was_armed || record.arm_requested || removals.latest.is_by_a_person() {
        Removal::OfTheHead
    } else {
        Removal::Later
    }
}

/// Computes the record's state again after one of its inputs changed: the
/// observation, the ruleset or the core's verdict (F6-J27).
pub(crate) fn settle(state: &State, record: &mut LandingRecord) {
    let own = own_verdict(state, &record.pr, &record.head_sha);
    if let Some(seen) = &record.observation {
        let repo = state.repos.get(&record.pr.repo);
        let is_elsewhere = repo.is_some_and(|repo| repo.integration_branch != seen.base);
        let required = required_checks(state, &record.pr.repo);
        record.state = landing_state(record, seen, required, own);
        if record.state == LandingState::Merged && is_elsewhere {
            record.state = LandingState::MergedElsewhere;
        }
    }
}

/// Keeps how long the armed head waits for an entry in the merge queue, and
/// for how many arms (F6-J90). `State::apply` asks after every event. An entry
/// that does not count yet (F6-J111) leaves the number of arms as it is.
///
/// GitHub answers `Unknown` for a moment when the base moves, so that ends no
/// wait, and starts none. A head that GitHub could not merge waits only while
/// each required check passes: otherwise it waits for the one that does not. A
/// head that it could merge waits only on a repo with a merge queue. Without
/// one GitHub merges the head itself, and refuses an arm of it.
pub(crate) fn watch_queue(state: &State, record: &mut LandingRecord) {
    let Some(seen) = &record.observation else {
        return;
    };
    let could_merge = seen.could_merge();
    if record.was_queued || !record.is_open() {
        record.unqueued_arms = 0;
    }
    let is_armed = record.state == LandingState::Armed && record.disarm_requested.is_none();
    let last = record.unqueued.filter(|_| is_armed);
    record.unqueued = match could_merge {
        None => last,
        Some(could_merge) => {
            let waits = is_armed
                && if could_merge {
                    has_queue(state, &record.pr.repo)
                } else {
                    let own = own_verdict(state, &record.pr, &record.head_sha);
                    is_green(seen, required_checks(state, &record.pr.repo), own)
                };
            let same = last.filter(|last| last.held.is_none() == could_merge);
            waits.then(|| Unqueued {
                since: same.map_or(state.now, |same| same.since),
                said_at: seen.observed_at,
                held: (!could_merge).then_some(seen.merge_state),
            })
        }
    };
}

fn has_queue(state: &State, repo: &RepoName) -> bool {
    let settings = state.repos.get(repo).and_then(|r| r.settings.as_ref());
    settings.is_some_and(|settings| settings.merge_queue)
}

fn landing_state(
    record: &LandingRecord,
    seen: &PrObserved,
    required: Option<&[String]>,
    own: OwnVerdict<'_>,
) -> LandingState {
    match seen.state {
        PrState::Merged => LandingState::Merged,
        PrState::Closed => LandingState::Closed,
        PrState::Open if seen.mergeable == Mergeable::Conflicting => LandingState::Conflict,
        // GitHub can name the merge before it shows the PR as merged.
        PrState::Open if seen.queue_entry.is_some() || seen.last_removal.is_merge() => {
            LandingState::Queued
        }
        // A head the core's own pending disarm dequeued did not fail there.
        PrState::Open if record.was_queued && record.disarm_requested.is_none() => {
            LandingState::QueueFailed
        }
        PrState::Open if is_red(seen, required, own) => LandingState::Red,
        PrState::Open if record.refusal.is_some() => LandingState::Refused,
        PrState::Open if record.is_armed() && own.lets_land() => LandingState::Armed,
        PrState::Open if is_green(seen, required, own) => LandingState::Green,
        PrState::Open => LandingState::Open,
    }
}

/// A check that the ruleset dropped still counts here while the observation
/// that shows it as required is the last one (F6-J65).
fn is_required(check: &Check, required: Option<&[String]>) -> bool {
    check.required || required.is_some_and(|names| names.contains(&check.name))
}

/// Whether the check `name` on GitHub decides. The core's own verdict takes
/// the place of every `review` there.
fn counts(name: &str, own: OwnVerdict<'_>) -> bool {
    matches!(own, OwnVerdict::NotRequired) || !is_review(name)
}

fn is_red(seen: &PrObserved, required: Option<&[String]>, own: OwnVerdict<'_>) -> bool {
    let mut failed = required_checks_failed(seen, required, own);
    matches!(own, OwnVerdict::Blocks(_)) || failed.next().is_some()
}

fn required_checks_failed<'s>(
    seen: &'s PrObserved,
    required: Option<&'s [String]>,
    own: OwnVerdict<'s>,
) -> impl Iterator<Item = &'s Check> {
    let failed = |c: &Check| c.conclusion.is_some_and(|done| !done.passes());
    let counts = move |c: &Check| counts(&c.name, own) && is_required(c, required);
    seen.checks.iter().filter(move |c| counts(c) && failed(c))
}

/// The required checks on GitHub that make the head red, whatever the core's
/// own verdict on it.
pub(crate) fn failed_checks<'s>(state: &'s State, record: &'s LandingRecord) -> Vec<&'s Check> {
    let own = own_verdict(state, &record.pr, &record.head_sha);
    let required = required_checks(state, &record.pr.repo);
    let seen = record.observation.iter();
    seen.flat_map(|seen| required_checks_failed(seen, required, own))
        .collect()
}

/// Green: every check the ruleset requires has a passing conclusion on the
/// head. A required check that has not reported yet is not in GitHub's
/// rollup, so the ruleset's list is what makes "every" checkable. A ruleset
/// that requires no check makes no head green: "every" would hold for a
/// head with no check at all (F6-J18).
fn is_green(seen: &PrObserved, required: Option<&[String]>, own: OwnVerdict<'_>) -> bool {
    own.lets_land()
        && required
            .filter(|names| !names.is_empty())
            .is_some_and(|required| all_pass(seen, required, own))
}

/// Whether a pass of the core would make the open head green: the repo requires
/// `review`, and every other required check passes on GitHub. It holds at once
/// when `review` is the only one.
pub(crate) fn lacks_only_the_verdict(state: &State, record: &LandingRecord) -> bool {
    record.state == LandingState::Open
        && required_with_review(state, &record.pr.repo)
            .zip(record.observation.as_ref())
            .is_some_and(|(required, seen)| all_pass(seen, required, OwnVerdict::Missing))
}

/// Whether every required check of the head passes, whatever the core's own
/// review says of it.
pub(crate) fn checks_pass(state: &State, record: &LandingRecord) -> bool {
    let own = own_verdict(state, &record.pr, &record.head_sha);
    let required = required_checks(state, &record.pr.repo);
    let seen = record.observation.as_ref();
    required
        .zip(seen)
        .is_some_and(|(required, seen)| all_pass(seen, required, own))
}

/// Whether each required check that counts beside `own` has a passing
/// conclusion.
fn all_pass(seen: &PrObserved, required: &[String], own: OwnVerdict<'_>) -> bool {
    let passed = |name: &String| {
        seen.checks
            .iter()
            .any(|c| c.name == *name && passes(c.conclusion))
    };
    required.iter().filter(|name| counts(name, own)).all(passed)
        && seen
            .checks
            .iter()
            .filter(|c| c.required && counts(&c.name, own))
            .all(|c| passes(c.conclusion))
}

fn passes(conclusion: Option<Conclusion>) -> bool {
    conclusion.is_some_and(Conclusion::passes)
}

/// P4: the PR is in the `prs` of a `running` task.
pub(crate) fn owns(task: &Task, pr: &PrRef) -> bool {
    task.state == TaskState::Running && task.prs.contains(pr)
}

/// Whether the lander may ask for the arm of the record's head: the answer
/// of the pre-check, or `None` while the lander waits. It waits while a
/// landing STOP is on (P5), while a live attempt holds the PR, since that
/// attempt will attest a new head, and for the first look at the head that an
/// attempt attested (F6-J101).
///
/// A request stands only while this passes (F6-J70). `State::apply` asks
/// after every event, so no rule and no effect reads a request whose facts
/// are gone.
pub(crate) fn may_arm(
    state: &State,
    record: &LandingRecord,
) -> Option<Result<(), (PrecheckRule, String)>> {
    if state.stop_is_on(&StopScope::Landing) {
        return None;
    }
    checked(state, record)
}

/// `may_arm` as it would answer with no landing STOP.
fn checked(state: &State, record: &LandingRecord) -> Option<Result<(), (PrecheckRule, String)>> {
    let task = state.tasks.get(&record.task_id)?;
    let repo = state.repos.get(&record.pr.repo)?;
    let looks_again_until = first_look_until(state, record);
    if state.writer_of(task).is_some() || looks_again_until.is_some_and(|at| state.now < at) {
        return None;
    }
    Some(precheck(state, record, task, repo))
}

/// Whether the lander arms the head again that the merge queue took out (F6-J180):
/// it passes its checks and the pre-check by itself, and the removal does not say
/// that another entry would end the same. A landing STOP only delays the arm. A
/// row that is to run again pushes another head.
pub(crate) fn goes_back(state: &State, record: &LandingRecord) -> bool {
    let owner = state.tasks.get(&record.task_id);
    record.state == LandingState::QueueFailed
        && owner.is_some_and(|owner| owner.unstick.is_none())
        && record.removals.allows_an_arm()
        && is_green_by_itself(state, record)
        && checked(state, record) == Some(Ok(()))
}

/// Whether somebody else put a head in the merge queue that the core would arm
/// itself (F6-J184). An entry that the arm which ended can have made is none, and
/// neither is one that a removal ended.
pub(crate) fn is_queued_by_another(state: &State, record: &LandingRecord) -> bool {
    let seen = record.observation.as_ref();
    record.state == LandingState::Queued
        && !record.was_armed
        && record.arm_ended.is_none()
        && seen.is_some_and(|seen| record.removals.holds(seen.queue_entry.as_ref()))
        && is_green_by_itself(state, record)
        && checked(state, record) == Some(Ok(()))
}

/// Whether the head would be green if the merge queue did not hold it, and had not
/// taken it out.
pub(crate) fn is_green_by_itself(state: &State, record: &LandingRecord) -> bool {
    let own = own_verdict(state, &record.pr, &record.head_sha);
    let required = required_checks(state, &record.pr.repo);
    let seen = record.observation.as_ref();
    seen.is_some_and(|seen| is_green(seen, required, own))
}

/// The attempt that speaks for the head of a pull request.
pub(crate) struct LastPush<'a> {
    job_id: JobId,
    pub attempt: &'a Attempt,
    /// The head that it attested.
    pub head: Option<&'a str>,
    /// The fix row, when the attempt is one of it.
    pub fix_row: Option<TaskId>,
}

/// The attempt of a fix row that attested the last head of the pull request, or
/// else the current attempt of `owner` (F6-J160). The fold takes `attested` off
/// the record once `owner` attests a head after it.
pub(crate) fn last_attested<'a>(
    state: &'a State,
    record: &'a LandingRecord,
    owner: &'a Task,
) -> Option<LastPush<'a>> {
    let of_a_fix_row = || {
        let PrHeadAttested { head_sha, at, .. } = record.attested.as_ref()?;
        let row = state.task_of(state.jobs.get(&at.job_id)?)?;
        let is_of_the_pr = row.fix_of.as_ref()?.pr_ref() == record.pr;
        is_of_the_pr.then_some(LastPush {
            job_id: at.job_id,
            attempt: state.attempt(*at)?,
            head: Some(head_sha),
            fix_row: Some(row.task_id),
        })
    };
    of_a_fix_row().or_else(|| {
        let (job, attempt) = state.current_attempt(owner)?;
        Some(LastPush {
            job_id: job.job_id,
            attempt,
            head: attempt.reported_head_sha.as_deref(),
            fix_row: None,
        })
    })
}

/// `last_attested`, or a later run of a fix row that attested no head and can
/// have pushed one (F6-J167): its host never reported its end, or its result is
/// applied and its head is not on record.
pub(crate) fn last_push<'a>(
    state: &'a State,
    record: &'a LandingRecord,
    owner: &'a Task,
) -> Option<LastPush<'a>> {
    let silent = state
        .fix_runs_of(owner.task_id)
        .filter(|(.., attempt)| attempt.is_lost() || attempt.state == AttemptState::Ended)
        .map(|(row, job, attempt)| LastPush {
            job_id: job.job_id,
            attempt,
            head: None,
            fix_row: Some(row.task_id),
        });
    // Of two that are equal, the maximum is the last: the run that attested the
    // head is one of the silent ones as well.
    silent
        .chain(last_attested(state, record, owner))
        .max_by_key(|push| (push.attempt.created_at, push.job_id, push.attempt.no))
}

impl State {
    /// The required checks that a run of the round `fix` is told of: those that
    /// fail now on its head, because others can have failed or passed since its row
    /// was made. Those of the row when GitHub shows another head, or when they are
    /// the reason and none fails now.
    #[must_use]
    pub fn checks_to_fix(&self, fix: &FixOf) -> Vec<FailedCheck> {
        let record = self.landing(&fix.pr_ref());
        let record = record.filter(|record| record.head_sha == fix.head_sha);
        let now = record.map(|record| FailedCheck::list(failed_checks(self, record)));
        now.filter(|now| fix.reason != FixReason::Checks || !now.is_empty())
            .unwrap_or_else(|| fix.checks.clone())
    }

    /// The landing STOP, if it is what keeps the head from its merge: the core
    /// takes the head out for it, or would arm the head without it. A
    /// merged or closed PR waits for nothing.
    #[must_use]
    pub fn landing_stop_of(&self, record: &LandingRecord) -> Option<&Stop> {
        let stop = self
            .stop(&StopScope::Landing)
            .filter(|_| record.is_open())?;
        let is_taken_out = record
            .disarm_requested
            .as_ref()
            .is_some_and(|disarm| disarm.reason == DisarmReason::LandingStop);
        let is_held = || {
            record.state == LandingState::Green && checked(self, record) == Some(Ok(()))
                || goes_back(self, record)
        };
        (is_taken_out || is_held()).then_some(stop)
    }
}

/// Until when the core waits for GitHub to show the head that the current
/// attempt attested. `None` once an answer from after that run showed the head
/// of the record as news: it is then somebody else's push (F6-J101).
pub(crate) fn first_look_until(state: &State, record: &LandingRecord) -> Option<Timestamp> {
    let (attempt, until) = state.awaited_head(record)?;
    let ended_at = attempt.reservation.as_ref()?.released.as_ref()?.at;
    let seen = record.observation.as_ref();
    seen.is_none_or(|seen| seen.observed_at < ended_at)
        .then_some(until)
}

/// Whether the pre-check would refuse the head again with the rule and the
/// fact of the recorded refusal. A landing STOP does not matter: it holds the
/// next pre-check, and these facts can end meanwhile. A new attempt ends them,
/// because it has attested nothing yet (F6-J71).
pub(crate) fn refusal_stands(state: &State, record: &LandingRecord) -> bool {
    let checked = || {
        let task = state.tasks.get(&record.task_id)?;
        let repo = state.repos.get(&record.pr.repo)?;
        let (rule, binding_fact) = precheck(state, record, task, repo).err()?;
        Some(Refusal { rule, binding_fact })
    };
    checked() == record.refusal
}

/// The lander pre-check of flow 6 §4, run on a green head before arming, and
/// on one that lacks only its verdict. Returns the first rule that refuses,
/// with its binding fact.
///
/// P3 (spec-id deletion) passes: the skeleton has no goals. P5 (the landing
/// hold) is not a refusal here: nothing is wrong with a held head, so the
/// caller waits instead.
fn precheck(
    state: &State,
    record: &LandingRecord,
    task: &Task,
    repo: &Repo,
) -> Result<(), (PrecheckRule, String)> {
    precheck_before_review(state, record, task, repo)?;
    // `green` asks for the verdict already. This one stands at the point of
    // arming, so that no other way to `green` can pass it.
    if !own_verdict(state, &record.pr, &record.head_sha).lets_land() {
        let fact = format!("no passing verdict on {}", record.head_sha);
        return Err((PrecheckRule::P8, fact));
    }
    Ok(())
}

/// The rules of the pre-check but P8. They also say whether a review of the
/// head is of use (F6-J26), and before that review P8 refuses every head.
pub(crate) fn precheck_before_review(
    state: &State,
    record: &LandingRecord,
    task: &Task,
    repo: &Repo,
) -> Result<(), (PrecheckRule, String)> {
    // Ownership before the fence: for a row that is not running, "not ours to
    // land" is the binding fact, whatever its last attempt attested.
    if !owns(task, &record.pr) {
        return Err((PrecheckRule::P4, format!("{} is not running", task.task_id)));
    }
    let last = last_push(state, record, task);
    let attested = last.as_ref().and_then(|last| last.head);
    if attested != Some(record.head_sha.as_str()) {
        let who = match last.and_then(|last| last.fix_row) {
            Some(row) => format!("the last fix row, {row},"),
            None => "the current attempt".to_owned(),
        };
        let fact = format!("{who} attested {}", attested.unwrap_or("no head"));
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
