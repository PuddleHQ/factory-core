//! The fix rounds of a pull request and its investigators (flow 1 §4): when the
//! core starts one by itself, and why it leaves the pull request to a person. The
//! rule and the alert of a stuck pull request read the same answer, so that none is
//! left with neither.
//!
//! [`knobs::FIX_ROUNDS_MAX`] limits the rounds before each investigator, and
//! [`knobs::PR_INVESTIGATORS_MAX`] the investigators.

use super::{Batch, investigator, repair_holds, reviews};
use crate::event::EventBody;
use crate::ids::{JudgmentId, PrRef};
use crate::knobs;
use crate::landing::{failed_checks, first_look_until, goes_back, precheck_before_review};
use crate::model::{
    DropReason, FailedCheck, FixOf, LandingState, Priority, StopScope, TaskKind, TaskSource,
    TaskState,
};
use crate::payload::{
    Handoff, Investigated, InvestigationVerdict, Judged, JudgmentRecorded, TaskCreated,
};
use crate::state::{LandingRecord, NextRemoval, Repo, State, Task};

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

/// A row to start: a fix round, or an investigator.
pub(super) struct Round {
    kind: TaskKind,
    fix: FixOf,
    /// What there is to repair, for a person who reads the row.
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

/// How far the repair of a pull request is (flow 1 §4).
struct Ladder<'s> {
    /// Its rounds and its investigators, oldest first. Only an investigator starts
    /// the count again (J11). A row that ended before any run does not count
    /// (F6-J175).
    rows: Vec<(&'s Task, &'s FixOf)>,
    /// What the last investigator found. `None` also for one without a result.
    found: Option<&'s JudgmentRecorded>,
}

/// What a pull request gets next.
struct Next {
    kind: TaskKind,
    plan: Option<JudgmentId>,
}

impl<'s> Ladder<'s> {
    fn of(state: &'s State, pr: &PrRef) -> Self {
        let counts = |row: &Task| !row.state.is_terminal() || repair_holds::had_a_run(state, row);
        let rows: Vec<_> = rows_of(state, pr).filter(|(row, _)| counts(row)).collect();
        let mut newest = rows.iter().rev();
        let last = newest.find(|(row, _)| row.kind == TaskKind::Investigator);
        let found = last.and_then(|(row, _)| state.found_of_red(row));
        Self { rows, found }
    }

    fn count(&self, kind: TaskKind) -> usize {
        self.rows.iter().filter(|(row, _)| row.kind == kind).count()
    }

    fn rounds(&self) -> usize {
        self.count(TaskKind::Fixer)
    }

    fn investigators(&self) -> usize {
        self.count(TaskKind::Investigator)
    }

    /// How many rounds there were since the last investigator.
    fn since(&self) -> usize {
        let newest = self.rows.iter().rev();
        newest
            .take_while(|(row, _)| row.kind != TaskKind::Investigator)
            .count()
    }

    /// `Err` with the reason when nothing starts by itself any more.
    ///
    /// The last cycle ends with its investigator, or with the one round that this
    /// one hands its plan to (F6-J192).
    fn next(&self) -> Result<Next, String> {
        let round = |plan| {
            let kind = TaskKind::Fixer;
            Ok(Next { kind, plan })
        };
        if let Some(found) = self.found
            && let Judged::Investigation {
                verdict,
                handoff,
                evidence,
                ..
            } = &found.judged
        {
            let id = found.judgment_id;
            if *verdict == InvestigationVerdict::NeedsRedesign {
                let question = evidence.first().map_or("", String::as_str);
                return Err(format!(
                    "it needs a redesign, says {id}, and no other repair starts by itself. The \
                     question to decide, in the words of the run: {}. `core judgment show {id}` \
                     prints why",
                    investigator::in_quotes(question)
                ));
            }
            if *handoff == Some(Handoff::Fixer) && self.since() == 0 {
                return round(Some(id));
            }
        }
        if self.investigators() >= knobs::PR_INVESTIGATORS_MAX {
            let found = self.found.map_or_else(String::new, prints);
            return Err(format!(
                "it needs a redesign, because what {} investigators found did not repair it, and \
                 no other repair starts by itself{found}",
                self.investigators()
            ));
        }
        if self.since() < knobs::FIX_ROUNDS_MAX {
            return round(None);
        }
        let kind = TaskKind::Investigator;
        Ok(Next { kind, plan: None })
    }

