//! The fix rounds of a pull request (flow 1 §4): when the core starts one by
//! itself, and why it leaves the pull request to a person. The rule and the
//! alert of a stuck pull request read the same answer, so that none is left
//! with neither.
//!
//! [`knobs::FIX_ROUNDS_MAX`] limits the rounds, and 0 switches them off.

use super::{Batch, investigator, repair_holds, reviews};
use crate::event::EventBody;
use crate::ids::PrRef;
use crate::knobs;
use crate::landing::{failed_checks, first_look_until, goes_back, precheck_before_review};
use crate::model::{
    DropReason, FailedCheck, FixOf, Priority, StopScope, TaskKind, TaskSource, TaskState,
};
use crate::payload::TaskCreated;
use crate::state::{LandingRecord, Repo, State, Task};

/// Why the core starts no round for a pull request now.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum NoRound {
    /// It can still land by itself, or its row has ended.
    NotStuck,
    /// See [`is_in_hand`] and [`goes_back`].
    InHand,
    /// It waits for a person, who has to know this.
    ForAPerson(String),
    /// A round starts once the STOP on the repairs ends. Until then a person
    /// has to know this.
    Stopped(String),
}

/// A round to start.
pub(super) struct Round {
    fix: FixOf,
    /// What it has to repair, for a person who reads the row.
    why: String,
}

/// Whether a run works on the branch of `owner`, one waits for a launch that
/// needs nobody or for the verdict of an investigator, or GitHub has yet to show
/// the head that the last run attested. The pull request then needs nobody.
pub(super) fn is_in_hand(state: &State, record: &LandingRecord, owner: &Task) -> bool {
    let launches = |row: &Task| {
        let is_queued = matches!(row.state, TaskState::Queued { .. });
        row.unstick.is_some()
            || investigator::may_send_back(state, row)
            || is_queued && repair_holds::for_a_person(state, row).is_none()
    };
    state.writer_of(owner).is_some()
        || owner.unstick.is_some()
        || investigator::may_send_back(state, owner)
        || state.fixes_of(owner.task_id).any(launches)
        || first_look_until(state, record).is_some_and(|until| state.now < until)
}

/// The rows that the core made to repair the pull request, also those that
/// ended.
fn rows_of<'s>(state: &'s State, pr: &PrRef) -> impl Iterator<Item = (&'s Task, &'s FixOf)> {
    let rows = state.tasks.values();
    rows.filter_map(|row| Some((row, row.fix_of.as_ref()?)))
        .filter(move |(_, fix)| fix.pr_ref() == *pr)
}

/// The rounds of the pull request. Their number is the count (J11), so nothing
/// resets it. A row that ended before any run is none (F6-J175).
fn rounds_of<'s>(state: &'s State, pr: &PrRef) -> Vec<(&'s Task, &'s FixOf)> {
    let counts = |row: &Task| !row.state.is_terminal() || repair_holds::had_a_run(state, row);
    rows_of(state, pr).filter(|(row, _)| counts(row)).collect()
}

/// The round that the pull request needs now. What there is to repair is for
/// [`repair_holds::to_repair`] to say.
pub(super) fn due(state: &State, record: &LandingRecord) -> Result<Round, NoRound> {
    let owner = reviews::row(state, record)
        .filter(|_| repair_holds::is_stuck(record))
        .ok_or(NoRound::NotStuck)?;
    let repo = state.repos.get(&record.pr.repo).ok_or(NoRound::NotStuck)?;
    if is_in_hand(state, record, owner) {
        return Err(NoRound::InHand);
    }
    // The lander arms it again, now or after the end of a landing STOP.
    if goes_back(state, record) {
        return Err(NoRound::InHand);
    }
    let rounds = rounds_of(state, &record.pr);
    let to_repair = || {
        let to_repair = repair_holds::to_repair(state, record, repo);
        to_repair.map_err(|hold| hold.words(&record.pr))
    };
    let told = |why: String| {
        let (tried, max) = (rounds.len(), knobs::FIX_ROUNDS_MAX);
        let way_out = state.can_unstick(owner.task_id).map_or_else(
            |_| String::new(),
            |()| {
                let owner = owner.task_id;
                format!(". `core task unstick {owner} --reason <text>` starts a run of {owner}")
            },
        );
        let head = &record.head_sha;
        format!("{head} after {tried} of {max} fix rounds: {why}{way_out}")
    };
    let (reason, why) = by_a_person(state, record)
        .or_else(|| at_rest(state, &rounds))
        .or_else(|| no_more(&rounds))
        .or_else(|| refused(state, record, owner, repo))
        .or_else(|| had_its_round(&rounds, record))
        .map_or_else(to_repair, Err)
        .map_err(|why| NoRound::ForAPerson(told(why)))?;
    let scope = StopScope::Repairs;
    if state.stop_is_on(&scope) {
        let why = format!("the next one starts after the end of the `{scope}` STOP");
        return Err(NoRound::Stopped(told(why)));
    }
    // The alerts stand through a restart. A run waits for the first answer of
    // GitHub after it.
    if !repair_holds::is_read(state, record) {
        return Err(NoRound::InHand);
    }
    let fix = FixOf {
        task_id: owner.task_id,
        repo: record.pr.repo.clone(),
        pr: record.pr.number,
        head_sha: record.head_sha.clone(),
        reason,
        checks: FailedCheck::list(failed_checks(state, record)),
    };
    Ok(Round { fix, why })
}

