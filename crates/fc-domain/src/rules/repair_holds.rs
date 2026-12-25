//! What a repair waits for although a host is free, and when nobody needs it
//! any more (flow 6 §9, F6-J174 to F6-J176). The queue, the end of a fix row
//! and the alert of its pull request read the same answers.

use super::{reviews, rounds};
use crate::binding::{Binding, RepairHold};
use crate::ids::{AttemptRef, RepoName, Timestamp};
use crate::knobs;
use crate::landing::{
    OwnVerdict, checks_pass, failed_checks, goes_back, is_green_by_itself, own_verdict,
};
use crate::model::{
    Check, Conclusion, FailedCheck, FixOf, FixReason, GithubText, LandingState, Mergeable,
    TaskState,
};
use crate::state::{Attempt, LandingRecord, Repo, State, Task};

/// What a run has to repair, in words too, or why none can.
///
/// | the pull request | a run |
/// |---|---|
/// | the core's own verdict on its head is `block` | yes |
/// | it is in conflict | yes |
/// | a required check found a fault | yes, unless the integration branch is red itself (F6-J172) |
/// | its checks were stopped or never ran | no: no change of the code helps (F6-J172) |
/// | a person took it out of the merge queue | no, whatever else is wrong with it (F6-J181) |
/// | the merge queue has not said who took it out | no, whatever else is wrong with it: a person can have |
/// | the merge queue took its green head out | yes, when an arm again does not help (F6-J180) |
/// | it is none of these | no: there is nothing to repair now |
pub(super) fn to_repair(
    state: &State,
    record: &LandingRecord,
    repo: &Repo,
) -> Result<(FixReason, String), RepairHold> {
    if !is_stuck(record) {
        return Err(RepairHold::NotRed);
    }
    if record.removals.is_by_a_person() {
        return Err(if record.removals.is_in_doubt {
            RepairHold::TakenOutInDoubt
        } else {
            RepairHold::TakenOut
        });
    }
    if record.left_without_a_word() {
        return Err(RepairHold::NotNamed);
    }
    let head = &record.head_sha;
    if let OwnVerdict::Blocks(judgment) = own_verdict(state, &record.pr, head) {
        let judgment_id = judgment.judgment_id;
        let why = format!("the review {judgment_id} blocks {head}");
        return Ok((FixReason::Block { judgment_id }, why));
    }
    if record.state == LandingState::Conflict {
        let why = format!("{head} conflicts with the integration branch");
        return Ok((FixReason::Conflict, why));
    }
    let failed = failed_checks(state, record);
    if failed.is_empty() {
        return after_a_removal(state, record, repo);
    }
    if !finds_a_fault(failed) {
        return Err(RepairHold::Stopped);
    }
    passes_on_its_branch(repo)?;
    let why = format!("required checks failed on {head}");
    Ok((FixReason::Checks, why))
}

/// The same for a head that is not red by itself, and that the merge queue took
/// out.
fn after_a_removal(
    state: &State,
    record: &LandingRecord,
    repo: &Repo,
) -> Result<(FixReason, String), RepairHold> {
    let (word, failed) = record.removals.named().ok_or(RepairHold::NotNamed)?;
    if !is_green_by_itself(state, record) {
        return Err(RepairHold::NotGreen);
    }
    if goes_back(state, record) {
        return Err(RepairHold::NotRed);
    }
    let required = || failed.iter().filter(|check| check.required);
    if required().next().is_some() && !finds_a_fault(required()) {
        return Err(RepairHold::StoppedInQueue);
    }
    let reason = FixReason::QueueRemoval {
        reason: GithubText::new(word),
        checks: FailedCheck::list(failed),
    };
    if reason.can_be_of_the_repo() {
        passes_on_its_branch(repo)?;
    }
    let (head, times) = (&record.head_sha, record.removals.rearmed.len() + 1);
    let why = format!("the merge queue took {head} out {times} times");
    Ok((reason, why))
}

/// Whether one of the checks that did not pass ran to its end.
fn finds_a_fault<'c>(failed: impl IntoIterator<Item = &'c Check>) -> bool {
    let mut conclusions = failed.into_iter().filter_map(|check| check.conclusion);
    conclusions.any(Conclusion::faults_the_commit)
}

/// The fault of a branch that is red itself can be there (F6-J172).
fn passes_on_its_branch(repo: &Repo) -> Result<(), RepairHold> {
    red_workflow(repo).map_or(Ok(()), |workflow| {
        Err(RepairHold::RedBranch {
            workflow: workflow.to_owned(),
            branch: repo.integration_branch.clone(),
        })
    })
}

/// Whether the pull request cannot land without a new head or a person.
pub(super) fn is_stuck(record: &LandingRecord) -> bool {
    matches!(
        record.state,
        LandingState::Red | LandingState::Conflict | LandingState::QueueFailed
    )
}