    /// The command that prints what the last investigator found, when nothing came
    /// after it.
    fn not_acted_on(&self) -> String {
        let found = self.found.filter(|_| self.since() == 0);
        found.map_or_else(String::new, prints)
    }

    /// How much was tried, for a person.
    fn tried(&self) -> String {
        let rounds = self.rounds();
        match self.investigators() {
            0 => format!("{rounds} of {} fix rounds", knobs::FIX_ROUNDS_MAX),
            looked => format!(
                "{rounds} fix rounds and {looked} of {} investigators",
                knobs::PR_INVESTIGATORS_MAX
            ),
        }
    }
}

fn prints(found: &JudgmentRecorded) -> String {
    let id = found.judgment_id;
    format!(". `core judgment show {id}` prints what the last investigator found")
}

impl State {
    /// What the investigator of a red pull request found that runs as `row`.
    #[must_use]
    pub fn found_of_red(&self, row: &Task) -> Option<&JudgmentRecorded> {
        let mut newest = self.judgments.values().rev();
        newest.find(|judgment| {
            let is_red = matches!(
                judgment.judged,
                Judged::Investigation {
                    subject: Investigated::Red { .. },
                    ..
                }
            );
            is_red && row.jobs.contains(&judgment.job_id)
        })
    }
}

/// The row that the pull request needs now. What there is to repair is for
/// [`repair_holds::to_repair`] to say.
pub(super) fn due(state: &State, record: &LandingRecord) -> Result<Round, NoRound> {
    let owner = reviews::row(state, record)
        .filter(|_| repair_holds::is_stuck(record))
        .ok_or(NoRound::NotStuck)?;
    let repo = state.repos.get(&record.pr.repo).ok_or(NoRound::NotStuck)?;
    if is_in_hand(state, record, owner) {
        return Err(NoRound::InHand);
    }
    // The lander arms it again, now or after the end of a landing STOP. Or the next
    // answer can show that the queue merged it. Or the read-back of a disarm says
    // whether a person took it out.
    let is_asked = matches!(record.removals.next, NextRemoval::Asked { came: true, .. });
    if goes_back(state, record) || record.just_left() || is_asked {
        return Err(NoRound::InHand);
    }
    let ladder = Ladder::of(state, &record.pr);
    let to_repair = || {
        let to_repair = repair_holds::to_repair(state, record, repo);
        to_repair.map_err(|hold| hold.words(&record.pr))
    };
    let told = |why: String| {
        let way_out = state.can_unstick(owner.task_id).map_or_else(
            |_| String::new(),
            |()| {
                let owner = owner.task_id;
                format!(". `core task unstick {owner} --reason <text>` starts a run of {owner}")
            },
        );
        let (head, tried) = (&record.head_sha, ladder.tried());
        format!("{head} after {tried}: {why}{way_out}")
    };
    let is_free = by_a_person(state, record).or_else(|| at_rest(state, &ladder.rows));
    let over = |why| {
        let by_hand = if record.state == LandingState::QueueFailed {
            ". When the head needs no change, add it to the merge queue on GitHub: the core does not \
             do it again"
        } else {
            ""
        };
        format!("{why}{by_hand}")
    };
    let next = is_free.map_or_else(|| ladder.next().map_err(over), Err);
    let next = next.and_then(|next| {
        let is_plain = next.kind == TaskKind::Fixer && next.plan.is_none();
        let had_one = || had_its_round(&ladder.rows, record).filter(|_| is_plain);
        let hold = refused(state, record, owner, repo, &ladder).or_else(had_one);
        let (reason, why) = hold.map_or_else(to_repair, Err)?;
        Ok((next, reason, why))
    });
    let (Next { kind, plan }, reason, why) = next.map_err(|why| NoRound::ForAPerson(told(why)))?;
    let scope = StopScope::Repairs;
    if state.stop_is_on(&scope) {
        let next = match (kind, plan) {
            (TaskKind::Investigator, _) => "an investigator".to_owned(),
            (_, Some(plan)) => format!("a fix round for the plan of {plan}"),
            (_, None) => "the next fix round".to_owned(),
        };
        let why = format!("{next} starts after the end of the `{scope}` STOP");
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
        plan,
    };
    Ok(Round { kind, fix, why })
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

/// A row that has not ended and does not go on by itself.
fn at_rest(state: &State, rows: &[(&Task, &FixOf)]) -> Option<String> {
    rows.iter().find_map(|(row, _)| {
        let id = row.task_id;
        let rests = matches!(
            row.state,
            TaskState::Blocked { .. } | TaskState::Paused { .. }
        );
        let does = match row.kind {
            TaskKind::Investigator => "looks into",
            TaskKind::Worker | TaskKind::Fixer | TaskKind::Research => "repairs",
        };
        let rests = rests.then(|| format!("{id} {does} it, and does not go on by itself"));
        rests.or_else(|| {
            let why = repair_holds::for_a_person(state, row)?;
            Some(format!("{id} does not start: {why}"))
        })
    })
}

/// The round is over and left the head where it was, or somebody put the head
/// back. The next round would find what this one did. One with a plan does not.
fn had_its_round(rows: &[(&Task, &FixOf)], record: &LandingRecord) -> Option<String> {
    let mut rounds = rows.iter().filter(|(row, _)| row.kind == TaskKind::Fixer);
    let (row, _) = rounds.find(|(_, fix)| fix.head_sha == record.head_sha)?;
    Some(format!("{} was for this head already", row.task_id))
}

/// Why the lander would not take the head, whatever its checks say. It can be
/// the push of somebody else, or a draft, so whoever made it so goes on with it.
fn refused(
    state: &State,
    record: &LandingRecord,
    owner: &Task,
    repo: &Repo,
    ladder: &Ladder<'_>,
) -> Option<String> {
    let (_, fact) = precheck_before_review(state, record, owner, repo).err()?;
    let found = ladder.not_acted_on();
    Some(format!("none starts, because {fact}{found}"))
}

/// Names what an investigator of the pull request found, for the alert on a head that
/// the lander refuses. Empty when a round began after it.
pub(super) fn found_for_a_person(state: &State, pr: &PrRef) -> String {
    Ladder::of(state, pr).not_acted_on()
}

/// Starts a round or an investigator for the first pull request that needs one. It
/// cannot repeat: from then on the pull request is in hand, and the row counts.
pub(crate) fn start(state: &State) -> Batch {
    let round = state.landings.iter().find_map(|record| {
        let round = due(state, record).ok()?;
        Some((state.tasks.get(&round.fix.task_id)?, round))
    });
    let Some((owner, Round { kind, fix, why })) = round else {
        return Batch::new();
    };
    let pr = fix.pr_ref();
    let ladder = Ladder::of(state, &pr);
    let of = format!("{pr}, the pull request of {}", owner.task_id);
    let (title, text) = if kind == TaskKind::Investigator {
        let (n, rounds) = (ladder.investigators() + 1, ladder.since());
        (
            format!("investigator {n} of {pr}"),
            format!("Find out why {rounds} fix rounds did not repair {of}: {why}"),
        )
    } else {
        let by = fix
            .plan
            .map_or_else(String::new, |plan| format!(", by the plan of {plan}"));
        (
            format!("fix round {} of {pr}", ladder.rounds() + 1),
            format!("Repair {of}{by}: {why}"),
        )
    };
    vec![EventBody::TaskCreated(TaskCreated {
        task_id: state.next_task_id(),
        repo: owner.repo.clone(),
        title,
        text,
        kind,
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