/// A person who drops a round wants no other one, also when it had no run
/// (F6-J171).
fn by_a_person(state: &State, record: &LandingRecord) -> Option<String> {
    let reason = DropReason::User;
    let dropped = TaskState::Dropped { reason };
    let (row, _) = rows_of(state, &record.pr).find(|(row, _)| row.state == dropped)?;
    Some(format!(
        "{} was dropped, so no other one starts",
        row.task_id
    ))
}

/// A round that has not ended and does not go on by itself.
fn at_rest(state: &State, rounds: &[(&Task, &FixOf)]) -> Option<String> {
    rounds.iter().find_map(|(row, _)| {
        let id = row.task_id;
        let rests = matches!(
            row.state,
            TaskState::Blocked { .. } | TaskState::Paused { .. }
        );
        let rests = rests.then(|| format!("{id} repairs it, and does not go on by itself"));
        rests.or_else(|| {
            let why = repair_holds::for_a_person(state, row)?;
            Some(format!("{id} does not start: {why}"))
        })
    })
}

fn no_more(rounds: &[(&Task, &FixOf)]) -> Option<String> {
    // `>=` would not pass clippy once the knob is 0.
    (knobs::FIX_ROUNDS_MAX.saturating_sub(rounds.len()) == 0)
        .then(|| "no other one starts by itself".to_owned())
}

/// The round is over and left the head where it was, or somebody put the head
/// back. The next round would find what this one did.
fn had_its_round(rounds: &[(&Task, &FixOf)], record: &LandingRecord) -> Option<String> {
    let mut rounds = rounds.iter();
    let (row, _) = rounds.find(|(_, fix)| fix.head_sha == record.head_sha)?;
    Some(format!("{} was for this head already", row.task_id))
}

/// Why the lander would not take the head, whatever its checks say. It can be
/// the push of somebody else, or a draft, so whoever made it so goes on with it.
fn refused(state: &State, record: &LandingRecord, owner: &Task, repo: &Repo) -> Option<String> {
    let (_, fact) = precheck_before_review(state, record, owner, repo).err()?;
    Some(format!("none starts, because {fact}"))
}

/// Starts a round for the first pull request that needs one. It cannot repeat:
/// from then on the pull request is in hand, and its head has had its round.
pub(crate) fn start(state: &State) -> Batch {
    let round = state.landings.iter().find_map(|record| {
        let round = due(state, record).ok()?;
        Some((state.tasks.get(&round.fix.task_id)?, round))
    });
    let Some((owner, Round { fix, why })) = round else {
        return Batch::new();
    };
    let pr = fix.pr_ref();
    vec![EventBody::TaskCreated(TaskCreated {
        task_id: state.next_task_id(),
        repo: owner.repo.clone(),
        title: format!("fix round {} of {pr}", rounds_of(state, &pr).len() + 1),
        text: format!("Repair {pr}, the pull request of {}: {why}", owner.task_id),
        kind: TaskKind::Fixer,
        goal: owner.goal.clone(),
        priority: Priority::P0,
        footprint: owner.footprint.clone(),
        required_tags: owner.required_tags.clone(),
        deps: Vec::new(),
        // A repair builds on the options that the work of the owner follows, so it
        // waits while one of them is suspended (F2-J136).
        needs: owner.needs.clone(),
        source: TaskSource::Fix,
        fix_of: Some(fix),
        rulings: Vec::new(),
    })]
}
