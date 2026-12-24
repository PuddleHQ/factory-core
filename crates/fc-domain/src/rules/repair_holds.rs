//! What a repair waits for although a host is free, and when nobody needs it
//! any more (flow 6 §9, F6-J174 to F6-J176). The queue, the end of a fix row
//! and the alert of its pull request read the same answers.

use super::{reviews, rounds};
use crate::binding::{Binding, RepairHold};
use crate::ids::{AttemptRef, RepoName, Timestamp};
use crate::knobs;
use crate::landing::{OwnVerdict, checks_pass, failed_checks, own_verdict};
use crate::model::{Conclusion, FixOf, FixReason, LandingState, Mergeable, TaskState};
use crate::state::{Attempt, AttemptState, LandingRecord, Repo, State, Task};

/// What a run has to repair, in words too, or why none can.
///
/// | the pull request | a run |
/// |---|---|
/// | the core's own verdict on its head is `block` | yes |
/// | it is in conflict | yes |
/// | a required check found a fault | yes, unless the integration branch is red itself (F6-J172) |
/// | its checks were stopped or never ran | no: no change of the code helps (F6-J172) |
/// | the merge queue took the head out | no: not built |
/// | it is none of these | no: there is nothing to repair now |
pub(super) fn to_repair(
    state: &State,
    record: &LandingRecord,
    repo: &Repo,
) -> Result<(FixReason, String), RepairHold> {
    if !is_stuck(record) {
        return Err(RepairHold::NotRed);
    }
    if record.state == LandingState::QueueFailed {
        return Err(RepairHold::TakenOut);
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
    let mut conclusions = failed.iter().filter_map(|check| check.conclusion);
    if !conclusions.any(Conclusion::faults_the_commit) {
        return Err(RepairHold::Stopped);
    }
    if let Some(workflow) = red_workflow(repo) {
        return Err(RepairHold::RedBranch {
            workflow: workflow.to_owned(),
            branch: repo.integration_branch.clone(),
        });
    }
    let why = format!("required checks failed on {head}");
    Ok((FixReason::Checks, why))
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

/// Whether GitHub answered about the pull request since the core started. What
/// the core knows from before can be days old.
pub(super) fn is_read(state: &State, record: &LandingRecord) -> bool {
    let repo = state.repos.get(&record.pr.repo);
    let polled = repo.and_then(|repo| Some(repo.last_poll.as_ref()?.polled_at));
    let seen = record.observation.as_ref().map(|seen| seen.observed_at);
    polled.max(seen) >= state.boot.as_ref().map(|boot| boot.at)
}

/// The runs of the row, oldest first. One that a host rejected never began.
fn runs<'a>(
    state: &'a State,
    row: &'a Task,
) -> impl DoubleEndedIterator<Item = (AttemptRef, &'a Attempt)> {
    let jobs = row.jobs.iter().filter_map(|id| state.jobs.get(id));
    let runs = jobs.flat_map(|job| {
        job.attempts.iter().map(|run| {
            let at = AttemptRef {
                job_id: job.job_id,
                attempt: run.no,
            };
            (at, run)
        })
    });
    runs.filter(|(_, run)| !matches!(run.state, AttemptState::Rejected { .. }))
}

pub(super) fn had_a_run(state: &State, row: &Task) -> bool {
    runs(state, row).next().is_some()
}

/// What keeps the queued fix row from its launch. `None` for any other row.
pub(crate) fn hold(state: &State, row: &Task) -> Option<Binding> {
    let fix = row.fix_of.as_ref()?;
    let pr = fix.pr_ref();
    let record = state.landing(&pr)?;
    let unread = (!is_read(state, record)).then_some(RepairHold::Unread);
    let hold = unread
        .or_else(|| of_its_own(state, record, row, fix))
        .or_else(|| behind(state, fix))?;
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
    /// When its last run began. Of two pull requests, the later one goes on, so
    /// that two never wait for each other.
    began: (Timestamp, AttemptRef),
    /// When the others stop waiting for its checks.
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

    /// It begins with the first run, and lasts through the rounds of the pull
    /// request until its checks pass or a person has to go on.
    fn on(state: &'a State, record: &'a LandingRecord) -> Option<Self> {
        let owner = reviews::row(state, record)?;
        let is_of_checks = |row: &&Task| {
            let fix = row.fix_of.as_ref();
            fix.is_some_and(|fix| fix.pr_ref() == record.pr && fix.reason == FixReason::Checks)
        };
        let goes_on =
            |row: &&Task| matches!(row.state, TaskState::Queued { .. } | TaskState::Running);
        let rows = || state.tasks.values().filter(is_of_checks);
        let row = rows().rfind(goes_on)?;
        let (at, run) = rows().flat_map(|row| runs(state, row)).last()?;
        let released = run.reservation.as_ref().and_then(|r| r.released.as_ref());
        let turn = Self {
            row,
            began: (run.created_at, at),
            ends: released.map(|end| end.at + knobs::REPAIR_CHECKS_WAIT),
        };
        let checks_run = || !is_stuck(record) && turn.ends.is_none_or(|end| state.now < end);
        let lasts = !checks_pass(state, record)
            && (rounds::is_in_hand(state, record, owner) || checks_run());
        lasts.then_some(turn)
    }
}

fn behind(state: &State, fix: &FixOf) -> Option<RepairHold> {
    if fix.reason != FixReason::Checks {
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
/// - it had no run yet, and the pull request has another head.
pub(super) fn is_not_needed(
    state: &State,
    record: &LandingRecord,
    row: &Task,
    fix: &FixOf,
) -> bool {
    if !matches!(row.state, TaskState::Queued { .. }) || !is_read(state, record) {
        return false;
    }
    if record.head_sha != fix.head_sha {
        return !had_a_run(state, row);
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