/// The newest workflow of an integration branch that is red itself: each of
/// those that ran on its newest commit found a fault. One that failed beside
/// another that passed is no sign of that. It can be one that runs at night and
/// checks no pull request.
fn red_workflow(repo: &Repo) -> Option<&str> {
    let runs = || repo.branch_runs.iter();
    let (workflow, newest) = runs().max_by_key(|(_, run)| run.run_id)?;
    let mut on_its_commit = runs().filter(|(_, run)| run.head_sha == newest.head_sha);
    let is_red = on_its_commit.all(|(_, run)| run.conclusion.faults_the_commit());
    is_red.then_some(workflow.as_str())
}

/// Whether GitHub answered about the pull request since the core started, and
/// could read it the last time. What the core knows from before can be days old.
pub(super) fn is_read(state: &State, record: &LandingRecord) -> bool {
    let repo = state.repos.get(&record.pr.repo);
    let polled = repo.and_then(|repo| Some(repo.last_poll.as_ref()?.polled_at));
    let seen = record.observation.as_ref().map(|seen| seen.observed_at);
    record.unreadable.is_none() && state.is_since_start(polled.max(seen))
}

/// The attempts of the row, oldest first.
fn attempts<'a>(
    state: &'a State,
    row: &'a Task,
) -> impl DoubleEndedIterator<Item = (AttemptRef, &'a Attempt)> {
    let jobs = row.jobs.iter().filter_map(|id| state.jobs.get(id));
    jobs.flat_map(|job| {
        job.attempts.iter().map(|run| {
            let at = AttemptRef {
                job_id: job.job_id,
                attempt: run.no,
            };
            (at, run)
        })
    })
}

/// Whether a run of the row began. A host can reject one, and one can be lost
/// before it starts.
pub(super) fn had_a_run(state: &State, row: &Task) -> bool {
    attempts(state, row).any(|(_, attempt)| attempt.run.is_some())
}

/// What keeps the queued fix row from its launch. `None` for any other row.
pub(crate) fn hold(state: &State, row: &Task) -> Option<Binding> {
    let fix = row.fix_of.as_ref()?;
    let pr = fix.pr_ref();
    let record = state.landing(&pr)?;
    let unread = (!is_read(state, record)).then_some(RepairHold::Unread);
    let hold = unread
        .or_else(|| of_its_own(state, record, row, fix))
        .or_else(|| behind(state, record, fix))?;
    Some(Binding::Repair { pr, hold })
}

/// The hold that the row's own pull request is the reason for.
fn of_its_own(
    state: &State,
    record: &LandingRecord,
    row: &Task,
    fix: &FixOf,
) -> Option<RepairHold> {
    // An earlier run of the row can have pushed this head and died. The next
    // one attests it, also when it is green.
    if record.head_sha != fix.head_sha && had_a_run(state, row) {
        return None;
    }
    to_repair(state, record, state.repos.get(&fix.repo)?).err()
}

/// Why the queued fix row does not go on before a person did something, in
/// words. `None` for any other row.
pub(super) fn for_a_person(state: &State, row: &Task) -> Option<String> {
    let fix = row.fix_of.as_ref()?;
    let is_queued = matches!(row.state, TaskState::Queued { .. });
    let record = state.landing(&fix.pr_ref()).filter(|_| is_queued)?;
    let hold = of_its_own(state, record, row, fix)?;
    hold.is_for_a_person().then(|| hold.words(&record.pr))
}

/// The pull request of a repo whose failed checks are under repair. The others
/// wait for it (F6-J176): when a service outside fails, every pull request is
/// red at once, and one repair is enough to find that out.
struct Turn<'a> {
    row: &'a Task,
    /// When its last run was launched. Of two pull requests, the later one goes
    /// on, so that two never wait for each other.
    began: (Timestamp, AttemptRef),
    /// When the others stop waiting for it, whatever it waits for itself.
    /// `None` while its run goes on.
    ends: Option<Timestamp>,
}

impl<'a> Turn<'a> {
    /// That of the repo. `None` when nobody has to wait.
    fn of(state: &'a State, repo: &RepoName) -> Option<Self> {
        let open = state.landings.iter().filter(|record| record.is_open());
        open.filter(|record| record.pr.repo == *repo)
            .filter_map(|record| Self::on(state, record))
            .max_by_key(|turn| turn.began)
    }

    /// It begins with the launch of the first run, and lasts through the rounds of
    /// the pull request until its checks pass or a person has to go on. In every
    /// case it is over `REPAIR_CHECKS_WAIT` after the last run ended, because the
    /// next one may have no host. Launches that start no run have as much time
    /// together.
    fn on(state: &'a State, record: &'a LandingRecord) -> Option<Self> {
        let owner = reviews::row(state, record)?;
        let is_of_checks = |row: &&Task| {
            let fix = row.fix_of.as_ref();
            fix.is_some_and(|fix| fix.pr_ref() == record.pr && fix.reason.can_be_of_the_repo())
        };
        let goes_on =
            |row: &&Task| matches!(row.state, TaskState::Queued { .. } | TaskState::Running);
        let rows = || state.tasks.values().filter(is_of_checks);
        let row = rows().rfind(goes_on)?;
        let mut launched = rows().flat_map(|row| attempts(state, row));
        let counts = |run: &Attempt| run.run.is_some() || run.state.is_live();
        let (at, run) = launched.rfind(|(_, run)| counts(run))?;
        let turn = Self {
            row,
            began: (run.created_at, at),
            ends: rests_since(state, row, run).map(|at| at + knobs::REPAIR_CHECKS_WAIT),
        };
        let is_over = turn.ends.is_some_and(|end| end <= state.now);
        let goes_on = !is_stuck(record) || rounds::is_in_hand(state, record, owner);
        // The checks of a head that the queue took out pass all the time.
        let passes = record.state != LandingState::QueueFailed && checks_pass(state, record);
        let lasts = !is_over && !passes && goes_on;
        lasts.then_some(turn)
    }
}

/// When the run ended, or the host was told to kill it: that host may never say
/// that it is over.
fn ended_at(run: &Attempt) -> Option<Timestamp> {
    let killed = run.kill_ordered.as_ref().map(|order| order.at);
    let released = run.reservation.as_ref().and_then(|r| r.released.as_ref());
    killed.or_else(|| Some(released?.at))
}

/// Since when no run goes on for `row`, whose last one is `run`. `None` while
/// that one goes on.
fn rests_since(state: &State, row: &Task, run: &Attempt) -> Option<Timestamp> {
    if run.run.is_some() {
        return ended_at(run);
    }
    // The host may start none of the runs that it gets, one after another. The
    // time of those that were lost counts for this one.
    let of_the_row = attempts(state, row).rev().map(|(_, run)| run);
    let not_started = of_the_row.take_while(|run| run.run.is_none());
    let back = not_started.filter_map(|run| Some(run.created_at - ended_at(run)?));
    Some(back.fold(run.created_at, |since, back| since + back))
}

/// The hold of a row whose pull request has failed checks to repair now, whatever
/// the row was made for: a conflict can come or go between two of its runs.
fn behind(state: &State, record: &LandingRecord, fix: &FixOf) -> Option<RepairHold> {
    let (reason, _) = to_repair(state, record, state.repos.get(&fix.repo)?).ok()?;
    if !reason.can_be_of_the_repo() {
        return None;
    }
    let holder = Turn::of(state, &fix.repo)?.row;
    let is_another = holder.fix_of.as_ref()?.pr != fix.pr;
    let task_id = holder.task_id;
    is_another.then_some(RepairHold::Behind { task_id })
}

/// Whether the queued fix row has nothing to repair any more (F6-J174):
///
/// - its head passes its checks, and conflicts with nothing;
/// - its head has not been red for so long that nobody knows if it will be;
/// - it had no run yet, and the pull request has another head, or another fault
///   than the one that a run of the row would be told of.
pub(super) fn is_not_needed(
    state: &State,
    record: &LandingRecord,
    row: &Task,
    fix: &FixOf,
) -> bool {
    if !matches!(row.state, TaskState::Queued { .. }) || !is_read(state, record) {
        return false;
    }
    let has_other_head = record.head_sha != fix.head_sha;
    let repo = state.repos.get(&fix.repo);
    let now = repo.and_then(|repo| to_repair(state, record, repo).ok());
    let has_other_fault = now.is_some_and(|(reason, _)| !reason.is_same_fault(&fix.reason));
    if !had_a_run(state, row) && (has_other_head || has_other_fault) {
        return true;
    }
    if has_other_head {
        return false;
    }
    let seen = record.observation.as_ref();
    let merges = seen.is_some_and(|seen| seen.mergeable == Mergeable::Mergeable);
    let is_late = gives_up_at(row).is_some_and(|at| at <= state.now);
    !is_stuck(record) && (is_late || merges && checks_pass(state, record))
}

/// When the row stops waiting for checks that run again.
fn gives_up_at(row: &Task) -> Option<Timestamp> {
    let held = row.held.as_ref()?;
    let waits =
        matches!(&held.binding, Binding::Repair { hold, .. } if *hold == RepairHold::NotRed);
    waits.then_some(held.since + knobs::REPAIR_CHECKS_WAIT)
}

/// The times at which a hold of a fix row ends by itself.
pub(crate) fn due_times(state: &State) -> impl Iterator<Item = Timestamp> + '_ {
    let queued = state
        .tasks
        .values()
        .filter(|row| matches!(row.state, TaskState::Queued { .. }));
    queued.filter_map(|row| {
        let fix = row.fix_of.as_ref()?;
        gives_up_at(row).or_else(|| Turn::of(state, &fix.repo)?.ends)
    })
}
